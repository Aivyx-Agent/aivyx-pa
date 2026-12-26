//! What the team works on: a strip per mission that opens to its steps, who
//! does them and what they wait for. A step that waits for the operator is
//! answered on the Line, which shows all of what is to be signed.

use std::collections::{HashMap, HashSet};

use aivyx_ipc::protocol::QueryPayload;
use aivyx_ipc::team_mission::ABORTED_BY_OPERATOR;
use aivyx_ipc::{TeamMissionPhase, TeamMissionView, TeamStepState, TeamStepView, goal_title};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::Sender;
use crate::form::{Act, FormFoot, FormText, Forms, Trouble, filled, send_form};
use crate::slip::{PairRows, Slip, Tone, shown};
use crate::steps_view::StepsDrawing;

/// The mission that is open, or the form for a new one. The Line opens a
/// mission from its strip, and one that was just started opens by itself.
pub static OPEN: GlobalSignal<Option<String>> = Signal::global(|| None);

const NEW: &str = "missions/new";
/// Ended missions shown before "more".
const ENDED_FEW: usize = 20;

/// How a mission is, and what that looks like.
fn state(m: &TeamMissionView) -> (&'static str, Tone) {
    match m.phase {
        TeamMissionPhase::Planning => ("making a plan", Tone::There),
        TeamMissionPhase::Executing => ("working", Tone::There),
        TeamMissionPhase::AwaitingApproval => ("waits for you", Tone::Needs),
        TeamMissionPhase::Paused => ("paused", Tone::There),
        TeamMissionPhase::Done => ("done", Tone::Done),
        TeamMissionPhase::Rejected => ("turned down", Tone::Failed),
        // The operator's own doing is no failure.
        TeamMissionPhase::Halted if m.halt_reason.as_deref() == Some(ABORTED_BY_OPERATOR) => ("stopped", Tone::Done),
        TeamMissionPhase::Halted => ("stopped", Tone::Failed),
    }
}

fn ended(m: &TeamMissionView) -> bool {
    matches!(m.phase, TeamMissionPhase::Done | TeamMissionPhase::Rejected | TeamMissionPhase::Halted)
}

/// `2 of 3 steps`.
fn progress(m: &TeamMissionView) -> String {
    let done = m.steps.iter().filter(|s| s.state == TeamStepState::Done).count();
    match m.steps.len() {
        0 => String::new(),
        1 => format!("{done} of 1 step"),
        n => format!("{done} of {n} steps"),
    }
}

/// `a, b and c`.
fn listed(names: &[String]) -> String {
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// A step as its state, and what, who and after what.
fn step(s: &TeamStepView) -> (String, String) {
    let state = match s.state {
        TeamStepState::Pending => "to do",
        TeamStepState::Running => "working",
        TeamStepState::Awaiting => "waits for you",
        TeamStepState::Done => "done",
        TeamStepState::Rejected => "turned down",
    };
    let who = if s.kind == "gate" { "checked by" } else { "by" };
    let after = if s.deps.is_empty() { String::new() } else { format!(", after {}", listed(&s.deps)) };
    (state.into(), format!("{}, {who} {}{after}", s.step_id, s.member))
}

/// What needs the operator comes first, then what works, then what rests.
fn under_way(missions: &[TeamMissionView]) -> Vec<TeamMissionView> {
    let mut v: Vec<_> = missions.iter().filter(|m| !ended(m)).cloned().collect();
    v.sort_by_key(|m| match m.phase {
        TeamMissionPhase::AwaitingApproval => 0,
        TeamMissionPhase::Paused => 2,
        _ => 1,
    });
    v
}

/// apply a live `TeamMissionUpdated` broadcast to
/// the current missions list: replace the entry with a matching id, or
/// put it first if this is a mission the client hasn't seen yet (e.g. it was
/// created after the last poll). Pure and Signal-free so it's unit-testable
/// without a Dioxus runtime.
pub fn upsert_mission_view(missions: &mut Vec<TeamMissionView>, updated: TeamMissionView) {
    if let Some(existing) = missions.iter_mut().find(|m| m.id == updated.id) {
        *existing = updated;
    } else {
        missions.insert(0, updated);
    }
}

/// per-mission set of step INDICES (position in
/// `TeamMissionView.steps`) the daemon's last broadcast said are running
/// right now. Fed by `DaemonEnvelope::TeamMissionUpdated`; re-applied by
/// the poll (`QueryResponsePayload::TeamMissionList`) after each refresh,
/// since the poll re-projects raw records client-side via `to_view()`,
/// which never yields `Running` on its own — without this overlay, the
/// poll would silently erase every live signal within one poll interval.
/// Index-keyed rather than step-id-keyed: a mission's step order is
/// stable for the mission's whole lifetime (the `plan` never changes
/// after creation), so position is already a safe, sufficient key for
/// aligning two same-shaped step lists (last poll vs. this poll) --
/// `TeamStepView` does also carry a real `step_id` now (Task 1), but this
/// overlay has no need to look anything up by it.
pub fn running_step_indices(view: &TeamMissionView) -> HashSet<usize> {
    view.steps
        .iter()
        .enumerate()
        .filter(|(_, s)| s.state == TeamStepState::Running)
        .map(|(i, _)| i)
        .collect()
}

/// re-apply `overlay`'s remembered running
/// indices onto `views` (a freshly poll-projected list), and prune the
/// overlay in the same pass: an index only stays overlaid (and only stays
/// in `overlay`) if the fresh poll's own checkpoint-derived state for that
/// step is still `Pending` — once a step's real output lands (`Done`/
/// `Rejected`/`Awaiting`), that is strictly more authoritative than a
/// possibly-stale remembered "was running" marker (e.g. if a broadcast was
/// missed on a lagged/reconnecting WebSocket), so the overlay self-heals
/// and never leaks a stale entry forever. Returns nothing; mutates both
/// arguments in place.
pub fn apply_running_overlay(views: &mut [TeamMissionView], overlay: &mut HashMap<String, HashSet<usize>>) {
    for view in views.iter_mut() {
        let Some(indices) = overlay.get_mut(&view.id) else { continue };
        indices.retain(|&i| {
            let Some(step) = view.steps.get_mut(i) else { return false };
            if step.state == TeamStepState::Pending {
                step.state = TeamStepState::Running;
                true
            } else {
                false
            }
        });
        if indices.is_empty() {
            overlay.remove(&view.id);
        }
    }
}

#[component]
pub fn MissionsPanel(missions: Vec<TeamMissionView>) -> Element {
    let ws = use_context::<Sender>();
    let mut forms = use_context::<Signal<Forms>>();
    let new_open = OPEN.read().as_deref() == Some(NEW);
    let mut all = use_signal(|| false);
    let now = under_way(&missions);
    let over: Vec<_> = missions.iter().filter(|m| ended(m)).cloned().collect();
    let more = if all() { 0 } else { over.len().saturating_sub(ENDED_FEW) };
    let form = NEW;
    rsx! {
        section { class: "place",
            ol { class: "strips", "aria-label": "Start one",
                Slip {
                    kind: "new", title: "Give the team a job", tone: Tone::Folded, open: new_open,
                    press: move |_| *OPEN.write() = if new_open { None } else { Some(NEW.into()) },
                    div { class: "page", div { class: "page-main",
                        p { "Your assistant makes a plan and shares the steps out over its team. What can't be undone still waits for you." }
                        div { class: "form",
                            FormText { form, field: "goal", label: "The job", lines: 2, example: "Compare three heat pumps for a small house" }
                        }
                    } }
                    FormFoot {
                        form, save: "Start", saving: "Making a plan",
                        on_save: move |_| {
                            let goal = filled(&forms.peek().text(form, "goal", ""));
                            match goal {
                                Some(goal) => send_form(ws, forms, form, QueryPayload::TeamRunGoal { goal, config: None }),
                                None => forms.write().refuse(form, "Say what the job is."),
                            }
                        },
                    }
                }
            }
            h2 { class: "place-day", "Under way" }
            if now.is_empty() {
                p { class: "place-note", "Nothing. The team starts when you give it a job." }
            }
            ol { class: "strips", "aria-label": "Under way",
                for m in now {
                    MissionStrip { key: "{m.id}", m: m.clone() }
                }
            }
            if !over.is_empty() {
                h2 { class: "place-day", "Ended" }
                ol { class: "strips", "aria-label": "Ended",
                    for m in over.iter().take(over.len() - more).cloned() {
                        MissionStrip { key: "{m.id}", m: m.clone() }
                    }
                    if more > 0 {
                        Slip { kind: "missions", title: "{more} more", tone: Tone::Folded, press: move |_| all.set(true) }
                    }
                }
            }
        }
    }
}

#[component]
fn MissionStrip(m: TeamMissionView) -> Element {
    let ws = use_context::<Sender>();
    let forms = use_context::<Signal<Forms>>();
    let (words, tone) = state(&m);
    let open = OPEN.read().as_deref() == Some(m.id.as_str());
    let form = format!("missions/{}", m.id);
    let trouble = forms.read().trouble(&form);
    let id = m.id.clone();
    let send = {
        let form = form.clone();
        move |payload: QueryPayload| send_form(ws, forms, &form, payload)
    };
    let (pause, stop, go_on) = (send.clone(), send.clone(), send);
    let (id_pause, id_stop, id_on) = (m.id.clone(), m.id.clone(), m.id.clone());
    let stops = matches!(m.phase, TeamMissionPhase::Executing | TeamMissionPhase::Paused | TeamMissionPhase::AwaitingApproval);
    rsx! {
        Slip {
            kind: "mission", title: goal_title(&m.goal), amount: progress(&m), status: words, tone, open,
            press: move |_| *OPEN.write() = if open { None } else { Some(id.clone()) },
            div { class: "page", div { class: "page-main",
                if m.goal.trim().contains('\n') {
                    p { class: "said", {shown(&m.goal)} }
                }
                if let Some(why) = &m.halt_reason {
                    p { {visible(why).into_owned()} }
                }
                if m.verify_attempts > 0 {
                    p { "This is attempt {m.verify_attempts + 1}: the check at the end sent it back." }
                }
                PairRows { pairs: vec![("lead".into(), m.lead.clone())] }
                if m.steps.is_empty() {
                    p { class: "quiet", "The plan isn't there yet." }
                } else {
                    h3 { "Steps" }
                    StepsDrawing { steps: m.steps.clone() }
                    PairRows { pairs: m.steps.iter().map(step).collect::<Vec<_>>() }
                }
            } }
            if stops {
                div { class: "foot plain",
                    // Said until it has happened.
                    if let Some(words) = forms.read().notice(&form).filter(|_| m.phase == TeamMissionPhase::Executing) {
                        p { class: "warning", role: "status", "{words}" }
                    }
                    Trouble { why: trouble }
                    div { class: "answers",
                        match m.phase {
                            TeamMissionPhase::AwaitingApproval => rsx! { a { href: "#line", "Read it and answer on the Line" } },
                            TeamMissionPhase::Paused => rsx! {
                                Act { words: "Go on", first: true, on: move |_| go_on(QueryPayload::ResumeTeamMission { mission_id: id_on.clone() }) }
                            },
                            // The daemon stops only a mission that runs.
                            _ => rsx! {
                                Act { words: "Pause", on: move |_| pause(QueryPayload::PauseTeamMission { mission_id: id_pause.clone() }) }
                                Act { words: "Stop", sure: "Yes, stop the mission", on: move |_| stop(QueryPayload::AbortTeamMission { mission_id: id_stop.clone() }) }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mission(id: &str, phase: TeamMissionPhase) -> TeamMissionView {
        TeamMissionView {
            id: id.into(), goal: "goal".into(), lead: "coordinator".into(), phase, pending_gate: None, halt_reason: None,
            verify_attempts: 0, progress: 0, steps: vec![],
        }
    }

    #[test]
    fn what_waits_comes_first_and_only_that_is_yellow() {
        let all = [
            mission("paused", TeamMissionPhase::Paused),
            mission("done", TeamMissionPhase::Done),
            mission("works", TeamMissionPhase::Executing),
            mission("waits", TeamMissionPhase::AwaitingApproval),
        ];
        let ids: Vec<_> = under_way(&all).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["waits", "works", "paused"]);
        assert_eq!(all.iter().filter(|m| state(m).1 == Tone::Needs).count(), 1);
    }

    #[test]
    fn a_step_says_who_does_it_and_after_what() {
        let mut s = TeamStepView {
            label: String::new(), state: TeamStepState::Pending, step_id: "check".into(), member: "writer".into(), kind: "gate".into(),
            deps: vec!["draft".into(), "facts".into()],
        };
        assert_eq!(step(&s), ("to do".into(), "check, checked by writer, after draft and facts".into()));
        s.deps.push("budget".into());
        assert!(step(&s).1.ends_with("after draft, facts and budget"));
        s.kind = "delegate".into();
        s.deps.clear();
        s.state = TeamStepState::Done;
        assert_eq!(step(&s).1, "check, by writer");
        let mut m = mission("a", TeamMissionPhase::Executing);
        assert_eq!(progress(&m), "");
        m.steps = vec![s];
        assert_eq!(progress(&m), "1 of 1 step");
    }

    #[test]
    fn upsert_replaces_an_existing_mission_by_id() {
        let mut missions = vec![TeamMissionView { progress: 10, ..mission("m1", TeamMissionPhase::Executing) }, TeamMissionView { progress: 50, ..mission("m2", TeamMissionPhase::Executing) }];
        upsert_mission_view(&mut missions, TeamMissionView { progress: 30, ..mission("m1", TeamMissionPhase::Executing) });
        assert_eq!(missions.len(), 2, "no duplicate inserted");
        assert_eq!(missions[0].progress, 30);
        assert_eq!(missions[1].progress, 50, "m2 untouched");
    }

    #[test]
    fn upsert_puts_an_unseen_mission_first() {
        let mut missions = vec![TeamMissionView { progress: 10, ..mission("m1", TeamMissionPhase::Executing) }];
        upsert_mission_view(&mut missions, TeamMissionView { progress: 0, ..mission("m2", TeamMissionPhase::Executing) });
        assert_eq!(missions.len(), 2);
        assert_eq!(missions[0].id, "m2");
    }

    #[test]
    fn running_step_indices_finds_the_running_positions() {
        let mut v = TeamMissionView { progress: 10, ..mission("m1", TeamMissionPhase::Executing) };
        v.steps = vec![
            TeamStepView {
                label: "a".into(),
                state: TeamStepState::Done,
                step_id: "a".into(),
                member: "m".into(),
                kind: "delegate".into(),
                deps: vec![],
            },
            TeamStepView {
                label: "b".into(),
                state: TeamStepState::Running,
                step_id: "b".into(),
                member: "m".into(),
                kind: "delegate".into(),
                deps: vec!["a".into()],
            },
            TeamStepView {
                label: "c".into(),
                state: TeamStepState::Pending,
                step_id: "c".into(),
                member: "m".into(),
                kind: "delegate".into(),
                deps: vec!["b".into()],
            },
        ];
        let indices = running_step_indices(&v);
        assert_eq!(indices, [1].into_iter().collect());
    }

    #[test]
    fn apply_running_overlay_marks_a_still_pending_step_running() {
        let mut v = TeamMissionView { progress: 0, ..mission("m1", TeamMissionPhase::Executing) };
        v.steps = vec![TeamStepView {
            label: "a".into(),
            state: TeamStepState::Pending,
            step_id: "a".into(),
            member: "m".into(),
            kind: "delegate".into(),
            deps: vec![],
        }];
        let mut views = vec![v];
        let mut overlay: HashMap<String, HashSet<usize>> =
            [("m1".to_string(), [0usize].into_iter().collect())].into_iter().collect();
        apply_running_overlay(&mut views, &mut overlay);
        assert_eq!(views[0].steps[0].state, TeamStepState::Running);
        assert!(overlay.contains_key("m1"), "still tracked -- still pending after overlay applied");
    }

    #[test]
    fn apply_running_overlay_prunes_a_resolved_step_and_does_not_downgrade_it() {
        // The fresh poll already shows this step Done -- the overlay must
        // NOT downgrade it back to Running, and must stop tracking it.
        let mut v = TeamMissionView { progress: 100, ..mission("m1", TeamMissionPhase::Executing) };
        v.steps = vec![TeamStepView {
            label: "a".into(),
            state: TeamStepState::Done,
            step_id: "a".into(),
            member: "m".into(),
            kind: "delegate".into(),
            deps: vec![],
        }];
        let mut views = vec![v];
        let mut overlay: HashMap<String, HashSet<usize>> =
            [("m1".to_string(), [0usize].into_iter().collect())].into_iter().collect();
        apply_running_overlay(&mut views, &mut overlay);
        assert_eq!(views[0].steps[0].state, TeamStepState::Done, "checkpoint wins, not overwritten");
        assert!(!overlay.contains_key("m1"), "pruned once resolved");
    }
}

//! What the assistant can do: its skills, how well they work, and the ones it
//! suggests.

use aivyx_ipc::protocol::{FrontendMessage, PersonaProposalSummary, QueryPayload, SkillAuthorOp, SkillView};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::Sender;
use crate::character_view::{AgentsState, SuggestionStrip, author, proposals_query, skill_pairs};
use crate::slip::{Pairs, Slip, Tone};

#[derive(Clone, Default, PartialEq)]
pub struct SkillsState {
    pub skills: Vec<SkillView>,
    pub loaded: bool,
    pub notice: Option<(bool, String)>,
    /// The skill that is being written. It stays until it was saved.
    draft: Draft,
    sending: bool,
}

#[derive(Clone, Default, PartialEq)]
struct Draft {
    name: String,
    trigger: String,
    procedure: String,
}

impl SkillsState {
    pub fn taught(&mut self, result: Result<(), String>) {
        self.sending = false;
        self.notice = Some(match result {
            Ok(()) => {
                let name = std::mem::take(&mut self.draft).name;
                (true, format!("It knows {} now.", name.trim()))
            }
            Err(why) => (false, why),
        });
    }

    pub fn forgotten(&mut self, name: &str, result: Result<bool, String>) {
        self.notice = Some(match result {
            Ok(true) => {
                self.skills.retain(|s| s.skill.name != name);
                (true, format!("{name} is forgotten."))
            }
            Ok(false) => (false, format!("There is no skill {name} any more.")),
            Err(why) => (false, why),
        });
    }

    /// The daemon is new or back: what it was sent before, it won't answer.
    pub fn connected(&mut self) {
        self.sending = false;
    }
}

fn skills_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-skills".into(), payload: QueryPayload::GetSkills }
}

/// The new skill, or what is missing.
fn teach(d: &Draft, known: &[SkillView]) -> Result<FrontendMessage, String> {
    let [name, trigger, procedure] = [&d.name, &d.trigger, &d.procedure].map(|t| t.trim().to_string());
    if name.is_empty() || trigger.is_empty() || procedure.is_empty() {
        return Err("Fill in all three: the name, when to use it, and what to do.".into());
    }
    if known.iter().any(|v| v.skill.name == name) {
        return Err(format!("It has a skill called {name} already. Choose another name, or have it forget that one first."));
    }
    Ok(FrontendMessage::AuthorSkill { id: format!("mc-skill-teach-{name}"), op: SkillAuthorOp::Teach, name, trigger: Some(trigger), procedure: Some(procedure) })
}

/// How a skill does, from how the replies that used it went.
fn does(v: &SkillView) -> &'static str {
    match v.samples {
        0 => "not judged yet",
        _ if v.ewma_score > 0.0 => "helps",
        _ if v.ewma_score < 0.0 => "doesn't help",
        _ => "makes no difference",
    }
}

fn times(n: u32) -> String {
    match n {
        0 => "never used".into(),
        1 => "used once".into(),
        n => format!("used {n} times"),
    }
}

/// The most helpful first, and those nothing is known about last.
fn by_use(mut skills: Vec<SkillView>) -> Vec<SkillView> {
    skills.sort_by(|a, b| (a.samples == 0).cmp(&(b.samples == 0)).then(b.ewma_score.total_cmp(&a.ewma_score)));
    skills
}

#[derive(Clone, PartialEq)]
enum Opened {
    Suggestion(String),
    Skill(String),
    New,
}

#[component]
pub fn SkillsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut skills = use_context::<Signal<SkillsState>>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| {
        skills.write().notice = None;
        agents.write().notice = None;
    });
    // An approved suggestion is a new skill, so ask again when one was answered.
    let tick = use_memo(move || agents.read().refresh_tick);
    use_effect(move || {
        let _ = tick();
        ws.send(skills_query());
        ws.send(proposals_query());
    });
    let mut toggle = move |what: Opened| {
        let next = if open.peek().as_ref() == Some(&what) { None } else { Some(what) };
        open.set(next);
    };
    let is = move |what: Opened| open.read().as_ref() == Some(&what);

    let s = skills.read().clone();
    let suggested: Vec<PersonaProposalSummary> = agents.read().proposals.iter().filter(|p| p.category == "LearnedSkill").cloned().collect();
    let answered = agents.read().notice.clone();
    rsx! {
        section { class: "place",
            for (ok, text) in [s.notice.clone(), answered].into_iter().flatten() {
                p { class: if ok { "notice" } else { "notice err" }, role: "status", {visible(&text).into_owned()} }
            }
            if !suggested.is_empty() {
                h2 { class: "place-day", "Suggested to you" }
                ol { class: "strips", "aria-label": "Suggested to you",
                    for p in suggested {
                        SuggestionStrip {
                            key: "{p.id}", open: is(Opened::Suggestion(p.id.clone())),
                            press: { let id = p.id.clone(); move |_| toggle(Opened::Suggestion(id.clone())) },
                            p: p.clone(),
                        }
                    }
                }
            }
            h2 { class: "place-day", "What it can do" }
            if !s.loaded {
                p { class: "place-note", "Loading." }
            } else if s.skills.is_empty() {
                p { class: "place-note", "No skills yet. Teach it one here or in the conversation. With [skill_authoring] in your settings file, it suggests its own." }
            }
            ol { class: "strips", "aria-label": "What it can do",
                for v in by_use(s.skills) {
                    SkillStrip {
                        key: "{v.skill.name}", open: is(Opened::Skill(v.skill.name.clone())),
                        press: { let name = v.skill.name.clone(); move |_| toggle(Opened::Skill(name.clone())) },
                        v: v.clone(),
                    }
                }
                Slip {
                    kind: "new", title: "Teach it a skill", status: if s.draft == Draft::default() { "" } else { "Not saved" }, tone: Tone::Folded,
                    open: is(Opened::New), press: move |_| toggle(Opened::New),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        div { class: "field-row",
                            label { r#for: "skill-name", "Name" }
                            input { id: "skill-name", class: "input", placeholder: "weekly-letter", value: "{s.draft.name}", oninput: move |e| skills.write().draft.name = e.value() }
                        }
                        div { class: "field-row",
                            label { r#for: "skill-when", "When to use it" }
                            input { id: "skill-when", class: "input", placeholder: "When I ask for a letter about my week", value: "{s.draft.trigger}", oninput: move |e| skills.write().draft.trigger = e.value() }
                        }
                        div { class: "field-row",
                            label { r#for: "skill-does", "What to do" }
                            textarea { id: "skill-does", class: "input", rows: "5", placeholder: "Read my notes from this week. Sum them up in five sentences.", value: "{s.draft.procedure}", oninput: move |e| skills.write().draft.procedure = e.value() }
                        }
                        div { class: "answers",
                            button {
                                class: "answer first", disabled: s.sending,
                                onclick: move |_| {
                                    let mut s = skills.write();
                                    match teach(&s.draft, &s.skills) {
                                        Ok(message) => {
                                            s.sending = true;
                                            ws.send(message);
                                            ws.send(skills_query());
                                        }
                                        Err(missing) => s.notice = Some((false, missing)),
                                    }
                                },
                                "Save"
                            }
                        }
                    } } }
                }
            }
        }
    }
}

#[component]
fn SkillStrip(v: SkillView, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut sure = use_signal(|| false);
    let mut pairs = skill_pairs(&v.skill);
    pairs.push(("written by".into(), format!("{}, version {}", author(&v.skill), v.skill.version)));
    if v.samples > 0 {
        let from = if v.samples == 1 { "one reply".to_string() } else { format!("{} replies", v.samples) };
        pairs.push(("judged".into(), format!("From {from}: it {}.", does(&v))));
    }
    let name = v.skill.name.clone();
    rsx! {
        Slip {
            kind: "skill", title: v.skill.name.clone(), amount: times(v.invocations), status: does(&v), tone: Tone::There, open, press,
            Pairs { pairs }
            div { class: "foot plain", div { class: "answers",
                button {
                    class: "answer",
                    onclick: move |_| {
                        if sure() {
                            ws.send(FrontendMessage::ForgetSkill { id: format!("mc-skill-forget-{name}"), name: name.clone() });
                        }
                        sure.toggle();
                    },
                    if sure() { "Yes, forget it" } else { "Forget it" }
                }
                if sure() {
                    button { class: "answer", onclick: move |_| sure.set(false), "Keep it" }
                }
            } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_ipc::persona::LearnedSkill;

    fn view(name: &str, samples: u32, ewma_score: f32) -> SkillView {
        SkillView { skill: LearnedSkill { name: name.into(), ..Default::default() }, ewma_score, samples, invocations: samples }
    }

    #[test]
    fn helpful_skills_come_first_and_unknown_ones_last() {
        let order: Vec<_> = by_use(vec![view("new", 0, 0.0), view("bad", 3, -1.0), view("good", 3, 2.0)]).iter().map(|v| (v.skill.name.clone(), does(v))).collect();
        assert_eq!(order, [("good".into(), "helps"), ("bad".into(), "doesn't help"), ("new".into(), "not judged yet")]);
        assert_eq!((times(0), times(1), times(7)), ("never used".into(), "used once".into(), "used 7 times".into()));
    }

    #[test]
    fn a_skill_that_could_not_be_saved_is_still_in_the_form() {
        let draft = Draft { name: " letter ".into(), trigger: "Fridays".into(), procedure: "Write.".into() };
        let mut s = SkillsState { draft: draft.clone(), sending: true, ..Default::default() };
        s.taught(Err("there is one already".into()));
        assert!(s.draft == draft && !s.sending);
        s.taught(Ok(()));
        assert!(s.draft == Draft::default());
        assert_eq!(s.notice, Some((true, "It knows letter now.".into())));
        assert!(teach(&Draft { trigger: " ".into(), ..draft.clone() }, &[]).is_err());
        assert!(teach(&draft, &[view("letters", 0, 0.0)]).is_ok());
        assert!(teach(&draft, &[view("letter", 0, 0.0)]).is_err_and(|why| why.contains("letter already")));
    }

    #[test]
    fn a_skill_stays_when_forgetting_it_failed() {
        let mut s = SkillsState { skills: vec![view("a", 0, 0.0)], ..Default::default() };
        s.forgotten("a", Err("no store".into()));
        assert_eq!((s.skills.len(), s.notice.clone()), (1, Some((false, "no store".into()))));
        s.forgotten("a", Ok(true));
        assert!(s.skills.is_empty());
    }
}

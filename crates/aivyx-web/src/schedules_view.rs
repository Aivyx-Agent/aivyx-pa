//! What the assistant does at set times: routines, and looks back at its own
//! work. A routine the assistant suggested runs only once the operator lets it.

use aivyx_ipc::briefing::routine_words;
use aivyx_ipc::protocol::{FrontendMessage, QueryPayload, ReflectionScheduleConfigView, ScheduleView};
use dioxus::prelude::*;

use crate::form::{Act, FormCheck, FormFoot, FormText, Forms, Trouble, filled, is_yes, number, send_form};
use crate::settings_view::RestartNote;
use crate::slip::{PairRows, Slip, Tone, sentence, shown};
use crate::when::{When, WhenRows, words};
use crate::{Dashboard, Sender, rel_time, until_time};

const NEW: &str = "routines/new";
const NEW_LOOK: &str = "routines/new-look-back";
const DAY_SECS: u64 = 86_400;

pub fn schedules_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-schedules".into(), payload: QueryPayload::GetSchedules }
}

pub fn look_backs_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-reflection-configs".into(), payload: QueryPayload::GetReflectionScheduleConfigs }
}

/// Suggested by the assistant, and never let run.
fn waits(s: &ScheduleView) -> bool {
    s.created_by == "agent" && !s.enabled && s.last_fired_unix_ms.is_none()
}

pub fn waiting(schedules: &[ScheduleView]) -> usize {
    schedules.iter().filter(|s| waits(s)).count()
}

/// Those that run by when they run next, then those that rest by name.
fn in_order(schedules: &[ScheduleView]) -> Vec<ScheduleView> {
    let mut v: Vec<_> = schedules.iter().filter(|s| !waits(s)).cloned().collect();
    v.sort_by_key(|s| (!s.enabled, s.next_fire_unix_ms.filter(|_| s.enabled).unwrap_or(u64::MAX), s.name.clone()));
    v
}

fn made_by(created_by: &str) -> &'static str {
    match created_by {
        "agent" => "your assistant",
        "config" => "aivyx-pa.toml",
        _ => "you",
    }
}

#[component]
pub fn SchedulesPanel() -> Element {
    let ws = use_context::<Sender>();
    let dashboard = use_context::<Signal<Dashboard>>();
    let forms = use_context::<Signal<Forms>>();
    let mut open = use_signal(|| None::<String>);
    use_hook(|| {
        ws.send(schedules_query());
        ws.send(look_backs_query());
    });
    let mut toggle = move |id: String| {
        let next = if open.peek().as_deref() == Some(id.as_str()) { None } else { Some(id) };
        open.set(next);
    };
    let is = move |id: &str| open.read().as_deref() == Some(id);
    let all = dashboard.read().schedules.clone();
    let suggested: Vec<_> = all.iter().filter(|s| waits(s)).cloned().collect();
    let routines = in_order(&all);
    let look_backs = dashboard.read().reflection_schedules.clone();
    rsx! {
        section { class: "place",
            RestartNote { due: forms.read().restart_required }
            if !suggested.is_empty() {
                h2 { class: "place-day", "Suggested by your assistant" }
                ol { class: "strips held", "aria-label": "Suggested by your assistant",
                    for s in suggested {
                        RoutineStrip { key: "{s.schedule_id}", s: s.clone(), open: is(&s.schedule_id), press: toggle }
                    }
                }
            }
            h2 { class: "place-day", "Routines" }
            if routines.is_empty() {
                p { class: "place-note", "None yet. Add one here, or ask your assistant to do something at a set time." }
            }
            ol { class: "strips", "aria-label": "Routines",
                for s in routines {
                    RoutineStrip { key: "{s.schedule_id}", s: s.clone(), open: is(&s.schedule_id), press: toggle }
                }
                Slip { kind: "new", title: "Add a routine", tone: Tone::Folded, open: is(NEW), press: move |_| toggle(NEW.into()), NewRoutine {} }
            }
            h2 { class: "place-day", "Looking back" }
            p { class: "place-note", "Now and then it reads over what it did, and suggests what to remember or do better. You decide what stays." }
            ol { class: "strips", "aria-label": "Looking back",
                for l in look_backs {
                    LookBack { key: "{l.name}", l: l.clone(), open: is(&format!("look {}", l.name)), press: toggle }
                }
                Slip { kind: "new", title: "Add a time to look back", tone: Tone::Folded, open: is(NEW_LOOK), press: move |_| toggle(NEW_LOOK.into()), LookBackForm {} }
            }
        }
    }
}

#[component]
fn RoutineStrip(s: ScheduleView, open: bool, press: EventHandler<String>) -> Element {
    let ws = use_context::<Sender>();
    let mut forms = use_context::<Signal<Forms>>();
    let form = format!("routines/{}", s.schedule_id);
    let held = waits(&s);
    let own = s.created_by != "config";
    let status = match (held, s.enabled, s.next_fire_unix_ms) {
        (true, ..) => "waits for you".to_string(),
        (_, false, _) => "paused".into(),
        (_, _, Some(next)) => format!("next {}", until_time(next)),
        _ => "never again".into(),
    };
    let update = {
        let (id, form) = (s.schedule_id.clone(), form.clone());
        move |enabled: Option<bool>, cron: Option<String>, prompt: Option<String>| {
            // Letting it run and pausing it leave what is typed alone.
            let form = if enabled.is_some() { format!("{form}/run") } else { form.clone() };
            let sent = forms.write().sending(&form);
            ws.send(FrontendMessage::UpdateSchedule { id: sent, schedule_id: id.clone(), enabled, cron, prompt });
        }
    };
    let remove = {
        let (id, form) = (s.schedule_id.clone(), form.clone());
        move |_| {
            let sent = forms.write().sending(&form);
            ws.send(FrontendMessage::DeleteSchedule { id: sent, schedule_id: id.clone() });
        }
    };
    let save = {
        let (s, form, mut update) = (s.clone(), form.clone(), update.clone());
        move |_| {
            let cron = When::of(&s.cron).cron(&forms.peek(), &form);
            let prompt = forms.peek().text(&form, "prompt", &s.prompt).trim().to_string();
            match cron {
                Err(why) => forms.write().refuse(&form, why),
                Ok(_) if prompt.is_empty() && !s.prompt.is_empty() => forms.write().refuse(&form, "Say what it should do."),
                Ok(cron) => update(None, (cron != s.cron).then_some(cron), (prompt != s.prompt).then_some(prompt)),
            }
        }
    };
    let (mut run, id) = (update, s.schedule_id.clone());
    let enabled = s.enabled;
    let mut facts = vec![("made by".to_string(), made_by(&s.created_by).to_string())];
    facts.push(("last ran".into(), s.last_fired_unix_ms.map_or("never".into(), rel_time)));
    if !own || held {
        facts.insert(0, ("when".into(), words(&s.cron)));
    }
    rsx! {
        Slip {
            kind: "routine", title: routine_words(&s.name), amount: sentence(&words(&s.cron)), status, tone: if held { Tone::Needs } else { Tone::There },
            open, press: move |_| press.call(id.clone()),
            div { class: "page", div { class: "page-main",
                PairRows { pairs: facts }
                if own && !held {
                    div { class: "form",
                        if !s.prompt.is_empty() {
                            FormText { form: form.clone(), field: "prompt", label: "What it does", lines: 3, saved: s.prompt.clone() }
                        }
                        WhenRows { form: form.clone(), cron: s.cron.clone() }
                    }
                } else {
                    if !s.prompt.is_empty() {
                        h3 { "What it does" }
                        p { {shown(&s.prompt)} }
                    }
                    if !own {
                        p { class: "remark", "It is written in aivyx-pa.toml. Change or remove it there; here you can pause it." }
                    }
                }
            } }
            if own && !held {
                FormFoot { form: form.clone(), on_save: save,
                    Act { words: if enabled { "Pause" } else { "Go on" }, on: move |_| run(Some(!enabled), None, None) }
                    Act { words: "Remove it", sure: "Yes, remove it", on: remove }
                }
            } else {
                div { class: if held { "foot" } else { "foot plain" },
                    Trouble { why: forms.read().trouble(&form) }
                    div { class: "answers",
                        if held {
                            Act { words: "Let it run", first: true, on: move |_| run(Some(true), None, None) }
                            Act { words: "Remove it", sure: "Yes, remove it", on: remove }
                        } else {
                            Act { words: if enabled { "Pause" } else { "Go on" }, on: move |_| run(Some(!enabled), None, None) }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn NewRoutine() -> Element {
    let ws = use_context::<Sender>();
    let mut forms = use_context::<Signal<Forms>>();
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            FormText { form: NEW, field: "name", label: "Name", example: "water-the-plants" }
            FormText { form: NEW, field: "prompt", label: "What it does", lines: 3, example: "Look at the weather and tell me if the garden needs water." }
            WhenRows { form: NEW }
            FormCheck { form: NEW, field: "on", label: "Start it right away", saved: true }
        } } }
        FormFoot {
            form: NEW, save: "Add it",
            on_save: move |_| {
                let f = forms.peek().clone();
                let (name, prompt, cron) = (filled(&f.text(NEW, "name", "")), filled(&f.text(NEW, "prompt", "")), When::of("").cron(&f, NEW));
                match (name, prompt, cron) {
                    (Some(name), Some(prompt), Ok(cron)) => {
                        let id = forms.write().sending(NEW);
                        ws.send(FrontendMessage::CreateSchedule { id, name, cron, prompt, enabled: is_yes(&f, NEW, "on", true) });
                    }
                    (_, _, Err(why)) => forms.write().refuse(NEW, why),
                    _ => forms.write().refuse(NEW, "It needs a name, and what it should do."),
                }
            },
        }
    }
}

/// `the last day`, `the last 3 days`, `the last 5 hours`.
fn span(secs: u64) -> String {
    match secs {
        DAY_SECS => "the last day".into(),
        s if s % DAY_SECS == 0 => format!("the last {} days", s / DAY_SECS),
        3_600 => "the last hour".into(),
        s if s % 3_600 == 0 => format!("the last {} hours", s / 3_600),
        s => format!("the last {} minutes", s / 60),
    }
}

/// Hours as they are typed. One that isn't whole, from the file, keeps its fraction.
fn hours(secs: u64) -> String {
    if secs % 3_600 == 0 { (secs / 3_600).to_string() } else { format!("{:.2}", secs as f64 / 3_600.0) }
}

#[component]
fn LookBack(l: ReflectionScheduleConfigView, open: bool, press: EventHandler<String>) -> Element {
    let id = format!("look {}", l.name);
    rsx! {
        Slip {
            kind: "look back", title: "Looks back over {span(l.lookback_window_secs)}", amount: sentence(&words(&l.cron)), status: if l.enabled { "on" } else { "off" },
            tone: Tone::There, open, press: move |_| press.call(id.clone()),
            LookBackForm { l: l.clone() }
        }
    }
}

/// Changes `l`, or adds one.
#[component]
fn LookBackForm(#[props(default)] l: Option<ReflectionScheduleConfigView>) -> Element {
    let ws = use_context::<Sender>();
    let mut forms = use_context::<Signal<Forms>>();
    let is_new = l.is_none();
    let was = l.unwrap_or(ReflectionScheduleConfigView { name: String::new(), cron: String::new(), lookback_window_secs: DAY_SECS, enabled: true });
    let form = if is_new { NEW_LOOK.to_string() } else { format!("routines/look-back/{}", was.name) };
    let save = {
        let (was, form) = (was.clone(), form.clone());
        move |_| {
            let f = forms.peek().clone();
            let typed = f.text(&form, "hours", &hours(was.lookback_window_secs));
            let secs = if typed == hours(was.lookback_window_secs) {
                Ok(was.lookback_window_secs)
            } else {
                number(&typed, "How far it looks back").and_then(|h| if h == 0 { Err("It has to look back at least an hour.".into()) } else { Ok(h.saturating_mul(3_600)) })
            };
            let name = if is_new { filled(&f.text(&form, "name", "")).ok_or("It needs a name.".to_string()) } else { Ok(was.name.clone()) };
            let all = name.and_then(|name| Ok((name, When::of(&was.cron).cron(&f, &form)?, secs?)));
            match all {
                Ok((name, cron, lookback_window_secs)) => {
                    let enabled = is_yes(&f, &form, "on", was.enabled);
                    send_form(ws, forms, &form, QueryPayload::SetReflectionSchedule { name, cron, lookback_window_secs, enabled });
                }
                Err(why) => forms.write().refuse(&form, why),
            }
        }
    };
    let (name, gone) = (was.name.clone(), form.clone());
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            if is_new {
                FormText { form: form.clone(), field: "name", label: "Name", example: "every-evening" }
            }
            FormText { form: form.clone(), field: "hours", label: "Looks back", saved: hours(was.lookback_window_secs), help: "In hours." }
            WhenRows { form: form.clone(), cron: was.cron.clone() }
            FormCheck { form: form.clone(), field: "on", label: "It is on", saved: was.enabled }
        } } }
        FormFoot { form: form.clone(), save: if is_new { "Add it" } else { "Save" }, on_save: save,
            if !is_new {
                Act { words: "Remove it", sure: "Yes, remove it", on: move |_| send_form(ws, forms, &gone, QueryPayload::DeleteReflectionSchedule { name: name.clone() }) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routine(name: &str, by: &str, enabled: bool, last: Option<u64>, next: Option<u64>) -> ScheduleView {
        ScheduleView {
            name: name.into(), cron: "0 0 7 * * *".into(), role: "default".into(), enabled, last_fired_unix_ms: last, next_fire_unix_ms: next,
            schedule_id: name.into(), created_by: by.into(), prompt: "p".into(),
        }
    }

    #[test]
    fn only_a_suggestion_that_never_ran_waits() {
        let all = [
            routine("suggested", "agent", false, None, None),
            routine("paused", "agent", false, Some(1), None),
            routine("mine", "operator", false, None, None),
            routine("later", "agent", true, None, Some(20)),
            routine("soon", "config", true, None, Some(10)),
        ];
        assert_eq!(waiting(&all), 1);
        let names: Vec<_> = in_order(&all).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["soon", "later", "mine", "paused"]);
    }

    #[test]
    fn a_span_reads_as_words() {
        assert_eq!([span(86_400), span(172_800), span(3_600), span(18_000), span(5_400)], ["the last day", "the last 2 days", "the last hour", "the last 5 hours", "the last 90 minutes"]);
        assert_eq!((hours(86_400), hours(5_400)), ("24".into(), "1.50".into()));
    }
}

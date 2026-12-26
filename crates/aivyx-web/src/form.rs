//! What the forms on a strip's page are made of, and what is typed in the
//! forms of the Line's other pages.

use std::collections::HashMap;

use aivyx_ipc::protocol::{DaemonEnvelope, FrontendMessage, QueryPayload, QueryResponsePayload};
use dioxus::prelude::*;

use crate::Sender;

/// A named line of text, or several lines when `lines` is more than one.
#[component]
pub fn TextRow(
    id: String,
    label: String,
    value: String,
    #[props(default)] example: String,
    #[props(default)] help: String,
    #[props(default = 1)] lines: usize,
    #[props(default = "text".to_string())] kind: String,
    on: EventHandler<String>,
) -> Element {
    let described = (!help.is_empty()).then(|| format!("{id}-help"));
    rsx! {
        div { class: "field-row",
            label { r#for: "{id}", "{label}" }
            div {
                if lines > 1 {
                    textarea {
                        id: "{id}", class: "input", rows: "{(value.lines().count() + 1).clamp(lines, 12)}", placeholder: "{example}",
                        "aria-describedby": described.clone(), value: "{value}", oninput: move |e| on.call(e.value()),
                    }
                } else {
                    input {
                        id: "{id}", class: "input", r#type: "{kind}", placeholder: "{example}", autocomplete: if kind == "password" { "new-password" } else { "off" },
                        "aria-describedby": described.clone(), value: "{value}", oninput: move |e| on.call(e.value()),
                    }
                }
                if let Some(id) = described {
                    p { id: "{id}", class: "remark", "{help}" }
                }
            }
        }
    }
}

/// A switch with its words beside it.
#[component]
pub fn CheckRow(id: String, label: String, checked: bool, on: EventHandler<bool>) -> Element {
    rsx! {
        label { class: "check", r#for: "{id}",
            input { id: "{id}", r#type: "checkbox", checked, onchange: move |e| on.call(e.checked()) }
            span { "{label}" }
        }
    }
}

/// One of a few things to choose from.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub name: String,
    pub about: String,
}

pub fn choice(value: &str, name: &str, about: &str) -> Choice {
    Choice { value: value.into(), name: name.into(), about: about.into() }
}

#[component]
pub fn Choices(name: String, label: String, chosen: String, choices: Vec<Choice>, on: EventHandler<String>) -> Element {
    rsx! {
        fieldset { class: "choices",
            legend { class: "visually-hidden", "{label}" }
            for c in choices {
                label { key: "{c.value}",
                    input { r#type: "radio", name: "{name}", value: "{c.value}", checked: c.value == chosen, onchange: { let value = c.value.clone(); move |_| on.call(value.clone()) } }
                    span { strong { "{c.name}" } if !c.about.is_empty() { span { "{c.about}" } } }
                }
            }
        }
    }
}

/// Why something was refused.
#[component]
pub fn Trouble(why: Option<String>) -> Element {
    rsx! {
        if let Some(why) = why {
            p { class: "warning trouble", role: "alert", {crate::slip::shown(&why)} }
        }
    }
}

/// Under a form: save, or put it back. With `sure`, saving asks once more, and
/// `sure` is the reason to look twice and the words of the yes.
#[component]
pub fn SaveFoot(
    changed: bool,
    busy: bool,
    #[props(default)] trouble: Option<String>,
    #[props(default)] sure: Option<(String, String)>,
    #[props(default = "Save".to_string())] save: String,
    #[props(default = "Saving".to_string())] saving: String,
    on_save: EventHandler<()>,
    on_back: EventHandler<()>,
    children: Element,
) -> Element {
    let mut asked = use_signal(|| None::<(String, String)>);
    // A yes counts for the choice it was asked about, and for no other.
    let asking = asked().filter(|a| sure.as_ref() == Some(a));
    rsx! {
        div { class: "foot plain",
            Trouble { why: trouble }
            if let Some((why, _)) = &asking {
                p { class: "warning", role: "alert", "{why}" }
            }
            div { class: "answers",
                if let Some((_, yes)) = &asking {
                    button { class: "answer first", disabled: busy, onclick: move |_| { asked.set(None); on_save.call(()); }, "{yes}" }
                    button { class: "answer", onclick: move |_| asked.set(None), "No, leave it" }
                } else {
                    button {
                        class: "answer first", disabled: !changed || busy,
                        onclick: move |_| match &sure {
                            Some(question) => asked.set(Some(question.clone())),
                            None => on_save.call(()),
                        },
                        if busy { "{saving}" } else { "{save}" }
                    }
                    if changed {
                        button { class: "answer", disabled: busy, onclick: move |_| on_back.call(()), "Put it back" }
                    }
                    {children}
                }
            }
        }
    }
}

/// The start of the id of every message that a form sends.
const SENT: &str = "form:";

/// What is typed on the Line's other pages and not saved yet, what is on its
/// way, and what was refused. A form has a path, such as `board/new-task`, and
/// its fields are under it, so `board` means everything on that page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Forms {
    typed: HashMap<String, String>,
    sent: Vec<String>,
    trouble: Option<(String, String)>,
    notice: Option<(String, String)>,
    /// Something was saved that the daemon reads when it starts.
    pub restart_required: bool,
}

fn under(path: &str, form: &str) -> bool {
    path.strip_prefix(form).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Forms {
    /// What a field says: what was typed, or else what is saved.
    pub fn text(&self, form: &str, field: &str, saved: &str) -> String {
        self.typed.get(&format!("{form}/{field}")).cloned().unwrap_or_else(|| saved.to_string())
    }

    pub fn put(&mut self, form: &str, field: &str, text: String, saved: &str) {
        self.trouble.take_if(|(f, _)| under(f, form));
        let path = format!("{form}/{field}");
        if text == saved {
            self.typed.remove(&path);
        } else {
            self.typed.insert(path, text);
        }
    }

    pub fn changed(&self, form: &str) -> bool {
        self.typed.keys().any(|path| under(path, form))
    }

    pub fn busy(&self, form: &str) -> bool {
        self.sent.iter().any(|path| under(path, form))
    }

    pub fn trouble(&self, form: &str) -> Option<String> {
        self.trouble.as_ref().filter(|(f, _)| under(f, form)).map(|(_, why)| why.clone())
    }

    pub fn notice(&self, page: &str) -> Option<String> {
        self.notice.as_ref().filter(|(f, _)| under(f, page)).map(|(_, words)| words.clone())
    }

    pub fn back(&mut self, form: &str) {
        self.typed.retain(|path, _| !under(path, form));
        self.trouble.take_if(|(f, _)| under(f, form));
    }

    /// Marks a form as on its way. Returns the id for its message.
    pub fn sending(&mut self, form: &str) -> String {
        self.trouble = None;
        self.notice = None;
        self.sent.push(form.to_string());
        format!("{SENT}{form}")
    }

    /// The form that a message or its answer belongs to.
    pub fn of(id: &str) -> Option<&str> {
        id.strip_prefix(SENT)
    }

    /// The daemon answered. What was typed goes once it is saved, and stays
    /// when it was refused.
    pub fn answered(&mut self, form: &str, result: Result<Option<String>, String>) {
        self.sent.retain(|f| f != form);
        match result {
            Ok(words) => {
                self.typed.retain(|path, _| !under(path, form));
                self.notice = words.map(|w| (form.to_string(), w));
            }
            Err(why) => self.trouble = Some((form.to_string(), why)),
        }
    }

    pub fn refuse(&mut self, form: &str, why: impl Into<String>) {
        self.trouble = Some((form.to_string(), why.into()));
    }

    /// A new connection: the answers to what was sent over the old one are lost.
    pub fn connected(&mut self) {
        self.sent.clear();
    }
}

/// The daemon's answer to something a form sent.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub form: String,
    /// What to say about it, or why it was refused.
    pub result: Result<Option<String>, String>,
    pub restart: bool,
    /// The mission it started.
    pub mission: Option<String>,
}

pub fn answer(env: &DaemonEnvelope) -> Option<Answer> {
    use QueryResponsePayload as P;
    let (id, result) = match env {
        DaemonEnvelope::ScheduleMutated { id, ok, error, .. } => {
            (id, if *ok { Ok(None) } else { Err(error.clone().unwrap_or_else(|| "It wasn't changed.".into())) })
        }
        DaemonEnvelope::QueryResponse { id, payload } => (
            id,
            match payload {
                P::QueryError { message, .. } => Err(message.clone()),
                P::LoopControl { ok: false, message } => Err(message.clone()),
                P::ReminderUpdated { ok: false, .. } => Err("It is no longer waiting.".into()),
                P::TeamMissionPaused { .. } => Ok(Some("It pauses when the step it is on ends.".into())),
                P::TeamMissionAborted { .. } => Ok(Some("It stops when the step it is on ends.".into())),
                P::BoardWoke { .. } => Ok(Some("It wakes in a moment.".into())),
                _ => Ok(None),
            },
        ),
        _ => return None,
    };
    let form = Forms::of(id)?.to_string();
    let payload = if let DaemonEnvelope::QueryResponse { payload, .. } = env { Some(payload) } else { None };
    Some(Answer {
        form,
        result,
        restart: matches!(payload, Some(P::ReflectionScheduleConfigApplied { restart_required: true, .. })),
        mission: if let Some(P::TeamRunStarted { mission_id }) = payload { Some(mission_id.clone()) } else { None },
    })
}

/// Sends what a form asks for.
pub fn send_form(ws: Sender, mut forms: Signal<Forms>, form: &str, payload: QueryPayload) {
    let id = forms.write().sending(form);
    ws.send(FrontendMessage::Query { id, payload });
}

/// A field's id on the page. A name may hold a space, and an id may not.
fn dom_id(form: &str, field: &str) -> String {
    format!("{form}-{field}").chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A line of text in one of the [`Forms`].
#[component]
pub fn FormText(
    form: String,
    field: String,
    label: String,
    #[props(default)] saved: String,
    #[props(default)] example: String,
    #[props(default)] help: String,
    #[props(default = 1)] lines: usize,
    #[props(default = "text".to_string())] kind: String,
) -> Element {
    let mut forms = use_context::<Signal<Forms>>();
    let value = forms.read().text(&form, &field, &saved);
    rsx! {
        TextRow { id: dom_id(&form, &field), label, value, example, help, lines, kind, on: move |v| forms.write().put(&form, &field, v, &saved) }
    }
}

/// A choice from a list, as `(value, words)`.
#[component]
pub fn FormPick(form: String, field: String, label: String, #[props(default)] saved: String, options: Vec<(String, String)>) -> Element {
    let mut forms = use_context::<Signal<Forms>>();
    let value = forms.read().text(&form, &field, &saved);
    let id = dom_id(&form, &field);
    rsx! {
        div { class: "field-row",
            label { r#for: "{id}", "{label}" }
            select {
                id: "{id}", class: "input", onchange: move |e| forms.write().put(&form, &field, e.value(), &saved),
                for (v, words) in options {
                    option { key: "{v}", value: "{v}", selected: v == value, {aivyx_line::visible(&words).into_owned()} }
                }
            }
        }
    }
}

/// A switch. It is typed as `yes` or `no`.
#[component]
pub fn FormCheck(form: String, field: String, label: String, saved: bool) -> Element {
    let mut forms = use_context::<Signal<Forms>>();
    let checked = is_yes(&forms.read(), &form, &field, saved);
    rsx! {
        CheckRow { id: dom_id(&form, &field), label, checked, on: move |v| forms.write().put(&form, &field, yes_no(v).into(), yes_no(saved)) }
    }
}

fn yes_no(v: bool) -> &'static str {
    if v { "yes" } else { "no" }
}

pub fn is_yes(forms: &Forms, form: &str, field: &str, saved: bool) -> bool {
    forms.text(form, field, yes_no(saved)) == "yes"
}

/// Under one of the [`Forms`].
#[component]
pub fn FormFoot(
    form: String,
    #[props(default = "Save".to_string())] save: String,
    #[props(default = "Saving".to_string())] saving: String,
    on_save: EventHandler<()>,
    children: Element,
) -> Element {
    let mut forms = use_context::<Signal<Forms>>();
    let f = forms.read();
    rsx! {
        SaveFoot {
            changed: f.changed(&form), busy: f.busy(&form), trouble: f.trouble(&form), save, saving,
            on_save, on_back: move |_| forms.write().back(&form),
            {children}
        }
    }
}

/// Something to do with a strip. With `sure`, it asks once more in those words.
#[component]
pub fn Act(words: String, #[props(default)] sure: String, #[props(default)] first: bool, #[props(default)] off: bool, on: EventHandler<()>) -> Element {
    let mut asked = use_signal(|| false);
    let connected = use_context::<Signal<bool>>();
    let asking = asked() && !sure.is_empty();
    rsx! {
        button {
            class: if first { "answer first" } else { "answer" }, disabled: off || !connected(),
            onclick: { let ask = !sure.is_empty(); move |_| if ask && !asked() { asked.set(true) } else { asked.set(false); on.call(()) } },
            if asking { "{sure}" } else { "{words}" }
        }
        if asking {
            button { class: "answer", onclick: move |_| asked.set(false), "No, leave it" }
        }
    }
}

/// A whole number, or why the text isn't one.
pub fn number(text: &str, what: &str) -> Result<u64, String> {
    text.trim().parse().map_err(|_| format!("{what} must be a whole number."))
}

/// The lines of a text that say something.
pub fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// A field that may be empty.
pub fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_lines_are_read_or_refused() {
        assert_eq!(number(" 768 ", "Size"), Ok(768));
        assert_eq!(number("7x", "Size"), Err("Size must be a whole number.".into()));
        assert!(number("", "Size").is_err() && number("-1", "Size").is_err());
        assert_eq!(lines_of(" a \n\n b"), ["a", "b"]);
        assert_eq!((filled("  "), filled(" x ")), (None, Some("x".into())));
    }

    #[test]
    fn what_is_typed_goes_when_it_is_saved_and_only_then() {
        let mut f = Forms::default();
        f.put("board/new-task", "title", "Paint".into(), "");
        f.put("board/new-task-2", "title", "Other".into(), "");
        f.put("loop/new", "title", "x".into(), "");
        assert_eq!(f.sending("board/new-task"), "form:board/new-task");
        assert!(f.busy("board/new-task") && f.busy("board") && !f.busy("loop"));
        f.answered("board/new-task", Err("no project".into()));
        assert_eq!((f.text("board/new-task", "title", ""), f.trouble("board"), f.trouble("loop")), ("Paint".into(), Some("no project".into()), None));
        f.put("board/new-task", "title", "Paint it".into(), "");
        assert_eq!(f.trouble("board"), None, "typing again clears what was wrong");
        f.sending("board/new-task");
        f.answered("board/new-task", Ok(None));
        assert!(!f.changed("board/new-task") && !f.busy("board"));
        assert!(f.changed("board/new-task-2") && f.changed("loop/new"), "the others stay");
        f.put("loop/new", "title", String::new(), "");
        assert!(!f.changed("loop"), "back to what is saved is no change");
        assert_eq!((Forms::of("form:loop/new"), Forms::of("loop-status")), (Some("loop/new"), None));
    }

    #[test]
    fn an_id_on_the_page_has_no_spaces() {
        assert_eq!(dom_id("routines/water the plants", "at"), "routines-water-the-plants-at");
    }

    #[test]
    fn an_answer_goes_to_the_form_that_asked() {
        let reply = |id: &str, payload| answer(&DaemonEnvelope::QueryResponse { id: id.into(), payload });
        let refused = reply("form:loop/run", QueryResponsePayload::LoopControl { ok: false, message: "not armed".into() }).unwrap();
        assert_eq!((refused.form.as_str(), refused.result), ("loop/run", Err("not armed".into())));
        let begun = reply("form:missions/new", QueryResponsePayload::TeamRunStarted { mission_id: "m-1".into() }).unwrap();
        assert_eq!((begun.result, begun.mission), (Ok(None), Some("m-1".into())));
        assert_eq!(reply("board-snapshot", QueryResponsePayload::BoardAck), None, "nobody typed this");
        let kept = answer(&DaemonEnvelope::ScheduleMutated { id: "form:routines/x".into(), ok: false, schedule_id: "x".into(), error: Some("bad cron".into()) }).unwrap();
        assert_eq!(kept.result, Err("bad cron".into()));
    }
}

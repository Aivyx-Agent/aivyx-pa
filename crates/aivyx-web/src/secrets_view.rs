//! The Studio's Secrets page: list, add and remove the operator's secret
//! handles, and edit where each one may be used. A value is only ever sent
//! (never shown): the wire list carries names and bindings, nothing else.

use std::collections::HashMap;

use aivyx_ipc::protocol::{
    FrontendMessage, QueryPayload, SecretBindingWire, SecretInfoWire,
};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::Sender;
use crate::form::{SaveFoot, TextRow};
use crate::slip::{PairRows, Slip, Tone};

/// The Secrets screen's state: the last list plus the last outcome.
#[derive(Default, Clone, PartialEq)]
pub struct SecretsUi {
    pub secrets: Vec<SecretInfoWire>,
    pub loaded: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// Where a secret may be used, as typed and not saved yet, by its name.
    texts: HashMap<String, BindingText>,
    /// The name of the one that isn't kept yet.
    new_name: String,
    /// What was asked for: the kind of action and the secret's name.
    asked: Option<(String, String)>,
}

impl SecretsUi {
    /// A list arrived. It never clears an error (the refresh that follows a
    /// failed action would wipe it before the operator sees it).
    pub fn on_list(&mut self, secrets: Vec<SecretInfoWire>) {
        self.secrets = secrets;
        self.loaded = true;
    }

    /// The operator started a new action, so the last outcome is stale.
    pub fn begin_action(&mut self) {
        self.error = None;
        self.notice = None;
    }

    /// A `secret-*` query failed; show the daemon's message.
    pub fn on_error(&mut self, message: String) {
        self.error = Some(message);
    }

    /// A set/bind/remove was accepted; `id` is the query's correlation id.
    pub fn on_ack(&mut self, id: &str) {
        self.notice = Some(if id == "secret-remove" { "Removed." } else { "Saved." }.into());
        match self.asked.take() {
            Some((what, _)) if what == "set" => {
                self.texts.remove(NEW);
                self.new_name.clear();
            }
            Some((_, name)) => {
                self.texts.remove(&name);
            }
            None => {}
        }
    }
}

pub fn list_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "secret-list".into(),
        payload: QueryPayload::SecretList,
    }
}

fn act(ws: Sender, mut ui: Signal<SecretsUi>, id: &str, payload: QueryPayload) {
    let name = match &payload {
        QueryPayload::SecretSet { name, .. } | QueryPayload::SecretBind { name, .. } | QueryPayload::SecretRemove { name } => name.clone(),
        _ => String::new(),
    };
    ui.write().begin_action();
    ui.write().asked = Some((id.into(), name));
    ws.send(FrontendMessage::Query {
        id: format!("secret-{id}"),
        payload,
    });
}

/// Splits a comma-separated field: trims each part, drops empties.
pub fn split_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// The four lists of a binding, as they are typed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct BindingText {
    tools: String,
    hosts: String,
    urls: String,
    paths: String,
}

impl BindingText {
    fn of(b: &SecretBindingWire) -> Self {
        BindingText { tools: b.tools.join(", "), hosts: b.hosts.join(", "), urls: b.url_prefixes.join(", "), paths: b.paths.join(", ") }
    }

    fn wire(&self) -> SecretBindingWire {
        SecretBindingWire {
            tools: split_list(&self.tools),
            hosts: split_list(&self.hosts),
            url_prefixes: split_list(&self.urls),
            paths: split_list(&self.paths),
        }
    }
}

fn used_words(info: &SecretInfoWire) -> String {
    info.last_used.map_or_else(|| "never used".to_string(), |t| format!("used {}", crate::rel_time(t)))
}

/// The key of the secret that doesn't exist yet.
const NEW: &str = "";

#[component]
pub fn SecretsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<SecretsUi>>();
    let mut open = use_signal(|| None::<String>);
    use_hook(|| {
        ui.write().begin_action();
        ws.send(list_query());
    });
    let mut toggle = move |name: String| {
        let next = if open.peek().as_ref() == Some(&name) { None } else { Some(name) };
        open.set(next);
    };
    let s = ui.read().clone();
    let unsaved = |name: &str| if s.texts.contains_key(name) { "Not saved" } else { "" };
    rsx! {
        section { class: "place",
            p { class: "place-note",
                "Passwords and keys your assistant can use without seeing them. A value is never shown again, and works only with the tools and places you allow."
            }
            if let Some(err) = s.error.clone() {
                p { class: "notice err", role: "alert", {visible(&err).into_owned()} }
            }
            if let Some(n) = s.notice.clone() {
                p { class: "notice", role: "status", "{n}" }
            }
            if !s.loaded {
                if s.error.is_none() {
                    p { class: "place-note", "Loading." }
                }
            } else if s.secrets.is_empty() {
                p { class: "place-note", "None yet." }
            }
            ol { class: "strips", "aria-label": "Secrets",
                for info in s.secrets.clone() {
                    Slip {
                        key: "{info.name}", kind: "secret", title: info.name.clone(), amount: used_words(&info), status: unsaved(&info.name), tone: Tone::There,
                        open: open.read().as_ref() == Some(&info.name),
                        press: { let name = info.name.clone(); move |_| toggle(name.clone()) },
                        SecretPage { info: info.clone() }
                    }
                }
                Slip {
                    kind: "new", title: "Keep a secret", status: unsaved(NEW), tone: Tone::Folded, open: open.read().as_deref() == Some(NEW), press: move |_| toggle(NEW.into()),
                    NewSecret {}
                }
            }
        }
    }
}

/// Where a secret may be used.
#[component]
fn BindingRows(id: String, text: BindingText, on: EventHandler<BindingText>) -> Element {
    let (a, b, c, d) = (text.clone(), text.clone(), text.clone(), text.clone());
    rsx! {
        TextRow { id: "{id}-tools", label: "With the tools", value: text.tools, example: "ssh.exec, kvm.*", on: move |tools| on.call(BindingText { tools, ..a.clone() }) }
        TextRow { id: "{id}-hosts", label: "On the machines", value: text.hosts, example: "192.168.8.201", on: move |hosts| on.call(BindingText { hosts, ..b.clone() }) }
        TextRow { id: "{id}-urls", label: "At addresses from", value: text.urls, example: "https://nas.local/", on: move |urls| on.call(BindingText { urls, ..c.clone() }) }
        TextRow { id: "{id}-paths", label: "In the folders", value: text.paths, example: "/srv/backup", help: "Several of a kind are divided by commas.", on: move |paths| on.call(BindingText { paths, ..d.clone() }) }
    }
}

#[component]
fn SecretPage(info: SecretInfoWire) -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<SecretsUi>>();
    let mut sure = use_signal(|| false);
    let saved = BindingText::of(&info.binding);
    let changed = ui.read().texts.get(&info.name).cloned();
    let text = changed.clone().unwrap_or_else(|| saved.clone());
    let sent = text.clone();
    let (name, name_bind, name_back, name_rm) = (info.name.clone(), info.name.clone(), info.name.clone(), info.name.clone());
    rsx! {
        div { class: "page", div { class: "page-main",
            PairRows { pairs: vec![("written as".into(), format!("{{{{secret:{}}}}}", info.name)), ("kept since".into(), crate::rel_time(info.created_at))] }
            div { class: "form",
                BindingRows {
                    id: "secret-{info.name}", text,
                    on: move |t: BindingText| {
                        let mut u = ui.write();
                        if t == saved { u.texts.remove(&name); } else { u.texts.insert(name.clone(), t); }
                    },
                }
            }
        } }
        SaveFoot {
            changed: changed.is_some(), busy: false,
            on_save: move |_| act(ws, ui, "bind", QueryPayload::SecretBind { name: name_bind.clone(), binding: sent.wire() }),
            on_back: move |_| { ui.write().texts.remove(&name_back); },
            button {
                class: "answer",
                onclick: move |_| {
                    if sure() {
                        act(ws, ui, "remove", QueryPayload::SecretRemove { name: name_rm.clone() });
                    }
                    sure.toggle();
                },
                if sure() { "Yes, remove it" } else { "Remove it" }
            }
            if sure() {
                button { class: "answer", onclick: move |_| sure.set(false), "Keep it" }
            }
        }
    }
}

#[component]
fn NewSecret() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<SecretsUi>>();
    // The value lives here only: it goes with the page, and when it is sent.
    let mut value = use_signal(String::new);
    let text = ui.read().texts.get(NEW).cloned().unwrap_or_default();
    let name = ui.read().new_name.clone();
    let known = ui.read().secrets.iter().any(|s| s.name == name.trim());
    let ready = !name.trim().is_empty() && !value.read().is_empty();
    let (sent_name, sent) = (name.trim().to_string(), text.clone());
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            TextRow { id: "secret-new-name", label: "Name", value: name, example: "nas-password", on: move |v| ui.write().new_name = v }
            if known {
                p { class: "trouble", "There is one with this name. Saving replaces its value and where it may be used." }
            }
            TextRow { id: "secret-new-value", label: "Value", kind: "password", value: value(), help: "It is never shown again.", on: move |v| value.set(v) }
            BindingRows { id: "secret-new", text, on: move |t: BindingText| {
                let mut u = ui.write();
                if t == BindingText::default() { u.texts.remove(NEW); } else { u.texts.insert(NEW.into(), t); }
            } }
        } } }
        div { class: "foot plain", div { class: "answers",
            button {
                class: "answer first", disabled: !ready,
                onclick: move |_| {
                    let payload = QueryPayload::SecretSet { name: sent_name.clone(), value: value.peek().clone().into(), binding: sent.wire() };
                    value.set(String::new());
                    act(ws, ui, "set", payload);
                },
                if known { "Replace it" } else { "Keep it" }
            }
        } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_list_trims_and_drops_empties() {
        assert_eq!(split_list(" a, b ,,c "), vec!["a", "b", "c"]);
        assert!(split_list("  , ").is_empty());
    }

    #[test]
    fn a_binding_reads_back_as_it_was() {
        let b = SecretBindingWire { tools: vec!["ssh.exec".into(), "kvm.*".into()], hosts: vec!["192.168.8.201".into()], ..Default::default() };
        assert_eq!(BindingText::of(&b).wire(), b);
    }

    #[test]
    fn what_was_typed_stays_until_it_is_saved() {
        let typed = BindingText { tools: "ssh.exec".into(), ..Default::default() };
        let mut ui = SecretsUi { texts: [("nas".to_string(), typed.clone()), (NEW.to_string(), typed)].into(), new_name: "key".into(), ..Default::default() };
        ui.asked = Some(("bind".into(), "nas".into()));
        ui.on_error("no".into());
        assert!(ui.texts.contains_key("nas"));
        ui.on_ack("secret-bind");
        assert!(!ui.texts.contains_key("nas") && ui.texts.contains_key(NEW));
        ui.asked = Some(("set".into(), "key".into()));
        ui.on_ack("secret-set");
        assert!(ui.texts.is_empty() && ui.new_name.is_empty());
    }

    #[test]
    fn an_ack_says_removed_after_a_remove_and_saved_otherwise() {
        let mut ui = SecretsUi::default();
        ui.on_ack("secret-remove");
        assert_eq!(ui.notice.as_deref(), Some("Removed."));
        ui.on_ack("secret-set");
        assert_eq!(ui.notice.as_deref(), Some("Saved."));
    }
}

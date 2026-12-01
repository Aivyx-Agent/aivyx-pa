//! The Studio's Secrets page: list, add and remove the operator's secret
//! handles, and edit where each one may be used. A value is only ever sent
//! (never shown): the wire list carries names and bindings, nothing else.

use aivyx_ipc::protocol::{
    FrontendMessage, QueryPayload, SecretBindingWire, SecretInfoWire,
};
use dioxus::prelude::*;

use crate::Sender;

/// The Secrets screen's state: the last list plus the last outcome.
#[derive(Default, Clone, PartialEq)]
pub struct SecretsUi {
    pub secrets: Vec<SecretInfoWire>,
    pub loaded: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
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
        self.notice = Some(if id == "secret-remove" { "Removed" } else { "Saved" }.into());
    }
}

pub fn list_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "secret-list".into(),
        payload: QueryPayload::SecretList,
    }
}

fn act(ws: Sender, mut ui: Signal<SecretsUi>, id: &str, payload: QueryPayload) {
    ui.write().begin_action();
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

/// `"ssh.exec, kvm.* · hosts 192.168.8.201"`: tools first, then each
/// non-empty scope after a middle dot.
pub fn binding_label(b: &SecretBindingWire) -> String {
    let mut out = b.tools.join(", ");
    for (label, items) in [
        ("hosts", &b.hosts),
        ("urls", &b.url_prefixes),
        ("paths", &b.paths),
    ] {
        if !items.is_empty() {
            if !out.is_empty() {
                out.push_str(" · ");
            }
            out.push_str(label);
            out.push(' ');
            out.push_str(&items.join(", "));
        }
    }
    out
}

fn binding_of(tools: &str, hosts: &str, urls: &str, paths: &str) -> SecretBindingWire {
    SecretBindingWire {
        tools: split_list(tools),
        hosts: split_list(hosts),
        url_prefixes: split_list(urls),
        paths: split_list(paths),
    }
}

#[component]
pub fn SecretsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<SecretsUi>>();

    use_effect(move || {
        ws.send(list_query());
    });

    let s = ui();
    rsx! {
        div { class: "settings",
            div { class: "panel-head",
                h3 { "Secrets" }
                if s.loaded {
                    span { class: "label-tech", "{s.secrets.len()} stored" }
                }
                button { class: "btn-ghost", onclick: move |_| { ws.send(list_query()); }, "Refresh" }
            }
            p { class: "help",
                "Values are write-only: once saved they are never shown again. A secret can only be used by the tools and hosts you bind it to."
            }
            if let Some(err) = s.error.clone() {
                div { class: "notice error", role: "alert",
                    "{err} "
                    button { class: "btn-ghost", onclick: move |_| ui.write().error = None, "Dismiss" }
                }
            }
            if let Some(n) = s.notice.clone() {
                div { class: "notice", role: "status", "{n}" }
            }
            div { class: "glass-card", style: "margin-top:16px;",
                h4 { "Stored secrets" }
                if s.secrets.is_empty() {
                    p { class: "help", "No secrets yet." }
                }
                for info in s.secrets.iter() {
                    SecretRow { key: "{info.name}", info: info.clone() }
                }
            }
            AddForm {}
        }
    }
}

#[component]
fn SecretRow(info: SecretInfoWire) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<SecretsUi>>();
    let mut editing = use_signal(|| false);
    let mut confirm = use_signal(|| false);
    let mut tools = use_signal(|| info.binding.tools.join(", "));
    let mut hosts = use_signal(|| info.binding.hosts.join(", "));
    let mut urls = use_signal(|| info.binding.url_prefixes.join(", "));
    let mut paths = use_signal(|| info.binding.paths.join(", "));
    let label = binding_label(&info.binding);
    let created = crate::rel_time(info.created_at);
    let used = info
        .last_used
        .map_or_else(|| "never used".to_string(), |t| format!("used {}", crate::rel_time(t)));
    let name = info.name.clone();
    let name_bind = info.name.clone();
    let name_rm = info.name.clone();

    rsx! {
        div { style: "padding:8px 0; border-top:1px solid var(--border, #3333);",
            strong { "{name}" }
            span { class: "help", " {label} · created {created} · {used}" }
            div { style: "display:flex; gap:8px; margin-top:6px;",
                button { class: "btn-ghost", onclick: move |_| editing.set(!editing()), "Edit binding" }
                if confirm() {
                    span { class: "help", "Remove {name}? " }
                    button {
                        class: "btn-ghost",
                        onclick: move |_| {
                            confirm.set(false);
                            act(ws, ui, "remove", QueryPayload::SecretRemove { name: name_rm.clone() });
                        },
                        "Yes, remove"
                    }
                    button { class: "btn-ghost", onclick: move |_| confirm.set(false), "Cancel" }
                } else {
                    button { class: "btn-ghost", onclick: move |_| confirm.set(true), "Remove" }
                }
            }
            if editing() {
                div { style: "margin-top:8px;",
                    input { class: "input", placeholder: "Tools (comma-separated)", "aria-label": "Tools", value: "{tools}", oninput: move |e| tools.set(e.value()) }
                    input { class: "input", placeholder: "Hosts", "aria-label": "Hosts", value: "{hosts}", oninput: move |e| hosts.set(e.value()) }
                    input { class: "input", placeholder: "URL prefixes", "aria-label": "URL prefixes", value: "{urls}", oninput: move |e| urls.set(e.value()) }
                    input { class: "input", placeholder: "Paths", "aria-label": "Paths", value: "{paths}", oninput: move |e| paths.set(e.value()) }
                    button {
                        class: "btn",
                        onclick: move |_| {
                            act(ws, ui, "bind", QueryPayload::SecretBind {
                                name: name_bind.clone(),
                                binding: binding_of(&tools(), &hosts(), &urls(), &paths()),
                            });
                            editing.set(false);
                        },
                        "Save binding"
                    }
                }
            }
        }
    }
}

#[component]
fn AddForm() -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<SecretsUi>>();
    let mut name = use_signal(String::new);
    let mut value = use_signal(String::new);
    let mut tools = use_signal(String::new);
    let mut hosts = use_signal(String::new);
    let mut urls = use_signal(String::new);
    let mut paths = use_signal(String::new);
    let ready = !name().trim().is_empty() && !value().is_empty();

    rsx! {
        div { class: "glass-card", style: "margin-top:16px;",
            h4 { "Add or replace a secret" }
            input { class: "input", placeholder: "Name", "aria-label": "Name", value: "{name}", oninput: move |e| name.set(e.value()) }
            input {
                class: "input",
                r#type: "password",
                autocomplete: "new-password",
                placeholder: "Value (never shown again)",
                "aria-label": "Value",
                value: "{value}",
                oninput: move |e| value.set(e.value()),
            }
            input { class: "input", placeholder: "Tools (comma-separated, e.g. ssh.exec, kvm.*)", "aria-label": "Tools", value: "{tools}", oninput: move |e| tools.set(e.value()) }
            input { class: "input", placeholder: "Hosts", "aria-label": "Hosts", value: "{hosts}", oninput: move |e| hosts.set(e.value()) }
            input { class: "input", placeholder: "URL prefixes", "aria-label": "URL prefixes", value: "{urls}", oninput: move |e| urls.set(e.value()) }
            input { class: "input", placeholder: "Paths", "aria-label": "Paths", value: "{paths}", oninput: move |e| paths.set(e.value()) }
            button {
                class: "btn",
                disabled: !ready,
                onclick: move |_| {
                    let payload = QueryPayload::SecretSet {
                        name: name().trim().to_string(),
                        value: value().into(),
                        binding: binding_of(&tools(), &hosts(), &urls(), &paths()),
                    };
                    // Clear the value whether or not the daemon accepts it.
                    value.set(String::new());
                    act(ws, ui, "set", payload);
                },
                "Save secret"
            }
        }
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
    fn binding_label_joins_tools_and_scopes() {
        let b = SecretBindingWire {
            tools: vec!["ssh.exec".into(), "kvm.*".into()],
            hosts: vec!["192.168.8.201".into()],
            ..Default::default()
        };
        assert_eq!(binding_label(&b), "ssh.exec, kvm.* · hosts 192.168.8.201");
        assert_eq!(binding_label(&SecretBindingWire::default()), "");
    }

    #[test]
    fn binding_label_lists_every_scope() {
        let b = SecretBindingWire {
            tools: vec!["http.fetch".into()],
            hosts: vec![],
            url_prefixes: vec!["https://x/".into()],
            paths: vec!["/a".into()],
        };
        assert_eq!(binding_label(&b), "http.fetch · urls https://x/ · paths /a");
    }

    #[test]
    fn an_ack_says_removed_after_a_remove_and_saved_otherwise() {
        let mut ui = SecretsUi::default();
        ui.on_ack("secret-remove");
        assert_eq!(ui.notice.as_deref(), Some("Removed"));
        ui.on_ack("secret-set");
        assert_eq!(ui.notice.as_deref(), Some("Saved"));
    }
}

//! Which models there are to choose from, and which one this conversation uses.

use aivyx_ipc::protocol::{RoutingCandidateView, RoutingStatusView};
use aivyx_line::visible;
use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;

use crate::settings_view::{SettingsState, get_settings_query};
use crate::slip::{PairRows, Pairs, Slip, Tone, sentence};
use crate::{POLL_INTERVAL_MS, RoutingUi, Sender, routing, routing_status_query, set_routing_pin_query};

/// Whether a model can be used, and if it has to be loaded first.
fn state_words(c: &RoutingCandidateView) -> (String, Tone) {
    match (c.availability.as_str(), c.residency.as_deref()) {
        ("available", Some("loaded")) => ("Loaded".into(), Tone::There),
        ("available", Some("needs_load")) => ("Loads when needed".into(), Tone::There),
        ("available", _) => ("Ready".into(), Tone::There),
        ("unavailable", _) => ("Can't be reached".into(), Tone::Failed),
        (other, _) => (sentence(&visible(other)), Tone::There),
    }
}

fn candidate_pairs(c: &RoutingCandidateView) -> Vec<(String, String)> {
    let can = routing::plain_capabilities(&c.capabilities, &c.unknown_capabilities);
    let mut pairs = vec![("size".to_string(), sentence(&c.tier))];
    if !can.is_empty() {
        pairs.push(("can do".into(), can));
    }
    pairs.push(("context".into(), c.context_window.map_or("Unknown".into(), |n| format!("{} tokens", routing::with_thousands(u64::from(n))))));
    pairs.push(("in memory".into(), sentence(routing::residency_label(c.residency.as_deref()))));
    pairs
}

fn routing_pairs(st: &RoutingStatusView) -> Vec<(String, String)> {
    vec![
        ("usual model".into(), st.default_model.clone().unwrap_or_else(|| "None".into())),
        ("video memory".into(), routing::vram_label(st.vram_total_bytes, st.vram_available_bytes)),
        ("less trusted".into(), sentence(&routing::escalation_label(&st.escalation_mode))),
        ("sorts tasks".into(), if st.classifier_enabled { "A small model decides what kind of task it is" } else { "By fixed rules" }.into()),
    ]
}

#[derive(Clone, PartialEq)]
enum Opened {
    Off,
    Here,
    Routing,
    Model(String),
}

#[component]
pub fn ModelsPanel() -> Element {
    let ws = use_context::<Sender>();
    let session = use_context::<Signal<Option<String>>>();
    let routing_ui = use_context::<Signal<RoutingUi>>();
    let settings = use_context::<Signal<SettingsState>>();
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| ws.send(get_settings_query()));
    use_future(move || async move {
        loop {
            ws.send(routing_status_query(session.peek().clone()));
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
        }
    });
    let mut toggle = move |what: Opened| {
        let next = if open.peek().as_ref() == Some(&what) { None } else { Some(what) };
        open.set(next);
    };
    let is = move |what: Opened| open.read().as_ref() == Some(&what);
    let r = routing_ui();
    let Some(st) = r.status.clone() else {
        return rsx! { section { class: "place", p { class: "place-note", "Loading." } } };
    };
    if !st.enabled {
        let model = settings.read().snapshot.as_ref().map(|s| s.model.clone());
        return rsx! {
            section { class: "place",
                ol { class: "strips", "aria-label": "Models",
                    Slip {
                        kind: "model", title: model.unwrap_or_else(|| "One model for everything".into()), status: "Used for everything", tone: Tone::There,
                        open: is(Opened::Off), press: move |_| toggle(Opened::Off),
                        div { class: "page", div { class: "page-main",
                            p { "Your assistant can choose a model for each request: a small, fast one for quick replies and a bigger one for hard questions. That is switched off." }
                            p { "To switch it on, add this to aivyx-pa.toml, with one [[routing.models]] entry for each model, and restart the daemon:" }
                            pre { "[routing]\nenabled = true" }
                            p { a { href: "#guide", onclick: move |_| crate::guide_view::go_to("models-and-routing"), "How to write the entries" } }
                        } }
                    }
                }
            }
        };
    }
    let conv = st.session.clone();
    let here = conv.as_ref().and_then(|c| c.pinned.clone().or_else(|| c.current_model.clone()).or_else(|| c.last_model.clone()));
    let pinned = conv.as_ref().is_some_and(|c| c.pinned.is_some());
    rsx! {
        section { class: "place",
            h2 { class: "place-day", "This conversation" }
            ol { class: "strips", "aria-label": "This conversation",
                Slip {
                    kind: "uses", title: here.unwrap_or_else(|| "Chosen when you ask something".into()), status: if pinned { "You chose it" } else { "Chosen for you" }, tone: Tone::There,
                    open: is(Opened::Here), press: move |_| toggle(Opened::Here),
                    HerePage { st: st.clone() }
                }
            }
            h2 { class: "place-day", "To choose from" }
            if st.candidates.is_empty() {
                p { class: "place-note", "None. Add them to aivyx-pa.toml." }
            }
            ol { class: "strips", "aria-label": "To choose from",
                for c in st.candidates.clone() {
                    {
                        let (status, tone) = state_words(&c);
                        let name = c.model.clone();
                        rsx! {
                            Slip {
                                key: "{c.model}", kind: c.tier.clone(), title: c.model.clone(), status, tone,
                                open: is(Opened::Model(c.model.clone())), press: move |_| toggle(Opened::Model(name.clone())),
                                Pairs { pairs: candidate_pairs(&c) }
                            }
                        }
                    }
                }
            }
            h2 { class: "place-day", "How it chooses" }
            ol { class: "strips", "aria-label": "How it chooses",
                Slip {
                    kind: "choice", title: "A model for each request", tone: Tone::There, open: is(Opened::Routing), press: move |_| toggle(Opened::Routing),
                    Pairs { pairs: routing_pairs(&st) }
                }
            }
        }
    }
}

#[component]
fn HerePage(st: RoutingStatusView) -> Element {
    let ws = use_context::<Sender>();
    let session = use_context::<Signal<Option<String>>>();
    let r = use_context::<Signal<RoutingUi>>()();
    let conv = st.session.clone();
    let selected = routing::pin_selected(&st);
    let mut pairs = Vec::new();
    if let Some(c) = &conv {
        pairs.extend(c.last_model.iter().map(|m| ("last used".to_string(), m.clone())));
        pairs.extend(c.last_reason.iter().map(|why| ("because".to_string(), sentence(&routing::plain_reason(why)))));
        match &c.tainted {
            Some(why) => pairs.push(("stays here".into(), format!("It never goes to a less trusted server: {why}"))),
            None if c.shared_allowed => pairs.push(("allowed".into(), "A less trusted server, until this page or the daemon starts again.".into())),
            None => {}
        }
    }
    rsx! {
        div { class: "page", div { class: "page-main",
            PairRows { pairs }
            div { class: "form",
                div { class: "field-row",
                    label { r#for: "pin", "Use" }
                    select {
                        // After a refused choice the browser would go on showing it.
                        key: "{r.pin_key}",
                        id: "pin", class: "input", disabled: session().is_none(), value: "{selected}",
                        onchange: move |e| if let Some(id) = session() { ws.send(set_routing_pin_query(id, routing::pin_request(&e.value()))) },
                        for (value, label) in routing::pin_options(&st) {
                            option { value: "{value}", selected: value == selected, if label == "Auto" { "Whatever suits each request" } else { "{label}" } }
                        }
                    }
                }
            }
            if let Some((ok, text)) = r.pin_notice {
                p { class: if ok { "said-back" } else { "said-back trouble" }, role: "status", {visible(&text).into_owned()} }
            }
            p { class: "remark", "This holds for this conversation. Loading the page again starts a new one, without your choice." }
        } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(availability: &str, residency: Option<&str>) -> RoutingCandidateView {
        RoutingCandidateView {
            model: "m@local".into(),
            tier: "small".into(),
            capabilities: vec![],
            unknown_capabilities: vec![],
            context_window: Some(32768),
            availability: availability.into(),
            residency: residency.map(Into::into),
        }
    }

    #[test]
    fn a_model_says_if_it_can_be_used() {
        assert_eq!(state_words(&model("available", Some("loaded"))).0, "Loaded");
        assert_eq!(state_words(&model("available", Some("needs_load"))).0, "Loads when needed");
        assert_eq!(state_words(&model("available", None)).0, "Ready");
        assert_eq!(state_words(&model("unavailable", None)).1, Tone::Failed);
        assert_eq!(state_words(&model("cooling down", None)).0, "Cooling down");
        assert!(candidate_pairs(&model("available", None)).contains(&("context".into(), "32,768 tokens".into())));
    }
}

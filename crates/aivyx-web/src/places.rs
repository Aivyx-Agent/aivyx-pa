//! The five places, and the header that leads to them. There is no sidebar:
//! every screen belongs to one place, and a place's screens are listed
//! beside its name.

use dioxus::prelude::*;

use crate::{View, routing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Line,
    Memory,
    Team,
    Record,
    Settings,
}

impl Place {
    pub const ALL: [Place; 5] = [Place::Line, Place::Memory, Place::Team, Place::Record, Place::Settings];

    pub fn name(self) -> &'static str {
        match self {
            Place::Line => "Line",
            Place::Memory => "Memory",
            Place::Team => "Team",
            Place::Record => "Record",
            Place::Settings => "Settings",
        }
    }

    /// Its screens; the first opens with the place.
    pub fn views(self) -> &'static [View] {
        match self {
            Place::Line => &[
                View::Command,
                View::Missions,
                View::Board,
                View::Schedules,
                View::Reminders,
                View::Loop,
            ],
            Place::Memory => &[View::Memory, View::Wiki, View::Lattice, View::FieldNotes],
            Place::Team => &[View::Agents, View::Teams, View::Skills, View::Playbooks],
            Place::Record => &[
                View::Audit,
                View::Sessions,
                View::Notifications,
                View::Documents,
                View::Gallery,
            ],
            Place::Settings => &[
                View::Settings,
                View::Models,
                View::Mcp,
                View::Tools,
                View::Secrets,
                View::Voice,
                View::Guide,
            ],
        }
    }

    pub fn of(view: View) -> Place {
        match view {
            // The conversation is on the Line; the wizard is set-up.
            View::Chat => Place::Line,
            View::Onboarding => Place::Settings,
            _ => Place::ALL.into_iter().find(|p| p.views().contains(&view)).unwrap_or(Place::Line),
        }
    }
}

/// What waits in each place, and what is new there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Waiting {
    pub line: usize,
    pub board: usize,
    /// Routines the assistant suggested.
    pub routines: usize,
    pub notes: usize,
    /// Notifications nobody has looked at. News, not a question.
    pub unseen: usize,
}

impl Waiting {
    /// How many things need the operator behind a screen.
    pub fn at(self, view: View) -> usize {
        match view {
            View::Command => self.line,
            View::Board => self.board,
            View::Schedules => self.routines,
            View::FieldNotes => self.notes,
            _ => 0,
        }
    }

    pub fn in_place(self, place: Place) -> usize {
        place.views().iter().map(|v| self.at(*v)).sum()
    }
}

/// What the assistant runs on, shown in Record and Settings only.
#[derive(Clone, PartialEq)]
pub struct Facts {
    pub model: routing::StatusModel,
    pub chain_ok: Option<bool>,
    pub instance: Option<String>,
    pub not_set_up: bool,
}

#[component]
pub fn Header(view: Signal<View>, light: Signal<bool>, today: String, waiting: Waiting, facts: Facts, help: EventHandler<()>, search: EventHandler<()>) -> Element {
    let here = Place::of(view());
    let title = if here == Place::Line { today } else { here.name().to_string() };
    let shown = if view() == View::Chat { View::Command } else { view() };
    let chain = match facts.chain_ok {
        Some(true) => "record intact",
        Some(false) => "record altered",
        None => "checking the record",
    };
    let model = match &facts.model {
        routing::StatusModel::Routed { model, .. } => Some(routing::short_model_name(model)),
        _ => None,
    };
    rsx! {
        header { class: "head",
            div { class: "head-row",
                a { class: "mark", href: "#line", "aria-label": "Aivyx PA, the Line", img { src: crate::LOGOMARK, alt: "" } }
                h1 { "{title}" }
                if let Some(name) = &facts.instance {
                    span { class: "instance", "Instance: {name}" }
                }
                nav { class: "places", "aria-label": "Places",
                    for place in Place::ALL {
                        a {
                            key: "{place.name()}",
                            href: "#{place.views()[0].slug()}",
                            "aria-current": if place == here { "true" },
                            "{place.name()}"
                            if waiting.in_place(place) > 0 {
                                span { class: "count", "aria-label": "{waiting.in_place(place)} waiting for you", "{waiting.in_place(place)}" }
                            }
                        }
                    }
                }
            }
            nav { class: "screens", "aria-label": "In {here.name()}",
                for v in here.views().iter().copied() {
                    a {
                        key: "{v.slug()}",
                        href: "#{v.slug()}",
                        "aria-current": if v == shown { "page" },
                        "{v.label()}"
                        if v != View::Command && waiting.at(v) > 0 {
                            span { class: "count", "{waiting.at(v)}" }
                        }
                        if v == View::Notifications && waiting.unseen > 0 {
                            span { class: "new", "{waiting.unseen} new" }
                        }
                    }
                }
                // Only until the assistant has a name; then it's in Agents.
                if here == Place::Settings && facts.not_set_up {
                    a {
                        href: "#create",
                        "aria-current": if view() == View::Onboarding { "page" },
                        "Create"
                    }
                }
                if view() != View::Guide {
                    button { class: "quiet-btn", onclick: move |_| help.call(()), "Help" }
                }
                button { class: "quiet-btn", title: "Ctrl-K", onclick: move |_| search.call(()), "Search" }
                if matches!(here, Place::Record | Place::Settings) {
                    span { class: "facts",
                        span { class: if facts.chain_ok == Some(false) { "trouble" } else { "" }, "{chain}" }
                        if let Some(model) = model {
                            span { title: "{facts.model.tooltip()}", "model {model}" }
                        }
                        span { {format!("Aivyx PA {}", env!("CARGO_PKG_VERSION"))} }
                        button {
                            class: "quiet-btn",
                            onclick: move |_| {
                                light.toggle();
                                remember_light(light());
                            },
                            if light() { "Dark theme" } else { "Light theme" }
                        }
                    }
                }
            }
        }
    }
}

const THEME_KEY: &str = "aivyx.studio.theme";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

/// The theme chosen in this browser. Dark when none was, or when the
/// browser keeps nothing.
pub fn chose_light() -> bool {
    storage().and_then(|s| s.get_item(THEME_KEY).ok().flatten()).as_deref() == Some("light")
}

fn remember_light(light: bool) {
    if let Some(s) = storage() {
        let _ = s.set_item(THEME_KEY, if light { "light" } else { "dark" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_screen_has_one_place() {
        for view in View::ALL {
            let places = Place::ALL.iter().filter(|p| p.views().contains(&view)).count();
            let elsewhere = matches!(view, View::Chat | View::Onboarding);
            assert_eq!(places, usize::from(!elsewhere), "{view:?}");
        }
        assert_eq!(Place::of(View::Chat), Place::Line);
        assert_eq!(Place::of(View::Wiki), Place::Memory);
    }

    #[test]
    fn a_place_counts_what_waits_behind_it() {
        let w = Waiting { line: 2, board: 1, routines: 1, notes: 3, unseen: 9 };
        assert_eq!(w.in_place(Place::Line), 4);
        assert_eq!(w.in_place(Place::Memory), 3);
        assert_eq!(w.in_place(Place::Record), 0, "news is not a question");
    }
}

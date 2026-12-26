//! Setting up a new assistant: who you both are, its character, its team and
//! how far it reaches. Every step can be left out and done later in its own
//! place. The model only writes suggestions: nothing is saved until you save it.

use aivyx_ipc::protocol::{FrontendMessage, PersonaSeedWire, QueryPayload, SeedSkillWire};
use dioxus::prelude::*;

use crate::character_view::{AgentsState, ProfileForm};
use crate::form::{TextRow, filled, lines_of};
use crate::settings_view::{AccessPage, RestartNote, SettingsState, access_title, get_settings_query};
use crate::slip::{PairRows, Slip, Tone};
use crate::teams_view::TeamsState;
use crate::{Sender, get_profile_query, get_team_roster_query, team_display_name};

/// The answers the model writes a profile from.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Wishes {
    intent: String,
    role: String,
    tone: String,
    never: String,
}

/// A first character, as it is typed. Traits, manners and facts have a line each.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SeedText {
    about: String,
    traits: String,
    manners: String,
    facts: String,
    skill_name: String,
    skill_when: String,
    skill_does: String,
}

impl SeedText {
    /// Takes over what the model wrote, and keeps what it left out.
    pub fn take(&mut self, seed: PersonaSeedWire) {
        for (text, written) in [(&mut self.traits, seed.character_traits), (&mut self.manners, seed.communication_adaptations), (&mut self.facts, seed.learned_context)] {
            if !written.is_empty() {
                *text = written.join("\n");
            }
        }
        if let Some(skill) = seed.skills.into_iter().next() {
            self.skill_name = skill.name;
            self.skill_when = skill.trigger;
            self.skill_does = skill.procedure;
        }
    }

    fn wire(&self) -> Result<PersonaSeedWire, &'static str> {
        let skill = [&self.skill_name, &self.skill_when, &self.skill_does].map(|t| filled(t));
        let skills = match skill {
            [None, None, None] => Vec::new(),
            [Some(name), Some(trigger), Some(procedure)] => vec![SeedSkillWire { name, trigger, procedure }],
            _ => return Err("A skill needs all three: its name, when to use it and what it does."),
        };
        let seed = PersonaSeedWire {
            learned_context: lines_of(&self.facts),
            communication_adaptations: lines_of(&self.manners),
            character_traits: lines_of(&self.traits),
            relationship_milestones: Vec::new(),
            skills,
        };
        if seed.learned_context.is_empty() && seed.communication_adaptations.is_empty() && seed.character_traits.is_empty() && seed.skills.is_empty() {
            return Err("Write something first.");
        }
        Ok(seed)
    }
}

/// A character to start with. It is also with the agents, as long as the
/// assistant has none.
#[component]
pub fn FirstCharacter() -> Element {
    let ws = use_context::<Sender>();
    let connected = use_context::<Signal<bool>>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let mut wrong = use_signal(|| None::<&'static str>);
    let st = agents.read().clone();
    let t = st.seed.clone();
    let sent = t.clone();
    let mut change = move |edit: fn(&mut SeedText, String), v: String| {
        edit(&mut agents.write().seed, v);
        wrong.set(None);
    };
    rsx! {
        div { class: "page", div { class: "page-main",
            p { "It gets a character of its own from working with you. You can give it one to start with: describe it and let the model write the rest, or write it yourself." }
            div { class: "form",
                TextRow { id: "seed-about", label: "Describe it", lines: 2, value: t.about, example: "A dry-witted colleague who says where things come from", on: move |v| change(|t, v| t.about = v, v) }
                div { class: "answers",
                    button {
                        class: "answer", disabled: st.writing_seed || !connected() || sent.about.trim().is_empty(),
                        onclick: move |_| {
                            let mut a = agents.write();
                            a.writing_seed = true;
                            a.notice = None;
                            ws.send(FrontendMessage::DraftPersonaSeed { id: "mc-agents-draft".into(), description: a.seed.about.clone() });
                        },
                        if st.writing_seed { "Writing" } else { "Write the rest" }
                    }
                }
                TextRow { id: "seed-traits", label: "Its character", lines: 3, value: t.traits, example: "Curious", help: "One trait to a line.", on: move |v| change(|t, v| t.traits = v, v) }
                TextRow { id: "seed-manners", label: "How it talks", lines: 2, value: t.manners, example: "Gives the answer first", help: "One to a line.", on: move |v| change(|t, v| t.manners = v, v) }
                TextRow { id: "seed-facts", label: "What it should know", lines: 2, value: t.facts, example: "I work from home on Fridays", help: "One fact to a line.", on: move |v| change(|t, v| t.facts = v, v) }
                h3 { "A first skill, if you like" }
                TextRow { id: "seed-skill", label: "Name", value: t.skill_name, example: "weekly-letter", on: move |v| change(|t, v| t.skill_name = v, v) }
                TextRow { id: "seed-when", label: "When", value: t.skill_when, example: "When asked for a letter about the week", on: move |v| change(|t, v| t.skill_when = v, v) }
                TextRow { id: "seed-does", label: "Does", lines: 2, value: t.skill_does, example: "Read this week's notes and write five sentences", on: move |v| change(|t, v| t.skill_does = v, v) }
            }
        } }
        div { class: "foot plain",
            if let Some(why) = wrong() {
                p { class: "warning trouble", role: "alert", "{why}" }
            }
            div { class: "answers",
                button {
                    class: "answer first", disabled: !connected(),
                    onclick: move |_| match sent.wire() {
                        Ok(seed) => {
                            agents.write().notice = None;
                            ws.send(FrontendMessage::SeedPersona { id: "mc-agents-seed".into(), seed });
                        }
                        Err(why) => wrong.set(Some(why)),
                    },
                    "Give it this character"
                }
            }
        }
    }
}

/// What the model needs to write a profile.
#[component]
fn WishesForm() -> Element {
    let ws = use_context::<Sender>();
    let connected = use_context::<Signal<bool>>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let st = agents.read().clone();
    let w = st.wishes.clone();
    let blank = w == Wishes::default();
    let mut change = move |edit: fn(&mut Wishes, String), v: String| edit(&mut agents.write().wishes, v);
    rsx! {
        p { "Answer in your own words and let the model write the six parts below, or write them yourself." }
        div { class: "form",
            TextRow { id: "wish-intent", label: "What is it for?", lines: 2, value: w.intent, example: "Keeping my week in order", on: move |v| change(|w, v| w.intent = v, v) }
            TextRow { id: "wish-role", label: "What is it to you?", value: w.role, example: "A colleague, a coach, an assistant", on: move |v| change(|w, v| w.role = v, v) }
            TextRow { id: "wish-tone", label: "How should it talk?", value: w.tone, example: "Warm, but short", on: move |v| change(|w, v| w.tone = v, v) }
            TextRow { id: "wish-never", label: "What must it never do?", value: w.never, example: "Flatter me", on: move |v| change(|w, v| w.never = v, v) }
            div { class: "answers",
                button {
                    class: "answer", disabled: st.writing_profile || !connected() || blank,
                    onclick: move |_| {
                        let mut a = agents.write();
                        a.writing_profile = true;
                        a.notice = None;
                        let w = a.wishes.clone();
                        ws.send(FrontendMessage::DraftProfile { id: "mc-onboard-profile-draft".into(), intent: w.intent, role: w.role, tone: w.tone, never_do: w.never });
                    },
                    if st.writing_profile { "Writing" } else { "Write the six parts" }
                }
            }
        }
    }
}

#[component]
pub fn SetupPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let settings = use_context::<Signal<SettingsState>>();
    let teams = use_context::<Signal<TeamsState>>();
    let mut open = use_signal(|| Some(1u8));
    use_hook(|| {
        agents.write().notice = None;
        ws.send(get_profile_query());
        ws.send(FrontendMessage::Query { id: "mc-agents-persona".into(), payload: QueryPayload::GetEffectivePersona });
        ws.send(get_team_roster_query());
        ws.send(get_settings_query());
    });
    let persona_again = ws;
    // A step is over when the daemon has saved it, not when it was sent.
    let saves = use_memo(move || (agents.read().profile_saves, agents.read().seeds));
    let mut seen = use_signal(move || *saves.peek());
    use_effect(move || {
        let (now, was) = (saves(), *seen.peek());
        if now != was {
            seen.set(now);
            open.set(Some(if now.0 != was.0 { 2 } else { 3 }));
            persona_again.send(FrontendMessage::Query { id: "mc-agents-persona".into(), payload: QueryPayload::GetEffectivePersona });
        }
    });
    let mut toggle = move |n: u8| {
        let next = if *open.peek() == Some(n) { None } else { Some(n) };
        open.set(next);
    };
    let a = agents.read().clone();
    let named = a.profile.as_ref().is_some_and(|p| p.assistant_name_source == "toml");
    let has_character = a.persona.is_some() && !a.fresh();
    let s = settings.read().snapshot.clone();
    let restart = a.restart_required || settings.read().restart_required || teams.read().restart_required;
    let go_on = move |n: u8| rsx! { button { class: "answer", onclick: move |_| open.set(Some(n)), "Go on" } };
    rsx! {
        section { class: "place",
            RestartNote { due: restart }
            if let Some((ok, text)) = a.notice.clone() {
                p { class: if ok { "notice" } else { "notice err" }, role: "status", {aivyx_line::visible(&text).into_owned()} }
            }
            p { class: "place-note", "Four steps to an assistant of your own. You can leave any of them for later: each has its own page too." }
            ol { class: "strips", "aria-label": "Set up your assistant",
                Slip {
                    kind: "step 1", title: "You and your assistant", status: if named { "Done" } else { "" }, tone: Tone::There, open: open() == Some(1), press: move |_| toggle(1),
                    div { class: "page", div { class: "page-main", WishesForm {} } }
                    ProfileForm { extra: go_on(2) }
                }
                Slip {
                    kind: "step 2", title: "Its character", status: if has_character { "Done" } else { "" }, tone: Tone::There, open: open() == Some(2), press: move |_| toggle(2),
                    if has_character {
                        div { class: "page", div { class: "page-main", p { "It has one. Read it and change it under " a { href: "#agents", "Agents" } "." } } }
                    } else {
                        FirstCharacter {}
                    }
                    div { class: "foot plain", div { class: "answers", {go_on(3)} } }
                }
                Slip {
                    kind: "step 3", title: "Its team", tone: Tone::There, open: open() == Some(3), press: move |_| toggle(3),
                    div { class: "page", div { class: "page-main",
                        p { "For big jobs your assistant leads a team of specialists. The one it has is fine to start with; you can change it under " a { href: "#teams", "Teams" } "." }
                        if let Some(team) = teams.read().roster.clone() {
                            PairRows { pairs: vec![("team".into(), team_display_name(&team.name)), ("lead".into(), team.lead.clone()), ("members".into(), team.members.len().to_string())] }
                        }
                    } }
                    div { class: "foot plain", div { class: "answers", {go_on(4)} } }
                }
                Slip {
                    kind: "step 4", title: "What it may reach", status: s.as_ref().map(|s| access_title(&s.access_level)).unwrap_or_default(), tone: Tone::There, open: open() == Some(4), press: move |_| toggle(4),
                    AccessPage {}
                    div { class: "foot plain", div { class: "answers", a { href: "#line", "Go to the Line" } } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_character_needs_something_and_a_whole_skill() {
        assert_eq!(SeedText { about: "x".into(), ..Default::default() }.wire(), Err("Write something first."));
        let t = SeedText { traits: "Curious\n\n Dry ".into(), ..Default::default() };
        assert_eq!(t.wire().unwrap().character_traits, ["Curious", "Dry"]);
        assert!(SeedText { skill_name: "letter".into(), ..t.clone() }.wire().is_err());
        let whole = SeedText { skill_name: "letter".into(), skill_when: "asked".into(), skill_does: "write".into(), ..t };
        assert_eq!(whole.wire().unwrap().skills.len(), 1);
    }

    #[test]
    fn what_the_model_leaves_out_is_kept() {
        let mut t = SeedText { facts: "Mine".into(), traits: "Old".into(), ..Default::default() };
        t.take(PersonaSeedWire { character_traits: vec!["A".into(), "B".into()], ..Default::default() });
        assert_eq!((t.traits.as_str(), t.facts.as_str()), ("A\nB", "Mine"));
    }
}

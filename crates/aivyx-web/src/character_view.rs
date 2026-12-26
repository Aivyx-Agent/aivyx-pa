//! Who the assistant is: what you told it, what it learned about you, and the
//! changes to its character it suggests. A suggestion about a skill is shown
//! with the skills as well (`skills_view`).

use std::collections::HashMap;

use aivyx_ipc::ProposedPersonaDelta;
use aivyx_ipc::persona::{LearnedSkill, SkillAuthor};
use aivyx_ipc::protocol::{
    EffectivePersonaSummary, FrontendMessage, PersonaDeltaSummary, PersonaProposalResolution, PersonaProposalSummary, PersonaSeedWire,
    ProfileDraftWire, ProfileSummary, QueryPayload,
};
use aivyx_line::visible;
use chrono::Local;
use dioxus::prelude::*;
use serde_json::Value;

use crate::form::{SaveFoot, TextRow};
use crate::slip::{Pairs, Slip, Tone, by_day, clock, in_sentence, sentence, shown};
use crate::setup_view::{FirstCharacter, SeedText, Wishes};
use crate::{Sender, get_profile_query, opt_list, opt_str, set_profile_query};

/// How many changes are asked for at a time.
const HISTORY_PAGE: u64 = 50;
/// More changes than this fold into one strip.
const CHANGES_SHOWN: usize = 10;

// ---- state ----------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub struct AgentsState {
    /// What is in the settings file, not what the running daemon uses.
    pub profile: Option<ProfileSummary>,
    pub persona: Option<EffectivePersonaSummary>,
    /// Suggestions that wait for the operator.
    pub proposals: Vec<PersonaProposalSummary>,
    /// Approved changes, newest first.
    pub deltas: Vec<PersonaDeltaSummary>,
    /// How many approved changes there are in all.
    pub deltas_total: u64,
    pub notice: Option<(bool, String)>,
    /// The profile was saved, and is read when the daemon starts.
    pub restart_required: bool,
    /// Goes up when a suggestion or a change was answered, so that everything
    /// here is asked for again.
    pub refresh_tick: u64,
    /// A first character that isn't given yet, and if the model is writing one.
    pub seed: SeedText,
    pub writing_seed: bool,
    /// What the model writes a profile from, and if it is writing one.
    pub wishes: Wishes,
    pub writing_profile: bool,
    /// How often the profile was saved and a character given.
    pub profile_saves: u32,
    pub seeds: u32,
    /// What was typed about oneself and isn't saved yet.
    drafts: HashMap<Field, String>,
    saving: Vec<Field>,
}

impl AgentsState {
    pub fn profile_saved(&mut self, profile: ProfileSummary, restart_required: bool) {
        self.profile = Some(profile);
        self.restart_required |= restart_required;
        self.notice = None;
        self.profile_saves += 1;
        for field in self.saving.drain(..) {
            self.drafts.remove(&field);
        }
    }

    /// Whether it can still be given a first character. The skills every new
    /// assistant starts with are not one.
    pub fn fresh(&self) -> bool {
        self.persona.as_ref().is_some_and(|p| learned(p).is_empty()) && self.deltas.iter().all(|d| d.category == "LearnedSkill")
    }

    /// A profile the model wrote. It is typed text like any other until it is
    /// saved, and a part the model left out stays as it is.
    pub fn profile_written(&mut self, result: Result<ProfileDraftWire, String>) {
        self.writing_profile = false;
        match result {
            Ok(d) => {
                let parts = [
                    (Field::Name, d.assistant_name.unwrap_or_default()),
                    (Field::You, d.operator_profile.unwrap_or_default()),
                    (Field::Style, d.communication_style.unwrap_or_default()),
                    (Field::Uses, d.primary_use_cases.join("\n")),
                    (Field::Habits, d.behavioral_preferences.join("\n")),
                    (Field::Limits, d.behavioral_constraints.join("\n")),
                ];
                self.drafts.extend(parts.into_iter().filter(|(_, text)| !text.trim().is_empty()));
                self.notice = Some((true, "Here is a profile. Read it, change what you like, and save it.".into()));
            }
            Err(why) => self.notice = Some((false, why)),
        }
    }

    /// A character the model wrote.
    pub fn seed_written(&mut self, result: Result<PersonaSeedWire, String>) {
        self.writing_seed = false;
        match result {
            Ok(seed) => {
                self.seed.take(seed);
                self.notice = Some((true, "Here is a character. Read it, change what you like, and give it to your assistant.".into()));
            }
            Err(why) => self.notice = Some((false, why)),
        }
    }

    pub fn seeded(&mut self, result: Result<(), String>) {
        self.notice = Some(match result {
            Ok(()) => {
                self.seed = SeedText::default();
                self.seeds += 1;
                self.refresh_tick += 1;
                (true, "It has its character. It holds from the next reply.".into())
            }
            Err(why) => (false, why),
        });
    }

    /// A question or a save on this page was refused. What was typed stays.
    pub fn refused(&mut self, why: String) {
        self.saving.clear();
        self.notice = Some((false, why));
    }

    /// The daemon is new or back: a save it was sent before, it won't answer.
    pub fn connected(&mut self) {
        // Frees an answer whose reply was lost, and asks for everything again.
        self.refresh_tick += 1;
        self.saving.clear();
        self.writing_seed = false;
        self.writing_profile = false;
    }
}

fn ask(id: &str, payload: QueryPayload) -> FrontendMessage {
    FrontendMessage::Query { id: id.to_string(), payload }
}

pub fn proposals_query() -> FrontendMessage {
    ask("mc-agents-proposals", QueryPayload::ListPersonaProposals { status_filter: "pending".into(), limit: 50 })
}

/// The daemon counts changes from the oldest, so the newest ones can only be
/// asked for once their number is known.
const HISTORY_LENGTH: &str = "mc-agents-history-length";

fn history_length_query() -> FrontendMessage {
    ask(HISTORY_LENGTH, QueryPayload::ListPersonaDeltas { from_seq: 0, limit: 1 })
}

/// The most changes the daemon gives at once.
const HISTORY_MOST: u64 = 500;

fn history_query(total: u64, wanted: u64) -> FrontendMessage {
    let wanted = wanted.min(HISTORY_MOST);
    let payload = QueryPayload::ListPersonaDeltas { from_seq: total.saturating_sub(wanted), limit: wanted as u32 };
    ask("mc-agents-history", payload)
}

/// An answer about the changes: either the changes, or how many there are, and
/// then this is what to ask next.
pub fn on_history(state: &mut AgentsState, id: &str, mut entries: Vec<PersonaDeltaSummary>, total: u64) -> Option<FrontendMessage> {
    state.deltas_total = total;
    if id == HISTORY_LENGTH && total > entries.len() as u64 {
        let wanted = HISTORY_PAGE.max(state.deltas.len() as u64);
        return Some(history_query(total, wanted));
    }
    entries.reverse();
    state.deltas = entries;
    None
}

// ---- words ------------------------------------------------------------------

/// The kind of a change, and what it is about.
fn category_words(category: &str) -> (&'static str, &'static str) {
    match category {
        "AssistantName" => ("name", "its name"),
        "OperatorProfile" => ("you", "who you are"),
        "CommunicationStyle" => ("style", "how it writes"),
        "PrimaryUseCases" => ("use", "what you use it for"),
        "BehavioralPreferences" => ("habit", "how you like things done"),
        "BehavioralConstraints" => ("limit", "what it must not do"),
        "LearnedContext" => ("fact", "what it knows about you"),
        "CommunicationAdaptations" => ("style", "how it talks with you"),
        "CharacterTraits" => ("trait", "its character"),
        "RelationshipMilestones" => ("moment", "what you went through together"),
        "LearnedSkill" => ("skill", "what it can do"),
        "ProfileHint" => ("tip", "your profile"),
        "RoleDefinitionSuggestion" => ("role", "the roles in your settings"),
        _ => ("change", "its character"),
    }
}

/// One change to the character, in the words of a strip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    pub kind: String,
    pub title: String,
    pub pairs: Vec<(String, String)>,
}

fn op_kind(op: &Value) -> &str {
    op.get("kind").and_then(Value::as_str).unwrap_or_default()
}

fn op_value(op: &Value) -> Option<&str> {
    op.get("value").and_then(Value::as_str)
}

fn pair(name: &str, value: impl Into<String>) -> (String, String) {
    (name.to_string(), value.into())
}

pub fn skill_pairs(skill: &LearnedSkill) -> Vec<(String, String)> {
    let mut pairs = vec![pair("when", &*skill.trigger), pair("does", &*skill.procedure)];
    pairs.extend(skill.refined_from.as_ref().map(|from| pair("better than", &**from)));
    pairs.extend(skill.provenance.reason.as_ref().map(|why| pair("changed as", &**why)));
    pairs.extend(skill.domain.as_ref().map(|field| pair("field", &**field)));
    pairs
}

/// `earlier` are the changes a taken-back one may refer to.
pub fn change(category: &str, op: &Value, earlier: &[PersonaDeltaSummary]) -> Change {
    let (kind, about) = category_words(category);
    let value = op_value(op).unwrap_or_default();
    let mut out = Change { kind: kind.into(), title: value.into(), pairs: Vec::new() };
    let parsed = serde_json::from_str::<Value>(value).ok();
    let part = |name: &str| parsed.as_ref().and_then(|v| v.get(name)).and_then(Value::as_str).unwrap_or_default().to_string();
    match category {
        "LearnedSkill" => {
            if let Some(skill) = LearnedSkill::from_json_value(value) {
                out.pairs = skill_pairs(&skill);
                out.title = skill.name;
            }
        }
        "ProfileHint" if parsed.is_some() => {
            out.title = format!("{}: {}", sentence(&part("field").replace('_', " ")), part("suggested_value"));
            out.pairs = vec![pair("why", part("rationale")), pair("then", "It is kept as a note. Your profile changes only when you change it.")];
        }
        "RoleDefinitionSuggestion" if parsed.is_some() => {
            out.title = part("name");
            out.pairs = vec![
                pair("based on", part("parent")),
                pair("told", part("system_prompt_addendum")),
                pair("why", part("rationale")),
                pair("then", "It is kept as a note. A role is only made in your settings file."),
            ];
        }
        _ => {}
    }
    let does = match op_kind(op) {
        "SetScalar" if op_value(op).is_none() => {
            out.title = format!("Clear {about}");
            None
        }
        "SetScalar" => Some(format!("Replaces {about}")),
        // These say themselves what happens.
        "AppendList" if matches!(category, "ProfileHint" | "RoleDefinitionSuggestion") => None,
        "AppendList" => Some(format!("Adds to {about}")),
        "RemoveList" => {
            out.title = format!("Forget: {}", out.title);
            Some(format!("Takes away from {about}"))
        }
        "Revert" => {
            let target = op.get("target_delta_id").and_then(Value::as_str).unwrap_or_default();
            let was = earlier.iter().find(|d| d.delta_id == target).map(|d| change(&d.category, &d.op, &[]).title);
            out.title = format!("Took back: {}", was.unwrap_or_else(|| "an earlier change".into()));
            None
        }
        _ => None,
    };
    out.pairs.retain(|(_, value)| !value.trim().is_empty());
    out.pairs.extend(does.map(|does| pair("change", does)));
    out
}

/// The parts of a suggestion that can be reworded, by name. A note (a tip, a
/// role) can't be: it is only kept.
fn editable(category: &str, op: &Value) -> Vec<(&'static str, String)> {
    let Some(value) = op_value(op).filter(|_| op_kind(op) != "RemoveList") else { return Vec::new() };
    match category {
        "ProfileHint" | "RoleDefinitionSuggestion" => Vec::new(),
        "LearnedSkill" => LearnedSkill::from_json_value(value).map(|s| vec![("When", s.trigger), ("Does", s.procedure)]).unwrap_or_default(),
        _ => vec![("Approve it as", value.to_string())],
    }
}

/// The same suggestion with other words. The daemon checks and signs it as it
/// would a new one.
fn reworded(category: &str, op: &Value, words: &[(&'static str, String)]) -> Option<PersonaProposalResolution> {
    if words.iter().any(|(_, text)| text.trim().is_empty()) {
        return None;
    }
    let value = match (category, words) {
        ("LearnedSkill", [(_, trigger), (_, procedure)]) => {
            let mut skill = LearnedSkill::from_json_value(op_value(op)?)?;
            skill.trigger = trigger.trim().to_string();
            skill.procedure = procedure.trim().to_string();
            skill.to_json_value()
        }
        (_, [(_, text)]) => text.trim().to_string(),
        _ => return None,
    };
    let mut op = op.clone();
    op.as_object_mut()?.insert("value".into(), Value::String(value));
    let edited_op = serde_json::from_value::<ProposedPersonaDelta>(serde_json::json!({ "category": category, "op": op })).ok()?;
    Some(PersonaProposalResolution::ApproveWithEdit { edited_op })
}

// ---- a suggestion -----------------------------------------------------------

#[derive(Clone, PartialEq)]
enum Answering {
    /// Nothing more to say.
    Plain,
    Rewording(Vec<(&'static str, String)>),
    Refusing(String),
}

#[component]
pub fn SuggestionStrip(p: PersonaProposalSummary, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let agents = use_context::<Signal<AgentsState>>();
    let mut how = use_signal(|| Answering::Plain);
    // The tick at which it was answered: until it moves on, no second answer.
    let mut sent = use_signal(|| None::<u64>);
    let waiting = sent() == Some(agents.read().refresh_tick);
    let words = change(&p.category, &p.proposed_op, &agents.read().deltas);
    let mut pairs: Vec<_> = p.proposed_reason.iter().map(|why| pair("reason", &**why)).collect();
    pairs.extend(words.pairs.clone());
    let id = p.id.clone();
    let mut give = move |resolution: PersonaProposalResolution| {
        ws.send(FrontendMessage::ResolvePersonaProposal { id: format!("mc-agents-resolve-{id}"), proposal_id: id.clone(), resolution });
        sent.set(Some(agents.peek().refresh_tick));
    };
    let parts = editable(&p.category, &p.proposed_op);
    let can_reword = !parts.is_empty();
    let (category, op, field) = (p.category.clone(), p.proposed_op.clone(), p.id.clone());
    let empty = matches!(how(), Answering::Rewording(w) if w.iter().any(|(_, t)| t.trim().is_empty()));
    rsx! {
        Slip {
            kind: words.kind.clone(), title: words.title.clone(), status: "Approve this?", tone: Tone::Needs, open, press,
            Pairs { pairs }
            div { class: "foot",
                match how() {
                    Answering::Rewording(words) => rsx! {
                        div { class: "form",
                            for (i, (name, text)) in words.into_iter().enumerate() {
                                div { key: "{name}", class: "field-row",
                                    label { r#for: "say-{field}-{i}", "{name}" }
                                    textarea {
                                        id: "say-{field}-{i}", class: "input", rows: "3", value: "{text}",
                                        oninput: move |e| if let Answering::Rewording(w) = &mut *how.write() { w[i].1 = e.value(); },
                                    }
                                }
                            }
                        }
                    },
                    Answering::Refusing(why) => rsx! {
                        div { class: "name-form",
                            label { r#for: "why-{field}", "Why not (it is kept with the suggestion)" }
                            input { id: "why-{field}", class: "input", value: "{why}", oninput: move |e| how.set(Answering::Refusing(e.value())) }
                        }
                    },
                    Answering::Plain => rsx! {},
                }
                div { class: "answers",
                    if let Answering::Refusing(why) = how() {
                        button { class: "answer first", disabled: waiting, onclick: move |_| give(PersonaProposalResolution::Reject { reason: opt_str(&why) }), "Turn down" }
                        button { class: "answer", onclick: move |_| how.set(Answering::Plain), "Back" }
                    } else {
                        button {
                            class: "answer first", disabled: waiting || empty,
                            onclick: move |_| {
                                let answer = match &*how.peek() {
                                    Answering::Rewording(words) => reworded(&category, &op, words),
                                    _ => Some(PersonaProposalResolution::Approve),
                                };
                                if let Some(answer) = answer {
                                    give(answer);
                                }
                            },
                            "Approve"
                        }
                        if can_reword {
                            button {
                                class: "answer",
                                onclick: move |_| {
                                    let next = if *how.peek() == Answering::Plain { Answering::Rewording(parts.clone()) } else { Answering::Plain };
                                    how.set(next);
                                },
                                if how() == Answering::Plain { "Change it" } else { "Leave it as suggested" }
                            }
                        }
                        button { class: "answer", onclick: move |_| how.set(Answering::Refusing(String::new())), "Turn down" }
                    }
                }
            }
        }
    }
}

// ---- what you told it -------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Name,
    You,
    Style,
    Uses,
    Habits,
    Limits,
}

impl Field {
    const ALL: [Field; 6] = [Field::Name, Field::You, Field::Style, Field::Uses, Field::Habits, Field::Limits];

    /// Its name, what goes in, and an example.
    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Field::Name => ("name", "What it is called. Left empty, it is Aivyx PA.", "Aivyx PA"),
            Field::You => ("you", "Who you are, as far as it helps your assistant.", "Indie game developer, works from home"),
            Field::Style => ("style", "How it should write to you.", "Short, no preamble"),
            Field::Uses => ("uses", "What you mostly use it for, one to a line.", "Planning my week"),
            Field::Habits => ("habits", "How you like things done, one to a line.", "Ask before booking anything"),
            Field::Limits => ("limits", "What it must not do, one to a line. This is guidance: what it is able to do is set under Settings.", "Never write to my boss"),
        }
    }
}

fn field_text(p: &ProfileSummary, field: Field) -> String {
    match field {
        // The name it has when none was given isn't something you said.
        Field::Name if p.assistant_name_source == "toml" => p.assistant_name.clone(),
        Field::Name => String::new(),
        Field::You => p.operator_profile.clone().unwrap_or_default(),
        Field::Style => p.communication_style.clone().unwrap_or_default(),
        Field::Uses => p.primary_use_cases.join("\n"),
        Field::Habits => p.behavioral_preferences.join("\n"),
        Field::Limits => p.behavioral_constraints.join("\n"),
    }
}

/// Saves the fields in `typed`. The daemon takes the whole profile, so the
/// others go along as they are in the file.
fn save_fields(p: &ProfileSummary, typed: &HashMap<Field, String>) -> FrontendMessage {
    let of = |f: Field| typed.get(&f).cloned().unwrap_or_else(|| field_text(p, f));
    let list = |f: Field| opt_list(&of(f).lines().map(String::from).collect::<Vec<_>>());
    set_profile_query(opt_str(&of(Field::Name)), opt_str(&of(Field::You)), opt_str(&of(Field::Style)), list(Field::Uses), list(Field::Habits), list(Field::Limits))
}

/// A field's value on one line. On a narrow screen the kind isn't shown, so an
/// empty one says what is missing.
fn one_line(field: Field, text: &str) -> String {
    let said = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", ");
    if !said.is_empty() {
        return said;
    }
    match field {
        Field::You => "Nothing about you yet".into(),
        _ => format!("No {} yet", field.words().0),
    }
}

#[component]
fn FieldStrip(field: Field, profile: ProfileSummary, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let (kind, help, example) = field.words();
    let saved = field_text(&profile, field);
    let draft = agents.read().drafts.get(&field).cloned();
    let busy = !agents.read().saving.is_empty();
    let changed = draft.is_some();
    let text = draft.unwrap_or_else(|| saved.clone());
    let lines = if field == Field::Name { 1 } else { (text.lines().count() + 1).clamp(3, 10) };
    rsx! {
        Slip {
            kind, title: one_line(field, &saved), status: if changed { "Not saved" } else { "" }, tone: Tone::There, open, press,
            div { class: "page", div { class: "page-main",
                p { id: "help-{kind}", "{help}" }
                div { class: "form",
                    textarea {
                        class: "input", rows: "{lines}", placeholder: "{example}", "aria-label": "{kind}", "aria-describedby": "help-{kind}", value: "{text}",
                        oninput: move |e| {
                            let typed = e.value();
                            let mut a = agents.write();
                            if typed == saved { a.drafts.remove(&field); } else { a.drafts.insert(field, typed); }
                        },
                    }
                    div { class: "answers",
                        button {
                            class: "answer first", disabled: !changed || busy,
                            onclick: move |_| {
                                let mut a = agents.write();
                                if let Some(text) = a.drafts.get(&field).cloned() {
                                    ws.send(save_fields(&profile, &[(field, text)].into()));
                                    a.saving = vec![field];
                                }
                            },
                            "Save"
                        }
                        if changed {
                            button { class: "answer", disabled: busy, onclick: move |_| { agents.write().drafts.remove(&field); }, "Put it back" }
                        }
                    }
                }
            } }
        }
    }
}

/// All six fields under each other, saved together. For the set-up.
#[component]
pub fn ProfileForm(extra: Element) -> Element {
    let ws = use_context::<Sender>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let a = agents.read().clone();
    let Some(profile) = a.profile.clone() else { return rsx! { p { class: "place-note", "Loading." } } };
    let (changed, busy) = (!a.drafts.is_empty(), !a.saving.is_empty());
    let saved = profile.clone();
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            for field in Field::ALL {
                TextRow {
                    key: "{field:?}", id: "setup-{field:?}", label: sentence(field.words().0), help: field.words().1, example: field.words().2,
                    lines: if field == Field::Name { 1 } else { 2 }, value: a.drafts.get(&field).cloned().unwrap_or_else(|| field_text(&profile, field)),
                    on: {
                        let was = field_text(&profile, field);
                        move |typed: String| {
                            let mut a = agents.write();
                            if typed == was { a.drafts.remove(&field); } else { a.drafts.insert(field, typed); }
                        }
                    },
                }
            }
        } } }
        SaveFoot {
            changed, busy, save: "Save and go on",
            on_save: move |_| {
                let mut a = agents.write();
                a.notice = None;
                ws.send(save_fields(&saved, &a.drafts));
                a.saving = a.drafts.keys().copied().collect();
            },
            on_back: move |_| agents.write().drafts.clear(),
            {extra}
        }
    }
}

// ---- the page ---------------------------------------------------------------

/// What it learned, by kind.
fn learned(p: &EffectivePersonaSummary) -> Vec<(&'static str, Vec<String>)> {
    let one = |v: &Option<String>| v.iter().cloned().collect::<Vec<_>>();
    [
        ("What it knows about you", p.learned_context.clone()),
        ("Its character", p.character_traits.clone()),
        ("How it talks with you", p.communication_adaptations.clone()),
        ("What you went through together", p.relationship_milestones.clone()),
        ("How you like things done", p.behavioral_preferences.clone()),
        ("What it must not do", p.behavioral_constraints.clone()),
        ("What you use it for", p.primary_use_cases.clone()),
        ("The name it goes by", one(&p.assistant_name)),
        ("Who you are", one(&p.operator_profile)),
        ("How it writes", one(&p.communication_style)),
    ]
    .into_iter()
    .filter(|(_, items)| !items.is_empty())
    .collect()
}

#[derive(Clone, PartialEq)]
enum Opened {
    Suggestion(String),
    Field(Field),
    Learned(&'static str),
    First,
    Change(String),
}

#[component]
pub fn AgentsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut agents = use_context::<Signal<AgentsState>>();
    let mut open = use_signal(|| None::<Opened>);
    let mut all = use_signal(|| false);
    use_hook(|| {
        agents.write().notice = None;
        ws.send(get_profile_query());
    });
    // Only the tick may ask again: the answers write to the same state.
    let tick = use_memo(move || agents.read().refresh_tick);
    use_effect(move || {
        let _ = tick();
        ws.send(ask("mc-agents-persona", QueryPayload::GetEffectivePersona));
        ws.send(proposals_query());
        ws.send(history_length_query());
    });
    let mut toggle = move |what: Opened| {
        let next = if open.peek().as_ref() == Some(&what) { None } else { Some(what) };
        open.set(next);
    };
    let is = move |what: Opened| open.read().as_ref() == Some(&what);

    let st = agents.read().clone();
    let facets = st.persona.as_ref().map(learned).unwrap_or_default();
    let fresh = st.fresh();
    let listed = if all() { st.deltas.len() } else { CHANGES_SHOWN.min(st.deltas.len()) };
    let more = st.deltas_total as usize - listed.min(st.deltas_total as usize);
    let days = by_day(st.deltas[..listed].iter().map(|d| (d.approved_at_unix_ms, d.clone())), Local::now());
    rsx! {
        section { class: "place",
            if st.restart_required {
                p { class: "notice", role: "status", "Saved. Your assistant uses it after a restart: aivyx-pa daemon stop, then aivyx-pa daemon run." }
            }
            if let Some((ok, text)) = st.notice.clone() {
                p { class: if ok { "notice" } else { "notice err" }, role: "status", {visible(&text).into_owned()} }
            }
            if !st.proposals.is_empty() {
                h2 { class: "place-day", "Suggested to you" }
                ol { class: "strips", "aria-label": "Suggested to you",
                    for p in st.proposals.clone() {
                        SuggestionStrip {
                            key: "{p.id}", open: is(Opened::Suggestion(p.id.clone())),
                            press: { let id = p.id.clone(); move |_| toggle(Opened::Suggestion(id.clone())) },
                            p: p.clone(),
                        }
                    }
                }
            }
            h2 { class: "place-day", "What you told it" }
            if let Some(profile) = st.profile.clone() {
                ol { class: "strips", "aria-label": "What you told it",
                    for field in Field::ALL {
                        FieldStrip { key: "{field:?}", field, profile: profile.clone(), open: is(Opened::Field(field)), press: move |_| toggle(Opened::Field(field)) }
                    }
                }
            } else {
                p { class: "place-note", "Loading." }
            }
            h2 { class: "place-day", "What it learned" }
            if fresh {
                ol { class: "strips", "aria-label": "What it learned",
                    Slip {
                        kind: "new", title: "Give it a character to start with", tone: Tone::Folded, open: is(Opened::First), press: move |_| toggle(Opened::First),
                        FirstCharacter {}
                    }
                }
            } else if facets.is_empty() {
                p { class: "place-note", "Nothing yet. It suggests what it learns, and you decide." }
            }
            ol { class: "strips", "aria-label": "What it learned",
                for (title, items) in facets {
                    Slip {
                        key: "{title}", kind: "learned", title, amount: items.len().to_string(), tone: Tone::There,
                        open: is(Opened::Learned(title)), press: move |_| toggle(Opened::Learned(title)),
                        div { class: "page", div { class: "page-main",
                            for (i, item) in items.into_iter().enumerate() {
                                p { key: "{i}", {shown(&item)} }
                            }
                        } }
                    }
                }
            }
            for (day, changes) in days {
                h2 { class: "place-day", key: "{day}", "Changed {in_sentence(&day)}" }
                ol { class: "strips", key: "{day} strips", "aria-label": "Changed {in_sentence(&day)}",
                    for d in changes {
                        ChangeStrip {
                            key: "{d.delta_id}", open: is(Opened::Change(d.delta_id.clone())),
                            press: { let id = d.delta_id.clone(); move |_| toggle(Opened::Change(id.clone())) },
                            words: change(&d.category, &d.op, &st.deltas), d: d.clone(),
                        }
                    }
                }
            }
            if more > 0 && listed as u64 >= HISTORY_MOST {
                p { class: "place-note", "{more} earlier changes aren't shown here." }
            } else if more > 0 {
                ol { class: "strips", "aria-label": "Earlier changes",
                    Slip {
                        kind: "changes", title: "{more} earlier", tone: Tone::Folded,
                        press: move |_| {
                            // The first press shows what is here, the next ones fetch more.
                            if all() {
                                let a = agents.peek();
                                ws.send(history_query(a.deltas_total, a.deltas.len() as u64 + HISTORY_PAGE));
                            }
                            all.set(true);
                        },
                    }
                }
            }
        }
    }
}

/// An approved change. It can be taken back, which is a change of its own.
#[component]
fn ChangeStrip(d: PersonaDeltaSummary, words: Change, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut sure = use_signal(|| false);
    let mut pairs = words.pairs.clone();
    if d.proposal_id == "genesis-seed" {
        pairs.push(pair("from", "The character you gave it to start with"));
    }
    if pairs.is_empty() {
        pairs.push(pair("change", words.title.clone()));
    }
    let id = d.delta_id.clone();
    rsx! {
        Slip {
            when: clock(d.approved_at_unix_ms), kind: words.kind, title: words.title, tone: Tone::Done, open, press,
            Pairs { pairs }
            div { class: "foot plain", div { class: "answers",
                button {
                    class: "answer",
                    onclick: move |_| {
                        if sure() {
                            ws.send(FrontendMessage::RevertPersonaDelta { id: format!("mc-agents-revert-{id}"), target_delta_id: id.clone() });
                        }
                        sure.toggle();
                    },
                    if sure() { "Yes, take it back" } else { "Take it back" }
                }
                if sure() {
                    button { class: "answer", onclick: move |_| sure.set(false), "Leave it" }
                }
            } }
        }
    }
}

/// Who wrote a skill.
pub fn author(skill: &LearnedSkill) -> &'static str {
    match skill.provenance.author {
        SkillAuthor::Agent => "Your assistant",
        SkillAuthor::Operator => "You",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn delta(seq: u64, category: &str, op: Value) -> PersonaDeltaSummary {
        PersonaDeltaSummary {
            seq,
            delta_id: format!("d{seq}"),
            proposed_at_unix_ms: 0,
            approved_at_unix_ms: 0,
            proposal_id: String::new(),
            category: category.into(),
            op,
            mac_hex: String::new(),
        }
    }

    fn add(value: &str) -> Value {
        json!({ "kind": "AppendList", "value": value })
    }

    fn skill() -> LearnedSkill {
        LearnedSkill { name: "weekly-letter".into(), trigger: "On Fridays".into(), procedure: "Sum up the week.".into(), version: 3, ..Default::default() }
    }

    #[test]
    fn every_kind_of_change_has_words() {
        let all = [
            "AssistantName", "OperatorProfile", "CommunicationStyle", "PrimaryUseCases", "BehavioralPreferences", "BehavioralConstraints", "LearnedContext",
            "CommunicationAdaptations", "CharacterTraits", "RelationshipMilestones", "LearnedSkill", "ProfileHint", "RoleDefinitionSuggestion",
        ];
        for category in all {
            let known = serde_json::from_value::<aivyx_ipc::persona::PersonaDeltaCategory>(json!(category));
            assert!(known.is_ok() && category_words(category).0 != "change", "{category}");
        }
    }

    #[test]
    fn a_change_says_what_it_is_and_not_its_json() {
        let c = change("CharacterTraits", &add("Dry humour"), &[]);
        assert_eq!((c.kind.as_str(), c.title.as_str()), ("trait", "Dry humour"));
        assert_eq!(c.pairs, [pair("change", "Adds to its character")]);

        let c = change("LearnedSkill", &add(&skill().to_json_value()), &[]);
        assert_eq!(c.title, "weekly-letter");
        assert_eq!(c.pairs[..2], [pair("when", "On Fridays"), pair("does", "Sum up the week.")]);

        let tip = json!({ "field": "communication_style", "suggested_value": "Short", "rationale": "You cut every reply." }).to_string();
        assert_eq!(change("ProfileHint", &add(&tip), &[]).title, "Communication style: Short");

        assert_eq!(change("CommunicationStyle", &json!({ "kind": "SetScalar", "value": null }), &[]).title, "Clear how it writes");
        assert_eq!(change("LearnedContext", &json!({ "kind": "RemoveList", "value": "Lives in Perth" }), &[]).title, "Forget: Lives in Perth");
        // Something this page doesn't know, or that is broken, is shown as it is.
        assert_eq!(change("LearnedSkill", &add("{broken"), &[]).title, "{broken");
    }

    #[test]
    fn a_change_that_took_one_back_names_it() {
        let earlier = [delta(0, "CharacterTraits", add("Dry humour"))];
        let back = |id: &str| json!({ "kind": "Revert", "target_delta_id": id });
        assert_eq!(change("CharacterTraits", &back("d0"), &earlier).title, "Took back: Dry humour");
        assert_eq!(change("CharacterTraits", &back("gone"), &earlier).title, "Took back: an earlier change");
    }

    #[test]
    fn a_reworded_suggestion_keeps_the_rest() {
        let op = add(&skill().to_json_value());
        let parts = editable("LearnedSkill", &op);
        assert_eq!(parts.iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["When", "Does"]);
        let answer = reworded("LearnedSkill", &op, &[("When", "On Sundays".into()), parts[1].clone()]);
        let Some(PersonaProposalResolution::ApproveWithEdit { edited_op }) = answer else { panic!("{answer:?}") };
        let aivyx_ipc::persona::PersonaDeltaOp::AppendList { value } = edited_op.op else { panic!() };
        assert_eq!(LearnedSkill::from_json_value(&value), Some(LearnedSkill { trigger: "On Sundays".into(), ..skill() }));

        assert!(reworded("CharacterTraits", &add("Dry"), &[("Approve it as", "Warm".into())]).is_some());
        assert!(reworded("CharacterTraits", &add("Dry"), &[("Approve it as", "  ".into())]).is_none());
        assert!(editable("ProfileHint", &add("{}")).is_empty());
        assert!(editable("CharacterTraits", &json!({ "kind": "RemoveList", "value": "x" })).is_empty());
    }

    fn profile() -> ProfileSummary {
        ProfileSummary {
            assistant_name: "Aivyx PA".into(),
            assistant_name_source: "default".into(),
            operator_profile: Some("A gardener".into()),
            communication_style: None,
            primary_use_cases: vec!["Plans".into(), "Letters".into()],
            behavioral_preferences: vec![],
            behavioral_constraints: vec!["No calls".into()],
            injection_enabled: true,
        }
    }

    #[test]
    fn the_skills_it_starts_with_are_not_a_character() {
        let mut a = AgentsState::default();
        assert!(!a.fresh(), "not before it is known");
        let mut persona: EffectivePersonaSummary = serde_json::from_value(serde_json::json!({
            "assistant_name": null, "operator_profile": null, "communication_style": null,
            "primary_use_cases": [], "behavioral_preferences": [], "behavioral_constraints": [], "learned_context": [],
            "communication_adaptations": [], "character_traits": [], "relationship_milestones": [], "is_non_empty": true,
        })).unwrap();
        a.persona = Some(persona.clone());
        assert!(a.fresh());
        persona.character_traits.push("Dry".into());
        a.persona = Some(persona);
        assert!(!a.fresh());
    }

    #[test]
    fn a_profile_the_model_wrote_is_only_typed_and_leaves_out_nothing_of_yours() {
        let mut a = AgentsState { profile: Some(profile()), writing_profile: true, ..Default::default() };
        a.profile_written(Ok(ProfileDraftWire { communication_style: Some("Short".into()), ..Default::default() }));
        assert!(!a.writing_profile);
        assert_eq!(a.drafts.keys().copied().collect::<Vec<_>>(), [Field::Style], "what it left out isn't cleared");
        a.profile_written(Err("no model".into()));
        assert_eq!(a.drafts.len(), 1);
    }

    #[test]
    fn saving_one_field_leaves_the_others_as_they_are() {
        let FrontendMessage::Query { payload, .. } = save_fields(&profile(), &[(Field::Uses, "Plans\n\n Travel ".to_string())].into()) else { panic!() };
        let QueryPayload::SetProfile { assistant_name, operator_profile, primary_use_cases, behavioral_constraints, communication_style, .. } = payload else { panic!() };
        assert_eq!(primary_use_cases, Some(vec!["Plans".into(), "Travel".into()]));
        assert_eq!((assistant_name, communication_style), (None, None), "a default isn't written down as said");
        assert_eq!((operator_profile, behavioral_constraints), (Some("A gardener".into()), Some(vec!["No calls".into()])));
        assert_eq!(one_line(Field::Uses, "Plans\n\n Travel "), "Plans, Travel");
        assert_eq!((one_line(Field::You, ""), one_line(Field::Limits, " ")), ("Nothing about you yet".into(), "No limits yet".into()));
    }

    #[test]
    fn a_refused_save_keeps_what_was_typed() {
        let mut a = AgentsState { saving: vec![Field::You], ..Default::default() };
        a.drafts.insert(Field::You, "A baker".into());
        a.drafts.insert(Field::Style, "Short".into());
        a.refused("disk full".into());
        assert_eq!((a.drafts.len(), a.saving.len()), (2, 0));
        a.saving = vec![Field::You];
        a.profile_saved(profile(), true);
        assert_eq!(a.drafts.keys().copied().collect::<Vec<_>>(), [Field::Style], "only the saved one is done");
        assert!(a.restart_required);
    }

    #[test]
    fn the_newest_changes_are_asked_for_and_not_the_first_ones() {
        let mut a = AgentsState::default();
        let next = on_history(&mut a, HISTORY_LENGTH, vec![delta(0, "CharacterTraits", add("a"))], 130);
        let Some(FrontendMessage::Query { id, payload: QueryPayload::ListPersonaDeltas { from_seq, limit } }) = next else { panic!("{next:?}") };
        assert_eq!((from_seq, limit), (80, 50));
        assert!(a.deltas.is_empty());
        assert!(on_history(&mut a, &id, vec![delta(128, "X", add("a")), delta(129, "X", add("b"))], 130).is_none());
        assert_eq!(a.deltas[0].seq, 129);
        // Only one, or none: that is already all.
        assert!(on_history(&mut a, HISTORY_LENGTH, vec![delta(0, "X", add("a"))], 1).is_none());
        assert_eq!(a.deltas.len(), 1);
        assert!(on_history(&mut a, HISTORY_LENGTH, vec![], 0).is_none());
        assert!(a.deltas.is_empty());
    }

    #[test]
    fn a_long_history_still_starts_at_the_newest_change() {
        let FrontendMessage::Query { payload: QueryPayload::ListPersonaDeltas { from_seq, limit }, .. } = history_query(900, 550) else { panic!() };
        assert_eq!(from_seq + u64::from(limit), 900);
    }

    #[test]
    fn a_new_connection_frees_an_answer_that_got_lost() {
        let mut a = AgentsState::default();
        let sent = a.refresh_tick;
        a.connected();
        assert_ne!(a.refresh_tick, sent);
    }
}

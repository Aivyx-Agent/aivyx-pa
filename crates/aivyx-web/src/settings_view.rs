//! What the assistant may do, what it runs on, and when it writes to you: a
//! strip for each setting, with its value as the title. The daemon reads these
//! when it starts, so a saved one works after a restart. What isn't saved
//! stays, also over a look at another page.

use aivyx_ipc::protocol::{
    EmbeddingConfigView, FrontendMessage, MemoryProfileConfigView, NotifyTargetConfigView, ProactiveConfigView, QueryPayload, SettingsSnapshot,
};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::form::{CheckRow, Choice, Choices, SaveFoot, TextRow, choice, filled, number};
use crate::slip::{PairRows, Slip, Tone, sentence};
use crate::{NotificationsState, Sender, record_view, select_value, stored_value, UNSET_OPTION};

// ---- state ------------------------------------------------------------------

/// The settings that are saved on their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Access,
    Autonomy,
    Loops,
    Recall,
    Embedding,
    Messages,
}

impl Part {
    const ALL: [Part; 6] = [Part::Access, Part::Autonomy, Part::Loops, Part::Recall, Part::Embedding, Part::Messages];

    fn set_id(self) -> &'static str {
        match self {
            Part::Access => "mc-settings-access-set",
            Part::Autonomy => "mc-settings-autonomy-set",
            Part::Loops => "mc-settings-loops-set",
            Part::Recall => "mc-settings-recall-set",
            Part::Embedding => "mc-settings-embedding-set",
            Part::Messages => "mc-settings-messages-set",
        }
    }

    fn of(id: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.set_id() == id)
    }
}

#[derive(Clone, Default, PartialEq)]
struct Reach {
    level: String,
    root: String,
}

#[derive(Clone, Default, PartialEq)]
struct EmbeddingText {
    base_url: String,
    model: String,
    dimensions: String,
    api_key: String,
}

#[derive(Clone, Default, PartialEq)]
struct MessagesText {
    enabled: bool,
    target: String,
    most: String,
    within: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct SettingsState {
    pub snapshot: Option<SettingsSnapshot>,
    pub memory_profile: Option<MemoryProfileConfigView>,
    pub embedding: Option<EmbeddingConfigView>,
    pub proactive: Option<ProactiveConfigView>,
    /// Something was saved that the running daemon doesn't use yet.
    pub restart_required: bool,
    /// Reading the settings failed.
    trouble: Option<String>,
    /// Saving this one failed.
    refused: Option<(Part, String)>,
    saving: Option<Part>,
    reach: Option<Reach>,
    autonomy: Option<String>,
    recall: Option<String>,
    embedding_text: Option<EmbeddingText>,
    messages: Option<MessagesText>,
}

impl SettingsState {
    /// The answer to a save. Only what was saved stops being unsaved.
    pub fn saved(&mut self, id: &str) {
        self.restart_required = true;
        self.refused = None;
        let Some(part) = Part::of(id) else { return };
        self.saving = self.saving.filter(|p| *p != part);
        self.put_back(part);
    }

    pub fn failed(&mut self, id: &str, why: String) {
        match Part::of(id) {
            Some(part) => {
                self.saving = self.saving.filter(|p| *p != part);
                self.refused = Some((part, why));
            }
            None => self.trouble = Some(why),
        }
    }

    /// The daemon is new or back: a save it was sent before, it won't answer.
    pub fn connected(&mut self) {
        self.saving = None;
        self.trouble = None;
    }

    /// Something was typed, so what was wrong with it may be put right.
    fn typing(&mut self, part: Part) -> &mut Self {
        self.refused = self.refused.take().filter(|(p, _)| *p != part);
        self
    }

    fn put_back(&mut self, part: Part) {
        self.typing(part);
        match part {
            Part::Access => self.reach = None,
            Part::Autonomy => self.autonomy = None,
            Part::Loops => {}
            Part::Recall => self.recall = None,
            Part::Embedding => self.embedding_text = None,
            Part::Messages => self.messages = None,
        }
    }

    fn is_changed(&self, part: Part) -> bool {
        match part {
            Part::Access => self.reach.is_some(),
            Part::Autonomy => self.autonomy.is_some(),
            Part::Loops => false,
            Part::Recall => self.recall.is_some(),
            Part::Embedding => self.embedding_text.is_some(),
            Part::Messages => self.messages.is_some(),
        }
    }

    fn why_not(&self, part: Part) -> Option<String> {
        self.refused.as_ref().filter(|(p, _)| *p == part).map(|(_, why)| why.clone())
    }

    fn status(&self, part: Part) -> &'static str {
        if self.is_changed(part) { "Not saved" } else { "" }
    }
}

fn ask(id: &str, payload: QueryPayload) -> FrontendMessage {
    FrontendMessage::Query { id: id.into(), payload }
}

pub fn get_settings_query() -> FrontendMessage {
    ask("mc-settings-get", QueryPayload::GetSettings)
}

pub fn memory_profile_config_query() -> FrontendMessage {
    ask("mc-settings-recall", QueryPayload::GetMemoryProfileConfig)
}

/// Sends a save and says so, or says why it can't be sent.
fn save(ws: Sender, mut settings: Signal<SettingsState>, part: Part, payload: Result<QueryPayload, String>) {
    let mut s = settings.write();
    match payload {
        Ok(payload) => {
            s.refused = None;
            s.saving = Some(part);
            ws.send(ask(part.set_id(), payload));
        }
        Err(why) => s.refused = Some((part, why)),
    }
}

// ---- words --------------------------------------------------------------------

/// What an access level is called on a strip.
pub fn access_title(level: &str) -> String {
    match level {
        "sandbox" => "Its own folder only".into(),
        "workspace" => "One folder you chose".into(),
        "home" => "Your home directory".into(),
        "full" => "The whole machine".into(),
        "custom" => "The folders in your settings file".into(),
        other => sentence(&visible(other)),
    }
}

fn access_choices(now: &str) -> Vec<Choice> {
    let mut all = vec![
        choice("sandbox", "Its own folder only", "The safest. It reads and writes nothing else."),
        choice("workspace", "One folder you choose", "Such as a project. Files and commands work inside it."),
        choice("home", "Your home directory", "Documents, projects and downloads."),
        choice("full", "The whole machine", "Every file, system files included."),
    ];
    if now == "custom" {
        all.push(choice("custom", "The folders in your settings file", "What it has now."));
    }
    all
}

/// Why to look twice at a wider reach, and the words of the yes.
fn access_question(reach: &Reach) -> Option<(String, String)> {
    let why = match reach.level.as_str() {
        "sandbox" => return None,
        "full" => "It can then read and change every file on this machine, system files included, and run commands anywhere.".to_string(),
        "home" => "It can then read and change everything in your home directory, and run commands there.".to_string(),
        _ if reach.root.trim().is_empty() => "It can then read and change everything in that folder, and run commands there.".to_string(),
        _ => format!("It can then read and change everything in {}, and run commands there.", visible(reach.root.trim())),
    };
    Some((why, "Yes, let it".into()))
}

fn access_payload(reach: &Reach) -> Result<QueryPayload, String> {
    let needs_root = matches!(reach.level.as_str(), "workspace" | "custom");
    let root = filled(&reach.root).filter(|_| needs_root);
    if needs_root && root.is_none() {
        return Err("Say which folder.".into());
    }
    Ok(QueryPayload::SetAccessLevel { level: reach.level.clone(), root, confirm: reach.level != "sandbox" })
}

fn autonomy_choices() -> Vec<Choice> {
    vec![
        choice("manual", "Asks before every change", "Also before it saves a note. Looking things up doesn't ask."),
        choice("assisted", "Asks before what can't be undone", "Deleting, overwriting, sending. This is where it starts."),
        choice("supervised", "May work through its backlog alone", "What can't be undone still waits for you."),
        choice("autonomous", "Works on its own", "As above, and routines it makes start without your approval."),
        choice("unleashed", "Deletes and overwrites without asking", "Only for a machine that has nothing else on it. Messages to others still ask."),
    ]
}

fn autonomy_title(level: &str) -> String {
    autonomy_choices().into_iter().find(|c| c.value == level).map_or_else(|| sentence(&visible(level)), |c| c.name)
}

fn autonomy_question(level: &str) -> Option<(String, String)> {
    let why = match level {
        "autonomous" => "It will then work towards goals while you are away, within its limits. What can't be undone still waits for you.",
        "unleashed" => "It will then act alone, and delete and overwrite without asking. Choose this only on a machine where anything may be lost.",
        _ => return None,
    };
    Some((why.into(), "Yes, let it".into()))
}

fn recall_choices() -> Vec<Choice> {
    vec![
        choice("off", "Doesn't look for memories by itself", "It remembers only when asked to look."),
        choice("lite", "Finds memories by their words", "No other model is needed."),
        choice("smart", "Finds memories by their meaning", "It also writes the Wiki and the Graph. This needs a model for meaning, below."),
    ]
}

fn recall_title(profile: &str) -> String {
    recall_choices().into_iter().find(|c| c.value == profile).map_or_else(|| sentence(&visible(profile)), |c| c.name)
}

/// `24 hours`, `90 seconds`.
fn span(secs: u64) -> String {
    let (n, unit) = match secs {
        s if s > 0 && s % 86_400 == 0 => (s / 86_400, "day"),
        s if s > 0 && s % 3_600 == 0 => (s / 3_600, "hour"),
        s if s > 0 && s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") }
}

fn messages_title(p: &ProactiveConfigView) -> String {
    match &p.target {
        Some(target) if p.enabled => format!("May write to you first, through {target}"),
        _ if p.enabled => "May write to you first, but has no way to".into(),
        _ => "Never writes to you first".into(),
    }
}

fn embedding_text(c: &EmbeddingConfigView) -> EmbeddingText {
    EmbeddingText {
        base_url: c.base_url.clone().unwrap_or_default(),
        model: c.model.clone().unwrap_or_default(),
        dimensions: c.dimensions.map(|d| d.to_string()).unwrap_or_default(),
        api_key: String::new(),
    }
}

/// The daemon takes an empty field as "leave it as it is", so an emptied one
/// is refused here instead of looking saved.
fn embedding_payload(t: &EmbeddingText) -> Result<QueryPayload, String> {
    let (Some(base_url), Some(model)) = (filled(&t.base_url), filled(&t.model)) else {
        return Err("Fill in the address, the model and its vector size.".into());
    };
    let dimensions = number(&t.dimensions, "The vector size")?;
    let dimensions = u32::try_from(dimensions).ok().filter(|d| *d > 0).ok_or("That vector size can't be right.")?;
    Ok(QueryPayload::SetEmbeddingConfig { base_url: Some(base_url), model: Some(model), api_key: filled(&t.api_key).map(Into::into), dimensions: Some(dimensions) })
}

fn messages_text(p: &ProactiveConfigView) -> MessagesText {
    MessagesText { enabled: p.enabled, target: p.target.clone().unwrap_or_default(), most: p.max_per_window.to_string(), within: p.window_secs.to_string() }
}

fn messages_payload(t: &MessagesText) -> Result<QueryPayload, String> {
    if t.enabled && t.target.is_empty() {
        return Err("Choose how it may reach you.".into());
    }
    let most = u32::try_from(number(&t.most, "The most messages")?).map_err(|_| "That is too many messages.")?;
    Ok(QueryPayload::SetProactiveConfig {
        enabled: Some(t.enabled),
        target: filled(&t.target),
        max_per_window: Some(most),
        window_secs: Some(number(&t.within, "The number of seconds")?),
    })
}

// ---- the page -----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Opened {
    Part(Part),
    Model,
}

#[component]
pub fn SettingsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let targets = use_context::<Signal<NotificationsState>>();
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| {
        settings.write().trouble = None;
        ws.send(get_settings_query());
        ws.send(memory_profile_config_query());
        ws.send(ask("mc-settings-embedding", QueryPayload::GetEmbeddingConfig));
        ws.send(ask("mc-settings-messages", QueryPayload::GetProactiveConfig));
        ws.send(record_view::notify_target_configs_query());
    });
    let mut toggle = move |what: Opened| {
        let next = if *open.peek() == Some(what) { None } else { Some(what) };
        open.set(next);
    };
    let is = move |what: Opened| open() == Some(what);
    let st = settings.read().clone();
    rsx! {
        section { class: "place",
            RestartNote { due: st.restart_required }
            if let Some(why) = st.trouble.clone() {
                p { class: "notice err", role: "alert", {visible(&why).into_owned()} }
            }
            if let Some(s) = st.snapshot.clone() {
                h2 { class: "place-day", "What it may do" }
                ol { class: "strips", "aria-label": "What it may do",
                    Slip {
                        kind: "reach", title: access_title(&s.access_level), status: st.status(Part::Access), tone: Tone::There,
                        open: is(Opened::Part(Part::Access)), press: move |_| toggle(Opened::Part(Part::Access)),
                        AccessPage {}
                    }
                    Slip {
                        kind: "alone", title: autonomy_title(&s.autonomy_level), status: st.status(Part::Autonomy), tone: Tone::There,
                        open: is(Opened::Part(Part::Autonomy)), press: move |_| toggle(Opened::Part(Part::Autonomy)),
                        AutonomyPage { now: s.autonomy_level.clone(), areas: s.autonomy_overrides.clone() }
                    }
                    Slip {
                        kind: "repeats", title: if s.cycle_detection { "Stops when it repeats itself" } else { "Goes on when it repeats itself" }, tone: Tone::There,
                        open: is(Opened::Part(Part::Loops)), press: move |_| toggle(Opened::Part(Part::Loops)),
                        LoopsPage { on: s.cycle_detection }
                    }
                }
                h2 { class: "place-day", "What it runs on" }
                ol { class: "strips", "aria-label": "What it runs on",
                    Slip {
                        kind: "model", title: s.model.clone(), amount: s.provider.clone(), tone: Tone::There,
                        open: is(Opened::Model), press: move |_| toggle(Opened::Model),
                        div { class: "page", div { class: "page-main",
                            PairRows { pairs: vec![
                                ("from".into(), s.provider.clone()),
                                ("context".into(), s.num_ctx.map_or("What the model has".into(), |n| format!("{} tokens", crate::routing::with_thousands(u64::from(n))))),
                            ] }
                            p { class: "remark", "To run another model, use aivyx-pa init. Your models run on your own machines, so they cost nothing; aivyx-pa cost counts turns and tokens." }
                        } }
                    }
                    if let Some(c) = st.memory_profile.clone() {
                        Slip {
                            kind: "recall", title: recall_title(&c.profile), status: st.status(Part::Recall), tone: Tone::There,
                            open: is(Opened::Part(Part::Recall)), press: move |_| toggle(Opened::Part(Part::Recall)),
                            RecallPage { now: c.profile.clone() }
                        }
                    }
                    if let Some(c) = st.embedding.clone() {
                        Slip {
                            kind: "meaning", title: c.model.clone().filter(|m| !m.is_empty()).unwrap_or_else(|| "No model for meaning".into()),
                            amount: if s.embeddings_available { "in use" } else { "" }, status: st.status(Part::Embedding), tone: Tone::There,
                            open: is(Opened::Part(Part::Embedding)), press: move |_| toggle(Opened::Part(Part::Embedding)),
                            EmbeddingPage { now: c.clone() }
                        }
                    }
                }
                if let Some(c) = st.proactive.clone() {
                    h2 { class: "place-day", "When it writes to you" }
                    ol { class: "strips", "aria-label": "When it writes to you",
                        Slip {
                            kind: "messages", title: messages_title(&c), amount: if c.enabled { format!("{} in {}", c.max_per_window, span(c.window_secs)) } else { String::new() },
                            status: st.status(Part::Messages), tone: Tone::There,
                            open: is(Opened::Part(Part::Messages)), press: move |_| toggle(Opened::Part(Part::Messages)),
                            MessagesPage { now: c.clone(), targets: targets().configs.clone() }
                        }
                    }
                }
            } else if st.trouble.is_none() {
                p { class: "place-note", "Loading." }
            }
        }
    }
}

/// Shown while something is saved that the running daemon doesn't use.
#[component]
pub fn RestartNote(due: bool) -> Element {
    rsx! {
        if due {
            p { class: "notice", role: "status", "Saved. It works after a restart: aivyx-pa daemon stop, then aivyx-pa daemon run." }
        }
    }
}

/// How far it reaches. The set-up shows this as well.
#[component]
pub fn AccessPage() -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    let Some(s) = st.snapshot.clone() else { return rsx! { div { class: "page", div { class: "page-main", p { "Loading." } } } } };
    let has_root = matches!(s.access_level.as_str(), "workspace" | "custom");
    let saved = Reach { level: s.access_level.clone(), root: if has_root { s.fs_root.clone() } else { String::new() } };
    let reach = st.reach.clone().unwrap_or_else(|| saved.clone());
    let needs_root = matches!(reach.level.as_str(), "workspace" | "custom");
    let typed = use_callback(move |r: Reach| settings.write().typing(Part::Access).reach = Some(r).filter(|r| *r != saved));
    let (for_level, for_root, sent) = (reach.clone(), reach.clone(), reach.clone());
    // Without a folder there is nothing to say yes to yet.
    let sure = access_question(&reach).filter(|_| access_payload(&reach).is_ok());
    rsx! {
        div { class: "page", div { class: "page-main",
            p { {format!("It reaches {} now. Keys, passwords and its own store stay out of reach at every level.", visible(&s.fs_root))} }
            Choices {
                name: "access", label: "How far it reaches", chosen: reach.level.clone(), choices: access_choices(&s.access_level),
                on: move |level| typed(Reach { level, ..for_level.clone() }),
            }
            if needs_root {
                div { class: "form",
                    TextRow { id: "access-root", label: "Folder", value: reach.root.clone(), example: "/home/you/project", on: move |root| typed(Reach { root, ..for_root.clone() }) }
                }
            }
        } }
        SaveFoot {
            changed: st.is_changed(Part::Access), busy: st.saving == Some(Part::Access), trouble: st.why_not(Part::Access), sure,
            on_save: move |_| save(ws, settings, Part::Access, access_payload(&sent)),
            on_back: move |_| settings.write().put_back(Part::Access),
        }
    }
}

#[component]
fn AutonomyPage(now: String, areas: Vec<(String, String)>) -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    let level = st.autonomy.clone().unwrap_or_else(|| now.clone());
    let sent = level.clone();
    rsx! {
        div { class: "page", div { class: "page-main",
            Choices {
                name: "autonomy", label: "How much it does alone", chosen: level.clone(), choices: autonomy_choices(),
                on: move |level: String| settings.write().typing(Part::Autonomy).autonomy = Some(level).filter(|l| *l != now),
            }
            if !areas.is_empty() {
                h3 { "Set apart in your settings file" }
                PairRows { pairs: areas.into_iter().map(|(area, level)| (area, autonomy_title(&level))).collect::<Vec<_>>() }
            }
            p { class: "remark", "A level for one area, such as mail, is set in aivyx-pa.toml." }
        } }
        SaveFoot {
            changed: st.is_changed(Part::Autonomy), busy: st.saving == Some(Part::Autonomy), trouble: st.why_not(Part::Autonomy), sure: autonomy_question(&level),
            on_save: move |_| save(ws, settings, Part::Autonomy, Ok(QueryPayload::SetAutonomyLevel { level: sent.clone(), confirm: autonomy_question(&sent).is_some() })),
            on_back: move |_| settings.write().put_back(Part::Autonomy),
        }
    }
}

#[component]
fn LoopsPage(on: bool) -> Element {
    let ws = use_context::<Sender>();
    let settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    rsx! {
        div { class: "page", div { class: "page-main",
            p { "It stops when it does the same few steps over and over without getting further. Teams that work alone always stop, whatever this says." }
        } }
        div { class: "foot plain",
            if let Some(why) = st.why_not(Part::Loops) {
                p { class: "warning trouble", role: "alert", {visible(&why).into_owned()} }
            }
            div { class: "answers",
                button {
                    class: "answer", disabled: st.saving == Some(Part::Loops),
                    onclick: move |_| save(ws, settings, Part::Loops, Ok(QueryPayload::SetCycleDetection { enabled: !on })),
                    if on { "Let it go on" } else { "Make it stop" }
                }
            }
        }
    }
}

#[component]
fn RecallPage(now: String) -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    let profile = st.recall.clone().unwrap_or_else(|| now.clone());
    let sent = profile.clone();
    rsx! {
        div { class: "page", div { class: "page-main",
            Choices {
                name: "recall", label: "How it finds memories", chosen: profile, choices: recall_choices(),
                on: move |p: String| settings.write().typing(Part::Recall).recall = Some(p).filter(|p| *p != now),
            }
        } }
        SaveFoot {
            changed: st.is_changed(Part::Recall), busy: st.saving == Some(Part::Recall), trouble: st.why_not(Part::Recall),
            on_save: move |_| save(ws, settings, Part::Recall, Ok(QueryPayload::SetMemoryProfile { profile: sent.clone() })),
            on_back: move |_| settings.write().put_back(Part::Recall),
        }
    }
}

#[component]
fn EmbeddingPage(now: EmbeddingConfigView) -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    let saved = embedding_text(&now);
    let text = st.embedding_text.clone().unwrap_or_else(|| saved.clone());
    let (shown, sent) = (text.clone(), text.clone());
    let change = use_callback(move |edit: (fn(&mut EmbeddingText, String), String)| {
        let mut next = text.clone();
        edit.0(&mut next, edit.1);
        settings.write().typing(Part::Embedding).embedding_text = Some(next).filter(|t| *t != saved);
    });
    rsx! {
        div { class: "page", div { class: "page-main",
            p { "This model turns memories into numbers, so that they can be found by what they mean. It must run on your own machines." }
            div { class: "form",
                TextRow { id: "emb-url", label: "Address", value: shown.base_url, example: "http://127.0.0.1:11434", on: move |v| change((|t, v| t.base_url = v, v)) }
                TextRow { id: "emb-model", label: "Model", value: shown.model, example: "nomic-embed-text", on: move |v| change((|t, v| t.model = v, v)) }
                TextRow { id: "emb-size", label: "Vector size", value: shown.dimensions, example: "768", help: "768 for nomic-embed-text.", on: move |v| change((|t, v| t.dimensions = v, v)) }
                TextRow {
                    id: "emb-key", label: "Key", kind: "password", value: shown.api_key, example: if now.api_key.configured { "Kept as it is" } else { "None" },
                    help: "Only if your server asks for one.", on: move |v| change((|t, v| t.api_key = v, v)),
                }
            }
        } }
        SaveFoot {
            changed: st.is_changed(Part::Embedding), busy: st.saving == Some(Part::Embedding), trouble: st.why_not(Part::Embedding),
            on_save: move |_| save(ws, settings, Part::Embedding, embedding_payload(&sent)),
            on_back: move |_| settings.write().put_back(Part::Embedding),
        }
    }
}

#[component]
fn MessagesPage(now: ProactiveConfigView, targets: Vec<NotifyTargetConfigView>) -> Element {
    let ws = use_context::<Sender>();
    let mut settings = use_context::<Signal<SettingsState>>();
    let st = settings.read().clone();
    let saved = messages_text(&now);
    let text = st.messages.clone().unwrap_or_else(|| saved.clone());
    let sent = text.clone();
    let typed = use_callback(move |t: MessagesText| settings.write().typing(Part::Messages).messages = Some(t).filter(|t| *t != saved));
    let (a, b, c, d) = (text.clone(), text.clone(), text.clone(), text.clone());
    // One that is switched off can't be chosen, but is shown if it was.
    let listed: Vec<_> = targets.into_iter().filter(|t| t.enabled || t.name == text.target).collect();
    rsx! {
        div { class: "page", div { class: "page-main",
            p { "It writes to you first only for a reason, such as a reminder that is due, and never more often than you say here." }
            div { class: "form",
                CheckRow { id: "msg-on", label: "It may write to me first", checked: text.enabled, on: move |enabled| typed(MessagesText { enabled, ..a.clone() }) }
                div { class: "field-row",
                    label { r#for: "msg-target", "Through" }
                    select {
                        id: "msg-target", class: "input", value: select_value(&text.target), onchange: move |e| typed(MessagesText { target: stored_value(e.value()), ..b.clone() }),
                        option { value: UNSET_OPTION, selected: text.target.is_empty(), "Choose one" }
                        for t in listed.iter() {
                            option { key: "{t.name}", value: "{t.name}", selected: t.name == text.target, disabled: !t.enabled, if t.enabled { "{t.name}" } else { "{t.name}, switched off" } }
                        }
                    }
                }
                if listed.is_empty() {
                    p { class: "remark", "There is no way to reach you yet. Add one under " a { href: "#notifications", "Notifications" } "." }
                }
                TextRow { id: "msg-most", label: "At most", value: text.most.clone(), example: "3", on: move |most| typed(MessagesText { most, ..c.clone() }) }
                TextRow {
                    id: "msg-within", label: "In how many seconds", value: text.within.clone(), example: "86400",
                    help: number(&text.within, "").map(span).unwrap_or_default(), on: move |within| typed(MessagesText { within, ..d.clone() }),
                }
            }
        } }
        SaveFoot {
            changed: st.is_changed(Part::Messages), busy: st.saving == Some(Part::Messages), trouble: st.why_not(Part::Messages),
            on_save: move |_| save(ws, settings, Part::Messages, messages_payload(&sent)),
            on_back: move |_| settings.write().put_back(Part::Messages),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reach(level: &str, root: &str) -> Reach {
        Reach { level: level.into(), root: root.into() }
    }

    #[test]
    fn a_wider_reach_is_asked_about_and_a_folder_is_named() {
        assert_eq!(access_question(&reach("sandbox", "")), None);
        assert!(access_question(&reach("full", "")).is_some_and(|(why, _)| why.contains("system files")));
        assert!(access_question(&reach("workspace", "/srv/x")).is_some_and(|(why, _)| why.contains("/srv/x")));
        assert_eq!(access_payload(&reach("workspace", " ")).err().as_deref(), Some("Say which folder."));
        assert!(matches!(access_payload(&reach("home", "/old")), Ok(QueryPayload::SetAccessLevel { root: None, confirm: true, .. })));
        assert!(matches!(access_payload(&reach("sandbox", "")), Ok(QueryPayload::SetAccessLevel { confirm: false, .. })));
    }

    #[test]
    fn only_the_levels_that_act_alone_are_asked_about() {
        for level in ["manual", "assisted", "supervised"] {
            assert_eq!(autonomy_question(level), None, "{level}");
        }
        assert!(autonomy_question("autonomous").is_some() && autonomy_question("unleashed").is_some());
        assert_eq!(autonomy_title("assisted"), "Asks before what can't be undone");
        assert_eq!(autonomy_title("other"), "Other");
    }

    #[test]
    fn a_save_ends_only_its_own_change() {
        let mut s = SettingsState { reach: Some(reach("home", "")), autonomy: Some("manual".into()), saving: Some(Part::Access), ..Default::default() };
        s.saved(Part::Access.set_id());
        assert!(s.reach.is_none() && s.autonomy.is_some() && s.saving.is_none() && s.restart_required);
        s.saving = Some(Part::Autonomy);
        s.failed(Part::Autonomy.set_id(), "no".into());
        assert!(s.autonomy.is_some() && s.saving.is_none());
        assert_eq!((s.why_not(Part::Autonomy), s.why_not(Part::Access)), (Some("no".into()), None));
        s.typing(Part::Autonomy);
        assert_eq!(s.why_not(Part::Autonomy), None);
        s.failed("mc-settings-get", "gone".into());
        assert_eq!(s.trouble.as_deref(), Some("gone"));
    }

    #[test]
    fn an_emptied_or_mistyped_field_is_refused() {
        let full = EmbeddingText { base_url: "http://127.0.0.1:1".into(), model: "m".into(), dimensions: "768".into(), api_key: String::new() };
        assert!(matches!(embedding_payload(&full), Ok(QueryPayload::SetEmbeddingConfig { api_key: None, dimensions: Some(768), .. })));
        assert!(embedding_payload(&EmbeddingText { model: " ".into(), ..full.clone() }).is_err());
        for size in ["", "0", "x", "99999999999"] {
            assert!(embedding_payload(&EmbeddingText { dimensions: size.into(), ..full.clone() }).is_err(), "{size}");
        }
        let m = MessagesText { enabled: true, target: String::new(), most: "3".into(), within: "60".into() };
        assert!(messages_payload(&m).is_err());
        assert!(messages_payload(&MessagesText { target: "phone".into(), ..m.clone() }).is_ok());
        assert!(messages_payload(&MessagesText { enabled: false, most: "x".into(), ..m }).is_err());
    }

    #[test]
    fn spans_are_said_in_the_largest_whole_unit() {
        assert_eq!([span(86_400), span(7_200), span(60), span(90), span(0)], ["1 day", "2 hours", "1 minute", "90 seconds", "0 seconds"]);
    }
}

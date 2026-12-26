//! The Memory place: what the assistant remembers, the pages it wrote about
//! it, and how it all connects. Field notes are in `field_notes_view`.

use aivyx_ipc::conflict::{ConflictSide, MemoryConflict};
use aivyx_ipc::graph::{GraphEntity, GraphTriple};
use aivyx_ipc::insights::LearningDigest;
use aivyx_ipc::protocol::{FrontendMessage, MemoryEntrySummary, MemoryGraphNode, QueryPayload};
use aivyx_ipc::ledgers::PairScore;
use aivyx_ipc::wiki::{WikiPage, WikiPageSummary};
use aivyx_line::visible;
use chrono::Local;
use dioxus::prelude::*;

use crate::map_view::{Dot, Map, Tie};
use crate::slip::{Slip, Tone, by_day, clock, day, in_sentence, shown};
use crate::settings_view::{SettingsState, memory_profile_config_query};
use crate::{Dashboard, Sender, SetupHint, View, guide, rel_time_secs};

/// How many entries are asked for at a time.
const LIMIT: u32 = 50;
/// More topics than this fold into one strip.
const TOPICS_SHOWN: usize = 12;

// ---- what it remembers ---------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub struct MemoryState {
    pub topics: Vec<String>,
    /// What was learned lately, or what a search found.
    pub entries: Vec<MemoryEntrySummary>,
    /// The entries of the topic that is open.
    pub topic_entries: Vec<MemoryEntrySummary>,
    /// A search by meaning was answered by words, as there is no model for it.
    pub fell_back: bool,
    pub graph_nodes: Vec<MemoryGraphNode>,
    pub graph_edges: Vec<PairScore>,
    pub loaded: bool,
    pub conflicts: Vec<MemoryConflict>,
    /// The model is reading the memories for ones that disagree.
    pub checking: bool,
    /// What was searched for, and whether by meaning.
    search: Option<(String, bool)>,
    /// The disagreement that was just decided, until the daemon answers.
    deciding: Option<String>,
    decided: Vec<String>,
    pub notice: Option<(bool, String)>,
}

impl MemoryState {
    /// The daemon's answer to a decision. The strip goes at once, and nothing is
    /// checked again: one memory less can't make others disagree.
    pub fn decision(&mut self, notice: Result<&str, String>) {
        let id = self.deciding.take();
        self.notice = Some(match notice {
            Ok(done) => {
                self.decided.extend(id);
                self.conflicts.retain(|c| !self.decided.contains(&c.id));
                (true, done.to_string())
            }
            Err(why) => (false, why),
        });
    }

    /// Everything to ask for again after memories changed.
    pub fn reload(&mut self) -> Vec<FrontendMessage> {
        let (query, semantic) = self.search.clone().unwrap_or_default();
        vec![
            ask("mc-mem-topics", QueryPayload::ListMemoryTopics),
            ask("mc-mem-search", QueryPayload::SearchMemory { query, limit: LIMIT, semantic }),
            ask("mc-mem-graph", QueryPayload::GetMemoryGraph { limit: 60 }),
        ]
    }

    /// Has the model look for memories that disagree, unless it is at it.
    fn check(&mut self) -> Option<FrontendMessage> {
        let idle = !self.checking;
        self.checking = true;
        idle.then(|| ask("mc-mem-conflicts", QueryPayload::GetMemoryConflicts))
    }

    /// What the model found. It may have started before the last decisions.
    pub fn checked(&mut self, conflicts: Vec<MemoryConflict>) {
        self.checking = false;
        self.conflicts = conflicts.into_iter().filter(|c| !self.decided.contains(&c.id)).collect();
    }

    /// The model couldn't look. What it found before still stands.
    pub fn failed(&mut self, id: &str, why: String) {
        match id {
            "mc-mem-conflicts" => return self.check_failed(why),
            // What is there answers another search.
            "mc-mem-search" => self.entries.clear(),
            _ => {}
        }
        self.notice = Some((false, why));
    }

    fn check_failed(&mut self, why: String) {
        self.checking = false;
        self.notice = Some((false, why));
    }

    /// The daemon is new or back: what it was asked before, it won't answer.
    pub fn connected(&mut self) {
        self.checking = false;
        self.deciding = None;
    }

    fn count(&self, topic: &str) -> Option<u32> {
        self.graph_nodes.iter().find(|n| n.topic == topic).map(|n| n.entry_count)
    }
}

fn ask(id: &str, payload: QueryPayload) -> FrontendMessage {
    FrontendMessage::Query { id: id.to_string(), payload }
}

fn memories(n: u32) -> String {
    if n == 1 { "1 memory".into() } else { format!("{n} memories") }
}

#[derive(Clone, PartialEq)]
enum Opened {
    Conflict(String),
    Topic(String),
    Entry(String, u64),
}

#[component]
pub fn MemoryPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut memory = use_context::<Signal<MemoryState>>();
    let dashboard = use_context::<Signal<Dashboard>>();
    let learning = use_memo(move || dashboard.read().learning.clone());
    let mut query = use_signal(String::new);
    let mut by_meaning = use_signal(|| false);
    let mut map = use_signal(|| false);
    let mut all_topics = use_signal(|| false);
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| {
        let asks = {
            let mut m = memory.write();
            m.search = None;
            m.notice = None;
            m.reload().into_iter().chain(m.check()).collect::<Vec<_>>()
        };
        asks.into_iter().for_each(|q| ws.send(q));
    });

    let mut search = move |words: String| {
        let words = words.trim().to_string();
        let semantic = by_meaning();
        memory.write().search = (!words.is_empty()).then(|| (words.clone(), semantic));
        open.set(None);
        ws.send(ask("mc-mem-search", QueryPayload::SearchMemory { query: words, limit: LIMIT, semantic }));
    };
    let mut toggle = move |what: Opened| {
        let was = open.peek().as_ref() == Some(&what);
        if let (false, Opened::Topic(topic)) = (was, &what) {
            memory.write().topic_entries.clear();
            ws.send(ask("mc-mem-topic", QueryPayload::GetMemoryTopicEntries { topic: topic.clone(), limit: LIMIT }));
        }
        open.set((!was).then_some(what));
    };
    let is = |what: &Opened| open.read().as_ref() == Some(what);

    let m = memory.read();
    let now = Local::now();
    let found = m.search.as_ref().map(|(words, _)| words.clone());
    let folded = if all_topics() { 0 } else { m.topics.len().saturating_sub(TOPICS_SHOWN) };
    // A topic picked on the map shows even if it is among the folded ones.
    let topics: Vec<String> = m.topics.iter().enumerate()
        .filter(|(i, t)| *i < m.topics.len() - folded || is(&Opened::Topic((*t).clone())))
        .map(|(_, t)| t.clone())
        .collect();
    let entry = |e: &MemoryEntrySummary, when: String| {
        let what = Opened::Entry(e.topic.clone(), e.seq);
        rsx! {
            Slip {
                key: "{e.topic} {e.seq}",
                when,
                kind: "remember",
                title: aivyx_desk::strips::first_line(&e.body),
                amount: e.topic.clone(),
                tone: Tone::Done,
                open: is(&what),
                press: move |_| toggle(what.clone()),
                div { class: "page", div { class: "page-main",
                    p { {shown(&e.body)} }
                    p { class: "remark", {about(e)} }
                } }
            }
        }
    };

    rsx! {
        div { class: "place",
            div { class: "place-head",
                input {
                    class: "input", "aria-label": "Search memory", placeholder: "Search memory", value: "{query}",
                    oninput: move |e| query.set(e.value()),
                    onkeydown: move |e| if e.key() == Key::Enter { search(query()) },
                }
                button { class: "btn", onclick: move |_| search(query()), "Search" }
                button {
                    class: if by_meaning() { "btn on" } else { "btn" },
                    "aria-pressed": if by_meaning() { "true" } else { "false" },
                    title: "Finds memories that mean the same in other words. It needs an embedding model.",
                    onclick: move |_| by_meaning.toggle(),
                    "By meaning"
                }
                if !m.graph_nodes.is_empty() {
                    button {
                        class: if map() { "btn wide-only on" } else { "btn wide-only" },
                        "aria-pressed": if map() { "true" } else { "false" },
                        onclick: move |_| map.toggle(),
                        "Map"
                    }
                }
            }
            if let Some((ok, text)) = m.notice.clone() {
                p { class: if ok { "notice ok" } else { "notice err" }, role: "status", "{text}" }
            }
            if !m.conflicts.is_empty() {
                h2 { class: "place-day", "These don't agree" }
                ol { class: "strips", "aria-label": "Memories that don't agree",
                    for c in m.conflicts.clone() {
                        ConflictStrip {
                            key: "{c.id}",
                            open: is(&Opened::Conflict(c.id.clone())),
                            press: { let id = c.id.clone(); move |_| toggle(Opened::Conflict(id.clone())) },
                            conflict: c.clone(),
                        }
                    }
                }
            }
            if map() {
                Map {
                    dots: m.graph_nodes.iter().map(|n| Dot { name: n.topic.clone(), size: n.entry_count }).collect::<Vec<_>>(),
                    ties: m.graph_edges.iter().map(|e| Tie { from: e.a.clone(), to: e.b.clone(), weight: e.score, says: None }).collect::<Vec<_>>(),
                    on_select: move |topic: String| {
                        if memory.peek().search.is_some() {
                            query.set(String::new());
                            search(String::new());
                        }
                        if open.peek().as_ref() != Some(&Opened::Topic(topic.clone())) {
                            toggle(Opened::Topic(topic));
                        }
                    },
                }
            }
            if let Some(words) = found {
                div { class: "place-head",
                    h2 { class: "place-day", "Found for “{words}”" }
                    button { class: "btn", onclick: move |_| { query.set(String::new()); search(String::new()); }, "Show everything" }
                }
                if m.fell_back {
                    p { class: "place-note", "Searched by words: there is no embedding model to search by meaning." }
                }
                if m.entries.is_empty() {
                    p { class: "place-note", "Nothing it remembers matches." }
                }
                ol { class: "strips", "aria-label": "Found",
                    for e in m.entries.iter() {
                        {entry(e, short_day(e.created_at_secs * 1000))}
                    }
                }
            } else {
                if m.loaded && m.topics.is_empty() {
                    p { class: "place-note", "It remembers nothing yet. It writes memories down as it learns what matters to you." }
                }
                if !topics.is_empty() {
                    h2 { class: "place-day", "Topics" }
                    ol { class: "strips", "aria-label": "Topics",
                        for topic in topics {
                            Slip {
                                key: "{topic}",
                                kind: "topic",
                                title: topic.clone(),
                                amount: m.count(&topic).map(memories).unwrap_or_default(),
                                tone: Tone::There,
                                open: is(&Opened::Topic(topic.clone())),
                                press: { let topic = topic.clone(); move |_| toggle(Opened::Topic(topic.clone())) },
                                div { class: "page", div { class: "page-main",
                                    for e in m.topic_entries.iter().filter(|e| e.topic == topic) {
                                        div { key: "{e.seq}", class: "kept",
                                            p { {shown(&e.body)} }
                                            p { class: "remark", {about(e)} }
                                        }
                                    }
                                    if m.topic_entries.len() >= LIMIT as usize {
                                        p { class: "remark", "These are the newest {LIMIT}. Search finds the older ones." }
                                    }
                                } }
                            }
                        }
                        if folded > 0 || all_topics() {
                            Slip {
                                kind: "topics",
                                title: if all_topics() { "Fewer topics".to_string() } else { format!("{folded} more") },
                                tone: Tone::Folded,
                                press: move |_| all_topics.toggle(),
                            }
                        }
                    }
                }
                for (day, rows) in by_day(m.entries.iter().map(|e| (e.created_at_secs * 1000, e)), now) {
                    h2 { class: "place-day", key: "{day}", "Learned {in_sentence(&day)}" }
                    ol { class: "strips", key: "{day} strips", "aria-label": "Learned {in_sentence(&day)}",
                        for e in rows {
                            {entry(e, clock(e.created_at_secs * 1000))}
                        }
                    }
                }
            }
            if m.checking && m.topics.len() > 1 {
                p { class: "place-note", role: "status", "Reading through the memories for ones that don't agree." }
            }
            if let Some(d) = learning().filter(|d| d.recalls_total > 0) {
                h2 { class: "place-day", "How well it remembers" }
                p { class: "place-note", {learned(&d)} }
            }
        }
    }
}

/// A day that fits the first field: `Today`, or `24 Dec`.
fn short_day(ms: u64) -> String {
    match day(ms, Local::now()) {
        d if d == "Today" => d,
        d => d.split(' ').skip(1).take(2).map(|w| w.chars().take(3).collect::<String>()).collect::<Vec<_>>().join(" "),
    }
}

fn about(e: &MemoryEntrySummary) -> String {
    // When it was last read isn't said: showing it here counts as reading it.
    format!("Number {} in {}, written {}.", e.seq, e.topic, rel_time_secs(e.created_at_secs))
}

/// The learning digest in sentences.
fn learned(d: &LearningDigest) -> String {
    let days = (d.window_secs / 86_400).max(1);
    let mut out = format!(
        "In the last {} it looked something up {}, and could tell {} whether that helped. ",
        if days == 1 { "day".to_string() } else { format!("{days} days") },
        times(d.recalls_total),
        times(d.recalls_scored),
    );
    if d.promoted > 0 {
        out.push_str(&format!("{} proved useful and will be kept longer. ", memories(d.promoted as u32)));
    }
    if !d.top_helpful.is_empty() {
        let best = d.top_helpful.iter().take(3).map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(", ");
        out.push_str(&format!("Most useful: {best}."));
    }
    out.trim_end().to_string()
}

fn times(n: usize) -> String {
    match n {
        0 => "never".into(),
        1 => "once".into(),
        n => format!("{n} times"),
    }
}

/// Two memories that can't both be true. Keeping one forgets the other.
#[component]
fn ConflictStrip(conflict: MemoryConflict, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut memory = use_context::<Signal<MemoryState>>();
    let waiting = memory.read().deciding.is_some();
    let (a, b) = (conflict.a.clone(), conflict.b.clone());
    let id = conflict.id.clone();
    let mut decide = move |message: FrontendMessage| {
        memory.write().deciding = Some(id.clone());
        ws.send(message);
    };
    let mut keep_other = { let mut decide = decide.clone(); move |gone: &ConflictSide| decide(FrontendMessage::ResolveMemoryConflict {
        id: "mc-mem-conflict-resolve".to_string(),
        topic: gone.topic.clone(),
        archive_seq: gone.seq,
    }) };
    let mut keep_first = keep_other.clone();
    let side = |s: &ConflictSide| if s.created_at_secs == 0 { s.topic.clone() } else { format!("{}, {}", s.topic, rel_time_secs(s.created_at_secs)) };
    let topic = if a.topic == b.topic { a.topic.clone() } else { format!("{} and {}", a.topic, b.topic) };
    let both = conflict.id.clone();
    rsx! {
        Slip {
            kind: "memory", title: topic, status: "Which is right?", tone: Tone::Needs, open, press,
            div { class: "page", div { class: "page-main",
                h3 { "The older one" }
                p { {shown(&a.body)} }
                p { class: "remark", {side(&a)} }
                h3 { "The newer one" }
                p { {shown(&b.body)} }
                p { class: "remark", {side(&b)} }
                h3 { "Why they don't agree" }
                p { {shown(&conflict.reason)} }
            } }
            div { class: "foot", div { class: "answers",
                button { class: "answer first", disabled: waiting, onclick: { let gone = a.clone(); move |_| keep_other(&gone) }, "Keep the newer, forget the older" }
                button { class: "answer", disabled: waiting, onclick: { let gone = b.clone(); move |_| keep_first(&gone) }, "Keep the older, forget the newer" }
                button {
                    class: "answer", disabled: waiting,
                    onclick: move |_| decide(FrontendMessage::DismissMemoryConflict { id: "mc-mem-conflict-dismiss".to_string(), conflict_id: both.clone() }),
                    "Both are right"
                }
            } }
        }
    }
}

// ---- the pages it wrote --------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub struct WikiState {
    pub pages: Vec<WikiPageSummary>,
    pub selected: Option<WikiPage>,
    pub loaded: bool,
}

fn wiki_page_query(topic: String) -> FrontendMessage {
    ask("mc-wiki-page", QueryPayload::GetWikiPage { topic })
}

/// Whether memory is known to be Smart, which writes the wiki and the graph.
/// Not known yet counts as not Smart.
fn memory_is_smart(settings: &SettingsState) -> bool {
    settings.memory_profile.as_ref().is_some_and(|m| m.profile == "smart")
}

/// How to switch on the wiki and the graph.
#[component]
fn MemoryProfileSteps() -> Element {
    rsx! {
        p { class: "help",
            "To turn it on, set "
            strong { "Memory profile" }
            " to "
            strong { "Smart" }
            " in Settings (Smart also needs the embedding model set just below it), then restart the daemon. In the config file that is:"
        }
        pre { class: "setup-code", code { "[memory]\nprofile = \"smart\"" } }
    }
}

/// A page goes with topics that may have no page yet; those lead nowhere.
fn with_pages(mut page: WikiPage, pages: &[WikiPageSummary]) -> WikiPage {
    page.backlinks.retain(|b| pages.iter().any(|p| p.topic == b.topic));
    page
}

#[component]
pub fn WikiPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut wiki = use_context::<Signal<WikiState>>();
    let settings = use_context::<Signal<SettingsState>>();
    use_hook(|| {
        ws.send(ask("mc-wiki-list", QueryPayload::ListWikiPages));
        ws.send(memory_profile_config_query());
    });
    let w = wiki.read();
    let smart = memory_is_smart(&settings());
    let open = w.selected.clone();
    rsx! {
        div { class: "place",
            if w.pages.is_empty() && !smart {
                SetupHint {
                    title: "The wiki is off",
                    what: "Wiki pages sum up what your assistant knows about each topic, written from its memories in the background.",
                    action: Some(("Open Settings", View::Settings)),
                    guide_id: "memory",
                    MemoryProfileSteps {}
                }
            } else if w.pages.is_empty() {
                p { class: "place-note", "No pages yet. Your assistant writes one for a topic once it has a few memories about it." }
            } else {
                p { class: "place-note", "What your assistant knows about each topic, summed up from its memories." }
            }
            ol { class: "strips", "aria-label": "Pages",
                for p in w.pages.clone() {
                    Slip {
                        key: "{p.topic}",
                        kind: "page",
                        title: p.topic.clone(),
                        amount: memories(p.entry_count),
                        status: "updated {rel_time_secs(p.updated_at)}",
                        tone: Tone::There,
                        open: open.as_ref().is_some_and(|o| o.topic == p.topic),
                        press: {
                            let topic = p.topic.clone();
                            move |_| {
                                let was = wiki.peek().selected.as_ref().is_some_and(|o| o.topic == topic);
                                if was { wiki.write().selected = None } else { ws.send(wiki_page_query(topic.clone())) }
                            }
                        },
                        if let Some(page) = open.clone().filter(|o| o.topic == p.topic).map(|o| with_pages(o, &w.pages)) {
                            div { class: "page", div { class: "page-main",
                                div { class: "said", dangerous_inner_html: guide::render_reply(&page.summary) }
                                if !page.backlinks.is_empty() {
                                    h3 { "Goes with" }
                                    div { class: "answers",
                                        for b in page.backlinks.clone() {
                                            button {
                                                key: "{b.topic}", class: "answer",
                                                onclick: { let topic = b.topic.clone(); move |_| ws.send(wiki_page_query(topic.clone())) },
                                                "{b.topic}"
                                            }
                                        }
                                    }
                                }
                            } }
                        }
                    }
                }
            }
        }
    }
}

// ---- how it connects -----------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub struct GraphKnowledgeState {
    pub entities: Vec<GraphEntity>,
    pub edges: Vec<GraphTriple>,
}

/// `works_at` as `works at`.
fn relation(predicate: &str) -> String {
    predicate.replace('_', " ")
}

/// What is known about `name`, a sentence each: its own first, then what
/// others have to do with it.
fn sentences(name: &str, edges: &[GraphTriple]) -> Vec<String> {
    let says = |t: &GraphTriple| format!("{} {} {}", t.subject, relation(&t.predicate), t.object);
    let own = edges.iter().filter(|t| t.subject == name);
    let others = edges.iter().filter(|t| t.object == name && t.subject != name);
    own.chain(others).map(says).collect()
}

#[component]
pub fn GraphPanel() -> Element {
    let ws = use_context::<Sender>();
    let graph = use_context::<Signal<GraphKnowledgeState>>();
    let settings = use_context::<Signal<SettingsState>>();
    let mut open = use_signal(|| None::<String>);
    use_hook(|| {
        ws.send(ask("mc-knowledge-graph", QueryPayload::GetKnowledgeGraph { limit: 80 }));
        ws.send(memory_profile_config_query());
    });
    let g = graph.read();
    if g.entities.is_empty() {
        return rsx! {
            div { class: "place",
                if memory_is_smart(&settings()) {
                    p { class: "place-note", "Nothing here yet. Your assistant adds people, projects and how they connect as it learns them from your conversations." }
                } else {
                    SetupHint {
                        title: "The graph is off",
                        what: "The graph shows the people, projects and things your assistant knows about, and how they connect.",
                        action: Some(("Open Settings", View::Settings)),
                        guide_id: "memory",
                        MemoryProfileSteps {}
                    }
                }
            }
        };
    }
    rsx! {
        div { class: "place",
            div { class: "wide-only",
                Map {
                    dots: g.entities.iter().map(|e| Dot { name: e.name.clone(), size: e.degree }).collect::<Vec<_>>(),
                    ties: g.edges.iter().map(|t| Tie {
                        from: t.subject.clone(), to: t.object.clone(), weight: t.mentions.max(1) as f32, says: Some(relation(&t.predicate)),
                    }).collect::<Vec<_>>(),
                    on_select: move |name| open.set(Some(name)),
                }
            }
            h2 { class: "place-day", "Everything on it" }
            ol { class: "strips", "aria-label": "Everything on the map",
                for e in g.entities.clone() {
                    {
                        let known = sentences(&e.name, &g.edges);
                        rsx! {
                            Slip {
                                key: "{e.name}",
                                kind: if e.kind.is_empty() { "thing".to_string() } else { e.kind.clone() },
                                title: e.name.clone(),
                                amount: if known.len() == 1 { "1 tie".to_string() } else { format!("{} ties", known.len()) },
                                tone: Tone::There,
                                open: open().as_deref() == Some(e.name.as_str()),
                                press: { let name = e.name.clone(); move |_| open.set((open().as_deref() != Some(name.as_str())).then(|| name.clone())) },
                                div { class: "page", div { class: "page-main",
                                    for (i, line) in known.into_iter().enumerate() {
                                        p { key: "{i}", {visible(&line).into_owned()} }
                                    }
                                } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(topic: &str, seq: u64) -> ConflictSide {
        ConflictSide { topic: topic.into(), seq, body: String::new(), created_at_secs: 0 }
    }

    fn conflict(id: &str) -> MemoryConflict {
        MemoryConflict { id: id.into(), a: side("t", 1), b: side("t", 2), reason: String::new() }
    }

    #[test]
    fn a_decision_takes_its_strip_away_and_a_refusal_leaves_it() {
        let mut m = MemoryState { conflicts: vec![conflict("a"), conflict("b")], ..Default::default() };
        m.deciding = Some("a".into());
        m.decision(Err("no".into()));
        assert_eq!((m.conflicts.len(), m.notice.clone()), (2, Some((false, "no".into()))));
        assert_eq!(m.deciding, None);
        m.deciding = Some("a".into());
        m.decision(Ok("done"));
        assert_eq!(m.conflicts, [conflict("b")]);
        m.checked(vec![conflict("a"), conflict("c")]);
        assert_eq!(m.conflicts, [conflict("c")], "a check that started earlier doesn't bring it back");
        m.checking = true;
        m.check_failed("no model".into());
        assert_eq!((m.checking, m.conflicts.len()), (false, 1), "the check can be asked for again");
        assert_eq!(m.notice, Some((false, "no model".into())));
    }

    #[test]
    fn the_model_is_asked_once_at_a_time_and_again_after_a_reconnect() {
        let mut m = MemoryState::default();
        assert!(m.check().is_some());
        assert!(m.check().is_none());
        m.connected();
        assert!(m.check().is_some());
        m.checked(vec![]);
        assert!(m.check().is_some());
    }

    #[test]
    fn a_reload_repeats_the_search_that_is_shown() {
        let mut m = MemoryState { search: Some(("heater".into(), true)), ..Default::default() };
        let again = m.reload();
        assert!(again.iter().any(|q| matches!(q, FrontendMessage::Query { payload: QueryPayload::SearchMemory { query, semantic: true, .. }, .. } if query == "heater")));
        assert!(!again.iter().any(|q| matches!(q, FrontendMessage::Query { payload: QueryPayload::GetMemoryConflicts, .. })));
    }

    #[test]
    fn what_is_known_reads_as_sentences_from_both_ends() {
        let t = |s: &str, p: &str, o: &str| GraphTriple {
            subject: s.into(), predicate: p.into(), object: o.into(), source_seqs: vec![], mentions: 1, updated_at: 0,
        };
        let edges = [t("Ana", "works_with", "Sam"), t("Sam", "works_at", "Harbour"), t("Sam", "trusts", "Sam")];
        assert_eq!(sentences("Sam", &edges), ["Sam works at Harbour", "Sam trusts Sam", "Ana works with Sam"]);
    }

    #[test]
    fn the_digest_is_said_in_words() {
        let d = LearningDigest {
            window_secs: 7 * 86_400,
            recalls_total: 9,
            recalls_scored: 1,
            promoted: 1,
            not_promoted: 0,
            top_helpful: vec![("travel".into(), 1.0)],
            top_unhelpful: vec![],
            proposals_in_window: 0,
            judgment_signal: None,
        };
        assert_eq!(
            learned(&d),
            "In the last 7 days it looked something up 9 times, and could tell once whether that helped. 1 memory proved useful and will be kept longer. Most useful: travel."
        );
    }

    #[test]
    fn a_failed_search_does_not_show_what_was_there_before() {
        let entry = MemoryEntrySummary { topic: "t".into(), body: "x".into(), seq: 1, created_at_secs: 0, last_read_at_secs: 0 };
        let mut m = MemoryState { entries: vec![entry], search: Some(("tea".into(), false)), ..Default::default() };
        m.failed("mc-mem-search", "the store can't be read".into());
        assert!(m.entries.is_empty());
        assert_eq!(m.notice, Some((false, "the store can't be read".into())));
    }
}

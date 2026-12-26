//! The Studio's Field notes page: review the model's proposed facts, curate
//! the approved ones per target, and export / import the notebook. Only
//! operator ops go out from here: the page never builds `Op::Propose`.

use std::collections::BTreeMap;

use aivyx_fieldnotes::{
    Fact, MAX_TTL_DAYS, Notebook, Op, OpResult, Proposal, Source, Target, TargetKind, validate, ymd,
};
use aivyx_ipc::protocol::{FrontendMessage, NewTargetWire, QueryPayload};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::Sender;
use crate::slip::{Pairs, Slip, Tone, sentence};

const DAY_SECS: u64 = 86_400;

/// The import preview as the daemon sent it.
#[derive(Default, Clone, PartialEq)]
pub struct ImportDiff {
    pub added: Vec<(String, String, String)>,
    pub changed: Vec<(String, String, String, String)>,
    pub unchanged: usize,
    pub new_targets: Vec<NewTargetWire>,
}

/// The page's state: the last notebook plus the last outcome.
#[derive(Default, Clone, PartialEq)]
pub struct FieldNotesUi {
    pub notebook: Notebook,
    pub loaded: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// Proposal id -> the fact's current value, set when an approve hit a
    /// conflict. The card stays open and offers "Approve anyway".
    /// `None` inside means the fact was removed.
    pub conflicts: BTreeMap<u64, Option<String>>,
    pub diff: Option<ImportDiff>,
    /// The TOML the current diff was computed from; Apply sends exactly this.
    pub previewed: Option<String>,
    /// A list-load error was already shown (the poll repeats every 5 s).
    pub list_error_shown: bool,
    pub exported: Option<String>,
}

impl FieldNotesUi {
    pub fn on_notes(&mut self, notebook: Notebook) {
        if notebook != self.notebook {
            self.exported = None; // it would be saved without the change
        }
        self.notebook = notebook;
        self.loaded = true;
        self.list_error_shown = false;
        // A proposal that left the queue has no conflict to show any more.
        let live: Vec<u64> = self.notebook.queue.iter().map(|p| p.id).collect();
        self.conflicts.retain(|id, _| live.contains(id));
    }

    pub fn begin_action(&mut self) {
        self.error = None;
        self.notice = None;
    }

    pub fn on_error(&mut self, message: String) {
        self.error = Some(message);
    }

    /// An op finished. `id` is the query's correlation id.
    pub fn on_op_result(&mut self, id: &str, result: Result<OpResult, String>) {
        match result {
            Ok(r) => {
                if let Some(n) = approve_id(id) {
                    self.conflicts.remove(&n);
                }
                if matches!(r, OpResult::Imported { .. }) {
                    self.diff = None;
                    self.previewed = None;
                }
                self.notice = Some(op_notice(&r));
            }
            Err(e) => match (approve_id(id), parse_conflict(&e)) {
                (Some(n), Some(current)) => {
                    self.conflicts.insert(n, current);
                }
                _ => {
                    // A proposal no longer in the queue (replaced, or already
                    // reviewed): its card is
                    // stale. The list is reloaded after every op result, so
                    // the queue shows the new proposal; drop any conflict.
                    if let Some(n) = aivyx_ipc::protocol::parse_notes_proposal_gone(&e) {
                        self.conflicts.remove(&n);
                    }
                    self.error = Some(e);
                }
            },
        }
    }

    /// A list-load failure: show it once, not on every poll.
    pub fn on_list_error(&mut self, message: String) {
        if !self.list_error_shown {
            self.list_error_shown = true;
            self.error = Some(message);
        }
    }

    /// Preview was sent for `toml`; remember it for Apply.
    pub fn begin_preview(&mut self, toml: String) {
        self.diff = None;
        self.previewed = Some(toml);
    }

    /// The textarea was edited: the old preview no longer describes it.
    pub fn invalidate_preview(&mut self) {
        self.diff = None;
        self.previewed = None;
    }

    /// A diff arrived; it only counts if the box was not edited since.
    pub fn on_diff(&mut self, diff: ImportDiff) {
        if self.previewed.is_some() {
            self.diff = Some(diff);
        }
    }

    /// The import to apply: exactly what was previewed, `None` when there is
    /// no fresh preview.
    pub fn apply_op(&self) -> Option<Op> {
        match (&self.diff, &self.previewed) {
            (Some(_), Some(t)) => Some(Op::Import { toml: t.clone(), file: "studio".into() }),
            _ => None,
        }
    }

    pub fn on_exported(&mut self, toml: String) {
        self.exported = Some(toml);
    }
}

pub fn list_query() -> FrontendMessage {
    FrontendMessage::Query { id: "notes-list".into(), payload: QueryPayload::NotesList }
}

fn act(ws: Sender, mut ui: Signal<FieldNotesUi>, id: String, payload: QueryPayload) {
    ui.write().begin_action();
    ws.send(FrontendMessage::Query { id, payload });
}

fn send_op(ws: Sender, ui: Signal<FieldNotesUi>, op: Op) {
    act(ws, ui, "notes-op".into(), QueryPayload::NotesOp { op });
}

/// How many proposals wait for review (the header's count).
pub fn queue_count(nb: &Notebook) -> usize {
    nb.queue.len()
}

/// `"my-host.os = debian 12"`.
pub fn proposal_title(p: &Proposal) -> String {
    format!("{}.{} = {}", p.target, p.key, p.value)
}

/// The cited badge: `Ok(tool)` when a tool output contained the value,
/// `Err(())` for the "uncited" warning.
pub fn citation_badge(p: &Proposal) -> Result<String, ()> {
    p.citation.as_ref().map(|c| c.tool.clone()).ok_or(())
}

/// The correlation id's proposal number for an approve (`notes-approve-7`).
pub fn approve_id(id: &str) -> Option<u64> {
    id.strip_prefix("notes-approve-")?.parse().ok()
}

/// A target's default expiry as it takes effect: the crate clamps a stored
/// value to 1..=`MAX_TTL_DAYS`, so the page shows the same number.
pub fn shown_ttl(days: u32) -> u32 {
    days.clamp(1, MAX_TTL_DAYS)
}

/// The edit form's TTL box for a stored target: blank for the standard
/// expiry, else the value in effect (clamped), so saving it never fails.
pub fn ttl_field(t: &Target) -> String {
    t.default_ttl_days.map(|n| shown_ttl(n).to_string()).unwrap_or_default()
}

/// `"changed: current value is X"` -> `Some(Some(X))`;
/// `"changed: the fact no longer exists"` -> `Some(None)`; else `None`.
pub fn parse_conflict(err: &str) -> Option<Option<String>> {
    if err == "changed: the fact no longer exists" {
        return Some(None);
    }
    err.strip_prefix("changed: current value is ").map(|c| Some(c.to_string()))
}

/// The conflict banner text; `None` means the fact was removed.
pub fn conflict_text(current: Option<&str>) -> String {
    match current {
        Some(c) => format!("The fact changed since this was proposed. Current value: {c}"),
        None => "The fact was removed since this was proposed.".into(),
    }
}

/// The operator's edit box: blank means "approve as proposed".
pub fn approve_op(id: u64, edited: Option<&str>, force: bool) -> Op {
    let value = edited.map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    Op::Approve { id, value, force }
}

fn op_notice(r: &OpResult) -> String {
    match r {
        OpResult::Approved { target, key } => format!("Approved {target}.{key}"),
        OpResult::Rejected { target, key } => format!("Turned down {target}.{key}"),
        OpResult::Imported { summary } => format!(
            "Imported: {} added, {} changed, {} unchanged, {} new targets",
            summary.added, summary.changed, summary.unchanged, summary.new_targets
        ),
        _ => "Saved".into(),
    }
}

/// The expiry as the operator reads it.
pub fn expiry_label(fact: &Fact, now: u64) -> String {
    match fact.expires_at {
        None => "never expires".into(),
        Some(e) if fact.is_stale(now) => format!("expired {}", ymd(e)),
        Some(e) => format!("expires {}", ymd(e)),
    }
}

pub fn source_label(s: &Source) -> String {
    match s {
        Source::Operator => "from you".into(),
        Source::Agent { tool: Some(t), .. } => format!("suggested, and seen in what {t} gave back"),
        Source::Agent { tool: None, .. } => "suggested, not confirmed by a tool".into(),
        Source::Import { file } => format!("brought in from {file}"),
    }
}

/// One fact row: `"os = debian 12"`, plus its detail line and stale flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactRow {
    pub line: String,
    pub detail: String,
    pub stale: bool,
}

pub fn fact_row(key: &str, fact: &Fact, now: u64) -> FactRow {
    FactRow {
        line: format!("{key} = {}", fact.value),
        detail: format!(
            "{}, checked {}, {}",
            source_label(&fact.source),
            ymd(fact.checked_at),
            expiry_label(fact, now)
        ),
        stale: fact.is_stale(now),
    }
}

/// `Op::SetExpiry` from the form: "never" wins, else a whole number of days
/// from `now` (seconds).
pub fn expiry_op(target: &str, key: &str, days: &str, never: bool, now: u64) -> Result<Op, String> {
    let expires_at = if never {
        None
    } else {
        let d: u64 = days.trim().parse().map_err(|_| "Expiry days must be a whole number".to_string())?;
        if d == 0 || d > u64::from(MAX_TTL_DAYS) {
            return Err(format!("Expiry days must be from 1 to {MAX_TTL_DAYS}"));
        }
        Some(now + d * DAY_SECS)
    };
    Ok(Op::SetExpiry { target: target.into(), key: key.into(), expires_at })
}

/// `Op::UpsertTarget` from the form.
pub fn target_op(name: &str, kind: &str, description: &str, ttl: &str) -> Result<Op, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A target needs a name".into());
    }
    let kind = TargetKind::parse(kind).unwrap_or_default();
    let description = Some(description.trim()).filter(|d| !d.is_empty()).map(String::from);
    let ttl = ttl.trim();
    let default_ttl_days = if ttl.is_empty() {
        None
    } else {
        let days = ttl.parse::<u32>().ok().filter(|d| validate::check_ttl_days(Some(*d)).is_ok());
        Some(days.ok_or_else(|| format!("Default expiry must be a whole number of days, 1 to {MAX_TTL_DAYS}"))?)
    };
    Ok(Op::UpsertTarget { name: name.into(), kind, description, default_ttl_days })
}

/// `Op::SetFact` from the form.
pub fn fact_op(target: &str, key: &str, value: &str) -> Result<Op, String> {
    let (key, value) = (key.trim(), value.trim());
    if key.is_empty() || value.is_empty() {
        return Err("A fact needs a key and a value".into());
    }
    Ok(Op::SetFact { target: target.into(), key: key.into(), value: value.into() })
}

/// `"added 2 · changed 1 · unchanged 4 · new targets 1"`.
pub fn diff_summary(d: &ImportDiff) -> String {
    format!(
        "added {} · changed {} · unchanged {} · new targets {}",
        d.added.len(),
        d.changed.len(),
        d.unchanged,
        d.new_targets.len()
    )
}

/// `"web (service): the web box · default expiry 30 days"`.
pub fn new_target_label(t: &NewTargetWire) -> String {
    let mut out = format!("{} ({})", t.name, t.kind.as_str());
    if let Some(d) = &t.description {
        out.push_str(": ");
        out.push_str(d);
    }
    match t.default_ttl_days {
        // Defensive: the daemon refuses an import with an out-of-range TTL
        // for a new target before any preview, so this clamp never changes
        // a value today.
        Some(n) => out.push_str(&format!(" · default expiry {} days", shown_ttl(n))),
        None => out.push_str(" · default expiry (standard)"),
    }
    out
}

fn now_secs() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

/// JS string literal for `s` (JSON strings are valid JS).
fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn copy_text(s: &str) {
    let _ = document::eval(&format!("navigator.clipboard.writeText({})", js_str(s)));
}

fn download_text(name: &str, s: &str) {
    let _ = document::eval(&format!(
        "const b=new Blob([{}],{{type:'application/toml'}});const a=document.createElement('a');\
         a.href=URL.createObjectURL(b);a.download={};a.click();URL.revokeObjectURL(a.href);",
        js_str(s),
        js_str(name)
    ));
}

/// Which strip of the page is open.
#[derive(Clone, PartialEq)]
enum Opened {
    Proposal(u64),
    Target(String),
    NewTarget,
    Transfer,
}

#[component]
pub fn FieldNotesPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let mut open = use_signal(|| None::<Opened>);
    use_hook(|| ws.send(list_query()));
    let mut toggle = move |what: Opened| {
        let was = open.peek().as_ref() == Some(&what);
        open.set((!was).then_some(what));
    };
    let is = |what: &Opened| open.read().as_ref() == Some(what);

    let s = ui.read();
    let now = now_secs();
    rsx! {
        div { class: "place",
            p { class: "place-note",
                "Facts about your machines, services and repositories. Your assistant can only suggest one; it counts once you approve it."
            }
            if let Some(err) = s.error.clone() {
                p { class: "notice err", role: "alert",
                    {visible(&err).into_owned()} " "
                    button { class: "quiet-btn", onclick: move |_| ui.write().error = None, "Close" }
                }
            }
            if let Some(n) = s.notice.clone() {
                p { class: "notice ok", role: "status", {visible(&n).into_owned()} }
            }
            if !s.notebook.queue.is_empty() {
                h2 { class: "place-day", "Suggested to you" }
                ol { class: "strips", "aria-label": "Suggested to you",
                    for p in s.notebook.queue.clone() {
                        ProposalStrip {
                            key: "{p.id}",
                            conflict: s.conflicts.get(&p.id).cloned(),
                            open: is(&Opened::Proposal(p.id)),
                            press: { let id = p.id; move |_| toggle(Opened::Proposal(id)) },
                            p: p.clone(),
                        }
                    }
                }
            }
            h2 { class: "place-day", "What you approved" }
            ol { class: "strips", "aria-label": "What you approved",
                for (name, t) in s.notebook.targets.clone() {
                    {
                        let stale = t.facts.values().filter(|f| f.is_stale(now)).count();
                        rsx! {
                            Slip {
                                key: "{name}",
                                kind: t.kind.as_str(),
                                title: name.clone(),
                                amount: if t.facts.len() == 1 { "1 fact".to_string() } else { format!("{} facts", t.facts.len()) },
                                status: if stale > 0 { format!("{stale} expired") } else { String::new() },
                                tone: Tone::There,
                                open: is(&Opened::Target(name.clone())),
                                press: { let name = name.clone(); move |_| toggle(Opened::Target(name.clone())) },
                                TargetPage { name: name.clone(), t, on_gone: move |_| open.set(None) }
                            }
                        }
                    }
                }
                Slip {
                    kind: "new", title: "Add a machine, service or repository", tone: Tone::Folded,
                    open: is(&Opened::NewTarget), press: move |_| toggle(Opened::NewTarget),
                    div { class: "page",
                        TargetForm { on_save: move |(name, op)| { open.set(Some(Opened::Target(name))); send_op(ws, ui, op) } }
                    }
                }
                Slip {
                    kind: "file", title: "Take the notes out, or bring some in", tone: Tone::Folded,
                    open: is(&Opened::Transfer), press: move |_| toggle(Opened::Transfer),
                    TransferPage {}
                }
            }
        }
    }
}

/// Whether a tool really gave back this value. The daemon checks that; which
/// tool the assistant names is only its word.
fn seen(p: &Proposal) -> String {
    match (citation_badge(p), &p.evidence) {
        (Ok(tool), _) => format!("Yes, in what {tool} gave back."),
        (Err(()), Some(e)) => format!("Not confirmed. It says {e}, but no tool was seen giving back this value."),
        (Err(()), None) => "Not confirmed. No tool was seen giving back this value.".to_string(),
    }
}

/// A fact the assistant suggests, with why, and where it has it from.
#[component]
fn ProposalStrip(p: Proposal, conflict: Option<Option<String>>, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<FieldNotesUi>>();
    let mut edited = use_signal(|| None::<String>);
    let id = p.id;
    let mut pairs = vec![("why".to_string(), p.reason.clone()), ("seen".to_string(), seen(&p))];
    pairs.extend(p.base.clone().map(|b| ("now it is".to_string(), b)));
    let approve = move |force: bool| {
        let value = edited.peek().clone();
        act(ws, ui, format!("notes-approve-{id}"), QueryPayload::NotesOp { op: approve_op(id, value.as_deref(), force) });
    };
    let changed = conflict.is_some();
    rsx! {
        Slip {
            kind: "note", title: proposal_title(&p), status: "Approve this?", tone: Tone::Needs, open, press,
            Pairs { pairs }
            div { class: "foot",
                if p.citation.as_ref().is_some_and(|c| c.suspicious) {
                    p { class: "warning", "Look twice: what the tool gave back looks like it tries to give your assistant orders." }
                }
                for f in p.flags.clone() {
                    p { class: "warning", "Look twice: {visible(&f)}" }
                }
                if let Some(now) = conflict {
                    p { class: "warning", role: "alert", {visible(&conflict_text(now.as_deref())).into_owned()} }
                }
                if let Some(value) = edited() {
                    div { class: "name-form",
                        label { r#for: "note-{id}", "Approve it as" }
                        input { id: "note-{id}", class: "input", value: "{value}", oninput: move |e| edited.set(Some(e.value())) }
                    }
                }
                div { class: "answers",
                    button { class: "answer first", onclick: move |_| approve(changed), if changed { "Approve anyway" } else { "Approve" } }
                    button {
                        class: "answer",
                        onclick: { let value = p.value.clone(); move |_| {
                            let now = if edited.peek().is_some() { None } else { Some(value.clone()) };
                            edited.set(now);
                        } },
                        if edited().is_some() { "Leave it as suggested" } else { "Change it" }
                    }
                    button { class: "answer", onclick: move |_| send_op(ws, ui, Op::Reject { id }), "Turn down" }
                }
            }
        }
    }
}

/// What is known about one target, and everything that can be done with it.
#[component]
fn TargetPage(name: String, t: Target, on_gone: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<FieldNotesUi>>();
    // The fact that is being changed, or an empty key for a new one.
    let mut editing = use_signal(|| None::<String>);
    let mut settings = use_signal(|| false);
    let mut sure = use_signal(|| false);
    rsx! {
        div { class: "page",
            div { class: "page-main",
                if let Some(d) = t.description.clone() {
                    p { {visible(&d).into_owned()} }
                }
                if t.facts.is_empty() {
                    p { class: "quiet", "No facts yet." }
                }
                for (key, fact) in t.facts.clone() {
                    {
                        let row = fact_row(&key, &fact, now_secs());
                        let on = editing().as_deref() == Some(key.as_str());
                        rsx! {
                            div { key: "{key}", class: "kept fact",
                                p { strong { {visible(&row.line).into_owned()} } }
                                p { class: if row.stale { "trouble" } else { "remark" }, {sentence(&visible(&row.detail))} }
                                if on {
                                    FactForm { target: name.clone(), fact_key: key.clone(), value: fact.value.clone(), on_done: move |_| editing.set(None) }
                                } else {
                                    button {
                                        class: "quiet-btn", "aria-label": "Change {key}",
                                        onclick: { let key = key.clone(); move |_| editing.set(Some(key.clone())) },
                                        "Change"
                                    }
                                }
                            }
                        }
                    }
                }
                if editing().as_deref() == Some("") {
                    div { class: "kept",
                        FactForm { target: name.clone(), fact_key: "", value: "", on_done: move |_| editing.set(None) }
                    }
                }
            }
            if settings() {
                TargetForm {
                    // Fresh boxes after a save.
                    key: "{t.kind.as_str()} {t.description:?} {t.default_ttl_days:?}",
                    initial: Some((name.clone(), t.clone())),
                    on_save: move |(_, op)| { settings.set(false); send_op(ws, ui, op) },
                }
            }
        }
        div { class: "foot plain", div { class: "answers",
            button { class: "answer first", onclick: move |_| editing.set(Some(String::new())), "Add a fact" }
            button { class: "answer", onclick: move |_| settings.toggle(), if settings() { "Leave it as it is" } else { "Change what it is" } }
            button {
                class: "answer",
                onclick: { let name = name.clone(); move |_| {
                    if sure() {
                        send_op(ws, ui, Op::RemoveTarget { name: name.clone() });
                        on_gone.call(());
                    } else {
                        sure.set(true);
                    }
                } },
                if sure() { "Yes, delete it with all its facts" } else { "Delete" }
            }
        } }
    }
}

/// Writes a new fact, or changes one: its value, and how long it holds.
#[component]
fn FactForm(target: String, fact_key: String, value: String, on_done: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let is_new = fact_key.is_empty();
    let mut key = use_signal(|| fact_key.clone());
    let mut said = use_signal(|| value.clone());
    let mut days = use_signal(String::new);
    let mut give = move |op: Result<Op, String>| match op {
        Ok(op) => {
            send_op(ws, ui, op);
            on_done.call(());
        }
        Err(e) => ui.write().on_error(e),
    };
    let (t1, t2, t3) = (target.clone(), target.clone(), target);
    rsx! {
        div { class: "form",
            if is_new {
                div { class: "field-row",
                    label { r#for: "fact-key", "Name" }
                    input { id: "fact-key", class: "input", placeholder: "os", value: "{key}", oninput: move |e| key.set(e.value()) }
                }
            }
            div { class: "field-row",
                label { r#for: "fact-value", "Value" }
                input { id: "fact-value", class: "input", value: "{said}", oninput: move |e| said.set(e.value()) }
            }
            if !is_new {
                div { class: "field-row",
                    label { r#for: "fact-days", "Holds for, in days" }
                    input { id: "fact-days", class: "input", inputmode: "numeric", placeholder: "Leave empty to keep it as it is", value: "{days}", oninput: move |e| days.set(e.value()) }
                }
            }
            div { class: "answers",
                button {
                    class: "answer first",
                    onclick: move |_| {
                        // Each op is one message, and a new value starts the time again.
                        let (key, said, days) = (key.peek().clone(), said.peek().clone(), days.peek().clone());
                        if days.trim().is_empty() {
                            give(fact_op(&t1, &key, &said));
                            return;
                        }
                        match (fact_op(&t1, &key, &said), expiry_op(&t1, &key, &days, false, now_secs())) {
                            (Ok(fact), Ok(expiry)) => {
                                if said.trim() != value.trim() {
                                    send_op(ws, ui, fact);
                                }
                                give(Ok(expiry));
                            }
                            (Err(e), _) | (_, Err(e)) => give(Err(e)),
                        }
                    },
                    "Save"
                }
                if !is_new {
                    button { class: "answer", onclick: { let key = fact_key.clone(); move |_| give(expiry_op(&t2, &key, "", true, 0)) }, "Never expires" }
                    button { class: "answer", onclick: { let key = fact_key.clone(); move |_| give(Ok(Op::RemoveFact { target: t3.clone(), key: key.clone() })) }, "Delete this fact" }
                }
                button { class: "answer", onclick: move |_| on_done.call(()), "Cancel" }
            }
        }
    }
}

/// A target's own fields. Its name is its identity, so only a new one has a
/// box for it.
#[component]
fn TargetForm(#[props(default)] initial: Option<(String, Target)>, on_save: EventHandler<(String, Op)>) -> Element {
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let is_new = initial.is_none();
    let was = initial.as_ref();
    let mut name = use_signal(|| was.map(|(n, _)| n.clone()).unwrap_or_default());
    let mut kind = use_signal(|| was.map(|(_, t)| t.kind).unwrap_or(TargetKind::Other).as_str().to_string());
    let mut desc = use_signal(|| was.and_then(|(_, t)| t.description.clone()).unwrap_or_default());
    let mut ttl = use_signal(|| was.map(|(_, t)| ttl_field(t)).unwrap_or_default());
    rsx! {
        div { class: "page-main form",
            if is_new {
                div { class: "field-row",
                    label { r#for: "target-name", "Name" }
                    input { id: "target-name", class: "input", placeholder: "Letters, digits, . _ and -", value: "{name}", oninput: move |e| name.set(e.value()) }
                }
            }
            div { class: "field-row",
                label { r#for: "target-kind", "Kind" }
                select {
                    id: "target-kind", class: "input", value: "{kind}", onchange: move |e| kind.set(e.value()),
                    for k in TargetKind::ALL {
                        option { value: "{k.as_str()}", selected: kind() == k.as_str(), {sentence(k.as_str())} }
                    }
                }
            }
            div { class: "field-row",
                label { r#for: "target-desc", "Description" }
                input { id: "target-desc", class: "input", value: "{desc}", oninput: move |e| desc.set(e.value()) }
            }
            div { class: "field-row",
                label { r#for: "target-ttl", "Facts hold for, in days" }
                input { id: "target-ttl", class: "input", inputmode: "numeric", placeholder: "90, unless you say otherwise", value: "{ttl}", oninput: move |e| ttl.set(e.value()) }
            }
            div { class: "answers",
                button {
                    class: "answer first",
                    onclick: move |_| match target_op(&name(), &kind(), &desc(), &ttl()) {
                        Ok(op) => on_save.call((name().trim().to_string(), op)),
                        Err(e) => ui.write().on_error(e),
                    },
                    "Save"
                }
            }
        }
    }
}

#[component]
fn TransferPage() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let mut paste = use_signal(String::new);
    let s = ui.read();
    rsx! {
        div { class: "page", div { class: "page-main form",
            h3 { "Take them out" }
            div { class: "answers",
                if let Some(toml) = s.exported.clone() {
                    button { class: "answer first", onclick: { let t = toml.clone(); move |_| download_text("field-notes.toml", &t) }, "Save as a file" }
                    button { class: "answer", onclick: { let t = toml.clone(); move |_| copy_text(&t) }, "Copy" }
                } else {
                    button { class: "answer first", onclick: move |_| act(ws, ui, "notes-export".into(), QueryPayload::NotesExport), "Write them out" }
                }
            }
            if let Some(toml) = s.exported.clone() {
                pre { class: "long", tabindex: "0", {toml.lines().map(visible).collect::<Vec<_>>().join("\n")} }
            }
            h3 { "Bring some in" }
            textarea {
                class: "file-text", rows: "6", placeholder: "Paste notes that were written out before", "aria-label": "Notes to bring in", spellcheck: "false",
                value: "{paste}",
                oninput: move |e| {
                    paste.set(e.value());
                    ui.write().invalidate_preview();
                },
            }
            if let Some(d) = s.diff.clone() {
                p { strong { {sentence(&diff_summary(&d))} } }
                for (t, k, v) in d.added.iter() {
                    p { {visible(&format!("New: {t}.{k} = {v}")).into_owned()} }
                }
                for (t, k, old, new) in d.changed.iter() {
                    p { {visible(&format!("Changed: {t}.{k}, from {old} to {new}")).into_owned()} }
                }
                for nt in d.new_targets.iter() {
                    p { {visible(&format!("New target: {}", new_target_label(nt))).into_owned()} }
                }
            }
            div { class: "answers",
                if s.diff.is_some() {
                    button {
                        class: "answer first",
                        onclick: move |_| {
                            let op = ui.peek().apply_op();
                            if let Some(op) = op {
                                send_op(ws, ui, op);
                            }
                        },
                        "Bring them in"
                    }
                } else {
                    button {
                        class: "answer first",
                        disabled: paste().trim().is_empty(),
                        onclick: move |_| {
                            let t = paste();
                            ui.write().begin_preview(t.clone());
                            act(ws, ui, "notes-preview".into(), QueryPayload::NotesImportPreview { toml: t });
                        },
                        "Show what would change"
                    }
                }
            }
        } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_fieldnotes::Citation;

    fn proposal(citation: Option<&str>) -> Proposal {
        Proposal {
            id: 7,
            target: "web".into(),
            kind: None,
            key: "os".into(),
            value: "debian 12".into(),
            reason: "uname".into(),
            evidence: None,
            session: "s".into(),
            proposed_at: 0,
            citation: citation.map(|t| Citation { tool: t.into(), at: 0, suspicious: false }),
            flags: vec![],
            base: None,
        }
    }

    fn fact(expires: Option<u64>) -> Fact {
        Fact {
            value: "debian 12".into(),
            source: Source::Operator,
            approved_at: 0,
            checked_at: 86_400,
            expires_at: expires,
        }
    }

    #[test]
    fn title_and_citation_badge() {
        assert_eq!(proposal_title(&proposal(None)), "web.os = debian 12");
        assert_eq!(citation_badge(&proposal(Some("shell.exec"))), Ok("shell.exec".into()));
        assert_eq!(citation_badge(&proposal(None)), Err(()));
        let named = Proposal { evidence: Some("shell.exec".into()), ..proposal(None) };
        assert!(seen(&named).starts_with("Not confirmed. It says shell.exec"), "its word isn't proof");
        assert!(seen(&proposal(Some("shell.exec"))).starts_with("Yes"));
    }

    #[test]
    fn approve_op_trims_the_edit_and_blank_means_as_proposed() {
        assert_eq!(approve_op(3, None, false), Op::Approve { id: 3, value: None, force: false });
        assert_eq!(approve_op(3, Some("  "), true), Op::Approve { id: 3, value: None, force: true });
        assert_eq!(
            approve_op(3, Some(" debian 13 "), false),
            Op::Approve { id: 3, value: Some("debian 13".into()), force: false }
        );
    }

    #[test]
    fn conflict_parsing_and_correlation_id() {
        assert_eq!(parse_conflict("changed: current value is x y"), Some(Some("x y".into())));
        assert_eq!(parse_conflict("changed: the fact no longer exists"), Some(None));
        assert_eq!(parse_conflict("unknown proposal"), None);
        assert_eq!(approve_id("notes-approve-12"), Some(12));
        assert_eq!(approve_id("notes-op"), None);
    }

    #[test]
    fn a_conflict_keeps_the_card_open_and_a_later_ok_clears_it() {
        let mut ui = FieldNotesUi::default();
        ui.notebook.queue.push(proposal(None));
        ui.on_op_result("notes-approve-7", Err("changed: current value is old".into()));
        assert_eq!(ui.conflicts.get(&7), Some(&Some("old".to_string())));
        assert!(ui.error.is_none());
        ui.on_op_result("notes-approve-7", Err("changed: the fact no longer exists".into()));
        assert_eq!(ui.conflicts.get(&7), Some(&None));
        assert!(ui.error.is_none());
        assert!(conflict_text(None).contains("was removed"));
        assert!(conflict_text(Some("old")).contains("Current value: old"));
        ui.on_op_result("notes-approve-7", Ok(OpResult::Approved { target: "web".into(), key: "os".into() }));
        assert!(ui.conflicts.is_empty());
        assert_eq!(ui.notice.as_deref(), Some("Approved web.os"));
        ui.on_op_result("notes-op", Err("boom".into()));
        assert_eq!(ui.error.as_deref(), Some("boom"));
    }

    #[test]
    fn a_new_list_drops_conflicts_for_proposals_that_left() {
        let mut ui = FieldNotesUi::default();
        ui.conflicts.insert(7, Some("old".into()));
        ui.on_notes(Notebook::default());
        assert!(ui.conflicts.is_empty());
    }

    #[test]
    fn fact_row_shows_source_checked_date_expiry_and_stale() {
        let live = fact_row("os", &fact(Some(10 * 86_400)), 86_400);
        assert_eq!(live.line, "os = debian 12");
        assert_eq!(live.detail, "from you, checked 1970-01-02, expires 1970-01-11");
        assert!(!live.stale);
        let stale = fact_row("os", &fact(Some(86_400)), 2 * 86_400);
        assert!(stale.stale);
        assert!(stale.detail.ends_with("expired 1970-01-02"));
        assert!(fact_row("os", &fact(None), 0).detail.ends_with("never expires"));
    }

    #[test]
    fn expiry_op_counts_days_or_never() {
        assert_eq!(
            expiry_op("web", "os", " 30 ", false, 1000).unwrap(),
            Op::SetExpiry { target: "web".into(), key: "os".into(), expires_at: Some(1000 + 30 * 86_400) }
        );
        assert_eq!(
            expiry_op("web", "os", "", true, 1000).unwrap(),
            Op::SetExpiry { target: "web".into(), key: "os".into(), expires_at: None }
        );
        assert!(expiry_op("web", "os", "x", false, 0).is_err());
        assert!(expiry_op("web", "os", "0", false, 0).is_err());
    }

    #[test]
    fn target_op_validates_and_defaults() {
        assert_eq!(
            target_op(" web ", "service", " the box ", "30").unwrap(),
            Op::UpsertTarget {
                name: "web".into(),
                kind: TargetKind::Service,
                description: Some("the box".into()),
                default_ttl_days: Some(30)
            }
        );
        assert_eq!(
            target_op("web", "bogus", "", "").unwrap(),
            Op::UpsertTarget { name: "web".into(), kind: TargetKind::Other, description: None, default_ttl_days: None }
        );
        assert!(target_op(" ", "host", "", "").is_err());
        assert!(target_op("web", "host", "", "abc").is_err());
        // 1..=MAX_TTL_DAYS, stated in the error.
        assert!(target_op("web", "host", "", "1").is_ok());
        assert!(target_op("web", "host", "", "3650").is_ok());
        for bad in ["0", "3651", "4294967295"] {
            let e = target_op("web", "host", "", bad).unwrap_err();
            assert!(e.contains("1 to 3650"), "{bad}: {e}");
        }
    }

    #[test]
    fn a_proposal_not_in_the_queue_is_reported_and_its_conflict_dropped() {
        use aivyx_ipc::protocol::{notes_proposal_gone_text, parse_notes_proposal_gone};
        let gone = notes_proposal_gone_text(7);
        assert!(gone.starts_with("proposal 7 is not in the queue (it doesn't exist, was replaced"), "{gone}");
        assert_eq!(parse_notes_proposal_gone(&gone), Some(7));
        assert_eq!(parse_notes_proposal_gone("no proposal 7"), None);
        let mut ui = FieldNotesUi::default();
        ui.on_op_result("notes-approve-7", Err("changed: current value is old".into()));
        assert!(ui.conflicts.contains_key(&7));
        ui.on_op_result("notes-approve-7", Err(gone.clone()));
        assert!(!ui.conflicts.contains_key(&7));
        assert_eq!(ui.error.as_deref(), Some(gone.as_str()));
    }

    #[test]
    fn stored_ttls_show_clamped_like_the_crate() {
        let t = |d| Target { kind: TargetKind::Host, description: None, default_ttl_days: d, facts: Default::default() };
        assert_eq!(ttl_field(&t(None)), "");
        assert_eq!(ttl_field(&t(Some(30))), "30");
        assert_eq!(ttl_field(&t(Some(0))), "1");
        assert_eq!(ttl_field(&t(Some(9999))), "3650");
        assert_eq!(shown_ttl(9999), t(Some(9999)).ttl_days());
    }

    #[test]
    fn fact_op_needs_key_and_value_and_is_never_a_propose() {
        let op = fact_op("web", " os ", " debian ").unwrap();
        assert_eq!(op, Op::SetFact { target: "web".into(), key: "os".into(), value: "debian".into() });
        assert!(op.is_operator_only());
        assert!(fact_op("web", "", "v").is_err());
        assert!(fact_op("web", "k", " ").is_err());
    }

    #[test]
    fn diff_summary_and_new_target_label() {
        let d = ImportDiff {
            added: vec![("a".into(), "k".into(), "v".into())],
            changed: vec![],
            unchanged: 4,
            new_targets: vec![NewTargetWire {
                name: "web".into(),
                kind: TargetKind::Service,
                description: Some("the box".into()),
                default_ttl_days: Some(30),
            }],
        };
        assert_eq!(diff_summary(&d), "added 1 · changed 0 · unchanged 4 · new targets 1");
        assert_eq!(new_target_label(&d.new_targets[0]), "web (service): the box · default expiry 30 days");
    }

    fn diff() -> ImportDiff {
        ImportDiff::default()
    }

    #[test]
    fn apply_sends_exactly_the_previewed_text() {
        let mut ui = FieldNotesUi::default();
        assert_eq!(ui.apply_op(), None);
        ui.begin_preview("a = 1".into());
        assert_eq!(ui.apply_op(), None, "no diff yet");
        ui.on_diff(diff());
        assert_eq!(ui.apply_op(), Some(Op::Import { toml: "a = 1".into(), file: "studio".into() }));
        ui.invalidate_preview();
        assert_eq!(ui.apply_op(), None, "an edited box needs a fresh preview");
        assert!(ui.diff.is_none());
    }

    #[test]
    fn a_diff_for_an_edited_box_is_ignored() {
        let mut ui = FieldNotesUi::default();
        ui.begin_preview("a = 1".into());
        ui.invalidate_preview();
        ui.on_diff(diff());
        assert!(ui.diff.is_none());
        assert_eq!(ui.apply_op(), None);
    }

    #[test]
    fn a_list_error_shows_once_until_a_list_loads() {
        let mut ui = FieldNotesUi::default();
        ui.on_list_error("down".into());
        assert_eq!(ui.error.as_deref(), Some("down"));
        ui.begin_action();
        ui.on_list_error("down".into());
        assert!(ui.error.is_none());
        ui.on_notes(Notebook::default());
        ui.on_list_error("down".into());
        assert_eq!(ui.error.as_deref(), Some("down"));
    }

    #[test]
    fn notes_written_out_before_a_change_are_not_offered_after_it() {
        let mut ui = FieldNotesUi::default();
        ui.on_notes(Notebook::default());
        ui.on_exported("old".into());
        ui.on_notes(Notebook::default());
        assert_eq!(ui.exported.as_deref(), Some("old"), "nothing changed");
        ui.on_notes(Notebook { targets: [("web".to_string(), Target::default())].into(), ..Default::default() });
        assert_eq!(ui.exported, None);
    }

    #[test]
    fn a_fact_can_not_hold_longer_than_is_allowed() {
        assert!(expiry_op("web", "os", &MAX_TTL_DAYS.to_string(), false, 0).is_ok());
        assert!(expiry_op("web", "os", &(u64::from(MAX_TTL_DAYS) + 1).to_string(), false, 0).is_err());
        assert!(expiry_op("web", "os", &u64::MAX.to_string(), false, 0).is_err());
    }
}

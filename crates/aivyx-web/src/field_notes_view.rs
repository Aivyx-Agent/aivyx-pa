//! The Studio's Field notes page: review the model's proposed facts, curate
//! the approved ones per target, and export / import the notebook. Only
//! operator ops go out from here: the page never builds `Op::Propose`.

use std::collections::BTreeMap;

use aivyx_fieldnotes::{
    Fact, MAX_TTL_DAYS, Notebook, Op, OpResult, Proposal, Source, Target, TargetKind, validate, ymd,
};
use aivyx_ipc::protocol::{FrontendMessage, NewTargetWire, QueryPayload};
use dioxus::prelude::*;

use crate::Sender;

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
                    // A replaced (or already reviewed) proposal: its card is
                    // stale. The list is reloaded after every op result, so
                    // the queue shows the new proposal; drop any conflict.
                    if let Some(n) = parse_replaced(&e) {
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

/// How many proposals wait for review (the nav badge and the chat banner).
pub fn queue_count(nb: &Notebook) -> usize {
    nb.queue.len()
}

/// The chat banner text, `None` when nothing waits.
pub fn banner_text(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 field-note proposal waiting".into()),
        n => Some(format!("{n} field-note proposals waiting")),
    }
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

/// `"proposal N was replaced or already reviewed"` (the daemon's text for a
/// proposal id that is gone; a re-proposal of the same fact gets a new id)
/// -> `Some(N)`.
pub fn parse_replaced(err: &str) -> Option<u64> {
    err.strip_prefix("proposal ")?
        .strip_suffix(" was replaced or already reviewed")?
        .parse()
        .ok()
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
        OpResult::Rejected { target, key } => format!("Rejected {target}.{key}"),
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
        Source::Operator => "operator".into(),
        Source::Agent { tool: Some(t), .. } => format!("agent (cited {t})"),
        Source::Agent { tool: None, .. } => "agent (uncited)".into(),
        Source::Import { file } => format!("import {file}"),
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
            "{} · checked {} · {}",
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
        if d == 0 {
            return Err("Expiry days must be at least 1".into());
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

#[component]
pub fn FieldNotesPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();

    use_effect(move || {
        ws.send(list_query());
    });

    let s = ui();
    let waiting = queue_count(&s.notebook);
    rsx! {
        div { class: "settings",
            div { class: "panel-head",
                h3 { "Field notes" }
                if s.loaded {
                    span { class: "label-tech", "{waiting} waiting · {s.notebook.targets.len()} targets" }
                }
                button { class: "btn-ghost", onclick: move |_| { ws.send(list_query()); }, "Refresh" }
            }
            p { class: "help",
                "Facts about your machines, services and repos. The assistant can only propose a fact; nothing is trusted until you approve it."
            }
            if let Some(err) = s.error.clone() {
                div { class: "notice err", role: "alert",
                    "{err} "
                    button { class: "btn-ghost", onclick: move |_| ui.write().error = None, "Dismiss" }
                }
            }
            if let Some(n) = s.notice.clone() {
                div { class: "notice ok", role: "status", "{n}" }
            }
            div { class: "glass-card", style: "margin-top:16px;",
                h4 { "Queue" }
                if s.notebook.queue.is_empty() {
                    p { class: "help", "No proposals waiting." }
                }
                for p in s.notebook.queue.iter() {
                    ProposalCard { key: "{p.id}", p: p.clone(), conflict: s.conflicts.get(&p.id).cloned() }
                }
            }
            TargetsSection {}
            TransferSection {}
        }
    }
}

#[component]
fn ProposalCard(p: Proposal, conflict: Option<Option<String>>) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<FieldNotesUi>>();
    let mut editing = use_signal(|| false);
    let mut edited = use_signal(|| p.value.clone());
    let id = p.id;
    let title = proposal_title(&p);
    let badge = citation_badge(&p);
    let approve = move |force: bool, value: Option<String>| {
        act(
            ws,
            ui,
            format!("notes-approve-{id}"),
            QueryPayload::NotesOp { op: approve_op(id, value.as_deref(), force) },
        );
    };

    rsx! {
        div { style: "padding:8px 0; border-top:1px solid var(--border, #3333);",
            strong { "{title}" }
            " "
            match badge {
                Ok(tool) => rsx! { span { class: "label-tech", "cited: {tool}" } },
                Err(()) => rsx! { span { class: "notice err", style: "padding:2px 8px;", "uncited" } },
            }
            for f in p.flags.iter() {
                " "
                span { class: "notice err", style: "padding:2px 8px;", "flag: {f}" }
            }
            div { class: "help", "Reason: {p.reason}" }
            if let Some(e) = p.evidence.clone() {
                div { class: "help", "Evidence: {e}" }
            }
            if let Some(b) = p.base.clone() {
                div { class: "help", "Current value: {b}" }
            }
            if let Some(cur) = conflict {
                div { class: "notice err", role: "alert", style: "margin-top:6px;",
                    "{conflict_text(cur.as_deref())} "
                    button {
                        class: "btn-ghost",
                        onclick: move |_| {
                            let v = if editing() { Some(edited()) } else { None };
                            approve(true, v);
                        },
                        "Approve anyway"
                    }
                }
            }
            div { style: "display:flex; gap:8px; margin-top:6px;",
                button { class: "btn", onclick: move |_| approve(false, if editing() { Some(edited()) } else { None }), "Approve" }
                button { class: "btn-ghost", onclick: move |_| {
                    if !editing() {
                        edited.set(p.value.clone());
                    }
                    editing.set(!editing());
                }, "Edit" }
                button {
                    class: "btn-ghost",
                    onclick: move |_| send_op(ws, ui, Op::Reject { id }),
                    "Reject"
                }
            }
            if editing() {
                input { class: "input", "aria-label": "Edited value", value: "{edited}", oninput: move |e| edited.set(e.value()) }
            }
        }
    }
}

#[component]
fn TargetsSection() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let mut selected = use_signal(|| Option::<String>::None);
    let mut t_name = use_signal(String::new);
    let mut t_kind = use_signal(|| TargetKind::Other.as_str().to_string());
    let mut t_desc = use_signal(String::new);
    let mut t_ttl = use_signal(String::new);
    let mut confirm = use_signal(|| false);

    let s = ui();
    let names: Vec<String> = s.notebook.targets.keys().cloned().collect();
    let current: Option<(String, Target)> = selected()
        .and_then(|n| s.notebook.targets.get(&n).map(|t| (n, t.clone())));

    rsx! {
        div { class: "glass-card", style: "margin-top:16px;",
            h4 { "Targets" }
            if names.is_empty() {
                p { class: "help", "No targets yet." }
            }
            div { style: "display:flex; gap:8px; flex-wrap:wrap;",
                for n in names {
                    button {
                        key: "{n}",
                        class: if selected().as_deref() == Some(n.as_str()) { "btn" } else { "btn-ghost" },
                        onclick: {
                            let n = n.clone();
                            move |_| {
                                confirm.set(false);
                                selected.set(Some(n.clone()));
                            }
                        },
                        "{n}"
                    }
                }
            }
            if let Some((name, t)) = current {
                div { style: "margin-top:12px;",
                    strong { "{name}" }
                    span { class: "help",
                        " {t.kind.as_str()} · default expiry {t.ttl_days()} days"
                        if let Some(d) = t.description.clone() { " · {d}" }
                    }
                    div { style: "display:flex; gap:8px; margin-top:6px;",
                        button {
                            class: "btn-ghost",
                            onclick: {
                                let name = name.clone();
                                let t = t.clone();
                                move |_| {
                                    t_name.set(name.clone());
                                    t_kind.set(t.kind.as_str().to_string());
                                    t_desc.set(t.description.clone().unwrap_or_default());
                                    t_ttl.set(ttl_field(&t));
                                }
                            },
                            "Edit target"
                        }
                        if confirm() {
                            span { class: "help", "Delete {name} and all its facts? " }
                            button {
                                class: "btn-ghost",
                                onclick: {
                                    let name = name.clone();
                                    move |_| {
                                        confirm.set(false);
                                        selected.set(None);
                                        send_op(ws, ui, Op::RemoveTarget { name: name.clone() });
                                    }
                                },
                                "Yes, delete"
                            }
                            button { class: "btn-ghost", onclick: move |_| confirm.set(false), "Cancel" }
                        } else {
                            button { class: "btn-ghost", onclick: move |_| confirm.set(true), "Delete target" }
                        }
                    }
                    if t.facts.is_empty() {
                        p { class: "help", "No facts yet." }
                    }
                    for (key, fact) in t.facts.iter() {
                        FactRowView { key: "{name}.{key}", target: name.clone(), fact_key: key.clone(), fact: fact.clone() }
                    }
                    FactForm { target: name.clone() }
                }
            }
            h4 { style: "margin-top:16px;", "Add or edit a target" }
            input { class: "input", placeholder: "Name (a-z, 0-9, . _ -)", "aria-label": "Target name", value: "{t_name}", oninput: move |e| t_name.set(e.value()) }
            select {
                class: "input",
                "aria-label": "Kind",
                value: "{t_kind}",
                onchange: move |e| t_kind.set(e.value()),
                for k in TargetKind::ALL {
                    option { value: "{k.as_str()}", selected: t_kind() == k.as_str(), "{k.as_str()}" }
                }
            }
            input { class: "input", placeholder: "Description", "aria-label": "Description", value: "{t_desc}", oninput: move |e| t_desc.set(e.value()) }
            input { class: "input", placeholder: "Default expiry, 1 to 3650 days (blank: standard 90)", "aria-label": "Default expiry days", value: "{t_ttl}", oninput: move |e| t_ttl.set(e.value()) }
            button {
                class: "btn",
                onclick: move |_| {
                    match target_op(&t_name(), &t_kind(), &t_desc(), &t_ttl()) {
                        Ok(op) => {
                            selected.set(Some(t_name().trim().to_string()));
                            send_op(ws, ui, op);
                        }
                        Err(e) => ui.write().on_error(e),
                    }
                },
                "Save target"
            }
        }
    }
}

#[component]
fn FactRowView(target: String, fact_key: String, fact: Fact) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<FieldNotesUi>>();
    let mut days = use_signal(String::new);
    let row = fact_row(&fact_key, &fact, now_secs());
    let (t1, k1) = (target.clone(), fact_key.clone());
    let (t2, k2) = (target.clone(), fact_key.clone());
    let (t3, k3) = (target, fact_key);
    let mut ui_w = ui;

    rsx! {
        div { style: "padding:8px 0; border-top:1px solid var(--border, #3333);",
            strong { "{row.line}" }
            if row.stale {
                " "
                span { class: "notice err", style: "padding:2px 8px;", "STALE" }
            }
            div { class: "help", "{row.detail}" }
            div { style: "display:flex; gap:8px; margin-top:6px; align-items:center;",
                input { class: "input", style: "max-width:90px;", placeholder: "days", "aria-label": "Expiry days", value: "{days}", oninput: move |e| days.set(e.value()) }
                button {
                    class: "btn-ghost",
                    onclick: move |_| match expiry_op(&t1, &k1, &days(), false, now_secs()) {
                        Ok(op) => send_op(ws, ui, op),
                        Err(e) => ui_w.write().on_error(e),
                    },
                    "Set expiry"
                }
                button {
                    class: "btn-ghost",
                    onclick: move |_| {
                        if let Ok(op) = expiry_op(&t2, &k2, "", true, 0) {
                            send_op(ws, ui, op);
                        }
                    },
                    "Never expires"
                }
                button {
                    class: "btn-ghost",
                    onclick: move |_| send_op(ws, ui, Op::RemoveFact { target: t3.clone(), key: k3.clone() }),
                    "Delete fact"
                }
            }
        }
    }
}

#[component]
fn FactForm(target: String) -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let mut key = use_signal(String::new);
    let mut value = use_signal(String::new);
    rsx! {
        div { style: "margin-top:12px;",
            input { class: "input", placeholder: "Fact key (e.g. os)", "aria-label": "Fact key", value: "{key}", oninput: move |e| key.set(e.value()) }
            input { class: "input", placeholder: "Value", "aria-label": "Fact value", value: "{value}", oninput: move |e| value.set(e.value()) }
            button {
                class: "btn",
                onclick: move |_| match fact_op(&target, &key(), &value()) {
                    Ok(op) => {
                        send_op(ws, ui, op);
                        value.set(String::new());
                    }
                    Err(e) => ui.write().on_error(e),
                },
                "Save fact"
            }
        }
    }
}

#[component]
fn TransferSection() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<FieldNotesUi>>();
    let mut paste = use_signal(String::new);
    let s = ui();
    rsx! {
        div { class: "glass-card", style: "margin-top:16px;",
            h4 { "Export" }
            button {
                class: "btn",
                onclick: move |_| act(ws, ui, "notes-export".into(), QueryPayload::NotesExport),
                "Export TOML"
            }
            if let Some(toml) = s.exported.clone() {
                div { style: "display:flex; gap:8px; margin-top:6px;",
                    button { class: "btn-ghost", onclick: { let t = toml.clone(); move |_| download_text("field-notes.toml", &t) }, "Download" }
                    button { class: "btn-ghost", onclick: { let t = toml.clone(); move |_| copy_text(&t) }, "Copy" }
                }
                textarea { class: "input", readonly: true, rows: "8", "aria-label": "Exported TOML", value: "{toml}" }
            }
            h4 { style: "margin-top:16px;", "Import" }
            textarea {
                class: "input",
                rows: "8",
                placeholder: "Paste an exported TOML here",
                "aria-label": "Import TOML",
                value: "{paste}",
                oninput: move |e| {
                    paste.set(e.value());
                    ui.write().invalidate_preview();
                },
            }
            button {
                class: "btn",
                disabled: paste().trim().is_empty(),
                onclick: move |_| {
                    let t = paste();
                    ui.write().begin_preview(t.clone());
                    act(ws, ui, "notes-preview".into(), QueryPayload::NotesImportPreview { toml: t });
                },
                "Preview"
            }
            if let Some(d) = s.diff.clone() {
                div { style: "margin-top:8px;",
                    p { class: "help", "{diff_summary(&d)}" }
                    for (t, k, v) in d.added.iter() {
                        div { class: "help", "+ {t}.{k} = {v}" }
                    }
                    for (t, k, old, new) in d.changed.iter() {
                        div { class: "help", "~ {t}.{k}: {old} -> {new}" }
                    }
                    for nt in d.new_targets.iter() {
                        div { class: "help", "new target {new_target_label(nt)}" }
                    }
                    button {
                        class: "btn",
                        onclick: move |_| {
                            let op = ui().apply_op();
                            if let Some(op) = op {
                                send_op(ws, ui, op);
                            }
                        },
                        "Apply"
                    }
                }
            }
        }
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
    }

    #[test]
    fn queue_count_and_banner() {
        let mut nb = Notebook::default();
        assert_eq!(queue_count(&nb), 0);
        assert_eq!(banner_text(0), None);
        nb.queue.push(proposal(None));
        assert_eq!(queue_count(&nb), 1);
        assert_eq!(banner_text(1).as_deref(), Some("1 field-note proposal waiting"));
        assert_eq!(banner_text(3).as_deref(), Some("3 field-note proposals waiting"));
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
        assert_eq!(live.detail, "operator · checked 1970-01-02 · expires 1970-01-11");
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
    fn a_replaced_proposal_is_reported_and_its_conflict_dropped() {
        assert_eq!(parse_replaced("proposal 7 was replaced or already reviewed"), Some(7));
        assert_eq!(parse_replaced("no proposal 7"), None);
        let mut ui = FieldNotesUi::default();
        ui.on_op_result("notes-approve-7", Err("changed: current value is old".into()));
        assert!(ui.conflicts.contains_key(&7));
        ui.on_op_result("notes-approve-7", Err("proposal 7 was replaced or already reviewed".into()));
        assert!(!ui.conflicts.contains_key(&7));
        assert_eq!(ui.error.as_deref(), Some("proposal 7 was replaced or already reviewed"));
    }

    #[test]
    fn stored_ttls_show_clamped_like_the_crate() {
        let t = |d| Target { kind: TargetKind::Host, description: None, default_ttl_days: d, facts: Default::default() };
        assert_eq!(ttl_field(&t(None)), "");
        assert_eq!(ttl_field(&t(Some(30))), "30");
        assert_eq!(ttl_field(&t(Some(0))), "1");
        assert_eq!(ttl_field(&t(Some(9999))), "3650");
        assert_eq!(shown_ttl(9999), t(Some(9999)).ttl_days());
        let w = NewTargetWire { name: "w".into(), kind: TargetKind::Host, description: None, default_ttl_days: Some(9999) };
        assert_eq!(new_target_label(&w), "w (host) · default expiry 3650 days");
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
}

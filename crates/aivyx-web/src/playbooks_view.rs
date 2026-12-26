//! The Studio's Playbooks page: the operator's frozen, checked tool-call
//! sequences. List them with their problems, show a file read-only, and run
//! one from a form with one field per param. The report text and outcome of
//! the last run of each playbook stay in the page's state. Freezing a
//! session into a draft is a CLI job (`aivyx-pa playbook freeze`); the page
//! never writes a playbook.
//!
//! A run is one `PlaybookRun` query that the daemon answers when the run
//! ends. The daemon runs it on its own task, so chat and other pages keep
//! working meanwhile; it allows one run per connection, and the page runs
//! one at a time. A dropped connection cancels the run: on reconnect the
//! page stops waiting and says so (`PlaybooksUi::on_reconnect`).

use std::collections::BTreeMap;

use aivyx_capability::display::neutralise;
use aivyx_ipc::protocol::{FrontendMessage, PlaybookEntryWire, PlaybookParamWire, QueryPayload};
use dioxus::prelude::*;

use crate::Sender;
use crate::slip::{Slip, Tone};

const SHOW_PREFIX: &str = "playbook-show-";
const RUN_PREFIX: &str = "playbook-run-";

/// The last run's report as the daemon sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub text: String,
    pub outcome: String,
}

/// The page's state.
#[derive(Default, Clone, PartialEq)]
pub struct PlaybooksUi {
    pub playbooks: Vec<PlaybookEntryWire>,
    pub loaded: bool,
    pub error: Option<String>,
    /// A list-load error was already shown.
    pub list_error_shown: bool,
    /// The playbook whose file is open, with its text.
    pub shown: Option<(String, String)>,
    /// The playbook a run is waiting on.
    pub running: Option<String>,
    /// The last report per playbook, kept across runs and reloads.
    pub reports: BTreeMap<String, RunReport>,
}

impl PlaybooksUi {
    pub fn on_list(&mut self, playbooks: Vec<PlaybookEntryWire>) {
        self.playbooks = playbooks;
        self.loaded = true;
        self.list_error_shown = false;
        // A file that was deleted has nothing to show.
        if let Some((name, _)) = &self.shown
            && !self.playbooks.iter().any(|p| &p.name == name)
        {
            self.shown = None;
        }
    }

    pub fn on_list_error(&mut self, message: String) {
        if !self.list_error_shown {
            self.list_error_shown = true;
            self.error = Some(message);
        }
    }

    pub fn begin_action(&mut self) {
        self.error = None;
    }

    pub fn begin_run(&mut self, name: &str) {
        self.begin_action();
        self.running = Some(name.to_string());
    }

    pub fn on_text(&mut self, id: &str, text: String) {
        if let Some(name) = id.strip_prefix(SHOW_PREFIX) {
            self.shown = Some((name.to_string(), text));
        }
    }

    pub fn on_report(&mut self, id: &str, text: String, outcome: String) {
        if let Some(name) = id.strip_prefix(RUN_PREFIX) {
            if self.running.as_deref() == Some(name) {
                self.running = None;
            }
            self.reports.insert(name.to_string(), RunReport { text, outcome });
        }
    }

    /// The Studio reconnected to the daemon. A run waiting on the old
    /// connection got no report and won't: the daemon cancels a run when its
    /// connection closes (between steps). `resending` is the id of a message
    /// the old connection refused and that goes out again on the new one;
    /// a run that never left is still waiting.
    pub fn on_reconnect(&mut self, resending: Option<&str>) {
        let Some(name) = self.running.clone() else {
            return;
        };
        if resending == Some(format!("{RUN_PREFIX}{name}").as_str()) {
            return;
        }
        self.running = None;
        self.error = Some(format!(
            "The connection to the daemon dropped while {name} was running, so the daemon \
             cancelled it between steps. Its report never arrived: steps before the cut may \
             have run. See the Audit page for what ran."
        ));
    }

    /// A failed query. A refused run leaves no report: `error` says why.
    pub fn on_error(&mut self, id: &str, message: String) {
        if let Some(name) = id.strip_prefix(RUN_PREFIX)
            && self.running.as_deref() == Some(name)
        {
            self.running = None;
        }
        self.error = Some(message);
    }
}

pub fn list_query() -> FrontendMessage {
    FrontendMessage::Query { id: "playbook-list".into(), payload: QueryPayload::PlaybookList }
}

pub fn show_query(name: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: format!("{SHOW_PREFIX}{name}"),
        payload: QueryPayload::PlaybookShow { name: name.into() },
    }
}

pub fn run_query(name: &str, params: BTreeMap<String, String>) -> FrontendMessage {
    FrontendMessage::Query {
        id: format!("{RUN_PREFIX}{name}"),
        payload: QueryPayload::PlaybookRun { name: name.into(), params },
    }
}

/// The run form's values as the `params` map: every declared param, exactly
/// as typed. A blank field is a missing param, and a value with `{{` is
/// refused here with the daemon's reason (it could carry a secret handle
/// the run's plan never showed).
pub fn params_map(
    declared: &[PlaybookParamWire],
    values: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for p in declared {
        let v = values.get(&p.name).map(String::as_str).unwrap_or("");
        if v.trim().is_empty() {
            return Err(format!("Fill in {}", neutralise(&p.name)));
        }
        if v.contains("{{") {
            return Err(format!("{} can't contain \"{{{{\"", neutralise(&p.name)));
        }
        out.insert(p.name.clone(), v.to_string());
    }
    Ok(out)
}

/// The badge for an outcome: its label and the notice class to colour it.
/// `succeeded` is ok, `failed at step N` is an error, anything else
/// (`cancelled at step N`) a warning.
pub fn outcome_badge(outcome: &str) -> (String, &'static str) {
    let shown = neutralise(outcome);
    let mut label = shown.clone();
    if let Some(first) = label.get(..1) {
        label = first.to_uppercase() + &label[1..];
    }
    let class = if outcome == "succeeded" {
        "ok"
    } else if outcome.starts_with("failed") {
        "err"
    } else {
        "warn"
    };
    (label, class)
}

/// The problems as display rows, each neutralised (the text came from the
/// daemon, and from files that may hold anything).
pub fn problem_rows(problems: &[String]) -> Vec<String> {
    problems.iter().map(|p| neutralise(p)).collect()
}

/// The list line's status: `"ready"` or `"2 problems"`.
pub fn status_label(e: &PlaybookEntryWire) -> String {
    match e.problems.len() {
        0 => "ready".into(),
        1 => "1 problem".into(),
        n => format!("{n} problems"),
    }
}

/// Whether the Run button works: no problems, and no other run waiting.
pub fn can_run(e: &PlaybookEntryWire, running: Option<&str>) -> bool {
    e.problems.is_empty() && running.is_none()
}

/// A file or report line by line, each line neutralised (a control or
/// disguising character shown as its escape), as the CLI prints it.
pub fn display_text(text: &str) -> String {
    text.lines().map(neutralise).collect::<Vec<_>>().join("\n")
}

#[component]
pub fn PlaybooksPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<PlaybooksUi>>();
    let mut open = use_signal(|| None::<String>);
    use_hook(|| {
        ui.write().error = None;
        ws.send(list_query());
    });

    let s = ui.read().clone();
    rsx! {
        section { class: "place",
            p { class: "place-note",
                "Steps that were recorded once and run again the same way, without the model. Running one is your approval of all its steps; your access settings still hold. Record one with aivyx-pa playbook freeze."
            }
            if let Some(err) = s.error.clone() {
                p { class: "notice err", role: "alert", "{err}" }
            }
            if let Some(name) = s.running.clone() {
                p { class: "notice", role: "status", "{neutralise(&name)} is running. Its report comes when it ends. Closing this tab stops it after the step it is at." }
            }
            if !s.loaded {
                if s.error.is_none() {
                    p { class: "place-note", "Loading." }
                }
            } else if s.playbooks.is_empty() {
                p { class: "place-note", "No playbooks yet." }
            }
            ol { class: "strips", "aria-label": "Playbooks",
                for entry in s.playbooks.clone() {
                    PlaybookStrip {
                        key: "{entry.name}", open: open.read().as_deref() == Some(entry.name.as_str()),
                        press: { let name = entry.name.clone(); move |_| {
                            let next = if open.peek().as_deref() == Some(name.as_str()) { None } else { Some(name.clone()) };
                            open.set(next);
                        } },
                        entry: entry.clone(),
                    }
                }
            }
        }
    }
}

/// What a strip says: a run that goes on, then problems, then how the last run
/// went.
fn strip_status(e: &PlaybookEntryWire, ui: &PlaybooksUi) -> (String, Tone) {
    if ui.running.as_deref() == Some(e.name.as_str()) {
        return ("running".into(), Tone::There);
    }
    match ui.reports.get(&e.name) {
        _ if !e.problems.is_empty() => (status_label(e), Tone::Failed),
        Some(r) => {
            let (label, class) = outcome_badge(&r.outcome);
            (label, if class == "err" { Tone::Failed } else { Tone::There })
        }
        None => (status_label(e), Tone::There),
    }
}

#[component]
fn PlaybookStrip(entry: PlaybookEntryWire, open: bool, press: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<PlaybooksUi>>();
    let mut values = use_signal(BTreeMap::<String, String>::new);
    let mut missing = use_signal(|| None::<String>);

    let s = ui.read().clone();
    let name = entry.name.clone();
    let file = s.shown.as_ref().filter(|(n, _)| *n == name).map(|(_, text)| display_text(text));
    let report = s.reports.get(&name).cloned();
    let runnable = can_run(&entry, s.running.as_deref());
    let (status, tone) = strip_status(&entry, &s);
    let desc = neutralise(&entry.description);
    let (run, show) = (name.clone(), name.clone());
    let declared = entry.params.clone();
    let file_open = file.is_some();
    rsx! {
        Slip {
            kind: "playbook", title: neutralise(&entry.name), amount: if entry.unattended { "may run alone" } else { "" }, status, tone, open, press,
            div { class: "page", div { class: "page-main",
                if !desc.is_empty() {
                    p { "{desc}" }
                }
                for (i, problem) in problem_rows(&entry.problems).into_iter().enumerate() {
                    p { key: "{i}", class: "trouble", "{problem}" }
                }
                if !entry.params.is_empty() {
                    div { class: "form",
                        for (i, p) in entry.params.clone().into_iter().enumerate() {
                            div { key: "{p.name}", class: "field-row",
                                label { r#for: "param-{name}-{i}", "{neutralise(&p.name)}" }
                                input {
                                    id: "param-{name}-{i}", class: "input",
                                    placeholder: p.pattern.as_deref().map(|pattern| format!("Must match {}", neutralise(pattern))),
                                    value: values.read().get(&p.name).cloned().unwrap_or_default(),
                                    oninput: { let name = p.name.clone(); move |e: FormEvent| { values.write().insert(name.clone(), e.value()); } },
                                }
                            }
                        }
                    }
                }
                if let Some(r) = report {
                    h3 { "The last run: {outcome_badge(&r.outcome).0.to_lowercase()}" }
                    pre { class: "file-text", "{display_text(&r.text)}" }
                }
                if let Some(text) = file {
                    h3 { "Its file" }
                    pre { class: "file-text", "{text}" }
                }
            } }
            div { class: "foot plain",
                if let Some(why) = missing() {
                    p { class: "warning", role: "alert", "{why}." }
                }
                div { class: "answers",
                    button {
                        class: "answer first", disabled: !runnable,
                        onclick: move |_| match params_map(&declared, &values.peek()) {
                            Ok(params) => {
                                missing.set(None);
                                ui.write().begin_run(&run);
                                ws.send(run_query(&run, params));
                            }
                            Err(why) => missing.set(Some(why)),
                        },
                        "Run it"
                    }
                    button {
                        class: "answer",
                        onclick: move |_| {
                            if file_open {
                                ui.write().shown = None;
                            } else {
                                ui.write().begin_action();
                                ws.send(show_query(&show));
                            }
                        },
                        if file_open { "Hide its file" } else { "Show its file" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(name: &str) -> PlaybookParamWire {
        PlaybookParamWire { name: name.into(), pattern: None }
    }

    fn entry(name: &str, problems: &[&str]) -> PlaybookEntryWire {
        PlaybookEntryWire {
            name: name.into(),
            description: String::new(),
            unattended: false,
            params: Vec::new(),
            problems: problems.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn vals(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn params_map_keeps_every_declared_param_exactly_as_typed() {
        let got = params_map(&[param("host"), param("dir")], &vals(&[("host", " nas01"), ("dir", "/a b"), ("extra", "x")]));
        assert_eq!(got, Ok(vals(&[("host", " nas01"), ("dir", "/a b")])));
        assert_eq!(params_map(&[], &BTreeMap::new()), Ok(BTreeMap::new()));
    }

    #[test]
    fn params_map_refuses_blank_and_handle_carrying_values() {
        assert_eq!(params_map(&[param("host")], &vals(&[("host", "  ")])), Err("Fill in host".into()));
        assert_eq!(params_map(&[param("host")], &BTreeMap::new()), Err("Fill in host".into()));
        let e = params_map(&[param("host")], &vals(&[("host", "{{secret:pw}}")])).unwrap_err();
        assert!(e.starts_with("host can't contain"), "{e}");
    }

    #[test]
    fn outcome_badges_by_kind() {
        assert_eq!(outcome_badge("succeeded"), ("Succeeded".into(), "ok"));
        assert_eq!(outcome_badge("failed at step 2"), ("Failed at step 2".into(), "err"));
        assert_eq!(outcome_badge("cancelled at step 3"), ("Cancelled at step 3".into(), "warn"));
        // A hostile outcome is shown as escapes.
        assert_eq!(outcome_badge("x\u{202e}y").0, "X\\u{202e}y");
        assert_eq!(outcome_badge("").0, "");
    }

    #[test]
    fn problems_become_neutralised_rows_and_a_status() {
        let rows = problem_rows(&["step 1: check = \"TODO\"".into(), "bad\u{202e}name".into()]);
        assert_eq!(rows, ["step 1: check = \"TODO\"", "bad\\u{202e}name"]);
        assert_eq!(status_label(&entry("a", &[])), "ready");
        assert_eq!(status_label(&entry("a", &["x"])), "1 problem");
        assert_eq!(status_label(&entry("a", &["x", "y"])), "2 problems");
    }

    #[test]
    fn run_needs_no_problems_and_no_run_waiting() {
        assert!(can_run(&entry("a", &[]), None));
        assert!(!can_run(&entry("a", &["x"]), None));
        assert!(!can_run(&entry("a", &[]), Some("b")));
    }

    #[test]
    fn display_text_neutralises_per_line_and_keeps_the_lines() {
        assert_eq!(display_text("a = 1\nb\u{202e} = 2\n"), "a = 1\nb\\u{202e} = 2");
    }

    #[test]
    fn queries_carry_the_name_in_payload_and_correlation_id() {
        match run_query("probe", vals(&[("host", "nas01")])) {
            FrontendMessage::Query { id, payload: QueryPayload::PlaybookRun { name, params } } => {
                assert_eq!((id.as_str(), name.as_str()), ("playbook-run-probe", "probe"));
                assert_eq!(params, vals(&[("host", "nas01")]));
            }
            m => panic!("{m:?}"),
        }
        match show_query("probe") {
            FrontendMessage::Query { id, payload: QueryPayload::PlaybookShow { name } } => {
                assert_eq!((id.as_str(), name.as_str()), ("playbook-show-probe", "probe"));
            }
            m => panic!("{m:?}"),
        }
    }

    #[test]
    fn state_keeps_the_last_report_per_playbook_across_reloads() {
        let mut ui = PlaybooksUi::default();
        ui.on_list(vec![entry("a", &[]), entry("b", &[])]);
        ui.begin_run("a");
        assert_eq!(ui.running.as_deref(), Some("a"));
        ui.on_report("playbook-run-a", "t1".into(), "succeeded".into());
        assert_eq!(ui.running, None);
        ui.begin_run("a");
        ui.on_report("playbook-run-a", "t2".into(), "failed at step 1".into());
        ui.on_report("playbook-run-b", "tb".into(), "succeeded".into());
        ui.on_list(vec![entry("a", &[]), entry("b", &[])]);
        assert_eq!(ui.reports["a"], RunReport { text: "t2".into(), outcome: "failed at step 1".into() });
        assert_eq!(ui.reports["b"].text, "tb");
    }

    #[test]
    fn a_refused_run_clears_running_and_shows_the_reason_without_a_report() {
        let mut ui = PlaybooksUi::default();
        ui.begin_run("a");
        ui.on_error("playbook-run-a", "playbook a can't run: missing param".into());
        assert_eq!(ui.running, None);
        assert!(ui.error.as_deref().unwrap().contains("missing param"));
        assert!(ui.reports.is_empty());
        // An error for another query leaves a waiting run alone.
        ui.begin_run("b");
        ui.on_error("playbook-show-a", "gone".into());
        assert_eq!(ui.running.as_deref(), Some("b"));
    }

    #[test]
    fn a_reconnect_ends_a_waiting_run_as_cancelled_without_a_report() {
        let mut ui = PlaybooksUi::default();
        ui.on_list(vec![entry("a", &[])]);
        ui.begin_run("a");
        ui.on_reconnect(None);
        assert_eq!(ui.running, None);
        let msg = ui.error.clone().expect("the operator is told");
        assert!(msg.contains("a") && msg.contains("cancel"), "{msg}");
        assert!(!msg.contains("succeeded"));
        assert!(ui.reports.is_empty(), "no result is claimed");
        // Nothing waiting: a reconnect says nothing.
        let mut idle = PlaybooksUi::default();
        idle.on_reconnect(None);
        assert_eq!(idle.error, None);
        // The run never left (its send failed) and is being sent again on
        // the new connection: it is still waiting.
        ui.error = None;
        ui.begin_run("a");
        ui.on_reconnect(Some("playbook-run-a"));
        assert_eq!(ui.running.as_deref(), Some("a"));
        assert_eq!(ui.error, None);
        // Another message being re-sent doesn't save it.
        ui.on_reconnect(Some("playbook-list"));
        assert_eq!(ui.running, None);
    }

    #[test]
    fn show_text_is_kept_until_the_file_leaves_the_list() {
        let mut ui = PlaybooksUi::default();
        ui.on_list(vec![entry("a", &[])]);
        ui.on_text("playbook-show-a", "name = \"a\"".into());
        assert_eq!(ui.shown, Some(("a".into(), "name = \"a\"".into())));
        ui.on_list(vec![entry("a", &[])]);
        assert!(ui.shown.is_some());
        ui.on_list(vec![]);
        assert!(ui.shown.is_none());
    }

    #[test]
    fn a_list_error_shows_once() {
        let mut ui = PlaybooksUi::default();
        ui.on_list_error("down".into());
        ui.error = None;
        ui.on_list_error("down".into());
        assert!(ui.error.is_none());
        ui.on_list(vec![]);
        ui.on_list_error("down".into());
        assert!(ui.error.is_some());
    }

    #[test]
    fn a_strip_says_the_most_pressing_thing() {
        let mut ui = PlaybooksUi::default();
        assert_eq!(strip_status(&entry("a", &[]), &ui), ("ready".into(), Tone::There));
        ui.on_report("playbook-run-a", String::new(), "failed at step 2".into());
        assert_eq!(strip_status(&entry("a", &[]), &ui), ("Failed at step 2".into(), Tone::Failed));
        assert_eq!(strip_status(&entry("a", &["x"]), &ui), ("1 problem".into(), Tone::Failed));
        ui.begin_run("a");
        assert_eq!(strip_status(&entry("a", &["x"]), &ui).0, "running");
        ui.on_report("playbook-run-a", String::new(), "cancelled at step 1".into());
        assert_eq!(strip_status(&entry("a", &[]), &ui).1, Tone::There);
    }
}

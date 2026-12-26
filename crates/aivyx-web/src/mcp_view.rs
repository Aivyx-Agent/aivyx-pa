//! The servers that give the assistant more tools, one strip each: how each
//! did when the daemon started, how its calls went since, and its settings.
//! They are started with the daemon, so a change works after a restart.

use std::collections::HashMap;

use aivyx_ipc::protocol::{FrontendMessage, McpServerCallStats, McpServerConfigView, McpServerStatusView, QueryPayload};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::Sender;
use crate::form::{CheckRow, SaveFoot, TextRow, filled};
use crate::settings_view::RestartNote;
use crate::slip::{PairRows, Slip, Tone, shown};

// ---- state ------------------------------------------------------------------

/// A server's settings as they are typed.
#[derive(Debug, Clone, Default, PartialEq)]
struct ServerText {
    name: String,
    transport: String,
    command: String,
    args: String,
    env: String,
    url: String,
    headers: String,
    enabled: bool,
}

#[derive(Clone, Default, PartialEq)]
pub struct McpState {
    /// How each did when the daemon started.
    servers: Vec<McpServerStatusView>,
    /// What is in the settings file.
    configs: Vec<McpServerConfigView>,
    calls: Vec<McpServerCallStats>,
    loaded: bool,
    pub restart_required: bool,
    /// Reading them failed.
    trouble: Option<String>,
    /// Changes that aren't saved, by the server's name. A new one has none yet.
    texts: HashMap<String, ServerText>,
    saving: Option<String>,
    refused: Option<(String, String)>,
    trying: Option<String>,
    tried: Option<(String, bool, String)>,
}

impl McpState {
    pub fn on_status(&mut self, servers: Vec<McpServerStatusView>) {
        self.servers = servers;
        self.loaded = true;
    }

    pub fn on_calls(&mut self, calls: Vec<McpServerCallStats>) {
        self.calls = calls;
    }

    pub fn on_configs(&mut self, configs: Vec<McpServerConfigView>) {
        self.configs = configs;
    }

    /// A server was saved or removed.
    pub fn saved(&mut self, configs: Vec<McpServerConfigView>) {
        self.configs = configs;
        self.restart_required = true;
        self.refused = None;
        if let Some(name) = self.saving.take() {
            self.texts.remove(&name);
            self.tried = None;
        }
    }

    pub fn on_try(&mut self, ok: bool, tools: usize, error: Option<String>) {
        if let Some(name) = self.trying.take() {
            let said = if ok { format!("It answers, and has {}.", tools_word(tools)) } else { error.unwrap_or_else(|| "It doesn't answer.".into()) };
            self.tried = Some((name, ok, said));
        }
    }

    pub fn failed(&mut self, id: &str, why: String) {
        match id {
            SET | DELETE => {
                if let Some(name) = self.saving.take() {
                    self.refused = Some((name, why));
                }
            }
            TRY => {
                if let Some(name) = self.trying.take() {
                    self.tried = Some((name, false, why));
                }
            }
            _ => self.trouble = Some(why),
        }
    }

    /// The daemon is new or back: what it was sent before, it won't answer.
    pub fn connected(&mut self) {
        self.saving = None;
        self.trying = None;
        self.trouble = None;
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.configs.iter().map(|c| c.name.clone()).chain(self.servers.iter().map(|s| s.name.clone())).collect();
        names.sort();
        names.dedup();
        names
    }

    fn config(&self, name: &str) -> Option<&McpServerConfigView> {
        self.configs.iter().find(|c| c.name == name)
    }
}

const SET: &str = "mc-mcp-set";
const DELETE: &str = "mc-mcp-delete";
const TRY: &str = "mc-mcp-test";

fn ask(id: &str, payload: QueryPayload) -> FrontendMessage {
    FrontendMessage::Query { id: id.into(), payload }
}

// ---- words ------------------------------------------------------------------

fn tools_word(n: usize) -> String {
    if n == 1 { "1 tool".into() } else { format!("{n} tools") }
}

/// Its calls in the last day, and whether most of them went wrong. A refused
/// call counts as one that went wrong: it didn't do what it is there for.
fn calls_words(calls: Option<&McpServerCallStats>) -> (String, bool) {
    let Some(c) = calls.filter(|c| c.calls > 0) else { return ("None in the last day".into(), false) };
    let of = |what: &str| c.outcomes.get(what).copied().unwrap_or(0);
    let bad = of("failed") + of("denied");
    let said = match bad {
        0 => format!("{} in the last day", c.calls),
        _ => format!("{} in the last day, {bad} of them failed", c.calls),
    };
    (said, bad.saturating_mul(2) > c.calls)
}

/// What the strip says about a server.
fn state_words(config: Option<&McpServerConfigView>, status: Option<&McpServerStatusView>, calls_fail: bool) -> (&'static str, Tone) {
    match (config, status) {
        (None, _) => ("Removed at the next start", Tone::Done),
        (Some(c), None) if !c.enabled => ("Switched off", Tone::Done),
        (Some(_), None) => ("Starts at the next start", Tone::There),
        (_, Some(s)) if !s.connected => ("Failed", Tone::Failed),
        _ if calls_fail => ("Its calls fail", Tone::Failed),
        (Some(c), _) if !c.enabled => ("Off at the next start", Tone::There),
        _ => ("Connected", Tone::There),
    }
}

// ---- its settings as text -----------------------------------------------------

fn pair_lines(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n")
}

fn text_of(c: Option<&McpServerConfigView>) -> ServerText {
    let Some(c) = c else { return ServerText { transport: "stdio".into(), enabled: true, ..Default::default() } };
    ServerText {
        name: c.name.clone(),
        transport: c.transport.clone(),
        command: c.command.clone().unwrap_or_default(),
        args: c.args.join("\n"),
        env: pair_lines(&c.env),
        url: c.url.clone().unwrap_or_default(),
        headers: pair_lines(&c.headers),
        enabled: c.enabled,
    }
}

fn read_pairs(text: &str, what: &str) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match line.split_once('=') {
            Some((k, v)) if !k.trim().is_empty() => pairs.push((k.trim().to_string(), v.trim().to_string())),
            _ => return Err(format!("{what}: \"{}\" has no name and value with = between them.", line.trim())),
        }
    }
    Ok(pairs)
}

/// The typed settings, or what is wrong with them. A list nobody touched goes
/// back as it was: an argument may hold a line break of its own.
fn read(t: &ServerText, saved: Option<&McpServerConfigView>, taken: &[String]) -> Result<McpServerConfigView, String> {
    let name = filled(&t.name).ok_or("Give it a name.")?;
    if saved.is_none() && taken.contains(&name) {
        return Err(format!("There is a server called {name} already."));
    }
    let program = t.transport == "stdio";
    let (command, url) = (filled(&t.command).filter(|_| program), filled(&t.url).filter(|_| !program));
    if program && command.is_none() {
        return Err("Say which program starts it.".into());
    }
    if !program && url.is_none() {
        return Err("Fill in its address.".into());
    }
    let was = text_of(saved);
    let args = match saved {
        _ if !program => Vec::new(),
        Some(s) if was.args == t.args => s.args.clone(),
        _ => t.args.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect(),
    };
    let env = match saved {
        _ if !program => Vec::new(),
        Some(s) if was.env == t.env => s.env.clone(),
        _ => read_pairs(&t.env, "Environment")?,
    };
    let headers = match saved {
        _ if program => Vec::new(),
        Some(s) if was.headers == t.headers => s.headers.clone(),
        _ => read_pairs(&t.headers, "Headers")?,
    };
    Ok(McpServerConfigView { name, transport: t.transport.clone(), command, args, env, headers, url, enabled: t.enabled })
}

// ---- the page -----------------------------------------------------------------

/// The key of the server that doesn't exist yet.
const NEW: &str = "";

#[component]
pub fn McpPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut mcp = use_context::<Signal<McpState>>();
    let mut open = use_signal(|| None::<String>);
    use_hook(|| {
        mcp.write().trouble = None;
        ws.send(ask("mc-mcp-status", QueryPayload::GetMcpStatus));
        ws.send(ask("mc-mcp-configs", QueryPayload::GetMcpServerConfigs));
        ws.send(ask("mc-mcp-calls", QueryPayload::GetMcpServerCallStats { window_secs: Some(86_400) }));
    });
    let mut toggle = move |name: String| {
        let next = if open.peek().as_ref() == Some(&name) { None } else { Some(name) };
        open.set(next);
    };
    let st = mcp.read().clone();
    let names = st.names();
    let unsaved = |name: &str| if st.texts.contains_key(name) { Some("Not saved") } else { None };
    rsx! {
        section { class: "place",
            RestartNote { due: st.restart_required }
            p { class: "place-note", "Servers that give your assistant more tools, over the MCP standard." }
            if let Some(why) = st.trouble.clone() {
                p { class: "notice err", role: "alert", {visible(&why).into_owned()} }
            }
            if !st.loaded {
                if st.trouble.is_none() {
                    p { class: "place-note", "Loading." }
                }
            } else if names.is_empty() {
                p { class: "place-note", "None yet." }
            }
            ol { class: "strips", "aria-label": "Servers",
                for name in names {
                    {
                        let config = st.config(&name).cloned();
                        let status = st.servers.iter().find(|s| s.name == name).cloned();
                        let (calls, calls_fail) = calls_words(st.calls.iter().find(|c| c.server_name == name));
                        let (said, tone) = state_words(config.as_ref(), status.as_ref(), calls_fail);
                        let amount = status.as_ref().filter(|s| s.connected).map(|s| tools_word(s.tool_count)).unwrap_or_default();
                        let pressed = name.clone();
                        rsx! {
                            Slip {
                                key: "{name}", kind: "server", title: name.clone(), amount, status: unsaved(&name).unwrap_or(said), tone,
                                open: open.read().as_deref() == Some(name.as_str()), press: move |_| toggle(pressed.clone()),
                                ServerPage { name: name.clone(), config, status, calls, on_gone: move |_| open.set(None) }
                            }
                        }
                    }
                }
                Slip {
                    kind: "new", title: "Add a server", status: unsaved(NEW).unwrap_or(""), tone: Tone::Folded,
                    open: open.read().as_deref() == Some(NEW), press: move |_| toggle(NEW.into()),
                    ServerPage { name: NEW, config: None, status: None, calls: "", on_gone: move |_| open.set(None) }
                }
            }
        }
    }
}

#[component]
fn ServerPage(name: String, config: Option<McpServerConfigView>, status: Option<McpServerStatusView>, calls: String, on_gone: EventHandler<()>) -> Element {
    let ws = use_context::<Sender>();
    let mut mcp = use_context::<Signal<McpState>>();
    let mut sure = use_signal(|| false);
    let is_new = name == NEW;
    let st = mcp.read().clone();
    let saved = text_of(config.as_ref());
    let text = st.texts.get(&name).cloned().unwrap_or_else(|| saved.clone());
    let changed = st.texts.contains_key(&name);
    let program = text.transport == "stdio";
    let busy = st.saving.is_some();
    let result = read(&text, config.as_ref(), &st.names());
    let tried = st.tried.clone().filter(|(n, ..)| *n == name);
    let refused = st.refused.clone().filter(|(n, _)| *n == name).map(|(_, why)| why);
    let trying = st.trying.as_deref() == Some(name.as_str());
    let shown_text = text.clone();
    let key = name.clone();
    let change = use_callback(move |edit: (fn(&mut ServerText, String), String)| {
        let mut next = text.clone();
        edit.0(&mut next, edit.1);
        let mut m = mcp.write();
        m.refused = None;
        m.tried = None;
        if next == saved { m.texts.remove(&key); } else { m.texts.insert(key.clone(), next); }
    });
    let t = shown_text;
    let (for_save, for_try, for_back, for_gone) = (name.clone(), name.clone(), name.clone(), name.clone());
    let (to_save, to_try) = (result.clone(), result);
    let id = if is_new { "new".to_string() } else { name.clone() };
    let facts = status.as_ref().map(|s| {
        let mut pairs = Vec::new();
        if s.connected { pairs.push(("calls".to_string(), calls.clone())); }
        pairs.extend(s.error.iter().map(|e| ("why".to_string(), e.clone())));
        pairs
    }).unwrap_or_default();
    let wrote = status.as_ref().filter(|s| !s.connected && !s.stderr_tail.is_empty()).map(|s| shown(&s.stderr_tail.join("\n")));
    rsx! {
        div { class: "page", div { class: "page-main",
            PairRows { pairs: facts }
            if let Some(text) = wrote {
                h3 { "What it wrote" }
                pre { class: "file-text", "{text}" }
            }
            if !is_new && config.is_none() {
                p { "It isn't in your settings any more. It goes when the daemon starts again." }
            } else {
                div { class: "form",
                    if is_new {
                        TextRow { id: "mcp-{id}-name", label: "Name", value: t.name, example: "github", on: move |v| change((|t, v| t.name = v, v)) }
                    }
                    div { class: "field-row",
                        label { r#for: "mcp-{id}-how", "It is" }
                        select {
                            id: "mcp-{id}-how", class: "input", value: "{t.transport}", onchange: move |e| change((|t, v| t.transport = v, e.value())),
                            option { value: "stdio", selected: program, "A program on this machine" }
                            option { value: "http", selected: t.transport == "http", "At an address" }
                            option { value: "sse", selected: t.transport == "sse", "At an address, the older way (SSE)" }
                        }
                    }
                    if program {
                        TextRow { id: "mcp-{id}-command", label: "Program", value: t.command, example: "npx", on: move |v| change((|t, v| t.command = v, v)) }
                        TextRow { id: "mcp-{id}-args", label: "Arguments", lines: 2, value: t.args, help: "One to a line. A space is part of the argument.", on: move |v| change((|t, v| t.args = v, v)) }
                        TextRow { id: "mcp-{id}-env", label: "Environment", lines: 2, value: t.env, example: "NAME=value", help: "One to a line.", on: move |v| change((|t, v| t.env = v, v)) }
                    } else {
                        TextRow { id: "mcp-{id}-url", label: "Address", value: t.url, example: "http://127.0.0.1:9000/mcp", on: move |v| change((|t, v| t.url = v, v)) }
                        TextRow { id: "mcp-{id}-headers", label: "Headers", lines: 2, value: t.headers, example: "Name=value", help: "One to a line.", on: move |v| change((|t, v| t.headers = v, v)) }
                    }
                    CheckRow { id: "mcp-{id}-on", label: "Start it with the daemon", checked: t.enabled, on: move |on: bool| change((|t, v| t.enabled = v == "true", on.to_string())) }
                }
                if let Some((_, ok, said)) = tried {
                    p { class: if ok { "said-back" } else { "said-back trouble" }, role: "status", {visible(&said).into_owned()} }
                }
            }
        } }
        if is_new || config.is_some() {
            SaveFoot {
                changed, busy, trouble: refused,
                on_save: move |_| {
                    let mut m = mcp.write();
                    match &to_save {
                        Ok(c) => {
                            m.refused = None;
                            m.saving = Some(for_save.clone());
                            ws.send(ask(SET, set_payload(c.clone())));
                        }
                        Err(why) => m.refused = Some((for_save.clone(), why.clone())),
                    }
                },
                on_back: move |_| {
                    let mut m = mcp.write();
                    m.texts.remove(&for_back);
                    m.refused = None;
                    m.tried = None;
                },
                button {
                    class: "answer", disabled: st.trying.is_some(),
                    onclick: move |_| {
                        let mut m = mcp.write();
                        match &to_try {
                            Ok(c) => {
                                m.refused = None;
                                m.tried = None;
                                m.trying = Some(for_try.clone());
                                ws.send(ask(TRY, try_payload(c.clone())));
                            }
                            Err(why) => m.refused = Some((for_try.clone(), why.clone())),
                        }
                    },
                    if trying { "Trying" } else { "Try it" }
                }
                if !is_new {
                    button {
                        class: "answer", disabled: busy,
                        onclick: move |_| {
                            if sure() {
                                let mut m = mcp.write();
                                m.saving = Some(for_gone.clone());
                                ws.send(ask(DELETE, QueryPayload::DeleteMcpServer { name: for_gone.clone() }));
                                on_gone.call(());
                            }
                            sure.toggle();
                        },
                        if sure() { "Yes, remove it" } else { "Remove it" }
                    }
                    if sure() {
                        button { class: "answer", onclick: move |_| sure.set(false), "Keep it" }
                    }
                }
            }
        }
    }
}

fn set_payload(c: McpServerConfigView) -> QueryPayload {
    QueryPayload::SetMcpServer { name: c.name, transport: c.transport, command: c.command, args: c.args, env: c.env, headers: c.headers, url: c.url, enabled: c.enabled }
}

fn try_payload(c: McpServerConfigView) -> QueryPayload {
    QueryPayload::TestMcpServerConnection { transport: c.transport, command: c.command, args: c.args, env: c.env, headers: c.headers, url: c.url }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> McpServerConfigView {
        McpServerConfigView {
            name: "files".into(),
            transport: "stdio".into(),
            command: Some("npx".into()),
            args: vec!["--name".into(), "my files".into()],
            env: vec![("KEY".into(), "a=b".into())],
            headers: vec![],
            url: None,
            enabled: true,
        }
    }

    fn status(connected: bool) -> McpServerStatusView {
        McpServerStatusView { name: "files".into(), transport: "stdio".into(), connected, tool_count: 2, error: None, stderr_tail: vec![] }
    }

    fn calls(all: u64, failed: u64, denied: u64) -> McpServerCallStats {
        let outcomes = [("failed".to_string(), failed), ("denied".to_string(), denied)].into_iter().collect();
        McpServerCallStats { server_name: "files".into(), calls: all, outcomes, total_duration_ms: 0 }
    }

    #[test]
    fn an_argument_keeps_its_spaces_and_line_breaks() {
        let c = config();
        let mut t = text_of(Some(&c));
        t.enabled = false;
        assert_eq!(read(&t, Some(&c), &[]).unwrap(), McpServerConfigView { enabled: false, ..c.clone() });
        t.args.push_str("\n--all");
        assert_eq!(read(&t, Some(&c), &[]).unwrap().args, ["--name", "my files", "--all"]);
        let odd = McpServerConfigView { args: vec!["one\ntwo".into(), String::new()], ..c };
        assert_eq!(read(&text_of(Some(&odd)), Some(&odd), &[]).unwrap(), odd);
    }

    #[test]
    fn what_is_wrong_is_said_instead_of_dropped() {
        let t = ServerText { name: "x".into(), command: "run".into(), ..text_of(None) };
        assert!(read(&t, None, &[]).is_ok());
        let why = |t: ServerText| read(&t, None, &["files".into()]).unwrap_err();
        assert_eq!(why(ServerText { name: " ".into(), ..t.clone() }), "Give it a name.");
        assert!(why(ServerText { name: "files".into(), ..t.clone() }).contains("already"));
        assert!(why(ServerText { env: "OK=1\nnothing".into(), ..t.clone() }).contains("\"nothing\""));
        assert!(why(ServerText { command: String::new(), ..t.clone() }).contains("program"));
        assert!(why(ServerText { transport: "http".into(), ..t }).contains("address"));
    }

    #[test]
    fn a_refused_save_keeps_the_text_and_an_accepted_one_ends_it() {
        let mut m = McpState { texts: [("files".to_string(), text_of(None))].into(), saving: Some("files".into()), ..Default::default() };
        m.failed(SET, "no".into());
        assert!(m.texts.contains_key("files") && m.saving.is_none() && m.refused.is_some());
        m.saving = Some("files".into());
        m.saved(vec![config()]);
        assert!(m.texts.is_empty() && m.restart_required && m.refused.is_none());
    }

    #[test]
    fn a_connected_server_whose_calls_fail_is_no_good() {
        assert_eq!(calls_words(None), ("None in the last day".into(), false));
        assert_eq!(calls_words(Some(&calls(5, 0, 0))), ("5 in the last day".into(), false));
        assert_eq!(calls_words(Some(&calls(10, 2, 0))), ("10 in the last day, 2 of them failed".into(), false));
        assert!(calls_words(Some(&calls(10, 3, 5))).1);
        let c = config();
        assert_eq!(state_words(Some(&c), Some(&status(true)), true).1, Tone::Failed);
        assert_eq!(state_words(Some(&c), Some(&status(true)), false).0, "Connected");
        assert_eq!(state_words(Some(&c), Some(&status(false)), false).0, "Failed");
        assert_eq!(state_words(Some(&c), None, false).0, "Starts at the next start");
        assert_eq!(state_words(None, Some(&status(true)), false).0, "Removed at the next start");
    }
}

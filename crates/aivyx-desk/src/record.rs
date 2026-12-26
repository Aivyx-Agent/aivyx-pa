//! An entry of the audit trail as a strip: what was done, to what, and how it
//! ended. The page has every field, so nothing on record is out of reach.

use aivyx_ipc::protocol::AuditEntrySummary;
use aivyx_line::Kind;
use serde_json::Value;

use crate::strips::{first_line, kind_of};

/// One entry, in the words of a strip.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub title: String,
    pub amount: String,
    pub status: String,
    pub failed: bool,
    /// It only accompanies another entry (a reply starting, tokens counted).
    pub minor: bool,
}

/// What an entry says. An event nobody named here shows its own name.
pub fn entry(e: &AuditEntrySummary) -> Entry {
    let f = Fields(fields(&e.event));
    let named = |word: &str| Kind::Member(word.to_string());
    let of = |kind, title: String, status: &str| Entry {
        kind,
        title,
        amount: String::new(),
        status: status.to_string(),
        failed: false,
        minor: false,
    };
    let minor = |e: Entry| Entry { minor: true, ..e };
    let failed = |e: Entry| Entry { failed: true, ..e };
    let tool = |name: &str| kind_of(name).unwrap_or_else(|| named("used"));
    match e.event_type.as_str() {
        "ToolCall" => {
            let scope = f.text("scope_used");
            let (base, what) = scope.split_once(':').unwrap_or((scope, ""));
            let title = if what.is_empty() || what == "*" { tool_words(base) } else { last_name(what) };
            let outcome = brief(f.get("outcome")).unwrap_or_default();
            let word = match outcome.as_str() {
                "Completed" => "done",
                "RequiresEscalation" => "asked first",
                "Denied" => "not allowed",
                "NotInRole" => "not in its role",
                "RateLimited" => "too often",
                _ => "",
            };
            let it = Entry { amount: took(f.get("duration")), ..of(tool(base), title, word) };
            if matches!(outcome.as_str(), "Completed" | "RequiresEscalation") { it } else { failed(it) }
        }
        "ScopeDenied" => failed(of(named("refused"), scope_words(f.text("scope_requested")), "not allowed")),
        "RateLimited" => failed(of(tool(f.text("tool")), tool_words(f.text("tool")), "too often")),
        "ApprovalRequested" => minor(of(Kind::Ask, asked(&f), "asked you")),
        "ApprovalResolved" => {
            let outcome = f.text("outcome");
            let it = of(Kind::Ask, tool_words(f.text("tool")), match outcome {
                "approved" => "signed",
                "denied" => "sent back",
                "parked" => "put aside for you",
                "timeout" | "timed_out" | "expired" => "no answer",
                other => other,
            });
            // A step put aside has an entry of its own, which says what it was.
            if outcome == "parked" { minor(it) } else { it }
        }
        "StepParked" => {
            of(tool(f.text("tool")), asked(&f), "put aside for you")
        },
        "StepParkFailed" => failed(of(tool(f.text("tool")), tool_words(f.text("tool")), "couldn't be put aside")),
        "ParkedStepResolved" => of(tool(f.text("tool")), tool_words(f.text("tool")), f.text("outcome")),
        "SecretUsed" => of(named("secret"), f.list("secrets"), "used"),
        "SecretRefused" => failed(of(named("secret"), f.either("secret", "tool"), "refused")),
        "SecretChanged" => of(named("secret"), f.text("name").into(), f.text("op")),
        "FieldNoteProposed" => of(named("note"), f.pair("target", "key"), "suggested"),
        "FieldNoteRead" => minor(of(named("note"), f.text("target").into(), "read")),
        "FieldNoteApproved" => of(named("note"), f.pair("target", "key"), "approved"),
        "FieldNoteRejected" => of(named("note"), f.pair("target", "key"), "turned down"),
        "FieldNoteChanged" => of(named("note"), f.pair("target", "key"), f.text("op")),
        "PlaybookRunStarted" => minor(of(Kind::Run, f.text("name").into(), "started")),
        "PlaybookStep" => of(Kind::Run, tool_words(f.text("tool")), f.text("check")),
        "PlaybookRunFinished" => minor(of(Kind::Run, "A playbook".into(), f.text("outcome"))),
        "PlaybookRun" => of(Kind::Run, f.text("name").into(), f.text("outcome")),
        "TurnStarted" => minor(of(Kind::Ask, "A reply".into(), "started")),
        "TurnEnded" => {
            let outcome = brief(f.get("outcome")).unwrap_or_default();
            let steps = f.number("tool_calls_made");
            let title = match steps {
                0 => "A reply".to_string(),
                1 => "A reply, with 1 step".to_string(),
                n => format!("A reply, with {n} steps"),
            };
            let it = Entry { amount: took(f.get("duration")), ..of(Kind::Ask, title, "") };
            match outcome.as_str() {
                "Completed" => Entry { status: "done".into(), ..it },
                "Cancelled" => Entry { status: "stopped".into(), ..it },
                "Escalated" => Entry { status: "waited for you".into(), ..it },
                "TimedOut" => failed(Entry { status: "took too long".into(), ..it }),
                "MaxStepsExceeded" => failed(Entry { status: "too many steps".into(), ..it }),
                "Looping" => failed(Entry { status: "went in circles".into(), ..it }),
                _ => failed(it),
            }
        }
        "LlmCost" => minor(Entry { amount: tokens(f.get("usage")), ..of(named("model"), f.text("model").into(), "used") }),
        "ModelRouted" => minor(of(named("model"), f.text("model").into(), "chosen")),
        "ConversationTainted" => of(named("model"), "Sensitive data, kept on trusted servers".into(), ""),
        "CloudEscalation" => of(named("model"), f.either("model", "trigger"), f.text("outcome")),
        "CloudConsentGranted" => of(named("model"), "A less trusted server, for one conversation".into(), "allowed"),
        "EscalationArmed" => minor(of(named("model"), "A less trusted server, if needed".into(), "ready")),
        "MemoryAccess" => {
            let what = f.text("query_or_key").to_string();
            match f.text("operation") {
                "Write" => of(Kind::Remember, what, "saved"),
                "Forget" => of(Kind::Delete, what, "forgotten"),
                _ => minor(of(Kind::Read, what, "looked up")),
            }
        }
        "SkillInvocation" => of(named("skill"), f.text("skill_name").into(), "used"),
        "SkillAutoProposal" => {
            let name = f.text("proposed_skill_name");
            let it = of(named("skill"), if name.is_empty() { "A skill".into() } else { name.into() }, "");
            match brief(f.get("outcome")).unwrap_or_default().as_str() {
                "AutoAccepted" => Entry { status: "learned".into(), ..it },
                "Staged" => Entry { status: "suggested".into(), ..it },
                _ => minor(Entry { status: "not suggested".into(), ..it }),
            }
        }
        "AutoNotifyDispatched" => {
            let it = of(Kind::Mail, format!("Notification to {}", f.text("target_name")), "sent");
            match brief(f.get("outcome")).unwrap_or_default().as_str() {
                "Delivered" => it,
                "Failed" => failed(Entry { status: "not sent".into(), ..it }),
                "SkippedEmptyResponse" => minor(Entry { status: "nothing to send".into(), ..it }),
                _ => Entry { status: "skipped".into(), ..it },
            }
        }
        "ProfileHintApplied" => of(named("profile"), f.text("field").replace('_', " "), "changed"),
        "RoleDraftImported" => of(named("role"), f.text("role_name").into(), "added"),
        "HeadlessRefusal" => failed(of(named("refused"), first_line(f.text("reason")), "nobody to ask")),
        "ConfigChanged" => {
            let (section, now) = (first_capital(f.text("section")), f.text("summary"));
            of(named("settings"), if matches!(now, "" | "updated") { section } else { format!("{section}: {now}") }, "changed")
        }
        "PersonaSeeded" => minor(of(named("persona"), "Starting character".into(), "set up")),
        // These are the operator's own, from the Studio; the assistant's are tool calls.
        "DocumentMutated" => match f.text("op") {
            "write" => of(Kind::Write, f.text("path").into(), "by you"),
            "delete" => of(Kind::Delete, f.text("path").into(), "by you"),
            "rename" => of(Kind::Move, f.text("path").replace(" -> ", " to "), "by you"),
            "mkdir" => of(named("folder"), f.text("path").into(), "made by you"),
            op => of(Kind::File, f.text("path").into(), op),
        },
        "ScheduleMutated" => of(Kind::Plan, "A routine".into(), f.text("op")),
        "TeamMissionChannelTriggered" => of(named("mission"), first_line(f.text("goal")), "started from a chat"),
        "TeamMissionChannelDenied" => failed(of(named("mission"), first_line(f.text("goal")), "refused")),
        "StoreUnlocked" => minor(of(named("store"), format!("Opened with {}", f.text("method")), "")),
        "FederationCrossing" => of(named("peer"), f.either("verb", "peer_id"), f.text("outcome")),
        "BoardChanged" => of(named("board"), f.text("object").into(), f.text("op")),
        other => of(named("other"), other.to_string(), ""),
    }
    .worded()
}

impl Entry {
    /// Words the daemon writes for programs, as words.
    fn worded(mut self) -> Self {
        self.status = self.status.replace('_', " ");
        if self.title.trim().is_empty() {
            self.title = "Not said".into();
        }
        self
    }
}

/// Every field of an entry, named and in order, then its place in the chain.
pub fn details(e: &AuditEntrySummary) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, value) in fields(&e.event).into_iter().flatten() {
        if key == "kind" || value.is_null() {
            continue;
        }
        out.push((key.replace('_', " "), whole(key, value)));
    }
    out.push(("entry".into(), format!("{} ({})", e.seq + 1, e.event_type)));
    out.push(("seal".into(), e.mac_hex.clone()));
    out
}

/// The event's own fields, under its tag or beside it.
fn fields(event: &Value) -> Option<&serde_json::Map<String, Value>> {
    let map = event.as_object()?;
    match map.values().next().and_then(Value::as_object) {
        Some(inner) if map.len() == 1 => Some(inner),
        _ => Some(map),
    }
}

struct Fields<'a>(Option<&'a serde_json::Map<String, Value>>);

impl<'a> Fields<'a> {
    fn get(&self, key: &str) -> &'a Value {
        self.0.and_then(|m| m.get(key)).unwrap_or(&Value::Null)
    }
    fn text(&self, key: &str) -> &'a str {
        self.get(key).as_str().unwrap_or_default()
    }
    fn number(&self, key: &str) -> u64 {
        self.get(key).as_u64().unwrap_or_default()
    }
    fn either(&self, key: &str, or: &str) -> String {
        let first = self.text(key);
        if first.is_empty() { self.text(or).into() } else { first.into() }
    }
    fn pair(&self, a: &str, b: &str) -> String {
        [self.text(a), self.text(b)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    }
    fn list(&self, key: &str) -> String {
        let items = self.get(key).as_array().map(Vec::as_slice).unwrap_or_default();
        items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
    }
}

/// `fs.read:/a/b.md` as `fs.read b.md`.
fn scope_words(scope: &str) -> String {
    match scope.split_once(':') {
        Some((base, what)) if !what.is_empty() => format!("{base} {}", last_name(what)),
        _ => scope.to_string(),
    }
}

/// A path's last name; anything else as it is.
fn last_name(what: &str) -> String {
    let name = what.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    if what.starts_with('/') && !name.is_empty() && !name.contains('*') { name.into() } else { what.into() }
}

/// `loop.note` as `Loop note`. The page has the name itself.
fn tool_words(name: &str) -> String {
    let words = name.split(['.', '_']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    first_capital(&words)
}

/// What an approval was asked for, without the tool's name in front.
fn asked(f: &Fields) -> String {
    let (name, summary) = (f.text("tool"), f.text("summary"));
    let what = summary.strip_prefix(name).unwrap_or(summary).trim();
    if what.is_empty() { tool_words(name) } else { what.into() }
}

fn first_capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// How long something took, if long enough to notice.
fn took(duration: &Value) -> String {
    brief(duration).filter(|t| t != "0.0 s").unwrap_or_default()
}

fn tokens(usage: &Value) -> String {
    let of = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or_default();
    format!("{} tokens", of("input_tokens") + of("output_tokens"))
}

/// A value in full, for the page.
fn whole(key: &str, value: &Value) -> String {
    match value {
        Value::Array(bytes) if key.ends_with("hash") && bytes.iter().all(|b| b.as_u64().is_some_and(|b| b < 256)) => {
            bytes.iter().filter_map(Value::as_u64).map(|b| format!("{b:02x}")).collect()
        }
        Value::Array(items) => items.iter().map(|v| whole("", v)).collect::<Vec<_>>().join("\n"),
        Value::Object(map) => match brief(value) {
            Some(short) if map.contains_key("secs") => short,
            _ => map.iter().map(|(k, v)| {
                let v = whole(k, v);
                if k == "kind" { v } else { format!("{}: {v}", k.replace('_', " ")) }
            }).collect::<Vec<_>>().join("\n"),
        },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A value in a few words, or nothing when it says nothing to a person.
pub fn brief(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Array(_) => None,
        Value::String(s) => (!s.is_empty()).then(|| s.clone()),
        Value::Number(n) => (n.as_f64() != Some(0.0)).then(|| n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Object(map) => {
            if let (Some(secs), Some(nanos)) = (map.get("secs"), map.get("nanos")) {
                let took = secs.as_f64()? + nanos.as_f64()? / 1e9;
                return Some(format!("{took:.1} s"));
            }
            if let Some(kind) = map.get("kind").and_then(Value::as_str) {
                return Some(kind.to_string());
            }
            if map.len() == 1 {
                return map.keys().next().cloned();
            }
            let fields = map.iter().filter_map(|(k, v)| Some(format!("{} {}", k.replace('_', " "), brief(v)?)));
            Some(fields.collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(kind: &str, mut event: Value) -> AuditEntrySummary {
        event["kind"] = kind.into();
        AuditEntrySummary { seq: 4, appended_at_unix_ms: 0, event_type: kind.into(), event, mac_hex: "ab12".into() }
    }

    fn strip(kind: &str, event: Value) -> (String, String, String, bool) {
        let e = entry(&of(kind, event));
        (e.kind.word().to_string(), e.title, e.status, e.failed)
    }

    #[test]
    fn a_step_says_what_it_touched_and_how_it_ended() {
        let call = |scope: &str, outcome: Value| {
            strip("ToolCall", json!({"scope_used": scope, "outcome": outcome, "duration": {"secs": 0, "nanos": 0}}))
        };
        let done = json!({"Completed": {"verified": "NotApplicable"}});
        let is = |k: &str, t: &str, s: &str, f: bool| (k.to_string(), t.to_string(), s.to_string(), f);
        assert_eq!(call("fs.metadata:/home/a/files/draft.md", done.clone()), is("check", "draft.md", "done", false));
        assert_eq!(call("fs.delete:/home/a/draft.md", json!("RequiresEscalation")), is("delete", "draft.md", "asked first", false));
        assert_eq!(call("loop.next", done), is("plan", "Loop next", "done", false));
        assert_eq!(call("web.fetch:*", json!("Failed")), is("fetch", "Web fetch", "", true));
    }

    #[test]
    fn a_reply_counts_its_steps_and_what_only_goes_with_it_is_minor() {
        let ended = json!({"outcome": "Completed", "tool_calls_made": 4, "duration": {"secs": 18, "nanos": 381506715}});
        let e = entry(&of("TurnEnded", ended));
        assert_eq!((e.title.as_str(), e.amount.as_str(), e.minor), ("A reply, with 4 steps", "18.4 s", false));
        assert!(entry(&of("TurnStarted", json!({}))).minor);
        let cost = entry(&of("LlmCost", json!({"model": "m", "usage": {"input_tokens": 1129, "output_tokens": 139}})));
        assert_eq!((cost.amount.as_str(), cost.minor), ("1268 tokens", true));
    }

    #[test]
    fn a_step_put_aside_shows_once_and_says_what_it_was() {
        let parked = json!({"tool": "fs.delete", "summary": "fs.delete draft-old.md"});
        assert_eq!(strip("StepParked", parked).1, "draft-old.md");
        assert!(entry(&of("ApprovalResolved", json!({"tool": "fs.delete", "outcome": "parked"}))).minor);
        assert!(!entry(&of("ApprovalResolved", json!({"tool": "fs.delete", "outcome": "denied"}))).minor);
    }

    #[test]
    fn what_the_operator_changed_says_so() {
        let file = |op: &str, path: &str| strip("DocumentMutated", json!({"op": op, "root": "fs", "path": path}));
        assert_eq!(file("rename", "a.md -> b.md").1, "a.md to b.md");
        assert_eq!(file("mkdir", "box").2, "made by you");
        let set = |now: &str| strip("ConfigChanged", json!({"section": "access", "summary": now})).1;
        assert_eq!((set("updated").as_str(), set("level = home").as_str()), ("Access", "Access: level = home"));
    }

    #[test]
    fn what_was_refused_or_failed_is_never_minor() {
        for (kind, event) in [
            ("ScopeDenied", json!({"scope_requested": "fs.write:/etc/passwd"})),
            ("SecretRefused", json!({"tool": "shell.run", "reason": "no"})),
            ("HeadlessRefusal", json!({"reason": "needs a person"})),
            ("TurnEnded", json!({"outcome": "Failed"})),
            ("AutoNotifyDispatched", json!({"target_name": "phone", "outcome": {"kind": "Failed", "error_message": "x"}})),
            ("TeamMissionChannelDenied", json!({"goal": "g", "reason": "r"})),
            ("StepParkFailed", json!({"tool": "fs.delete", "reason": "r"})),
        ] {
            let e = entry(&of(kind, event));
            assert!(e.failed && !e.minor, "{kind}");
        }
    }

    #[test]
    fn every_event_the_daemon_can_send_is_named() {
        let daemon = include_str!("../../aivyx-channel/src/daemon_server.rs");
        let names: Vec<&str> = daemon
            .split("aivyx_audit::AuditEvent::")
            .filter_map(|rest| rest.split_once(" { .. } => \"")?.1.split_once('"').map(|(name, _)| name))
            .filter(|name| name.starts_with(char::is_uppercase))
            .collect();
        assert!(names.len() > 40, "the daemon's list has moved: {names:?}");
        for name in names {
            assert_ne!(entry(&of(name, json!({}))).kind.word(), "other", "{name} has no words");
        }
    }

    #[test]
    fn an_event_nobody_named_still_shows_and_the_page_has_every_field() {
        let e = of("SomethingNew", json!({"why": "x", "input_hash": [1, 255], "usage": {"a_b": 0}, "none": null}));
        assert_eq!(entry(&e).title, "SomethingNew");
        let page = details(&e);
        let has = |k: &str, v: &str| page.contains(&(k.to_string(), v.to_string()));
        assert!(has("why", "x") && has("input hash", "01ff") && has("usage", "a b: 0"), "{page:?}");
        assert!(has("entry", "5 (SomethingNew)") && has("seal", "ab12"));
        assert_eq!(page.len(), 5);
    }
}

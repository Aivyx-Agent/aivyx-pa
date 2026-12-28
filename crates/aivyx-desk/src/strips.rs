//! What a tool call is called on its strip, and what its page shows.

use aivyx_line::{Kind, PageLine};
use serde_json::Value;

/// The verb for a tool, from its name. `None` for a tool nobody named here
/// (another program's, say); its strip then shows the tool's own name.
pub fn kind_of(tool: &str) -> Option<Kind> {
    let (area, verb) = tool.split_once('.').unwrap_or(("", tool));
    Some(match (area, verb) {
        ("memory" | "field_notes", "read") => Kind::Read,
        ("memory", "forget" | "gc") => Kind::Delete,
        ("memory" | "field_notes" | "reflection", _) => Kind::Remember,
        ("fs", "write" | "edit") => Kind::Write,
        ("fs", "metadata") => Kind::Check,
        ("fs" | "workspace", "read" | "list" | "search") => Kind::Read,
        ("workspace", "write" | "append") => Kind::Write,
        ("git", "commit") => Kind::Commit,
        ("git", _) => Kind::Read,
        ("shell", _) | ("playbook", "run") => Kind::Run,
        ("gmail" | "proton", "search" | "read" | "list") => Kind::Fetch,
        ("gmail" | "proton" | "signal" | "notify", _) | ("channel", "send") => Kind::Mail,
        ("web" | "net", "post") => Kind::Write,
        ("web" | "net", _) => Kind::Fetch,
        ("vision", _) => Kind::Write,
        ("app", "list" | "screenshot") => Kind::Read,
        ("app", _) => Kind::Run,
        ("remind" | "schedule" | "mission" | "team" | "task" | "loop" | "webhook", _) => Kind::Plan,
        ("board", _) => Kind::File,
        ("calc" | "convert" | "date" | "budget", _) => Kind::Check,
        ("health", _) => Kind::Check,
        ("federation", "search") => Kind::Fetch,
        ("federation", _) => Kind::Ask,
        ("kitchen", "order.send") => Kind::Mail,
        ("kitchen", "haccp.log") => Kind::File,
        ("skills", "teach") | ("role", _) => Kind::Remember,
        (_, v) if v.ends_with(".write") => Kind::Write,
        ("data", _) => Kind::Read,
        (_, "delete" | "remove" | "forget") => Kind::Delete,
        (_, "search" | "fetch" | "query") => Kind::Fetch,
        (_, "read" | "list" | "status" | "get" | "history" | "list_events" | "search_events") => Kind::Read,
        (_, "write" | "create" | "update") => Kind::Write,
        (_, v) if v.starts_with("create_") || v.starts_with("update_") => Kind::Write,
        (_, "move" | "rename") => Kind::Move,
        ("workspace", "note") => Kind::Write,
        ("skills", "invoke") | ("routing" | "ollama", "explain" | "show") => Kind::Read,
        ("ollama", "pull") => Kind::Fetch,
        ("n8n", "execute_workflow") => Kind::Run,
        // Its trigger can start it any time from then on.
        ("n8n", "activate_workflow" | "deactivate_workflow") => Kind::Write,
        ("notion", "archive_page") => Kind::Delete,
        ("drive", "upload_file") => Kind::Write,
        ("drive", "download_file") => Kind::Fetch,
        ("calendar", "upcoming") => Kind::Read,
        ("kitchen", v) => match v.rsplit('.').next() {
            Some("list" | "search" | "low_stock" | "value") => Kind::Read,
            _ => Kind::Write,
        },
        (_, v) if v.starts_with("delete_") => Kind::Delete,
        (_, v) if v.starts_with("append_") => Kind::Write,
        (_, v) if ["get_", "list_", "recent_"].iter().any(|p| v.starts_with(p)) => Kind::Read,
        _ => return None,
    })
}

/// Whether a call to `tool` sends something out or reaches the network, as
/// far as its name tells. The daemon decides what needs approval; this only
/// says so on the strip.
pub fn leaves_this_machine(tool: &str) -> bool {
    const SENDS: &[&str] = &[
        "gmail.", "proton.", "signal.", "calendar.", "contacts.", "drive.", "notion.", "n8n.",
        "web.", "net.", "notify.", "channel.", "federation.", "mcp.", "discord.", "slack.",
        "telegram.", "matrix.", "kitchen.order.send", "mcp__",
    ];
    SENDS.iter().any(|p| tool.starts_with(p))
}

/// Where a call would put code that runs later (a start-up file, a hook, a
/// service), if anywhere in its arguments.
pub fn runs_later(input: &Value) -> Option<String> {
    match input {
        Value::String(s) => aivyx_capability::persistence::persistence_target_in(s),
        Value::Array(items) => items.iter().find_map(runs_later),
        Value::Object(map) => map.values().find_map(runs_later),
        _ => None,
    }
}

/// The first line of `text`, with ` …` when there are more.
pub fn first_line(text: &str) -> String {
    let mut lines = text.trim().lines();
    let first = lines.next().unwrap_or_default().trim_end().to_string();
    if lines.next().is_some() { format!("{first} …") } else { first }
}

/// What a call touches, in one line.
pub fn title(tool: &str, input: &Value) -> String {
    let text = |k: &str| input.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    if tool == "fs.move"
        && let (Some(from), Some(to)) = (text("from"), text("to"))
    {
        return format!("{} → {}", first_line(from), first_line(to));
    }
    let to = aivyx_capability::display::recipients(input).join(", ");
    let about = ["subject", "title", "summary"].iter().find_map(|k| text(k));
    let what = match (to.is_empty(), about) {
        (false, Some(about)) => Some(format!("{about}, to {to}")),
        (false, None) => Some(format!("to {to}")),
        _ => ["command", "path", "url", "query", "pattern", "repo", "topic", "goal", "message", "name", "title"]
            .iter()
            .find_map(|k| text(k))
            .or_else(|| input.as_object()?.values().find_map(Value::as_str).filter(|s| !s.trim().is_empty()))
            .map(first_line),
    };
    match what {
        Some(what) if kind_of(tool).is_some() => what,
        Some(what) => format!("{tool}: {what}"),
        None => tool.to_string(),
    }
}

/// `text` with the characters the widgets let through but that still draw
/// nothing of their own (variation selectors) written out as well. For text
/// someone signs.
pub fn written_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{FE00}'..='\u{FE0F}' => out.push_str(&format!("<{:04X}>", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Every argument of a call: short ones first, so who it goes to never sits
/// behind a long body. A value of several lines is indented under its name,
/// so nothing in it can pass for another argument.
pub fn arguments(input: &Value) -> Vec<PageLine> {
    let flat = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Array(items) if items.iter().all(Value::is_string) => {
            items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    };
    let Some(map) = input.as_object() else {
        return match input {
            Value::Null => Vec::new(),
            other => vec![PageLine::Code(written_out(&flat(other)))],
        };
    };
    let mut rows: Vec<(&String, String)> =
        map.iter().filter(|(k, _)| *k != "confirmed").map(|(k, v)| (k, flat(v))).collect();
    rows.sort_by(|a, b| (a.1.chars().count(), a.0).cmp(&(b.1.chars().count(), b.0)));
    let mut out = Vec::new();
    for (key, value) in rows {
        let (key, value) = (written_out(key), written_out(&value));
        if value.contains('\n') {
            out.push(PageLine::Text(format!("{key}:")));
            out.extend(value.split('\n').map(|l| PageLine::Code(format!("  {}", l.trim_end_matches('\r')))));
        } else {
            out.push(PageLine::Text(format!("{key}: {value}")));
        }
    }
    out
}

/// What a call is about to do, for its page.
pub fn call_page(tool: &str, input: &Value) -> Vec<PageLine> {
    let part = |k: &str| input.get(k).and_then(Value::as_str);
    if let ("fs.edit", Some(old), Some(new)) = (tool, part("old_text"), part("new_text")) {
        let mut rest = input.clone();
        if let Some(map) = rest.as_object_mut() {
            map.retain(|k, _| k != "old_text" && k != "new_text");
        }
        let mut out = arguments(&rest);
        out.extend(old.lines().map(|l| PageLine::Removed(None, written_out(l))));
        out.extend(new.lines().map(|l| PageLine::Added(None, written_out(l))));
        return out;
    }
    let content = input.get("content").and_then(Value::as_str);
    let (true, Some(content)) = (tool == "fs.write", content) else {
        return arguments(input);
    };
    let mut rest = input.clone();
    if let Some(map) = rest.as_object_mut() {
        map.remove("content");
    }
    let mut out = arguments(&rest);
    out.extend((1..).zip(content.lines()).map(|(n, l)| PageLine::Added(Some(n), written_out(l))));
    out
}

/// Text the assistant wrote, with its headings and code kept apart.
pub fn prose(text: &str) -> Vec<PageLine> {
    let mut out = Vec::new();
    let mut code = false;
    for line in text.trim().lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        let heading = line.trim_start_matches('#');
        out.push(if code {
            PageLine::Code(line.to_string())
        } else if heading.len() < line.len() && heading.starts_with(' ') {
            PageLine::Heading(plain(heading.trim()))
        } else {
            PageLine::Text(plain(line))
        });
    }
    out
}

/// Without the marks for bold text, which a terminal can't draw mid-line.
fn plain(line: &str) -> String {
    line.replace("**", "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every tool the manual lists has a verb.
    #[test]
    fn every_documented_tool_has_a_kind() {
        let docs = include_str!("../../../docs/manual/reference/03-tools.md");
        let tools: Vec<&str> = docs
            .lines()
            .filter_map(|l| l.strip_prefix("| `")?.split('`').next())
            .filter(|t| t.contains('.') && !t.contains(['*', '/', ' ', ':', '<']))
            .collect();
        assert!(tools.len() > 40, "{}", tools.len());
        let none: Vec<_> = tools.iter().filter(|t| kind_of(t).is_none()).collect();
        assert!(none.is_empty(), "no kind for {none:?}");
    }

    #[test]
    fn a_delete_is_called_one_everywhere() {
        for tool in ["n8n.delete_workflow", "obsidian.delete_note", "drive.delete_file", "calendar.delete_event"] {
            assert_eq!(kind_of(tool), Some(Kind::Delete), "{tool}");
        }
    }

    #[test]
    fn a_title_says_what_a_call_touches() {
        assert_eq!(title("fs.delete", &json!({"path": "todo.md", "confirmed": true})), "todo.md");
        assert_eq!(
            title("gmail.send", &json!({"to": ["sam@x.org"], "subject": "Lunch", "body": "Hi"})),
            "Lunch, to sam@x.org"
        );
        assert_eq!(title("shell.exec", &json!({"command": "ls\nrm x"})), "ls …");
        // A tool from elsewhere says which one it is.
        assert_eq!(title("acme.zap", &json!({"name": "a"})), "acme.zap: a");
        assert_eq!(title("calc.eval", &json!({})), "calc.eval");
    }

    #[test]
    fn arguments_are_all_there_and_a_body_cant_pass_for_one() {
        let page = arguments(&json!({
            "body": "Hello\nto: someone@else",
            "to": "sam@x.org",
            "n": 3,
        }));
        let text = |l: &PageLine| match l {
            PageLine::Text(t) => format!("T {t}"),
            PageLine::Code(t) => format!("C {t}"),
            other => panic!("{other:?}"),
        };
        let page: Vec<String> = page.iter().map(text).collect();
        assert_eq!(page, ["T n: 3", "T to: sam@x.org", "T body:", "C   Hello", "C   to: someone@else"]);
    }

    #[test]
    fn a_write_shows_its_lines_and_hidden_marks_are_written_out() {
        assert_eq!(title("fs.move", &json!({"from": "a.md", "to": "old/a.md"})), "a.md → old/a.md");
        let edit = json!({"path": "a", "old_text": "x\ny", "new_text": "z\u{FE0F}", "all": true});
        assert_eq!(
            call_page("fs.edit", &edit),
            [
                PageLine::Text("path: a".into()),
                PageLine::Text("all: true".into()),
                PageLine::Removed(None, "x".into()),
                PageLine::Removed(None, "y".into()),
                PageLine::Added(None, "z<FE0F>".into()),
            ]
        );
        let page = call_page("fs.write", &json!({"path": "a", "content": "x\ny\u{FE0F}"}));
        assert_eq!(page, [
            PageLine::Text("path: a".into()),
            PageLine::Added(Some(1), "x".into()),
            PageLine::Added(Some(2), "y<FE0F>".into()),
        ]);
    }

    #[test]
    fn warnings_come_from_the_name_and_the_arguments() {
        assert!(leaves_this_machine("gmail.send") && leaves_this_machine("web.post"));
        assert!(!leaves_this_machine("fs.write") && !leaves_this_machine("shell.exec"));
        assert!(runs_later(&json!({"a": [{"path": "/home/me/.bashrc"}]})).is_some());
        assert!(runs_later(&json!({"path": "notes.md"})).is_none());
    }

    #[test]
    fn replies_keep_headings_and_code() {
        assert_eq!(prose("# Plan\n**Do** it\n```sh\nls **\n```"), [
            PageLine::Heading("Plan".into()),
            PageLine::Text("Do it".into()),
            PageLine::Code("ls **".into()),
        ]);
    }
}

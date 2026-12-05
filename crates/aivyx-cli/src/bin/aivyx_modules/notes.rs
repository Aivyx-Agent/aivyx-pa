//! `aivyx-pa notes` — the operator's field notes: approve or reject what the
//! model proposed, and set, remove, expire, import and export facts. Every
//! verb is IPC-backed (the daemon owns the store); the parsers and renderers
//! are pure so tests drive them without a daemon. Values are shown to the
//! operator but never written anywhere but the terminal.

use std::io::{BufRead, Write};
use std::path::Path;

use aivyx_capability::display::neutralise;
use aivyx_channel::daemon_client::{
    NotesImportPreview, daemon_is_running, notes_export, notes_import_preview, notes_list,
    notes_op,
};
use aivyx_channel::daemon_ipc::default_socket_path;
use aivyx_fieldnotes::{
    DAY_SECS, Notebook, Op, OpResult, Proposal, Source, Target, TargetKind, Visibility, now_secs,
    ymd,
};

pub const USAGE: &str = "usage:
  aivyx-pa notes list
  aivyx-pa notes show <target>
  aivyx-pa notes add <target> --kind <host|service|repo|api|device|other>
      [--description <text>] [--ttl-days <1-3650>]
  aivyx-pa notes set <target> <key> <value>
  aivyx-pa notes rm <target> [<key>] [--yes]
  aivyx-pa notes expiry <target> <key> (--days <N> | --never)
  aivyx-pa notes queue
  aivyx-pa notes approve <id> [--value <v>] [--force] [--yes]
      (--force or --yes: approve through a conflict, a fact changed since)
  aivyx-pa notes reject <id>
  aivyx-pa notes export [--target <t>]...      (TOML on stdout)
  aivyx-pa notes import <file> [--yes]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotesCommand {
    List,
    Show { target: String },
    Add {
        target: String,
        kind: TargetKind,
        description: Option<String>,
        ttl_days: Option<u32>,
    },
    Set { target: String, key: String, value: String },
    Rm { target: String, key: Option<String>, yes: bool },
    /// `days: None` is `--never`.
    Expiry { target: String, key: String, days: Option<u32> },
    Queue,
    Approve { id: u64, value: Option<String>, force: bool },
    Reject { id: u64 },
    Export { targets: Vec<String> },
    Import { file: String, yes: bool },
}

#[derive(Default)]
struct Parsed {
    positional: Vec<String>,
    kind: Option<String>,
    description: Option<String>,
    ttl_days: Option<String>,
    days: Option<String>,
    never: bool,
    yes: bool,
    force: bool,
    value: Option<String>,
    targets: Vec<String>,
}

fn split(args: &[String]) -> Result<Parsed, String> {
    let mut p = Parsed::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        match flag {
            "--yes" => p.yes = true,
            "--force" => p.force = true,
            "--never" => p.never = true,
            "--kind" | "--description" | "--ttl-days" | "--days" | "--value" | "--target" => {
                let v = it
                    .next()
                    .ok_or_else(|| format!("`{flag}` needs a value\n{USAGE}"))?
                    .clone();
                match flag {
                    "--kind" => p.kind = Some(v),
                    "--description" => p.description = Some(v),
                    "--ttl-days" => p.ttl_days = Some(v),
                    "--days" => p.days = Some(v),
                    "--value" => p.value = Some(v),
                    _ => p.targets.push(v),
                }
            }
            _ if a.starts_with("--") => {
                // Only the flag name: `--x=value` must not echo the value.
                let name = a.split('=').next().unwrap_or(a);
                return Err(format!("unrecognized option `{}`\n{USAGE}", neutralise(name)));
            }
            _ => p.positional.push(a.clone()),
        }
    }
    Ok(p)
}

fn number<T: std::str::FromStr>(flag: &str, v: &str) -> Result<T, String> {
    v.parse()
        .map_err(|_| format!("`{flag}` needs a whole number, got `{}`", neutralise(v)))
}

/// Parse the words after `notes`.
pub(crate) fn parse(args: &[String]) -> Result<NotesCommand, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(USAGE.to_string());
    };
    let p = split(rest)?;
    let usage = || USAGE.to_string();
    // Flags a verb doesn't take are an error, not silently ignored.
    let only = |allowed: &[&str]| -> Result<(), String> {
        let used = [
            ("--kind", p.kind.is_some()),
            ("--description", p.description.is_some()),
            ("--ttl-days", p.ttl_days.is_some()),
            ("--days", p.days.is_some()),
            ("--never", p.never),
            ("--yes", p.yes),
            ("--force", p.force),
            ("--value", p.value.is_some()),
            ("--target", !p.targets.is_empty()),
        ];
        for (f, on) in used {
            if on && !allowed.contains(&f) {
                return Err(format!("`{f}` doesn't apply to `notes {sub}`\n{USAGE}"));
            }
        }
        Ok(())
    };
    match (sub.as_str(), p.positional.as_slice()) {
        ("list", []) => {
            only(&[])?;
            Ok(NotesCommand::List)
        }
        ("queue", []) => {
            only(&[])?;
            Ok(NotesCommand::Queue)
        }
        ("show", [target]) => {
            only(&[])?;
            Ok(NotesCommand::Show { target: target.clone() })
        }
        ("add", [target]) => {
            only(&["--kind", "--description", "--ttl-days"])?;
            let kind = p
                .kind
                .as_deref()
                .ok_or_else(|| format!("--kind is required\n{USAGE}"))?;
            let kind = TargetKind::parse(kind).ok_or_else(|| {
                format!(
                    "unknown kind `{}`; use one of host, service, repo, api, device, other",
                    neutralise(kind)
                )
            })?;
            let ttl_days = p
                .ttl_days
                .as_deref()
                .map(|v| number::<u32>("--ttl-days", v))
                .transpose()?;
            // Checked here so the operator hears the range before the daemon
            // is asked (the crate refuses the same values with BadTtl).
            if aivyx_fieldnotes::validate::check_ttl_days(ttl_days).is_err() {
                return Err(format!(
                    "--ttl-days must be 1 to {} days",
                    aivyx_fieldnotes::MAX_TTL_DAYS
                ));
            }
            Ok(NotesCommand::Add {
                target: target.clone(),
                kind,
                description: p.description.clone(),
                ttl_days,
            })
        }
        ("set", [target, key, value]) => {
            only(&[])?;
            Ok(NotesCommand::Set {
                target: target.clone(),
                key: key.clone(),
                value: value.clone(),
            })
        }
        ("rm", [target]) => {
            only(&["--yes"])?;
            Ok(NotesCommand::Rm { target: target.clone(), key: None, yes: p.yes })
        }
        ("rm", [target, key]) => {
            only(&["--yes"])?;
            Ok(NotesCommand::Rm {
                target: target.clone(),
                key: Some(key.clone()),
                yes: p.yes,
            })
        }
        ("expiry", [target, key]) => {
            only(&["--days", "--never"])?;
            let days = match (&p.days, p.never) {
                (Some(_), true) => return Err(format!("use --days or --never, not both\n{USAGE}")),
                (Some(d), false) => Some(number::<u32>("--days", d)?),
                (None, true) => None,
                (None, false) => return Err(format!("--days <N> or --never is required\n{USAGE}")),
            };
            Ok(NotesCommand::Expiry { target: target.clone(), key: key.clone(), days })
        }
        ("approve", [id]) => {
            only(&["--value", "--force", "--yes"])?;
            Ok(NotesCommand::Approve {
                id: number::<u64>("<id>", id)?,
                value: p.value.clone(),
                // `--yes` answers the conflict prompt the same way `--force` does.
                force: p.force || p.yes,
            })
        }
        ("reject", [id]) => {
            only(&[])?;
            Ok(NotesCommand::Reject { id: number::<u64>("<id>", id)? })
        }
        ("export", []) => {
            only(&["--target"])?;
            Ok(NotesCommand::Export { targets: p.targets.clone() })
        }
        ("import", [file]) => {
            only(&["--yes"])?;
            Ok(NotesCommand::Import { file: file.clone(), yes: p.yes })
        }
        ("list" | "queue" | "show" | "add" | "set" | "rm" | "expiry" | "approve" | "reject"
        | "export" | "import", _) => Err(usage()),
        (other, _) => Err(format!(
            "unknown notes subcommand `{}`\n{USAGE}",
            neutralise(other)
        )),
    }
}

fn source_label(s: &Source) -> String {
    match s {
        Source::Operator => "operator".into(),
        Source::Agent { tool: Some(t), .. } => format!("agent, cited {}", neutralise(t)),
        Source::Agent { tool: None, .. } => "agent, uncited".into(),
        Source::Import { file } => format!("import {}", neutralise(file)),
    }
}

fn render_list(nb: &Notebook, now: u64) -> String {
    let mut out = String::new();
    if nb.targets.is_empty() {
        out.push_str("No targets.\n");
    }
    for (name, t) in &nb.targets {
        let stale = t.facts.values().filter(|f| f.is_stale(now)).count();
        out.push_str(&format!(
            "{}  {}  {} fact{}",
            neutralise(name),
            t.kind.as_str(),
            t.facts.len(),
            if t.facts.len() == 1 { "" } else { "s" },
        ));
        if stale > 0 {
            out.push_str(&format!("  {stale} stale"));
        }
        out.push('\n');
    }
    out.push_str(&format!("{} pending in the queue\n", nb.queue.len()));
    out
}

fn render_show(name: &str, t: &Target, now: u64) -> String {
    let mut out = format!("{} ({}", neutralise(name), t.kind.as_str());
    out.push_str(&format!(", default expiry {} days)\n", t.ttl_days()));
    if let Some(d) = &t.description {
        out.push_str(&format!("{}\n", neutralise(d)));
    }
    if t.facts.is_empty() {
        out.push_str("(no facts yet)\n");
    }
    for (key, f) in &t.facts {
        let expiry = match f.expires_at {
            None => "never expires".to_string(),
            Some(e) if f.is_stale(now) => format!("STALE since {}", ymd(e)),
            Some(e) => format!("expires {}", ymd(e)),
        };
        out.push_str(&format!(
            "{} = {}  [{}, checked {}, {expiry}]\n",
            neutralise(key),
            neutralise(&f.value),
            source_label(&f.source),
            ymd(f.checked_at),
        ));
    }
    out
}

fn render_proposal(p: &Proposal, nb: &Notebook) -> String {
    let mut out = format!(
        "#{}  {}.{} = {}\n",
        p.id,
        neutralise(&p.target),
        neutralise(&p.key),
        neutralise(&p.value)
    );
    match &p.citation {
        Some(c) => out.push_str(&format!("    cited: {}\n", neutralise(&c.tool))),
        None => out.push_str("    uncited\n"),
    }
    if !p.flags.is_empty() {
        out.push_str(&format!("    flags: {}\n", neutralise(&p.flags.join(", "))));
    }
    out.push_str(&format!("    reason: {}\n", neutralise(&p.reason)));
    if let Some(e) = &p.evidence {
        out.push_str(&format!("    evidence: {}\n", neutralise(e)));
    }
    if let Some(b) = &p.base {
        out.push_str(&format!("    current value (base): {}\n", neutralise(b)));
    }
    if !nb.targets.contains_key(&p.target) {
        let kind = p.kind.map_or("other", TargetKind::as_str);
        out.push_str(&format!("    new target (kind {kind})\n"));
    }
    out
}

fn render_queue(nb: &Notebook) -> String {
    if nb.queue.is_empty() {
        return "The queue is empty.\n".to_string();
    }
    nb.queue.iter().map(|p| render_proposal(p, nb)).collect()
}

fn render_diff(d: &NotesImportPreview) -> String {
    let mut out = String::new();
    for t in &d.new_targets {
        out.push_str(&format!(
            "new target {}  kind {}  description {}  expiry {}\n",
            neutralise(&t.name),
            t.kind.as_str(),
            t.description.as_deref().map_or_else(|| "-".into(), neutralise),
            t.default_ttl_days.map_or_else(
                || "default".to_string(),
                |n| format!("{} days", n.clamp(1, aivyx_fieldnotes::MAX_TTL_DAYS))
            ),
        ));
    }
    for (t, k, v) in &d.added {
        out.push_str(&format!(
            "+ {}.{} = {}\n",
            neutralise(t),
            neutralise(k),
            neutralise(v)
        ));
    }
    for (t, k, old, new) in &d.changed {
        out.push_str(&format!(
            "~ {}.{}: {} -> {}\n",
            neutralise(t),
            neutralise(k),
            neutralise(old),
            neutralise(new)
        ));
    }
    out.push_str(&format!(
        "{} added, {} changed, {} unchanged, {} new target{}\n",
        d.added.len(),
        d.changed.len(),
        d.unchanged,
        d.new_targets.len(),
        if d.new_targets.len() == 1 { "" } else { "s" },
    ));
    out
}

fn expiry_op(target: String, key: String, days: Option<u32>, now: u64) -> Op {
    Op::SetExpiry {
        target,
        key,
        expires_at: days.map(|d| now + u64::from(d) * DAY_SECS),
    }
}

/// The daemon's conflict error: `Some(Some(current))` for a changed fact,
/// `Some(None)` for a removed one, `None` when it is not a conflict.
fn conflict_current(err: &str) -> Option<Option<&str>> {
    if err.contains("changed: the fact no longer exists") {
        return Some(None);
    }
    err.split_once("changed: current value is ").map(|(_, c)| Some(c))
}

/// Whether to re-send an approve over a changed fact: `--force`/`--yes`
/// already did, so only the operator's answer is left to decide.
fn retry_with_force(forced: bool, answered_yes: bool) -> bool {
    !forced && answered_yes
}

/// Whether to apply an import: `--yes` never asks. A declined prompt is an
/// error (non-zero exit), as for a declined approve, so a script sees that
/// nothing was imported.
fn import_go_ahead(yes: bool, ask: impl FnOnce() -> bool) -> Result<(), String> {
    if yes || ask() {
        Ok(())
    } else {
        Err("imported nothing (declined; pass --yes to import without asking)".to_string())
    }
}

/// Ask on stderr, read the answer from stdin.
fn confirm(question: &str) -> bool {
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes")
}

async fn require_daemon_running(socket_path: &Path) -> Result<(), String> {
    if daemon_is_running(socket_path).await {
        return Ok(());
    }
    Err(format!(
        "aivyx-pa notes: no daemon running on socket {} — \
         start the daemon first with `aivyx-pa daemon run`",
        socket_path.display(),
    ))
}

/// The label an import is recorded under: the file's name, not its path.
fn file_label(file: &str) -> String {
    Path::new(file)
        .file_name()
        .map_or_else(|| "import".to_string(), |n| n.to_string_lossy().into_owned())
}

pub async fn run_notes(cmd: NotesCommand) -> Result<(), String> {
    let e = |err: aivyx_channel::daemon_server::DaemonError| neutralise(&err.to_string());
    let socket = default_socket_path()?;
    require_daemon_running(&socket).await?;
    let now = now_secs();
    match cmd {
        NotesCommand::List => {
            let nb = notes_list(&socket).await.map_err(e)?;
            print!("{}", render_list(&nb, now));
        }
        NotesCommand::Show { target } => {
            let nb = notes_list(&socket).await.map_err(e)?;
            let t = nb
                .targets
                .get(&target)
                .ok_or_else(|| format!("no target named {}", neutralise(&target)))?;
            print!("{}", render_show(&target, t, now));
        }
        NotesCommand::Add { target, kind, description, ttl_days } => {
            notes_op(
                &socket,
                Op::UpsertTarget {
                    name: target.clone(),
                    kind,
                    description,
                    default_ttl_days: ttl_days,
                },
            )
            .await
            .map_err(e)?;
            println!("Saved target {}", neutralise(&target));
        }
        NotesCommand::Set { target, key, value } => {
            notes_op(&socket, Op::SetFact { target: target.clone(), key: key.clone(), value })
                .await
                .map_err(e)?;
            println!("Saved {}.{}", neutralise(&target), neutralise(&key));
        }
        NotesCommand::Rm { target, key: Some(key), .. } => {
            notes_op(&socket, Op::RemoveFact { target: target.clone(), key: key.clone() })
                .await
                .map_err(e)?;
            println!("Removed {}.{}", neutralise(&target), neutralise(&key));
        }
        NotesCommand::Rm { target, key: None, yes } => {
            if !yes {
                let nb = notes_list(&socket).await.map_err(e)?;
                let n = nb.targets.get(&target).map_or(0, |t| t.facts.len());
                if !confirm(&format!(
                    "Remove target {} and its {n} fact{}?",
                    neutralise(&target),
                    if n == 1 { "" } else { "s" }
                )) {
                    // Non-zero, as a declined approve or import.
                    return Err(format!("left {} in place (declined)", neutralise(&target)));
                }
            }
            notes_op(&socket, Op::RemoveTarget { name: target.clone() })
                .await
                .map_err(e)?;
            println!("Removed target {}", neutralise(&target));
        }
        NotesCommand::Expiry { target, key, days } => {
            notes_op(&socket, expiry_op(target.clone(), key.clone(), days, now))
                .await
                .map_err(e)?;
            match days {
                Some(d) => println!(
                    "{}.{} now expires in {d} days",
                    neutralise(&target),
                    neutralise(&key)
                ),
                None => println!("{}.{} never expires", neutralise(&target), neutralise(&key)),
            }
        }
        NotesCommand::Queue => {
            let nb = notes_list(&socket).await.map_err(e)?;
            print!("{}", render_queue(&nb));
        }
        NotesCommand::Approve { id, value, force } => {
            let first =
                notes_op(&socket, Op::Approve { id, value: value.clone(), force }).await;
            let result = match first {
                Err(err) if !force && conflict_current(&err.to_string()).is_some() => {
                    let text = err.to_string();
                    let current = conflict_current(&text).flatten();
                    let nb = notes_list(&socket).await.map_err(e)?;
                    let proposed = value.clone().or_else(|| {
                        nb.queue.iter().find(|q| q.id == id).map(|q| q.value.clone())
                    });
                    match current {
                        Some(current) => println!(
                            "#{id} has changed since it was proposed.\n  proposal: {}\n  current:  {}",
                            neutralise(proposed.as_deref().unwrap_or("(unknown)")),
                            neutralise(current),
                        ),
                        None => println!(
                            "The fact was removed since #{id} was proposed.\n  proposal: {}",
                            neutralise(proposed.as_deref().unwrap_or("(unknown)")),
                        ),
                    }
                    if !retry_with_force(false, confirm("Approve anyway?")) {
                        // Non-zero, so a script sees nothing was approved.
                        return Err(format!(
                            "#{id} was left in the queue (it changed since it was proposed; \
                             approve with --force to accept it anyway)"
                        ));
                    }
                    notes_op(&socket, Op::Approve { id, value, force: true }).await.map_err(e)?
                }
                other => other.map_err(e)?,
            };
            match result {
                OpResult::Approved { target, key } => {
                    println!("Approved #{id}: {}.{}", neutralise(&target), neutralise(&key));
                }
                _ => println!("Approved #{id}"),
            }
        }
        NotesCommand::Reject { id } => {
            match notes_op(&socket, Op::Reject { id }).await.map_err(e)? {
                OpResult::Rejected { target, key } => {
                    println!("Rejected #{id}: {}.{}", neutralise(&target), neutralise(&key));
                }
                _ => println!("Rejected #{id}"),
            }
        }
        NotesCommand::Export { targets } => {
            if targets.is_empty() {
                print!("{}", notes_export(&socket).await.map_err(e)?);
            } else {
                let nb = notes_list(&socket).await.map_err(e)?;
                for t in &targets {
                    if !nb.targets.contains_key(t) {
                        return Err(format!("no target named {}", neutralise(t)));
                    }
                }
                print!("{}", aivyx_fieldnotes::export(&nb, &Visibility::Only(targets)));
            }
        }
        NotesCommand::Import { file, yes } => {
            let toml = std::fs::read_to_string(&file)
                .map_err(|err| format!("could not read {}: {err}", neutralise(&file)))?;
            let diff = notes_import_preview(&socket, toml.clone()).await.map_err(e)?;
            print!("{}", render_diff(&diff));
            if diff.added.is_empty() && diff.changed.is_empty() && diff.new_targets.is_empty() {
                println!("Nothing to import.");
                return Ok(());
            }
            import_go_ahead(yes, || confirm("Import these changes?"))?;
            notes_op(&socket, Op::Import { toml, file: file_label(&file) })
                .await
                .map_err(e)?;
            println!("Imported {}", neutralise(&file));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_fieldnotes::{Citation, Fact};
    use aivyx_ipc::protocol::NewTargetWire;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn every_verb_parses() {
        assert_eq!(parse(&s(&["list"])).unwrap(), NotesCommand::List);
        assert_eq!(parse(&s(&["queue"])).unwrap(), NotesCommand::Queue);
        assert_eq!(
            parse(&s(&["show", "web01"])).unwrap(),
            NotesCommand::Show { target: "web01".into() }
        );
        assert_eq!(
            parse(&s(&["add", "web01", "--kind", "host", "--description", "the box", "--ttl-days", "30"]))
                .unwrap(),
            NotesCommand::Add {
                target: "web01".into(),
                kind: TargetKind::Host,
                description: Some("the box".into()),
                ttl_days: Some(30),
            }
        );
        assert_eq!(
            parse(&s(&["set", "web01", "os", "debian 12"])).unwrap(),
            NotesCommand::Set { target: "web01".into(), key: "os".into(), value: "debian 12".into() }
        );
        assert_eq!(
            parse(&s(&["rm", "web01"])).unwrap(),
            NotesCommand::Rm { target: "web01".into(), key: None, yes: false }
        );
        assert_eq!(
            parse(&s(&["rm", "web01", "--yes"])).unwrap(),
            NotesCommand::Rm { target: "web01".into(), key: None, yes: true }
        );
        assert_eq!(
            parse(&s(&["rm", "web01", "os"])).unwrap(),
            NotesCommand::Rm { target: "web01".into(), key: Some("os".into()), yes: false }
        );
        assert_eq!(
            parse(&s(&["expiry", "web01", "os", "--days", "7"])).unwrap(),
            NotesCommand::Expiry { target: "web01".into(), key: "os".into(), days: Some(7) }
        );
        assert_eq!(
            parse(&s(&["expiry", "web01", "os", "--never"])).unwrap(),
            NotesCommand::Expiry { target: "web01".into(), key: "os".into(), days: None }
        );
        assert_eq!(
            parse(&s(&["approve", "3", "--value", "x"])).unwrap(),
            NotesCommand::Approve { id: 3, value: Some("x".into()), force: false }
        );
        assert_eq!(
            parse(&s(&["approve", "3"])).unwrap(),
            NotesCommand::Approve { id: 3, value: None, force: false }
        );
        assert_eq!(
            parse(&s(&["approve", "3", "--force"])).unwrap(),
            NotesCommand::Approve { id: 3, value: None, force: true }
        );
        assert_eq!(
            parse(&s(&["approve", "3", "--yes"])).unwrap(),
            NotesCommand::Approve { id: 3, value: None, force: true }
        );
        assert_eq!(parse(&s(&["reject", "3"])).unwrap(), NotesCommand::Reject { id: 3 });
        assert_eq!(
            parse(&s(&["export", "--target", "a", "--target", "b"])).unwrap(),
            NotesCommand::Export { targets: s(&["a", "b"]) }
        );
        assert_eq!(parse(&s(&["export"])).unwrap(), NotesCommand::Export { targets: vec![] });
        assert_eq!(
            parse(&s(&["import", "n.toml", "--yes"])).unwrap(),
            NotesCommand::Import { file: "n.toml".into(), yes: true }
        );
    }

    #[test]
    fn the_usage_says_yes_forces_through_a_conflict() {
        let line = USAGE.lines().find(|l| l.contains("--yes") && l.contains("conflict"));
        assert!(line.is_some(), "{USAGE}");
    }

    #[test]
    fn a_declined_import_is_an_error_and_yes_never_asks() {
        let err = import_go_ahead(false, || false).unwrap_err();
        assert!(err.contains("nothing"), "{err}");
        assert!(import_go_ahead(false, || true).is_ok());
        assert!(import_go_ahead(true, || panic!("--yes must not ask")).is_ok());
    }

    #[test]
    fn the_conflict_prompt_decision() {
        assert_eq!(conflict_current("changed: current value is alpine"), Some(Some("alpine")));
        assert_eq!(conflict_current("changed: the fact no longer exists"), Some(None));
        assert_eq!(conflict_current("no such proposal"), None);
        // A replaced proposal's old id is not a conflict: the error stands.
        assert_eq!(conflict_current("proposal 1 was replaced or already reviewed"), None);
        assert!(retry_with_force(false, true));
        assert!(!retry_with_force(false, false));
        assert!(!retry_with_force(true, true));
    }

    #[test]
    fn bad_input_is_refused() {
        assert!(parse(&s(&["reject", "1", "--force"])).is_err());
        assert!(parse(&[]).is_err());
        assert!(parse(&s(&["bogus"])).is_err());
        assert!(parse(&s(&["add", "web01"])).is_err()); // --kind is required
        assert!(parse(&s(&["add", "web01", "--kind", "toaster"])).is_err());
        assert!(parse(&s(&["add", "web01", "--kind", "host", "--ttl-days", "x"])).is_err());
        for bad in ["0", "3651"] {
            let err = parse(&s(&["add", "web01", "--kind", "host", "--ttl-days", bad])).unwrap_err();
            assert!(err.contains("1 to 3650"), "{bad}: {err}");
        }
        assert!(parse(&s(&["add", "web01", "--kind", "host", "--ttl-days", "3650"])).is_ok());
        assert!(parse(&s(&["expiry", "web01", "os"])).is_err());
        assert!(parse(&s(&["expiry", "web01", "os", "--days", "7", "--never"])).is_err());
        assert!(parse(&s(&["approve", "abc"])).is_err());
        assert!(parse(&s(&["set", "web01", "os"])).is_err());
        assert!(parse(&s(&["list", "extra"])).is_err());
        assert!(parse(&s(&["list", "--yes"])).is_err());
        assert!(parse(&s(&["reject", "1", "--value", "x"])).is_err());
        assert!(parse(&s(&["approve", "1", "--value"])).is_err());
        // An unknown option never echoes its value.
        let err = parse(&s(&["set", "t", "k", "v", "--pass=hunter2hunter2"])).unwrap_err();
        assert!(err.contains("`--pass`") && !err.contains("hunter2"), "{err}");
    }

    #[test]
    fn expiry_days_become_an_absolute_time_and_never_is_none() {
        assert_eq!(
            expiry_op("t".into(), "k".into(), Some(2), 1000),
            Op::SetExpiry { target: "t".into(), key: "k".into(), expires_at: Some(1000 + 2 * 86_400) }
        );
        assert_eq!(
            expiry_op("t".into(), "k".into(), None, 1000),
            Op::SetExpiry { target: "t".into(), key: "k".into(), expires_at: None }
        );
    }

    fn notebook() -> Notebook {
        let mut nb = Notebook::default();
        let mut t = Target { kind: TargetKind::Host, ..Default::default() };
        t.facts.insert(
            "os".into(),
            Fact {
                value: "debian 12".into(),
                source: Source::Agent { tool: Some("ssh.exec".into()), session: "s".into() },
                approved_at: 0,
                checked_at: 0,
                expires_at: Some(10),
            },
        );
        nb.targets.insert("web01".into(), t);
        nb.queue.push(Proposal {
            id: 4,
            target: "web01".into(),
            kind: None,
            key: "os".into(),
            value: "debian 13".into(),
            reason: "uname showed it".into(),
            evidence: Some("ssh.exec".into()),
            session: "s".into(),
            proposed_at: 0,
            citation: Some(Citation { tool: "ssh.exec".into(), at: 0, suspicious: false }),
            flags: vec!["override-phrase".into()],
            base: Some("debian 12".into()),
        });
        nb.queue.push(Proposal {
            id: 5,
            target: "db01".into(),
            kind: Some(TargetKind::Service),
            key: "port".into(),
            value: "5432".into(),
            reason: "guess".into(),
            evidence: None,
            session: "s".into(),
            proposed_at: 0,
            citation: None,
            flags: vec![],
            base: None,
        });
        nb
    }

    #[test]
    fn the_queue_shows_everything_the_operator_decides_on() {
        let out = render_queue(&notebook());
        assert!(out.contains("#4  web01.os = debian 13"), "{out}");
        assert!(out.contains("cited: ssh.exec"), "{out}");
        assert!(out.contains("flags: override-phrase"), "{out}");
        assert!(out.contains("reason: uname showed it"), "{out}");
        assert!(out.contains("evidence: ssh.exec"), "{out}");
        assert!(out.contains("current value (base): debian 12"), "{out}");
        assert!(out.contains("#5  db01.port = 5432") && out.contains("uncited"), "{out}");
        assert!(out.contains("new target (kind service)"), "{out}");
        assert_eq!(render_queue(&Notebook::default()), "The queue is empty.\n");
    }

    #[test]
    fn list_and_show_count_stale_facts() {
        let nb = notebook();
        let out = render_list(&nb, 100);
        assert!(out.contains("web01  host  1 fact  1 stale"), "{out}");
        assert!(out.contains("2 pending in the queue"), "{out}");
        let show = render_show("web01", &nb.targets["web01"], 100);
        assert!(show.contains("os = debian 12  [agent, cited ssh.exec"), "{show}");
        assert!(show.contains("STALE"), "{show}");
    }

    #[test]
    fn the_import_diff_lists_new_targets_with_their_settings() {
        let out = render_diff(&NotesImportPreview {
            added: vec![("t".into(), "k".into(), "v".into())],
            changed: vec![("t".into(), "j".into(), "a".into(), "b".into())],
            unchanged: 3,
            new_targets: vec![NewTargetWire {
                name: "t".into(),
                kind: TargetKind::Api,
                description: Some("payments".into()),
                default_ttl_days: Some(30),
            }],
        });
        assert!(out.contains("new target t  kind api  description payments  expiry 30 days"), "{out}");
        assert!(out.contains("+ t.k = v") && out.contains("~ t.j: a -> b"), "{out}");
        assert!(out.contains("1 added, 1 changed, 3 unchanged, 1 new target"), "{out}");
        // A TTL shows as it takes effect (clamped, like Target::ttl_days).
        let out = render_diff(&NotesImportPreview {
            added: vec![],
            changed: vec![],
            unchanged: 0,
            new_targets: vec![NewTargetWire {
                name: "t".into(),
                kind: TargetKind::Api,
                description: None,
                default_ttl_days: Some(9999),
            }],
        });
        assert!(out.contains("expiry 3650 days"), "{out}");
    }

    #[test]
    fn an_import_is_labelled_by_file_name_not_path() {
        assert_eq!(file_label("/home/me/notes.toml"), "notes.toml");
    }
}

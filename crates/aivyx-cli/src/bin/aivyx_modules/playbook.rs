//! `aivyx-pa playbook` — the operator's playbooks (A28): fixed, checked
//! sequences of tool calls in the instance's playbook directory. `list`,
//! `check` and `run` ask the daemon (it knows the tool registry and runs
//! every step through the normal per-call path); `show` reads the file. A
//! run you ask for here is its own approval: nothing is asked, and it is
//! audited as `PlaybookRun { by: "operator" }`. `freeze` asks the daemon
//! for a draft from a session's recorded tool calls (kept in memory, the
//! last 50 per session) and saves it here, never over an existing file.
//! The parser and renderers are pure so tests drive them without a daemon.

use std::collections::BTreeMap;
use std::path::Path;

use aivyx_capability::display::neutralise;
use aivyx_channel::daemon_client::{
    daemon_is_running, playbook_freeze, playbook_list, playbook_run,
};
use aivyx_channel::daemon_ipc::default_socket_path;
use aivyx_channel::playbooks::PlaybookLibrary;
use aivyx_ipc::protocol::{PlaybookEntryWire, PlaybookFreezeRange};

pub const USAGE: &str = "usage:
  aivyx-pa playbook list
  aivyx-pa playbook show <name>
  aivyx-pa playbook check <name>
  aivyx-pa playbook run <name> [<param>=<value>...]
  aivyx-pa playbook freeze --session <id> --out <name>
      (--last <n> | --from <i> --to <j>)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybookCommand {
    List,
    Show {
        name: String,
    },
    Check {
        name: String,
    },
    Run {
        name: String,
        params: BTreeMap<String, String>,
    },
    /// Draft playbook `out` from `range` of `session`'s recorded calls.
    Freeze {
        session: String,
        range: PlaybookFreezeRange,
        out: String,
    },
}

/// `freeze`'s flags: `--session`, `--out`, and `--last` or `--from`+`--to`.
fn parse_freeze(rest: &[String]) -> Result<PlaybookCommand, String> {
    let mut flags: BTreeMap<&str, &str> = BTreeMap::new();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let name = flag.split('=').next().unwrap_or(flag);
        if name != flag.as_str() {
            // `--x=value`: named without its value, which is never echoed.
            return Err(format!(
                "write `{} <value>`, not `{}=...`\n{USAGE}",
                neutralise(name),
                neutralise(name)
            ));
        }
        if !matches!(name, "--session" | "--last" | "--from" | "--to" | "--out") {
            // Only the flag name: `--x=value` must not echo the value.
            return Err(format!(
                "unrecognized option `{}`\n{USAGE}",
                neutralise(name)
            ));
        }
        let Some(value) = it.next() else {
            return Err(format!("{name} needs a value\n{USAGE}"));
        };
        if flags.insert(name, value.as_str()).is_some() {
            return Err(format!("{name} is given twice\n{USAGE}"));
        }
    }
    let number = |flag: &str| -> Result<Option<usize>, String> {
        flags
            .get(flag)
            .map(|v| {
                v.parse::<usize>()
                    .map_err(|_| format!("{flag} takes a number, not `{}`", neutralise(v)))
            })
            .transpose()
    };
    let (Some(session), Some(out)) = (flags.get("--session"), flags.get("--out")) else {
        return Err(format!("freeze needs --session and --out\n{USAGE}"));
    };
    let range = match (number("--last")?, number("--from")?, number("--to")?) {
        (Some(n), None, None) => PlaybookFreezeRange::Last { n },
        (None, Some(from), Some(to)) => PlaybookFreezeRange::Span { from, to },
        _ => {
            return Err(format!(
                "freeze takes either --last <n> or both --from <i> and --to <j>\n{USAGE}"
            ));
        }
    };
    Ok(PlaybookCommand::Freeze {
        session: session.to_string(),
        range,
        out: out.to_string(),
    })
}

/// Parse the words after `playbook`.
pub(crate) fn parse(args: &[String]) -> Result<PlaybookCommand, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(USAGE.to_string());
    };
    if sub == "freeze" {
        return parse_freeze(rest);
    }
    if let Some(flag) = rest.iter().find(|a| a.starts_with("--")) {
        // Only the flag name: `--x=value` must not echo the value.
        let name = flag.split('=').next().unwrap_or(flag);
        return Err(format!(
            "unrecognized option `{}`\n{USAGE}",
            neutralise(name)
        ));
    }
    match (sub.as_str(), rest) {
        ("list", []) => Ok(PlaybookCommand::List),
        ("show", [name]) => Ok(PlaybookCommand::Show { name: name.clone() }),
        ("check", [name]) => Ok(PlaybookCommand::Check { name: name.clone() }),
        ("run", [name, pairs @ ..]) => {
            let mut params = BTreeMap::new();
            for pair in pairs {
                let Some((k, v)) = pair.split_once('=').filter(|(k, _)| !k.is_empty()) else {
                    return Err(format!(
                        "`{}` is not a param: write <param>=<value>\n{USAGE}",
                        neutralise(pair)
                    ));
                };
                if params.insert(k.to_string(), v.to_string()).is_some() {
                    return Err(format!("param `{}` is given twice", neutralise(k)));
                }
            }
            Ok(PlaybookCommand::Run {
                name: name.clone(),
                params,
            })
        }
        ("list" | "show" | "check" | "run", _) => Err(USAGE.to_string()),
        (other, _) => Err(format!(
            "unknown playbook subcommand `{}`\n{USAGE}",
            neutralise(other)
        )),
    }
}

/// A file or report as lines, each neutralised (a control or disguising
/// character shown as its escape), so what prints is what the text says.
pub(crate) fn render_text(text: &str) -> String {
    let mut out: String = text
        .lines()
        .map(neutralise)
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

/// Save a frozen draft as playbook `name`, never over an existing file;
/// the message says where it went and what to do next.
fn save_frozen(library: &PlaybookLibrary, name: &str, toml: &str) -> Result<String, String> {
    let path = library.save_draft(name, toml)?;
    Ok(format!(
        "Draft saved to {}.\nEvery step's check is \"TODO\": replace each with a real check \
         (or \"none\"), turn fixed values into [[param]]s, then run \
         `aivyx-pa playbook check {}`.\n",
        neutralise(&path.display().to_string()),
        neutralise(name)
    ))
}

fn render_list(entries: &[PlaybookEntryWire]) -> String {
    if entries.is_empty() {
        return "No playbooks yet: write one as <name>.toml in your instance's \
                playbooks directory.\n"
            .to_string();
    }
    let mut out = String::new();
    for e in entries {
        out.push_str(&neutralise(&e.name));
        if e.unattended {
            out.push_str("  (unattended)");
        }
        if !e.description.is_empty() {
            out.push_str(&format!("  {}", neutralise(&e.description)));
        }
        out.push('\n');
        if !e.params.is_empty() {
            let names: Vec<String> = e.params.iter().map(|p| neutralise(&p.name)).collect();
            out.push_str(&format!("    params: {}\n", names.join(", ")));
        }
        for p in &e.problems {
            out.push_str(&format!("    problem: {}\n", neutralise(p)));
        }
    }
    out
}

/// `check`'s output: the problems that stop the run, then warnings, which
/// never do (`aivyx_core::playbook_warnings`).
fn render_check(
    name: &str,
    problems: &[String],
    warnings: &[String],
    tools_checked: bool,
) -> String {
    let mut out = if problems.is_empty() {
        format!("{} is ready to run.\n", neutralise(name))
    } else {
        let mut out = format!(
            "{} can't run ({} problem{}):\n",
            neutralise(name),
            problems.len(),
            if problems.len() == 1 { "" } else { "s" }
        );
        for p in problems {
            out.push_str(&format!("  - {}\n", neutralise(p)));
        }
        out
    };
    for w in warnings {
        out.push_str(&format!("  warning: {}\n", neutralise(w)));
    }
    if !tools_checked {
        out.push_str("(tool names not checked: no daemon is running)\n");
    }
    out
}

async fn require_daemon_running(socket_path: &Path) -> Result<(), String> {
    if daemon_is_running(socket_path).await {
        return Ok(());
    }
    Err(format!(
        "aivyx-pa playbook: no daemon running on socket {} — \
         start the daemon first with `aivyx-pa daemon run`",
        socket_path.display(),
    ))
}

pub async fn run_playbook(cmd: PlaybookCommand) -> Result<(), String> {
    let e = |err: aivyx_channel::daemon_server::DaemonError| neutralise(&err.to_string());
    let socket = default_socket_path()?;
    match cmd {
        PlaybookCommand::List => {
            require_daemon_running(&socket).await?;
            print!("{}", render_list(&playbook_list(&socket).await.map_err(e)?));
        }
        PlaybookCommand::Show { name } => {
            // The operator's own file, line by line, neutralised.
            print!("{}", render_text(&PlaybookLibrary::current().text(&name)?));
        }
        PlaybookCommand::Check { name } => {
            // Warnings come from the file itself; they never stop a run.
            let warnings = PlaybookLibrary::current()
                .load(&name)
                .map(|pb| aivyx_core::playbook_warnings(&pb))
                .unwrap_or_default();
            let (problems, tools_checked) = if daemon_is_running(&socket).await {
                let entries = playbook_list(&socket).await.map_err(e)?;
                let entry = entries
                    .into_iter()
                    .find(|x| x.name == name)
                    .ok_or_else(|| format!("no playbook named {}", neutralise(&name)))?;
                (entry.problems, true)
            } else {
                // The same check as the daemon's listing and the planner,
                // with every tool name counted as known.
                let library = PlaybookLibrary::current();
                let pb = library.load(&name)?;
                (library.check(&pb, &|_| true), false)
            };
            print!(
                "{}",
                render_check(&name, &problems, &warnings, tools_checked)
            );
            if !problems.is_empty() {
                return Err(format!("{} has problems", neutralise(&name)));
            }
        }
        PlaybookCommand::Run { name, params } => {
            require_daemon_running(&socket).await?;
            let (text, outcome) = playbook_run(&socket, name.clone(), params)
                .await
                .map_err(e)?;
            print!("{}", render_text(&text));
            if outcome != "succeeded" {
                // Non-zero, so a script sees the run didn't succeed.
                return Err(format!(
                    "playbook {} {}",
                    neutralise(&name),
                    neutralise(&outcome)
                ));
            }
        }
        PlaybookCommand::Freeze {
            session,
            range,
            out,
        } => {
            require_daemon_running(&socket).await?;
            let toml = playbook_freeze(&socket, session, range, out.clone())
                .await
                .map_err(e)?;
            print!("{}", save_frozen(&PlaybookLibrary::current(), &out, &toml)?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn every_verb_parses() {
        assert_eq!(parse(&s(&["list"])).unwrap(), PlaybookCommand::List);
        assert_eq!(
            parse(&s(&["show", "probe-nas"])).unwrap(),
            PlaybookCommand::Show {
                name: "probe-nas".into()
            }
        );
        assert_eq!(
            parse(&s(&["check", "probe-nas"])).unwrap(),
            PlaybookCommand::Check {
                name: "probe-nas".into()
            }
        );
        assert_eq!(
            parse(&s(&["run", "probe-nas"])).unwrap(),
            PlaybookCommand::Run {
                name: "probe-nas".into(),
                params: params(&[])
            }
        );
    }

    #[test]
    fn run_params_are_key_value_strings() {
        assert_eq!(
            parse(&s(&[
                "run",
                "probe-nas",
                "host=nas01",
                "note=a=b",
                "empty="
            ]))
            .unwrap(),
            PlaybookCommand::Run {
                name: "probe-nas".into(),
                params: params(&[("host", "nas01"), ("note", "a=b"), ("empty", "")]),
            }
        );
    }

    #[test]
    fn bad_params_are_errors_before_anything_runs() {
        for bad in [
            &["run", "p", "host"][..],
            &["run", "p", "=nas01"],
            &["run", "p", "host=a", "host=b"],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?}");
        }
        let err = parse(&s(&["run", "p", "host=a", "host=b"])).unwrap_err();
        assert!(err.contains("host"), "{err}");
    }

    #[test]
    fn wrong_shapes_are_errors() {
        for bad in [
            &[][..],
            &["list", "extra"],
            &["show"],
            &["show", "a", "b"],
            &["check"],
            &["run"],
            &["run", "--yes", "p"],
            &["frobnicate"],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?}");
        }
        // An unknown option is named, not echoed with its value.
        let err = parse(&s(&["run", "p", "--secret=hunter2"])).unwrap_err();
        assert!(
            err.contains("--secret") && !err.contains("hunter2"),
            "{err}"
        );
    }

    #[test]
    fn list_and_check_render_problems_and_params() {
        let entries = vec![
            PlaybookEntryWire {
                name: "probe".into(),
                description: "Probe the NAS".into(),
                unattended: true,
                params: vec![aivyx_ipc::protocol::PlaybookParamWire {
                    name: "host".into(),
                    pattern: None,
                }],
                problems: vec![],
            },
            PlaybookEntryWire {
                name: "draft".into(),
                description: String::new(),
                unattended: false,
                params: vec![],
                problems: vec!["step 1: check = \"TODO\"".into()],
            },
        ];
        let out = render_list(&entries);
        assert!(
            out.contains("probe  (unattended)  Probe the NAS\n    params: host\n"),
            "{out}"
        );
        assert!(out.contains("draft\n    problem: step 1"), "{out}");
        assert!(render_list(&[]).starts_with("No playbooks yet:"));
        assert_eq!(
            render_check("probe", &[], &[], true),
            "probe is ready to run.\n"
        );
        let out = render_check("draft", &entries[1].problems, &[], false);
        assert!(
            out.starts_with("draft can't run (1 problem):\n  - step 1"),
            "{out}"
        );
        assert!(out.contains("tool names not checked"), "{out}");
    }

    #[test]
    fn check_renders_warnings_without_blocking() {
        let warnings = vec!["step 3 (shell.exec) runs step 2's file".to_string()];
        let out = render_check("probe", &[], &warnings, true);
        assert!(out.starts_with("probe is ready to run.\n"), "{out}");
        assert!(out.contains("  warning: step 3 (shell.exec)"), "{out}");
        let out = render_check("probe", &["step 1: bad".into()], &warnings, true);
        assert!(
            out.contains("can't run (1 problem)") && out.contains("warning:"),
            "{out}"
        );
    }

    #[test]
    fn freeze_parses_last_or_from_to() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        assert_eq!(
            parse(&s(&["freeze", "--session", "s-1", "--last", "3", "--out", "probe-nas"])).unwrap(),
            PlaybookCommand::Freeze {
                session: "s-1".into(),
                range: PlaybookFreezeRange::Last { n: 3 },
                out: "probe-nas".into(),
            }
        );
        assert_eq!(
            parse(&s(&[
                "freeze", "--out", "p", "--from", "2", "--to", "4", "--session", "s-1"
            ]))
            .unwrap(),
            PlaybookCommand::Freeze {
                session: "s-1".into(),
                range: PlaybookFreezeRange::Span { from: 2, to: 4 },
                out: "p".into(),
            }
        );
        for bad in [
            &["freeze"][..],
            &["freeze", "--session", "s", "--out", "p"],
            &["freeze", "--session", "s", "--last", "2"],
            &["freeze", "--last", "2", "--out", "p"],
            &["freeze", "--session", "s", "--last", "2", "--from", "1", "--to", "2", "--out", "p"],
            &["freeze", "--session", "s", "--from", "1", "--out", "p"],
            &["freeze", "--session", "s", "--last", "x", "--out", "p"],
            &["freeze", "--session", "s", "--last", "2", "--out", "p", "--last", "3"],
            &["freeze", "--session", "s", "--last", "2", "--out", "p", "extra"],
            &["freeze", "--session", "s", "--last", "2", "--out"],
        ] {
            assert!(parse(&s(bad)).is_err(), "{bad:?}");
        }
        let err = parse(&s(&["freeze", "--session", "s", "--bogus=hunter2"])).unwrap_err();
        assert!(err.contains("--bogus") && !err.contains("hunter2"), "{err}");
    }

    #[test]
    fn a_frozen_draft_never_overwrites_a_playbook() {
        let tmp = tempfile::tempdir().unwrap();
        let library = PlaybookLibrary::open(
            &aivyx_instance::InstancePaths::with_home_or_default(tmp.path()),
        );
        let draft = "name = \"probe\"\n";
        let saved = save_frozen(&library, "probe", draft).unwrap();
        assert!(saved.contains("probe.toml"), "{saved}");
        assert!(saved.contains("TODO"), "the next step is named: {saved}");
        let err = save_frozen(&library, "probe", "name = \"probe\"\n# other\n").unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(library.text("probe").unwrap(), draft, "unchanged");
    }

    #[test]
    fn show_and_run_text_keep_lines_but_neutralise_each() {
        let text = "name = \"x\"\ndescription = \"a\u{202e}b\x1b[2J\"\n";
        let out = render_text(text);
        assert_eq!(out.lines().count(), 2, "{out}");
        assert!(!out.contains('\u{202e}') && !out.contains('\x1b'), "{out:?}");
        assert!(out.contains("\\u{202e}"), "{out}");
        assert!(out.ends_with('\n'));
    }
}

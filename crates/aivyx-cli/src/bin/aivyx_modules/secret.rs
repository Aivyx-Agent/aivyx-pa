//! `aivyx-pa secret` — the operator's secret handles. Values are read from a
//! hidden prompt (terminal) or the first line of stdin, never from an
//! argument, and are never printed. IPC-backed; the parsers and renderers are
//! pure so tests drive them without a daemon.

use std::io::{BufRead, IsTerminal};
use std::path::Path;

use aivyx_capability::display::neutralise;
use aivyx_channel::daemon_client::{
    daemon_is_running, secret_bind, secret_list, secret_remove, secret_set,
};
use aivyx_channel::daemon_ipc::default_socket_path;
use aivyx_ipc::protocol::{SecretBindingWire, SecretInfoWire};
use zeroize::Zeroize;

pub const USAGE: &str = "usage:
  aivyx-pa secret set <name> --tools <t>[,<t>...] [--host <h>]...
      [--url-prefix <u>]... [--path <p>]...
      (the value is read from a hidden prompt, or the first line of stdin)
  aivyx-pa secret list
  aivyx-pa secret bind <name> --tools <t>[,<t>...] [--host <h>]...
      [--url-prefix <u>]... [--path <p>]...
  aivyx-pa secret remove <name>
  aivyx-pa secret import --from-env-file <file> --tools <t>[,<t>...]
      [--host <h>]... [--url-prefix <u>]... [--path <p>]...";

#[derive(Debug, Clone, PartialEq)]
pub enum SecretCommand {
    Set { name: String, binding: SecretBindingWire },
    List,
    Bind { name: String, binding: SecretBindingWire },
    Remove { name: String },
    Import { file: String, binding: SecretBindingWire },
}

struct Parsed {
    positional: Vec<String>,
    from_env_file: Option<String>,
    binding: SecretBindingWire,
    has_tools: bool,
}

fn split(args: &[String]) -> Result<Parsed, String> {
    let mut p = Parsed {
        positional: vec![],
        from_env_file: None,
        binding: SecretBindingWire {
            tools: vec![],
            hosts: vec![],
            url_prefixes: vec![],
            paths: vec![],
        },
        has_tools: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        if !matches!(
            flag,
            "--tools" | "--host" | "--url-prefix" | "--path" | "--from-env-file"
        ) {
            if a.starts_with("--") {
                // Only the flag name: `--x=value` must not echo the value.
                let name = a.split('=').next().unwrap_or(a);
                return Err(format!("unrecognized option `{name}`\n{USAGE}"));
            }
            p.positional.push(a.clone());
            continue;
        }
        let v = it
            .next()
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| format!("`{a}` needs a value\n{USAGE}"))?;
        match flag {
            "--tools" => {
                p.has_tools = true;
                p.binding.tools.extend(
                    v.split(',')
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(String::from),
                );
            }
            "--host" => p.binding.hosts.push(v.clone()),
            "--url-prefix" => p.binding.url_prefixes.push(v.clone()),
            "--path" => p.binding.paths.push(v.clone()),
            _ => p.from_env_file = Some(v.clone()),
        }
    }
    Ok(p)
}

fn need_tools(p: &Parsed) -> Result<(), String> {
    if !p.has_tools || p.binding.tools.is_empty() {
        return Err(format!("--tools is required\n{USAGE}"));
    }
    Ok(())
}

/// Parse the words after `secret`.
pub(crate) fn parse(args: &[String]) -> Result<SecretCommand, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(USAGE.to_string());
    };
    let p = split(rest)?;
    let no_extra_flags = |p: &Parsed| p.from_env_file.is_none();
    match sub.as_str() {
        "set" | "bind" => {
            // Exactly one positional (the name): a second would be a value.
            let [name] = p.positional.as_slice() else {
                return Err(format!(
                    "expected exactly one <name>; a value is never an argument\n{USAGE}"
                ));
            };
            if !no_extra_flags(&p) {
                return Err(USAGE.to_string());
            }
            need_tools(&p)?;
            let name = name.clone();
            Ok(if sub == "set" {
                SecretCommand::Set { name, binding: p.binding }
            } else {
                SecretCommand::Bind { name, binding: p.binding }
            })
        }
        "list" => {
            if !p.positional.is_empty() || !no_extra_flags(&p) || p.has_tools {
                return Err(USAGE.to_string());
            }
            Ok(SecretCommand::List)
        }
        "remove" => match p.positional.as_slice() {
            [name] if no_extra_flags(&p) && !p.has_tools => {
                Ok(SecretCommand::Remove { name: name.clone() })
            }
            _ => Err(USAGE.to_string()),
        },
        "import" => {
            if !p.positional.is_empty() {
                return Err(USAGE.to_string());
            }
            let file = p
                .from_env_file
                .clone()
                .ok_or_else(|| format!("--from-env-file is required\n{USAGE}"))?;
            need_tools(&p)?;
            Ok(SecretCommand::Import { file, binding: p.binding })
        }
        other => Err(format!("unknown secret subcommand `{other}`\n{USAGE}")),
    }
}

/// `KEY=value` lines to `(key lowercased, value)`. A leading UTF-8 BOM, blank
/// and `#` lines are skipped; an optional `export ` prefix and one pair of
/// surrounding quotes are dropped; an unquoted value loses a trailing
/// ` # comment`. A repeated key is an error. Errors name the line number
/// only, never the value.
fn parse_env_file(text: &str) -> Result<Vec<(String, String)>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {n}: expected KEY=value"));
        };
        let name = key.trim().to_ascii_lowercase();
        if !aivyx_secrets::is_valid_name(&name) {
            return Err(format!(
                "line {n}: `{}` is not a valid secret name (a-z, 0-9, `.`, `_`, `-`; 1-64 chars)",
                neutralise(key.trim())
            ));
        }
        if out.iter().any(|(k, _)| *k == name) {
            return Err(format!("line {n}: `{name}` is set twice in this file"));
        }
        out.push((name, env_value(value.trim())));
    }
    Ok(out)
}

/// A value with its quotes removed (a quoted value keeps any `#`; a closing
/// quote may be followed by ` # comment`), or an unquoted one cut at ` #`.
fn env_value(value: &str) -> String {
    // A value wrapped in one pair of quotes is its body, whatever it holds
    // (`"a"b"` is `a"b`).
    for q in ['"', '\''] {
        if value.len() >= 2
            && let Some(inner) = value.strip_prefix(q).and_then(|v| v.strip_suffix(q))
        {
            return inner.to_string();
        }
    }
    for q in ['"', '\''] {
        if let Some(rest) = value.strip_prefix(q)
            && let Some(end) = rest.find(q)
        {
            let after = rest[end + 1..].trim();
            if after.is_empty() || after.starts_with('#') {
                return rest[..end].to_string();
            }
        }
    }
    match value.find(" #").or_else(|| value.find("\t#")) {
        Some(at) => value[..at].trim_end().to_string(),
        None => value.to_string(),
    }
}

fn render_list(secrets: &[SecretInfoWire]) -> String {
    if secrets.is_empty() {
        return "No secrets stored.\n".to_string();
    }
    let mut out = String::new();
    for s in secrets {
        let mut line = format!(
            "{}  tools {}",
            neutralise(&s.name),
            neutralise(&s.binding.tools.join(", "))
        );
        for (label, list) in [
            ("hosts", &s.binding.hosts),
            ("url-prefixes", &s.binding.url_prefixes),
            ("paths", &s.binding.paths),
        ] {
            if !list.is_empty() {
                line.push_str(&format!("  {label} {}", neutralise(&list.join(", "))));
            }
        }
        let used = s.last_used.map_or_else(|| "never".to_string(), when);
        line.push_str(&format!("  last used {used}\n"));
        out.push_str(&line);
    }
    out
}

fn when(at_ms: u64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(at_ms as i64)
        .single()
        .map_or_else(
            || "-".to_string(),
            |t| t.format("%Y-%m-%d %H:%M").to_string(),
        )
}

fn summary(binding: &SecretBindingWire) -> String {
    let mut s = format!("tools {}", binding.tools.join(", "));
    if !binding.hosts.is_empty() {
        s.push_str(&format!("; hosts {}", binding.hosts.join(", ")));
    }
    if !binding.url_prefixes.is_empty() {
        s.push_str(&format!("; url-prefixes {}", binding.url_prefixes.join(", ")));
    }
    if !binding.paths.is_empty() {
        s.push_str(&format!("; paths {}", binding.paths.join(", ")));
    }
    neutralise(&s)
}

fn check_name(name: &str) -> Result<(), String> {
    if aivyx_secrets::is_valid_name(name) {
        Ok(())
    } else {
        Err(format!(
            "`{}` is not a valid secret name (a-z, 0-9, `.`, `_`, `-`; 1-64 chars)",
            neutralise(name)
        ))
    }
}

/// The value: a hidden prompt on a terminal, else the first line of stdin
/// (only the trailing newline is trimmed).
fn read_value() -> Result<String, String> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return rpassword::prompt_password("Value: ")
            .map_err(|e| format!("could not read the value: {e}"));
    }
    let mut line = String::new();
    stdin
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("could not read the value: {e}"))?;
    while line.ends_with('\n') || line.ends_with('\r') {
        line.pop();
    }
    Ok(line)
}

async fn require_daemon_running(socket_path: &Path) -> Result<(), String> {
    if daemon_is_running(socket_path).await {
        return Ok(());
    }
    Err(format!(
        "aivyx-pa secret: no daemon running on socket {} — \
         start the daemon first with `aivyx-pa daemon run`",
        socket_path.display(),
    ))
}

pub async fn run_secret(cmd: SecretCommand) -> Result<(), String> {
    let e = |err: aivyx_channel::daemon_server::DaemonError| err.to_string();
    match &cmd {
        SecretCommand::Set { name, .. } | SecretCommand::Bind { name, .. } | SecretCommand::Remove { name } => {
            check_name(name)?;
        }
        _ => {}
    }
    let socket = default_socket_path()?;
    require_daemon_running(&socket).await?;
    match cmd {
        SecretCommand::Set { name, binding } => {
            let mut value = read_value()?;
            let sent = summary(&binding);
            let r = secret_set(&socket, name.clone(), value.clone(), binding).await;
            value.zeroize();
            r.map_err(e)?;
            println!("Saved secret {} ({sent})", neutralise(&name));
        }
        SecretCommand::List => {
            let secrets = secret_list(&socket).await.map_err(e)?;
            print!("{}", render_list(&secrets));
        }
        SecretCommand::Bind { name, binding } => {
            let sent = summary(&binding);
            secret_bind(&socket, name.clone(), binding).await.map_err(e)?;
            println!("Rebound secret {} ({sent})", neutralise(&name));
        }
        SecretCommand::Remove { name } => {
            secret_remove(&socket, name.clone()).await.map_err(e)?;
            println!("Removed secret {}", neutralise(&name));
        }
        SecretCommand::Import { file, binding } => {
            let text = std::fs::read_to_string(&file)
                .map_err(|err| format!("could not read {}: {err}", neutralise(&file)))?;
            let mut entries = parse_env_file(&text)?;
            drop(text);
            if entries.is_empty() {
                return Err(format!("{} has no KEY=value lines", neutralise(&file)));
            }
            let sent = summary(&binding);
            let mut failed = false;
            for (name, value) in &mut entries {
                let r = secret_set(&socket, name.clone(), value.clone(), binding.clone()).await;
                value.zeroize();
                match r {
                    Ok(()) => println!("Saved secret {} ({sent})", neutralise(name)),
                    Err(err) => {
                        failed = true;
                        eprintln!("Could not save {}: {err}", neutralise(name));
                    }
                }
            }
            if failed {
                return Err(format!("some secrets were not imported; {} left in place", neutralise(&file)));
            }
            offer_delete(&file);
        }
    }
    Ok(())
}

/// After a successful import, offer to delete the plaintext file (terminal
/// only; otherwise say it is left).
fn offer_delete(file: &str) {
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        println!("Left {} in place; delete it once you no longer need it.", neutralise(file));
        return;
    }
    eprint!("Delete {} now? [y/N] ", neutralise(file));
    let mut answer = String::new();
    if stdin.lock().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes") {
        match std::fs::remove_file(file) {
            Ok(()) => println!("Deleted {}", neutralise(file)),
            Err(err) => eprintln!("Could not delete {}: {err}", neutralise(file)),
        }
    } else {
        println!("Left {} in place.", neutralise(file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    fn wire(tools: &[&str], hosts: &[&str]) -> SecretBindingWire {
        SecretBindingWire {
            tools: s(tools),
            hosts: s(hosts),
            url_prefixes: vec![],
            paths: vec![],
        }
    }

    #[test]
    fn set_takes_flags_and_never_a_value_argument() {
        let c = parse(&s(&["set", "kvm", "--tools", "ssh.exec,kvm.*", "--host", "192.168.8.201"])).unwrap();
        assert_eq!(
            c,
            SecretCommand::Set {
                name: "kvm".into(),
                binding: wire(&["ssh.exec", "kvm.*"], &["192.168.8.201"])
            }
        );
        assert!(parse(&s(&["set", "kvm", "--tools", "x", "hunter2"])).is_err());
        assert!(parse(&s(&["set", "kvm"])).is_err()); // --tools is required
    }

    #[test]
    fn env_files_become_secrets() {
        let got = parse_env_file("# c\nCF_API_TOKEN=abc123456\n\nDB_PASS=\"quoted-pw\"\n").unwrap();
        assert_eq!(
            got,
            vec![
                ("cf_api_token".into(), "abc123456".into()),
                ("db_pass".into(), "quoted-pw".into())
            ]
        );
    }

    #[test]
    fn bad_env_lines_report_the_line_not_the_value() {
        let err = parse_env_file("OK=abcdef123\nBAD NAME=topsecretvalue\n").unwrap_err();
        assert!(err.contains("line 2"), "{err}");
        assert!(!err.contains("topsecretvalue"), "{err}");
        let err = parse_env_file("novalueline\n").unwrap_err();
        assert!(err.contains("line 1"));
    }

    #[test]
    fn other_subcommands_parse() {
        assert_eq!(parse(&s(&["list"])).unwrap(), SecretCommand::List);
        assert_eq!(
            parse(&s(&["remove", "kvm"])).unwrap(),
            SecretCommand::Remove { name: "kvm".into() }
        );
        assert!(parse(&s(&["remove", "kvm", "extra"])).is_err());
        assert_eq!(
            parse(&s(&["bind", "kvm", "--tools", "a", "--url-prefix", "https://x/", "--path", "/p"])).unwrap(),
            SecretCommand::Bind {
                name: "kvm".into(),
                binding: SecretBindingWire {
                    tools: s(&["a"]),
                    hosts: vec![],
                    url_prefixes: s(&["https://x/"]),
                    paths: s(&["/p"]),
                }
            }
        );
        assert_eq!(
            parse(&s(&["import", "--from-env-file", ".env", "--tools", "http.*"])).unwrap(),
            SecretCommand::Import { file: ".env".into(), binding: wire(&["http.*"], &[]) }
        );
        assert!(parse(&s(&["import", "--tools", "a"])).is_err());
        assert!(parse(&s(&["bogus"])).is_err());
    }

    #[test]
    fn list_shows_names_and_bindings_never_values() {
        let out = render_list(&[SecretInfoWire {
            name: "kvm".into(),
            binding: wire(&["ssh.exec"], &["h1"]),
            created_at: 1,
            last_used: None,
        }]);
        assert!(out.contains("kvm  tools ssh.exec  hosts h1  last used never"), "{out}");
    }

    #[test]
    fn unknown_option_never_echoes_a_value_and_a_flag_needs_a_value() {
        let err = parse(&s(&["set", "kvm", "--tools", "x", "--pass=hunter2hunter2"])).unwrap_err();
        assert!(err.contains("`--pass`") && !err.contains("hunter2"), "{err}");
        let err = parse(&s(&["set", "kvm", "--tools", "--host", "h"])).unwrap_err();
        assert!(err.contains("`--tools` needs a value"), "{err}");
    }

    #[test]
    fn env_files_handle_comments_bom_and_duplicates() {
        let got = parse_env_file(
            "\u{feff}A_KEY=abc123456 # note\nB_KEY=\"has # hash\" # real comment\nC_KEY='x#y#zzzz'\nD_KEY=pw#nospace\n",
        )
        .unwrap();
        assert_eq!(
            got,
            vec![
                ("a_key".into(), "abc123456".into()),
                ("b_key".into(), "has # hash".into()),
                ("c_key".into(), "x#y#zzzz".into()),
                ("d_key".into(), "pw#nospace".into()),
            ]
        );
        assert_eq!(
            parse_env_file("Q_KEY=\"a\"b\"\n").unwrap(),
            vec![("q_key".to_string(), "a\"b".to_string())]
        );
        let err = parse_env_file("A_KEY=abcdef123\nA_KEY=secondvalue\n").unwrap_err();
        assert!(err.contains("line 2") && !err.contains("secondvalue"), "{err}");
    }
}

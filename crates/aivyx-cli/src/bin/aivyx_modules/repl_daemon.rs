//! First-run coherence A1 — the interactive REPL starts the daemon when it
//! can, and says why when it can't.
//!
//! `aivyx-pa` on a terminal, with no daemon listening, used to chat
//! in-process and never start one, so the Studio, scheduled routines and
//! shared escalation silently didn't work. Now [`decide`] picks one of:
//!
//! - [`Decision::Connect`] — a daemon is already listening;
//! - [`Decision::SpawnThenConnect`] — none is, but the passphrase comes from
//!   a source a background daemon inherits (the environment, the TOML config
//!   or the OS keyring), so start one and connect;
//! - [`Decision::InProcess`] — otherwise, with the reason.
//!
//! The decision runs in `run()` *before* the master key is derived and the
//! store opened: a daemon (already running or about to be started) holds the
//! store lock, so the REPL must not have opened it first. Piped (non-TTY)
//! input and `--no-daemon` keep the old in-process path, byte for byte.

/// The shared half of the in-process notices: what running without the
/// daemon costs.
const WITHOUT_THE_DAEMON: &str = "Running without the daemon — the Studio, scheduled routines \
                                  and escalation to a less-trusted endpoint need it.";

/// Why the REPL runs in-process instead of over the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InProcessReason {
    /// stdin is not a terminal (piped / scripted input). Unchanged
    /// behaviour: in-process, no daemon started, no new notice.
    NotATerminal,
    /// `--no-daemon` — the operator asked for in-process explicitly.
    NoDaemonFlag,
    /// The passphrase can only come from an interactive prompt, which a
    /// background daemon can't show.
    PassphraseNeedsPrompt,
    /// `--provider`, `--mcp` or `--mcp-sse` was given: they configure
    /// this session only, and a daemon runs on its own config.
    SessionOverrides,
}

/// What the interactive REPL does about the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Connect,
    SpawnThenConnect,
    InProcess { reason: InProcessReason },
}

/// Decide how the REPL reaches the agent. Pure; the caller supplies the
/// facts. `passphrase_non_interactive` is whether `select_passphrase_source`
/// picked the environment, the TOML config or the OS keyring (anything but
/// the interactive prompt).
pub fn decide(
    is_tty: bool,
    no_daemon: bool,
    session_overrides: bool,
    daemon_running: bool,
    passphrase_non_interactive: bool,
) -> Decision {
    if no_daemon {
        return Decision::InProcess {
            reason: InProcessReason::NoDaemonFlag,
        };
    }
    if !is_tty {
        return Decision::InProcess {
            reason: InProcessReason::NotATerminal,
        };
    }
    if session_overrides {
        return Decision::InProcess {
            reason: InProcessReason::SessionOverrides,
        };
    }
    if daemon_running {
        return Decision::Connect;
    }
    if passphrase_non_interactive {
        return Decision::SpawnThenConnect;
    }
    Decision::InProcess {
        reason: InProcessReason::PassphraseNeedsPrompt,
    }
}

/// The one line printed after the REPL started the daemon itself.
pub fn started_line(log_path: &std::path::Path) -> String {
    format!(
        "Started the aivyx-pa daemon in the background (log: {}; stop it with \
         `aivyx-pa daemon stop`).",
        log_path.display()
    )
}

/// The in-process notice for a REPL that could have used the daemon but
/// can't: why, and what is unavailable. `None` for the reasons that keep
/// today's behaviour (piped input, `--no-daemon`).
pub fn in_process_notice(reason: &InProcessReason) -> Option<String> {
    match reason {
        InProcessReason::PassphraseNeedsPrompt => Some(format!(
            "{WITHOUT_THE_DAEMON} Store your passphrase with `aivyx-pa keyring set` \
             (it uses a file only you can read where there's no keyring) and aivyx-pa will \
             start it for you."
        )),
        InProcessReason::SessionOverrides => Some(
            "Running in-process: --provider, --mcp and --mcp-sse apply only to \
             this session, and a daemon runs on its own config."
                .to_string(),
        ),
        InProcessReason::NotATerminal | InProcessReason::NoDaemonFlag => None,
    }
}

/// The in-process notice when starting (or connecting to) the daemon
/// failed: it leads with the failure.
pub fn start_failed_notice(error: &str, log_path: &std::path::Path) -> String {
    // Name the log once: the error itself says "see <log>" when the log gave
    // no reason line.
    let path = log_path.display().to_string();
    let log = if error.contains(&path) {
        String::new()
    } else {
        format!("; log: {path}")
    };
    format!("The aivyx-pa daemon didn't start ({error}{log}). {WITHOUT_THE_DAEMON}")
}

/// The in-process startup warning when routing is enabled and
/// `[routing.endpoints]` names a shared endpoint: escalation needs the
/// daemon, so this session can't use it.
pub fn in_process_shared_warning(routing: Option<&aivyx_route::RoutingConfig>) -> Option<String> {
    // A shared endpoint under disabled routing is inert either way.
    let routing = routing.filter(|r| r.enabled)?;
    let cloud: Vec<&str> = routing
        .endpoints
        .iter()
        .filter(|(_, ep)| ep.effective_locality() == aivyx_route::Locality::Shared)
        .map(|(name, _)| name.as_str())
        .collect();
    if cloud.is_empty() {
        return None;
    }
    Some(format!(
        "aivyx-pa: [routing.endpoints] has an endpoint labelled `locality = \"shared\"` ({}), but escalation to it \
         needs the daemon — this in-process session won't use it.",
        cloud.join(", ")
    ))
}

/// Drive the REPL over an already-connected daemon session: the two-stage
/// ctrl-C handler (first cancels the in-flight turn, second exits) and the
/// daemon-backed read loop. `Err` is the session failing, for the caller to
/// report.
pub async fn run_connected(
    mut session: aivyx_channel::daemon_client::DaemonSession,
    socket_path: &std::path::Path,
    role: &str,
    prompt: &str,
    banner: String,
) -> Result<(), String> {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let cancel_handle = session.cancel_handle();
    let cancelled_once = Arc::new(AtomicBool::new(false));
    let flag_for_signal = Arc::clone(&cancelled_once);

    // Signal task (daemon mode): first ctrl-C sends CancelTurn; second
    // ctrl-C exits. The REPL loop resets `cancelled_once` to false before
    // each turn via `DaemonSessionConfig::cancel_flag`.
    tokio::spawn(async move {
        loop {
            if tokio::signal::ctrl_c().await.is_err() {
                crate::exit_signals::exit(130);
            }
            if flag_for_signal.load(Ordering::Relaxed) {
                eprintln!("\naivyx: interrupted, exiting.");
                crate::exit_signals::exit(130);
            }
            eprintln!("\naivyx: cancelling in-flight turn (ctrl-C again to exit).");
            cancel_handle.cancel().await;
            flag_for_signal.store(true, Ordering::Relaxed);
        }
    });

    // Chat approvals — a tool call that needs the operator's yes pauses and
    // asks here (read from the terminal: the chat loop owns stdin).
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let approver: aivyx_channel::daemon_client::Approver =
            Arc::new(|summary: &str, reason: &str, input: &serde_json::Value| {
                aivyx_channel::approval_prompt::ask_for(summary, reason, input).unwrap_or(false)
            });
        session
            .enable_approvals(approver)
            .await
            .map_err(|e| e.to_string())?;
    }

    let daemon_config = aivyx_channel::DaemonSessionConfig {
        socket_path: socket_path.to_path_buf(),
        role: Some(role.to_string()),
        prompt: prompt.to_string(),
        banner: Some(banner),
        cancel_flag: Some(cancelled_once),
        frontend_type: Some(aivyx_channel::daemon_ipc::FrontendType::Local),
    };
    let stdin = std::io::stdin();
    let reader = stdin.lock();
    aivyx_channel::run_daemon_session_connected(session, daemon_config, reader, std::io::stdout())
        .await
        .map(|_report| ())
}

/// What [`start_and_connect`] leaves the caller to do.
pub enum Reached {
    /// The REPL ran over the daemon to completion (EOF / exit).
    Done,
    /// Starting or connecting failed: run in-process with this notice.
    InProcess(String),
}

/// The banner-side facts for a daemon-backed REPL, all from the config (the
/// REPL has not opened the store: the daemon holds it).
pub struct BannerFacts {
    pub fs_root: std::path::PathBuf,
    pub studio_line: Option<String>,
}

/// The banner of a REPL connected to a daemon it didn't open the store for.
pub fn connected_banner(socket_path: &std::path::Path, role: &str, facts: &BannerFacts) -> String {
    let mut banner = format!(
        "aivyx-pa {} (daemon) — type a message, /help for commands, ctrl-C to cancel, ctrl-D to exit.\n\
         daemon: {}\n\
         fs sandbox: {}\n\
         memory: live (recall persists across restarts)\n\
         audit: persistent (held by the daemon)\n\
         active role: {}",
        env!("CARGO_PKG_VERSION"),
        socket_path.display(),
        facts.fs_root.display(),
        role,
    );
    if let Some(line) = &facts.studio_line {
        banner.push('\n');
        banner.push_str(line);
    }
    banner
}

/// [`Decision::Connect`] / [`Decision::SpawnThenConnect`]: start the daemon
/// when asked (printing [`started_line`]), connect, and run the REPL over
/// it. A failure to start or connect comes back as
/// [`Reached::InProcess`] with [`start_failed_notice`]; a session that
/// fails after connecting is an `Err` — the daemon holds the store, so an
/// in-process fallback couldn't open it.
///
/// `studio_line` runs after the daemon is up, since a daemon started here
/// creates the Studio token file on its way up.
pub async fn start_and_connect(
    socket_path: &std::path::Path,
    spawn: bool,
    role: &str,
    prompt: &str,
    fs_root: std::path::PathBuf,
    studio_line: impl FnOnce() -> Option<String>,
) -> Result<Reached, String> {
    use aivyx_channel::daemon_client::{
        daemon_log_path, spawn_daemon_and_wait, DaemonSession, AUTO_SPAWN_TIMEOUT,
    };
    let log_path = daemon_log_path(socket_path);
    if spawn {
        match spawn_daemon_and_wait(socket_path, AUTO_SPAWN_TIMEOUT).await {
            Ok(_) => {}
            // It holds the store, so this session couldn't open it.
            Err(e @ aivyx_channel::daemon_server::DaemonError::StillStarting { .. }) => {
                return Err(e.to_string());
            }
            Err(e) => {
                return Ok(Reached::InProcess(start_failed_notice(&e.to_string(), &log_path)));
            }
        }
        eprintln!("{}", started_line(&log_path));
    }
    let session = match DaemonSession::connect(
        socket_path,
        Some(role.to_string()),
        Some(aivyx_channel::daemon_ipc::FrontendType::Local),
    )
    .await
    {
        Ok(session) => session,
        // A18 — a locked daemon: running in-process would only fail on the
        // missing passphrase, so say how to open it.
        Err(aivyx_channel::daemon_server::DaemonError::Locked(message)) => return Err(message),
        Err(e) => return Ok(Reached::InProcess(start_failed_notice(&e.to_string(), &log_path))),
    };
    let facts = BannerFacts {
        fs_root,
        studio_line: studio_line(),
    };
    let banner = connected_banner(socket_path, role, &facts);
    run_connected(session, socket_path, role, prompt, banner)
        .await
        .map(|()| Reached::Done)
        .map_err(|e| format!("daemon session failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const NOTICE: &str = "Running without the daemon — the Studio, scheduled routines and \
                          escalation to a less-trusted endpoint need it. Store your passphrase with `aivyx-pa \
                          keyring set` (it uses a file only you can read where there's no \
                          keyring) and aivyx-pa will start it for you.";

    #[test]
    fn decide_covers_every_combination() {
        use Decision::*;
        use InProcessReason::*;
        // (is_tty, no_daemon, daemon_running, passphrase_non_interactive)
        for running in [false, true] {
            for non_interactive in [false, true] {
                // `--no-daemon` always wins, TTY or not.
                for tty in [false, true] {
                    assert_eq!(
                        decide(tty, true, false, running, non_interactive),
                        InProcess { reason: NoDaemonFlag },
                        "--no-daemon (tty={tty}, running={running}, ni={non_interactive})"
                    );
                }
                // Piped input keeps the old in-process path.
                assert_eq!(
                    decide(false, false, false, running, non_interactive),
                    InProcess { reason: NotATerminal },
                    "piped (running={running}, ni={non_interactive})"
                );
            }
            // A running daemon is connected to whatever the passphrase source.
        }
        assert_eq!(decide(true, false, false, true, false), Connect);
        assert_eq!(decide(true, false, false, true, true), Connect);
        // No daemon: start one only when it can get the passphrase itself.
        assert_eq!(decide(true, false, false, false, true), SpawnThenConnect);
        assert_eq!(
            decide(true, false, false, false, false),
            InProcess { reason: PassphraseNeedsPrompt }
        );
        // `--provider` / `--mcp` / `--mcp-sse` apply to this session
        // only: never started or connected past, whatever else holds.
        for running in [false, true] {
            for non_interactive in [false, true] {
                assert_eq!(
                    decide(true, false, true, running, non_interactive),
                    InProcess { reason: SessionOverrides },
                    "overrides (running={running}, ni={non_interactive})"
                );
            }
        }
    }

    #[test]
    fn started_line_is_the_specs_text() {
        assert_eq!(
            started_line(Path::new("/run/user/1000/aivyx-pa/daemon.log")),
            "Started the aivyx-pa daemon in the background (log: \
             /run/user/1000/aivyx-pa/daemon.log; stop it with `aivyx-pa daemon stop`)."
        );
    }

    #[test]
    fn in_process_notice_only_for_a_prompted_passphrase() {
        assert_eq!(
            in_process_notice(&InProcessReason::PassphraseNeedsPrompt).as_deref(),
            Some(NOTICE)
        );
        assert_eq!(in_process_notice(&InProcessReason::NotATerminal), None);
        assert_eq!(in_process_notice(&InProcessReason::NoDaemonFlag), None);
        let overrides = in_process_notice(&InProcessReason::SessionOverrides).unwrap();
        assert!(
            overrides.contains("--provider") && overrides.contains("only to this session"),
            "{overrides}"
        );
    }

    #[test]
    fn start_failed_notice_shows_the_reason_and_names_the_log_once() {
        let log = Path::new("/r/aivyx-pa/daemon.log");
        let reason = "the daemon exited during startup (exit status: 1): failed to bind \
                      daemon socket at /r/aivyx-pa/daemon.sock: path must be shorter";
        let n = start_failed_notice(reason, log);
        assert!(n.contains("path must be shorter"), "{n}");
        assert_eq!(n.matches("/r/aivyx-pa/daemon.log").count(), 1, "{n}");
        // No reason line in the log: the error already points at the file.
        let n = start_failed_notice(
            "the daemon exited during startup (exit status: 1) — see /r/aivyx-pa/daemon.log",
            log,
        );
        assert_eq!(n.matches("/r/aivyx-pa/daemon.log").count(), 1, "{n}");
    }

    #[test]
    fn start_failed_notice_leads_with_the_failure() {
        let n = start_failed_notice("socket not found", Path::new("/r/aivyx-pa/daemon.log"));
        assert!(
            n.starts_with("The aivyx-pa daemon didn't start (socket not found; log: \
                           /r/aivyx-pa/daemon.log)."),
            "{n}"
        );
        assert!(
            n.contains(
                "Running without the daemon — the Studio, scheduled routines and \
                 escalation to a less-trusted endpoint need it."
            ),
            "{n}"
        );
    }

    #[test]
    fn connected_banner_adds_the_studio_line_when_there_is_one() {
        let facts = BannerFacts {
            fs_root: "/home/me/sandbox".into(),
            studio_line: Some("Studio: http://127.0.0.1:7843/?token=t".to_string()),
        };
        let b = connected_banner(Path::new("/r/aivyx-pa/daemon.sock"), "default", &facts);
        assert!(b.contains("daemon: /r/aivyx-pa/daemon.sock"), "{b}");
        assert!(b.contains("fs sandbox: /home/me/sandbox"), "{b}");
        assert!(b.contains("active role: default"), "{b}");
        assert!(b.ends_with("\nStudio: http://127.0.0.1:7843/?token=t"), "{b}");
        let without = connected_banner(
            Path::new("/r/aivyx-pa/daemon.sock"),
            "default",
            &BannerFacts { studio_line: None, ..facts },
        );
        assert!(!without.contains("Studio"), "{without}");
    }

    /// `cloud` is an endpoint the operator marked `locality = "shared"` (2.0:
    /// the cloud kinds are gone).
    fn routing_with(kinds: &[(&str, &str)]) -> aivyx_route::RoutingConfig {
        let mut toml = String::from("enabled = true\n");
        for (name, kind) in kinds {
            match *kind {
                "cloud" => toml.push_str(&format!(
                    "[endpoints.{name}]\nkind = \"openai_compat\"\n\
                     base_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n"
                )),
                kind => toml.push_str(&format!("[endpoints.{name}]\nkind = \"{kind}\"\n")),
            }
        }
        toml::from_str(&toml).expect("routing snippet parses")
    }

    #[test]
    fn shared_warning_only_for_a_shared_endpoint() {
        assert_eq!(in_process_shared_warning(None), None);
        assert_eq!(in_process_shared_warning(Some(&routing_with(&[("box", "ollama")]))), None);
        let w = in_process_shared_warning(Some(&routing_with(&[
            ("box", "ollama"),
            ("claude", "cloud"),
        ])))
        .expect("a cloud-marked endpoint warns");
        assert!(w.contains("claude"), "names the endpoint: {w}");
        assert!(w.contains("needs the daemon"), "{w}");
        let mut off = routing_with(&[("claude", "cloud")]);
        off.enabled = false;
        assert_eq!(in_process_shared_warning(Some(&off)), None, "routing off: nothing to warn about");
    }

    #[test]
    fn shared_warning_for_a_local_kind_at_a_hosted_address() {
        let hosted: aivyx_route::RoutingConfig = toml::from_str(
            "enabled = true\n[endpoints.groq]\nkind = \"openai_compat\"\n\
             base_url = \"https://api.groq.com/openai/v1\"\n",
        )
        .expect("routing snippet parses");
        let w = in_process_shared_warning(Some(&hosted)).expect("a hosted endpoint is shared");
        assert!(w.contains("groq"), "{w}");
        let lan: aivyx_route::RoutingConfig = toml::from_str(
            "enabled = true\n[endpoints.box]\nkind = \"openai_compat\"\n\
             base_url = \"http://192.168.1.5:8000/v1\"\n",
        )
        .expect("routing snippet parses");
        assert_eq!(in_process_shared_warning(Some(&lan)), None);
    }
}

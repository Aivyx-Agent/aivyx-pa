//! Daemon-backed REPL session — Phase 18 Task 2.
//!
//! Provides [`run_daemon_session`], a drop-in REPL loop that
//! auto-spawns a daemon (if needed), connects via [`DaemonSession`],
//! reads lines from stdin, submits each as a turn, and renders
//! streamed events to a writer via [`StreamEventPayload::render_for_cli`].
//!
//! This is the daemon-mode counterpart of [`crate::run_session`]:
//! same UX (banner, prompt, ctrl-D to exit), but the turn loop runs
//! in the background daemon process rather than in-process.

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::daemon_client::{spawn_daemon_and_wait, DaemonSession, AUTO_SPAWN_TIMEOUT};
use crate::daemon_ipc::{concat_text_events, turn_outcome_correction, FrontendType, StreamEventPayload};
use crate::session::SessionReport;

/// Configuration for a daemon-backed REPL session.
pub struct DaemonSessionConfig {
    pub socket_path: std::path::PathBuf,
    pub role: Option<String>,
    pub prompt: String,
    pub banner: Option<String>,
    /// Shared flag for the signal handler's "already cancelled this turn"
    /// state. The REPL loop resets this to `false` before each
    /// `submit_input` so that the first ctrl-C of a new turn always
    /// sends `CancelTurn` instead of exiting.
    pub cancel_flag: Option<Arc<AtomicBool>>,
    /// Frontend type sent in `StartSession` so the daemon can construct
    /// the appropriate `ChannelContext` per connection.
    pub frontend_type: Option<FrontendType>,
}

/// Drive a daemon-backed CLI session to completion.
///
/// The loop mirrors [`crate::run_session`]: read a line, submit it
/// to the daemon, render streamed events, repeat until EOF. Returns
/// a [`SessionReport`] with the same shape as the in-process path.
///
/// If no daemon is listening at `config.socket_path`, attempts to
/// auto-spawn one via `spawn_daemon_and_wait`. Returns `Err` if both
/// the spawn and the connect fail.
pub async fn run_daemon_session<R, W>(
    config: DaemonSessionConfig,
    reader: R,
    writer: W,
) -> Result<SessionReport, String>
where
    R: BufRead,
    W: Write,
{
    let session = match DaemonSession::connect(&config.socket_path, config.role.clone(), config.frontend_type).await {
        Ok(s) => s,
        Err(_) => {
            spawn_daemon_and_wait(&config.socket_path, AUTO_SPAWN_TIMEOUT)
                .await
                .map_err(|e| e.to_string())?;
            DaemonSession::connect(&config.socket_path, config.role, config.frontend_type)
                .await
                .map_err(|e| e.to_string())?
        }
    };

    run_daemon_session_inner(session, config.socket_path, config.prompt, config.banner, config.cancel_flag, reader, writer).await
}

/// Run a daemon-backed REPL with an already-connected session.
pub async fn run_daemon_session_connected<R, W>(
    session: DaemonSession,
    config: DaemonSessionConfig,
    reader: R,
    writer: W,
) -> Result<SessionReport, String>
where
    R: BufRead,
    W: Write,
{
    run_daemon_session_inner(session, config.socket_path, config.prompt, config.banner, config.cancel_flag, reader, writer).await
}

async fn run_daemon_session_inner<R, W>(
    mut session: DaemonSession,
    socket_path: std::path::PathBuf,
    prompt: String,
    banner: Option<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
    mut reader: R,
    mut writer: W,
) -> Result<SessionReport, String>
where
    R: BufRead,
    W: Write,
{
    // Banner.
    if let Some(banner) = banner.as_deref() {
        writeln!(writer, "{banner}").map_err(|e| format!("banner write: {e}"))?;
        writer.flush().map_err(|e| format!("banner flush: {e}"))?;
    }

    // REPL loop.
    let mut turns_run: usize = 0;
    let mut last_outcome_str: Option<String> = None;
    let mut line = String::new();
    // Routing visibility B3 — the conversation's last-printed routed
    // model, so `routing → …` only prints on a real change (including
    // the first time). `None` until the first routed turn.
    let mut last_routed_model: Option<String> = None;
    // Whether the last turn's output ended mid-line (a reply rarely ends
    // with a newline), so the next prompt starts a line of its own.
    let mut mid_line = false;

    loop {
        // Prompt.
        if mid_line {
            writeln!(writer).map_err(|e| format!("prompt write: {e}"))?;
            mid_line = false;
        }
        if !prompt.is_empty() {
            write!(writer, "{}", prompt).map_err(|e| format!("prompt write: {e}"))?;
            writer.flush().map_err(|e| format!("prompt flush: {e}"))?;
        }

        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break, // EOF
            Ok(_) => {}
            Err(e) => return Err(format!("read error: {e}")),
        }

        let input = line.trim();
        if input.is_empty() {
            continue;
        }

        // The REPL's own commands never reach the daemon or the model.
        match crate::repl_commands::parse(input) {
            Some(crate::repl_commands::ReplCommand::Quit) => break,
            Some(crate::repl_commands::ReplCommand::Help) => {
                let state = crate::studio_token::read_status(&socket_path);
                let studio = crate::repl_commands::studio_help_line(Some(&state));
                writeln!(writer, "{}", crate::repl_commands::help_text(&studio))
                    .map_err(|e| format!("help write: {e}"))?;
                writer.flush().map_err(|e| format!("help flush: {e}"))?;
                continue;
            }
            Some(crate::repl_commands::ReplCommand::Unknown(word)) => {
                writeln!(writer, "{}", crate::repl_commands::unknown_reply(&word))
                    .map_err(|e| format!("reply write: {e}"))?;
                writer.flush().map_err(|e| format!("reply flush: {e}"))?;
                continue;
            }
            None => {}
        }

        if let Some(ref flag) = cancel_flag {
            flag.store(false, Ordering::Relaxed);
        }

        let (text, attachments) = match crate::image_command::read(input) {
            Some(Ok(picture)) => {
                let (text, attachment) = picture.for_the_daemon();
                (text, vec![attachment])
            }
            Some(Err(e)) => {
                writeln!(writer, "error: {e}").map_err(|e| format!("reply write: {e}"))?;
                writer.flush().map_err(|e| format!("reply flush: {e}"))?;
                continue;
            }
            None => (input.to_string(), Vec::new()),
        };
        let (events, outcome) = session.submit_input_with_attachments(text, attachments)
            .await
            .map_err(|e| e.to_string())?;

        let mut shown = String::new();
        for event in &events {
            let rendered = event.render_for_cli();
            write!(writer, "{rendered}").map_err(|e| format!("render write: {e}"))?;
            shown.push_str(&rendered);
        }
        writer.flush().map_err(|e| format!("render flush: {e}"))?;
        mid_line = !shown.is_empty() && !shown.ends_with('\n');

        // Routing visibility B3 — `render_for_cli` renders nothing for
        // `ModelRouted` (a plain renderer must never gain a routing
        // line — see its own doc comment); the REPL prints its own
        // "on change" line here instead.
        if let Some((new_model, routing_line)) =
            crate::daemon_ipc::routing_change_line(&events, last_routed_model.as_deref())
        {
            let routing_line = crate::daemon_ipc::at_line_start(&shown, &routing_line);
            write!(writer, "{routing_line}").map_err(|e| format!("routing-line write: {e}"))?;
            writer.flush().map_err(|e| format!("routing-line flush: {e}"))?;
            mid_line = !routing_line.ends_with('\n');
            last_routed_model = Some(new_model);
        }

        // Turn-outcome-correction follow-up (POLISH_WAVES.md
        // sub-project 4) — show the turn's own authoritative outcome
        // when it diverges from what the streamed events alone
        // rendered (a reply floor, a Candor/identifier-fidelity
        // annotation, or a non-completed outcome's reason). `outcome`
        // was already captured here (used below for the session
        // report) but never written to the terminal.
        let displayed = concat_text_events(&events);
        if let Some(note) = turn_outcome_correction(&displayed, &outcome)
            .map(|note| timed_out_note(&outcome).unwrap_or(note))
        {
            if mid_line {
                writeln!(writer).map_err(|e| format!("outcome-correction write: {e}"))?;
            }
            writeln!(writer, "{note}").map_err(|e| format!("outcome-correction write: {e}"))?;
            mid_line = false;
            writer.flush().map_err(|e| format!("outcome-correction flush: {e}"))?;
        }

        for event in &events {
            if let StreamEventPayload::ApprovalGate {
                mission_id,
                gate_id,
                ..
            } = event
            {
                write!(writer, "  Approve? [y] allow  [n] deny (default): ")
                    .map_err(|e| format!("gate prompt write: {e}"))?;
                writer.flush().map_err(|e| format!("gate prompt flush: {e}"))?;
                let mut gate_line = String::new();
                match reader.read_line(&mut gate_line) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => return Err(format!("gate input read: {e}")),
                }
                let approved = matches!(
                    gate_line.trim().to_lowercase().as_str(),
                    "y" | "yes"
                );
                session
                    .resolve_gate(
                        mission_id.clone(),
                        gate_id.clone(),
                        approved,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let status = if approved { "approved" } else { "rejected" };
                writeln!(writer, "  Gate {status}.")
                    .map_err(|e| format!("gate status write: {e}"))?;
                writer.flush().map_err(|e| format!("gate status flush: {e}"))?;
                // The mission goes on: show what came of it.
                if let Some((events, outcome)) =
                    session.resumed_turn().await.map_err(|e| e.to_string())?
                {
                    let shown: String = events.iter().map(|e| e.render_for_cli()).collect();
                    let shown = crate::daemon_ipc::chat_reply(shown, &events, &outcome);
                    writeln!(writer, "{}", shown.trim_end())
                        .map_err(|e| format!("mission write: {e}"))?;
                    writer.flush().map_err(|e| format!("mission flush: {e}"))?;
                }
            }
        }

        turns_run += 1;
        last_outcome_str = Some(outcome);
    }

    let _ = session.disconnect().await;

    Ok(SessionReport {
        turns_run,
        last_outcome: last_outcome_str.map(|s| outcome_str_to_turn_outcome(&s)),
    })
}

/// Best-effort parse of the daemon's outcome string back into a
/// `TurnOutcome`. The daemon sends `format_outcome` strings like
/// "completed: Hello from daemon!". This is lossy — we recover the
/// variant and the message but not the metadata (duration, tool count).
fn outcome_str_to_turn_outcome(s: &str) -> aivyx_core::TurnOutcome {
    if let Some(msg) = s.strip_prefix("completed: ") {
        aivyx_core::TurnOutcome::Completed {
            final_message: msg.to_string(),
            tool_calls_made: 0,
            duration: Duration::ZERO,
        }
    } else if let Some(msg) = s.strip_prefix("failed: ") {
        aivyx_core::TurnOutcome::Failed(aivyx_core::AivyxError::Config(msg.to_string()))
    } else if s == "cancelled" {
        aivyx_core::TurnOutcome::Cancelled {
            tool_calls_made: 0,
        }
    } else if s == "timed out" || s.starts_with("timed out after ") {
        aivyx_core::TurnOutcome::TimedOut {
            tool_calls_made: 0,
            elapsed: Duration::ZERO,
        }
    } else if let Some(reason) = s.strip_prefix("escalated: ") {
        aivyx_core::TurnOutcome::Escalated {
            reason: reason.to_string(),
            pending_tool: aivyx_core::ToolId::new(),
            // RN.3 — reconstructed from the wire outcome string; the scope is
            // not transported in this legacy path.
            scope: None,
            tool_calls_made: 0,
        }
    } else {
        aivyx_core::TurnOutcome::Completed {
            final_message: s.to_string(),
            tool_calls_made: 0,
            duration: Duration::ZERO,
        }
    }
}

/// The REPL's sentence for a turn the daemon reports as `timed out after Ns`
/// (a bare `timed out` from an older daemon has no limit to name).
fn timed_out_note(outcome: &str) -> Option<String> {
    let secs = outcome
        .strip_prefix("timed out after ")?
        .strip_suffix('s')?
        .parse::<u64>()
        .ok()?;
    Some(crate::render::timeout_message(secs))
}

#[cfg(test)]
mod timeout_note_tests {
    use super::timed_out_note;

    #[test]
    fn only_the_daemons_timeout_outcome_becomes_the_sentence() {
        let note = timed_out_note("timed out after 120s").unwrap();
        assert!(note.contains("after 120 seconds") && note.contains("turn_timeout_secs"));
        assert_eq!(timed_out_note("timed out"), None);
        assert_eq!(timed_out_note("completed: timed out after 5s"), None);
    }
}

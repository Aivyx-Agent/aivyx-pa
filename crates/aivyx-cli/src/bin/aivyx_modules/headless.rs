//! `aivyx-pa --headless "<task>"` — one-shot unattended turn (Chapter H
//! follow-on (a)).
//!
//! Chapter H made the daemon's turn path *honor* an unattended posture:
//! a headless run refuses (records the reason on the audit chain) at any
//! approval gate rather than parking for an operator (H.2/H.5/H.6). The
//! per-run `headless: true` IPC field and the `submit_input_headless`
//! client primitive already existed — this module is the missing CLI
//! consumer that makes the whole chapter reachable from a terminal,
//! a cron line, or a batch script.
//!
//! It connects to a **running daemon** (no in-process fallback — headless
//! relies on the daemon's gate interception), submits one turn over IPC,
//! streams the output, and maps the turn's terminal outcome onto a
//! process exit code so an unattended caller can branch on it:
//!
//! - `0` — the turn **completed**.
//! - `3` — the turn was **refused at a gate** (the headless posture: an
//!   escalation the daemon would normally hand to a human), or it
//!   **stopped to ask for shared consent** (routing's shared escalation in
//!   `ask` mode) — nothing ran, so a caller must not read it as success.
//! - `1` — any other non-completion (failed / timed out / step cap /
//!   cycle breaker / cancelled).

use std::path::Path;

use aivyx_channel::daemon_client::{DaemonSession, daemon_is_running};
use aivyx_channel::daemon_ipc::{
    FrontendType, StreamEventPayload, concat_text_events, default_socket_path,
    turn_outcome_correction,
};

/// Shown after a one-shot run stops for shared consent: the stop's own text
/// says to send /allow-shared and resend, which a one-shot run (a fresh
/// conversation each time) can't do.
const ONE_SHOT_CONSENT_HINT: &str = "aivyx-pa --headless: a one-shot run can't give consent for a less-trusted endpoint \
     (each run is a new conversation). Allow it in `aivyx-pa` chat or the Studio, or pipe both \
     lines into one conversation: printf '/allow-shared\\n<task>\\n' | aivyx-pa --headless";

/// The stderr line naming the conversation's session id, printed once
/// after connecting: `aivyx-pa playbook freeze --session <id>` needs it,
/// and no other terminal surface shows it.
fn session_line(session_id: &str) -> String {
    format!("aivyx-pa --headless: session {session_id}")
}

/// The process exit code for one headless turn: a shared-consent stop is
/// the refusal code (3) even though its outcome reads `completed:`;
/// otherwise [`headless_exit_code`].
fn turn_exit_code(outcome: &str, events: &[StreamEventPayload]) -> i32 {
    if events
        .iter()
        .any(|e| matches!(e, StreamEventPayload::SharedConsentRequested { .. }))
    {
        3
    } else {
        headless_exit_code(outcome)
    }
}

/// What stdout gets after a completed turn's streamed text: the part of
/// the turn's outcome the stream didn't show — a turn note such as the
/// truncation note or a Candor note, or the whole reply when nothing
/// streamed — computed exactly as the daemon REPL does
/// ([`turn_outcome_correction`]), on a line of its own. Only for a
/// completed turn that is not a shared-consent stop: any other outcome (and
/// the consent request) is already printed to stderr, and stdout stays the
/// agent's answer. Empty when there is nothing to add.
fn stdout_tail(events: &[StreamEventPayload], outcome: &str) -> String {
    if !outcome.starts_with("completed: ") || turn_exit_code(outcome, events) != 0 {
        return String::new();
    }
    let shown: String = events.iter().map(StreamEventPayload::render_for_cli).collect();
    let Some(note) = turn_outcome_correction(&concat_text_events(events), outcome) else {
        return String::new();
    };
    let lead = if !shown.is_empty() && !shown.ends_with('\n') { "\n" } else { "" };
    format!("{lead}{note}\n")
}

/// Entry point for `aivyx-pa --headless "<task>"`.
///
/// Returns `Err` for setup failures (no daemon, transport error) so the
/// caller renders them like any other CLI error (exit 1). A turn that
/// *ran* but did not complete (refused/failed/…) is **not** an `Err` — it
/// exits the process directly with the [`headless_exit_code`] mapping so
/// the distinct "refused" code (3) survives, which a `Result<(), String>`
/// (always exit 1) could not express.
pub async fn run_headless(task: &str) -> Result<(), String> {
    let socket_path = default_socket_path()?;
    require_daemon_running(&socket_path).await?;

    let mut session = DaemonSession::connect(&socket_path, None, Some(FrontendType::Local))
        .await
        .map_err(|e| {
            format!(
                "aivyx-pa --headless: failed to connect to the daemon on {} — {e}",
                socket_path.display(),
            )
        })?;
    eprintln!("{}", session_line(&session.session_id));

    let (events, outcome) = session
        .submit_input_headless(task.to_string())
        .await
        .map_err(|e| format!("aivyx-pa --headless: turn failed — {e}"))?;
    let _ = session.disconnect().await;

    // Stream the turn's output exactly as the interactive daemon REPL
    // would render it (reusing the shared `render_for_cli`).
    for event in &events {
        print!("{}", event.render_for_cli());
    }
    print!("{}", stdout_tail(&events, &outcome));

    let code = turn_exit_code(&outcome, &events);
    if code == 3 && outcome.starts_with("completed:") {
        // A shared-consent stop: the request text is the outcome.
        eprintln!("aivyx-pa --headless: {outcome}");
        eprintln!("{ONE_SHOT_CONSENT_HINT}");
        std::process::exit(code);
    }
    if code == 0 {
        // `completed: <final_message>` — the final message already
        // streamed as Text events; print the terminal line to stderr so
        // stdout stays the agent's answer.
        eprintln!("aivyx-pa --headless: {outcome}");
        return Ok(());
    }

    // A turn that ran but did not complete. Surface why on stderr and
    // exit with the classified code so cron/batch callers can branch.
    eprintln!("aivyx-pa --headless: {outcome}");
    std::process::exit(code);
}

/// Chapter Wire — `aivyx-pa --headless` with no task: read newline-
/// delimited turns from piped stdin and run them as consecutive turns
/// of ONE daemon session (conversation continuity, session-partitioned
/// memory, and consecutive-turn signals like the correction proxy all
/// apply — none of which a one-task-per-process caller can reach).
///
/// Fail-fast: the stream stops at the first non-completed turn and
/// exits with that turn's Chapter H code (3 gate-refusal / 1 other), so
/// a batch caller keeps the branchable codes and later lines of a
/// broken conversation never run. Blank lines are skipped. EOF with
/// every turn completed → exit 0.
pub async fn run_headless_stdin() -> Result<(), String> {
    use std::io::{BufRead, IsTerminal};

    if std::io::stdin().is_terminal() {
        return Err("`aivyx-pa --headless` without a task reads turns from piped \
             stdin — pipe newline-delimited turns in (e.g. `printf \
             \"first\\nsecond\\n\" | aivyx-pa --headless`) or pass a single \
             task: `aivyx-pa --headless \"<task>\"`"
            .to_string());
    }

    let socket_path = default_socket_path()?;
    require_daemon_running(&socket_path).await?;

    let mut session = DaemonSession::connect(&socket_path, None, Some(FrontendType::Local))
        .await
        .map_err(|e| {
            format!(
                "aivyx-pa --headless: failed to connect to the daemon on {} — {e}",
                socket_path.display(),
            )
        })?;
    eprintln!("{}", session_line(&session.session_id));

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| format!("aivyx-pa --headless: stdin read failed — {e}"))?;
        let task = line.trim();
        if task.is_empty() {
            continue;
        }
        let (events, outcome) = session
            .submit_input_headless(task.to_string())
            .await
            .map_err(|e| format!("aivyx-pa --headless: turn failed — {e}"))?;
        for event in &events {
            print!("{}", event.render_for_cli());
        }
        print!("{}", stdout_tail(&events, &outcome));
        eprintln!("aivyx-pa --headless: {outcome}");
        let code = turn_exit_code(&outcome, &events);
        if code != 0 {
            let _ = session.disconnect().await;
            std::process::exit(code);
        }
    }
    let _ = session.disconnect().await;
    Ok(())
}

async fn require_daemon_running(socket_path: &Path) -> Result<(), String> {
    if daemon_is_running(socket_path).await {
        return Ok(());
    }
    Err(format!(
        "aivyx-pa --headless: no daemon running on socket {} — \
         start the daemon first with `aivyx-pa daemon run`",
        socket_path.display(),
    ))
}

/// Map a daemon `TurnComplete` outcome string (see `format_outcome` in
/// `daemon_server.rs`) onto a process exit code. Pure so it can be unit
/// tested against the exact prefixes the daemon emits.
///
/// - `completed: …` → `0`
/// - `escalated: …` → `3` (the headless refusal — the one code a caller
///   most wants to distinguish from a hard failure)
/// - anything else → `1` (failed / timed out / aborted / stopped /
///   cancelled)
fn headless_exit_code(outcome: &str) -> i32 {
    if outcome.starts_with("completed:") {
        0
    } else if outcome.starts_with("escalated:") {
        3
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::{headless_exit_code, session_line, stdout_tail, turn_exit_code};
    use aivyx_channel::daemon_ipc::StreamEventPayload;

    fn text(t: &str) -> StreamEventPayload {
        StreamEventPayload::Text { text: t.into() }
    }

    /// Playbooks (A28): the session id goes to stderr, so stdout stays the
    /// agent's answer, and `playbook freeze --session` can be given it.
    #[test]
    fn the_session_line_names_the_session_id() {
        assert_eq!(
            session_line("0f3c-ab"),
            "aivyx-pa --headless: session 0f3c-ab"
        );
    }

    /// Review fix (5f): a turn note on a completed turn — the truncation
    /// note, a Candor note — reaches stdout after the streamed text, on its
    /// own line, as in the daemon REPL. A finished reply adds nothing, and
    /// a non-completed outcome stays on stderr only.
    #[test]
    fn stdout_gets_the_turn_note_the_stream_did_not_show() {
        let note = "\u{26a0} The reply was cut off by the model server's output limit.";
        let outcome = format!("completed: The steps are: first\n\n{note}");
        assert_eq!(
            stdout_tail(&[text("The steps are: first")], &outcome),
            format!("\n{note}\n")
        );
        let ended_line = format!("completed: done\n\n{note}");
        assert_eq!(stdout_tail(&[text("done\n")], &ended_line), format!("{note}\n"));
        assert_eq!(stdout_tail(&[text("done")], "completed: done"), "");
        assert_eq!(stdout_tail(&[], "completed: 4"), "4\n", "nothing streamed: the reply");
        assert_eq!(stdout_tail(&[text("x")], "failed: provider error"), "");
    }

    #[test]
    fn a_shared_consent_stop_is_the_refusal_code_not_success() {
        // The outcome reads "completed: …" (the consent request is the
        // turn's reply), but nothing ran — a cron caller must not see 0.
        let events = vec![StreamEventPayload::SharedConsentRequested {
            model: "claude-sonnet-5".into(),
            endpoint: "claude".into(),
            why: "this kind of request is set to use a less-trusted endpoint".into(),
            estimated_tokens: 12_578,
            can_allow_here: true,
        }];
        assert_eq!(turn_exit_code("completed: This needs a less-trusted endpoint: …", &events), 3);
        assert_eq!(turn_exit_code("completed: 4", &[]), 0);
        assert_eq!(turn_exit_code("failed: provider error", &[]), 1);
    }

    #[test]
    fn completed_outcome_is_zero() {
        assert_eq!(headless_exit_code("completed: here is your answer"), 0);
    }

    #[test]
    fn escalated_outcome_is_the_distinct_refusal_code() {
        assert_eq!(
            headless_exit_code("escalated: shell.exec needs operator approval"),
            3
        );
    }

    #[test]
    fn other_non_completions_are_generic_failure() {
        assert_eq!(headless_exit_code("failed: provider error"), 1);
        assert_eq!(headless_exit_code("timed out"), 1);
        assert_eq!(headless_exit_code("aborted: planner exceeded 32 steps"), 1);
        assert_eq!(
            headless_exit_code("stopped: 3 repeated identical tool calls"),
            1
        );
        assert_eq!(headless_exit_code("cancelled"), 1);
    }
}

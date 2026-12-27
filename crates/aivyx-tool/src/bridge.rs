//! `ToolProcessBridge` — daemon-side adapter for a spawned tool
//! process.
//!
//! Owns the child process, performs the `ToolHello` →
//! `ToolRegister` handshake on startup, and routes per-invocation
//! `InvokeTool` → `ToolResult`/`ToolError` traffic on demand.
//!
//! Phase 49 — foundation phase shipped the third-party path.
//!
//! Phase 50 (P12 closeout) wired the two deferred refinements:
//! `ToolEvent` frames are now relayed to the caller via an mpsc
//! channel (so a `ToolProxy` can forward them to its
//! `ChannelContext`), and the caller-supplied `call_id` lets
//! cancellation be targeted at a specific in-flight invocation.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use thiserror::Error;
use tokio::io::BufReader;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, Mutex};

use crate::frame::{read_frame, write_frame, FrameError};
use crate::wire::{
    DaemonToTool, ToolDescriptor, ToolEventPayload, ToolToDaemon, TOOL_PROTOCOL_VERSION,
};

/// Phase 191 — injected by the daemon binary (which owns
/// capability-checking and the real notification dispatcher)
/// so `aivyx-tool` stays free of any dependency on
/// `aivyx-channel`/`aivyx-capability`. `None` (the default) means
/// this tool process's `DispatchNotification` frames are silently
/// dropped — existing tool processes that never send them are
/// unaffected either way.
///
/// Not `async fn` — implementations that need to await (the real
/// one does, to call `NotifyDispatcher::dispatch`) should spawn
/// their own task internally and return immediately, so the
/// reader loop is never blocked waiting on a notification send.
pub trait NotificationSink: Send + Sync {
    fn dispatch(&self, target: String, message: String, subject: Option<String>);
}

#[derive(Debug, Error)]
pub enum ToolBridgeError {
    #[error("failed to spawn tool process `{command}`: {source}")]
    Spawn {
        command: String,
        source: std::io::Error,
    },
    #[error("tool process did not register its tools within {0:?}")]
    HandshakeTimeout(std::time::Duration),
    /// With the process's last words, if any: usually the reason.
    #[error("tool process exited during handshake{}", said(.0))]
    HandshakeClosed(Vec<String>),
    #[error("expected ToolRegister, got {0:?}")]
    HandshakeUnexpected(ToolToDaemon),
    #[error("framing error: {0}")]
    Frame(#[from] FrameError),
    #[error("invocation `{call_id}` mismatched response (got call_id `{got}`)")]
    CallIdMismatch { call_id: String, got: String },
    #[error("tool returned error: [{code}] {message}")]
    ToolError { code: String, message: String },
    #[error("tool process closed the connection mid-invocation")]
    InvocationClosed,
    #[error("tool process produced an unparseable frame: {0}")]
    Decode(String),
}

fn said(stderr: &[String]) -> String {
    let tail = &stderr[stderr.len().saturating_sub(5)..];
    if tail.is_empty() { String::new() } else { format!(": {}", tail.join("\n")) }
}

/// Outcome of an `invoke` — distinguishes success and tool-side
/// failure so the caller can map them onto the right
/// `aivyx_core::ToolOutcome` variant.
#[derive(Debug, Clone)]
pub enum InvocationOutcome {
    Completed {
        verified: crate::wire::Verification,
        output: serde_json::Value,
    },
    ToolError {
        code: String,
        message: String,
    },
    /// Task 4 (HIGH, 2026-09-16 audit) — mirrors
    /// `wire::ToolToDaemon::RequiresEscalation`. Kept distinct from
    /// `ToolError` so `ToolProxy::execute` can map it onto the real
    /// `aivyx_core::ToolOutcome::RequiresEscalation` instead of a
    /// generic `Failed`.
    RequiresEscalation {
        reason: String,
    },
}

/// One message pumped from the reader loop to a pending invocation.
/// Phase 50 — Phase 49's reader_loop dropped `ToolEvent` frames on
/// the floor; Phase 50 surfaces them on the same channel as the
/// terminal `Outcome` variant so `invoke_with_events` can deliver
/// both kinds in order.
#[derive(Debug, Clone)]
enum BridgeMessage {
    Event(ToolEventPayload),
    Outcome(InvocationOutcome),
}

/// The calls waiting for an answer, by `call_id`; `None` once the reader has
/// stopped, when no answer can come any more.
type Pending = Arc<Mutex<Option<HashMap<String, mpsc::UnboundedSender<BridgeMessage>>>>>;

/// How long a tool process may take to say which tools it has. PA waits for
/// it at start.
const HANDSHAKE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Configuration for spawning a tool process.
#[derive(Clone)]
pub struct ToolProcessConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Phase 52 — optional command-wrapper sandbox. When `Some`,
    /// the bridge spawns `wrapper wrapper_args... command
    /// command_args...` instead of `command command_args...`.
    /// Aivyx supplies the policy slot; the operator supplies the
    /// policy (bubblewrap / firejail / Docker / sandbox-exec /
    /// nothing).
    pub sandbox: Option<SandboxConfig>,
    /// Phase 191 — injected sink for unprompted `DispatchNotification`
    /// frames (see `NotificationSink`). `None` for every tool process
    /// that doesn't need it (the default for all existing callers).
    pub notification_sink: Option<Arc<dyn NotificationSink>>,
}

impl std::fmt::Debug for ToolProcessConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolProcessConfig")
            .field("name", &self.name)
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &self.env)
            .field("sandbox", &self.sandbox)
            .field("notification_sink", &self.notification_sink.is_some())
            .finish()
    }
}

/// Phase 52 — generic command wrapper around a tool process spawn.
///
/// The wrapper is responsible for setting up isolation (mount
/// namespaces, network namespaces, seccomp filters, etc.) and
/// then `exec`'ing the real command. Standard sandbox tools all
/// support this `wrapper [wrapper-args...] command [command-args...]`
/// shape natively — see `docs/TOOL_SDK.md` §9 for worked examples.
///
/// The wrapper must:
/// 1. Pass stdin/stdout/stderr through to the wrapped command
///    unchanged (the tool IPC protocol uses stdio).
/// 2. Forward signals so `kill_on_drop` can clean up the whole
///    chain. Most sandbox tools do this by default; verify per
///    tool.
/// 3. Not buffer or transform the tool's I/O.
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub wrapper: String,
    pub args: Vec<String>,
}

/// Daemon-side bridge to a spawned tool process. One bridge per
/// `[[tool_process]]` config entry.
///
/// On `spawn`, the child is started, `ToolHello` is written to
/// its stdin, and `ToolRegister` is read from its stdout. The
/// resulting bridge holds the descriptors and a writer half;
/// invocations are dispatched via `invoke`, each waiting for a
/// matching `ToolResult` / `ToolError` on the shared reader.
///
/// The shared reader runs as a background task to allow
/// concurrent invocations (Amendment A6 — parallel tool dispatch).
pub struct ToolProcessBridge {
    config: ToolProcessConfig,
    descriptors: Vec<ToolDescriptor>,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Pending,
    _child: Child,
    _reader_handle: tokio::task::JoinHandle<()>,
    /// The tool process's last stderr lines (audit P10: the pipe used to go
    /// unread, so a process logging more than the pipe buffer blocked).
    stderr_tail: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
}

/// Stderr lines kept per tool process, and the longest kept line.
const STDERR_TAIL_LINES: usize = 50;
const STDERR_LINE_MAX: usize = 4096;

impl std::fmt::Debug for ToolProcessBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolProcessBridge")
            .field("config", &self.config)
            .field("descriptors", &self.descriptors)
            .finish()
    }
}

impl ToolProcessBridge {
    /// Spawn the configured tool process, perform the handshake,
    /// and return a bridge ready for `invoke`.
    pub async fn spawn(config: ToolProcessConfig) -> Result<Self, ToolBridgeError> {
        Self::spawn_within(config, HANDSHAKE_LIMIT).await
    }

    async fn spawn_within(
        config: ToolProcessConfig,
        limit: std::time::Duration,
    ) -> Result<Self, ToolBridgeError> {
        // Giving up drops the child, which kills it.
        tokio::time::timeout(limit, Self::spawn_and_register(config))
            .await
            .unwrap_or(Err(ToolBridgeError::HandshakeTimeout(limit)))
    }

    async fn spawn_and_register(config: ToolProcessConfig) -> Result<Self, ToolBridgeError> {
        // Phase 52 — when a sandbox wrapper is configured, the
        // effective spawn shape is
        // `wrapper wrapper_args... command command_args...`.
        // The wrapper is responsible for isolation; we just thread
        // stdio through unchanged.
        let mut cmd = match &config.sandbox {
            Some(sandbox) => {
                let mut c = Command::new(&sandbox.wrapper);
                c.args(&sandbox.args);
                c.arg(&config.command);
                c.args(&config.args);
                c
            }
            None => {
                let mut c = Command::new(&config.command);
                c.args(&config.args);
                c
            }
        };
        // Task 13 (MEDIUM, 2026-09-16 audit) — clear the inherited
        // environment before applying the operator-configured `env`
        // map. Previously `cmd.envs(...)` only *added* to whatever
        // the daemon process itself was running with, so every tool
        // process (Gmail, Notion, n8n, ...) saw the daemon's entire
        // environment: LLM API keys, the `daemon.env` passphrase
        // variable, channel bot tokens — none of which that specific
        // tool process has any business seeing.
        //
        // `env_clear()` also wipes `PATH`, which matters here: both
        // `config.command` and `sandbox.wrapper` above are routinely
        // bare executable names (see this file's own tests — `"python3"`,
        // not an absolute path), resolved via `PATH` lookup at spawn
        // time. Per `std::process::Command`'s documented behavior,
        // that lookup uses the *child's* configured `PATH` (the one
        // set on this `Command`), not the parent's raw environment —
        // so without explicitly re-adding it here, clearing the
        // environment would break every non-absolute-path tool-process
        // spawn outright. We re-add the daemon's own inherited `PATH`
        // (not the tool process's — the daemon is the one resolving
        // `config.command`/`sandbox.wrapper` by name), which is not a
        // secret and is required for the child to exist at all.
        //
        // `HOME` gets the same treatment for a different reason: it's
        // not needed for spawning, but every first-party Google-OAuth-
        // backed tool process (aivyx-gmail, aivyx-calendar, aivyx-drive,
        // aivyx-contacts, ...) resolves its OAuth config/token storage
        // path unconditionally from `$HOME` (e.g.
        // `aivyx-gmail/src/auth_cli/config_file.rs::default_config_path`)
        // with no override mechanism — an empty `HOME` doesn't fail
        // safe, it makes the tool process unable to find its own
        // config file at all. This is existing, load-bearing behavior
        // in this codebase, not a hypothetical; re-adding it belongs
        // in this minimal set rather than becoming a silent regression
        // operators would have to work around via `config.env` on
        // every Google-integration entry. No locale variable
        // (`LANG`/`LC_ALL`/...) is read anywhere in the tool-process
        // crates (checked), so nothing else goes in this list —
        // anything else a specific tool process needs is the
        // operator's job to set via that process's `[[tool_process]]
        // .env` entry.
        // Task 13 review — proxy variables get the same treatment as
        // `PATH`/`HOME`, for a reason specific to this codebase's real
        // outbound-network behavior rather than a general "be safe"
        // instinct: every first-party tool-process crate that makes
        // outbound API calls (aivyx-gmail, aivyx-calendar, aivyx-drive,
        // aivyx-contacts, aivyx-notion, aivyx-n8n, ...) does so via
        // `reqwest::Client::new()`, and reqwest's `ClientBuilder`
        // defaults `auto_sys_proxy: true` — it reads these exact env
        // vars to route through an operator's egress proxy. Unlike
        // `TMPDIR`/`TEMP` (considered and rejected: only read inside
        // this codebase's own `#[cfg(test)]` scratch-dir helpers, not
        // reachable in production), proxy routing is a genuine
        // dependency-internal, production-reachable behavior this
        // fix would otherwise silently break for any operator behind
        // a corporate/VPS egress proxy — with no error, just outbound
        // calls quietly stopping being proxied. Lowercase variants are
        // included because `NO_PROXY`'s matcher (and some libcurl-
        // influenced tooling) checks both cases.
        const PROXY_ENV_VARS: &[&str] = &[
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
        ];
        cmd.env_clear();
        if let Ok(path) = std::env::var("PATH") {
            cmd.env("PATH", path);
        }
        if let Ok(home) = std::env::var("HOME") {
            cmd.env("HOME", home);
        }
        if let Ok(instance) = std::env::var(aivyx_instance::ENV_INSTANCE) {
            cmd.env(aivyx_instance::ENV_INSTANCE, instance);
        }
        // "Today" is the operator's, also where only `TZ` says so (a container).
        if let Ok(zone) = std::env::var("TZ") {
            cmd.env("TZ", zone);
        }
        for var in PROXY_ENV_VARS {
            if let Ok(value) = std::env::var(var) {
                cmd.env(var, value);
            }
        }
        cmd.envs(config.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            // Field notes (A27): after the operator's env, so it always holds.
            .env(aivyx_core::NO_FIELD_NOTES_ENV, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // SIGKILL the tool process if the bridge is dropped (or
            // the daemon panics) so we don't leave orphans behind.
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| ToolBridgeError::Spawn {
            // Report the actual program that failed to spawn —
            // when sandboxed, that's the wrapper (e.g., bwrap
            // not on PATH), not the wrapped command. Surfacing
            // the wrapper name lets operators diagnose missing
            // sandbox tools quickly.
            command: match &config.sandbox {
                Some(sandbox) => sandbox.wrapper.clone(),
                None => config.command.clone(),
            },
            source: e,
        })?;

        let stdin = child.stdin.take().expect("stdin piped");
        let stdout = child.stdout.take().expect("stdout piped");

        // Drain stderr into a bounded tail so the process never blocks on a
        // full pipe, and its own diagnostics survive for debugging.
        let stderr_tail: Arc<std::sync::Mutex<std::collections::VecDeque<String>>> =
            Arc::default();
        let mut stderr_reader = None;
        if let Some(stderr) = child.stderr.take() {
            let tail = Arc::clone(&stderr_tail);
            stderr_reader = Some(tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut stderr = stderr;
                let mut chunk = [0u8; 4096];
                // The current line, capped: bytes past the cap are dropped
                // until the newline, so a process that never writes one
                // can't grow this without bound.
                let mut line: Vec<u8> = Vec::new();
                let push = |bytes: &[u8]| {
                    let text = String::from_utf8_lossy(bytes).into_owned();
                    let mut g = tail.lock().unwrap();
                    if g.len() >= STDERR_TAIL_LINES {
                        g.pop_front();
                    }
                    g.push_back(text);
                };
                loop {
                    match stderr.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            for &b in &chunk[..n] {
                                if b == b'\n' {
                                    push(&line);
                                    line.clear();
                                } else if line.len() < STDERR_LINE_MAX {
                                    line.push(b);
                                }
                            }
                        }
                    }
                }
                if !line.is_empty() {
                    push(&line);
                }
            }));
        }

        let stdin = Arc::new(Mutex::new(stdin));
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));

        // Send ToolHello.
        let hello = DaemonToTool::ToolHello { protocol_version: TOOL_PROTOCOL_VERSION.into() };
        let greeted = write_frame(&mut *stdin.lock().await, &hello).await;

        // Read ToolRegister. This blocks startup — first frame must
        // be ToolRegister; anything else is a protocol violation.
        let mut reader = BufReader::new(stdout);
        let first = match greeted {
            Ok(()) => read_frame(&mut reader).await?,
            // It has already exited, so the pipe is gone.
            Err(FrameError::Io(_)) => None,
            Err(e) => return Err(e.into()),
        };
        let Some(body) = first else {
            if let Some(reader) = stderr_reader {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), reader).await;
            }
            let said = stderr_tail.lock().unwrap().iter().cloned().collect();
            return Err(ToolBridgeError::HandshakeClosed(said));
        };
        let msg: ToolToDaemon = serde_json::from_str(&body)
            .map_err(|e| ToolBridgeError::Decode(format!("ToolRegister: {e}")))?;
        let descriptors = match msg {
            ToolToDaemon::ToolRegister { tools, .. } => tools,
            other => return Err(ToolBridgeError::HandshakeUnexpected(other)),
        };

        // Spawn the background reader that demultiplexes responses
        // by call_id.
        let pending_for_reader = Arc::clone(&pending);
        let notification_sink = config.notification_sink.clone();
        let reader_handle = tokio::spawn(async move {
            reader_loop(reader, &pending_for_reader, notification_sink).await;
            // Wakes every waiting caller, and refuses later ones.
            *pending_for_reader.lock().await = None;
        });

        Ok(ToolProcessBridge {
            config,
            descriptors,
            stdin,
            pending,
            _child: child,
            _reader_handle: reader_handle,
            stderr_tail,
        })
    }

    /// The tool process's most recent stderr lines, oldest first.
    pub fn stderr_tail(&self) -> Vec<String> {
        self.stderr_tail.lock().unwrap().iter().cloned().collect()
    }

    /// The tools this process registered.
    pub fn descriptors(&self) -> &[ToolDescriptor] {
        &self.descriptors
    }

    /// Configuration this bridge was spawned with.
    pub fn config(&self) -> &ToolProcessConfig {
        &self.config
    }

    /// Send an `InvokeTool` and await the matching `ToolResult` or
    /// `ToolError`. Concurrent calls are safe — the bridge
    /// demultiplexes responses by `call_id`. Any `ToolEvent`
    /// frames the tool emits mid-invocation are silently absorbed;
    /// use [`Self::invoke_with_events`] to surface them.
    ///
    /// Generates a fresh UUID `call_id` per call. Callers that need
    /// to send a targeted `CancelInvocation` while the invocation is
    /// in flight should use [`Self::invoke_with_events`] and pass
    /// their own `call_id`.
    pub async fn invoke(
        &self,
        tool_name: &str,
        input: serde_json::Value,
        turn_id: &str,
    ) -> Result<InvocationOutcome, ToolBridgeError> {
        let call_id = uuid::Uuid::new_v4().to_string();
        self.invoke_with_events(&call_id, tool_name, input, turn_id, |_| {})
            .await
    }

    /// Phase 50 — full-fidelity invocation. `call_id` is
    /// caller-supplied so cancellation can be targeted from outside
    /// (e.g., when a turn-loop cancellation token fires). Every
    /// `ToolEventPayload` the tool emits mid-invocation is delivered
    /// to `on_event` in order, before the terminal `InvocationOutcome`
    /// returns.
    ///
    /// **Concurrency:** safe with other invocations on the same
    /// bridge — each call_id has its own mpsc lane.
    pub async fn invoke_with_events<F>(
        &self,
        call_id: &str,
        tool_name: &str,
        input: serde_json::Value,
        turn_id: &str,
        mut on_event: F,
    ) -> Result<InvocationOutcome, ToolBridgeError>
    where
        F: FnMut(ToolEventPayload),
    {
        // Per-call mpsc; the reader_loop writes Events + the terminal
        // Outcome into it in order. We drain until we see Outcome.
        let (tx, mut rx) = mpsc::unbounded_channel::<BridgeMessage>();
        {
            let mut pending = self.pending.lock().await;
            let Some(pending) = pending.as_mut() else {
                return Err(ToolBridgeError::InvocationClosed);
            };
            pending.insert(call_id.to_string(), tx);
        }

        // Send the invocation.
        {
            let mut guard = self.stdin.lock().await;
            let frame = DaemonToTool::InvokeTool {
                call_id: call_id.to_string(),
                tool_name: tool_name.into(),
                input,
                turn_id: turn_id.into(),
            };
            if let Err(e) = write_frame(&mut *guard, &frame).await {
                self.forget(call_id).await;
                return Err(e.into());
            }
        }

        loop {
            match rx.recv().await {
                Some(BridgeMessage::Event(ev)) => on_event(ev),
                Some(BridgeMessage::Outcome(o)) => return Ok(o),
                None => return Err(ToolBridgeError::InvocationClosed),
            }
        }
    }

    /// Stop waiting for `call_id`: its `invoke` returns
    /// [`ToolBridgeError::InvocationClosed`] and a later answer is dropped.
    pub async fn forget(&self, call_id: &str) {
        if let Some(pending) = self.pending.lock().await.as_mut() {
            pending.remove(call_id);
        }
    }

    /// Send `CancelInvocation` for a specific call_id. Best-effort:
    /// the tool process is expected to respond promptly with a
    /// `ToolError { code: "cancelled" }`.
    pub async fn cancel(&self, call_id: &str) -> Result<(), ToolBridgeError> {
        let mut guard = self.stdin.lock().await;
        write_frame(
            &mut *guard,
            &DaemonToTool::CancelInvocation {
                call_id: call_id.into(),
            },
        )
        .await?;
        Ok(())
    }

    /// Send `ToolShutdown` to the child. Caller should wait briefly
    /// after this — the child exits cleanly on receipt; if not,
    /// `kill_on_drop` SIGKILLs when the bridge drops.
    pub async fn shutdown(&self) -> Result<(), ToolBridgeError> {
        let mut guard = self.stdin.lock().await;
        write_frame(&mut *guard, &DaemonToTool::ToolShutdown).await?;
        Ok(())
    }
}

/// Background reader loop — demultiplexes `ToolToDaemon` frames
/// into per-call_id mpsc senders.
///
/// Phase 50 — events and terminal outcomes share the same lane
/// (`BridgeMessage`). The terminal outcome variants
/// (`ToolResult` / `ToolError`) also drop the pending entry so a
/// follow-up `CancelInvocation` on that call_id is a no-op.
async fn reader_loop(
    mut reader: BufReader<ChildStdout>,
    pending: &Pending,
    notification_sink: Option<Arc<dyn NotificationSink>>,
) {
    loop {
        let body = match read_frame(&mut reader).await {
            Ok(Some(b)) => b,
            // The child closed stdout, or sent something that isn't a frame:
            // nothing after it can be read.
            Ok(None) | Err(_) => return,
        };

        // Decode permissively — unknown variants are skipped, not
        // fatal (per the v0 stability disclaimer in TOOL_SDK.md
        // § 7).
        let msg: ToolToDaemon = match serde_json::from_str(&body) {
            Ok(m) => m,
            Err(e) => {
                // An answer that can't be read still ends its call.
                let call_id = serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .filter(|v| v["type"] != "ToolEvent")
                    .and_then(|v| v.get("call_id")?.as_str().map(str::to_string));
                if let Some(call_id) = call_id
                    && let Some(tx) = take_pending(pending, &call_id).await
                {
                    let _ = tx.send(BridgeMessage::Outcome(InvocationOutcome::ToolError {
                        code: "bad_answer".into(),
                        message: format!("the tool process sent an answer PA can't read: {e}"),
                    }));
                }
                continue;
            }
        };

        match msg {
            ToolToDaemon::ToolResult {
                call_id,
                verified,
                output,
            } => {
                if let Some(tx) = take_pending(pending, &call_id).await {
                    let _ = tx.send(BridgeMessage::Outcome(
                        InvocationOutcome::Completed { verified, output },
                    ));
                }
            }
            ToolToDaemon::ToolError {
                call_id,
                code,
                message,
            } => {
                if let Some(tx) = take_pending(pending, &call_id).await {
                    let _ = tx.send(BridgeMessage::Outcome(
                        InvocationOutcome::ToolError { code, message },
                    ));
                }
            }
            ToolToDaemon::RequiresEscalation { call_id, reason } => {
                if let Some(tx) = take_pending(pending, &call_id).await {
                    let _ = tx.send(BridgeMessage::Outcome(
                        InvocationOutcome::RequiresEscalation { reason },
                    ));
                }
            }
            ToolToDaemon::ToolEvent { call_id, event } => {
                // Phase 50 — relay the event on the per-call mpsc
                // so `invoke_with_events` can forward it to the
                // caller (a `ToolProxy` typically routes it onto
                // `ChannelContext::stream_event`). If the pending
                // slot is gone (terminal already delivered, or the
                // caller dropped), drop the event silently.
                let pending = pending.lock().await;
                if let Some(tx) = pending.as_ref().and_then(|p| p.get(&call_id)) {
                    let _ = tx.send(BridgeMessage::Event(event));
                }
            }
            ToolToDaemon::ToolRegister { .. } => {
                // Spurious — the handshake already consumed this. Ignore.
            }
            ToolToDaemon::DispatchNotification {
                target,
                message,
                subject,
            } => {
                // No call_id — this doesn't go through `pending` at
                // all, unlike every other variant in this match.
                if let Some(sink) = &notification_sink {
                    sink.dispatch(target, message, subject);
                }
            }
        }
    }
}

async fn take_pending(
    pending: &Pending,
    call_id: &str,
) -> Option<mpsc::UnboundedSender<BridgeMessage>> {
    pending.lock().await.as_mut()?.remove(call_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool process that registers `echo`, reads one call and then runs
    /// `then` (Python, with `call`, `write_frame` and `sys` at hand).
    fn after_one_call(then: &str) -> ToolProcessConfig {
        let script = format!(
            r#"
import sys, json, struct, time

def read_frame():
    (n,) = struct.unpack(">I", sys.stdin.buffer.read(4))
    return json.loads(sys.stdin.buffer.read(n))

def write_frame(msg):
    body = json.dumps(msg).encode()
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

read_frame()
write_frame({{"type": "ToolRegister", "tool_process_name": "t", "tools": [{{
    "name": "echo", "description": "", "input_schema": {{}}, "required_scope": "memory.read"}}]}})
call = read_frame()
{then}
time.sleep(30)
"#
        );
        python(script)
    }

    fn python(script: String) -> ToolProcessConfig {
        ToolProcessConfig {
            name: "t".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        }
    }

    /// `invoke`, which must end by itself.
    async fn invoke_echo(bridge: &ToolProcessBridge) -> Result<InvocationOutcome, ToolBridgeError> {
        let call = bridge.invoke("echo", serde_json::json!({}), "turn");
        tokio::time::timeout(std::time::Duration::from_secs(10), call).await.expect("the call hung")
    }

    #[tokio::test]
    async fn a_process_that_never_registers_does_not_hold_up_the_start() {
        let limit = std::time::Duration::from_millis(300);
        let config = python("import time; time.sleep(30)".into());
        let err = ToolProcessBridge::spawn_within(config, limit).await.unwrap_err();
        assert!(matches!(err, ToolBridgeError::HandshakeTimeout(_)), "{err}");
    }

    #[tokio::test]
    async fn a_process_that_exits_at_once_is_quoted() {
        let config = python("import sys; sys.exit('config.toml not found')".into());
        let err = ToolProcessBridge::spawn(config).await.unwrap_err();
        assert!(err.to_string().contains("config.toml not found"), "{err}");
    }

    #[tokio::test]
    async fn once_the_process_sends_garbage_calls_fail_instead_of_waiting() {
        // A frame header over the limit; the process lives on.
        let then = "sys.stdout.buffer.write(b'\\xff\\xff\\xff\\xff'); sys.stdout.buffer.flush()";
        let bridge = ToolProcessBridge::spawn(after_one_call(then)).await.unwrap();
        for _ in 0..2 {
            let err = invoke_echo(&bridge).await.unwrap_err();
            assert!(matches!(err, ToolBridgeError::InvocationClosed), "{err}");
        }
    }

    #[tokio::test]
    async fn an_answer_that_cannot_be_read_fails_its_call() {
        let then = r#"write_frame({"type": "ToolResult", "call_id": call["call_id"], "verified": "sure"})"#;
        let bridge = ToolProcessBridge::spawn(after_one_call(then)).await.unwrap();
        let out = invoke_echo(&bridge).await.unwrap();
        assert!(matches!(out, InvocationOutcome::ToolError { ref code, .. } if code == "bad_answer"), "{out:?}");
    }

    #[tokio::test]
    async fn a_tool_starts_in_the_default_sandbox() {
        let Some(backend) = crate::sandbox::detect_sandbox_backend() else {
            eprintln!("skipping: no sandbox program");
            return;
        };
        let mut config = after_one_call("");
        let readable = crate::sandbox::readable_paths(&config.command, &config.args);
        config.sandbox = Some(crate::sandbox::preset_for(backend, &readable, &[]));
        match ToolProcessBridge::spawn(config).await {
            Ok(bridge) => assert_eq!(bridge.descriptors()[0].name, "echo"),
            // CI containers may not allow user namespaces.
            Err(e) if std::env::var_os("CI").is_some() => eprintln!("skipping: {e}"),
            Err(e) => panic!("{e}"),
        }
    }

    /// Spawn an `awk` one-liner that acts as a minimal tool
    /// process. Verifies the bridge can spawn, handshake, and
    /// dispatch — no external dependencies beyond a standard
    /// awk in PATH.
    ///
    /// (The full Python reference is in
    /// `examples/python-tool/`; this test is the Rust-side
    /// shim that proves the wire works.)
    #[tokio::test]
    async fn bridge_handshakes_against_python_inline() {
        // Spawn a tiny Python script inline.
        let script = r#"
import sys, json, struct

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

# Handshake
hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "test-tool",
    "tools": [{
        "name": "echo",
        "description": "Echo the input.",
        "input_schema": {"type": "object"},
        "required_scope": "memory.read"
    }]
})

# Service one invocation, then exit.
inv = read_frame()
assert inv["type"] == "InvokeTool"
write_frame({
    "type": "ToolResult",
    "call_id": inv["call_id"],
    "verified": "NotApplicable",
    "output": {"echoed": inv["input"]}
})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "test".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                // Python may not be present in some CI environments;
                // skip rather than fail.
                eprintln!("skipping: python3 unavailable: {e}");
                return;
            }
        };

        assert_eq!(bridge.descriptors().len(), 1);
        assert_eq!(bridge.descriptors()[0].name, "echo");

        let outcome = bridge
            .invoke("echo", serde_json::json!({"hello": "world"}), "turn-1")
            .await
            .expect("invoke must succeed");

        match outcome {
            InvocationOutcome::Completed { verified, output } => {
                assert_eq!(verified, crate::wire::Verification::NotApplicable);
                assert_eq!(output["echoed"]["hello"], "world");
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }

    /// Audit P10: a tool process that logs more than a pipe buffer (64 KiB)
    /// must not block on stderr, and its tail stays readable.
    #[tokio::test]
    async fn a_chatty_stderr_does_not_block_the_tool_process() {
        let script = r#"
import sys, json, struct

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

read_frame()
write_frame({"type": "ToolRegister", "tool_process_name": "chatty",
  "tools": [{"name": "echo", "description": "e", "input_schema": {"type": "object"},
             "required_scope": "memory.read"}]})
inv = read_frame()
for i in range(4000):
    sys.stderr.write("log line %d %s\n" % (i, "x" * 60))
sys.stderr.write("the last line\n")
sys.stderr.flush()
write_frame({"type": "ToolResult", "call_id": inv["call_id"], "verified": "NotApplicable", "output": {}})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "chatty".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let Ok(bridge) = ToolProcessBridge::spawn(config).await else {
            eprintln!("skipping: python3 unavailable");
            return;
        };
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            bridge.invoke("echo", serde_json::json!({}), "turn-1"),
        )
        .await
        .expect("the tool process blocked writing to an unread stderr pipe")
        .expect("invoke");
        assert!(matches!(outcome, InvocationOutcome::Completed { .. }));
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let tail = bridge.stderr_tail();
        assert!(tail.len() <= STDERR_TAIL_LINES);
        assert_eq!(tail.last().map(String::as_str), Some("the last line"));
    }

    #[tokio::test]
    async fn bridge_routes_dispatch_notification_with_no_call_id() {
        let script = r#"
import sys, json, struct

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "test-tool",
    "tools": []
})

# Unprompted — no InvokeTool preceded this, no call_id at all.
write_frame({
    "type": "DispatchNotification",
    "target": "phone",
    "message": "watcher x went down",
    "subject": None
})
sys.exit(0)
"#;
        // A plain `std::sync::Mutex`, not tokio's — `dispatch` is
        // called synchronously from inside the reader loop's async
        // task, and `tokio::sync::Mutex::blocking_lock()` panics
        // when called from within an asynchronous execution context
        // (it's meant for blocking threads calling into async code,
        // not the reverse). A std mutex held only across a
        // non-blocking `push` is the right tool here.
        type RecordedCalls = Vec<(String, String, Option<String>)>;
        let recorded: Arc<std::sync::Mutex<RecordedCalls>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));

        struct TestSink(Arc<std::sync::Mutex<RecordedCalls>>);
        impl NotificationSink for TestSink {
            fn dispatch(&self, target: String, message: String, subject: Option<String>) {
                self.0.lock().unwrap().push((target, message, subject));
            }
        }

        let config = ToolProcessConfig {
            name: "test".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: Some(Arc::new(TestSink(Arc::clone(&recorded)))),
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: python3 unavailable: {e}");
                return;
            }
        };
        assert_eq!(bridge.descriptors().len(), 0);

        // Give the reader loop a moment to process the frame the
        // Python script sent immediately after ToolRegister.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        let calls = recorded.lock().unwrap();
        assert_eq!(
            calls.len(),
            1,
            "expected exactly one DispatchNotification routed"
        );
        assert_eq!(calls[0].0, "phone");
        assert_eq!(calls[0].1, "watcher x went down");
        assert_eq!(calls[0].2, None);
    }

    #[tokio::test]
    async fn bridge_reports_handshake_failure_on_bad_command() {
        let config = ToolProcessConfig {
            name: "bad".into(),
            command: "/definitely/not/a/real/binary".into(),
            args: vec![],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let result = ToolProcessBridge::spawn(config).await;
        assert!(matches!(result, Err(ToolBridgeError::Spawn { .. })));
    }

    #[tokio::test]
    async fn bridge_surfaces_tool_error() {
        // Inline Python script that returns ToolError instead of
        // ToolResult.
        let script = r#"
import sys, json, struct

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

read_frame()  # ToolHello
write_frame({"type":"ToolRegister","tool_process_name":"err-tool","tools":[
    {"name":"oops","description":"always fails.","input_schema":{},"required_scope":"memory.read"}
]})
inv = read_frame()
write_frame({"type":"ToolError","call_id":inv["call_id"],
             "code":"deliberate","message":"this fails on purpose"})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "err".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(_) => return,
        };

        let outcome = bridge
            .invoke("oops", serde_json::json!({}), "turn-1")
            .await
            .expect("invoke must succeed");

        match outcome {
            InvocationOutcome::ToolError { code, message } => {
                assert_eq!(code, "deliberate");
                assert!(message.contains("on purpose"));
            }
            other => panic!("expected ToolError, got {other:?}"),
        }
    }

    // ---- Phase 52 — sandbox wrapper ----

    #[tokio::test]
    async fn sandbox_wrapper_failure_reports_wrapper_name() {
        // When the wrapper itself fails to spawn (e.g., bwrap not
        // on PATH), the operator-facing error must name the
        // *wrapper* — not the wrapped command — so they can
        // diagnose the missing sandbox tool quickly.
        let config = ToolProcessConfig {
            name: "wrapped".into(),
            command: "python3".into(),
            args: vec![],
            env: vec![],
            sandbox: Some(SandboxConfig {
                wrapper: "/definitely/not/a/real/sandbox-binary".into(),
                args: vec!["--isolated".into()],
            }),
            notification_sink: None,
        };
        let err = ToolProcessBridge::spawn(config)
            .await
            .expect_err("missing wrapper must error at spawn");
        match err {
            ToolBridgeError::Spawn { command, .. } => {
                assert!(
                    command.contains("sandbox-binary"),
                    "error must name the wrapper, not the wrapped command — got {command:?}",
                );
            }
            other => panic!("expected ToolBridgeError::Spawn, got {other:?}"),
        }
    }

    // ---- Task 13 (MEDIUM, 2026-09-16 audit) — environment scrubbing ----

    #[tokio::test]
    async fn tool_process_does_not_inherit_an_unrelated_secret_env_var() {
        // SAFETY: no other test in this process reads or writes this
        // specific var name, so the mutation can't race a concurrent
        // reader of it.
        unsafe {
            std::env::set_var("AIVYX_TEST_SECRET_SHOULD_NOT_LEAK", "leaked-value");
        }

        // A tool process that follows the real handshake protocol,
        // then reports back (via its one tool's output) whatever it
        // sees for the secret var. If `spawn()` ever stops clearing
        // the environment before applying `config.env`, this comes
        // back as "leaked-value" instead of "absent".
        let script = r#"
import sys, json, struct, os

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "env-check-tool",
    "tools": [{
        "name": "check_env",
        "description": "Report the secret env var, if visible.",
        "input_schema": {"type": "object"},
        "required_scope": "memory.read"
    }]
})

inv = read_frame()
assert inv["type"] == "InvokeTool"
write_frame({
    "type": "ToolResult",
    "call_id": inv["call_id"],
    "verified": "NotApplicable",
    "output": {
        "secret": os.environ.get("AIVYX_TEST_SECRET_SHOULD_NOT_LEAK", "absent"),
        "path_present": "PATH" in os.environ,
    }
})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "env-check".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            // Deliberately empty — the operator configured nothing
            // for this tool process, so it should see nothing beyond
            // the minimal PATH/HOME re-add.
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: python3 unavailable: {e}");
                unsafe {
                    std::env::remove_var("AIVYX_TEST_SECRET_SHOULD_NOT_LEAK");
                }
                return;
            }
        };

        let outcome = bridge
            .invoke("check_env", serde_json::json!({}), "turn-1")
            .await
            .expect("invoke must succeed");

        unsafe {
            std::env::remove_var("AIVYX_TEST_SECRET_SHOULD_NOT_LEAK");
        }

        match outcome {
            InvocationOutcome::Completed { output, .. } => {
                assert_eq!(
                    output["secret"], "absent",
                    "tool process must not inherit the daemon's unrelated env vars"
                );
                // PATH must still be present — a fully-cleared
                // environment with no PATH re-add would have broken
                // this very spawn (python3 is a bare name, resolved
                // via PATH), so getting this far already partially
                // proves it, but assert explicitly for clarity.
                assert_eq!(
                    output["path_present"], true,
                    "PATH must be explicitly re-added after env_clear()"
                );
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn tool_process_still_sees_the_daemons_http_proxy_config() {
        // Task 13 review (Important) — HTTP_PROXY et al. must survive
        // env_clear() the same way PATH/HOME do: every first-party
        // tool-process crate makes outbound calls via
        // reqwest::Client::new(), which auto-detects these vars by
        // default, so silently dropping them would break every such
        // tool process for an operator behind an egress proxy.
        //
        // SAFETY: no other test in this process reads or writes
        // HTTP_PROXY, so the mutation can't race a concurrent reader.
        unsafe {
            std::env::set_var("HTTP_PROXY", "http://proxy.example:3128");
        }

        let script = r#"
import sys, json, struct, os

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "proxy-check-tool",
    "tools": [{
        "name": "check_proxy",
        "description": "Report the HTTP_PROXY var, if visible.",
        "input_schema": {"type": "object"},
        "required_scope": "memory.read"
    }]
})

inv = read_frame()
assert inv["type"] == "InvokeTool"
write_frame({
    "type": "ToolResult",
    "call_id": inv["call_id"],
    "verified": "NotApplicable",
    "output": {"http_proxy": os.environ.get("HTTP_PROXY", "absent")}
})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "proxy-check".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: python3 unavailable: {e}");
                unsafe {
                    std::env::remove_var("HTTP_PROXY");
                }
                return;
            }
        };

        let outcome = bridge
            .invoke("check_proxy", serde_json::json!({}), "turn-1")
            .await
            .expect("invoke must succeed");

        unsafe {
            std::env::remove_var("HTTP_PROXY");
        }

        match outcome {
            InvocationOutcome::Completed { output, .. } => {
                assert_eq!(
                    output["http_proxy"], "http://proxy.example:3128",
                    "HTTP_PROXY must survive env_clear() so tool-process outbound \
                     calls (via reqwest's auto_sys_proxy) still route through an \
                     operator's configured egress proxy"
                );
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn tool_process_still_sees_the_daemons_aivyx_pa_instance() {
        // Task 2 — AIVYX_PA_INSTANCE must survive env_clear() the same
        // way PATH/HOME/HTTP_PROXY do, so tool processes inherit the
        // instance configuration from their parent daemon.
        //
        // SAFETY: no other test in this process reads or writes
        // AIVYX_PA_INSTANCE, so the mutation can't race a concurrent reader.
        unsafe {
            std::env::set_var(aivyx_instance::ENV_INSTANCE, "research");
        }

        let script = r#"
import sys, json, struct, os

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "instance-check-tool",
    "tools": [{
        "name": "check_instance",
        "description": "Report the AIVYX_PA_INSTANCE var, if visible.",
        "input_schema": {"type": "object"},
        "required_scope": "memory.read"
    }]
})

inv = read_frame()
assert inv["type"] == "InvokeTool"
write_frame({
    "type": "ToolResult",
    "call_id": inv["call_id"],
    "verified": "NotApplicable",
    "output": {"instance": os.environ.get("AIVYX_PA_INSTANCE", "absent")}
})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "instance-check".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: python3 unavailable: {e}");
                unsafe {
                    std::env::remove_var(aivyx_instance::ENV_INSTANCE);
                }
                return;
            }
        };

        let outcome = bridge
            .invoke("check_instance", serde_json::json!({}), "turn-1")
            .await
            .expect("invoke must succeed");

        unsafe {
            std::env::remove_var(aivyx_instance::ENV_INSTANCE);
        }

        match outcome {
            InvocationOutcome::Completed { output, .. } => {
                assert_eq!(
                    output["instance"], "research",
                    "AIVYX_PA_INSTANCE must survive env_clear() so tool processes \
                     inherit the instance configuration from their parent daemon"
                );
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn tool_process_always_gets_the_no_field_notes_marker() {
        // Field notes (A27): set after the operator's env, so it holds.

        let script = r#"
import sys, json, struct, os

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr or len(hdr) < 4:
        return None
    (n,) = struct.unpack(">I", hdr)
    return json.loads(sys.stdin.buffer.read(n).decode("utf-8"))

def write_frame(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(struct.pack(">I", len(body)) + body)
    sys.stdout.buffer.flush()

hello = read_frame()
assert hello["type"] == "ToolHello"
write_frame({
    "type": "ToolRegister",
    "tool_process_name": "instance-check-tool",
    "tools": [{
        "name": "check_instance",
        "description": "Report the AIVYX_PA_INSTANCE var, if visible.",
        "input_schema": {"type": "object"},
        "required_scope": "memory.read"
    }]
})

inv = read_frame()
assert inv["type"] == "InvokeTool"
write_frame({
    "type": "ToolResult",
    "call_id": inv["call_id"],
    "verified": "NotApplicable",
    "output": {"instance": os.environ.get("AIVYX_CODER_NO_FIELD_NOTES", "absent")}
})
sys.exit(0)
"#;
        let config = ToolProcessConfig {
            name: "instance-check".into(),
            command: "python3".into(),
            args: vec!["-c".into(), script.into()],
            env: vec![("AIVYX_CODER_NO_FIELD_NOTES".into(), "0".into())],
            sandbox: None,
            notification_sink: None,
        };
        let bridge = match ToolProcessBridge::spawn(config).await {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: python3 unavailable: {e}");
                return;
            }
        };

        let outcome = bridge
            .invoke("check_instance", serde_json::json!({}), "turn-1")
            .await
            .expect("invoke must succeed");

        match outcome {
            InvocationOutcome::Completed { output, .. } => {
                assert_eq!(output["instance"], "1");
            }
            other => panic!("expected Completed, got {other:?}"),
        }
    }
}

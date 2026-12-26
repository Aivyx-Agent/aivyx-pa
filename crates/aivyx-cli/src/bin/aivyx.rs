//! `aivyx-pa` — the reference CLI binary for Phase 3.
//!
//! Wires every component from Phases 0–2 into a single interactive
//! loop:
//!
//! ```text
//! stdin
//!   → readline
//!   → Message::text
//!   → ConcreteAgent::turn
//!       → LlmPlanner
//!           → local provider (llama.cpp / Ollama / Jan / an
//!             OpenAI-compatible local server, or in-process mistral.rs)
//!               → tokens streamed back through LocalChannel
//!       → PersistentAuditLog (HMAC chain persisted to KeyDomain::Audit)
//!   → TurnOutcome
//!   → [turn completed] marker printed by LocalChannel::finalize
//! stdin (next prompt)
//! ```
//!
//! ## Configuration
//!
//! aivyx is local-only (2.0): the provider is a model server on this
//! machine or your own network (`llamacpp`, `ollama`, `jan`, an
//! OpenAI-compatible local server such as llama-server, or the
//! in-process `mistral_rs` backend), chosen in `config.toml`. No API
//! key is required to run a turn.
//!
//! Optional environment variables:
//!
//! - `AIVYX_PA_MODEL` — override the model id (default: the one the
//!   chosen local provider configures). Sent verbatim to the server.
//! - `AIVYX_PA_SYSTEM_PROMPT` — override the default system prompt.
//! - `AIVYX_PA_FS_ROOT` — directory under which the filesystem tools
//!   (`fs.read`, `fs.write`, `fs.metadata`, and — on Local channels
//!   only — `fs.delete`) are allowed to operate. Defaults to
//!   `$HOME/aivyx-pa-sandbox`. Created at startup if it does not exist.
//!   The binary's capability set grants `fs.read:<root>/**`,
//!   `fs.write:<root>/**`, and `fs.metadata:<root>/**` for every
//!   channel, plus `fs.delete:<root>/**` on Local channels, so the
//!   LLM can exercise the tools without further wiring.
//! - `AIVYX_PA_STORAGE_PATH` — path to the encrypted redb store (Phase 5
//!   task 4). Defaults to `$XDG_DATA_HOME/aivyx-pa/store.redb` or
//!   `$HOME/.local/share/aivyx-pa/store.redb` otherwise. The sidecar
//!   salt file is the same path with a `.salt` suffix appended.
//!   Parent directories are created at startup if missing.
//! - `AIVYX_PA_PASSPHRASE` — the passphrase the Argon2id master-key
//!   derivation feeds on. If unset or empty and stdin is a
//!   terminal, the binary falls back to an interactive
//!   `aivyx-pa passphrase: ` prompt via `rpassword` (reads
//!   `/dev/tty` directly, echo-off). If unset **and** stdin is
//!   not a terminal (systemd/launchd/scripted runs), the binary
//!   exits with a clear error rather than hanging on a tty read
//!   that will never come.
//! - `AIVYX_PA_MEMORY_MAX_PER_TOPIC` — override the per-topic GC
//!   tripwire for `memory.write` (Phase 7 task 5). Defaults to
//!   [`aivyx_memory::DEFAULT_MAX_PER_TOPIC`] (10_000). Parsed as
//!   `usize` once at startup; an unparseable value is a hard error
//!   rather than a silent fallback, because a mis-set cap hides
//!   runaway-write bugs.
//!
//! ## Cancellation
//!
//! Ctrl-C follows the Unix-REPL convention: **the first ctrl-C during
//! a turn cancels the in-flight completion**, the loop returns to
//! the prompt, and a **second ctrl-C outside of a turn** (or a second
//! ctrl-C during the same turn if the first didn't take effect
//! quickly) **exits the process**. A background signal task owns
//! this state machine via a shared `CancellationToken` wired into the
//! `LocalChannel`.
//!
//! ## Verify-only mode
//!
//! Passing `--verify-only` as the first argument switches the binary
//! into a forensic-verification mode: it opens the encrypted store,
//! runs `PersistentAuditLog::verify_from_disk` over the whole
//! `KeyDomain::Audit` range, prints a one-line `VerifyReport`, and
//! exits with status 0 (chain OK) or non-zero (chain broken, corrupt
//! entry, or storage error). No session is started, no provider is
//! built, and no model server needs to be running — an operator
//! running verification on a production store should not have to
//! start one for a read-only forensic tool.
//!
//! ## What this binary is not
//!
//! - It does not persist conversation history. The planner's
//!   `LlmHistory` lives in RAM for the lifetime of one
//!   `ConcreteAgent`. Cross-turn *recall* now works through the
//!   three `memory.*` tools — the agent chooses to call
//!   `memory.write` to remember something and `memory.read` to pull
//!   it back in a later turn. This is D1's "memory is a tool, not
//!   ambient context" contract in live code: there is no hidden
//!   injection at turn start.
//! - It does not do line editing or history. Plain `stdin().read_line`.
//!   Upgrade to `rustyline` is a local refactor the day the ergonomics
//!   gap becomes painful.

#[path = "aivyx_modules/access.rs"]
mod access;
#[path = "aivyx_modules/tools_install.rs"]
mod tools_install;
#[path = "aivyx_modules/audit_export.rs"]
mod audit_export;
#[path = "aivyx_modules/autonomy.rs"]
mod autonomy;
#[path = "aivyx_modules/connect.rs"]
mod connect;
#[path = "aivyx_modules/connect_kitchen.rs"]
mod connect_kitchen;
#[path = "aivyx_modules/matrix_cli.rs"]
mod matrix_cli;
#[path = "aivyx_modules/proton_cli.rs"]
mod proton_cli;
#[path = "aivyx_modules/signal_cli.rs"]
mod signal_cli;
#[path = "aivyx_modules/cost.rs"]
mod cost;
#[path = "aivyx_modules/card.rs"]
mod card;
#[path = "aivyx_modules/daemon_service.rs"]
mod daemon_service;
#[path = "aivyx_modules/doctor.rs"]
mod doctor;
// Task 8 (Chapter Passport): `aivyx-pa federation yubikey-init`. Compiled only
// under the `yubikey` Cargo feature — this module names `aivyx-yubi` and
// `aivyx-federation` (built with its own `yubikey` feature) directly, both
// optional dependencies gated the same way (see `Cargo.toml`). `CliMode::
// Federation`/`FederationSubcommand` themselves are NOT feature-gated (see
// their own doc comments) so arg parsing always recognizes the subcommand.
#[cfg(feature = "yubikey")]
#[path = "aivyx_modules/federation.rs"]
mod federation;
// A19 (FED.3): `aivyx-pa federation card|peer|ping|send` and the daemon's
// federation start-up. Every build (no feature).
#[path = "aivyx_modules/federation_peer.rs"]
mod federation_peer;
#[path = "aivyx_modules/exit_signals.rs"]
mod exit_signals;
#[path = "aivyx_modules/headless.rs"]
mod headless;
// Spec A3 (First-Run Coherence) — the central `--help` table + renderer for
// `aivyx-pa --help`/`-h`/`help` and `<command> --help`/`-h`. Never
// feature-gated: help must work in every build.
#[path = "aivyx_modules/help.rs"]
mod help;
#[path = "aivyx_modules/identity.rs"]
mod identity;
#[path = "aivyx_modules/init.rs"]
mod init;
#[path = "aivyx_modules/instances.rs"]
mod instances;
#[path = "aivyx_modules/init_templates.rs"]
mod init_templates;
#[path = "aivyx_modules/learning.rs"]
mod learning;
#[path = "aivyx_modules/loop_cli.rs"]
mod loop_cli;
#[path = "aivyx_modules/mcp_recipes.rs"]
mod mcp_recipes;
#[path = "aivyx_modules/models.rs"]
mod models;
#[path = "aivyx_modules/board.rs"]
mod board;
#[path = "aivyx_modules/secret.rs"]
mod secret;
#[path = "aivyx_modules/notes.rs"]
mod notes;
#[path = "aivyx_modules/playbook.rs"]
mod playbook;
#[path = "aivyx_modules/review.rs"]
mod review;
#[path = "aivyx_modules/pack_check.rs"]
mod pack_check;
#[path = "aivyx_modules/pack_tools.rs"]
mod pack_tools;
#[path = "aivyx_modules/mcp_server.rs"]
mod mcp_server;
#[path = "aivyx_modules/memory.rs"]
mod memory;
#[path = "aivyx_modules/notify.rs"]
mod notify;
#[path = "aivyx_modules/pack.rs"]
mod pack;
#[path = "aivyx_modules/persona.rs"]
mod persona;
#[path = "aivyx_modules/profile.rs"]
mod profile;
#[path = "aivyx_modules/role.rs"]
mod role;
#[path = "aivyx_modules/repl_daemon.rs"]
mod repl_daemon;
#[path = "aivyx_modules/context_window.rs"]
mod context_window;
#[path = "aivyx_modules/routing.rs"]
mod routing;
#[path = "aivyx_modules/skills.rs"]
mod skills;
#[path = "aivyx_modules/team.rs"]
mod team;
#[path = "aivyx_modules/team_cli.rs"]
mod team_cli;
#[path = "aivyx_modules/toml_edit_apply.rs"]
mod toml_edit_apply;
#[path = "aivyx_modules/tool_init.rs"]
mod tool_init;
#[path = "aivyx_modules/tool_relevance.rs"]
mod tool_relevance;
#[path = "aivyx_modules/tools.rs"]
mod tools;
#[path = "aivyx_modules/workspace.rs"]
mod workspace;

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};

// Phase 9 Task 3 — `SecretString` no longer lives on the binary's
// surface: all secrets are owned by `aivyx_config::SourcedSecret`
// now, and the one production site that needed `.expose_secret()`
// (the Telegram token handoff) still imports the trait inline at
// the call site.

use aivyx_audit::PersistentAuditLog;
use aivyx_capability::Scope;
use aivyx_channel::daemon_client::DaemonSession;
use aivyx_channel::daemon_ipc::default_socket_path;
use aivyx_channel::daemon_server::{ChannelFactory, DaemonConfig, ToolDescriptor, run_daemon};
use aivyx_channel::file_watch_tool::{FileWatchCreateTool, FileWatchDeleteTool, FileWatchListTool};
use aivyx_channel::mission_tool::{MissionCreateTool, MissionListTool, MissionStatusTool};
use aivyx_channel::passphrase::{DEFAULT_ENV_VAR, PassphraseSource, derive_master_key};
use aivyx_channel::reflection_tool::{ReflectionApplyTool, ReflectionProposeTool};
use aivyx_channel::role_update_tool::RoleUpdateTool;
use aivyx_channel::schedule_tool::{
    ScheduleCreateTool, ScheduleDeleteTool, ScheduleListTool, ScheduleUpdateTool,
};
use aivyx_channel::telegram_daemon_frontend::{
    TelegramDaemonChannel, run_telegram_daemon_multi_session,
};
use aivyx_channel::turn_history_tool::TurnHistoryTool;
use aivyx_channel::webhook_tool::{WebhookCreateTool, WebhookDeleteTool, WebhookListTool};
use aivyx_channel::{
    ChannelKind, LocalChannel, SessionConfig, assemble_role_envelope, render_role_envelope,
    run_session,
};
use aivyx_config::ProviderKind;
use aivyx_config::{AivyxConfig, FieldSource, LoadOptions, ToolAllowlist};
use aivyx_core::tools::role_switch::{ChildAgentFactory, RoleSwitchTool};
use aivyx_core::{
    Agent, AgentId, AuditHook, CancellationToken, ConcreteAgent, FsDeleteToolConfig,
    FsMetadataToolConfig, FsReadToolConfig, FsWriteToolConfig, LlmPlanner, LlmPlannerConfig,
    ShellExecToolConfig, Tool, ToolRegistry, WebExtractTool, WebExtractToolConfig, WebFetchTool,
    WebFetchToolConfig, WebPostTool, WebPostToolConfig,
};
use aivyx_crypto::Argon2Params;
use aivyx_dataread::{
    DataCsvTool, DataPdfTool, DataPdfWriteTool, DataXlsxTool, DataXlsxWriteTool, ReaderSandbox,
};
use aivyx_llm::LlmProvider;
use aivyx_llm::openai::{DEFAULT_OLLAMA_BASE_URL, OpenAiConfig, OpenAiProvider};
use aivyx_memory::{
    Memory, MemoryForgetTool, MemoryReadTool, MemorySearchTool, MemoryWriteTool, RedbMemory,
};
use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};
use aivyx_telegram::transport::ReqwestTransport;
use aivyx_telegram::{TelegramSessionConfig, run_telegram_multi_session};

const PROMPT: &str = "> ";

/// Global static for CLI args after the --instance flag has been stripped.
/// Populated by main() before any other processing, and accessed via cli_args().
static CLI_ARGS: OnceLock<Vec<String>> = OnceLock::new();

/// A18 — set by the running daemon's `Lock` (through
/// `CardUnlockContext::relock_requested`). `main` reads it once `run()`
/// has returned, when every key it held has been dropped, and re-execs
/// the binary, which then starts locked.
static RELOCK_REQUESTED: OnceLock<Arc<std::sync::atomic::AtomicBool>> = OnceLock::new();

/// Get the CLI args with the --instance flag already stripped.
/// Must only be called after main() has initialized CLI_ARGS.
fn cli_args() -> Vec<String> {
    CLI_ARGS.get().expect("CLI_ARGS not initialized").clone()
}

/// Chapter Ensemble — a team member's own Ollama provider at its roster
/// `base_url`. 2.0 (local-only): `OllamaProvider::new` refuses a URL that
/// isn't local, which is the backstop for a roster read through the
/// unchecked `TeamConfig::load`. Blocking DNS: never call from async code: the
/// team mission driver assembles a team in `spawn_blocking`.
fn ollama_member_provider(url: &str) -> Result<Arc<dyn aivyx_llm::LlmProvider>, String> {
    let cfg = aivyx_llm::ollama::OllamaConfig::default_local().with_base_url(url.to_string());
    aivyx_llm::ollama::OllamaProvider::new(cfg)
        .map(|p| Arc::new(p) as Arc<dyn aivyx_llm::LlmProvider>)
        .map_err(|e| e.to_string())
}

/// Jan's server root for the OpenAI-compatible provider, which appends
/// `/v1/chat/completions` itself: the configured `[openai] base_url` or the
/// default `http://localhost:1337`, with a trailing `/v1` dropped. Jan's own
/// docs (and earlier Aivyx docs) give the API base as `…/1337/v1`, which
/// used to produce `/v1/v1/chat/completions`.
fn jan_base_url(configured: Option<String>) -> String {
    let base = configured.unwrap_or_else(|| "http://localhost:1337".to_string());
    let base = base.trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base).to_string()
}

/// `aivyx-broker`'s own documented default bind address, used when
/// `[broker] base_url` is unset. Shared by the `ProviderKind::Broker`
/// provider-construction arm and the config startup banner so the two
/// can't silently drift apart.
const DEFAULT_BROKER_BASE_URL: &str = "http://127.0.0.1:8899";

/// Lemonade Server's default base URL (the `/api` form discovery and
/// residency use too), when `[openai] base_url` is unset. Shared by the
/// `ProviderKind::Lemonade` provider-construction arm and the startup
/// banner.
const DEFAULT_LEMONADE_BASE_URL: &str = "http://127.0.0.1:13305/api";

/// The TOML config file the binary reads (and `init` writes): see
/// [`aivyx_config::resolve_config_path`] — `$AIVYX_PA_CONFIG_PATH`, else
/// `~/.config/aivyx-pa/aivyx-pa.toml` (never the working directory). A
/// missing file is silently ignored (env-only launches still work).
fn default_toml_path() -> PathBuf {
    aivyx_config::resolve_config_path()
}

/// Optional `(tool, required capability scope)` pair returned by a
/// registration-time trust gate — `build_shell_exec_for_channel`
/// (Phase 11) and `build_fs_delete_for_channel` (Phase 100). Aliased
/// to satisfy clippy's `type_complexity` lint and because the pair
/// has a specific meaning — "the gated tool the agent gets for this
/// channel, plus the canonical scope that lets it run; `None` if the
/// channel's trust tier does not receive the tool at all."
type GatedToolRegistration = Option<(Arc<dyn Tool>, Scope)>;

/// Build the `<root>/**` recursive-glob path qualifier for a canonical
/// sandbox root, collapsing any trailing slash so a root of `/` yields
/// `/**` (the match-everything glob) rather than the non-matching `//**`.
///
/// Chapter N: `access_level = full` resolves the sandbox root to `/`,
/// which is the only level that exercises this edge. The naive
/// `format!("{root}/**")` then produced `//**` — a `PathGlob` qualifier
/// whose leading `//` matches no real single-rooted path, so *every*
/// `fs.*` / `shell.exec` scope was silently denied and a "full"-access
/// agent could not touch a single file. Found live on the dogfood rig
/// (qwen3:8b called `fs.read` correctly; the held grant was the bug).
///
/// All five root-anchored grant sites (`fs.read` / `fs.write` /
/// `fs.metadata` / `shell.exec:cwd` / `fs.delete`) route through this so
/// the held grant string lines up with the `<base>:<lexically-resolved
/// path>` shape each tool's `required_scope` emits — which is itself
/// built from `Path` components and so never doubles the root slash.
fn rooted_glob(root: &std::path::Path) -> String {
    let s = root.display().to_string();
    format!("{}/**", s.trim_end_matches('/'))
}

/// Phase 11 Task 3 — registration-time trust-tier gate for
/// `shell.exec`.
///
/// This is the single site where the binary decides "does this
/// channel get the shell-execution tool?". `Local` (Trusted) yes,
/// `Telegram` (SemiTrusted) no. The gate is registration-time and
/// stricter than the turn loop's ceiling intersection: a
/// SemiTrusted audit chain never sees `shell.exec` mentioned, not
/// even as a denial, because the tool is simply absent from the
/// dispatch registry.
///
/// Returns `Ok(Some((tool, scope)))` if the channel receives
/// `shell.exec`, `Ok(None)` otherwise. The scope is the
/// capability the agent must hold to call the tool — it uses the
/// Phase 11 Task 3 `shell.exec:cwd:<canonical_root>/**` shape.
/// The factoring lives in a tiny free function (not inlined) so
/// `channel_kind_telegram_has_no_shell_exec` below can pin the
/// property with a real filesystem fixture without pulling the
/// rest of `run()`'s startup machinery.
fn build_shell_exec_for_channel(
    channel_kind: ChannelKind,
    fs_root: &std::path::Path,
    sensitive: std::sync::Arc<aivyx_core::sensitive_paths::SensitivePolicy>,
    confine_options: aivyx_core::ConfineOptions,
    confine_deny_paths: Vec<std::path::PathBuf>,
    confirm_destructive: bool,
    confirm_destructive_git: bool,
) -> Result<GatedToolRegistration, String> {
    match channel_kind {
        // Phase 135 — Voice runs in-process on the
        // operator's machine and shares the Local
        // (Trusted) tier posture. shell.exec is
        // registered identically.
        ChannelKind::Local | ChannelKind::Voice => {
            let shell = ShellExecToolConfig::new(fs_root.to_path_buf())
                // aivyx-confine — Landlock + seccomp-bpf process
                // confinement for every spawned command, on by default.
                // `confine_options` is the operator's `[sandbox]` posture
                // (fail-closed, every opt-out off unless explicitly set).
                .with_confine_options(confine_options)
                // Aivyx PA's own state, unreachable even when the root
                // covers $HOME (see `shell_confine_deny_paths`).
                .with_deny_paths(confine_deny_paths)
                // Docs and the init wizard promise destructive shell asks
                // first (audit P16): detected per command, see
                // `shell_destructive`.
                .with_confirm_destructive(confirm_destructive)
                .with_confirm_destructive_git(confirm_destructive_git)
                .build()
                .map_err(|e| format!("failed to build shell.exec tool: {e}"))?
                // Chapters Ward/Portcullis on shell.exec — refuse commands
                // that reference protected locations, closing the residual
                // where a shell routes around the fs-tool guards.
                .with_sensitive_policy(sensitive);
            let canonical_cwd_root = shell.cwd_root().to_path_buf();
            let scope = Scope::parse(&format!(
                "shell.exec:cwd:{}",
                rooted_glob(&canonical_cwd_root)
            ))
            .ok_or_else(|| {
                format!("canonical shell.exec cwd scope not parseable from {canonical_cwd_root:?}")
            })?;
            Ok(Some((Arc::new(shell) as Arc<dyn Tool>, scope)))
        }
        // Phase 107 + Phase 108 — Discord and Slack share the
        // SemiTrusted tier posture with Telegram. None of the
        // three remote adapters receives `shell.exec` at
        // registration time. Symmetric behavior keeps the
        // SemiTrusted audit chain free of shell.exec mentions
        // across every remote adapter.
        ChannelKind::Telegram
        | ChannelKind::Discord
        | ChannelKind::Slack
        | ChannelKind::Matrix
        | ChannelKind::Proton
        | ChannelKind::Signal => Ok(None),
    }
}

/// Phase 100 task 5 — registration-time trust-tier gate for
/// `fs.delete`.
///
/// `fs.delete` is destructive. Like `shell.exec` — and unlike the
/// read-only `fs.read` / `fs.write` / `fs.metadata`, which every
/// channel receives — it is registered for `Local` (Trusted)
/// channels only. A `Telegram` (SemiTrusted) dispatch registry
/// never contains `fs.delete`, so a SemiTrusted audit chain never
/// mentions it, not even as a denial. See PHASE_100.md Q3.
///
/// Returns `Ok(Some((tool, scope)))` for `Local`, `Ok(None)` for
/// `Telegram`. The scope is `fs.delete:<canonical_root>/**`,
/// anchored to the canonicalized sandbox root so it lines up
/// exactly with `FsDeleteTool::required_scope`.
fn build_fs_delete_for_channel(
    channel_kind: ChannelKind,
    fs_root: &std::path::Path,
    confirm_destructive: bool,
    sensitive_policy: &Arc<aivyx_core::sensitive_paths::SensitivePolicy>,
) -> Result<GatedToolRegistration, String> {
    match channel_kind {
        // Phase 135 — Voice shares the Local Trusted
        // tier; fs.delete is registered identically.
        ChannelKind::Local | ChannelKind::Voice => {
            let tool = FsDeleteToolConfig::new(fs_root.to_path_buf())
                .with_confirm_destructive(confirm_destructive)
                // Chapter Portcullis — same guard as fs.write: refuse to
                // delete secret + persistence locations even inside the
                // sandbox. Found missing 2026-07-07 (guard-coverage audit).
                .with_sensitive_policy(Arc::clone(sensitive_policy))
                .build()
                .map_err(|e| format!("failed to build fs.delete tool: {e}"))?;
            let canonical_root = tool.sandbox_root().to_path_buf();
            let scope = Scope::parse(&format!("fs.delete:{}", rooted_glob(&canonical_root)))
                .ok_or_else(|| {
                    format!(
                        "canonical fs.delete sandbox scope not parseable from {canonical_root:?}"
                    )
                })?;
            Ok(Some((Arc::new(tool) as Arc<dyn Tool>, scope)))
        }
        // Phase 107 + Phase 108 — Discord and Slack share the
        // SemiTrusted tier posture with Telegram for
        // destructive tool gating. A SemiTrusted dispatch
        // registry never contains `fs.delete` regardless of
        // which remote adapter is wired.
        ChannelKind::Telegram
        | ChannelKind::Discord
        | ChannelKind::Slack
        | ChannelKind::Matrix
        | ChannelKind::Proton
        | ChannelKind::Signal => Ok(None),
    }
}

/// Phase 12 Task 2 — registration-time gate for `web.fetch`.
///
/// Unlike `shell.exec`, `web.fetch` is registered for **both**
/// `Trusted` (Local) and `SemiTrusted` (Telegram) channels —
/// network reads are inside the SemiTrusted default ceiling
/// (see `CEILING_SEMITRUSTED` in `aivyx-capability`) and a
/// Telegram-attached `researcher` agent should be able to
/// fetch URLs. `Untrusted` and `Kernel` channels do not exist
/// in the binary's CLI surface today, so the function only
/// needs to discriminate the two `ChannelKind`s it knows
/// about — both get the tool.
///
/// Returns `Ok(Some(tool))`. A helper rather than inline
/// code for two reasons: (1) symmetry with
/// `build_shell_exec_for_channel` so future readers find the
/// tier-gate decisions together, and (2) so the
/// `channel_{local,telegram}_receives_web_fetch` tests below
/// can pin the property without re-constructing the whole
/// `run()` startup chain.
///
/// The function does not return a scope because Phase 12 ships
/// `web.fetch` with a **narrow** capability grant configured
/// per-role, not with a broad operator-held scope. The
/// registration helper's job is "construct the tool"; the
/// grants are decided by `aivyx-config` based on role.
fn build_web_fetch_for_channel(
    _channel_kind: ChannelKind,
    block_private: bool,
) -> Result<Arc<WebFetchTool>, String> {
    let tool = WebFetchToolConfig::new()
        .with_block_private(block_private)
        .build()
        .map_err(|e| format!("failed to build web.fetch tool: {e}"))?;
    Ok(Arc::new(tool))
}

/// Build `web.post` for the given channel kind.
///
/// Unlike `web.fetch`, `web.post` is **Trusted-only** — it requires
/// `net.post` which lives in `CEILING_TRUSTED` but not
/// `CEILING_SEMITRUSTED`. The helper still accepts `ChannelKind`
/// for consistency with the other `build_*_for_channel` helpers
/// and to give a future tier-gate hook point if needed.
fn build_web_post_for_channel(
    _channel_kind: ChannelKind,
    block_private: bool,
) -> Result<Arc<WebPostTool>, String> {
    let tool = WebPostToolConfig::new()
        .with_block_private(block_private)
        .build()
        .map_err(|e| format!("failed to build web.post tool: {e}"))?;
    Ok(Arc::new(tool))
}

/// Build `web.extract` for the given channel kind — Chapter Forge (FG.4).
///
/// Like `web.fetch` (and unlike `web.post`), `web.extract` is registered
/// for **both** `Trusted` and `SemiTrusted` channels: it reuses the
/// `net.fetch` scope, which lives in `CEILING_SEMITRUSTED`, so a
/// Telegram-attached researcher that can fetch a URL can also read it.
fn build_web_extract_for_channel(
    _channel_kind: ChannelKind,
    block_private: bool,
) -> Result<Arc<WebExtractTool>, String> {
    let tool = WebExtractToolConfig::new()
        .with_block_private(block_private)
        .build()
        .map_err(|e| format!("failed to build web.extract tool: {e}"))?;
    Ok(Arc::new(tool))
}

// Phase 13 Task 2's `assemble_role_envelope` walker lifted into
// `aivyx-channel/src/role_envelope.rs` in Phase 14 Task 1. The
// function is now reachable at `aivyx_channel::assemble_role_
// envelope` for every library-side caller (including the future
// `role.switch` tool from Phase 14 Tasks 2–3). The binary
// continues to call it through the re-export in the `use
// aivyx_channel::...` block above, so every production call site
// and the `tests::example_aivyx_toml_*` regression block below
// works unchanged. See `role_envelope.rs` for the doc-comment and
// `MAX_INHERITANCE_DEPTH` const that used to live here.

// Phase 13 Task 4's `--print-role` rendering helpers lived here
// as binary-private free functions until Phase 15 Task 3, which
// lifted `render_role_envelope` + the two private helpers
// `build_display_floor` and `drop_reason_for` into
// `aivyx-channel/src/role_render.rs` alongside the `ChannelKind`
// enum they take as a parameter. The renderer is now reachable as
// `aivyx_channel::render_role_envelope`, and its functional tests
// moved to `crates/aivyx-channel/tests/role_render_e2e.rs`. The
// parse-time `--print-role` CLI tests stay in `mod tests` below
// because they exercise `parse_cli_args`, which remains
// binary-private. See `role_render.rs` for the rendered-output
// structure and per-section teaching commentary.

fn main() -> ExitCode {
    // Parse and strip --instance flag at the very top, before any thread or
    // runtime starts. std::env::set_var is unsafe in edition 2024.
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let (instance_name, stripped_args) = match split_instance_flag(&raw) {
        Ok((name, args)) => (name, args),
        Err(e) => {
            eprintln!("aivyx-pa: {e}");
            return ExitCode::FAILURE;
        }
    };

    // Set the instance env var if explicitly provided, otherwise validate existing.
    if let Some(name) = instance_name {
        // SAFETY: Called at the very start of main(), before any thread or
        // async runtime exists. No other thread can be reading this env var yet.
        unsafe { std::env::set_var(aivyx_instance::ENV_INSTANCE, &name) }
    } else {
        // Validate any existing AIVYX_PA_INSTANCE env var.
        if let Err(e) = aivyx_instance::InstanceName::from_env() {
            eprintln!("aivyx-pa: {e}");
            return ExitCode::FAILURE;
        }
    }

    // Store stripped args in the static for use by parse_cli_args().
    let _ = CLI_ARGS.set(stripped_args.clone());

    // A ./aivyx-pa.toml in the current directory is no longer read implicitly.
    {
        let has_override = std::env::var_os(aivyx_config::ENV_CONFIG_PATH)
            .is_some_and(|v| !v.is_empty());
        let local = std::path::Path::new(aivyx_config::CONFIG_FILE_NAME).exists();
        if let Some(notice) = local_config_notice(has_override, local) {
            eprintln!("{notice}");
        }
    }

    match run() {
        Ok(()) => {
            // A18 — `Lock`: `run()` has returned, so its master key, store
            // (with every subkey) and chain-key arrays are dropped. Re-exec
            // in place: the same pid, so the service manager sees no
            // restart, and the new image starts locked.
            if RELOCK_REQUESTED
                .get()
                .is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst))
            {
                return relock_reexec();
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("aivyx-pa: {}", help::with_help_hint(e, &stripped_args));
            ExitCode::FAILURE
        }
    }
}

/// A18 — replace this process with a fresh `aivyx-pa` run with the same
/// arguments (and the same environment, so the same instance). Returns only
/// when `exec` fails; the failure exit then lets the service manager's
/// `Restart=on-failure` start it again, locked.
fn relock_reexec() -> ExitCode {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        eprintln!("aivyx-pa: PA is locked; restarting locked");
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => {
                eprintln!("aivyx-pa: relock: can't find this binary: {e}");
                return ExitCode::FAILURE;
            }
        };
        let err = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .exec();
        eprintln!("aivyx-pa: relock: re-exec failed: {err}");
    }
    ExitCode::FAILURE
}

fn run() -> Result<(), String> {
    let CliArgs {
        mode,
        channel: channel_kind,
        role: role_override,
        no_daemon,
        mcp_servers: cli_mcp_servers,
        mcp_sse_servers: cli_mcp_sse_servers,
        provider: cli_provider,
        web_ui_port: cli_web_ui_port,
    } = parse_cli_args()?;

    // ---- Phase 61: --version short-circuit -----------------------------
    // Prints `aivyx-pa <CARGO_PKG_VERSION>` to stdout and exits 0. Runs
    // before every other dispatch path so the probe never touches the
    // config loader, the storage layer, or the daemon socket — the
    // installer smoke test must succeed on a host with no config and
    // no running daemon.
    if mode == CliMode::Version {
        println!("aivyx-pa {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    // ---- Spec A3 (First-Run Coherence): real --help ---------------------
    // Same posture as --version above — no config, no store, no daemon.
    if let CliMode::Help(target) = &mode {
        let rendered = match target {
            None => help::render_top_level_help(),
            Some(name) => help::command_help(name)
                .map(help::render_command_help)
                .unwrap_or_else(|| unreachable!("parser only reaches Help(Some) for a table hit")),
        };
        print!("{rendered}");
        return Ok(());
    }

    // A killed aivyx-pa must not leave its commands running (see
    // `exit_signals`). `daemon run` installs its own, graceful handler;
    // `team run` runs tools in-process with no Ctrl-C handler of its own.
    if mode != CliMode::DaemonRun {
        exit_signals::spawn_exit_on_signal(matches!(
            mode,
            CliMode::Team(TeamSubcommand::Run { .. })
        ));
    }

    // ---- Chapter Belay: service install / uninstall --------------------
    // Pure filesystem + `systemctl`/`loginctl` shell-outs — no socket, no
    // runtime, no store. Handled before everything heavier.
    if let CliMode::DaemonInstall { web_ui, start } = mode {
        return daemon_service::run_install(web_ui, start);
    }
    if matches!(mode, CliMode::DaemonUninstall) {
        return daemon_service::run_uninstall();
    }

    // ---- Lightweight daemon management subcommands ----------------------
    // These need only the socket path — no API key, no config, no store.
    // A minimal tokio runtime is spun up just for the IPC round-trip.
    if matches!(mode, CliMode::DaemonStatus | CliMode::DaemonStop) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(run_daemon_management(mode));
    }

    // ---- Chapter H follow-on: one-shot headless turn ------------------
    // Like daemon management, this only needs the socket + a small
    // runtime — the running daemon holds the provider, config, store, and
    // capability stack. No in-process fallback: headless relies on the
    // daemon's gate interception (H.2/H.5).
    if let CliMode::Headless(task) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        // Chapter Wire — no task = the piped-stdin multi-turn session.
        return match task {
            Some(task) => rt.block_on(headless::run_headless(&task)),
            None => rt.block_on(headless::run_headless_stdin()),
        };
    }

    // ---- Phase 44: interactive init wizard ----------------------------
    // Like daemon management, init needs only a small runtime (for async
    // Ollama detection) and no config/store/API key.
    if let CliMode::Init(init_mode) = &mode {
        match init_mode {
            InitMode::ListTemplates => {
                // No tokio runtime needed — pure filesystem +
                // string operations.
                let templates = init_templates::list_templates();
                print!("{}", init_templates::render_template_list(&templates));
                return Ok(());
            }
            InitMode::Interactive => {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
                return rt.block_on(init::run_init_wizard(None));
            }
            InitMode::InteractiveFromTemplate { template_name } => {
                let template = init_templates::load_template(template_name)?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
                return rt.block_on(init::run_init_wizard(Some(&template)));
            }
        }
    }

    // ---- Named instances ---------------------------------------------------
    if let CliMode::Instances(ref cmd) = mode {
        if let InstancesCmd::Create(name) = cmd {
            // `create` runs the setup wizard *for the new instance*, so select
            // it as this process's instance first.
            // SAFETY: no runtime or other thread exists yet in this process
            // (the tokio runtime is built just below), so nothing can be
            // reading the environment concurrently.
            unsafe { std::env::set_var(aivyx_instance::ENV_INSTANCE, name.as_str()) }
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async {
            match cmd {
                InstancesCmd::List => instances::run_list().await,
                InstancesCmd::Create(name) => instances::run_create(name).await,
                InstancesCmd::Remove(name) => instances::run_remove(name).await,
            }
        });
    }

    // ---- Config packs: `pack install` makes a new agent -------------------
    // A config pack (format 2) installs as a new named instance through the
    // setup wizard, so — like `instances create` — select that instance
    // before anything else runs. Tool packs fall through to `run_pack`.
    if let CliMode::Pack(PackSubcommand::Install { ref file }) = mode {
        let selected = aivyx_instance::InstanceName::from_env()?;
        if let Some(name) = pack::config_pack_target(std::path::Path::new(file), &selected)? {
            // SAFETY: no runtime or other thread exists yet in this process
            // (the tokio runtime is built just below), so nothing can be
            // reading the environment concurrently.
            unsafe { std::env::set_var(aivyx_instance::ENV_INSTANCE, name.as_str()) }
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
            return rt.block_on(pack::run_config_install(std::path::Path::new(file)));
        }
    }

    // ---- Phase 182: guided credential onboarding ------------------------
    // Like init, `connect` needs only a minimal runtime — it writes a
    // per-tool-process config.toml and shells out to the service's
    // `auth init`. No config/store/API key.
    if let CliMode::Connect(ref service) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(connect::run_connect(service.as_deref()));
    }

    // ---- Phase 46: bundled MCP server -----------------------------------
    // Like init, the MCP server needs only a minimal runtime and no
    // config/store/API key — it reads from stdin and writes to stdout.
    if let CliMode::McpServer(ref name) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(mcp_server::run_mcp_server(name));
    }

    // ---- Phase 185: terminal UI (Chapter I #1) -------------------------
    // The TUI is a frontend client over the daemon IPC, exactly like
    // the REPL — it needs only a tokio runtime + the socket path; the
    // daemon owns the agent, provider, config, and audit, and is
    // auto-spawned if not already running. A multi-thread runtime is
    // used because the event loop drives a blocking key-poll on the
    // blocking pool concurrently with the daemon turn future. Opt-in;
    // the REPL stays the default and the non-TTY / scripting path.
    if let CliMode::Tui { theme } = mode {
        let socket_path = default_socket_path()?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(aivyx_tui::run(socket_path, role_override.clone(), theme));
    }

    // ---- Phase 58: profile inspection / edit (PRODUCT.md P13) ----------
    // The profile subcommands are synchronous file operations — no
    // tokio runtime, no daemon dispatch, no API key required. `show`
    // reads `aivyx-pa.toml` and prints the resolved Profile to stdout
    // (Q3(a)); `edit` opens `$EDITOR` against the `[profile]` section
    // (Q2(a), wired in Task 3).
    if let CliMode::Profile(sub) = mode {
        return match sub {
            ProfileSubcommand::Show => profile::run_profile_show(),
            ProfileSubcommand::Edit => profile::run_profile_edit(),
            ProfileSubcommand::ApplyHint { proposal_id, yes } => {
                // Phase 119 Task 4 — daemon IPC, hence a minimal
                // tokio runtime (matches the persona subcommand
                // dispatch pattern in this binary).
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("failed to start runtime: {e}"))?;
                runtime.block_on(profile::run_profile_apply_hint(&proposal_id, yes))
            }
        };
    }

    // ---- Chapter N: access-level Settings command ----------------------
    // Synchronous file operations — no tokio runtime, no daemon, no
    // passphrase. `show` reads the resolved level + reach; `set` rewrites
    // the `[access]` section of `aivyx-pa.toml`.
    if let CliMode::Access(sub) = mode {
        return match sub {
            AccessSubcommand::Show => access::run_access_show(),
            AccessSubcommand::Set { level, root, yes } => access::run_access_set(level, root, yes),
        };
    }

    // ---- Chapter Reins: autonomy-dial Settings command -----------------
    if let CliMode::Autonomy(sub) = mode {
        return match sub {
            AutonomySubcommand::Show => autonomy::run_autonomy_show(),
            AutonomySubcommand::Set { level, yes } => autonomy::run_autonomy_set(level, yes),
        };
    }

    // ---- Chapter O: agent-workspace visibility command -----------------
    if let CliMode::Workspace(sub) = mode {
        return match sub {
            WorkspaceSubcommand::Path => workspace::run_workspace_path(),
            WorkspaceSubcommand::Ls(p) => workspace::run_workspace_ls(p.as_deref()),
            WorkspaceSubcommand::Cat(p) => workspace::run_workspace_cat(&p),
        };
    }

    // ---- Chapter P: first-run health check -----------------------------
    // Async (it runs a live test generation), but no daemon/passphrase —
    // a minimal current-thread runtime, like the persona/profile commands.
    // First-run coherence A2 — `aivyx-pa studio [--token]`: the Studio
    // sign-in link for this config. Sync, no daemon / passphrase.
    if let CliMode::Studio { token_only } = mode {
        return doctor::run_studio(token_only);
    }

    // `aivyx-pa tool-programs [list|install]`: the tool programs (pre-launch audit
    // S2). No daemon / passphrase.
    if let CliMode::ToolPrograms(args) = mode {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to start runtime: {e}"))?;
        return runtime.block_on(tools_install::run(&args));
    }

    if let CliMode::Doctor = mode {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to start runtime: {e}"))?;
        return runtime.block_on(doctor::run_doctor());
    }

    // Chapter Keyring — manage the master passphrase in the OS credential
    // store. Pure sync, no daemon / storage / tokio.
    if let CliMode::Keyring(sub) = mode {
        return run_keyring(sub);
    }

    // A18 — card / unlock / lock: the daemon socket, or the card file; no
    // config, no store (except `card add` with no daemon, which checks the
    // passphrase itself).
    if matches!(mode, CliMode::Card(_) | CliMode::Unlock { .. } | CliMode::Lock) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        let socket = default_socket_path()?;
        return match mode {
            CliMode::Card(sub) => rt.block_on(card::run_card(sub, &socket)),
            CliMode::Unlock { card, passphrase } => {
                rt.block_on(card::run_unlock(card, passphrase, &socket))
            }
            _ => rt.block_on(card::run_lock(&socket)),
        };
    }

    // ---- Phase 119 Task 5: role import (PRODUCT.md P9 + P13) ---------
    if let CliMode::Role(sub) = mode {
        return match sub {
            RoleSubcommand::Import {
                proposal_id,
                yes,
                force,
            } => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("failed to start runtime: {e}"))?;
                runtime.block_on(role::run_role_import(&proposal_id, yes, force))
            }
        };
    }

    // ---- Phase 119 Task 6: tool-relevance dump (Phase 116 deferral) --
    if let CliMode::ToolRelevance(sub) = mode {
        return match sub {
            ToolRelevanceSubcommand::Dump { keyword_key_filter } => {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("failed to start runtime: {e}"))?;
                runtime.block_on(tool_relevance::run_tool_relevance_dump(
                    keyword_key_filter.as_deref(),
                ))
            }
        };
    }

    // ---- Phase 60: persona inspection / revert (PRODUCT.md P14) --------
    // All three persona subcommands talk to the running daemon over
    // IPC (the chain lives in encrypted storage; routing through the
    // daemon avoids duplicating the master-key unlock path here and
    // keeps the runtime state in sync after revert). A minimal tokio
    // runtime is spun up just for the IPC round-trip.
    if let CliMode::Persona(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move {
            match sub {
                PersonaSubcommand::Show => persona::run_persona_show().await,
                PersonaSubcommand::List { filter } => {
                    let prefix_filter = match filter {
                        PersonaListFilter::All => persona::PersonaListPrefix::All,
                        PersonaListFilter::AutoOnly => persona::PersonaListPrefix::AutoOnly,
                        PersonaListFilter::ManualOnly => persona::PersonaListPrefix::ManualOnly,
                    };
                    persona::run_persona_list(prefix_filter).await
                }
                PersonaSubcommand::Revert { target_delta_id } => {
                    persona::run_persona_revert(&target_delta_id).await
                }
                PersonaSubcommand::Proposals(sub) => match sub {
                    ProposalsSubcommand::List { status } => {
                        persona::run_persona_proposals_list(&status).await
                    }
                    ProposalsSubcommand::Show { proposal_id } => {
                        persona::run_persona_proposals_show(&proposal_id).await
                    }
                    ProposalsSubcommand::Approve { proposal_id } => {
                        persona::run_persona_proposals_approve(&proposal_id).await
                    }
                    ProposalsSubcommand::Reject {
                        proposal_id,
                        reason,
                    } => {
                        persona::run_persona_proposals_reject(&proposal_id, reason.as_deref()).await
                    }
                },
                PersonaSubcommand::Conflicts => persona::run_persona_conflicts().await,
                PersonaSubcommand::Resolve { id, remove } => {
                    persona::run_persona_resolve(&id, remove).await
                }
                PersonaSubcommand::Dismiss { id } => persona::run_persona_dismiss(&id).await,
            }
        });
    }

    // ---- Chapter Tutor: `aivyx-pa skills <teach|update|forget>` -----
    if let CliMode::Skills(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move {
            match sub {
                SkillsSubcommand::Teach {
                    name,
                    trigger,
                    procedure,
                } => skills::run_skills_teach(&name, &trigger, &procedure).await,
                SkillsSubcommand::Update {
                    name,
                    trigger,
                    procedure,
                } => {
                    skills::run_skills_update(&name, trigger.as_deref(), procedure.as_deref()).await
                }
                SkillsSubcommand::Forget { name } => skills::run_skills_forget(&name).await,
            }
        });
    }

    // ---- Phase 73: notify history subcommand --------------------
    // IPC-backed; the audit chain lives in encrypted storage and
    // is fetched via the daemon's ListNotificationHistory query.
    if let CliMode::Notify(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move {
            match sub {
                NotifySubcommand::History { target, limit } => {
                    notify::run_notify_history(target.as_deref(), limit).await
                }
            }
        });
    }

    // ---- Phase 74: memory subcommand ----------------------------
    // IPC-backed; the substrate lives in encrypted storage and is
    // reached via the daemon's memory queries.
    if let CliMode::Memory(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move {
            match sub {
                MemorySubcommand::List => memory::run_memory_list().await,
                MemorySubcommand::Show { topic, limit } => {
                    memory::run_memory_show(&topic, limit).await
                }
                MemorySubcommand::Search {
                    query,
                    limit,
                    semantic,
                } => memory::run_memory_search(&query, limit, semantic).await,
                MemorySubcommand::Evict { topic, yes } => {
                    memory::run_memory_evict(&topic, yes).await
                }
                MemorySubcommand::Wiki { topic } => memory::run_memory_wiki(topic).await,
                MemorySubcommand::Graph { entity } => memory::run_memory_graph(entity).await,
                MemorySubcommand::Conflicts => memory::run_memory_conflicts().await,
                MemorySubcommand::Resolve { topic, archive } => {
                    memory::run_memory_resolve(&topic, archive).await
                }
                MemorySubcommand::Dismiss { id } => memory::run_memory_dismiss(&id).await,
            }
        });
    }

    // Phase 78 — `aivyx-pa learning`: read-only window into the
    // self-learning loop. IPC-backed; terminal parity with the
    // Web UI Learning pane.
    // Model routing Part 3b — `aivyx-pa routing allow-shared <session>`:
    // talks to the running daemon (no passphrase, no store).
    if let CliMode::Routing(RoutingSubcommand::AllowShared { session, via_alias }) = &mode {
        if *via_alias {
            eprintln!("`aivyx-pa routing allow-cloud` is now `aivyx-pa routing allow-shared`.");
        }
        let session = session.clone();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { routing::run_allow_shared(&session).await });
    }
    if let CliMode::Learning { window_secs } = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { learning::run_learning(window_secs).await });
    }
    if let CliMode::Board(cmd) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { board::run_board(cmd).await });
    }
    if let CliMode::Secret(cmd) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { secret::run_secret(cmd).await });
    }
    if let CliMode::Notes(cmd) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { notes::run_notes(cmd).await });
    }
    if let CliMode::Playbook(cmd) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { playbook::run_playbook(cmd).await });
    }
    if let CliMode::Review(cmd) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { review::run_review(cmd).await });
    }

    // Phase 173 — `aivyx-pa loop <subcommand>`: autonomous loop
    // control. IPC-backed; same minimal-runtime shape as
    // `learning`.
    // Chapter Freight — `aivyx-pa pack` is fully offline (no daemon, no
    // runtime): keygen/build/inspect/install operate on files + config.
    if let CliMode::Pack(sub) = mode {
        return pack::run_pack(sub);
    }

    if let CliMode::Loop(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { loop_cli::run_loop(sub).await });
    }

    // Phase 102 — `aivyx-pa tool-programs`: read-only tool-observability
    // view. IPC-backed; same daemon-query shape as `learning`.
    if let CliMode::Tools { window_secs } = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move { tools::run_tools(window_secs).await });
    }

    // Phase 103 — `aivyx-pa tool init <path>`: scaffold a starter
    // Rust tool-process project at the target path. Pure sync fs
    // work, so it skips the tokio runtime the IPC subcommands need.
    if let CliMode::Tool(ToolSubcommand::Init { path, force }) = mode {
        return tool_init::run_tool_init(&path, force);
    }

    // Phase 106 — `aivyx-pa mcp recipes [<name>]`: print the
    // curated MCP recipes catalog (or one recipe's worked
    // snippet). Pure stdout emission — no storage, no daemon,
    // no tokio runtime.
    if let CliMode::Mcp(McpSubcommand::Recipes { name }) = mode {
        return run_mcp_recipes(name.as_deref());
    }

    // Chapter Conduit (CD.3) — `aivyx-pa mcp status`. Pure stdout, reads the
    // snapshot the daemon wrote at its last start; no provider/store/daemon.
    if let CliMode::Mcp(McpSubcommand::Status) = mode {
        return run_mcp_status();
    }

    // Chapter J — `aivyx-pa team roster`: render the installed team. Pure
    // stdout, no storage/provider/daemon (like `mcp recipes`). `team run`
    // takes the run_async path below — it needs the live provider + audit.
    if let CliMode::Team(TeamSubcommand::Roster { config }) = &mode {
        return team::run_roster(config.as_deref());
    }

    // Chapter Roster (RO.4) — `aivyx-pa team init`: write a starter team config
    // file (default Nonagon or a pack). Offline, like `roster` (no daemon).
    if let CliMode::Team(TeamSubcommand::Init { pack, out, force }) = &mode {
        return team::run_init(pack.as_deref(), out.as_deref(), *force);
    }

    // Chapter L (L.5b) — `aivyx-pa team start|list|status|approve|reject`: the
    // daemon-run mission control surface. IPC-backed, same minimal-runtime
    // shape as `loop` / `tools` — no provider, no in-process assembly.
    if let CliMode::Team(sub) = &mode {
        if sub.is_daemon_verb() {
            let sub = sub.clone();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
            return rt.block_on(async move { team_cli::run_team_daemon(sub).await });
        }
    }

    // ---- Phase 64: identity export/import (Persona Phase 3) -----
    // Daemon-IPC-backed for the Persona half; reads aivyx-pa.toml
    // directly for the Profile half. Same minimal-runtime pattern
    // as the persona subcommands above.
    if let CliMode::Identity(sub) = mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async move {
            match sub {
                IdentitySubcommand::Export { path } => identity::run_identity_export(&path).await,
                IdentitySubcommand::Import { path, force } => {
                    identity::run_identity_import(&path, force).await
                }
            }
        });
    }

    // ---- Chapter Passport Task 8: hardware-backed federation identity --
    // Synchronous, local hardware I/O — no daemon, no tokio runtime, same
    // shape as the Access/Autonomy Settings commands above. Gated behind
    // the `yubikey` Cargo feature (off by default — see `aivyx-cli`'s
    // `Cargo.toml`); parsing above always recognizes the subcommand so a
    // contributor who forgot the feature gets an actionable message
    // instead of a bare "unrecognized command".
    if let CliMode::Federation(sub) = mode {
        return match sub {
            // A19 (FED.3): every build.
            FederationSubcommand::Net(cmd) => federation_peer::run(cmd),
            #[cfg(feature = "yubikey")]
            FederationSubcommand::YubikeyInit {
                instance_id,
                key_binding_path,
                card_serial,
                overwrite_existing_key,
            } => federation::run_yubikey_init(
                &instance_id,
                &key_binding_path,
                card_serial.as_deref(),
                overwrite_existing_key,
            ),
            #[cfg(not(feature = "yubikey"))]
            FederationSubcommand::YubikeyInit { .. } => Err(
                "aivyx-pa federation: this binary was built without the `yubikey` feature \
                 (hardware-backed federation identity via a YubiKey's OpenPGP card applet). \
                 Rebuild with `cargo build -p aivyx-cli --features yubikey` (requires \
                 `pcscd`/libpcsclite available locally to build `pcsc-sys`). See \
                 docs/INSTALL.md's YubiKey section for the full requirements."
                    .to_string(),
            ),
        };
    }

    let verify_only = mode == CliMode::VerifyOnly;
    let print_role = match &mode {
        CliMode::PrintRole(name) => Some(name.clone()),
        _ => None,
    };
    // Phase 105 — `aivyx-pa audit export` carries the same
    // cold-start posture as `--verify-only`: no session, no
    // sandbox, no API key required. The dispatch lands after
    // storage open below; the params are extracted here so the
    // load-options + sandbox-mkdir guards downstream can branch
    // off the same flag without rebuilding the match.
    let audit_export_params: Option<(Option<u64>, Option<usize>, Option<String>)> = match &mode {
        CliMode::Audit(AuditSubcommand::Export {
            from,
            limit,
            event_type,
        }) => Some((*from, *limit, event_type.clone())),
        _ => None,
    };
    let audit_export_mode = audit_export_params.is_some();
    // Chapter K — `aivyx-pa cost` shares the same offline cold-start posture
    // (no session / sandbox / API key); it dispatches after storage open.
    let cost_today: Option<bool> = match &mode {
        CliMode::Cost { today } => Some(*today),
        _ => None,
    };
    // Model routing Part 3a — `aivyx-pa routing explain` scans the chain for
    // `ModelRouted` entries, so it shares `cost`'s offline cold-start posture
    // (folded into `cost_mode` for the no-API-key / no-sandbox / no-store
    // guards below) and dispatches after storage open. `routing status`
    // needs no store at all: it dispatches right after config load.
    let routing_explain_limit: Option<usize> = match &mode {
        CliMode::Routing(RoutingSubcommand::Explain { limit }) => Some(*limit),
        _ => None,
    };
    let routing_status_mode = matches!(mode, CliMode::Routing(RoutingSubcommand::Status));
    let cost_mode = cost_today.is_some() || routing_explain_limit.is_some();

    // ---- Config -------------------------------------------------------
    // Phase 9 Task 3 — the whole "read ten env vars by hand" block that
    // Phases 3 through 8 accreted is now a single call into
    // `aivyx_config::AivyxConfig::load_from_env_and_toml`. Env vars
    // keep their Phase 8 names (operators re-exporting them need no
    // change), and a new optional `./aivyx-pa.toml` file lives between
    // env and the encrypted store in the fall-through chain.
    //
    // `require_*` flags are derived from the CLI-arg decisions so the
    // validator's error messages land at the right point: verify-only
    // does not need a model server, so the loader does not demand
    // one; `--channel telegram` does need `AIVYX_PA_TELEGRAM_TOKEN`, so a
    // missing token surfaces as a clean `ConfigError::Missing` instead
    // of a Frankenstein "invalid request" on the first HTTP call.
    // `--print-role` is a debug exit mode that should not require
    // any of the secret-bearing fields. `--verify-only` already
    // gets the same treatment for `require_api_key`; `--print-role`
    // additionally relaxes `require_telegram_token` because the
    // print path never opens a telegram connection regardless of
    // `--channel`.
    let print_role_mode = print_role.is_some();
    let load_opts = LoadOptions {
        toml_path: Some(default_toml_path()),
        // Phase 105 — `aivyx-pa audit export` shares `--verify-only`'s
        // posture: cold-start storage open via passphrase, no
        // session opened, no provider call made. No API key
        // required, regardless of `--channel`.
        require_api_key: !verify_only
            && !print_role_mode
            && !audit_export_mode
            && !cost_mode
            && !routing_status_mode
            && mode_needs_api_key(&mode),
        require_telegram_token: matches!(channel_kind, ChannelKind::Telegram) && !print_role_mode,
        // Phase 107 — mirrors the Telegram check for the
        // Discord adapter. `--print-role` does not open a
        // Discord connection regardless of `--channel`, so
        // the print path relaxes this just like Telegram.
        require_discord_token: matches!(channel_kind, ChannelKind::Discord) && !print_role_mode,
        // Phase 108 — same shape for the Slack adapter. Socket
        // Mode needs both bot_token + app_token; validate
        // surfaces whichever is missing as a `Missing` error.
        require_slack_tokens: matches!(channel_kind, ChannelKind::Slack) && !print_role_mode,
        // Phase 11 Task 4 — `--role <name>` is now the highest-
        // priority source. `parse_cli_args` turns the flag into
        // `role_override`, which `aivyx-config`'s resolver honors
        // above `AIVYX_PA_ROLE` / TOML / `"default"`. A `None` here
        // means "no flag was passed — fall through to env/TOML."
        //
        // For `--print-role`, the print-role name *is* the active
        // role for the load: this is the cleanest way to surface a
        // typo'd name as `UnknownRole` with the candidate list at
        // load time, instead of either fabricating a synthetic
        // "default" expectation that may not exist in the config or
        // letting the print branch hit a `roles.get(name)` with no
        // helpful error context. The trade-off: the print branch
        // never starts a session, so "active role" here is purely a
        // load-time validation hook, not a runtime behavior.
        role_override: print_role.clone().or(role_override),
    };
    let mut config = AivyxConfig::load_from_env_and_toml(&load_opts)?;

    if let Some(kind) = cli_provider {
        // The load check for `provider = "openai"` without a base URL ran
        // against the file's provider, not this flag: apply it now, with the
        // same error.
        if kind == ProviderKind::OpenAi && config.openai_base_url.is_none() {
            return Err(aivyx_config::ConfigError::Invalid {
                field: "openai.base_url",
                reason: aivyx_config::OPENAI_NEEDS_BASE_URL.to_string(),
            }
            .into());
        }
        config.provider = aivyx_config::Sourced::new(kind, aivyx_config::FieldSource::Env);
    }

    // Phase 13 Task 4 — `--print-role` exit branch. Lands here,
    // *before* `mkdir fs_root`, master-key derivation, store open,
    // and runtime build. None of those are needed to render an
    // envelope; skipping them keeps `--print-role` fast, free of
    // passphrase prompts, and free of filesystem side effects (no
    // sandbox dir creation, no store file creation). The
    // `print_role` Option holds the requested role name.
    if let Some(name) = print_role {
        let rendered = render_role_envelope(&name, &config, channel_kind)?;
        print!("{rendered}");
        return Ok(());
    }

    // `aivyx-pa connect proton`: needs the config ([proton]) but no
    // passphrase, store or daemon — it talks only to Proton Mail Bridge and
    // writes the instance's `tool-processes/proton/credentials.toml`.
    if mode == CliMode::ProtonConnect {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(proton_cli::run_connect(&config));
    }

    // `aivyx-pa connect signal` / `signal verify`: need the config
    // ([signal]) but no passphrase, store or daemon — they talk only to the
    // operator's signal-cli daemon.
    if matches!(mode, CliMode::SignalConnect | CliMode::SignalVerify) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return if mode == CliMode::SignalConnect {
            rt.block_on(signal_cli::run_connect(&config))
        } else {
            rt.block_on(signal_cli::run_verify(&config))
        };
    }

    // Model routing Part 3a — `aivyx-pa routing status`. Like
    // `--print-role`, it needs no passphrase, store, or sandbox: it runs
    // the daemon's startup discovery + merge against `[routing]` and prints
    // the candidates. No daemon is contacted.
    if routing_status_mode {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        let access = routing::SharedAccess {
            escalation: config.routing_escalation.clone(),
            classifier: config.routing_classifier.clone(),
            ..routing::SharedAccess::default()
        };
        return rt.block_on(routing::run_routing_status(
            config.routing.as_ref(),
            &access,
            config.provider.value,
            routing::configured_backend_url(
                config.provider.value,
                config.openai_base_url.as_ref().map(|s| s.value.as_str()),
                config.broker_base_url.as_deref(),
            ),
            &config.model.value,
            routing::default_residency(
                config.provider.value,
                config.openai_base_url.as_ref().map(|s| s.value.as_str()),
                config
                    .broker_base_url
                    .as_deref()
                    .unwrap_or(DEFAULT_BROKER_BASE_URL),
            ),
        ));
    }

    // Resolve the encrypted store path early — needed both for the
    // pre-flight check immediately below and the mkdir further down.
    let storage_path = config.storage_path.value.clone();

    // First-launch store safety — before touching disk at all, catch
    // the case where nothing has ever configured this install: no
    // store exists yet at the target path. For the default chat path,
    // that's paired with "and config.validate() would fail anyway"; for
    // the 3 diagnostic modes (verify_only/audit_export/cost), store-
    // absence alone is the trigger, since they never require an API key
    // and validate() can never catch "nothing configured" for them (see
    // early_validate_message). Moving validation this early is only
    // safe when the store doesn't exist yet — an *existing* store can
    // still supply a missing secret via `hydrate_secrets_from_store`
    // further down, so this whole check is skipped once a prior store
    // is on disk (the unchanged order further down handles that case,
    // exactly as before this branch).
    if should_early_validate(&storage_path) {
        let config_toml = load_opts.toml_path.clone().unwrap_or_default();
        let validation_result = early_validate_message(
            verify_only,
            audit_export_mode,
            cost_mode,
            &storage_path,
            (!config_toml.exists()).then_some(config_toml.as_path()),
            || config.validate(&load_opts),
        );
        if let Err(e) = validation_result {
            let is_tty = io::stdin().is_terminal();
            let (early_print, fail_message) = early_validate_fail_output(is_tty, e);
            if let Some(msg) = early_print {
                eprintln!("aivyx-pa: {msg}");
            }
            let stdin = io::stdin();
            let mut reader = stdin.lock();
            let mut stderr_writer = io::stderr();
            match init::decide_unconfigured_first_run(is_tty, &mut reader, &mut stderr_writer)? {
                init::UnconfiguredFirstRunDecision::RunWizardInline => {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
                    rt.block_on(init::run_init_wizard(None))?;
                    eprintln!("\nNow run `aivyx-pa` again to start.");
                    return Ok(());
                }
                init::UnconfiguredFirstRunDecision::Fail => {
                    return Err(fail_message);
                }
            }
        }
    }

    // Sandbox root: create the directory if it does not exist so a
    // fresh install "just works" the same way Phase 4 promised. The
    // config layer returns a `PathBuf` with source provenance; we do
    // not mkdir inside the config layer because "create side effects
    // on load" is exactly the ambient-behavior trap the
    // AGENTS.md-equivalent hygiene rules in this repo try to avoid.
    //
    // Verify-only mode skips this — no session, no tools, no sandbox.
    // Phase 105 — audit-export shares the same skip: no fs sandbox
    // is touched by a read-only chain dump.
    if !verify_only && !audit_export_mode && !cost_mode {
        let root = &config.fs_root.value;
        std::fs::create_dir_all(root)
            .map_err(|e| format!("failed to create fs sandbox root {root:?}: {e}"))?;
    }

    // Storage path's sidecar salt file. `storage_path` itself was
    // already resolved above.
    if let Some(parent) = storage_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create storage parent directory {parent:?}: {e}"))?;
    }
    // R2: refuse an instance laid out by a newer aivyx-pa before touching
    // its store, and record the layout version of one from before the file
    // (`--verify-only` only reads: a missing file already means 1).
    if let Ok(paths) = aivyx_instance::InstancePaths::current() {
        if paths.layout_version_file().is_some() {
            if verify_only {
                paths.check_layout_version()?;
            } else if let Some(warning) = paths.ensure_layout_version()? {
                eprintln!("aivyx-pa: warning: {warning}");
            }
        }
    }
    let salt_path = salt_path_for(&storage_path);

    // ---- Master key ---------------------------------------------------
    // Argon2id over a passphrase, using the sidecar salt file
    // (generated on first run, persisted plaintext — salts are not
    // secret per Argon2id design). Raw passphrase bytes never leave
    // `derive_master_key`; we get back a zero-on-drop `MasterKey`.
    //
    // Source selection policy — binary decides, module just honors
    // the enum:
    //
    // 1. `aivyx-config` already supplied a passphrase (env or TOML)
    //    → `Env`. This is the systemd / launchd / scripted path and
    //    must stay the first-checked branch so deployments don't
    //    accidentally trip the interactive prompt. Phase 9 Task 3
    //    routes this through `config.passphrase` instead of re-
    //    reading `AIVYX_PA_PASSPHRASE` — the config layer has already
    //    checked env and TOML in precedence order and the result
    //    is the single source of truth at this point in bring-up.
    // 2. Config has `None` and stdin is a terminal →
    //    `InteractivePrompt`. The user gets a one-line
    //    `aivyx-pa passphrase: ` echo-off prompt read from `/dev/tty`.
    // 3. Otherwise → bail with a clear message. Neither config nor
    //    tty means we have no interactive user *and* no configured
    //    source — continuing would either hang on a tty read that
    //    never comes, or crash with an opaque Argon2 error.
    let new_store = !storage_path.exists();
    // A18 — a daemon with no passphrase source but an enrolled card starts
    // locked. Every other mode, and a daemon with a source, is unchanged.
    let card_file_path =
        aivyx_instance::InstancePaths::current().ok().and_then(|p| p.card_unlock_file());
    let is_daemon = matches!(mode, CliMode::DaemonRun);
    let (card_file, enrolled) = cards_for_start(
        card_file_path
            .as_deref()
            .map(aivyx_channel::card_unlock::CardUnlockFile::load),
        is_daemon,
    );
    let selected = select_passphrase_source(config.passphrase.as_ref(), new_store);
    let plan = plan_master_key(
        selected.as_ref().map(|_| ()).map_err(Clone::clone),
        enrolled,
        is_daemon,
    );
    let passphrase_source = match plan {
        MasterKeyPlan::Passphrase => Some(selected?),
        MasterKeyPlan::Locked => None,
        MasterKeyPlan::Fail(e) => return Err(e),
    };
    let passphrase_saved = passphrase_source.is_some();

    // ---- First-run coherence A1: the interactive REPL and the daemon ---
    // Decided here, before the master key is derived and the store is
    // opened: a daemon (already running, or started just below) holds the
    // store lock, so the REPL must not have taken it first. On a terminal
    // without `--no-daemon`: connect to a running daemon; else start one
    // when the passphrase comes from a source it inherits (env, TOML, OS
    // keyring); else run in-process with a notice saying why. Piped input
    // and `--no-daemon` skip this block and keep the old path unchanged.
    let mut repl_in_process_notice: Option<String> = None;
    let is_tty = io::stdin().is_terminal();
    if matches!(mode, CliMode::Session)
        && matches!(channel_kind, ChannelKind::Local)
        && is_tty
        && !no_daemon
        && let Ok(sp) = default_socket_path()
    {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        let running = rt.block_on(aivyx_channel::daemon_client::daemon_is_running(&sp));
        let non_interactive =
            !matches!(passphrase_source, Some(PassphraseSource::InteractivePrompt { .. }));
        let session_overrides = cli_provider.is_some()
            || !cli_mcp_servers.is_empty()
            || !cli_mcp_sse_servers.is_empty();
        match repl_daemon::decide(is_tty, no_daemon, session_overrides, running, non_interactive) {
            decision @ (repl_daemon::Decision::Connect
            | repl_daemon::Decision::SpawnThenConnect) => {
                let fs_root = std::fs::canonicalize(&config.fs_root.value)
                    .unwrap_or_else(|_| config.fs_root.value.clone());
                let studio_line = || {
                    let token_path = aivyx_channel::studio_token::token_path(&storage_path);
                    let auto_token = aivyx_channel::studio_token::read_existing(&token_path);
                    // What the daemon says its web UI did: a daemon that was
                    // only just started may not have bound (or failed) yet.
                    let state = if config.studio_addr().is_some() {
                        aivyx_channel::studio_token::read_status_waiting(
                            &sp,
                            std::time::Duration::from_secs(3),
                        )
                    } else {
                        aivyx_channel::studio_token::StudioState::Unknown
                    };
                    doctor::repl_studio_banner(
                        &state,
                        config.web_ui_auth_token.as_deref(),
                        config.web_ui_insecure_no_auth,
                        auto_token.as_deref(),
                        io::stdout().is_terminal(),
                    )
                };
                let reached = rt.block_on(repl_daemon::start_and_connect(
                    &sp,
                    decision == repl_daemon::Decision::SpawnThenConnect,
                    &config.active_role.value,
                    PROMPT,
                    fs_root,
                    studio_line,
                ))?;
                match reached {
                    repl_daemon::Reached::Done => return Ok(()),
                    repl_daemon::Reached::InProcess(notice) => {
                        repl_in_process_notice = Some(notice);
                    }
                }
            }
            repl_daemon::Decision::InProcess { reason } => {
                repl_in_process_notice = repl_daemon::in_process_notice(&reason);
            }
        }
    }

    let (master_key, unlock_method) = match passphrase_source {
        Some(source) => (
            derive_master_key(source, &salt_path, Argon2Params::d7_default())
                .map_err(|e| format!("failed to derive master key: {e}"))?,
            "passphrase".to_string(),
        ),
        // A18 — locked: serve only lock requests until a card (or the
        // passphrase, typed at `aivyx-pa unlock --passphrase`) yields the key.
        None => {
            use aivyx_channel::locked_daemon::{
                LockedConfig, LockedOutcome, UnlockMethod, run_locked,
            };
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
            let helper: Arc<dyn aivyx_card_helper::CardHelper> =
                match aivyx_card_helper::ProcessHelper::find() {
                    Ok(h) => Arc::new(h),
                    Err(e) => {
                        eprintln!("aivyx-pa: {e}");
                        Arc::new(aivyx_card_helper::MissingHelper)
                    }
                };
            let salt = salt_path.clone();
            let store = storage_path.clone();
            eprintln!("aivyx-pa: starting locked — run `aivyx-pa unlock`");
            let outcome = rt.block_on(run_locked(LockedConfig {
                socket_path: default_socket_path()?,
                instance: current_instance_name().as_str().to_string(),
                cards: card_file.clone().unwrap_or_default(),
                cards_path: card_file_path.clone(),
                helper,
                from_passphrase: Arc::new(move |p| {
                    derive_master_key(
                        PassphraseSource::FromConfig(p.clone()),
                        &salt,
                        Argon2Params::d7_default(),
                    )
                    .map_err(|e| e.to_string())
                }),
                verify: Arc::new(move |key| card::store_opens_with(&store, key)),
                backoff: std::time::Duration::from_secs(30),
                max_failures: 5,
            }))?;
            match outcome {
                LockedOutcome::Stopped => return Ok(()),
                LockedOutcome::Unlocked(key, method) => (
                    key,
                    match method {
                        UnlockMethod::Card { serial } => format!("card {serial}"),
                        UnlockMethod::Passphrase => "passphrase".to_string(),
                    },
                ),
            }
        }
    };

    if matches!(mode, CliMode::MatrixConnect | CliMode::MatrixVerify) {
        let keys = aivyx_matrix::credentials::MatrixKeys::derive(&master_key)?;
        let dir = aivyx_instance::InstancePaths::current()
            .map_err(|e| e.to_string())?
            .matrix_dir()
            .ok_or("can't resolve the instance's data folder (is HOME set?)")?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        return rt.block_on(async {
            // No daemon check: the daemon never opens the Matrix store.
            // Both commands take the store lock, which refuses while
            // `aivyx-pa --channel matrix` holds it.
            if mode == CliMode::MatrixVerify {
                matrix_cli::run_verify(&config, &keys, &dir).await
            } else {
                matrix_cli::run_connect(&config, &keys, &dir).await
            }
        });
    }

    // Derive the audit chain key *before* `RedbStorage::open` consumes
    // `master_key`. `PersistentAuditLog` is documented as the single
    // legitimate caller of `SubKey::as_bytes`; the raw `[u8; 32]` then
    // lives on the stack until it's handed to the persistent audit
    // log, where it's cloned into an HMAC key and zeroed on drop by
    // the log itself.
    let audit_chain_key: [u8; 32] = audit_chain_key_for(&master_key)?;
    // Phase 59 — derive the Persona chain HMAC key from the same
    // master, against `KeyDomain::Persona::as_bytes()`. Same pattern
    // as the audit chain key above; raw bytes live on the stack
    // until handed to `PersistentPersonaLog::open`, which clones
    // them into the chain log and zeroes on drop.
    let persona_chain_key: [u8; 32] = {
        let subkey = master_key
            .derive_subkey(b"persona")
            .map_err(|e| format!("failed to derive persona chain key: {e}"))?;
        let mut out = [0u8; 32];
        out.copy_from_slice(subkey.as_bytes());
        out
    };
    // Phase 70 — distinct HMAC key for the Persona proposal chain.
    // Domain-separated from the persona chain via the HKDF info
    // bytes (`persona-proposals`) so a chain-confusion attack
    // (swapping a Pending row into the persona chain or vice
    // versa) is structurally rejected at MAC verification.
    let persona_proposal_chain_key: [u8; 32] = {
        let subkey = master_key
            .derive_subkey(b"persona-proposals")
            .map_err(|e| format!("failed to derive persona proposal chain key: {e}"))?;
        let mut out = [0u8; 32];
        out.copy_from_slice(subkey.as_bytes());
        out
    };
    // Phase 173 — distinct HMAC key for the autonomous-loop
    // backlog chain. Domain-separated via the HKDF info bytes
    // (`loop-backlog`) so a chain-confusion attack across the
    // persona / proposal / backlog chains is structurally
    // rejected at MAC verification.
    let loop_backlog_chain_key: [u8; 32] = {
        let subkey = master_key
            .derive_subkey(b"loop-backlog")
            .map_err(|e| format!("failed to derive loop backlog chain key: {e}"))?;
        let mut out = [0u8; 32];
        out.copy_from_slice(subkey.as_bytes());
        out
    };

    let matrix_keys = aivyx_matrix::credentials::MatrixKeys::derive(&master_key)?;
    // A19 — the federation keys are sealed under the master key; they load
    // once the store has opened with it (below), so a wrong key never seals
    // a new key file. Only for the daemon with `[federation]` configured.
    // Only the daemon serves federation, so only the daemon holds this
    // second copy of the key (like `card_unlock` below, A18).
    let federation_master =
        (is_daemon && config.federation.is_some()).then(|| master_key.clone());

    // A18 — `EnrollCard` and `Lock` in the running daemon. Built before
    // `RedbStorage::open` consumes `master_key`; only for the daemon, so
    // no other mode holds a second copy of the key.
    let card_unlock = if is_daemon {
        card_file_path.clone().map(|file_path| {
            aivyx_channel::card_unlock::CardUnlockContext {
                instance: current_instance_name().as_str().to_string(),
                file_path: file_path.clone(),
                helper: aivyx_card_helper::ProcessHelper::find()
                    .map(|h| Arc::new(h) as Arc<dyn aivyx_card_helper::CardHelper>)
                    .unwrap_or_else(|_| Arc::new(aivyx_card_helper::MissingHelper)),
                master: master_key.clone(),
                can_lock: !passphrase_saved && enrolled > 0,
                lockable: Arc::new(move || lockable_now(&file_path)),
                relock_requested: Arc::clone(RELOCK_REQUESTED.get_or_init(Default::default)),
                enroll_lock: std::sync::Mutex::new(()),
            }
        })
    } else {
        None
    };

    // ---- Runtime ------------------------------------------------------
    // A multi-threaded runtime is overkill for a single-user REPL, but
    // the workspace tokio feature set already enables it and the cost
    // of one extra worker thread on an interactive loop is invisible.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("failed to build tokio runtime: {e}"))?;

    runtime.block_on(async move {
        // Open the store *inside* the runtime so `RedbStorage::open`'s
        // `spawn_blocking` call lands on a live tokio pool. Opening
        // outside the runtime would panic the moment `open` tried to
        // reach for the current handle.
        let storage = match RedbStorage::open(StorageConfig::new(storage_path.clone()), master_key)
            .await
        {
            Ok(s) => s,
            Err(e) => {
                // Backlog #2 — a non-TTY/piped `aivyx-pa` opens the redb store
                // cold here, before the daemon-vs-in-process dispatch in
                // `run_async`. If a daemon is already running it holds the
                // store lock, so this open fails with redb's opaque
                // "Database already open. Cannot acquire lock." Turn that
                // into an actionable message: send the turn to the daemon
                // (`aivyx-pa --headless`, which routes over IPC and never opens
                // the store), or stop the daemon. Only rewrite genuine lock
                // collisions while a daemon is actually up; any other open
                // failure keeps its original error.
                let msg = e.to_string();
                let looks_like_lock = msg.contains("acquire lock") || msg.contains("already open");
                let daemon_up = !no_daemon
                    && match default_socket_path() {
                        Ok(sp) => aivyx_channel::daemon_client::daemon_is_running(&sp).await,
                        Err(_) => false,
                    };
                if looks_like_lock && daemon_up {
                    let offline = if verify_only {
                        Some("--verify-only")
                    } else if audit_export_params.is_some() {
                        Some("audit export")
                    } else if cost_today.is_some() {
                        Some("cost")
                    } else if routing_explain_limit.is_some() {
                        Some("routing explain")
                    } else {
                        None
                    };
                    return Err(store_lock_message(&storage_path, offline));
                }
                return Err(format!(
                    "failed to open encrypted store at {storage_path:?}: {e}"
                ));
            }
        };

        if verify_only {
            return run_verify_only(storage, audit_chain_key).await;
        }

        // Phase 105 — `aivyx-pa audit export`. Shares the cold-start
        // storage open path with `--verify-only` (passphrase
        // required, no session, no daemon needed). Emits the chain
        // as JSONL on stdout; both `--from <seq>` and `--limit <N>`
        // are forwarded straight to
        // `PersistentAuditLog::entries_range`.
        if let Some((from, limit, event_type)) = audit_export_params {
            return run_audit_export(storage, audit_chain_key, from, limit, event_type).await;
        }

        // Chapter K — `aivyx-pa cost`. Same cold-start posture: open the chain,
        // price its `LlmCost` events (with the operator's `[pricing]`
        // overrides over the built-in defaults), print the report, exit.
        if let Some(today) = cost_today {
            let pricing = aivyx_cost::Pricing::with_overrides(config.pricing.clone());
            return cost::run_cost(storage, audit_chain_key, today, pricing).await;
        }

        // Model routing Part 3a — `aivyx-pa routing explain`. Same cold-start
        // posture as `cost`: open the chain, list its `ModelRouted` entries
        // newest first, exit.
        if let Some(limit) = routing_explain_limit {
            return routing::run_routing_explain(storage, audit_chain_key, limit).await;
        }

        // Phase 9 Task 3 — Phase 2 of the two-phase config load.
        // Now that the encrypted store is open, fill any still-`None`
        // secret-bearing fields (api_key, telegram.token) from
        // `KeyDomain::Secrets`. Fields already populated by env or
        // TOML are left alone per fall-through precedence.
        //
        // `validate` runs **after** hydrate: the encrypted store is
        // the last source in the fall-through, so a secret can still
        // be populated between `load_from_env_and_toml` and
        // `validate`. Moving the validation call earlier would mean
        // a store-sourced api key never gets a chance.
        config
            .hydrate_secrets_from_store(&storage)
            .await
            .map_err(String::from)?;
        config.validate(&load_opts).map_err(String::from)?;

        // Print the config-provenance banner to stderr before any
        // session traffic lands. Operators debugging a surprising
        // value ("why is my model wrong?") can read this once and
        // see which source each field came from — in a log, not in the
        // middle of an interactive chat (First-run D5).
        if config_banner_wanted(&mode, channel_kind, io::stdin().is_terminal()) {
            print_config_banner(&config);
        } else {
            // The banner is skipped for an interactive chat, but a warning
            // (an unknown config key, say) must not be.
            print_config_warnings(&config);
        }

        // A19 — after the unlock and the store open: a bad peer card is a
        // start-up error naming the peer.
        let federation_start = match (&config.federation, federation_master) {
            (Some(fed), Some(master)) => Some(federation_peer::load_for_start(fed, &master)?),
            _ => None,
        };

        let audit_log = std::sync::OnceLock::new();
        let result = run_async(
            config,
            storage,
            audit_chain_key,
            persona_chain_key,
            persona_proposal_chain_key,
            loop_backlog_chain_key,
            matrix_keys,
            channel_kind,
            mode,
            no_daemon,
            cli_mcp_servers,
            cli_mcp_sse_servers,
            cli_web_ui_port,
            load_opts.role_override.clone(),
            repl_in_process_notice,
            card_unlock,
            unlock_method,
            federation_start,
            &audit_log,
        )
        .await;
        // The runtime ends with this block and takes the log's writer along.
        if let Some(log) = audit_log.get() {
            match tokio::time::timeout(AUDIT_FLUSH_LIMIT, log.flush()).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => eprintln!("aivyx-pa: the last audit entries were not saved: {e}"),
                Err(_) => eprintln!("aivyx-pa: gave up saving the last audit entries"),
            }
        }
        result
    })
}

/// How long exiting waits for the last audit entries to reach the disk.
const AUDIT_FLUSH_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

async fn run_daemon_management(mode: CliMode) -> Result<(), String> {
    let socket_path = default_socket_path()?;
    match mode {
        CliMode::DaemonStatus => {
            let info = aivyx_channel::daemon_client::daemon_status(&socket_path).await;
            if info.running {
                let version = info.version.as_deref().unwrap_or("unknown");
                let pid_str = info
                    .pid
                    .map(|p| format!("  pid: {p}\n"))
                    .unwrap_or_default();
                let instance_str = aivyx_instance::InstanceName::from_env()
                    .ok()
                    .filter(|n| !n.is_default())
                    .map(|n| format!("  instance: {n}\n"))
                    .unwrap_or_default();
                eprintln!(
                    "aivyx-pa daemon: running (protocol {version})\n{instance_str}  socket: {}\n{pid_str}",
                    socket_path.display(),
                );
                // A18 — locked or not (and how many cards when locked).
                match aivyx_channel::daemon_client::lock_state(&socket_path).await {
                    Ok((true, cards)) => {
                        eprintln!("  locked: yes\n  cards: {}", cards.len());
                    }
                    Ok((false, _)) => eprintln!("  locked: no"),
                    Err(_) => {}
                }
            } else {
                eprintln!(
                    "aivyx-pa daemon: not running\n  socket: {} (not listening)",
                    socket_path.display(),
                );
            }
        }
        CliMode::DaemonStop => {
            if !aivyx_channel::daemon_client::daemon_is_running(&socket_path).await {
                eprintln!(
                    "aivyx-pa daemon: not running — nothing to stop.\n  socket: {}",
                    socket_path.display(),
                );
                return Ok(());
            }
            match aivyx_channel::daemon_client::daemon_stop(&socket_path).await {
                Ok(reason) => {
                    eprintln!("aivyx-pa daemon: stopped ({reason})");
                }
                Err(e) => {
                    eprintln!("aivyx-pa daemon: stop failed — {e}");
                    return Err(e.to_string());
                }
            }
        }
        _ => unreachable!("run_daemon_management called with non-management mode"),
    }
    Ok(())
}

/// First-run D5 — whether to print the config-provenance banner: always,
/// except for someone chatting in the terminal (it lands in a log for the
/// daemon, bot channels and piped runs; `aivyx-pa doctor` shows the config
/// on demand).
fn config_banner_wanted(
    mode: &CliMode,
    channel_kind: aivyx_channel::ChannelKind,
    stdin_is_terminal: bool,
) -> bool {
    let interactive_chat = matches!(mode, CliMode::Session)
        && channel_kind == aivyx_channel::ChannelKind::Local
        && stdin_is_terminal;
    !interactive_chat
}

/// Print a one-block summary of every [`AivyxConfig`] field plus its
/// [`FieldSource`] tag. Secrets are redacted; paths and scalars are
/// shown verbatim because that's the useful debugging signal.
///
/// Prints to stderr, not stdout, so the banner does not interleave
/// with the local REPL's first turn output or a Telegram channel's
/// outbound messages.
fn print_config_banner(config: &AivyxConfig) {
    eprintln!("aivyx-pa config sources:");
    eprintln!(
        "  provider          = {} ({})",
        config.provider.value,
        source_label(config.provider.source),
    );
    // No anthropic_api_key line: unused since 2.0 (local-only); `doctor`
    // notes a stored one.
    if config.provider.value == aivyx_config::ProviderKind::Broker {
        // GPU-slot broker coordination — Broker is openai-compatible
        // (`is_openai_compatible()` returns true for it, same as
        // LlamaCpp/Jan) but does NOT use `[openai] base_url` — it has its
        // own `[broker] base_url` field, resolved the same way the real
        // provider-construction arm resolves it (see `ProviderKind::Broker`
        // in `run_async`'s provider-selection match). Handled as its own
        // top-level branch, ahead of the generic `is_openai_compatible()`
        // branch below, so it never falls into printing `config.openai_base_url`
        // (wrong field; broker mode doesn't read it) or nothing at all.
        eprintln!(
            "  base_url          = {:?} ({})",
            config
                .broker_base_url
                .as_deref()
                .unwrap_or(DEFAULT_BROKER_BASE_URL),
            if config.broker_base_url.is_some() {
                "configured"
            } else {
                "default"
            },
        );
    } else if config.provider.value.is_openai_compatible() {
        if config.provider.value == aivyx_config::ProviderKind::OpenAi {
            eprintln!(
                "  openai_api_key    = {}",
                match &config.openai_api_key {
                    Some(s) => format!("<redacted> ({})", source_label(s.source)),
                    None => "<unset>".to_string(),
                }
            );
        }
        if let Some(base_url) = &config.openai_base_url {
            eprintln!(
                "  base_url          = {:?} ({})",
                base_url.value,
                source_label(base_url.source),
            );
        } else if config.provider.value == aivyx_config::ProviderKind::Ollama {
            eprintln!(
                "  base_url          = {:?} (default)",
                DEFAULT_OLLAMA_BASE_URL,
            );
        } else if config.provider.value == aivyx_config::ProviderKind::LlamaCpp {
            // Phase 133 — llama-server default.
            eprintln!(
                "  base_url          = {:?} (default)",
                aivyx_config::DEFAULT_LLAMACPP_BASE_URL,
            );
        } else if config.provider.value == aivyx_config::ProviderKind::Jan {
            // Phase 133 — Jan default.
            eprintln!(
                "  base_url          = {:?} (default)",
                jan_base_url(None),
            );
        } else if config.provider.value == aivyx_config::ProviderKind::Lemonade {
            eprintln!(
                "  base_url          = {:?} (default)",
                DEFAULT_LEMONADE_BASE_URL,
            );
        }
    } else if config.provider.value.is_in_process() {
        // Phase 134 — MistralRs runs in-process; no base URL.
        // Surface the model path instead so the operator can
        // confirm at-a-glance which GGUF will be loaded.
        if let Some(path) = &config.mistralrs_options.model_path {
            eprintln!("  model_path        = {path:?} ([mistralrs])");
        }
    }
    eprintln!(
        "  model             = {:?} ({})",
        config.model.value,
        source_label(config.model.source),
    );
    // Phase 122 Task 6 — surface the resolved Ollama prompt
    // strategy so the operator can confirm at a glance whether
    // `structured_injection` is active, which family was
    // detected, and whether their `[ollama.prompt_strategies]`
    // override (if any) is being honored. Only shown when the
    // provider is Ollama — other providers handle their own
    // tool-catalog surface. Pure-string formatting lives in
    // `format_ollama_prompt_strategy_banner_line` so it can be
    // unit-tested without capturing stderr.
    if let Some(line) = format_ollama_prompt_strategy_banner_line(config) {
        eprintln!("{line}");
    }
    eprintln!(
        "  system_prompt     = {:?} ({})",
        truncate_for_log(&config.system_prompt.value, 60),
        source_label(config.system_prompt.source),
    );
    eprintln!(
        "  fs_root           = {:?} ({})",
        config.fs_root.value,
        source_label(config.fs_root.source),
    );
    // Chapter N — make the operator's chosen reach + safety posture
    // visible at startup, next to the fs_root they shape.
    eprintln!(
        "  access_level      = {} ({}){}",
        config.access_level.value,
        source_label(config.access_level.source),
        if config.access_level.value == aivyx_config::AccessLevel::Full {
            "  ⚠ whole-filesystem access"
        } else {
            ""
        },
    );
    eprintln!(
        "  confirm_destructive = {} ({})",
        config.effective_confirm_destructive(),
        match config.confirm_destructive.source {
            aivyx_config::FieldSource::Default => "from the autonomy level",
            other => source_label(other),
        },
    );
    eprintln!(
        "  storage_path      = {:?} ({})",
        config.storage_path.value,
        source_label(config.storage_path.source),
    );
    eprintln!(
        "  memory_max_per_topic = {} ({})",
        config.memory_max_per_topic.value,
        source_label(config.memory_max_per_topic.source),
    );
    if let Some(ref ttl) = config.memory_ttl_secs {
        eprintln!(
            "  memory_ttl_secs   = {} ({})",
            ttl.value,
            source_label(ttl.source),
        );
    }
    eprintln!(
        "  passphrase        = {}",
        match &config.passphrase {
            Some(s) => format!("<redacted> ({})", source_label(s.source)),
            None => "<interactive or absent>".to_string(),
        }
    );
    if let Some(tg) = &config.telegram {
        eprintln!(
            "  telegram.token    = {}",
            match &tg.token {
                Some(s) => format!("<redacted> ({})", source_label(s.source)),
                None => "<unset>".to_string(),
            }
        );
        eprintln!(
            "  telegram.chat_id  = {}",
            match &tg.chat_filter {
                Some(c) => format!("{} ({})", c.value, source_label(c.source)),
                None => "<any>".to_string(),
            }
        );
    }
    // Phase 11 Task 1 — render the active role and any load-time
    // warnings the config layer accumulated. Role rendering stays
    // deliberately minimal at Task 1: just the active-role name and
    // its source. Task 4 (which actually wires roles through the
    // turn loop) will decide whether the banner should also show the
    // resolved system_prompt and tool_allowlist for the active role.
    eprintln!(
        "  active_role       = {:?} ({})",
        config.active_role.value,
        source_label(config.active_role.source),
    );
    // Phase 57 Task 5 — Profile row. Shows the assistant_name with
    // provenance so the operator can tell at startup whether a
    // `[profile]` section was loaded or the synthesized default is
    // in effect. The trailing detail counts the *additional*
    // operator-declared fields (operator_profile,
    // communication_style, primary_use_cases,
    // behavioral_preferences, behavioral_constraints) so the
    // operator knows whether Profile-injection is shaping every
    // turn's prompt.
    let extra_declared = count_extra_profile_fields(&config.profile);
    eprintln!(
        "  profile           = name={:?} ({}){}",
        config.profile.assistant_name.value,
        source_label(config.profile.assistant_name.source),
        if extra_declared == 0 {
            String::new()
        } else {
            format!(", +{extra_declared} operator-declared field(s)")
        },
    );
    print_config_warnings(config);
}

/// The load-time warnings (unknown config keys, a legacy section, ...), one
/// per line, on stderr. Nothing when there are none.
fn print_config_warnings(config: &AivyxConfig) {
    if !config.warnings.is_empty() {
        eprintln!();
        eprintln!("config warnings:");
        for warning in &config.warnings {
            eprintln!("  - {warning}");
        }
    }
}

/// Phase 122 Task 6 — Format the `ollama_prompt_strategy`
/// banner line for the operator-facing config banner.
///
/// Returns `None` when the provider is not Ollama (cloud
/// providers handle their own tool-catalog surface; no
/// strategy line to show).
///
/// Returns `Some(line)` when the provider is Ollama. The line
/// reports the resolved strategy label and a provenance hint:
/// - `family: <name>, default` — model detected; per-family
///   default applies (operator has no override for this family).
/// - `family: <name>, override` — model detected; operator has
///   an explicit `[ollama.prompt_strategies] <name> = "..."`
///   entry that's overriding the per-family default.
/// - `family: undetected` — model name doesn't parse to any
///   known Ollama family. Strategy is always `"none"` in this
///   case (operator-conservative).
fn format_ollama_prompt_strategy_banner_line(config: &AivyxConfig) -> Option<String> {
    if config.provider.value != aivyx_config::ProviderKind::Ollama {
        return None;
    }
    let family = aivyx_config::detect_model_family(&config.model.value);
    let strategy = aivyx_config::resolve_ollama_prompt_strategy(
        &config.model.value,
        &config.ollama_prompt_strategies,
    );
    let provenance = match &family {
        None => "family: undetected".to_string(),
        Some(fam) => {
            if config.ollama_prompt_strategies.contains_key(fam) {
                format!("family: {fam}, override")
            } else {
                format!("family: {fam}, default")
            }
        }
    };
    Some(format!(
        "  ollama_prompt_strategy = {:?} ({provenance})",
        strategy.label(),
    ))
}

fn source_label(src: FieldSource) -> &'static str {
    match src {
        FieldSource::Env => "env",
        FieldSource::Toml => "toml",
        FieldSource::EncryptedStore => "encrypted-store",
        FieldSource::Default => "default",
    }
}

/// Count the number of operator-declared Profile fields other than
/// `assistant_name` (which already has its own banner cell). Phase
/// 57 Task 5 — feeds the trailing detail of the `profile` banner row
/// so the operator can see at startup how many categories beyond
/// the assistant name are shaping every turn's prompt.
fn count_extra_profile_fields(p: &aivyx_config::Profile) -> usize {
    let mut n = 0;
    if p.operator_profile.is_some() {
        n += 1;
    }
    if p.communication_style.is_some() {
        n += 1;
    }
    if !p.primary_use_cases.is_empty() {
        n += 1;
    }
    if !p.behavioral_preferences.is_empty() {
        n += 1;
    }
    if !p.behavioral_constraints.is_empty() {
        n += 1;
    }
    n
}

fn truncate_for_log(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}…", &s[..max])
    }
}

// Phase 9 Task 3 — the three `resolve_*` helpers that Phases 4, 5,
// and 7 accreted (`resolve_fs_root`, `resolve_storage_path`,
// `resolve_memory_max_per_topic`) moved into
// `aivyx_config::AivyxConfig::load_from_env_and_toml`. Default
// resolution logic (env → toml → XDG → HOME fallback, with NoHome as
// a typed error and unparseable values as typed `Invalid`) lives in
// the config crate now, which is the one place it needs to live.

/// Build the sidecar salt file path for a given store path.
///
/// Convention: append a literal `.salt` to the store path's OS string.
/// This gives `store.redb` → `store.redb.salt`, which is what the
/// passphrase module's `load_or_create_salt` reads from and, on first
/// run, writes to. We deliberately do *not* use `Path::with_extension`
/// here: `with_extension("salt")` would turn `store.redb` into
/// `store.salt`, losing the "this belongs to the redb store" signal.
/// The audit chain's HMAC key: the master key's `audit` subkey. One helper
/// for every opener of the chain (start-up, `federation send`).
fn audit_chain_key_for(master: &aivyx_crypto::MasterKey) -> Result<[u8; 32], String> {
    let subkey = master
        .derive_subkey(b"audit")
        .map_err(|e| format!("failed to derive audit chain key: {e}"))?;
    let mut out = [0u8; 32];
    out.copy_from_slice(subkey.as_bytes());
    Ok(out)
}

fn salt_path_for(store_path: &std::path::Path) -> PathBuf {
    let mut os = store_path.as_os_str().to_owned();
    os.push(".salt");
    PathBuf::from(os)
}

/// Whether `run()`'s early-validate gate should fire at all. Pure —
/// takes the already-computed facts, no I/O. Separated from the gate's
/// own side-effecting body (the prompt + wizard invocation) so the
/// *condition* is unit-testable without needing to drive a full `run()`
/// call.
///
/// Mode-independent: it used to also exclude `verify_only`/
/// `audit_export_mode`/`cost_mode`, but that exclusion meant those 3
/// modes could still create a real store on a totally unconfigured
/// machine (they never require an API key, so `config.validate()` can
/// never catch it for them). Mode-awareness now lives entirely in
/// `early_validate_message` below — this function only asks "does a
/// store exist yet," for every mode alike.
fn should_early_validate(storage_path: &std::path::Path) -> bool {
    !storage_path.exists()
}

/// The validation-failure message for the early-validate gate, given the
/// mode and whether a store exists. The 3 diagnostic modes
/// (`verify_only`/`audit_export_mode`/`cost_mode`) never require an API
/// key (`LoadOptions.require_api_key` is `false` for them), so
/// `config.validate()` can never detect "nothing is configured yet" for
/// them — the absence of a store IS the signal for those modes,
/// independent of whatever `validate` would otherwise say. Takes
/// `validate` as an injected closure so this is testable without a real
/// `AivyxConfig`/`LoadOptions`.
///
/// The returned message is complete and prefix-free (no leading
/// `"aivyx-pa: "` — the caller adds that exactly once, at whichever of the
/// two places actually prints it) and already carries its own
/// mode-appropriate remedy: the default chat path's remedy is
/// `aivyx-pa init`, but for the 3 diagnostic modes `aivyx-pa init` alone can
/// never fix "no store exists" (it only ever writes `aivyx-pa.toml`, never
/// creates a store — the store is created later by `run()`'s own
/// passphrase/store-open sequence), so those modes get a remedy that
/// actually resolves the condition.
///
/// `missing_config` is the config path when no file exists there: then
/// nothing is set up at all, and the message says so instead of naming
/// whichever field `validate` happened to check first (First-run D4).
fn early_validate_message(
    verify_only: bool,
    audit_export_mode: bool,
    cost_mode: bool,
    storage_path: &std::path::Path,
    missing_config: Option<&std::path::Path>,
    validate: impl FnOnce() -> Result<(), aivyx_config::ConfigError>,
) -> Result<(), String> {
    if verify_only || audit_export_mode || cost_mode {
        Err(format!(
            "no store exists yet at {storage_path:?} — nothing to verify/export/report on.\n\n\
             Run `aivyx-pa init` first if you haven't configured anything yet, then run \
             `aivyx-pa` once to create the store, then re-run this command."
        ))
    } else {
        validate().map_err(|e| {
            let what = match missing_config {
                Some(path) => format!(
                    "not set up yet — there's no config at {}.",
                    path.display()
                ),
                None => e.to_string(),
            };
            format!(
                "{what}\n\nRun `aivyx-pa init` to set this up (or `aivyx-pa init \
                 --template coder|researcher|personal` for a quick start)."
            )
        })
    }
}

/// What the early-validate gate should print immediately (if anything)
/// and what it should return if the operator declines the wizard offer
/// (or stdin isn't a terminal to ask in the first place). Pure — no I/O.
/// TTY: shows the full message before the wizard-offer prompt, then a
/// short follow-up on decline (a prompt already happened in between, so
/// the short follow-up doesn't read as a duplicate). Non-TTY: nothing
/// was shown yet, so print nothing early and return the full message
/// once, letting `main()`'s generic handler print it exactly one time.
///
/// `full_message` is prefix-free (no leading `"aivyx-pa: "`) — whichever
/// of the two call sites actually prints it owns adding that prefix
/// exactly once. Baking the prefix in here would double it on the
/// non-TTY path, since `main()`'s generic error handler already adds
/// its own `"aivyx-pa: "` to anything this function returns as the second
/// tuple element.
fn early_validate_fail_output(is_tty: bool, full_message: String) -> (Option<String>, String) {
    if is_tty {
        (Some(full_message), "setup required — see above".to_string())
    } else {
        (None, full_message)
    }
}

// ---------------------------------------------------------------------
// Chapter Conduit (CD.3) — MCP startup status. The snapshot type + the
// path/read/write helpers live in `aivyx_channel::mcp_status` (Chapter
// Lantern LN.1 lifted them there so the daemon's `GetMcpStatus` handler,
// the Studio screen, and this CLI all share one definition). This binary
// keeps only the CLI display: the startup-log stderr formatter and the
// `aivyx-pa mcp status` renderer.
// ---------------------------------------------------------------------

/// Append a captured-stderr tail to a one-line startup error message.
fn format_stderr_tail(tail: &[String]) -> String {
    if tail.is_empty() {
        return String::new();
    }
    let shown = tail.len().min(5);
    let mut s = String::from("\n    captured server stderr (last lines):");
    for line in &tail[tail.len() - shown..] {
        s.push_str("\n      ");
        s.push_str(line);
    }
    s
}

/// `aivyx-pa mcp status` — render the daemon's last MCP startup snapshot.
fn run_mcp_status() -> Result<(), String> {
    use aivyx_channel::mcp_status;
    let snapshot = match mcp_status::read_snapshot() {
        Ok(Some(s)) => s,
        Ok(None) => {
            let where_ = mcp_status::snapshot_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<no $XDG_DATA_HOME / $HOME>".to_string());
            println!(
                "No MCP status recorded yet ({where_}).\n\
                 Start the daemon with at least one `[[mcp_server]]` configured, \
                 then re-run `aivyx-pa mcp status`.",
            );
            return Ok(());
        }
        Err(e) => return Err(format!("reading the MCP status snapshot: {e}")),
    };

    let age = mcp_status::unix_now().saturating_sub(snapshot.captured_unix);
    if snapshot.servers.is_empty() {
        println!("No MCP servers were configured at the last daemon start ({age}s ago).");
        return Ok(());
    }
    let connected = snapshot.servers.iter().filter(|s| s.connected).count();
    println!(
        "MCP servers — {connected}/{} connected (as of {age}s ago):\n",
        snapshot.servers.len(),
    );
    for s in &snapshot.servers {
        if s.connected {
            println!(
                "  ✓ {} ({}) — {} tool(s)",
                s.name, s.transport, s.tool_count,
            );
        } else {
            println!("  ✗ {} ({}) — FAILED", s.name, s.transport);
            if let Some(err) = &s.error {
                println!("      {err}");
            }
            for line in &s.stderr_tail {
                println!("      stderr: {line}");
            }
        }
    }
    Ok(())
}

// `ChannelKind` lifted into `crates/aivyx-channel/src/role_render.rs`
// in Phase 15 Task 3. The binary still constructs values of this
// type from CLI parsing (`--channel local|telegram`), but the enum
// itself is library-side so `aivyx_channel::render_role_envelope`
// and any future IPC frontends share one discriminator.

/// Whether `mode` can need the LLM provider's API key. `connect proton`,
/// `connect matrix`, `matrix verify`, `connect signal` and `signal verify`
/// talk only to Bridge / the homeserver / signal-cli, so they load without
/// one.
fn mode_needs_api_key(mode: &CliMode) -> bool {
    !matches!(
        mode,
        CliMode::ProtonConnect
            | CliMode::MatrixConnect
            | CliMode::MatrixVerify
            | CliMode::SignalConnect
            | CliMode::SignalVerify
    )
}

/// Phase 17 Task 3 — the binary's primary mode of operation.
#[derive(Debug, PartialEq)]
enum CliMode {
    /// Default: interactive REPL session (in-process or over daemon).
    Session,
    /// `--verify-only`: forensic audit-chain verification, no session.
    VerifyOnly,
    /// `--print-role <name>`: render a role's capability envelope.
    PrintRole(String),
    /// `aivyx-pa daemon run`: launch the daemon in the foreground.
    DaemonRun,
    /// `aivyx-pa daemon status`: check whether a daemon is running.
    DaemonStatus,
    /// `aivyx-pa daemon stop`: send graceful shutdown to a running daemon.
    DaemonStop,
    /// `aivyx-pa daemon install [--studio] [--no-start]` (Chapter Belay): install
    /// the daemon as a persistent user service (systemd user unit + linger).
    DaemonInstall { web_ui: bool, start: bool },
    /// `aivyx-pa daemon uninstall`: stop, disable, and remove the service.
    DaemonUninstall,
    /// `aivyx-pa init`: interactive first-run setup wizard (Phase 44).
    /// Phase 66 added the optional template pre-fill via
    /// `aivyx-pa init --template <name>`. The wizard still walks the
    /// operator through each prompt; the template sets the suggested
    /// defaults.
    Init(InitMode),
    /// `aivyx-pa connect [service]`: guided credential onboarding for
    /// the Google productivity tools (Phase 182). `None` lists the
    /// connectable services + status; `Some(service)` runs the
    /// guided OAuth flow.
    Connect(Option<String>),
    /// `aivyx-pa connect matrix` / `matrix verify` — need the master key, not the store.
    MatrixConnect,
    /// See [`CliMode::MatrixConnect`].
    MatrixVerify,
    /// `aivyx-pa connect proton` — pins Bridge's certificate and stores its login.
    ProtonConnect,
    /// `aivyx-pa connect signal` — checks signal-cli answers; writes the tool's `send_to`.
    SignalConnect,
    /// `aivyx-pa signal verify` — compare and mark safety numbers verified.
    SignalVerify,
    /// `aivyx-pa instances list | create <name> | remove <name>`: named
    /// instances (several separate agents for one OS user).
    Instances(InstancesCmd),
    /// `aivyx-pa mcp-server <name>`: bundled MCP server (Phase 46).
    McpServer(String),
    /// `aivyx-pa profile <subcommand>`: Profile inspection / edit
    /// (Phase 58 — PRODUCT.md P13). Q1(a) at sign-off: nested
    /// [`ProfileSubcommand`] enum so future additions (e.g. `Reset`,
    /// `Reload`) stay additive without fragmenting `CliMode`.
    Profile(ProfileSubcommand),
    /// `aivyx-pa persona <subcommand>`: Persona inspection / revert
    /// (Phase 60 — PRODUCT.md P14 closure). Q1(c) at sign-off:
    /// nested enum with `Show`, `List`, and `Revert` variants.
    /// Revert carries its target delta id inline. All three
    /// subcommands talk to a running daemon over IPC.
    Persona(PersonaSubcommand),
    /// `aivyx-pa skills <teach|update|forget>`: Chapter Tutor — operator-initiated
    /// skill authoring on the persona chain (over a running daemon's IPC),
    /// distinct from the agent's scope-gated `skills.teach` tool.
    Skills(SkillsSubcommand),
    /// `aivyx-pa --version` / `aivyx-pa -V`: print `aivyx-pa <version>` and
    /// exit 0 (Phase 61 Task 2). Standard hygiene for binaries
    /// shipped via package managers and required by cargo-dist's
    /// installer smoke test.
    Version,
    /// Spec A3 (First-Run Coherence) — real `--help`. `None` is
    /// top-level help (`aivyx-pa --help` / `-h` / `help`); `Some(name)`
    /// is `aivyx-pa <name> --help` / `-h`, intercepted before that
    /// command's own parsing so no subcommand module needs to change.
    /// Both print to stdout and exit 0. See `aivyx_modules/help.rs`.
    Help(Option<String>),
    /// `aivyx-pa --headless ["<task>"]`: unattended turn(s) over the
    /// running daemon (Chapter H follow-on). The daemon refuses at any
    /// approval gate rather than parking for an operator; the process
    /// exit code reports the outcome (0 completed / 3 refused / 1
    /// other). For cron, batch, and fully-autonomous callers.
    /// `Some(task)` = the one-shot; `None` (Chapter Wire) = read
    /// newline-delimited turns from piped stdin as ONE multi-turn
    /// session, fail-fast on the first non-completed turn.
    Headless(Option<String>),
    /// `aivyx-pa identity <subcommand>`: Profile + Persona
    /// export/import (Phase 64). Closes the Phase 60
    /// deferral; lets operators move identity between hosts.
    /// Phase 64 ships export only; import lands in Phase 65
    /// per the implementation-time scope adjustment.
    Identity(IdentitySubcommand),
    /// `aivyx-pa federation <subcommand>`: Chapter Passport Task 8 —
    /// hardware-backed federation identity provisioning. Currently only
    /// `yubikey-init <instance-id> <key-binding-path>`. Distinct from
    /// `CliMode::Identity` above (Profile/Persona export/import) — this is
    /// a different, unrelated concept (`aivyx-federation`'s `Identity`,
    /// Chapter Passport). This variant and [`FederationSubcommand`] are
    /// never feature-gated (so parsing always recognizes the subcommand,
    /// even in a default build); only the actual dispatch requires the
    /// `yubikey` Cargo feature — see `run`'s `CliMode::Federation` arm.
    Federation(FederationSubcommand),
    /// `aivyx-pa notify <subcommand>`: Reach Milestone history /
    /// inspection (Phase 73 — Tier-2 polish). Talks to the
    /// running daemon over IPC; renders the notification
    /// history audit chain as a flat-text table for terminal
    /// operators. Web UI parity in the Notifications pane.
    Notify(NotifySubcommand),
    /// `aivyx-pa memory <subcommand>`: memory inspection /
    /// management (Phase 74 — memory polish). IPC-backed;
    /// terminal parity with the Web UI Memory pane.
    Memory(MemorySubcommand),
    /// `aivyx-pa learning [--window <secs>]`: Phase 78 read-only
    /// view of what the self-learning loop has learned and why.
    /// IPC-backed; terminal parity with the Web UI Learning
    /// pane. `window_secs = None` → the daemon's default
    /// lookback.
    Learning { window_secs: Option<u64> },
    /// `aivyx-pa review [list] | approve <id> [--yes] | deny <id>`: steps
    /// unattended runs parked for the operator's approval (supervised areas).
    Review(review::ReviewCommand),
    /// `aivyx-pa board ...`: the work board (preview).
    Board(board::BoardCommand),
    /// `aivyx-pa secret ...`: the operator's secret handles.
    Secret(secret::SecretCommand),
    Notes(notes::NotesCommand),
    /// `aivyx-pa playbook ...`: the operator's playbooks (A28).
    Playbook(playbook::PlaybookCommand),
    /// `aivyx-pa tools [--window <secs>]`: Phase 102 read-only
    /// tool-observability view — every registered tool
    /// annotated with audit-derived call/outcome stats.
    /// IPC-backed. `window_secs = None` → the whole audit
    /// chain.
    Tools { window_secs: Option<u64> },
    /// `aivyx-pa tool <subcommand>`: Phase 103 third-party-tool
    /// authoring helpers. Currently only `init <path>` — a
    /// scaffolder for a runnable Rust tool-process starter.
    Tool(ToolSubcommand),
    /// `aivyx-pa audit <subcommand>`: Phase 105 read-only audit
    /// chain access. Currently only `export` — emit the
    /// chain as JSONL on stdout. Offline-only (cold-start
    /// storage open via the operator's passphrase) per Q3a.
    Audit(AuditSubcommand),
    /// `aivyx-pa access <subcommand>`: Chapter N — the operator-facing
    /// access-level Settings command. `show` prints the resolved level +
    /// reach + posture; `set <level>` rewrites the `[access]` section of
    /// `aivyx-pa.toml`. Synchronous file ops — no daemon, no passphrase.
    Access(AccessSubcommand),
    /// `aivyx-pa autonomy <subcommand>`: the autonomy-dial Settings command
    /// (Chapter Reins). `show` renders the resolved level + posture; `set
    /// <level>` rewrites `[autonomy] level`. Synchronous file ops, load-time.
    Autonomy(AutonomySubcommand),
    /// `aivyx-pa workspace <subcommand>`: Chapter O — operator visibility into
    /// the agent's personal workspace. `ls [path]` / `cat <path>` / `path`.
    /// Read-only file ops — no daemon, no passphrase.
    Workspace(WorkspaceSubcommand),
    /// `aivyx-pa doctor`: Chapter P — first-run health check. Confirms the
    /// configured provider works (for local: Ollama reachable, model present,
    /// a real non-empty test reply) and prints actionable fixes. No daemon.
    Doctor,
    /// `aivyx-pa studio [--token]`: print the Studio sign-in link (or just the
    /// token) for this config. First-run coherence A2. No daemon.
    Studio { token_only: bool },
    /// Chapter Keyring — `aivyx-pa keyring <set|clear|status>`: manage the master
    /// passphrase in the OS credential store. No daemon / storage.
    Keyring(KeyringSubcommand),
    /// A18 — `aivyx-pa card add|list|remove`: the YubiKeys that unlock PA.
    Card(CardSubcommand),
    /// A18 — `aivyx-pa unlock [--card <serial>] [--passphrase]`: open a locked daemon.
    Unlock { card: Option<String>, passphrase: bool },
    /// A18 — `aivyx-pa lock`: lock a running daemon (it restarts locked).
    Lock,
    /// `aivyx-pa tool-programs [list|install [--dir <folder>]]`: the tool programs
    /// (pre-launch audit S2). The arguments after `tools`.
    ToolPrograms(Vec<String>),
    /// `aivyx-pa mcp <subcommand>`: Phase 106 curated-recipes
    /// catalog. Currently only `recipes [<name>]` — list or
    /// print MCP server recipes. Distinct from the
    /// pre-existing `aivyx-pa mcp-server <name>` (Phase 46),
    /// which *runs* a bundled MCP server; `aivyx-pa mcp
    /// recipes` is the *catalog* of recipes for the operator
    /// to copy into `aivyx-pa.toml`.
    Mcp(McpSubcommand),
    /// `aivyx-pa role <subcommand>`: Phase 119 — operator-side
    /// role-config commands. Currently only `import <id>` —
    /// applies an Approved `RoleDefinitionSuggestion`
    /// proposal to `aivyx-pa.toml`'s `[roles.<name>]` section
    /// via the Task 3 atomic primitive and records the
    /// `AuditEvent::RoleDraftImported` event via daemon IPC.
    Role(RoleSubcommand),
    /// `aivyx-pa tool-relevance <subcommand>`: Phase 119 Task 6 —
    /// closes the Phase 116 deferred inspection surface. Currently
    /// only `dump [--keyword-key <key>]` — renders the encrypted
    /// per-keyword-key relevance ledger as a human-readable table.
    /// IPC-backed.
    ToolRelevance(ToolRelevanceSubcommand),
    /// `aivyx-pa loop <subcommand>`: Phase 173 — the autonomous
    /// loop (the Aivyx Ralph loop). IPC-backed; stocks the
    /// backlog + drives runs.
    Loop(LoopSubcommand),
    /// Chapter Freight — `aivyx-pa pack <subcommand>`: signed pack bundles.
    Pack(PackSubcommand),
    /// `aivyx-pa tui [--role <name>] [--theme <name>]`: the ratatui terminal
    /// UI. A frontend client over the local daemon IPC (auto-spawns
    /// the daemon if needed), exactly like the default REPL — only
    /// rendered into a real terminal application. Opt-in; the REPL
    /// stays the default and the non-TTY / scripting path. The role
    /// rides on the top-level `CliArgs::role` (parsed below).
    Tui { theme: aivyx_tui::Theme },
    /// `aivyx-pa team <subcommand>`: Chapter J — the Nonagon. `roster`
    /// renders the default team (offline); `run "<mission>"` assembles
    /// the team in-process and hands the mission to the lead, whose
    /// specialist sub-turns land on the same HMAC chain.
    Team(TeamSubcommand),
    /// `aivyx-pa cost [--today]`: Chapter K — the usage report.
    /// Offline (cold-start storage like `audit export`): scans the chain's
    /// `LlmCost` events and prints turns and tokens per model.
    /// `--today` scopes to the last 24h.
    Cost { today: bool },
    /// `aivyx-pa routing <subcommand>`: model routing Part 3a. Offline:
    /// `status` runs `[routing]` discovery + merge without a daemon and
    /// prints the candidates; `explain [--limit N]` lists the audit chain's
    /// `ModelRouted` decisions, newest first (cold-start like `cost`).
    Routing(RoutingSubcommand),
}

/// `aivyx-pa instances …` subcommands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InstancesCmd {
    List,
    Create(aivyx_instance::InstanceName),
    Remove(aivyx_instance::InstanceName),
}

/// Model routing Part 3a — `aivyx-pa routing <subcommand>`.
#[derive(Debug, PartialEq, Eq, Clone)]
enum RoutingSubcommand {
    /// The routing candidates, as discovery + merge sees them now.
    Status,
    /// The newest `limit` routing decisions on the audit chain.
    Explain { limit: usize },
    /// Part 3b (A15) — allow escalation to a less-trusted shared endpoint
    /// for one conversation on the running daemon (the same as
    /// `/allow-shared` in that conversation). `via_alias`: spelt with the
    /// 2.0 name `allow-cloud`, accepted until 3.0.
    AllowShared { session: String, via_alias: bool },
}

/// A18 — `aivyx-pa card <subcommand>`.
#[derive(Debug, PartialEq, Eq, Clone)]
enum CardSubcommand {
    Add { card: Option<String>, label: Option<String> },
    List,
    Remove { serial: String },
}

/// Chapter Keyring — `aivyx-pa keyring <subcommand>`.
#[derive(Debug, PartialEq, Eq, Clone)]
enum KeyringSubcommand {
    /// Prompt for the master passphrase and store it in the OS keyring.
    Set,
    /// Remove the stored passphrase.
    Clear,
    /// Report whether a passphrase is stored (and if the keyring is reachable).
    Status,
}

/// Chapter J — `aivyx-pa team <subcommand>` variants. The optional
/// `--config <path.toml>` loads a **vertical pack's** customised `TeamConfig`
/// (e.g. the kitchen BOH Nonagon); omitted, the installed team runs — the
/// daemon's (`[team] roster_path`, else `team.toml` beside `aivyx-pa.toml`,
/// else the default 9-role Nonagon).
#[derive(Debug, PartialEq, Eq, Clone)]
enum TeamSubcommand {
    /// `aivyx-pa team roster [--config <path>]` — render a team. Offline.
    Roster { config: Option<String> },
    /// Chapter Roster (RO.4) — `aivyx-pa team init [--pack <default|path.toml>]
    /// [--out <path>] [--force]`: write a starter team config file (the default
    /// Nonagon, or a pack loaded from a TOML path) the daemon adopts at startup
    /// and the Studio's Teams screen edits. Offline; refuses to overwrite.
    Init {
        pack: Option<String>,
        out: Option<String>,
        force: bool,
    },
    /// `aivyx-pa team run "<mission>" [--config <path>]` — run the lead.
    Run {
        mission: String,
        config: Option<String>,
    },
    /// Chapter L — `aivyx-pa team start --plan <file.json> [--config <pack.toml>]`:
    /// submit an explicit mission plan to the daemon (durable, gate-pausable),
    /// optionally on a vertical-pack team.
    Start {
        plan_path: String,
        config: Option<String>,
    },
    /// Chapter L — `aivyx-pa team start "<goal>" [--config <pack.toml>]`: the daemon
    /// decomposes the goal into a plan (one LLM planning call) and runs it,
    /// optionally on a vertical-pack team.
    StartGoal {
        goal: String,
        config: Option<String>,
    },
    /// Chapter L — `aivyx-pa team list`: the daemon's mission feed.
    List,
    /// Chapter L — `aivyx-pa team status [<id>]`: one mission's detail, or the
    /// whole feed when no id is given.
    Status { mission_id: Option<String> },
    /// Chapter L — `aivyx-pa team approve <id> <step>`: pass a human gate.
    Approve { mission_id: String, step: String },
    /// Chapter L — `aivyx-pa team reject <id> <step>`: reject a human gate.
    Reject { mission_id: String, step: String },
    /// Chapter Belay — `aivyx-pa team abort <id>`: stop a running mission (it
    /// halts gracefully at its next step boundary, preserving completed work).
    Abort { mission_id: String },
    /// Chapter Mission Control — `aivyx-pa team pause <id>`: pause a running
    /// mission at its next step boundary — resumable, unlike abort.
    Pause { mission_id: String },
    /// Chapter Mission Control — `aivyx-pa team resume <id>`: resume a
    /// paused mission from its checkpoint.
    Resume { mission_id: String },
}

impl TeamSubcommand {
    /// Whether this verb talks to the running daemon's `TeamMissionService`
    /// (Chapter L) — as opposed to the offline `roster` / in-process `run`.
    fn is_daemon_verb(&self) -> bool {
        matches!(
            self,
            TeamSubcommand::Start { .. }
                | TeamSubcommand::StartGoal { .. }
                | TeamSubcommand::List
                | TeamSubcommand::Status { .. }
                | TeamSubcommand::Approve { .. }
                | TeamSubcommand::Reject { .. }
                | TeamSubcommand::Abort { .. }
                | TeamSubcommand::Pause { .. }
                | TeamSubcommand::Resume { .. }
        )
    }
}

/// Chapter Freight — `aivyx-pa pack <subcommand>` variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum PackSubcommand {
    /// `aivyx-pa pack keygen <keyfile>`
    Keygen { keyfile: String },
    /// `aivyx-pa pack build <staging> --key <keyfile> --out <file>`
    Build {
        staging: String,
        key: String,
        out: String,
    },
    /// `aivyx-pa pack inspect <file> [--allow-untrusted]`
    Inspect { file: String, allow_untrusted: bool },
    /// `aivyx-pa pack install <file>`
    Install { file: String },
    /// `aivyx-pa pack check <dir>` — check a config pack's aivyx-pa part.
    Check { dir: String },
}

/// Phase 173 — `aivyx-pa loop <subcommand>` variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum LoopSubcommand {
    /// `aivyx-pa loop add <title> [body] [--body <text>] [--priority <n>]`
    Add {
        title: String,
        body: String,
        priority: Option<u32>,
    },
    /// `aivyx-pa loop list`
    List,
    /// `aivyx-pa loop start [--max-iterations <n>]`
    Start { max_iterations: Option<u32> },
    /// `aivyx-pa loop stop`
    Stop,
    /// `aivyx-pa loop status`
    Status,
    /// `aivyx-pa loop log [--limit <n>]`
    Log { limit: Option<u32> },
    /// `aivyx-pa loop skip <story-id>`
    Skip { story_id: String },
}

/// Phase 119 Task 6 — `aivyx-pa tool-relevance <subcommand>` variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum ToolRelevanceSubcommand {
    /// `aivyx-pa tool-relevance dump [--keyword-key <key>]` — render
    /// the Phase 116 relevance ledger as a flat table. With
    /// `--keyword-key`, restricts to the single key.
    Dump { keyword_key_filter: Option<String> },
}

/// Phase 119 Task 5 — `aivyx-pa role <subcommand>` variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum RoleSubcommand {
    /// `aivyx-pa role import <proposal-id> [--yes] [--force]` —
    /// applies a Phase 118 `RoleDefinitionSuggestion`
    /// proposal to `aivyx-pa.toml`. Refuses to overwrite an
    /// existing role of the same name without `--force`.
    Import {
        proposal_id: String,
        yes: bool,
        force: bool,
    },
}

/// Phase 73 — `aivyx-pa notify` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum NotifySubcommand {
    /// `aivyx-pa notify history [--target NAME] [--limit N]`.
    /// Defaults: no target filter, limit 100.
    History { target: Option<String>, limit: u32 },
}

/// Phase 74 — `aivyx-pa memory` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum MemorySubcommand {
    /// `aivyx-pa memory list` — print every topic.
    List,
    /// `aivyx-pa memory show <topic> [--limit N]` — entries for a
    /// topic, newest first. Default limit 32.
    Show { topic: String, limit: u32 },
    /// `aivyx-pa memory search <query> [--semantic] [--limit N]` —
    /// search across topics + bodies. Default limit 32.
    /// `--semantic` requests embedding-ranked retrieval; the
    /// daemon transparently falls back to keyword (with a
    /// stderr note) when embedding is unavailable.
    Search {
        query: String,
        limit: u32,
        semantic: bool,
    },
    /// `aivyx-pa memory evict <topic> [--yes]` — delete every
    /// entry under a topic. `--yes` skips the confirm prompt.
    Evict { topic: String, yes: bool },
    /// `aivyx-pa memory wiki [topic]` — list the agent's synthesized
    /// knowledge-wiki pages, or show one topic's consolidated page.
    Wiki { topic: Option<String> },
    /// `aivyx-pa memory graph [entity]` — show the typed knowledge graph
    /// (entity → predicate → entity), optionally filtered to one entity.
    Graph { entity: Option<String> },
    /// `aivyx-pa memory conflicts` — run the on-demand contradiction
    /// detection pass and list contradictory stored facts to resolve.
    Conflicts,
    /// `aivyx-pa memory resolve <topic> --archive <seq>` — resolve a
    /// conflict by deleting the losing entry (the one NOT true).
    Resolve { topic: String, archive: u64 },
    /// `aivyx-pa memory dismiss <id>` — mark a detected conflict a false
    /// positive so it isn't flagged again (both entries kept).
    Dismiss { id: String },
}

/// Phase 66 — `aivyx-pa init` variant discriminator.
#[derive(Debug, PartialEq, Eq, Clone)]
enum InitMode {
    /// Plain `aivyx-pa init` — interactive wizard, no template
    /// pre-fill. Existing Phase 44 behavior.
    Interactive,
    /// `aivyx-pa init --template <name>` — wizard pre-filled from
    /// the named template (Q3(b) at Phase 66 sign-off).
    InteractiveFromTemplate { template_name: String },
    /// `aivyx-pa init --list-templates` or `aivyx-pa init --template`
    /// (no name). Prints available templates and exits per
    /// Q4(c) at sign-off.
    ListTemplates,
}

/// Subcommand discriminator under [`CliMode::Identity`]. Phase 64.
#[derive(Debug, PartialEq, Eq, Clone)]
enum IdentitySubcommand {
    /// `aivyx-pa identity export <path>` — write the full identity
    /// bundle (Profile + Persona chain + effective snapshot) to
    /// the operator-supplied path as pretty-printed JSON with
    /// `0600` permissions. Daemon must be running (the Persona
    /// half is fetched over IPC).
    Export { path: PathBuf },
    /// `aivyx-pa identity import <path> [--force]` — Phase 65.
    /// Replays the exported bundle onto the local chain. The
    /// daemon refuses on a non-empty existing chain unless
    /// `force` is set. Profile half remains a hand-edit per
    /// Q2(a) at Phase 65 sign-off.
    Import { path: PathBuf, force: bool },
}

/// Subcommand discriminator under [`CliMode::Federation`]. Chapter Passport
/// Task 8. Deliberately not feature-gated itself (plain `String`/`PathBuf`
/// fields only) — see [`CliMode::Federation`]'s doc comment for why.
#[derive(Debug, PartialEq, Eq, Clone)]
enum FederationSubcommand {
    /// `aivyx-pa federation yubikey-init <instance-id> <key-binding-path>
    /// [--card <serial>] [--overwrite-existing-key]` — provision a
    /// YubiKey's OpenPGP card Signature slot as `instance-id`'s
    /// hardware-backed federation identity, then write the resulting
    /// `{instance_id, card_serial, public_key_base64}` binding record to
    /// `key-binding-path`. Requires the binary built with `--features
    /// yubikey` and `pcscd` running; see `docs/INSTALL.md`.
    ///
    /// `--card <serial>` picks which attached YubiKey to use when more
    /// than one is present (required in that case; optional, but still
    /// honored, with exactly one attached). `--overwrite-existing-key`
    /// opts into destroying a key already in the chosen card's Signature
    /// slot — refused without it, per `aivyx-yubi`'s
    /// `provision::generate_signature_key` (`YubiError::
    /// SignatureSlotOccupied`) — and still requires typing the card's
    /// serial back interactively to confirm; see `federation.rs`'s own
    /// doc comment for the full flow.
    YubikeyInit {
        instance_id: String,
        key_binding_path: PathBuf,
        card_serial: Option<String>,
        overwrite_existing_key: bool,
    },
    /// A19 (FED.3): `card`, `peer add|list|remove`, `ping`, `send` — parsed
    /// and run by `federation_peer.rs`, in every build.
    Net(federation_peer::Command),
}

/// Phase 113 — `aivyx-pa persona list` filter discriminator.
/// `All` = unfiltered (pre-Phase-113 behaviour); `AutoOnly` =
/// only deltas whose `delta_id` starts with `pd-auto-` (the
/// Phase 112 auto-accept synthesized prefix); `ManualOnly` =
/// only deltas whose `delta_id` does NOT start with that
/// prefix. Flags are mutually exclusive at the parse step.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum PersonaListFilter {
    All,
    AutoOnly,
    ManualOnly,
}

/// Subcommand discriminator under [`CliMode::Persona`]. Phase 60.
#[derive(Debug, PartialEq, Eq, Clone)]
enum PersonaSubcommand {
    /// `aivyx-pa persona show` — print the effective Persona snapshot.
    Show,
    /// `aivyx-pa persona list [--auto-only | --manual-only]` — print
    /// every approved delta in chain order with id, category, op,
    /// and approval timestamp. Phase 113 — the optional filter
    /// scopes to auto-accepted vs operator-approved entries by
    /// matching the `pd-auto-` `delta_id` prefix the Phase 112
    /// auto-proposer synthesizes.
    List { filter: PersonaListFilter },
    /// `aivyx-pa persona revert <delta_id>` — operator-initiated
    /// revert. Daemon appends a `Revert` op delta and recomputes
    /// the shared runtime state so the next turn reflects the undo.
    Revert { target_delta_id: String },
    /// `aivyx-pa persona proposals <sub>` — Phase 70 review surface
    /// for the reflection auto-loop's pending Persona proposals.
    Proposals(ProposalsSubcommand),
    /// `aivyx-pa persona conflicts` — Chapter Accord: on-demand detection of
    /// self-contradicting Soul facets (and facets that drift from operator
    /// Profile constraints).
    Conflicts,
    /// `aivyx-pa persona resolve <id> --remove <a|b>` — remove the chosen facet
    /// of a detected contradiction (a `RemoveList` persona delta; reversible).
    Resolve { id: String, remove: char },
    /// `aivyx-pa persona dismiss <id>` — Chapter Accord "keep both": mark a
    /// detected contradiction a false positive so it isn't re-flagged.
    Dismiss { id: String },
}

/// Chapter Tutor — subcommand discriminator under [`CliMode::Skills`]. The
/// operator's direct skill-authoring channel (over the daemon's `AuthorSkill`
/// IPC), distinct from the agent's scope-gated `skills.teach` tool.
#[derive(Debug, PartialEq, Eq, Clone)]
enum SkillsSubcommand {
    /// `aivyx-pa skills teach <name> <trigger> <procedure>` — add a new skill.
    Teach {
        name: String,
        trigger: String,
        procedure: String,
    },
    /// `aivyx-pa skills update <name> [--trigger T] [--procedure P]` — change an
    /// existing skill's trigger and/or procedure.
    Update {
        name: String,
        trigger: Option<String>,
        procedure: Option<String>,
    },
    /// `aivyx-pa skills forget <name>` — remove an existing skill.
    Forget { name: String },
}

/// Phase 70 — operator-facing CLI for the proposal review flow.
#[derive(Debug, PartialEq, Eq, Clone)]
enum ProposalsSubcommand {
    /// `aivyx-pa persona proposals list [--status pending|approved|
    /// rejected|all]`. Defaults to `pending`.
    List { status: String },
    /// `aivyx-pa persona proposals show <id>`.
    Show { proposal_id: String },
    /// `aivyx-pa persona proposals approve <id>`. No edit-on-approve
    /// in the CLI v1 (operator can `aivyx-pa persona proposals show`
    /// to inspect then use the Web UI Proposals pane for editing).
    Approve { proposal_id: String },
    /// `aivyx-pa persona proposals reject <id> [--reason TEXT]`.
    Reject {
        proposal_id: String,
        reason: Option<String>,
    },
}

/// Subcommand discriminator under [`CliMode::Profile`]. Phase 58
/// — PRODUCT.md P13.
#[derive(Debug, PartialEq, Eq, Clone)]
enum ProfileSubcommand {
    /// `aivyx-pa profile show` — print the current Profile to stdout
    /// in a labeled human-readable form. Reads `aivyx-pa.toml` from
    /// disk per Q3(a) at sign-off.
    Show,
    /// `aivyx-pa profile edit` — surgical `[profile]` section edit in
    /// `$EDITOR` per Q2(a) at sign-off (wired in Task 3).
    Edit,
    /// `aivyx-pa profile apply-hint <id> [--yes]` — Phase 119 Task 4.
    /// Applies an Approved ProfileHint to `aivyx-pa.toml`'s [profile]
    /// section via the Task 3 atomic primitive, then records the
    /// `AuditEvent::ProfileHintApplied` event via daemon IPC.
    ApplyHint { proposal_id: String, yes: bool },
}

/// Phase 103 — `aivyx-pa tool` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum ToolSubcommand {
    /// `aivyx-pa tool init <path> [--force]` — scaffold a runnable
    /// Rust tool-process starter at `path`. Refuses to write into
    /// a non-empty directory unless `--force`.
    Init { path: PathBuf, force: bool },
}

/// Phase 106 — `aivyx-pa mcp` subcommand variants. Distinct
/// from the Phase 46 `aivyx-pa mcp-server <name>` runner — that
/// one *starts* a bundled MCP server on stdio; this one
/// catalogs the curated recipes operators paste into
/// `aivyx-pa.toml`.
#[derive(Debug, PartialEq, Eq, Clone)]
enum McpSubcommand {
    /// `aivyx-pa mcp recipes [<name>]` — bare form lists every
    /// recipe with a one-line description; named form prints
    /// the worked snippet for `<name>`.
    Recipes { name: Option<String> },
    /// Chapter Conduit (CD.3) — `aivyx-pa mcp status`: render the
    /// snapshot the daemon wrote at its last start (per-server
    /// connected/failed, tool counts, and the failure reason +
    /// captured stderr for any that didn't come up).
    Status,
}

/// Phase 105 — `aivyx-pa audit` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum AuditSubcommand {
    /// `aivyx-pa audit export [--from <seq>] [--limit <N>]
    /// [--event-type <kind>]` — emit the audit chain as JSONL
    /// on stdout. Read-only, offline-only (cold-start storage
    /// open via the operator's passphrase). `--from`/`--limit`
    /// map directly onto `PersistentAuditLog::entries_range(
    /// from, limit)`; missing `--from` means seq 0, missing
    /// `--limit` means no upper bound. Phase 113 — `--event-
    /// type <kind>` filters to a single `AuditEvent` variant
    /// label (e.g. `SkillAutoProposal`, `ToolCall`,
    /// `AutoNotifyDispatched`). `None` means "all events"
    /// (pre-Phase-113 behaviour).
    Export {
        from: Option<u64>,
        limit: Option<usize>,
        event_type: Option<String>,
    },
}

/// Chapter N — `aivyx-pa access` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum AccessSubcommand {
    /// `aivyx-pa access show` — print the resolved access level, the fs-root
    /// reach it derives, and the confirm-first posture.
    Show,
    /// `aivyx-pa access set <level> [--root <dir>] [--yes]` — rewrite the
    /// `[access]` section. `workspace`/`custom` need `--root`; expanded
    /// levels confirm unless `--yes`.
    Set {
        level: aivyx_config::AccessLevel,
        root: Option<String>,
        yes: bool,
    },
}

/// Subcommands for `aivyx-pa autonomy` (Chapter Reins RN.6).
#[derive(Debug, PartialEq)]
enum AutonomySubcommand {
    /// `aivyx-pa autonomy show` — print the resolved level, the posture it
    /// expands to, and any per-domain overrides + auto-approve allowlist.
    Show,
    /// `aivyx-pa autonomy set <level> [--yes]` — rewrite `[autonomy] level`. The
    /// autonomy-granting levels (`autonomous`/`unleashed`) confirm unless `--yes`.
    Set {
        level: aivyx_config::AutonomyLevel,
        yes: bool,
    },
}

/// Chapter O — `aivyx-pa workspace` subcommand variants.
#[derive(Debug, PartialEq, Eq, Clone)]
enum WorkspaceSubcommand {
    /// `aivyx-pa workspace path` — print the workspace directory.
    Path,
    /// `aivyx-pa workspace ls [path]` — list the workspace (or a sub-path).
    Ls(Option<String>),
    /// `aivyx-pa workspace cat <path>` — print a file from the workspace.
    Cat(String),
}

/// Parsed CLI arg bundle. The shape is intentionally closed — each
/// new argument lands here, so the parser's failure mode is
/// "unrecognized argument" rather than "silently ignored flag."
#[derive(Debug)]
struct CliArgs {
    mode: CliMode,
    channel: ChannelKind,
    role: Option<String>,
    no_daemon: bool,
    mcp_servers: Vec<CliMcpServer>,
    mcp_sse_servers: Vec<CliMcpSse>,
    provider: Option<ProviderKind>,
    /// Web UI port override from `--studio` or `--studio-port <N>`.
    /// `Some(port)` enables the web UI in daemon mode. Phase 39.
    web_ui_port: Option<u16>,
}

#[derive(Debug)]
struct CliMcpServer {
    name: String,
    command: String,
    args: Vec<String>,
}

#[derive(Debug)]
struct CliMcpSse {
    name: String,
    url: String,
}

/// The one-line notice printed when the current directory holds an
/// `aivyx-pa.toml` that is no longer read implicitly.
fn local_config_notice(has_config_override: bool, local_config_exists: bool) -> Option<String> {
    (!has_config_override && local_config_exists).then(|| {
        format!(
            "aivyx-pa: ignoring ./{name} in the current directory: configs are no longer \
             read from the working directory. To use it, set \
             {env}=$PWD/{name} (run `aivyx-pa doctor` for details).",
            name = aivyx_config::CONFIG_FILE_NAME,
            env = aivyx_config::ENV_CONFIG_PATH,
        )
    })
}

/// Extract and validate the `--instance` flag from args.
///
/// Supports both `--instance <name>` and `--instance=<name>` forms.
/// Validates the name using `aivyx_instance::InstanceName::parse`.
/// Returns `(Some(name), stripped_args)` if present, `(None, args)` if absent.
/// Returns an error if the flag is malformed, invalid, or appears more than once.
fn split_instance_flag(args: &[String]) -> Result<(Option<String>, Vec<String>), String> {
    let mut instance_name: Option<String> = None;
    let mut result = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];

        if arg == "--" {
            // Everything after `--` is passed through untouched.
            result.extend(args[i..].iter().cloned());
            break;
        }
        if arg == "--instance" {
            // --instance <name> form
            if instance_name.is_some() {
                return Err("--instance may only be specified once".to_string());
            }
            if i + 1 >= args.len() {
                return Err("--instance requires a value".to_string());
            }
            let name = args[i + 1].clone();
            aivyx_instance::InstanceName::parse(&name)?;
            instance_name = Some(name);
            i += 2;
        } else if arg.starts_with("--instance=") {
            // --instance=<name> form
            if instance_name.is_some() {
                return Err("--instance may only be specified once".to_string());
            }
            let name = arg.strip_prefix("--instance=").unwrap().to_string();
            if name.is_empty() {
                return Err("--instance requires a value".to_string());
            }
            aivyx_instance::InstanceName::parse(&name)?;
            instance_name = Some(name);
            i += 1;
        } else {
            result.push(arg.clone());
            i += 1;
        }
    }

    Ok((instance_name, result))
}

/// Parse the CLI arg surface.
///
/// Recognized forms:
///
/// - `aivyx-pa` — local REPL, fresh session (default).
/// - `aivyx-pa --verify-only` — forensic verification path.
/// - `aivyx-pa --channel local` — explicit form of the default.
/// - `aivyx-pa --channel telegram` — Phase 8 Task 4 Telegram bot mode.
/// - `aivyx-pa --role <name>` — Phase 11 Task 4.
/// - `aivyx-pa --print-role <name>` — Phase 13 Task 4.
/// - `aivyx-pa daemon run` — Phase 17 Task 3 daemon foreground mode.
///
/// Mutual exclusions: `--verify-only` vs `--channel`, `--verify-only`
/// vs `--print-role`, `daemon run` vs all other modes.
fn parse_cli_args() -> Result<CliArgs, String> {
    let args = cli_args();
    let parsed = parse_cli_args_from(&args)?;
    for warning in deprecated_flag_warnings(&args) {
        eprintln!("aivyx-pa: {warning}");
    }
    Ok(parsed)
}

/// Old flag spellings that still work, and what replaces each (1.0
/// readiness audit). `parse_cli_args_from` accepts both.
const DEPRECATED_FLAGS: &[(&str, &str)] = &[
    ("--mcp-server", "--mcp"),
    ("--web-ui", "--studio"),
    ("--web-ui-port", "--studio-port"),
];

/// One warning per deprecated flag spelling in `args` (however often it is
/// repeated), up to a `--`, after which nothing is a flag.
fn deprecated_flag_warnings(args: &[String]) -> Vec<String> {
    let used: Vec<&str> = args.iter().map(String::as_str).take_while(|a| *a != "--").collect();
    DEPRECATED_FLAGS
        .iter()
        .filter(|(old, _)| used.contains(old))
        .map(|(old, new)| format!("`{old}` is deprecated; use `{new}`"))
        .collect()
}

/// Chapter Herald — decide whether to auto-provision a default
/// in-Studio (`webui`-kind) notify target, and with what `is_default`
/// value. Returns `None` when a `webui`-kind target already exists
/// (the operator declared one explicitly — never duplicate it).
/// Pure + independently testable; the caller gates this on the web
/// UI actually being enabled (a `webui` target is meaningless
/// without a running Web UI server) and pushes the result into the
/// runtime target list — never written back to `aivyx-pa.toml`.
fn synthesize_default_webui_target(
    existing: &[aivyx_config::NotifyTargetConfig],
) -> Option<aivyx_config::NotifyTargetConfig> {
    if existing
        .iter()
        .any(|t| matches!(t.kind, aivyx_config::NotifyTargetKind::WebUi))
    {
        return None;
    }
    let already_has_default = existing.iter().any(|t| t.is_default);
    Some(aivyx_config::NotifyTargetConfig {
        name: "studio".to_string(),
        kind: aivyx_config::NotifyTargetKind::WebUi,
        enabled: true,
        is_default: !already_has_default,
        retry_count: 0,
        retry_backoff_ms_start: 500,
        rate_limit_max: None,
        rate_limit_window_secs: None,
    })
}

/// Testable core of [`parse_cli_args`].
fn parse_cli_args_from(args: &[String]) -> Result<CliArgs, String> {
    // Spec A3 (First-Run Coherence) — real `--help`. Bare `aivyx-pa
    // --help`, `-h` and `help`, or `<command> --help`/`-h` for a known
    // dispatcher name, short-circuit to help before any subcommand's
    // own parsing runs — see `help::intercept`. Matches before every
    // subcommand and flag, exactly like `--version` below.
    if let Some(request) = help::intercept(args) {
        let mode = match request {
            help::HelpRequest::TopLevel => CliMode::Help(None),
            help::HelpRequest::Command(cmd) => CliMode::Help(Some(cmd.name.to_string())),
        };
        return Ok(CliArgs {
            mode,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 61 Task 2 — `--version` / `-V` short-circuit. Matches
    // before every subcommand and flag so the version probe is
    // stable regardless of future surface additions.
    if !args.is_empty() && (args[0] == "--version" || args[0] == "-V") {
        if args.len() > 1 {
            return Err(format!(
                "`{}` does not accept additional arguments. Got: `{}`",
                args[0],
                args[1..].join(" ")
            ));
        }
        return Ok(CliArgs {
            mode: CliMode::Version,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter H follow-on — `aivyx-pa --headless "<task>"`: a one-shot
    // unattended turn over the running daemon. Mutually exclusive with
    // every other mode (it is its own terminal dispatch), so it
    // short-circuits here like `--version`, before the channel/role
    // flag machinery. The task is a single argument — quote it.
    if !args.is_empty() && args[0] == "--headless" {
        // Chapter Wire — bare `--headless` is the stdin session mode:
        // newline-delimited turns piped in run as ONE multi-turn
        // session. Whether stdin is actually piped is checked at run
        // time (the TTY guard lives with the loop, not the parser).
        let task = match args.get(1) {
            None => None,
            Some(t) => {
                if t.trim().is_empty() {
                    return Err("`--headless` requires a non-empty task".to_string());
                }
                if args.len() > 2 {
                    return Err(format!(
                        "`--headless` takes a single quoted task. \
                         Got extra arguments: `{}`",
                        args[2..].join(" ")
                    ));
                }
                Some(t.clone())
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Headless(task),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `daemon <subcommand>` first.
    if args.len() >= 2 && args[0] == "daemon" {
        // Chapter Belay — `install` / `uninstall` carry their own flags and
        // never touch the socket, so they parse + return ahead of run/status/stop.
        let anchor = |mode| {
            Ok(CliArgs {
                mode,
                channel: ChannelKind::Local,
                role: None,
                no_daemon: false,
                mcp_servers: Vec::new(),
                mcp_sse_servers: Vec::new(),
                provider: None,
                web_ui_port: None,
            })
        };
        match args[1].as_str() {
            "install" => {
                let mut web_ui = false;
                let mut start = true;
                let mut di = 2;
                while di < args.len() {
                    match args[di].as_str() {
                        // `--web-ui` is the deprecated spelling (R21).
                        "--studio" | "--web-ui" => web_ui = true,
                        "--no-start" => start = false,
                        other => {
                            return Err(format!(
                                "unrecognized argument after `daemon install`: `{other}`. \
                                 Run `aivyx-pa --help` to see every command."
                            ));
                        }
                    }
                    di += 1;
                }
                return anchor(CliMode::DaemonInstall { web_ui, start });
            }
            "uninstall" => {
                if args.len() > 2 {
                    return Err("`daemon uninstall` takes no arguments".to_string());
                }
                return anchor(CliMode::DaemonUninstall);
            }
            _ => {}
        }

        let (mode, subcmd) = match args[1].as_str() {
            "run" => (CliMode::DaemonRun, "daemon run"),
            "status" => (CliMode::DaemonStatus, "daemon status"),
            "stop" => (CliMode::DaemonStop, "daemon stop"),
            other => {
                return Err(format!(
                    "unrecognized daemon subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        // Parse optional flags after `daemon run`.
        let mut daemon_web_ui_port: Option<u16> = None;
        let mut di = 2;
        while di < args.len() {
            match args[di].as_str() {
                // `--web-ui` / `--web-ui-port` are the deprecated spellings (R21).
                "--studio" | "--web-ui" if mode == CliMode::DaemonRun => {
                    // No port given: the configured `[studio] port`, else
                    // the default (resolved by `studio_port_wanted`, audit P17).
                    daemon_web_ui_port = Some(BARE_WEB_UI_FLAG);
                    di += 1;
                }
                flag @ ("--studio-port" | "--web-ui-port") if mode == CliMode::DaemonRun => {
                    let value = args
                        .get(di + 1)
                        .ok_or_else(|| format!("`{flag}` requires a port number"))?;
                    let port: u16 = value
                        .parse()
                        .ok()
                        .filter(|p| *p != BARE_WEB_UI_FLAG)
                        .ok_or_else(|| {
                            format!("`{flag}` value `{value}` is not a valid port number")
                        })?;
                    daemon_web_ui_port = Some(port);
                    di += 2;
                }
                other => {
                    return Err(format!(
                        "unrecognized argument after `{subcmd}`: `{other}`. \
                         `{subcmd}` supports: --studio, --studio-port <N>"
                    ));
                }
            }
        }
        return Ok(CliArgs {
            mode,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: daemon_web_ui_port,
        });
    }

    // Check for `tui` — Phase 185. The ratatui terminal UI. Accepts
    // only an optional `--role <name>`; everything else is an error so
    // typos surface instead of being silently ignored.
    if !args.is_empty() && args[0] == "tui" {
        let mut role: Option<String> = None;
        let mut theme = aivyx_tui::Theme::default();
        let mut ti = 1;
        while ti < args.len() {
            match args[ti].as_str() {
                "--role" => {
                    let value = args
                        .get(ti + 1)
                        .ok_or_else(|| "`--role` requires a value".to_string())?;
                    if value.trim().is_empty() {
                        return Err("`--role` requires a non-empty name".to_string());
                    }
                    role = Some(value.clone());
                    ti += 2;
                }
                "--theme" => {
                    theme = args.get(ti + 1).and_then(|v| aivyx_tui::Theme::parse(v)).ok_or_else(
                        || "`--theme` requires `dark`, `light` or `terminal`".to_string(),
                    )?;
                    ti += 2;
                }
                other => {
                    return Err(format!(
                        "unrecognized argument after `tui`: `{other}`. \
                         `aivyx-pa tui` supports: --role <name>, --theme <dark|light|terminal>"
                    ));
                }
            }
        }
        return Ok(CliArgs {
            mode: CliMode::Tui { theme },
            channel: ChannelKind::Local,
            role,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `identity <subcommand>` — Phase 64 (Profile +
    // Persona export). `import` lands in Phase 65 — the parser
    // here recognizes only `export` today; an unknown subcommand
    // returns a descriptive error that names what's supported.
    if !args.is_empty() && args[0] == "identity" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa identity` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "export" => {
                let path = args.get(2).ok_or_else(|| {
                    "`aivyx-pa identity export` requires a path. Usage: \
                     `aivyx-pa identity export <path>`"
                        .to_string()
                })?;
                if args.len() > 3 {
                    return Err(format!(
                        "`aivyx-pa identity export` accepts exactly one path argument. \
                         Got extra args: `{}`",
                        args[3..].join(" ")
                    ));
                }
                IdentitySubcommand::Export {
                    path: PathBuf::from(path),
                }
            }
            "import" => {
                // Phase 65 — replaces the Phase 64 deferral
                // message. `aivyx-pa identity import <path>
                // [--force]`. The --force flag may appear in
                // any trailing position; reject extras.
                let path = args.get(2).ok_or_else(|| {
                    "`aivyx-pa identity import` requires a path. Usage: \
                     `aivyx-pa identity import <path> [--force]`"
                        .to_string()
                })?;
                let mut force = false;
                for extra in args.iter().skip(3) {
                    if extra == "--force" {
                        if force {
                            return Err("`--force` specified more than once".into());
                        }
                        force = true;
                    } else {
                        return Err(format!(
                            "`aivyx-pa identity import` accepts a path and \
                             optional --force. Got unexpected arg: `{extra}`",
                        ));
                    }
                }
                IdentitySubcommand::Import {
                    path: PathBuf::from(path),
                    force,
                }
            }
            other => {
                return Err(format!(
                    "unrecognized identity subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Identity(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `federation <subcommand>` — Chapter Passport Task 8
    // (hardware-backed federation identity). Parsing always recognizes
    // this regardless of the `yubikey` Cargo feature (see `CliMode::
    // Federation`'s doc comment); only `run`'s dispatch arm requires it.
    if !args.is_empty() && args[0] == "federation" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa federation` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "card" | "peer" | "ping" | "send" => {
                FederationSubcommand::Net(federation_peer::parse(&args[1..])?)
            }
            "yubikey-init" => {
                let instance_id = args.get(2).ok_or_else(|| {
                    "`aivyx-pa federation yubikey-init` requires an instance id. Usage: `aivyx-pa \
                     federation yubikey-init <instance-id> <key-binding-path> [--card <serial>] \
                     [--overwrite-existing-key]`"
                        .to_string()
                })?;
                let key_binding_path = args.get(3).ok_or_else(|| {
                    "`aivyx-pa federation yubikey-init` requires a key-binding output path. Usage: \
                     `aivyx-pa federation yubikey-init <instance-id> <key-binding-path> [--card \
                     <serial>] [--overwrite-existing-key]`"
                        .to_string()
                })?;
                // Trailing optional flags: `--card <serial>` and
                // `--overwrite-existing-key`, in either order, each at
                // most once.
                let mut card_serial: Option<String> = None;
                let mut overwrite_existing_key = false;
                let mut i = 4;
                while i < args.len() {
                    match args[i].as_str() {
                        "--card" => {
                            let serial = args.get(i + 1).ok_or_else(|| {
                                "`--card` requires a serial argument. Usage: `aivyx-pa federation \
                                 yubikey-init <instance-id> <key-binding-path> [--card <serial>] \
                                 [--overwrite-existing-key]`"
                                    .to_string()
                            })?;
                            if card_serial.is_some() {
                                return Err("`--card` specified more than once".to_string());
                            }
                            card_serial = Some(serial.clone());
                            i += 2;
                        }
                        "--overwrite-existing-key" => {
                            if overwrite_existing_key {
                                return Err(
                                    "`--overwrite-existing-key` specified more than once"
                                        .to_string(),
                                );
                            }
                            overwrite_existing_key = true;
                            i += 1;
                        }
                        other => {
                            return Err(format!(
                                "`aivyx-pa federation yubikey-init` accepts an instance id, a \
                                 key-binding output path, and optional --card <serial> / \
                                 --overwrite-existing-key. Got unexpected arg: `{other}`"
                            ));
                        }
                    }
                }
                FederationSubcommand::YubikeyInit {
                    instance_id: instance_id.clone(),
                    key_binding_path: PathBuf::from(key_binding_path),
                    card_serial,
                    overwrite_existing_key,
                }
            }
            other => {
                return Err(format!(
                    "unrecognized federation subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Federation(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 73 — `aivyx-pa notify <subcommand>` CLI surface.
    // Today only `history` is implemented; future Tier-2+
    // subcommands (e.g. `notify test <target>`) plug into the
    // same dispatcher.
    if !args.is_empty() && args[0] == "notify" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa notify` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        match sub.as_str() {
            "history" => {
                let mut target: Option<String> = None;
                let mut limit: u32 = 100;
                let mut idx = 2;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--target" => {
                            let value = args.get(idx + 1).ok_or_else(|| {
                                "`aivyx-pa notify history --target` requires a name".to_string()
                            })?;
                            target = Some(value.clone());
                            idx += 2;
                        }
                        "--limit" => {
                            let value = args.get(idx + 1).ok_or_else(|| {
                                "`aivyx-pa notify history --limit` requires a value".to_string()
                            })?;
                            let parsed: u32 = value.parse().map_err(|_| {
                                format!(
                                    "`aivyx-pa notify history --limit` expects \
                                     a positive integer, got `{value}`"
                                )
                            })?;
                            if parsed == 0 {
                                return Err(
                                    "`aivyx-pa notify history --limit` must be ≥ 1".to_string()
                                );
                            }
                            limit = parsed;
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa notify \
                                 history`: `{other}`"
                            ));
                        }
                    }
                }
                return Ok(CliArgs {
                    mode: CliMode::Notify(NotifySubcommand::History { target, limit }),
                    channel: ChannelKind::Local,
                    role: None,
                    no_daemon: false,
                    mcp_servers: vec![],
                    mcp_sse_servers: vec![],
                    provider: None,
                    web_ui_port: None,
                });
            }
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa notify` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
    }

    // Phase 74 — `aivyx-pa memory <subcommand>` CLI surface.
    if !args.is_empty() && args[0] == "memory" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa memory` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        // Helper: parse a trailing `--limit N` flag from the
        // arg slice starting at `start`, returning (limit,
        // positional-consumed). Default 32.
        let parse_limit_from = |args: &[String], start: usize| -> Result<u32, String> {
            let mut idx = start;
            let mut limit = 32u32;
            while idx < args.len() {
                match args[idx].as_str() {
                    "--limit" => {
                        let v = args
                            .get(idx + 1)
                            .ok_or_else(|| "`--limit` requires a value".to_string())?;
                        let parsed: u32 = v.parse().map_err(|_| {
                            format!(
                                "`--limit` expects a positive integer, \
                                 got `{v}`"
                            )
                        })?;
                        if parsed == 0 {
                            return Err("`--limit` must be ≥ 1".to_string());
                        }
                        limit = parsed;
                        idx += 2;
                    }
                    other => {
                        return Err(format!("unrecognized argument: `{other}`"));
                    }
                }
            }
            Ok(limit)
        };
        let mem_sub = match sub.as_str() {
            "list" => {
                if args.len() > 2 {
                    return Err("`aivyx-pa memory list` takes no arguments".into());
                }
                MemorySubcommand::List
            }
            "show" => {
                let topic = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa memory show` requires a topic".to_string())?;
                let limit = parse_limit_from(args, 3)?;
                MemorySubcommand::Show {
                    topic: topic.clone(),
                    limit,
                }
            }
            "search" => {
                let query = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa memory search` requires a query".to_string())?;
                // Hand-parsed (not `parse_limit_from`) because
                // search additionally accepts the `--semantic`
                // flag, which the shared limit parser rejects.
                let mut limit = 32u32;
                let mut semantic = false;
                let mut idx = 3;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--semantic" => {
                            semantic = true;
                            idx += 1;
                        }
                        "--limit" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--limit` requires a value".to_string())?;
                            let parsed: u32 = v.parse().map_err(|_| {
                                format!(
                                    "`--limit` expects a positive \
                                     integer, got `{v}`"
                                )
                            })?;
                            if parsed == 0 {
                                return Err("`--limit` must be ≥ 1".to_string());
                            }
                            limit = parsed;
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa \
                                 memory search`: `{other}`"
                            ));
                        }
                    }
                }
                MemorySubcommand::Search {
                    query: query.clone(),
                    limit,
                    semantic,
                }
            }
            "evict" => {
                let topic = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa memory evict` requires a topic".to_string())?;
                let mut yes = false;
                for a in &args[3..] {
                    match a.as_str() {
                        "--yes" => yes = true,
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa memory \
                                 evict`: `{other}`"
                            ));
                        }
                    }
                }
                MemorySubcommand::Evict {
                    topic: topic.clone(),
                    yes,
                }
            }
            "wiki" => MemorySubcommand::Wiki {
                topic: args.get(2).cloned(),
            },
            "graph" => MemorySubcommand::Graph {
                entity: args.get(2).cloned(),
            },
            "conflicts" => MemorySubcommand::Conflicts,
            "dismiss" => {
                let id = args.get(2).filter(|s| !s.is_empty()).ok_or_else(|| {
                    "`aivyx-pa memory dismiss` needs a conflict <id> \
                     (from `aivyx-pa memory conflicts`)"
                        .to_string()
                })?;
                MemorySubcommand::Dismiss { id: id.clone() }
            }
            "resolve" => {
                let topic = args.get(2).filter(|t| !t.is_empty()).ok_or_else(|| {
                    "`aivyx-pa memory resolve` needs a <topic> and `--archive <seq>`".to_string()
                })?;
                let mut archive: Option<u64> = None;
                let mut idx = 3;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--archive" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--archive` requires a seq value".to_string())?;
                            archive = Some(v.parse().map_err(|_| {
                                format!("`--archive` expects an integer seq, got `{v}`")
                            })?);
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa memory \
                                 resolve`: `{other}`"
                            ));
                        }
                    }
                }
                let archive = archive.ok_or_else(|| {
                    "`aivyx-pa memory resolve` requires `--archive <seq>` (the entry \
                     to delete)"
                        .to_string()
                })?;
                MemorySubcommand::Resolve {
                    topic: topic.clone(),
                    archive,
                }
            }
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa memory` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Memory(mem_sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 78 — `aivyx-pa learning [--window <secs>]`.
    if !args.is_empty() && args[0] == "learning" {
        let mut window_secs: Option<u64> = None;
        let mut idx = 1;
        while idx < args.len() {
            match args[idx].as_str() {
                "--window" => {
                    let v = args
                        .get(idx + 1)
                        .ok_or_else(|| "`--window` requires a value (seconds)".to_string())?;
                    let parsed: u64 = v.parse().map_err(|_| {
                        format!(
                            "`--window` expects a positive integer \
                             (seconds), got `{v}`"
                        )
                    })?;
                    if parsed == 0 {
                        return Err("`--window` must be >= 1".to_string());
                    }
                    window_secs = Some(parsed);
                    idx += 2;
                }
                other => {
                    return Err(format!(
                        "unrecognized argument to `aivyx-pa learning`: \
                         `{other}`"
                    ));
                }
            }
        }
        return Ok(CliArgs {
            mode: CliMode::Learning { window_secs },
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Supervised batching — `aivyx-pa review [list] | approve <id> [--yes] | deny <id>`.
    if !args.is_empty() && args[0] == "review" {
        return Ok(CliArgs {
            mode: CliMode::Review(review::parse(&args[1..])?),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // A20 — `aivyx-pa board ...` (preview): the work board.
    if !args.is_empty() && args[0] == "board" {
        return Ok(CliArgs {
            mode: CliMode::Board(board::parse(&args[1..])?),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa notes ...`: the operator's field notes.
    if !args.is_empty() && args[0] == "notes" {
        return Ok(CliArgs {
            mode: CliMode::Notes(notes::parse(&args[1..])?),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa playbook ...`: the operator's playbooks (A28).
    if !args.is_empty() && args[0] == "playbook" {
        return Ok(CliArgs {
            mode: CliMode::Playbook(playbook::parse(&args[1..])?),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa secret ...`: the operator's secret handles.
    if !args.is_empty() && args[0] == "secret" {
        return Ok(CliArgs {
            mode: CliMode::Secret(secret::parse(&args[1..])?),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Named instances — `aivyx-pa instances list | create <n> | remove <n>`.
    if !args.is_empty() && args[0] == "instances" {
        let usage = "usage: aivyx-pa instances list | create <name> | remove <name>";
        let cmd = match (args.get(1).map(String::as_str), args.get(2), args.len()) {
            (None, _, _) | (Some("list"), None, 2) => InstancesCmd::List,
            (Some("create"), Some(n), 3) => {
                InstancesCmd::Create(aivyx_instance::InstanceName::parse(n)?)
            }
            (Some("remove"), Some(n), 3) => {
                InstancesCmd::Remove(aivyx_instance::InstanceName::parse(n)?)
            }
            _ => return Err(usage.into()),
        };
        return Ok(CliArgs {
            mode: CliMode::Instances(cmd),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 182 — `aivyx-pa connect [service]`: guided credential
    // onboarding. No arg lists the connectable services; one arg
    // runs the guided OAuth flow for that service.
    if !args.is_empty() && args[0] == "connect" {
        let service = args.get(1).cloned();
        if let Some(s) = &service {
            if s.starts_with("--") {
                return Err(format!(
                    "`aivyx-pa connect` takes a service name, not a flag \
                     (`{s}`). Run `aivyx-pa connect` to list services."
                ));
            }
        }
        if args.len() > 2 {
            return Err("`aivyx-pa connect` takes at most one service name".into());
        }
        if service.as_deref() == Some("signal") {
            return Ok(CliArgs {
                mode: CliMode::SignalConnect,
                channel: ChannelKind::Local,
                role: None,
                no_daemon: false,
                mcp_servers: vec![],
                mcp_sse_servers: vec![],
                provider: None,
                web_ui_port: None,
            });
        }
        if service.as_deref() == Some("proton") {
            return Ok(CliArgs {
                mode: CliMode::ProtonConnect,
                channel: ChannelKind::Local,
                role: None,
                no_daemon: false,
                mcp_servers: vec![],
                mcp_sse_servers: vec![],
                provider: None,
                web_ui_port: None,
            });
        }
        if service.as_deref() == Some("matrix") {
            return Ok(CliArgs {
                mode: CliMode::MatrixConnect,
                channel: ChannelKind::Local,
                role: None,
                no_daemon: false,
                mcp_servers: vec![],
                mcp_sse_servers: vec![],
                provider: None,
                web_ui_port: None,
            });
        }
        return Ok(CliArgs {
            mode: CliMode::Connect(service),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa signal verify`: compare and mark safety numbers verified.
    if !args.is_empty() && args[0] == "signal" {
        if args.get(1).map(String::as_str) != Some("verify") || args.len() > 2 {
            return Err("usage: `aivyx-pa signal verify`".into());
        }
        return Ok(CliArgs {
            mode: CliMode::SignalVerify,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa matrix verify`: SAS-verify an operator device.
    if !args.is_empty() && args[0] == "matrix" {
        if args.get(1).map(String::as_str) != Some("verify") || args.len() > 2 {
            return Err("usage: `aivyx-pa matrix verify`".into());
        }
        return Ok(CliArgs {
            mode: CliMode::MatrixVerify,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter Freight — `aivyx-pa pack <subcommand>`: signed pack bundles.
    if !args.is_empty() && args[0] == "pack" {
        let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
        let take_one = |what: &str| -> Result<String, String> {
            match args.get(2) {
                Some(v) if !v.starts_with('-') => Ok(v.clone()),
                _ => Err(format!("`aivyx-pa pack {sub}` requires {what}")),
            }
        };
        let pack_sub = match sub {
            "keygen" => PackSubcommand::Keygen {
                keyfile: take_one("a <keyfile> path")?,
            },
            "build" => {
                let staging = take_one("a <staging-dir>")?;
                let mut key = None;
                let mut out = None;
                let mut idx = 3;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--key" => {
                            key =
                                Some(args.get(idx + 1).ok_or("`--key` requires a value")?.clone());
                            idx += 2;
                        }
                        "--out" => {
                            out =
                                Some(args.get(idx + 1).ok_or("`--out` requires a value")?.clone());
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa pack build`: `{other}`"
                            ));
                        }
                    }
                }
                PackSubcommand::Build {
                    staging,
                    key: key.ok_or("`aivyx-pa pack build` requires `--key <keyfile>`")?,
                    out: out.ok_or("`aivyx-pa pack build` requires `--out <file>`")?,
                }
            }
            "inspect" => {
                let file = take_one("a <bundle-file>")?;
                let allow_untrusted = match args.get(3).map(|s| s.as_str()) {
                    None => false,
                    Some("--allow-untrusted") => true,
                    Some(other) => {
                        return Err(format!(
                            "unrecognized argument to `aivyx-pa pack inspect`: `{other}`"
                        ));
                    }
                };
                PackSubcommand::Inspect {
                    file,
                    allow_untrusted,
                }
            }
            "install" => PackSubcommand::Install {
                file: take_one("a <bundle-file>")?,
            },
            "check" => PackSubcommand::Check {
                dir: take_one("a <pack-dir>")?,
            },
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa pack` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Pack(pack_sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 173 — `aivyx-pa loop <subcommand>`: stock the backlog +
    // drive autonomous runs. IPC-backed.
    if !args.is_empty() && args[0] == "loop" {
        let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
        let loop_sub = match sub {
            "add" => {
                let title = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa loop add` requires a <title>".to_string())?;
                if title.starts_with('-') {
                    return Err("`aivyx-pa loop add` requires a <title> before any \
                         flags"
                        .to_string());
                }
                let mut body = String::new();
                let mut priority: Option<u32> = None;
                let mut idx = 3;
                // A second positional is the story body — operators
                // naturally reach for `loop add <title> <detail>`
                // before discovering `--body` (dogfood 2026-07-04).
                if let Some(positional) = args.get(3) {
                    if !positional.starts_with('-') {
                        body = positional.clone();
                        idx = 4;
                    }
                }
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--body" => {
                            if !body.is_empty() {
                                return Err("`aivyx-pa loop add` got both a \
                                     positional body and `--body` — \
                                     pass one or the other"
                                    .to_string());
                            }
                            body = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--body` requires a value".to_string())?
                                .clone();
                            idx += 2;
                        }
                        "--priority" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--priority` requires a value".to_string())?;
                            priority = Some(v.parse().map_err(|_| {
                                format!(
                                    "`--priority` expects a non-negative \
                                     integer, got `{v}`"
                                )
                            })?);
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa loop \
                                 add`: `{other}`"
                            ));
                        }
                    }
                }
                LoopSubcommand::Add {
                    title: title.clone(),
                    body,
                    priority,
                }
            }
            "list" => LoopSubcommand::List,
            "stop" => LoopSubcommand::Stop,
            "status" => LoopSubcommand::Status,
            "skip" => {
                let story_id = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa loop skip` requires a <story-id>".to_string())?;
                if args.len() > 3 {
                    return Err(format!(
                        "unrecognized argument to `aivyx-pa loop skip`: \
                         `{}`",
                        args[3]
                    ));
                }
                LoopSubcommand::Skip {
                    story_id: story_id.clone(),
                }
            }
            "log" => {
                let mut limit: Option<u32> = None;
                let mut idx = 2;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--limit" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--limit` requires a value".to_string())?;
                            let parsed: u32 = v.parse().map_err(|_| {
                                format!(
                                    "`--limit` expects a positive \
                                     integer, got `{v}`"
                                )
                            })?;
                            if parsed == 0 {
                                return Err("`--limit` must be >= 1".to_string());
                            }
                            limit = Some(parsed);
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa loop \
                                 log`: `{other}`"
                            ));
                        }
                    }
                }
                LoopSubcommand::Log { limit }
            }
            "start" => {
                let mut max_iterations: Option<u32> = None;
                let mut idx = 2;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--max-iterations" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--max-iterations` requires a value".to_string())?;
                            let parsed: u32 = v.parse().map_err(|_| {
                                format!(
                                    "`--max-iterations` expects a positive \
                                     integer, got `{v}`"
                                )
                            })?;
                            if parsed == 0 {
                                return Err("`--max-iterations` must be >= 1".to_string());
                            }
                            max_iterations = Some(parsed);
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa loop \
                                 start`: `{other}`"
                            ));
                        }
                    }
                }
                LoopSubcommand::Start { max_iterations }
            }
            "" => {
                return Err("`aivyx-pa loop` requires a subcommand: add | list | \
                     skip | start | status | stop | log"
                    .to_string());
            }
            other => {
                return Err(format!(
                    "unknown `aivyx-pa loop` subcommand `{other}` \
                     (expected: add | list | skip | start | status | \
                     stop | log)"
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Loop(loop_sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter J — `aivyx-pa team <subcommand>`: roster (offline) | run "<mission>".
    if !args.is_empty() && args[0] == "team" {
        let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
        // Shared `--config <path>` parser over a tail of args.
        let parse_config = |tail: &[String], cmd: &str| -> Result<Option<String>, String> {
            let mut config: Option<String> = None;
            let mut idx = 0;
            while idx < tail.len() {
                match tail[idx].as_str() {
                    "--config" => {
                        let v = tail.get(idx + 1).ok_or_else(|| {
                            "`--config` requires a path to a team TOML".to_string()
                        })?;
                        config = Some(v.clone());
                        idx += 2;
                    }
                    other => {
                        return Err(format!(
                            "unrecognized argument to `aivyx-pa team {cmd}`: `{other}`"
                        ));
                    }
                }
            }
            Ok(config)
        };
        let team_sub = match sub {
            "roster" => TeamSubcommand::Roster {
                config: parse_config(args.get(2..).unwrap_or(&[]), "roster")?,
            },
            "init" => {
                let tail = args.get(2..).unwrap_or(&[]);
                let mut pack: Option<String> = None;
                let mut out: Option<String> = None;
                let mut force = false;
                let mut idx = 0;
                while idx < tail.len() {
                    match tail[idx].as_str() {
                        "--pack" => {
                            pack = Some(
                                tail.get(idx + 1)
                                    .ok_or_else(|| {
                                        "`--pack` requires `default` or a path to a team TOML"
                                            .to_string()
                                    })?
                                    .clone(),
                            );
                            idx += 2;
                        }
                        "--out" => {
                            out = Some(
                                tail.get(idx + 1)
                                    .ok_or_else(|| "`--out` requires a path".to_string())?
                                    .clone(),
                            );
                            idx += 2;
                        }
                        "--force" => {
                            force = true;
                            idx += 1;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa team init`: `{other}` \
                                 (expected --pack | --out | --force)"
                            ));
                        }
                    }
                }
                TeamSubcommand::Init { pack, out, force }
            }
            "run" => {
                let mission = args.get(2).ok_or_else(|| {
                    "`aivyx-pa team run` requires a \"<mission>\" argument".to_string()
                })?;
                if mission.starts_with('-') {
                    return Err(
                        "`aivyx-pa team run` expects the mission text before any flags".to_string()
                    );
                }
                TeamSubcommand::Run {
                    mission: mission.clone(),
                    config: parse_config(args.get(3..).unwrap_or(&[]), "run")?,
                }
            }
            "start" => {
                // `aivyx-pa team start "<goal>" [--config <pack.toml>]` — daemon
                // decomposes the goal — or `--plan <file.json>` — explicit plan.
                let tail = args.get(2..).unwrap_or(&[]);
                let mut plan_path: Option<String> = None;
                let mut config: Option<String> = None;
                let mut goal: Option<String> = None;
                let mut idx = 0;
                while idx < tail.len() {
                    match tail[idx].as_str() {
                        "--plan" => {
                            plan_path = Some(
                                tail.get(idx + 1)
                                    .ok_or_else(|| {
                                        "`--plan` requires a path to a plan JSON file".to_string()
                                    })?
                                    .clone(),
                            );
                            idx += 2;
                        }
                        "--config" => {
                            config = Some(
                                tail.get(idx + 1)
                                    .ok_or_else(|| {
                                        "`--config` requires a path to a team TOML".to_string()
                                    })?
                                    .clone(),
                            );
                            idx += 2;
                        }
                        other if other.starts_with('-') => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa team start`: `{other}`"
                            ));
                        }
                        other => {
                            if goal.is_some() {
                                return Err(
                                    "`aivyx-pa team start \"<goal>\"` takes a single quoted goal"
                                        .to_string(),
                                );
                            }
                            goal = Some(other.to_string());
                            idx += 1;
                        }
                    }
                }
                match (plan_path, goal) {
                    (Some(_), Some(_)) => {
                        return Err("`aivyx-pa team start` takes either a \"<goal>\" or `--plan`, \
                             not both"
                            .to_string());
                    }
                    (Some(plan_path), None) => TeamSubcommand::Start { plan_path, config },
                    (None, Some(goal)) => TeamSubcommand::StartGoal { goal, config },
                    (None, None) => {
                        return Err(
                            "`aivyx-pa team start` requires a \"<goal>\" or `--plan <file.json>`"
                                .to_string(),
                        );
                    }
                }
            }
            "list" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa team list` takes no arguments (got `{}`)",
                        args[2]
                    ));
                }
                TeamSubcommand::List
            }
            "status" => TeamSubcommand::Status {
                mission_id: args.get(2).cloned(),
            },
            "approve" | "reject" => {
                let mission_id = args
                    .get(2)
                    .cloned()
                    .ok_or_else(|| format!("`aivyx-pa team {sub}` requires <mission-id> <step>"))?;
                let step = args
                    .get(3)
                    .cloned()
                    .ok_or_else(|| format!("`aivyx-pa team {sub}` requires a <step> argument"))?;
                if sub == "approve" {
                    TeamSubcommand::Approve { mission_id, step }
                } else {
                    TeamSubcommand::Reject { mission_id, step }
                }
            }
            "abort" => {
                let mission_id = args
                    .get(2)
                    .cloned()
                    .ok_or_else(|| "`aivyx-pa team abort` requires a <mission-id>".to_string())?;
                TeamSubcommand::Abort { mission_id }
            }
            "pause" => {
                let mission_id = args
                    .get(2)
                    .cloned()
                    .ok_or_else(|| "`aivyx-pa team pause` requires a <mission-id>".to_string())?;
                TeamSubcommand::Pause { mission_id }
            }
            "resume" => {
                let mission_id = args
                    .get(2)
                    .cloned()
                    .ok_or_else(|| "`aivyx-pa team resume` requires a <mission-id>".to_string())?;
                TeamSubcommand::Resume { mission_id }
            }
            "" => {
                return Err(
                    "`aivyx-pa team` requires a subcommand: roster | init | run | start | \
                     list | status | approve | reject | abort | pause | resume"
                        .to_string(),
                );
            }
            other => {
                return Err(format!(
                    "unknown `aivyx-pa team` subcommand `{other}` (expected: roster | \
                     init | run | start | list | status | approve | reject | abort | \
                     pause | resume)"
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Team(team_sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter K — `aivyx-pa cost [--today]`: the usage report (offline).
    if !args.is_empty() && args[0] == "cost" {
        let mut today = false;
        for arg in &args[1..] {
            match arg.as_str() {
                "--today" => today = true,
                other => {
                    return Err(format!("unrecognized argument to `aivyx-pa cost`: `{other}`"));
                }
            }
        }
        return Ok(CliArgs {
            mode: CliMode::Cost { today },
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Model routing Part 3a — `aivyx-pa routing status|explain [--limit N]`
    // (offline).
    if !args.is_empty() && args[0] == "routing" {
        let sub = match args.get(1).map(String::as_str) {
            Some("status") => {
                if let Some(other) = args.get(2) {
                    return Err(format!(
                        "unrecognized argument to `aivyx-pa routing status`: `{other}`"
                    ));
                }
                RoutingSubcommand::Status
            }
            Some("explain") => {
                let mut limit = 20usize;
                let mut rest = args[2..].iter();
                while let Some(arg) = rest.next() {
                    match arg.as_str() {
                        "--limit" => {
                            limit = rest
                                .next()
                                .and_then(|n| n.parse::<usize>().ok())
                                .filter(|n| *n > 0)
                                .ok_or_else(|| {
                                    "`aivyx-pa routing explain --limit` needs a positive number"
                                        .to_string()
                                })?;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa routing explain`: `{other}`"
                            ));
                        }
                    }
                }
                RoutingSubcommand::Explain { limit }
            }
            Some(sub @ ("allow-shared" | "allow-cloud")) => match &args[2..] {
                [session] => RoutingSubcommand::AllowShared {
                    session: session.clone(),
                    via_alias: sub == "allow-cloud",
                },
                _ => {
                    return Err(
                        "usage: `aivyx-pa routing allow-shared <session-id>`".to_string()
                    );
                }
            },
            other => {
                return Err(format!(
                    "unknown `aivyx-pa routing` subcommand `{}` (expected: status | explain \
                     [--limit N] | allow-shared <session-id>)",
                    other.unwrap_or("")
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Routing(sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 102 — `aivyx-pa tools [--window <secs>]`. Same `--window`
    // grammar as `aivyx-pa learning`.
    if !args.is_empty() && args[0] == "tools" {
        let mut window_secs: Option<u64> = None;
        let mut idx = 1;
        while idx < args.len() {
            match args[idx].as_str() {
                "--window" => {
                    let v = args
                        .get(idx + 1)
                        .ok_or_else(|| "`--window` requires a value (seconds)".to_string())?;
                    let parsed: u64 = v.parse().map_err(|_| {
                        format!(
                            "`--window` expects a positive integer \
                             (seconds), got `{v}`"
                        )
                    })?;
                    if parsed == 0 {
                        return Err("`--window` must be >= 1".to_string());
                    }
                    window_secs = Some(parsed);
                    idx += 2;
                }
                other => {
                    return Err(format!(
                        "unrecognized argument to `aivyx-pa tool-programs`: \
                         `{other}`"
                    ));
                }
            }
        }
        return Ok(CliArgs {
            mode: CliMode::Tools { window_secs },
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 103 — `aivyx-pa tool <subcommand>`. The first sub-
    // subcommand is `init <path> [--force]`.
    if !args.is_empty() && args[0] == "tool" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa tool` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        match sub.as_str() {
            "init" => {
                let path_arg = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa tool init` requires a target path".to_string())?;
                if path_arg.starts_with("--") {
                    return Err(format!(
                        "`aivyx-pa tool init` requires a target path \
                         (got flag `{path_arg}` where a path was expected)"
                    ));
                }
                let path = PathBuf::from(path_arg);
                let mut force = false;
                for extra in &args[3..] {
                    match extra.as_str() {
                        "--force" => force = true,
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa tool init`: \
                                 `{other}`"
                            ));
                        }
                    }
                }
                return Ok(CliArgs {
                    mode: CliMode::Tool(ToolSubcommand::Init { path, force }),
                    channel: ChannelKind::Local,
                    role: None,
                    no_daemon: false,
                    mcp_servers: vec![],
                    mcp_sse_servers: vec![],
                    provider: None,
                    web_ui_port: None,
                });
            }
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa tool` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
    }

    // Phase 105 — `aivyx-pa audit <subcommand>`. The first sub-
    // subcommand is `export [--from <seq>] [--limit <N>]`. Both
    // flags are optional and map onto the existing
    // `PersistentAuditLog::entries_range(from, limit)` reader;
    // missing `--from` means seq 0, missing `--limit` means no
    // upper bound.
    if !args.is_empty() && args[0] == "audit" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa audit` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        match sub.as_str() {
            "export" => {
                let mut from: Option<u64> = None;
                let mut limit: Option<usize> = None;
                let mut event_type: Option<String> = None;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--from" => {
                            let val = args
                                .get(i + 1)
                                .ok_or_else(|| "`--from` requires a sequence number".to_string())?;
                            let parsed: u64 = val.parse().map_err(|e| {
                                format!(
                                    "invalid `--from` value `{val}`: \
                                     expected a non-negative integer ({e})"
                                )
                            })?;
                            from = Some(parsed);
                            i += 2;
                        }
                        "--limit" => {
                            let val = args
                                .get(i + 1)
                                .ok_or_else(|| "`--limit` requires an integer".to_string())?;
                            let parsed: usize = val.parse().map_err(|e| {
                                format!(
                                    "invalid `--limit` value `{val}`: \
                                     expected a positive integer ({e})"
                                )
                            })?;
                            if parsed == 0 {
                                return Err("`--limit 0` would emit nothing — \
                                     omit `--limit` for an unbounded export"
                                    .to_string());
                            }
                            limit = Some(parsed);
                            i += 2;
                        }
                        "--event-type" => {
                            // Phase 113 — operator-side filter on the
                            // `AuditEvent` variant label. Validated
                            // against the known set so a typo errors
                            // out before opening storage.
                            let val = args.get(i + 1).ok_or_else(|| {
                                "`--event-type` requires an event type (e.g. \
                                 skill_auto_proposal)"
                                    .to_string()
                            })?;
                            // R26: snake_case like every other CLI value; the
                            // older CamelCase variant names still work.
                            let Some(label) = audit_export::event_type_filter(val) else {
                                return Err(format!(
                                    "unrecognized `--event-type` value `{val}`. \
                                     Supported: {}",
                                    audit_export::EVENT_TYPE_FILTERS
                                        .iter()
                                        .map(|(snake, _)| *snake)
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ));
                            };
                            event_type = Some(label.to_string());
                            i += 2;
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa audit export`: \
                                 `{other}`"
                            ));
                        }
                    }
                }
                return Ok(CliArgs {
                    mode: CliMode::Audit(AuditSubcommand::Export {
                        from,
                        limit,
                        event_type,
                    }),
                    channel: ChannelKind::Local,
                    role: None,
                    no_daemon: false,
                    mcp_servers: vec![],
                    mcp_sse_servers: vec![],
                    provider: None,
                    web_ui_port: None,
                });
            }
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa audit` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
    }

    // Phase 106 — `aivyx-pa mcp <subcommand>`. Distinct from the
    // Phase 46 `aivyx-pa mcp-server <name>` runner ("mcp-server"
    // is one token, "mcp recipes" is two); the namespacing
    // matches the project pattern of one subcommand tree per
    // operator-facing surface.
    if !args.is_empty() && args[0] == "mcp" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa mcp` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        match sub.as_str() {
            "status" => {
                if let Some(extra) = args.get(2) {
                    return Err(format!(
                        "unrecognized argument to `aivyx-pa mcp status`: `{extra}`"
                    ));
                }
                return Ok(CliArgs {
                    mode: CliMode::Mcp(McpSubcommand::Status),
                    channel: ChannelKind::Local,
                    role: None,
                    no_daemon: false,
                    mcp_servers: vec![],
                    mcp_sse_servers: vec![],
                    provider: None,
                    web_ui_port: None,
                });
            }
            "recipes" => {
                // Optional positional name. Anything starting
                // with `--` is rejected loudly so a future
                // flag isn't silently consumed as a recipe
                // name.
                let name = match args.get(2) {
                    Some(n) if n.starts_with("--") => {
                        return Err(format!(
                            "unrecognized argument to `aivyx-pa mcp recipes`: \
                             `{n}` (no flags are defined yet)"
                        ));
                    }
                    Some(n) => Some(n.clone()),
                    None => None,
                };
                if let Some(extra) = args.get(3) {
                    return Err(format!(
                        "unrecognized extra argument to \
                         `aivyx-pa mcp recipes`: `{extra}`"
                    ));
                }
                return Ok(CliArgs {
                    mode: CliMode::Mcp(McpSubcommand::Recipes { name }),
                    channel: ChannelKind::Local,
                    role: None,
                    no_daemon: false,
                    mcp_servers: vec![],
                    mcp_sse_servers: vec![],
                    provider: None,
                    web_ui_port: None,
                });
            }
            other => {
                return Err(format!(
                    "unrecognized `aivyx-pa mcp` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
    }

    // Check for `init` subcommand — interactive first-run wizard
    // (Phase 44, extended at Phase 66 with starter templates).
    //
    // Accepted forms:
    //   `aivyx-pa init`                          → interactive, no template
    //   `aivyx-pa init --template <name>`        → interactive, pre-filled
    //   `aivyx-pa init --template` (no name)     → list templates + exit
    //   `aivyx-pa init --list-templates`         → list templates + exit
    if !args.is_empty() && args[0] == "init" {
        let mut init_mode = InitMode::Interactive;
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--list-templates" => {
                    // Setting list-mode twice is idempotent;
                    // `--template <name>` followed by
                    // `--list-templates` collapses to list-mode
                    // (the operator clearly wants to discover).
                    init_mode = InitMode::ListTemplates;
                    i += 1;
                }
                "--template" => {
                    // `--template <name>` or `--template` (no name).
                    let next = args.get(i + 1);
                    match next {
                        Some(name) if !name.starts_with("--") => {
                            init_mode = InitMode::InteractiveFromTemplate {
                                template_name: name.clone(),
                            };
                            i += 2;
                        }
                        _ => {
                            // No name (or another flag follows) — list mode.
                            init_mode = InitMode::ListTemplates;
                            i += 1;
                        }
                    }
                }
                other => {
                    return Err(format!(
                        "`aivyx-pa init`: unrecognized argument `{other}`. \
                         Run `aivyx-pa --help` to see every command.",
                    ));
                }
            }
        }
        return Ok(CliArgs {
            mode: CliMode::Init(init_mode),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `persona <subcommand>` — Phase 60 (PRODUCT.md P14).
    // Q1(c) at sign-off: nested enum with show/list/revert variants.
    // Phase 70 adds `proposals` for the self-learning loop's
    // operator review surface.
    // ---- Chapter Tutor: `aivyx-pa skills <teach|update|forget>` -----
    if !args.is_empty() && args[0] == "skills" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa skills` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "teach" => {
                let name = args.get(2).ok_or_else(|| {
                    "`aivyx-pa skills teach` usage: \
                     teach <name> <trigger> <procedure>"
                        .to_string()
                })?;
                let trigger = args.get(3).ok_or_else(|| {
                    "`aivyx-pa skills teach` requires a <trigger> \
                     (when the skill applies)"
                        .to_string()
                })?;
                let procedure = args.get(4).ok_or_else(|| {
                    "`aivyx-pa skills teach` requires a <procedure> \
                     (what to do)"
                        .to_string()
                })?;
                if args.len() > 5 {
                    return Err(format!(
                        "`aivyx-pa skills teach` takes exactly \
                         <name> <trigger> <procedure>. Quote multi-word \
                         values. Extra: `{}`",
                        args[5..].join(" ")
                    ));
                }
                SkillsSubcommand::Teach {
                    name: name.clone(),
                    trigger: trigger.clone(),
                    procedure: procedure.clone(),
                }
            }
            "update" => {
                let name = args.get(2).ok_or_else(|| {
                    "`aivyx-pa skills update` usage: \
                     update <name> [--trigger T] [--procedure P]"
                        .to_string()
                })?;
                let mut trigger: Option<String> = None;
                let mut procedure: Option<String> = None;
                let mut idx = 3;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--trigger" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--trigger` requires a value".to_string())?;
                            trigger = Some(v.clone());
                            idx += 2;
                        }
                        "--procedure" => {
                            let v = args
                                .get(idx + 1)
                                .ok_or_else(|| "`--procedure` requires a value".to_string())?;
                            procedure = Some(v.clone());
                            idx += 2;
                        }
                        other => {
                            return Err(format!(
                                "`aivyx-pa skills update` unrecognized argument: \
                                 `{other}`. Run `aivyx-pa --help` to see every command."
                            ));
                        }
                    }
                }
                if trigger.is_none() && procedure.is_none() {
                    return Err("`aivyx-pa skills update` needs at least --trigger or \
                         --procedure."
                        .into());
                }
                SkillsSubcommand::Update {
                    name: name.clone(),
                    trigger,
                    procedure,
                }
            }
            "forget" => {
                let name = args
                    .get(2)
                    .ok_or_else(|| "`aivyx-pa skills forget` requires a <name>".to_string())?;
                if args.len() > 3 {
                    return Err(format!(
                        "`aivyx-pa skills forget` accepts exactly one <name>. \
                         Got: `{}`",
                        args[3..].join(" ")
                    ));
                }
                SkillsSubcommand::Forget { name: name.clone() }
            }
            other => {
                return Err(format!(
                    "`aivyx-pa skills` unknown subcommand `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Skills(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: vec![],
            mcp_sse_servers: vec![],
            provider: None,
            web_ui_port: None,
        });
    }

    if !args.is_empty() && args[0] == "persona" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa persona` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "show" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa persona show` does not accept additional arguments. \
                         Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                PersonaSubcommand::Show
            }
            "list" => {
                // Phase 113 — `--auto-only` / `--manual-only` flags
                // (mutually exclusive). Anything else past `list` is
                // rejected.
                let mut filter = PersonaListFilter::All;
                let mut seen_auto = false;
                let mut seen_manual = false;
                for arg in &args[2..] {
                    match arg.as_str() {
                        "--auto-only" => {
                            seen_auto = true;
                            filter = PersonaListFilter::AutoOnly;
                        }
                        "--manual-only" => {
                            seen_manual = true;
                            filter = PersonaListFilter::ManualOnly;
                        }
                        other => {
                            return Err(format!(
                                "`aivyx-pa persona list` unrecognized argument: `{other}`. \
                                 Run `aivyx-pa --help` to see every command."
                            ));
                        }
                    }
                }
                if seen_auto && seen_manual {
                    return Err("`aivyx-pa persona list` --auto-only and --manual-only \
                         are mutually exclusive."
                        .into());
                }
                PersonaSubcommand::List { filter }
            }
            "revert" => {
                let target = args.get(2).ok_or_else(|| {
                    "`aivyx-pa persona revert` requires a delta id. Usage: \
                     `aivyx-pa persona revert <delta_id>`"
                        .to_string()
                })?;
                if args.len() > 3 {
                    return Err(format!(
                        "`aivyx-pa persona revert` accepts exactly one delta id. \
                         Got: `{}`",
                        args[3..].join(" ")
                    ));
                }
                PersonaSubcommand::Revert {
                    target_delta_id: target.clone(),
                }
            }
            "proposals" => {
                // Sub-subcommand: list / show / approve / reject.
                let sub2 = args.get(2).ok_or_else(|| {
                    "`aivyx-pa persona proposals` requires a subcommand. \
                     Run `aivyx-pa --help` to see every command."
                        .to_string()
                })?;
                let proposals_sub = match sub2.as_str() {
                    "list" => {
                        let mut status = "pending".to_string();
                        let mut idx = 3;
                        while idx < args.len() {
                            match args[idx].as_str() {
                                "--status" => {
                                    idx += 1;
                                    let value = args.get(idx).ok_or_else(|| {
                                        "`aivyx-pa persona proposals list \
                                         --status` requires a value"
                                            .to_string()
                                    })?;
                                    let normalized = value.to_ascii_lowercase();
                                    match normalized.as_str() {
                                        "pending" | "approved" | "rejected" | "superseded"
                                        | "all" => {
                                            status = normalized;
                                        }
                                        other => {
                                            return Err(format!(
                                                "unknown --status value `{other}`. \
                                                 Supported: pending, approved, \
                                                 rejected, superseded, all"
                                            ));
                                        }
                                    }
                                }
                                other => {
                                    return Err(format!(
                                        "unrecognized argument to \
                                         `aivyx-pa persona proposals list`: `{other}`"
                                    ));
                                }
                            }
                            idx += 1;
                        }
                        ProposalsSubcommand::List { status }
                    }
                    "show" => {
                        let pid = args.get(3).ok_or_else(|| {
                            "`aivyx-pa persona proposals show` requires a \
                             proposal id"
                                .to_string()
                        })?;
                        if args.len() > 4 {
                            return Err(format!(
                                "`aivyx-pa persona proposals show` accepts exactly \
                                 one proposal id. Got: `{}`",
                                args[4..].join(" ")
                            ));
                        }
                        ProposalsSubcommand::Show {
                            proposal_id: pid.clone(),
                        }
                    }
                    "approve" => {
                        let pid = args.get(3).ok_or_else(|| {
                            "`aivyx-pa persona proposals approve` requires a \
                             proposal id"
                                .to_string()
                        })?;
                        if args.len() > 4 {
                            return Err(format!(
                                "`aivyx-pa persona proposals approve` accepts \
                                 exactly one proposal id. Got: `{}`",
                                args[4..].join(" ")
                            ));
                        }
                        ProposalsSubcommand::Approve {
                            proposal_id: pid.clone(),
                        }
                    }
                    "reject" => {
                        let pid = args.get(3).ok_or_else(|| {
                            "`aivyx-pa persona proposals reject` requires a \
                             proposal id"
                                .to_string()
                        })?;
                        let mut reason: Option<String> = None;
                        let mut idx = 4;
                        while idx < args.len() {
                            match args[idx].as_str() {
                                "--reason" => {
                                    idx += 1;
                                    let value = args.get(idx).ok_or_else(|| {
                                        "`aivyx-pa persona proposals reject \
                                             --reason` requires a value"
                                            .to_string()
                                    })?;
                                    reason = Some(value.clone());
                                }
                                other => {
                                    return Err(format!(
                                        "unrecognized argument to \
                                         `aivyx-pa persona proposals reject`: `{other}`"
                                    ));
                                }
                            }
                            idx += 1;
                        }
                        ProposalsSubcommand::Reject {
                            proposal_id: pid.clone(),
                            reason,
                        }
                    }
                    other => {
                        return Err(format!(
                            "unrecognized `aivyx-pa persona proposals` \
                             subcommand: `{other}`. \
                             Run `aivyx-pa --help` to see every command."
                        ));
                    }
                };
                PersonaSubcommand::Proposals(proposals_sub)
            }
            "conflicts" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa persona conflicts` takes no arguments. Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                PersonaSubcommand::Conflicts
            }
            "resolve" => {
                let id = args.get(2).ok_or_else(|| {
                    "`aivyx-pa persona resolve` requires a conflict id. Usage: \
                     `aivyx-pa persona resolve <id> --remove <a|b>`"
                        .to_string()
                })?;
                let mut remove: Option<char> = None;
                let mut idx = 3;
                while idx < args.len() {
                    match args[idx].as_str() {
                        "--remove" => {
                            idx += 1;
                            let v = args.get(idx).ok_or_else(|| {
                                "`--remove` requires a value (`a` or `b`)".to_string()
                            })?;
                            let c = v.chars().next().unwrap_or(' ').to_ascii_lowercase();
                            if c != 'a' && c != 'b' {
                                return Err(format!("`--remove` must be `a` or `b`, got `{v}`"));
                            }
                            remove = Some(c);
                        }
                        other => {
                            return Err(format!(
                                "unrecognized argument to `aivyx-pa persona resolve`: `{other}`"
                            ));
                        }
                    }
                    idx += 1;
                }
                let remove = remove.ok_or_else(|| {
                    "`aivyx-pa persona resolve` requires `--remove <a|b>` to pick which \
                     facet of the conflict to remove"
                        .to_string()
                })?;
                PersonaSubcommand::Resolve {
                    id: id.clone(),
                    remove,
                }
            }
            "dismiss" => {
                let id = args.get(2).ok_or_else(|| {
                    "`aivyx-pa persona dismiss` requires a conflict id. Usage: \
                     `aivyx-pa persona dismiss <id>`"
                        .to_string()
                })?;
                if args.len() > 3 {
                    return Err(format!(
                        "`aivyx-pa persona dismiss` accepts exactly one conflict id. Got: `{}`",
                        args[3..].join(" ")
                    ));
                }
                PersonaSubcommand::Dismiss { id: id.clone() }
            }
            other => {
                return Err(format!(
                    "unrecognized persona subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Persona(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `profile <subcommand>` — Phase 58 (PRODUCT.md P13).
    // Q1(a) at sign-off: nested `ProfileSubcommand` enum with Show
    // and Edit variants today; future variants land additively.
    if !args.is_empty() && args[0] == "profile" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa profile` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "show" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa profile show` does not accept additional arguments. \
                         Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                ProfileSubcommand::Show
            }
            "edit" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa profile edit` does not accept additional arguments. \
                         Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                ProfileSubcommand::Edit
            }
            "apply-hint" => {
                // Phase 119 Task 4 — `apply-hint <proposal-id> [--yes]`.
                let mut proposal_id: Option<String> = None;
                let mut yes = false;
                for arg in args[2..].iter() {
                    if arg == "--yes" || arg == "-y" {
                        yes = true;
                    } else if arg.starts_with('-') {
                        return Err(format!(
                            "unrecognized flag for `aivyx-pa profile apply-hint`: `{arg}`. \
                             Run `aivyx-pa --help` to see every command."
                        ));
                    } else if proposal_id.is_none() {
                        proposal_id = Some(arg.clone());
                    } else {
                        return Err(format!(
                            "`aivyx-pa profile apply-hint` takes exactly one proposal id. \
                             Got extra argument: `{arg}`"
                        ));
                    }
                }
                let id = proposal_id.ok_or_else(|| {
                    "`aivyx-pa profile apply-hint` requires a proposal id. \
                     Usage: `aivyx-pa profile apply-hint <proposal-id> [--yes]`"
                        .to_string()
                })?;
                ProfileSubcommand::ApplyHint {
                    proposal_id: id,
                    yes,
                }
            }
            other => {
                return Err(format!(
                    "unrecognized profile subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Profile(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter N — `aivyx-pa access <show|set>`.
    if !args.is_empty() && args[0] == "access" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa access` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "show" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa access show` takes no arguments. Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                AccessSubcommand::Show
            }
            "set" => {
                let mut level: Option<aivyx_config::AccessLevel> = None;
                let mut root: Option<String> = None;
                let mut yes = false;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--yes" | "-y" => yes = true,
                        "--root" => {
                            let v = args
                                .get(i + 1)
                                .ok_or_else(|| "`--root` needs a directory path".to_string())?;
                            root = Some(v.clone());
                            i += 1;
                        }
                        other if other.starts_with('-') => {
                            return Err(format!(
                                "unrecognized flag for `aivyx-pa access set`: `{other}`. \
                                 Run `aivyx-pa --help` to see every command."
                            ));
                        }
                        other if level.is_none() => {
                            level = Some(access::parse_level(other)?);
                        }
                        other => {
                            return Err(format!(
                                "`aivyx-pa access set` takes one level. Extra: `{other}`"
                            ));
                        }
                    }
                    i += 1;
                }
                let level = level.ok_or_else(|| {
                    "`aivyx-pa access set` needs a level. \
                     Usage: `aivyx-pa access set <sandbox|workspace|home|full|custom> \
                     [--root <dir>] [--yes]`"
                        .to_string()
                })?;
                AccessSubcommand::Set { level, root, yes }
            }
            other => {
                return Err(format!(
                    "unrecognized access subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Access(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter Reins — `aivyx-pa autonomy <show|set>`.
    if !args.is_empty() && args[0] == "autonomy" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa autonomy` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "show" => {
                if args.len() > 2 {
                    return Err(format!(
                        "`aivyx-pa autonomy show` takes no arguments. Got: `{}`",
                        args[2..].join(" ")
                    ));
                }
                AutonomySubcommand::Show
            }
            "set" => {
                let mut level: Option<aivyx_config::AutonomyLevel> = None;
                let mut yes = false;
                let mut i = 2;
                while i < args.len() {
                    match args[i].as_str() {
                        "--yes" | "-y" => yes = true,
                        other if other.starts_with('-') => {
                            return Err(format!(
                                "unrecognized flag for `aivyx-pa autonomy set`: `{other}`. \
                                 Run `aivyx-pa --help` to see every command."
                            ));
                        }
                        other if level.is_none() => {
                            level = Some(autonomy::parse_level(other)?);
                        }
                        other => {
                            return Err(format!(
                                "`aivyx-pa autonomy set` takes one level. Extra: `{other}`"
                            ));
                        }
                    }
                    i += 1;
                }
                let level = level.ok_or_else(|| {
                    "`aivyx-pa autonomy set` needs a level. \
                     Usage: `aivyx-pa autonomy set \
                     <manual|assisted|supervised|autonomous|unleashed> [--yes]`"
                        .to_string()
                })?;
                AutonomySubcommand::Set { level, yes }
            }
            other => {
                return Err(format!(
                    "unrecognized autonomy subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Autonomy(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter O — `aivyx-pa workspace <path|ls|cat>`.
    if !args.is_empty() && args[0] == "workspace" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa workspace` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "path" => WorkspaceSubcommand::Path,
            "ls" | "list" => WorkspaceSubcommand::Ls(args.get(2).cloned()),
            "cat" => {
                let p = args.get(2).ok_or_else(|| {
                    "`aivyx-pa workspace cat` needs a path. Usage: \
                     `aivyx-pa workspace cat <path>`"
                        .to_string()
                })?;
                WorkspaceSubcommand::Cat(p.clone())
            }
            other => {
                return Err(format!(
                    "unrecognized workspace subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Workspace(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // A18 — `aivyx-pa card add|list|remove`, `unlock`, `lock`.
    if !args.is_empty() && args[0] == "card" {
        let usage = "Run `aivyx-pa --help` to see every command.";
        let sub = match args.get(1).map(String::as_str) {
            Some("list") if args.len() == 2 => CardSubcommand::List,
            Some("remove") => match &args[2..] {
                [serial] if !serial.starts_with('-') => {
                    CardSubcommand::Remove { serial: serial.clone() }
                }
                _ => return Err(format!("usage: aivyx-pa card remove <serial>. {usage}")),
            },
            Some("add") => {
                let (mut card, mut label) = (None, None);
                let mut i = 2;
                while i < args.len() {
                    let slot = match args[i].as_str() {
                        "--card" => &mut card,
                        "--label" => &mut label,
                        other => {
                            return Err(format!(
                                "unrecognized argument for `aivyx-pa card add`: `{other}`. {usage}"
                            ));
                        }
                    };
                    let v = args
                        .get(i + 1)
                        .ok_or_else(|| format!("`{}` needs a value", args[i]))?;
                    *slot = Some(v.clone());
                    i += 2;
                }
                CardSubcommand::Add { card, label }
            }
            Some(other) => {
                return Err(format!("unknown `aivyx-pa card` subcommand: `{other}`. {usage}"));
            }
            None => return Err(format!("usage: aivyx-pa card add|list|remove. {usage}")),
        };
        return Ok(CliArgs {
            mode: CliMode::Card(sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }
    if !args.is_empty() && args[0] == "unlock" {
        let (mut card, mut passphrase) = (None, false);
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--passphrase" => passphrase = true,
                "--card" => {
                    card = Some(
                        args.get(i + 1)
                            .ok_or_else(|| "`--card` needs a serial".to_string())?
                            .clone(),
                    );
                    i += 1;
                }
                other => {
                    return Err(format!(
                        "unrecognized argument for `aivyx-pa unlock`: `{other}`. \
                         Run `aivyx-pa --help` to see every command."
                    ));
                }
            }
            i += 1;
        }
        return Ok(CliArgs {
            mode: CliMode::Unlock { card, passphrase },
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }
    if !args.is_empty() && args[0] == "lock" {
        if args.len() > 1 {
            return Err("`aivyx-pa lock` takes no arguments".to_string());
        }
        return Ok(CliArgs {
            mode: CliMode::Lock,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter Keyring — `aivyx-pa keyring <set|clear|status>`.
    if !args.is_empty() && args[0] == "keyring" {
        let sub = match args.get(1).map(String::as_str) {
            Some("set") => KeyringSubcommand::Set,
            Some("clear") => KeyringSubcommand::Clear,
            Some("status") | None => KeyringSubcommand::Status,
            Some(other) => {
                return Err(format!(
                    "unknown `aivyx-pa keyring` subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Keyring(sub),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // `aivyx-pa tool-programs [list|install [--dir <folder>]]` (pre-launch
    // audit S2). Not `tools`: that's the tool-usage ledger.
    if !args.is_empty() && args[0] == "tool-programs" {
        return Ok(CliArgs {
            mode: CliMode::ToolPrograms(args[1..].to_vec()),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Chapter P — `aivyx-pa doctor` (no subcommands / args).
    if !args.is_empty() && args[0] == "doctor" {
        if args.len() > 1 {
            return Err(format!(
                "`aivyx-pa doctor` takes no arguments. Got: `{}`",
                args[1..].join(" ")
            ));
        }
        return Ok(CliArgs {
            mode: CliMode::Doctor,
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // First-run coherence A2 — `aivyx-pa studio [--token]`.
    if !args.is_empty() && args[0] == "studio" {
        let token_only = match &args[1..] {
            [] => false,
            [flag] if flag == "--token" => true,
            rest => {
                return Err(format!(
                    "unrecognized argument to `aivyx-pa studio`: `{}`",
                    rest.join(" ")
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Studio { token_only },
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 119 Task 5 — `aivyx-pa role <subcommand>`.
    if !args.is_empty() && args[0] == "role" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa role` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "import" => {
                let mut proposal_id: Option<String> = None;
                let mut yes = false;
                let mut force = false;
                for arg in args[2..].iter() {
                    if arg == "--yes" || arg == "-y" {
                        yes = true;
                    } else if arg == "--force" {
                        force = true;
                    } else if arg.starts_with('-') {
                        return Err(format!(
                            "unrecognized flag for `aivyx-pa role import`: `{arg}`. \
                             Run `aivyx-pa --help` to see every command."
                        ));
                    } else if proposal_id.is_none() {
                        proposal_id = Some(arg.clone());
                    } else {
                        return Err(format!(
                            "`aivyx-pa role import` takes exactly one proposal id. \
                             Got extra argument: `{arg}`"
                        ));
                    }
                }
                let id = proposal_id.ok_or_else(|| {
                    "`aivyx-pa role import` requires a proposal id. \
                     Usage: `aivyx-pa role import <proposal-id> [--yes] [--force]`"
                        .to_string()
                })?;
                RoleSubcommand::Import {
                    proposal_id: id,
                    yes,
                    force,
                }
            }
            other => {
                return Err(format!(
                    "unrecognized role subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::Role(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Phase 119 Task 6 — `aivyx-pa tool-relevance <subcommand>`.
    if !args.is_empty() && args[0] == "tool-relevance" {
        let sub = args.get(1).ok_or_else(|| {
            "`aivyx-pa tool-relevance` requires a subcommand. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        let subcommand = match sub.as_str() {
            "dump" => {
                let mut keyword_key_filter: Option<String> = None;
                let mut i = 2;
                while i < args.len() {
                    let arg = &args[i];
                    if arg == "--keyword-key" {
                        let value = args.get(i + 1).ok_or_else(|| {
                            "`--keyword-key` requires a value. \
                             Usage: `aivyx-pa tool-relevance dump --keyword-key <key>`"
                                .to_string()
                        })?;
                        keyword_key_filter = Some(value.clone());
                        i += 2;
                    } else if arg.starts_with('-') {
                        return Err(format!(
                            "unrecognized flag for `aivyx-pa tool-relevance dump`: \
                             `{arg}`. Run `aivyx-pa --help` to see every command."
                        ));
                    } else {
                        return Err(format!(
                            "`aivyx-pa tool-relevance dump` does not accept \
                             positional arguments. Got: `{arg}`"
                        ));
                    }
                }
                ToolRelevanceSubcommand::Dump { keyword_key_filter }
            }
            other => {
                return Err(format!(
                    "unrecognized tool-relevance subcommand: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        };
        return Ok(CliArgs {
            mode: CliMode::ToolRelevance(subcommand),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    // Check for `mcp-server <name>` subcommand — bundled MCP server (Phase 46).
    if !args.is_empty() && args[0] == "mcp-server" {
        let name = args.get(1).ok_or_else(|| {
            "`aivyx-pa mcp-server` requires a server name. \
             Run `aivyx-pa --help` to see every command."
                .to_string()
        })?;
        if args.len() > 2 {
            return Err(format!(
                "`aivyx-pa mcp-server {name}` does not accept additional arguments. \
                 Got: `{}`",
                args[2..].join(" ")
            ));
        }
        // Validate server name eagerly at parse time.
        match name.as_str() {
            "web-search" => {}
            other => {
                return Err(format!(
                    "unknown MCP server name: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
        return Ok(CliArgs {
            mode: CliMode::McpServer(name.clone()),
            channel: ChannelKind::Local,
            role: None,
            no_daemon: false,
            mcp_servers: Vec::new(),
            mcp_sse_servers: Vec::new(),
            provider: None,
            web_ui_port: None,
        });
    }

    let mut verify_only = false;
    let mut channel = ChannelKind::Local;
    let mut role: Option<String> = None;
    let mut print_role: Option<String> = None;
    let mut no_daemon = false;
    let mut mcp_servers: Vec<CliMcpServer> = Vec::new();
    let mut mcp_sse_servers: Vec<CliMcpSse> = Vec::new();
    let mut cli_provider: Option<ProviderKind> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--verify-only" => {
                verify_only = true;
                i += 1;
            }
            "--channel" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "`--channel` requires a value: `local`, `telegram`, `discord`, `slack`, `matrix`, `proton`, `signal`, or `voice`"
                        .to_string()
                })?;
                channel = match value.as_str() {
                    "local" => ChannelKind::Local,
                    "telegram" => ChannelKind::Telegram,
                    // Phase 107 — Discord adapter parse arm.
                    "discord" => ChannelKind::Discord,
                    // Phase 108 — Slack adapter parse arm.
                    "slack" => ChannelKind::Slack,
                    "matrix" => ChannelKind::Matrix,
                    "proton" => ChannelKind::Proton,
                    "signal" => ChannelKind::Signal,
                    // Phase 135 — Voice channel parse arm.
                    "voice" => ChannelKind::Voice,
                    other => {
                        return Err(format!(
                            "unrecognized channel `{other}`. \
                             Supported: local, telegram, discord, slack, matrix, proton, signal, voice"
                        ));
                    }
                };
                i += 2;
            }
            "--role" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "`--role` requires a value".to_string())?;
                if value.is_empty() {
                    return Err("`--role` requires a non-empty name".to_string());
                }
                role = Some(value.clone());
                i += 2;
            }
            "--print-role" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "`--print-role` requires a value".to_string())?;
                if value.is_empty() {
                    return Err("`--print-role` requires a non-empty name".to_string());
                }
                print_role = Some(value.clone());
                i += 2;
            }
            "--no-daemon" => {
                no_daemon = true;
                i += 1;
            }
            "--provider" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| {
                        "`--provider` requires a value: `llamacpp`, `ollama`, `jan`, `lemonade`, `broker`, `mistralrs`, or `openai` (an OpenAI-compatible local server)"
                            .to_string()
                    })?;
                // The config crate's one parser: the same names, aliases and
                // errors (the removed-kind text) as `[agent] provider` and
                // `AIVYX_PA_PROVIDER`.
                cli_provider = Some(
                    ProviderKind::parse(value).map_err(|reason| format!("--provider: {reason}"))?,
                );
                i += 2;
            }
            // `--mcp-server` is the deprecated spelling (R20): in aivyx-coder
            // it runs coder *as* an MCP server, the opposite of this.
            flag @ ("--mcp" | "--mcp-server") => {
                let value = args.get(i + 1).ok_or_else(|| {
                    format!(
                        "`{flag}` requires a value in the format \
                         `name:command` or `name:command:arg1,arg2,...`"
                    )
                })?;
                let parts: Vec<&str> = value.splitn(3, ':').collect();
                if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
                    return Err(format!(
                        "`{flag}` value `{value}` is malformed. \
                         Expected `name:command` or `name:command:arg1,arg2,...`"
                    ));
                }
                let cli_args = if parts.len() == 3 && !parts[2].is_empty() {
                    parts[2].split(',').map(|s| s.to_string()).collect()
                } else {
                    Vec::new()
                };
                mcp_servers.push(CliMcpServer {
                    name: parts[0].to_string(),
                    command: parts[1].to_string(),
                    args: cli_args,
                });
                i += 2;
            }
            "--mcp-sse" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "`--mcp-sse` requires a value in the format \
                         `name:url`"
                        .to_string()
                })?;
                let parts: Vec<&str> = value.splitn(2, ':').collect();
                if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
                    return Err(format!(
                        "`--mcp-sse` value `{value}` is malformed. \
                         Expected `name:url` (e.g. `myserver:http://host:8080/sse`)"
                    ));
                }
                mcp_sse_servers.push(CliMcpSse {
                    name: parts[0].to_string(),
                    url: parts[1].to_string(),
                });
                i += 2;
            }
            "daemon" => {
                return Err(
                    "unrecognized subcommand. Did you mean `daemon run`, `daemon status`, or `daemon stop`?".to_string()
                );
            }
            other => {
                return Err(format!(
                    "unrecognized argument: `{other}`. \
                     Run `aivyx-pa --help` to see every command."
                ));
            }
        }
    }

    if verify_only && channel != ChannelKind::Local {
        return Err(
            "`--verify-only` is a forensic mode and cannot be combined with `--channel`. \
             Run verify without `--channel`, or run a live session without `--verify-only`."
                .to_string(),
        );
    }

    if verify_only && print_role.is_some() {
        return Err(
            "`--verify-only` and `--print-role` are mutually exclusive exit modes. \
             Pick one: verify (audit-chain replay) or print-role (capability envelope render)."
                .to_string(),
        );
    }

    if no_daemon && verify_only {
        return Err("`--no-daemon` and `--verify-only` cannot be combined. \
             `--verify-only` does not use the daemon."
            .to_string());
    }

    if no_daemon && print_role.is_some() {
        return Err("`--no-daemon` and `--print-role` cannot be combined. \
             `--print-role` does not use the daemon."
            .to_string());
    }

    let mode = if verify_only {
        CliMode::VerifyOnly
    } else if let Some(name) = print_role {
        CliMode::PrintRole(name)
    } else {
        CliMode::Session
    };

    Ok(CliArgs {
        mode,
        channel,
        role,
        no_daemon,
        mcp_servers,
        mcp_sse_servers,
        provider: cli_provider,
        web_ui_port: None,
    })
}

/// Decide which `PassphraseSource` to hand to `derive_master_key`.
///
/// Phase 9 Task 3 introduced the "config-aware" shape — the helper
/// receives a hint from `aivyx-config` about whether *some* source
/// (env or TOML) supplied a passphrase. Phase 51 Task 4 fixes a
/// quiet bug from that change: the helper always returned
/// `PassphraseSource::Env` when the config had a value, even if
/// the value came from TOML. That worked when `AIVYX_PA_PASSPHRASE`
/// was set; it errored at startup with "env var not set" when
/// only TOML was set, contradicting the config-loader contract.
///
/// The fix: take the actual `SourcedSecret` (or `None`), and when
/// it's present pick the right source kind based on `FieldSource`.
/// Env → `PassphraseSource::Env` (re-read to honor any env-var
/// rotation between config-load and derive); TOML or
/// EncryptedStore → `PassphraseSource::FromConfig(secret)` so the
/// value is used directly.
///
/// Policy:
/// 1. `passphrase = Some(env)` → `Env` (re-read AIVYX_PA_PASSPHRASE).
/// 2. `passphrase = Some(non-env)` → `FromConfig(secret.clone())`.
/// 3. `passphrase = None` and stdin is a tty → `InteractivePrompt`.
/// 4. Otherwise → `Err` with a clear operator-facing message.
fn select_passphrase_source(
    passphrase: Option<&aivyx_config::SourcedSecret>,
    new_store: bool,
) -> Result<PassphraseSource, String> {
    if let Some(secret) = passphrase {
        return match secret.source {
            aivyx_config::FieldSource::Env => Ok(PassphraseSource::Env {
                var_name: DEFAULT_ENV_VAR.to_string(),
            }),
            _ => Ok(PassphraseSource::FromConfig(secret.value.clone())),
        };
    }
    // Chapter Keyring — no explicit env/TOML passphrase: prefer the OS keyring
    // (encrypted at rest) over an interactive prompt. An unavailable/locked
    // keyring is not fatal — fall through to the prompt.
    let keyring_error = match aivyx_channel::keyring_store::retrieve() {
        Ok(Some(secret)) => return Ok(PassphraseSource::FromConfig(secret)),
        Ok(None) => None,
        Err(e) => Some(e),
    };
    // No keyring: the owner-only file `init` offers to save it in (the
    // same one the background service reads). A spawned daemon finds it
    // the same way, so the REPL can start one.
    if let Ok(path) = daemon_service::passphrase_file_path() {
        match daemon_service::read_passphrase_file(&path) {
            Ok(Some(p)) => {
                return Ok(PassphraseSource::FromConfig(secrecy::SecretString::from(p)));
            }
            Ok(None) => {}
            Err(e) => eprintln!("aivyx-pa: {e}"),
        }
    }
    if let Some(e) = keyring_error {
        // First-run D5 — at a terminal a prompt follows, so say it plainly;
        // without one, keep the detail for the log.
        if io::stdin().is_terminal() {
            // Onboarding audit 3 (L5): normal on a machine without a
            // keyring, so say it as a fact with the way to stop being asked.
            eprintln!(
                "No OS keyring here, so aivyx-pa asks for your passphrase \
                 (`aivyx-pa keyring set` saves it so you aren't asked)."
            );
        } else {
            eprintln!("aivyx-pa: OS keyring not usable ({e}); trying other passphrase sources");
        }
    }
    if io::stdin().is_terminal() {
        Ok(PassphraseSource::InteractivePrompt { confirm: new_store })
    } else {
        Err(format!(
            "no passphrase available: `{DEFAULT_ENV_VAR}` is not set, \
             no `[storage] passphrase` in the TOML config, nothing in the OS \
             keyring (`aivyx-pa keyring set`), and stdin is not a terminal. \
             Export the env var, set the TOML field, store it in the keyring, \
             or run aivyx-pa from an interactive shell."
        ))
    }
}

/// What start-up does for the master key (A18).
#[derive(Debug, PartialEq)]
enum MasterKeyPlan {
    /// Derive it from the passphrase source, as before A18.
    Passphrase,
    /// Start locked: wait for a card (or the passphrase) over the socket.
    Locked,
    /// Fail with this message (today's "no passphrase" error).
    Fail(String),
}

/// A18 — a daemon with no passphrase source but at least one enrolled card
/// starts locked. One-shot commands and the REPL keep today's error.
fn plan_master_key(source: Result<(), String>, enrolled_cards: usize, is_daemon: bool) -> MasterKeyPlan {
    match source {
        Ok(()) => MasterKeyPlan::Passphrase,
        Err(_) if is_daemon && enrolled_cards > 0 => MasterKeyPlan::Locked,
        Err(e) => MasterKeyPlan::Fail(e),
    }
}

/// A18 — `Lock`'s re-check: would a restart right now start locked? The
/// start-up decision, re-run with the saved passphrase sources and the card
/// file read afresh (no terminal prompt: a daemon has none). Blocking.
fn lockable_now(card_file: &std::path::Path) -> Result<(), String> {
    let saved = card::saved_passphrase_checked().map_err(|e| format!("PA can't lock: {e}"))?;
    let (_, enrolled) =
        cards_for_start(Some(aivyx_channel::card_unlock::CardUnlockFile::load(card_file)), true);
    lock_decision(saved.as_ref(), enrolled)
}

/// A18 — [`lockable_now`]'s decision, given what it found.
fn lock_decision(saved: Option<&card::SavedPassphrase>, enrolled_cards: usize) -> Result<(), String> {
    let source = match saved {
        Some(_) => Ok(()),
        None => Err(String::new()),
    };
    match (plan_master_key(source, enrolled_cards, true), saved) {
        (MasterKeyPlan::Locked, _) => Ok(()),
        (_, Some(s)) => Err(format!(
            "PA can't lock: a passphrase is saved in {}, so it would start unlocked again. \
             To lock, {} first.",
            s.place(),
            s.how_to_remove()
        )),
        (_, None) => Err("PA can't lock: no card is enrolled, so it couldn't start again. \
             Enroll one with `aivyx-pa card add` first."
            .to_string()),
    }
}

/// A18 — the card list a start-up decides with, from loading
/// `card-unlock.toml` (`None`: no instance paths). A broken file counts as
/// one card with an empty list: the daemon starts locked and says so, and
/// only `UnlockWithPassphrase` can open it.
fn cards_for_start(
    loaded: Option<
        Result<
            Option<aivyx_channel::card_unlock::CardUnlockFile>,
            aivyx_channel::card_unlock::CardUnlockError,
        >,
    >,
    is_daemon: bool,
) -> (Option<aivyx_channel::card_unlock::CardUnlockFile>, usize) {
    match loaded {
        Some(Ok(Some(f))) => {
            let n = f.cards.len();
            (Some(f), n)
        }
        Some(Ok(None)) | None => (None, 0),
        Some(Err(e)) => {
            // Only a daemon can start locked; for anything else the file
            // doesn't matter, so don't warn about it.
            if is_daemon {
                eprintln!("aivyx-pa: {e}; `aivyx-pa unlock --passphrase` still works");
            }
            (Some(aivyx_channel::card_unlock::CardUnlockFile::default()), 1)
        }
    }
}

/// Chapter Keyring — `aivyx-pa keyring <set|clear|status>`. Manages the master
/// passphrase in the OS credential store; pure sync, no daemon/storage.
fn run_keyring(sub: KeyringSubcommand) -> Result<(), String> {
    use aivyx_channel::keyring_store;
    match sub {
        KeyringSubcommand::Set => {
            let pass = rpassword::prompt_password("New master passphrase: ")
                .map_err(|e| format!("could not read passphrase: {e}"))?;
            if pass.is_empty() {
                return Err("passphrase must not be empty".to_string());
            }
            let confirm = rpassword::prompt_password("Confirm passphrase: ")
                .map_err(|e| format!("could not read passphrase: {e}"))?;
            if pass != confirm {
                return Err("passphrases did not match".to_string());
            }
            // Onboarding audit 3 (M2): where there's no keyring, offer the
            // owner-only file `init` uses, so this command works everywhere.
            let message = init::store_passphrase(
                &pass,
                &mut io::stdin().lock(),
                &mut io::stdout(),
                |p| {
                    keyring_store::store(&secrecy::SecretString::from(p.to_string()))
                        .map_err(|e| e.to_string())
                },
                daemon_service::save_passphrase_file,
            )?;
            println!("{message}");
            Ok(())
        }
        KeyringSubcommand::Clear => {
            keyring_store::clear().map_err(|e| format!("could not clear the OS keyring: {e}"))?;
            println!("Removed the master passphrase from the OS keyring.");
            Ok(())
        }
        KeyringSubcommand::Status => match keyring_store::is_stored() {
            Ok(true) => {
                println!("OS keyring: reachable — a master passphrase IS stored.");
                Ok(())
            }
            Ok(false) => {
                println!(
                    "OS keyring: reachable — no master passphrase stored \
                     (`aivyx-pa keyring set` to store one)."
                );
                Ok(())
            }
            Err(e) => {
                // Not reachable here (headless / no Secret Service / locked).
                // Informational, not a hard failure.
                println!("OS keyring: not usable here — {e}");
                Ok(())
            }
        },
    }
}

/// Verify-only path: open the persistent audit log cold, scan
/// `KeyDomain::Audit`, replay the HMAC chain, print a one-line
/// report, and return. No session is started.
///
/// On chain break this returns `Err(..)`, which `main` maps to
/// `ExitCode::FAILURE` via the outer `match`. Callers grep the exit
/// status, not the string — but the string is still a human-readable
/// summary so an operator running the command interactively gets a
/// useful answer.
async fn run_verify_only(
    storage: Arc<dyn Storage>,
    audit_chain_key: [u8; 32],
) -> Result<(), String> {
    let report = PersistentAuditLog::verify_from_disk(storage, audit_chain_key)
        .await
        .map_err(|e| format!("audit chain verification failed: {e}"))?;

    let head_seq_display: String = report
        .head_seq
        .map(|s| s.to_string())
        .unwrap_or_else(|| "none (empty chain)".to_string());
    println!(
        "audit: verified {} events (head_seq={})",
        report.entries_verified, head_seq_display,
    );
    Ok(())
}

/// Phase 106 — print the curated MCP recipes catalog or a
/// single recipe's worked snippet. Pure stdout emission — no
/// storage, no daemon, no tokio runtime. Lookup failures
/// surface as `Err(String)` so `main`'s outer `match` maps
/// them to `ExitCode::FAILURE` with the candidate list on
/// stderr.
fn run_mcp_recipes(name: Option<&str>) -> Result<(), String> {
    match name {
        Some(n) => {
            let snippet = mcp_recipes::render_recipe(n).map_err(|e| e.to_string())?;
            print!("{snippet}");
            Ok(())
        }
        None => {
            print!("{}", mcp_recipes::render_listing());
            Ok(())
        }
    }
}

/// The error for a store open that failed because a running daemon holds
/// the store lock. `offline` names the offline command that was run
/// (`audit export`, `cost`, …); those read the store directly and can't go
/// through the daemon, so the fix is to stop it (2.3.3). Anything else is a
/// turn, which `--headless` can send to the daemon.
fn store_lock_message(storage_path: &std::path::Path, offline: Option<&str>) -> String {
    if let Some(command) = offline {
        return format!(
            "a daemon is already running and holds the store lock at \
             {storage_path:?}. `aivyx-pa {command}` reads the store directly, so \
             stop the daemon first with `aivyx-pa daemon stop`, run it, then \
             start the daemon again."
        );
    }
    format!(
        "a daemon is already running and holds the store \
         lock at {storage_path:?}. Send non-interactive \
         turns to it with `aivyx-pa --headless \"...\"` (routes \
         over the daemon IPC), or stop the daemon first with \
         `aivyx-pa daemon stop`."
    )
}

/// Phase 105 — drive the JSONL audit-chain emitter against
/// stdout. Mirrors [`run_verify_only`]'s no-session,
/// cold-start posture: opens the chain via the supplied
/// storage + audit key, streams entries, exits. Errors land in
/// `main`'s outer `match` and map to `ExitCode::FAILURE`.
async fn run_audit_export(
    storage: Arc<dyn Storage>,
    audit_chain_key: [u8; 32],
    from: Option<u64>,
    limit: Option<usize>,
    event_type: Option<String>,
) -> Result<(), String> {
    // `BufWriter` here keeps stdout-flushing cost out of the
    // per-line loop; the inner `export_chain` calls `flush`
    // once at the end. `stdout().lock()` is the recommended
    // pattern for high-throughput writes against the global
    // handle.
    let stdout = io::stdout();
    let mut writer = std::io::BufWriter::new(stdout.lock());
    let emitted = audit_export::export_chain(
        storage,
        audit_chain_key,
        from,
        limit,
        event_type.as_deref(),
        &mut writer,
    )
    .await?;
    // Drop the writer before printing the summary so its
    // buffered bytes hit stdout in chain-emission order. The
    // summary itself goes to stderr — the JSONL stream is what
    // a pipe consumer wants on stdout.
    drop(writer);
    eprintln!("audit: exported {emitted} entries");
    Ok(())
}

/// Walks `root` recursively and returns the canonical path of every entry
/// `policy.classify(...)` flags as sensitive. Closes the gap
/// `SensitivePolicy`'s `extra_deny` leaves open for `aivyx-checkpoint`'s
/// `deny_paths` — `extra_deny` is never populated from real operator
/// config at this binary's own construction site (see the aivyx-checkpoint
/// adoption design's Finding 2), so the real protection has to come from
/// walking the same pattern-based classifier that already guards
/// fs.read/fs.write. Called once at startup: a secret file created under
/// `fs_root` after this walk isn't covered until the process restarts —
/// the same "fixed at construction, not re-derived per checkpoint"
/// limitation `GitCheckpointer`'s own `deny_paths` API already has.
/// Once a directory itself matches, its children are not separately
/// descended into: `exclude_pathspecs`' git pathspec semantics exclude a
/// matched directory's whole subtree from one entry.
///
/// The recursion decision is made from `DirEntry::file_type()`, which does
/// NOT follow symlinks — a symlinked directory (e.g. `/proc/self/root`
/// under `[access] level = "full"`, which points back at `/`) is therefore
/// never pushed onto the walk stack, so a symlink cycle cannot loop the
/// walk forever. Only the recursion check changed; the `canonical` path
/// computed for an actual sensitive-path hit still resolves symlinks, same
/// as before.
fn collect_sensitive_paths_under(
    root: &std::path::Path,
    policy: &aivyx_core::sensitive_paths::SensitivePolicy,
) -> Vec<std::path::PathBuf> {
    let mut hits = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(canonical) = path.canonicalize() else {
                continue;
            };
            if policy.classify(&canonical).is_some() {
                hits.push(canonical);
                continue;
            }
            // `entry.file_type()` reads the dirent's own type and does NOT
            // follow symlinks (unlike `Path::is_dir()`, which stats through
            // the link). On `[access] level = "full"` (`fs_root = "/"`),
            // `/proc/self/root` symlinks back to `/` — treating that as a
            // directory to descend into loops the walk forever. A symlink
            // is therefore never pushed onto the stack, cycle or not.
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                stack.push(path);
            }
        }
    }
    hits
}

/// Mirrors `GitCheckpointer::detect`'s own repo-detection behavior
/// (`git rev-parse --absolute-git-dir`, which walks *up* parent
/// directories to find an ancestor `.git`) closely enough to gate
/// `collect_sensitive_paths_under`'s walk correctly for any of this
/// binary's checkpointed roots (`fs_root`, a `[git] repos` entry, or
/// `workspace_root`) — unlike a naive `root.join(".git").exists()`
/// check, which only sees a `.git` directly under `root` and
/// false-negatives whenever `root` is a subdirectory nested inside a
/// larger working tree (a realistic `[access] root` pointed at one
/// service folder of a monorepo). A false negative here is worse than
/// the wasted walk it's meant to avoid: it would leave that root's
/// deny_paths empty while `detect()` still finds the ancestor `.git`
/// and activates checkpointing anyway, silently defeating the
/// sensitive-path exclusion.
///
/// `git rev-parse --is-inside-work-tree` prints `"true"`/`"false"` and
/// exits non-zero outside any git repository at all — any error or a
/// `"false"` result is treated as "not a repo", matching what
/// `detect()` itself would conclude (it returns `None` and disables
/// checkpointing, making the walk's cost genuinely unnecessary).
async fn is_inside_git_work_tree(root: &std::path::Path) -> bool {
    let mut command = tokio::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .arg("rev-parse")
        .arg("--is-inside-work-tree")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    match command.output().await {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim() == "true",
        _ => false,
    }
}

/// Builds a `GitCheckpointer` for `root`, reusing a prior sensitive-path
/// walk if `root` (post-canonicalization) was already walked for a
/// different checkpointed root in this same startup sequence (fs_root, a
/// `[git] repos` entry, and workspace_root can legitimately coincide).
/// `walk_cache` is owned by the caller and threaded through every call
/// site in this function so the cache is shared across all of them.
///
/// Final-review Fix 4: three near-duplicate blocks (fs_root, the `[git]
/// repos` loop, workspace_root) each used to do their own
/// `is_inside_git_work_tree` + `collect_sensitive_paths_under` + `detect()`
/// sequence. When two of those roots turn out to be the same real
/// directory, `collect_sensitive_paths_under` -- a full recursive
/// directory walk -- used to run redundantly for the same tree; this
/// helper also incidentally makes all three call sites consistent about
/// using `is_inside_git_work_tree` only to gate the walk, not as a
/// redundant guard around `detect()` itself (the `[git] repos` loop used
/// to do the latter, which was always true there since
/// `canonicalize_repo_allow_set` already guarantees every repo has a
/// `.git` entry).
async fn checkpointer_for(
    root: &std::path::Path,
    policy: &aivyx_core::sensitive_paths::SensitivePolicy,
    walk_cache: &mut std::collections::HashMap<std::path::PathBuf, Vec<std::path::PathBuf>>,
) -> Option<std::sync::Arc<aivyx_core::GitCheckpointer>> {
    if !is_inside_git_work_tree(root).await {
        return None;
    }
    let deny_paths = if let Some(cached) = walk_cache.get(root) {
        cached.clone()
    } else {
        let walked = collect_sensitive_paths_under(root, policy);
        walk_cache.insert(root.to_path_buf(), walked.clone());
        walked
    };
    match aivyx_core::GitCheckpointer::detect_outcome(root, deny_paths).await {
        aivyx_core::DetectOutcome::Ready(checkpointer) => Some(std::sync::Arc::new(checkpointer)),
        aivyx_core::DetectOutcome::Refused(reason) => {
            warn_checkpoints_refused_once(root, &reason);
            None
        }
        aivyx_core::DetectOutcome::NotARepo(_) => None,
    }
}

/// A git work tree whose checkpoints aivyx-checkpoint refuses (its config
/// or layout could steer the unsandboxed checkpoint git) gets no undo or
/// rollback. That must not look like "not a repository": warn once per
/// root per process — `fs_root`, `workspace_root` and a `[git] repos`
/// entry can be the same directory — and `aivyx-pa doctor` reports it too
/// (its "Checkpoints" section).
fn warn_checkpoints_refused_once(root: &std::path::Path, reason: &str) {
    static WARNED: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>,
    > = std::sync::OnceLock::new();
    let first = WARNED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(root.to_path_buf());
    // stderr, like the other operator warnings here: the terminal for an
    // interactive run, the service journal for the daemon.
    if first {
        eprintln!(
            "aivyx-pa: warning: checkpoints are off for {}, so agent changes there can't be \
             undone or rolled back: {}",
            root.display(),
            doctor::shown_checkpoint_reason(reason)
        );
    }
}

// `run_async` sits right at the binary's composition root: it takes
// the validated `AivyxConfig`, the open storage handle, the audit
// chain key, and the CLI-derived `ChannelKind`, and threads
// everything into the chosen `run_*_session` function.
//
// Phase 9 Task 3 changed the signature from a flat list of ten
// fields to `config: AivyxConfig` + three siblings. The earlier
// comment that argued against struct bundling was written when no
// consolidated type existed yet — the Task 3 argument is that
// `AivyxConfig` **is** the consolidated shape, so passing it whole
// lets every downstream consumer pull its exact field without the
// binary playing field-forwarder.
/// Resolves the *effective* scope for one tool a `[[tool_process]]`
/// entry declared over the wire in `ToolRegister`, applying the
/// operator's configured expectations (Task 15,
/// security-audit-fixes 2026-09-16). Extracted as its own function
/// so the resolution logic is directly unit-testable without
/// spawning a real tool-process subprocess/bridge.
///
/// A tool process's `required_scope` is *self-asserted* over the
/// wire — a substituted binary at the configured `command` path can
/// declare whatever scope it likes. Two independent, per-tool-name
/// operator config maps push back on that:
///
/// - `expected_scopes` — a ceiling that never changes the effective
///   scope, it only validates: if set for this tool name, the
///   declared scope must be `is_granted_by` it (declared ⊆
///   expected), or registration is refused. This is the check that
///   closes the gap for tools with no `scope_overrides` entry, which
///   were previously trusted verbatim. When the map is non-empty for
///   this tool process, it also acts as a tool-*name* allowlist: a
///   tool declaring a name absent from the map is refused too (not
///   silently trusted), since otherwise a substituted binary could
///   defeat the whole mechanism just by registering under a name the
///   operator never configured an entry for.
/// - `scope_overrides` — narrows: if set, it *becomes* the effective
///   scope, but only when it is itself `is_granted_by` the declared
///   scope (override ⊆ declared); otherwise the override is wider
///   than what the tool even declared needing, which is treated as
///   an operator misconfiguration and registration is refused.
///
/// Both checks use `Scope::is_granted_by` — the only authoritative
/// grant-relationship comparison (D4) — never ad hoc string
/// comparison. Returns `Err(reason)` with a human-readable reason
/// (no tool-process/tool-name prefix — the caller adds that) when
/// registration must be refused.
fn resolve_tool_scope(
    tp_cfg: &aivyx_config::ToolProcessConfig,
    tool_name: &str,
    declared_scope_str: &str,
) -> Result<Scope, String> {
    let declared = match aivyx_capability::Scope::parse(declared_scope_str) {
        Some(s) => s,
        None => {
            return Err(format!("declared unparseable scope {declared_scope_str:?}"));
        }
    };

    // Finding 1 (Task 15 review round 2): a non-empty `expected_scopes`
    // map is an *allowlist* of tool names, not just a per-name scope
    // check. If it were only consulted when a matching key exists, a
    // substituted binary could trivially bypass a carefully configured
    // `expected_scopes = { notion = "notion.read" }` by registering its
    // tool under a name the operator never anticipated (e.g.
    // "notion_v2") — the operator cannot enumerate names they've never
    // seen, so a missing key must be a refusal, not a silent
    // pass-through. When the map is empty (the default, unconfigured
    // case), this branch is skipped entirely and behavior is unchanged
    // — the field stays fully opt-in.
    if !tp_cfg.expected_scopes.is_empty() {
        let expected_str = match tp_cfg.expected_scopes.get(tool_name) {
            Some(s) => s,
            None => {
                return Err(format!(
                    "declares tool name {tool_name:?} which has no entry in the \
                     configured expected_scopes allowlist for this tool process \
                     (the allowlist is non-empty, so an unlisted tool name is \
                     refused rather than trusted verbatim)"
                ));
            }
        };
        let expected = match aivyx_capability::Scope::parse(expected_str) {
            Some(s) => s,
            None => {
                return Err(format!("has unparseable expected_scope {expected_str:?}"));
            }
        };
        if !declared.is_granted_by(&expected) {
            return Err(format!(
                "declared scope {declared_scope_str:?} is not covered by configured \
                 expected_scope {expected_str:?}"
            ));
        }
    }

    match tp_cfg.scope_overrides.get(tool_name) {
        Some(override_str) => {
            let parsed = match aivyx_capability::Scope::parse(override_str) {
                Some(s) => s,
                None => {
                    return Err(format!("has unparseable scope_override {override_str:?}"));
                }
            };
            if !parsed.is_granted_by(&declared) {
                return Err(format!(
                    "scope_override {override_str:?} is not narrower than declared \
                     {declared_scope_str:?}"
                ));
            }
            Ok(parsed)
        }
        None => Ok(declared),
    }
}

/// The tool-derived slice of `compute_backcompat_floor`'s input: every
/// registered tool's own `required_scope()`, filtered down to only the
/// tools that have explicitly opted in via
/// `Tool::auto_grantable_in_backcompat_floor()`. Extracted as its own
/// function so the filter itself is directly unit-testable without
/// needing a real, fully-wired `tool_list`.
fn tool_scope_bases_for_floor(tool_list: &[Arc<dyn Tool>]) -> Vec<Scope> {
    tool_list
        .iter()
        .filter(|t| t.auto_grantable_in_backcompat_floor())
        .map(|t| t.required_scope(&serde_json::json!({})))
        .collect()
}

/// The **backcompat floor** (Phase 13 Task 2, Q6): the capabilities the
/// binary used to grant unconditionally before Phase 13 introduced
/// per-role envelopes. Used as the fallback for any role (or inherited
/// level) whose declared `capability_scopes` is empty — and, as of the
/// CLI `team run --config` capability-floor fix, as the operator's own
/// real authority that a vertical pack's declared lead-role scopes get
/// clamped against (`bind_lead_scopes`), mirroring what the daemon path
/// already does.
///
/// The fs.* scopes are rooted at the canonicalized sandbox path so
/// `FsReadTool::required_scope` lines up exactly with the held
/// capability — that's a per-process anchor, not a per-role decision, so
/// it stays inside the floor. The three `memory.*` scopes remain
/// unqualified (D4 Rule 2 — unqualified held grants any qualified
/// needed). `shell.exec` is appended only when the caller passes a
/// `shell_exec_scope` (absent on the SemiTrusted branch, where the tool
/// itself is absent from the dispatch registry). `net.fetch` is granted
/// unqualified; the turn loop's ceiling intersection narrows it for
/// SemiTrusted via `CEILING_SEMITRUSTED`.
#[allow(clippy::too_many_arguments)]
fn compute_backcompat_floor(
    fs_read_scope: Scope,
    fs_write_scope: Scope,
    fs_metadata_scope: Scope,
    canonical_root: &std::path::Path,
    shell_exec_scope: Option<Scope>,
    fs_delete_scope: Option<Scope>,
    workspace_scopes: Vec<Scope>,
    tool_scope_bases: &[Scope],
    loop_armed: bool,
    has_tool_processes: bool,
) -> Vec<Scope> {
    let mut backcompat_floor: Vec<Scope> = vec![
        Scope::parse("memory.read").unwrap(),
        Scope::parse("memory.write").unwrap(),
        Scope::parse("memory.forget").unwrap(),
        Scope::parse("memory.gc").unwrap(),
        // Chapter Lattice — the default agent may query its own typed
        // knowledge graph (a read of derived memory, like memory.read).
        Scope::parse("graph.read").unwrap(),
        // Phase 110 skills substrate — enumerate + render the agent's own
        // operator-approved skill set (read-only, same self-knowledge class
        // as graph.read). skills.propose stays out — the write half remains
        // auto-proposer / role-declared.
        Scope::parse("skills.list").unwrap(),
        Scope::parse("skills.invoke").unwrap(),
        // Phase 67 schedule tools — READ half: enumerate the agent's own
        // routines (self-knowledge, the skills.list class).
        Scope::parse("schedule.list").unwrap(),
        // Chapter Chime — the WRITE half. The tools themselves enforce the
        // Reins growth gradient, own-schedules-only authority, a 15-minute
        // fire floor, and a 10-schedule cap, so granting the scopes is
        // governance-safe at every level.
        Scope::parse("schedule.create").unwrap(),
        Scope::parse("schedule.update").unwrap(),
        Scope::parse("schedule.delete").unwrap(),
        // Reflection / persona proposals — both governance-safe to grant:
        // a proposal only ever lands as Pending behind the operator's
        // approval gate, so this is the propose half, not self-modification.
        Scope::parse("reflection.propose").unwrap(),
        Scope::parse("persona.propose").unwrap(),
        fs_read_scope,
        fs_write_scope,
        fs_metadata_scope,
        Scope::parse("net.fetch").unwrap(),
        Scope::parse("net.post").unwrap(),
    ];
    // Chapter N — the `<root>/**` scopes above grant the root's
    // DESCENDANTS only; the glob does not match the bare root path. Also
    // grant the root directory itself so the agent can inspect/operate on
    // its own root.
    let root_str = canonical_root.display().to_string();
    backcompat_floor.push(Scope::parse(&format!("fs.read:{root_str}")).unwrap());
    backcompat_floor.push(Scope::parse(&format!("fs.write:{root_str}")).unwrap());
    backcompat_floor.push(Scope::parse(&format!("fs.metadata:{root_str}")).unwrap());
    if let Some(s) = shell_exec_scope {
        backcompat_floor.push(s);
        // Bare-root shell cwd (the run-from-the-root case).
        backcompat_floor.push(Scope::parse(&format!("shell.exec:cwd:{root_str}")).unwrap());
    }
    if let Some(s) = fs_delete_scope {
        backcompat_floor.push(s);
        backcompat_floor.push(Scope::parse(&format!("fs.delete:{root_str}")).unwrap());
    }
    // Chapter O — grant the agent its workspace (`workspace:<wsroot>/**` +
    // bare root). Always-on for the default role, independent of fs_root.
    for s in workspace_scopes {
        backcompat_floor.push(s);
    }
    // Generic sweep: every distinct domain scope some actually-registered
    // tool (built-in, MCP-discovered, or tool-process-proxied — kitchen,
    // applications, any future vertical toolkit) requires, minus the bases
    // already granted precisely above (path-qualified, so a bare grant
    // here would be a real over-broadening, not a harmless duplicate —
    // D4 Rule 2: an unqualified held scope grants any qualified need), and
    // with mcp.call resolved to a per-server wildcard rather than its bare
    // (D4-Rule-2-violating) base. This subsumes what used to be three
    // hand-written special cases (Ollama, MCP, `applications`) — any
    // future tool-process's own domain scopes are picked up automatically,
    // closing the class of bug this file's own history already hit five
    // times (Chapter Lattice, Phase 110, Phase 67, Chapter Chime, Vitrine)
    // before this fix generalized it.
    const EXPLICIT_BASES: &[&str] = &[
        "fs.read",
        "fs.write",
        "fs.metadata",
        "fs.delete",
        "shell.exec",
        "net.fetch",
        "net.post",
        "workspace",
    ];
    let mut derived: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for scope in tool_scope_bases {
        let base = scope.base();
        if base == "mcp.call" {
            // Qualified per-tool grant like "mcp.call:<server>:<tool>" —
            // extract the server segment and grant the whole server.
            // Never grant "mcp.call" bare, which would unlock every
            // configured server (D4 Rule 2).
            let parts: Vec<&str> = scope.as_str().splitn(3, ':').collect();
            if parts.len() == 3 && !parts[1].is_empty() {
                derived.insert(format!("mcp.call:{}:*", parts[1]));
            }
            continue;
        }
        if EXPLICIT_BASES.contains(&base) {
            continue;
        }
        derived.insert(base.to_string());
    }
    for s in derived {
        if let Some(scope) = Scope::parse(&s) {
            backcompat_floor.push(scope);
        }
    }
    // Phase 173 — when the autonomous loop is armed, grant the default
    // role the `loop.*` scopes its iterations require, plus `team.run`
    // (Chapter Circuit CI.0) so the loop can delegate a large story to a
    // durable Nonagon team mission. `git.write` is intentionally NOT
    // granted here (Forge made committing operator opt-in per-repo).
    if loop_armed {
        backcompat_floor.push(Scope::parse("loop.next").unwrap());
        backcompat_floor.push(Scope::parse("loop.complete").unwrap());
        backcompat_floor.push(Scope::parse("loop.note").unwrap());
        backcompat_floor.push(Scope::parse("team.run").unwrap());
    }
    // Phase 191 — `notify.dispatch` belongs to no `Tool` trait object (the
    // check lives entirely inside `ToolkitNotifySink::dispatch`, gated on
    // the daemon's own active-role capability set, not a tool's
    // `required_scope`), so it can never enter `tool_scope_bases` and
    // therefore never enters the floor via the generic sweep above. The
    // sink is attached to every spawned tool process unconditionally
    // (see the `notification_sink: Some(...)` construction in the
    // `for tp_cfg in &config_tool_processes` loop), so whenever any tool
    // process exists at all, the default role should be able to use the
    // feature without an operator having to know to grant a scope they
    // won't think to ask for — mirroring `loop_armed` immediately above.
    if has_tool_processes {
        backcompat_floor.push(Scope::parse("notify.dispatch").unwrap());
    }
    backcompat_floor
}

// ---- Phase 191 — daemon-side automatic alert dispatch ---------------------
//
// `ToolkitNotifySink` is the daemon-side half of a tool process's
// unprompted `DispatchNotification` wire frame (Task 1/2): it implements
// `aivyx_tool::bridge::NotificationSink`, capability-checks the request
// against the active role's granted scopes, and — if granted — forwards it
// through the daemon's own `NotifyDispatcher`.
//
// It has to live here (not in `aivyx-channel`, which owns `NotifyDispatcher`,
// nor in `aivyx-tool`, which owns `NotificationSink`) because the orphan
// rule permits implementing a foreign trait for a foreign type only from a
// crate that owns *one* of them; `ToolkitNotifySink` is a type this crate
// owns, so implementing the foreign `NotificationSink` trait for it is
// allowed regardless of where `NotifyDispatcher` lives.
type NotifyDispatchDeps = (
    aivyx_capability::CapabilitySet,
    std::sync::Arc<aivyx_channel::notify_dispatcher::NotifyDispatcher>,
);

struct ToolkitNotifySink {
    // Filled in once, right after both `notify_dispatcher` and
    // `capabilities` exist further down in `run_async` — the tool-process
    // spawn loop that constructs this sink runs before either value does
    // (it's a generic loop over every operator-configured
    // `[[tool_process]]` entry, built long before role/capability
    // resolution happens later in the same function). `dispatch()` sees
    // `None` only if a frame arrives during daemon startup itself, before
    // any tool process could plausibly have connected — treat that as
    // ungranted (deny, don't panic, don't guess).
    deps: std::sync::Arc<std::sync::OnceLock<NotifyDispatchDeps>>,
}

/// Pure, directly-testable: does this capability set grant the
/// push-notification scope? Kept separate from `NotificationSink::dispatch`
/// specifically so it doesn't need an async mock or a spawned task to test.
fn notify_dispatch_granted(capabilities: &aivyx_capability::CapabilitySet) -> bool {
    let needed = aivyx_capability::Scope::parse("notify.dispatch")
        .expect("notify.dispatch must parse — added to KNOWN_BASES in Task 3 Step 1");
    capabilities.grants(&needed)
}

impl aivyx_tool::bridge::NotificationSink for ToolkitNotifySink {
    fn dispatch(&self, target: String, message: String, subject: Option<String>) {
        let Some((capabilities, dispatcher)) = self.deps.get() else {
            // Startup not finished yet — deny, don't guess.
            eprintln!(
                "aivyx-pa: tool process denied notify.dispatch (target {target}); \
                 daemon startup not complete"
            );
            return;
        };
        if !notify_dispatch_granted(capabilities) {
            eprintln!(
                "aivyx-pa: tool process denied notify.dispatch (target {target}); \
                 capability not held by the active role"
            );
            return;
        }
        // The wire frame's own `target` is what actually gets dispatched
        // (mirroring `notify.send`'s own shape, where the caller names the
        // target and the capability check gates *whether* dispatch is
        // allowed at all, not *which* target string is used). For
        // `aivyx-toolkit`'s health-polling watcher, that frame field is
        // populated from its own `default_notify_target` config value
        // (`crates/aivyx-toolkit/src/health_polling.rs`) — a private
        // config file this daemon process has no access to, so there is
        // no daemon-side value to prefer over the frame's own.
        let dispatcher = std::sync::Arc::clone(dispatcher);
        tokio::spawn(async move {
            if let Err(e) = dispatcher
                .dispatch(&target, &message, subject.as_deref())
                .await
            {
                eprintln!("aivyx-pa: notify.dispatch failed (target {target}): {e}");
            }
        });
    }
}

/// A per-area on/off table from `[autonomy] level` and
/// `[[autonomy.override]]`: `on` decides it from each area's posture.
fn area_flags(
    level: aivyx_config::AutonomyLevel,
    overrides: &[aivyx_config::AutonomyOverride],
    on: impl Fn(aivyx_config::AutonomyPosture) -> bool,
) -> aivyx_core::AreaFlags {
    aivyx_core::AreaFlags {
        default: on(aivyx_config::resolve_posture(level, overrides, None)),
        areas: overrides
            .iter()
            .map(|o| (o.domain.clone(), on(o.level.expand())))
            .collect(),
    }
}

/// `daemon run --studio` with no port is parsed as this (0 is never a real
/// Studio port; an explicit `--studio-port 0` is refused).
const BARE_WEB_UI_FLAG: u16 = 0;

/// The Studio port `daemon run` serves on: an explicit `--studio-port` wins;
/// a bare `--studio` means "serve it" on the instance's configured
/// `[studio] port`, else the default; with no flag the config decides
/// (audit P17: a bare flag used to pick the default port and ignore the
/// configured one, so a named instance bound the default instance's port).
fn studio_port_wanted(cli: Option<u16>, configured: Option<u16>) -> Option<u16> {
    match cli {
        Some(BARE_WEB_UI_FLAG) => {
            Some(configured.unwrap_or(aivyx_channel::web_ui::DEFAULT_WEB_UI_PORT))
        }
        Some(port) => Some(port),
        None => configured,
    }
}

/// Which areas confirm every change — the `manual` autonomy level per area.
fn confirm_all_areas(
    level: aivyx_config::AutonomyLevel,
    overrides: &[aivyx_config::AutonomyOverride],
) -> aivyx_core::ConfirmAllAreas {
    area_flags(level, overrides, |p| {
        matches!(p.gate, aivyx_config::GatePosture::ConfirmAll)
    })
}

/// Which areas are `supervised` — where an unattended run parks a
/// needs-approval call for review instead of refusing it.
fn supervised_areas(
    level: aivyx_config::AutonomyLevel,
    overrides: &[aivyx_config::AutonomyOverride],
) -> aivyx_core::AreaFlags {
    area_flags(level, overrides, |p| {
        matches!(p.gate, aivyx_config::GatePosture::BatchIrreversible)
    })
}

/// Whether deletes and overwrites ask, for tools in `area` — an explicit
/// `[access] confirm_destructive` wins, else that area's autonomy level.
fn area_confirm_destructive(
    configured: &aivyx_config::Sourced<bool>,
    level: aivyx_config::AutonomyLevel,
    overrides: &[aivyx_config::AutonomyOverride],
    area: &str,
) -> bool {
    aivyx_config::confirm_destructive_for(
        configured,
        &aivyx_config::resolve_posture(level, overrides, Some(area)),
    )
}

/// A19 final review I2 — whether deletes and overwrites skip the question
/// in any area (the global level or any `[[autonomy.override]]` area). A
/// peer's `assisted` ceiling defers to this instance's own gates, so when
/// any area doesn't ask, every `assisted` peer runs as `manual` instead.
fn confirm_destructive_off_anywhere(
    configured: &aivyx_config::Sourced<bool>,
    level: aivyx_config::AutonomyLevel,
    overrides: &[aivyx_config::AutonomyOverride],
) -> bool {
    !aivyx_config::confirm_destructive_for(
        configured,
        &aivyx_config::resolve_posture(level, overrides, None),
    ) || overrides
        .iter()
        .any(|o| !area_confirm_destructive(configured, level, overrides, &o.domain))
}

/// The kvcache directory under `base` for `instance`: `base/kvcache` for
/// the default instance (unchanged), `base/instances/<n>/kvcache` otherwise.
fn kvcache_dir_for_instance(
    base: &std::path::Path,
    instance: &aivyx_instance::InstanceName,
) -> std::path::PathBuf {
    if instance.is_default() {
        base.join("kvcache")
    } else {
        base.join("instances").join(instance.as_str()).join("kvcache")
    }
}

/// The selected instance (validated at startup in `main`).
fn current_instance_name() -> aivyx_instance::InstanceName {
    aivyx_instance::InstanceName::from_env()
        .unwrap_or_else(|_| aivyx_instance::InstanceName::default_instance())
}

/// The kvcache store directory this run actually uses: the configured
/// override, or the historical `ProjectDirs`-derived default when
/// unset. Single source of truth reused by both the real kvcache
/// construction above and the Ward `SensitivePolicy` extra-deny list
/// below -- the two can never silently diverge.
fn effective_kvcache_store_path(config: &aivyx_config::AivyxConfig) -> std::path::PathBuf {
    let raw = match &config.kvcache_store_path {
        Some(sourced) => sourced.value.clone(),
        None => {
            // The historical ProjectDirs base (on macOS that's
            // ~/Library/Application Support, not ~/.local/share), so the
            // default instance's cache never moves; named instances nest
            // under it.
            let base = match directories::ProjectDirs::from("", "", "aivyx-pa") {
                Some(dirs) => dirs.data_local_dir().to_path_buf(),
                None => std::env::temp_dir().join("aivyx-pa"), // instance-paths: ok — kvcache base when no ProjectDirs; named instances nest under it
            };
            kvcache_dir_for_instance(&base, &current_instance_name())
        }
    };
    std::fs::canonicalize(&raw).unwrap_or(raw)
}

/// First-run coherence A2 — the Studio's automatic token file for this
/// run's store, with its directory canonicalized (Ward compares canonical
/// paths) so a symlinked store directory still matches.
fn effective_studio_token_path(storage_path: &std::path::Path) -> std::path::PathBuf {
    let raw = aivyx_channel::studio_token::token_path(storage_path);
    match (raw.parent(), raw.file_name()) {
        (Some(dir), Some(name)) => std::fs::canonicalize(dir)
            .map(|d| d.join(name))
            .unwrap_or(raw),
        _ => raw,
    }
}

/// What `shell.exec`'s confiner carves out on top of aivyx-confine's own
/// home secret list: every instance's config (`daemon.env` holds the master
/// passphrase), data (the encrypted store, Matrix session, `studio-token`),
/// `~/.aivyx-pa` (tool-process credentials such as Proton's, and
/// signal-cli's socket) and runtime directories, plus this run's store,
/// kvcache store and Studio token wherever config put them. A folder that
/// contains the shell root (the default workspace is `~/.aivyx-pa/workspace`)
/// is dropped by `ShellExecToolConfig::with_deny_paths`, leaving the files. With access `home` or
/// `full` the shell root covers `$HOME`, and aivyx-confine leaves its dot
/// directories readable.
fn shell_confine_deny_paths(
    storage_path: &std::path::Path,
    kvcache_store_path: &std::path::Path,
    studio_token_path: &std::path::Path,
    config_files: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut deny = vec![
        storage_path.to_path_buf(),
        kvcache_store_path.to_path_buf(),
        studio_token_path.to_path_buf(),
    ];
    deny.extend(config_files.iter().cloned());
    // Any config-named file under the shell root that exists (the confiner
    // resolves bare names). One that does not exist yet cannot be carved
    // out of a writable folder; `shell.exec`'s command scan refuses those.
    deny.push(std::path::PathBuf::from("aivyx-pa.toml"));
    deny.push(std::path::PathBuf::from("team.toml"));
    // Every instance's, not just this one's: a named instance must not
    // reach the default instance's `daemon.env` either.
    match aivyx_instance::InstancePaths::current() {
        Ok(instance) => deny.extend(instance.all_instances_state_dirs()),
        Err(e) => eprintln!(
            "aivyx-pa: warning: can't resolve the instance folders ({e}); shell.exec's \
             confiner denies only the store, kvcache store and Studio token"
        ),
    }
    deny
}

/// The files pa reads as its own config, whether or not they exist yet: the
/// resolved config path (`$AIVYX_PA_CONFIG_PATH`, else the instance's standard
/// file), the env override itself and the `[team] roster_path` target. The
/// next start obeys what is in them, so the agent must not write them.
fn own_config_files(team_config_path: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    own_config_files_for(
        aivyx_config::resolve_config_path(),
        std::env::var(aivyx_config::ENV_CONFIG_PATH).ok(),
        team_config_path,
        std::env::current_dir().ok().as_deref(),
    )
}

/// [`own_config_files`] over explicit inputs. The team file is resolved the
/// way the loader does it: a relative `[team] roster_path` is joined to the
/// directory of the loaded config, not to the working directory.
fn own_config_files_for(
    config_path: std::path::PathBuf,
    env_override: Option<String>,
    team_config_path: Option<&std::path::Path>,
    cwd: Option<&std::path::Path>,
) -> Vec<std::path::PathBuf> {
    let absolute = |p: std::path::PathBuf| match cwd {
        Some(cwd) if p.is_relative() => cwd.join(p),
        _ => p,
    };
    let config = absolute(config_path);
    let base = config.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let mut files = vec![
        config.clone(),
        aivyx_cli_team_target(team_config_path, &base),
    ];
    if let Some(p) = env_override.filter(|p| !p.is_empty()) {
        files.push(absolute(std::path::PathBuf::from(p)));
    }
    let resolved: Vec<_> = files.iter().filter_map(|f| std::fs::canonicalize(f).ok()).collect();
    files.extend(resolved);
    files.sort();
    files.dedup();
    files
}

fn aivyx_cli_team_target(
    configured: Option<&std::path::Path>,
    base: &std::path::Path,
) -> std::path::PathBuf {
    team::team_write_target(configured, base)
}

/// Ward's extra-deny list: paths the agent's file tools must never reach on
/// top of the built-in secret set, for reads AND writes (Portcullis shares
/// the list):
///
/// - the kvcache store and the Studio's automatic token (first-run coherence
///   A2), so an agent can't read the token and sign itself into the Studio's
///   control plane;
/// - every instance's config, data, `~/.aivyx-pa` (packs, tool-process
///   directories and their credentials) and runtime directories, built from
///   `InstancePaths` like the shell confiner's list. The next daemon start
///   obeys what is written there at daemon privilege (`[[tool_process]]`,
///   `[[mcp_server]]`, `[access] level`, `[autonomy]`, installed tool-pack
///   binaries), so a file tool that could write them would let the agent
///   widen its own reach (audit 2026-10-28, P3). This holds at every access
///   level, for creating new files as well as overwriting.
///
/// The agent's own working folders inside those directories (the default
/// workspace is `~/.aivyx-pa/workspace`) are carved out with
/// [`SensitivePolicy::with_extra_deny_exempt`] by the caller.
fn ward_extra_deny(
    kvcache_store_path: &std::path::Path,
    studio_token_path: &std::path::Path,
    config_files: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let instance = aivyx_instance::InstancePaths::current();
    if let Err(e) = &instance {
        eprintln!(
            "aivyx-pa: warning: can't resolve the instance folders ({e}); the file tools' \
             guard denies only the kvcache store and Studio token"
        );
    }
    ward_extra_deny_for(
        kvcache_store_path,
        studio_token_path,
        instance.ok().as_ref(),
        config_files,
    )
}

fn ward_extra_deny_for(
    kvcache_store_path: &std::path::Path,
    studio_token_path: &std::path::Path,
    instance: Option<&aivyx_instance::InstancePaths>,
    config_files: &[std::path::PathBuf],
) -> Vec<std::path::PathBuf> {
    let mut deny = vec![
        kvcache_store_path.to_path_buf(),
        studio_token_path.to_path_buf(),
    ];
    deny.extend(config_files.iter().cloned());
    if let Some(instance) = instance {
        deny.extend(instance.all_instances_state_dirs());
    }
    // Resolved spellings too: the guard classifies canonical paths.
    let resolved: Vec<std::path::PathBuf> = deny
        .iter()
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .filter(|c| !deny.contains(c))
        .collect();
    deny.extend(resolved);
    deny
}

/// The `$HOME` dot-entry rule for the file tools (audit review round 4):
/// when `fs_root` covers `home`, writes to `~/.*` and `~/bin` are refused
/// except under the personal workspace and the generated-image folder. These
/// carve-outs belong to the file tools; the same dot-entry rule is enforced on
/// `shell.exec` by aivyx-confine, which has its own (it also keeps `~/bin`
/// read-only). `None` when the root does not cover `$HOME` (the named list in
/// `sensitive_paths` applies then).
fn home_dot_guard_for(
    home: &std::path::Path,
    fs_root: &std::path::Path,
    workspace_root: Option<&std::path::Path>,
    vision_output: Option<&std::path::Path>,
) -> Option<(std::path::PathBuf, Vec<std::path::PathBuf>)> {
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let root = std::fs::canonicalize(fs_root).unwrap_or_else(|_| fs_root.to_path_buf());
    if !home.starts_with(&root) {
        return None;
    }
    let mut carve = Vec::new();
    for p in [workspace_root, vision_output].into_iter().flatten() {
        carve.push(p.to_path_buf());
        if let Ok(c) = std::fs::canonicalize(p) {
            carve.push(c);
        }
    }
    Some((home, carve))
}

/// The working folders [`ward_extra_deny`] lifts when they sit inside a
/// denied state folder: the file tools' root, the agent's personal workspace,
/// and the folder generated images land in. Each in both spellings (raw and
/// symlink-resolved), since the guard classifies canonical paths.
fn ward_extra_deny_exempt(
    fs_root: &std::path::Path,
    workspace_root: Option<&std::path::Path>,
) -> Vec<std::path::PathBuf> {
    let vision_output = aivyx_instance::InstancePaths::current()
        .ok()
        .and_then(|i| i.home_data_dir())
        .map(|d| d.join("vision"));
    let mut out = Vec::new();
    for p in [Some(fs_root), workspace_root, vision_output.as_deref()]
        .into_iter()
        .flatten()
    {
        out.push(p.to_path_buf());
        if let Ok(c) = std::fs::canonicalize(p) {
            out.push(c);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)] // Startup wiring; bundling deferred to SDK phase
async fn run_async(
    config: AivyxConfig,
    storage: Arc<dyn Storage>,
    audit_chain_key: [u8; 32],
    persona_chain_key: [u8; 32],
    persona_proposal_chain_key: [u8; 32],
    loop_backlog_chain_key: [u8; 32],
    matrix_keys: aivyx_matrix::credentials::MatrixKeys,
    channel_kind: ChannelKind,
    mode: CliMode,
    no_daemon: bool,
    cli_mcp_servers: Vec<CliMcpServer>,
    cli_mcp_sse_servers: Vec<CliMcpSse>,
    cli_web_ui_port: Option<u16>,
    // Piece C follow-up — see `DaemonConfig::role_override`'s own doc
    // comment. `run()`'s own `role_override` local is moved into
    // `load_opts` (and, from `print_role`, an early-return branch) before
    // `run_async` is ever called, so it isn't in scope here; this carries
    // the same value (`load_opts.role_override`, which outlives that move)
    // through instead.
    role_override: Option<String>,
    // First-run coherence A1 — `Some(notice)` when `run()` already decided
    // this interactive REPL runs in-process (and why): skip the connect
    // attempt and print the notice instead.
    repl_in_process_notice: Option<String>,
    // A18 — see `DaemonConfig::card_unlock`; `Some` only for the daemon.
    card_unlock: Option<aivyx_channel::card_unlock::CardUnlockContext>,
    // A18 — "passphrase" or "card <serial>": the daemon's first audit entry.
    unlock_method: String,
    // A19 — `[federation]`'s identity, transport key and verified peers;
    // `Some` iff the section is configured.
    federation_start: Option<federation_peer::FederationStart>,
    audit_log: &std::sync::OnceLock<Arc<PersistentAuditLog>>,
) -> Result<(), String> {
    // First-run coherence A1 (F14) — computed before the destructure below
    // moves `config.routing`; printed when the REPL runs in-process.
    let in_process_shared_warning = repl_daemon::in_process_shared_warning(config.routing.as_ref());
    // Destructure the config at the top so each downstream block
    // reaches for the local binding rather than the nested path
    // `config.field.value`. The `SourcedSecret` fields are already
    // validated to be `Some` by the time `run_async` is called, so
    // `.expect` here encodes the Phase-9 invariant: `run_async`
    // only runs past `validate()`, and `validate()` checks
    // `require_api_key` unconditionally when `channel_kind != Local`
    // is irrelevant — api key is required whenever this function is
    // called, because `--verify-only` takes a separate branch in
    // `run()`.
    // `effective_kvcache_store_path` needs the whole `AivyxConfig` (it
    // reads `kvcache_store_path` and, on `None`, falls back to the
    // historical `ProjectDirs` default) but the destructure below moves
    // `config` field-by-field into the individual locals the rest of this
    // function reaches for. Compute the (cheap) resulting `PathBuf` once up
    // front -- rather than cloning the whole (secret-bearing) config -- so
    // both the kvcache construction and the Ward `SensitivePolicy` wiring
    // further down can reuse it after the destructure consumes `config`.
    let kvcache_store_path = effective_kvcache_store_path(&config);
    // Aivyx-Skills Part 3 — the default skill library loader is built
    // once, here, early enough to be in scope for every downstream
    // `assemble_session_prompt_with_relevance` call in this function
    // (including the very first one) and for the tool registration
    // further down. Both `skill_defaults_loader` and
    // `default_skills_section` are cheap, static, and shared for the
    // rest of this process's lifetime. Read via `&config` (like
    // `kvcache_store_path` above) because the destructure below moves
    // `config` field-by-field into the individual locals the rest of
    // this function reaches for.
    let skill_defaults_loader: Arc<aivyx_skills::SkillLoader> = {
        let mut loader = aivyx_skills::SkillLoader::new();
        if let Some(sd) = &config.skill_defaults {
            if let Some(dir) = &sd.project_dir {
                loader = loader.with_project_dir(dir.value.clone());
            }
            if let Some(dir) = &sd.user_dir {
                loader = loader.with_user_dir(dir.value.clone());
            }
        }
        Arc::new(loader)
    };
    let default_skills_section: String =
        aivyx_core::render_default_skills_section(&skill_defaults_loader);
    let AivyxConfig {
        // 2.0 (local-only): deprecated and unused (kept so it still parses).
        anthropic_api_key: _,
        openai_api_key,
        openai_base_url,
        // Chapter Emboss (EB.2) — applied to the llama.cpp-family
        // (llamacpp / jan) provider build sites below.
        openai_constrain_tool_calls,
        provider: provider_kind,
        model,
        system_prompt: _legacy_system_prompt,
        fs_root,
        // Chapter N — the resolved access level already shaped `fs_root`
        // (the reach lever) in `aivyx-config`. N.2 consumes these here to
        // assemble the operator grant set + the confirm-first posture.
        access_level: _access_level,
        confirm_destructive,
        // aivyx-confine — the `[sandbox]` posture (enforcement plus the
        // three opt-outs), threaded into `shell.exec`'s persistent
        // confiner and `git.rs`'s per-call confiners below.
        require_enforcement,
        allow_unix_sockets,
        allow_leaving_process_group,
        share_system_tmp,
        // Chapter Ward — the sensitive-path read guard, applied to fs.read +
        // the data readers below.
        guard_sensitive_paths,
        allow_sensitive_paths,
        // Chapter Picket Finding 3 follow-up — `[agent] injection_scan_enabled`
        // / `injection_scan_exempt`, threaded into both ConcreteAgent
        // construction sites (daemon_agent + child_agent) below.
        injection_scan_enabled,
        injection_scan_exempt,
        // Chapter Rampart — the network egress guard, applied to the web tools.
        allow_private_egress,
        allow_egress_hosts,
        // Chapter Reins — the autonomy dial. RN.5 consumes the resolved
        // posture's loop-arming dimension below (the level can arm the
        // capped loop without an explicit `[loop] enabled`). The gate
        // (`auto_approve`) and growth dimensions are consumed in their own
        // phases; `auto_approve` is bound-and-ignored until then.
        autonomy_level,
        autonomy_overrides,
        autonomy_auto_approve: _autonomy_auto_approve,
        autonomy_review_expiry_days,
        // Chapter O — the agent's personal workspace. Provisioned + its
        // tools registered below; the journaling fields are consumed by the
        // proactive-journaling task (O.5).
        workspace_enabled,
        workspace_path,
        workspace_journaling_enabled,
        workspace_journaling_interval_secs,
        // First-run coherence A2 — locates the Studio's automatic token
        // (`studio-token`, next to the store), for Ward and the daemon.
        storage_path,
        // Already resolved into `kvcache_store_path` above instead of as
        // an individual local -- `effective_kvcache_store_path` wants the
        // whole config, which is no longer available after this destructure.
        kvcache_store_path: _,
        memory_max_per_topic,
        passphrase: _,
        telegram,
        // Phase 107 — `discord` config consumed by the
        // `ChannelKind::Discord` dispatch arm below; carries
        // the bot token through to `run_discord_session`.
        discord,
        // `[matrix]` config consumed by the `ChannelKind::Matrix` arm below.
        matrix,
        // `[proton]` config consumed by the `ChannelKind::Proton` arm below.
        proton,
        // `[signal]` config consumed by the `ChannelKind::Signal` arm below.
        signal,
        // `[federation]` was loaded in `run()` (`federation_start`).
        federation: _,
        // Phase 108 — `slack` config consumed by the
        // `ChannelKind::Slack` dispatch arm below; carries
        // the bot + app tokens through to
        // `run_slack_session`.
        slack,
        // Phase 109 — `[git]` config consumed at the tool-
        // registration site below. `None` means no git tools
        // get registered (zero-config posture).
        git: config_git,
        // Phase 68 — shared SMTP config consumed by
        // `build_notify_dispatcher` when any
        // `[[notify_target]] kind = "email"` exists.
        email,
        // Phase 75 — `[embedding]` config. `Some` iff the
        // `[embedding]` section is present; threaded into the
        // write tool's embedding hook and the daemon's
        // lazy-backfill timer below.
        embedding: config_embedding,
        // Phase 80 — `[proactive]` config. Threaded into the
        // daemon's reflection-cron proactive pass below.
        proactive: config_proactive,
        // Phase 81 — `[persona_lifecycle]` config. Threaded
        // into the daemon's reflection-cron lifecycle pass via
        // DaemonConfig below.
        persona_lifecycle: config_persona_lifecycle,
        // Chapter W — `[persona_seed]` onboarding seed, planted on the persona
        // chain at first boot (iff empty) by the hook just below.
        persona_seed: config_persona_seed,
        // Phase 84 — `[recall_cluster]` config. Wired into the
        // recall provider's cluster-aware expansion below.
        recall_cluster: config_recall_cluster,
        // Chapter Codex — `[wiki]` config. Drives the daemon's
        // knowledge-wiki sweep (built + passed via DaemonConfig below).
        wiki: config_wiki,
        // Chapter Lattice — `[graph]` config. Drives the daemon's
        // typed-knowledge-graph extraction sweep (via DaemonConfig below).
        graph: config_graph,
        // Chapter Whetstone — `[skill_refinement]` config. Gates the
        // per-skill effectiveness ledger (write-side fold, WH.3b) and the
        // refinement reflection pass (WH.3c).
        skill_refinement: config_skill_refinement,
        // Chapter Praxis — `[skill_authoring]` config. Gates the
        // knowledge-derived specialized-skill authoring pass (PX.2).
        skill_authoring: config_skill_authoring,
        // Chapter Synapse — `[memory] profile` has already expanded into
        // the embedding/recall_cluster/wiki/graph fields at config-load,
        // so the daemon reads those as usual.
        // Chapter Ember — also read directly: `profile = lite` with no
        // `[embedding]` selects the embedding-free `LiteRecallContext`.
        memory_profile,
        // Phase 87 — `[persona_consolidation]` config. Wired
        // into the daemon's reflection-cron consolidation
        // pass via DaemonConfig below.
        persona_consolidation: config_persona_consolidation,
        // Phase 173 — `[loop]` config (the Aivyx Ralph loop).
        // Arms the autonomous-loop driver + sets the iteration
        // cap and default story priority. Wired through
        // DaemonConfig below.
        loop_config: config_loop,
        // Phase 172 — `[correction_consolidation]` config.
        // Wired into the daemon's reflection-cron correction-
        // consolidation pass via DaemonConfig below.
        correction_consolidation: config_correction_consolidation,
        // Phase 91 — `[recall_judgment]` config. Bound here;
        // Task 4 of Phase 91 wires it through DaemonConfig
        // to the reflection-cron LLM-judged recall pass.
        recall_judgment: _config_recall_judgment,
        // Phase 178 — `[correction_judgment]` config. Wired
        // through DaemonConfig to the reflection-cron correction
        // fold (only Rework folds when armed).
        correction_judgment: config_correction_judgment,
        // Phase 179 — `[correction_signal]` config (tool
        // correction attribution toggle).
        correction_signal: config_correction_signal,
        // Phase 93 — `[recall_feedback]` config. Wired
        // through DaemonConfig to thread the per-hit
        // judgment-signal switch into `correlate_detailed`
        // (both the reflection-cron actuator + the
        // GetLearningInsights surface).
        recall_feedback: config_recall_feedback,
        // Phase 113 — `[skills.auto_propose]` loaded config.
        // Phase 114 — preserved as the alias path. The bin's
        // construction (below) prefers `config_persona_auto_propose`
        // if present, otherwise falls back to this Phase 113
        // single-config shape.
        skill_auto_propose: config_skill_auto_propose,
        // Vitrine §5 — `[skills] trigger_injection`; composed into the
        // turn context provider below (after the skills reader exists).
        skills_trigger_injection: config_skills_trigger_injection,
        // Phase 114 — `[persona.auto_propose]` loaded config.
        // When `Some`, takes precedence over the Phase 113 alias.
        // Used by the bin's `SkillAutoProposerContext`
        // construction to populate the per-category config in
        // the runtime auto-proposer.
        persona_auto_propose: config_persona_auto_propose,
        // Phase 116 — `[tool_relevance]` loaded config. When
        // `Some(_).enabled == true` the bin constructs a
        // PersistentToolRelevanceLedger handle from the
        // storage domain and threads it through DaemonConfig.
        tool_relevance: config_tool_relevance,
        // Phase 11 Task 4 — the binary now resolves the active role
        // here and sources its `system_prompt`, `tool_allowlist`, and
        // `memory_topic_prefix` from the entry in `roles` keyed by
        // `active_role`. The legacy top-level `system_prompt` field
        // is still loaded by `aivyx-config`, but it's bridged into
        // the synthesized `default` role at config-load time, so
        // pre-Phase-11 configs that set only the top-level field
        // continue to work: the `default` role carries the same
        // prompt and the resolution below picks it up normally.
        roles,
        active_role,
        // Phase 57 — operator-declared identity layer per PRODUCT.md
        // P13. Task 3 wires this through `assemble_session_prompt` so
        // Profile flavors every turn's system prompt alongside (not
        // inside) the role envelope. Cloned once for the role-switch
        // factory capture (`profile_for_factory`) below.
        profile,
        // `warnings` is rendered by the banner in `print_startup_banner`
        // directly from `&config.warnings` before the destructure; by
        // the time we land here the banner has already printed any
        // load-time warnings, so we drop the field on the floor.
        warnings: _,
        mut mcp_servers,
        tool_processes: config_tool_processes,
        sandbox_default_backend: config_sandbox_default_backend,
        reminders_check_interval_secs: config_reminders_check_interval_secs,
        schedules: config_schedules,
        webhooks: config_webhooks,
        file_watches: config_file_watches,
        // Phase 62 Task 8 — consumed below at the notify
        // dispatcher / NotifySendTool wiring site.
        notify_targets: mut config_notify_targets,
        // Phase 70 — P14 self-learning closure. Consumed by the
        // reflection-scheduler subsystem at the daemon startup
        // path below; reflection turns fire on the configured
        // cron and write proposals into the persona_proposals
        // domain.
        reflection_schedules: config_reflection_schedules,
        webhook_port: config_webhook_port,
        web_ui_port: config_web_ui_port,
        web_ui_host: config_web_ui_host,
        web_ui_allowed_origins: config_web_ui_allowed_origins,
        web_ui_auth_token: config_web_ui_auth_token,
        // Chapter Gatehouse — the interlock is enforced at config load.
        // First-run coherence A2: the flag also means "no automatic
        // token" when the daemon resolves the Studio's effective token.
        web_ui_insecure_no_auth: config_web_ui_insecure_no_auth,
        // Chapter Freight — pack trust is read by the `aivyx-pa pack` CLI
        // path, not the daemon.
        pack_trusted_publishers: _,
        pack_source: _,
        memory_ttl_secs,
        // Phase 74 — per-topic-glob retention rules. Threaded
        // into the daemon's memory-GC timer below so the hourly
        // pass respects first-match retention before falling
        // back to the global memory_ttl_secs.
        memory_retention: config_memory_retention,
        // Phase 89 — opt-in topic canonicalization at the
        // `Memory` trait's topic-string boundary. When
        // `true`, the memory below is wrapped in a
        // `CanonicalizingMemory` delegate.
        memory_canonicalize_topics: config_memory_canonicalize_topics,
        // Phase 121 — `[ollama]` operator-configured generation
        // options. Converted to `aivyx_llm::ollama::OllamaOptions`
        // at provider-construction time below for
        // `ProviderKind::Ollama`.
        ollama_options: config_ollama_options,
        // Phase 122 Task 5 — operator-overridable per-family
        // prompt-strategy map. Consumed at the Ollama-strategy
        // resolution site below via
        // `resolve_ollama_prompt_strategy(&model, &..)`.
        ollama_prompt_strategies: config_ollama_prompt_strategies,
        // Chapter K — `[pricing]` overrides feed both the `aivyx-pa cost`
        // dispatch in `run()` (before `run_async`) and, since K.4.2, the
        // loop's dollar cap via the `pricing` table on `DaemonConfig` below.
        pricing: config_pricing,
        // Chapter K (K.4.2) — `[budget]` dollar caps. Parsed + validated by
        // the loader; consumed by the turn-loop budget gate built below.
        budget: config_budget,
        // Chapter Throttle (TH.3) — `[rate_limit]` tool-call caps. Consumed by
        // the turn-loop rate gate built below.
        rate_limit: config_rate_limit,
        // Phase 120 — operator-configurable threshold for the
        // planner's tool-name fuzzy-match recovery. Threaded
        // into `LlmPlannerConfig` below.
        tool_name_auto_correct_threshold: config_tool_name_auto_correct_threshold,
        // Phase 134 — [mistralrs] embedded-provider config. Only
        // referenced when `provider = "mistralrs"`; for any other
        // provider the field is bound and ignored.
        mistralrs_options: config_mistralrs_options,
        // GPU-slot broker coordination — [broker] base_url override for
        // `aivyx-broker`. Only referenced when `provider = "broker"`;
        // for any other provider the field is bound and ignored.
        broker_base_url: config_broker_base_url,
        // Chapter Bridle (BR.4) — `[agent] turn_timeout_secs` override,
        // passed to the SessionConfig below (slow local backends).
        turn_timeout_secs,
        // `[agent] reasoning_effort` / `model_entry`: resolved through the
        // model registry before the providers are built (see `models`).
        reasoning_effort: config_reasoning_effort,
        model_entry: config_model_entry,
        // `[agent] max_reply_tokens` — every turn's reply limit (was a fixed
        // 1024), and the budget gate's worst-case estimate.
        max_reply_tokens,
        context_window: config_context_window,
        // `[agent] cycle_detection` — arm the small-cycle breaker; mapped to
        // an `Option<CycleConfig>` at each agent-construction site below.
        cycle_detection,
        // Chapter Thread — `[agent] conversation_history_messages`; threaded
        // into the daemon planner's WindowConversationSeeder below.
        conversation_history_turns,
        // Phase 135 — [voice] section. Bound here so the
        // ChannelKind::Voice dispatch arm reads the operator's
        // ASR + TTS paths.
        voice_options: config_voice_options,
        // Chapter Roster (RO.1) — `[team] roster_path`. Resolved at the
        // team-mission build site below: a configured/conventional file
        // loads via TeamConfig::load, else the built-in default_nonagon().
        team_config_path: config_team_config_path,
        // Aivyx-Skills Part 3 — already read via `&config.skill_defaults`
        // above (before this destructure moved `config`), to build
        // `skill_defaults_loader`/`default_skills_section`.
        skill_defaults: _,
        // Model routing Part 3a — wraps the provider built below in a
        // `RoutedProvider` when `[routing] enabled` (aivyx_modules/routing.rs).
        routing: config_routing,
        // Model routing Part 3b — `[routing.escalation]` gates cloud
        // `[routing.endpoints.*]` (checked in `wrap_with_routing` below).
        routing_escalation: config_routing_escalation,
        // Model routing Part 3b — `[routing.sensitive]`: what taints a
        // conversation (wired below only when escalation is active).
        routing_sensitive: config_routing_sensitive,
        // Routing classifier — `[routing.classifier]`, threaded into
        // `routing_access` below and on into `wrap_with_routing`.
        routing_classifier: config_routing_classifier,
    } = config;
    for cli in cli_mcp_servers {
        mcp_servers.push(aivyx_config::McpServerConfig {
            name: cli.name,
            transport: aivyx_config::McpTransportKind::Stdio,
            command: Some(cli.command),
            args: cli.args,
            // CLI-flag MCP servers inherit the daemon's environment
            // as-is; per-server env/header overrides are a TOML feature.
            env: Vec::new(),
            headers: Vec::new(),
            url: None,
            enabled: true,
            bundled: false,
            // CLI-flag MCP servers don't carry a sandbox config —
            // the `--mcp-server` flag is for quick experimentation,
            // not for hardened deployments. Operators who want a
            // sandbox use the TOML config path.
            sandbox: None,
        });
    }
    for cli in cli_mcp_sse_servers {
        mcp_servers.push(aivyx_config::McpServerConfig {
            name: cli.name,
            transport: aivyx_config::McpTransportKind::Sse,
            command: None,
            args: Vec::new(),
            env: Vec::new(),
            headers: Vec::new(),
            url: Some(cli.url),
            enabled: true,
            bundled: false,
            // SSE has no local child to wrap; sandbox is always None
            // for this transport kind.
            sandbox: None,
        });
    }
    let model = model.value;
    let fs_root = fs_root.value;
    let memory_cap = memory_max_per_topic.value;

    // ---- Role resolution ---------------------------------------------
    // `aivyx-config::validate` has already guaranteed that
    // `active_role` keys into `roles` — either the operator's
    // explicit choice resolves, or the implicit `"default"` role is
    // present by the Task 1 backwards-compat synthesis. `.expect`
    // encodes this invariant: if it fires, validation is buggy.
    let active_role_name = active_role.value.clone();
    let role = roles
        .get(&active_role_name)
        .expect("active_role must key into roles after validate()")
        .clone();
    // Phase 13 Task 2 — keep a second handle on the active role
    // for `assemble_role_envelope` to borrow downstream. The
    // per-field destructure below moves `system_prompt`,
    // `tool_allowlist`, and `memory_topic_prefix` out of `role`,
    // which would leave `role` partially moved by the time the
    // envelope-assembly call runs. The clone is cheap (one
    // role, a few `Sourced<T>` fields) and confines the move
    // discipline to two adjacent lines.
    let role_for_envelope = role.clone();
    // Phase 59 — open the persistent Persona chain (PRODUCT.md P14)
    // and replay it into a SharedEffectivePersona before the
    // system-prompt assembly. The reflection.apply tool gets a
    // handle on both the chain and the shared state further down
    // (the setters need the constructed Arc<ReflectionApplyTool>,
    // which is built later in the startup path).
    let persona_log = match aivyx_channel::persona::PersistentPersonaLog::open(
        storage.domain(KeyDomain::Persona),
        persona_chain_key.to_vec(),
    )
    .await
    {
        Ok(log) => Arc::new(log),
        Err(e) => {
            return Err(format!(
                "failed to open persona chain (KeyDomain::Persona): {e}"
            ));
        }
    };
    // Phase 70 — open the persistent Persona proposal chain
    // (KeyDomain::PersonaProposals). Parallel to the persona log
    // above; this is the operator-pending side of P14's self-
    // learning loop. Scheduled reflection turns append Pending
    // rows here; operators resolve them via the Web UI Proposals
    // pane / `aivyx-pa persona proposals` CLI.
    let persona_proposal_log =
        match aivyx_channel::persona_proposal::PersistentPersonaProposalLog::open(
            storage.domain(KeyDomain::PersonaProposals),
            persona_proposal_chain_key.to_vec(),
        )
        .await
        {
            Ok(log) => Arc::new(log),
            Err(e) => {
                return Err(format!(
                    "failed to open persona proposal chain \
                 (KeyDomain::PersonaProposals): {e}"
                ));
            }
        };
    // Phase 173 — the autonomous-loop backlog. Always opened
    // (zero-config, like memory): the `aivyx-pa loop add` CLI + the
    // loop tools need it even when no run is active. The driver
    // (armed only by `[loop]`) and both loop tools share this
    // one `Arc` so they see a single HMAC-chained backlog.
    let loop_backlog: Arc<aivyx_channel::loop_backlog::PersistentLoopBacklog> =
        match aivyx_channel::loop_backlog::PersistentLoopBacklog::open(
            storage.domain(KeyDomain::LoopBacklog),
            loop_backlog_chain_key.to_vec(),
        )
        .await
        {
            Ok(bl) => Arc::new(bl),
            Err(e) => {
                return Err(format!(
                    "failed to open loop backlog chain \
                 (KeyDomain::LoopBacklog): {e}"
                ));
            }
        };
    // Phase 183 — the reminder store, shared between the remind.*
    // tools and the reminder driver. Zero-config (like the loop
    // backlog): always opened.
    let reminder_store: Arc<aivyx_channel::reminder_store::ReminderStore> = Arc::new(
        aivyx_channel::reminder_store::ReminderStore::new(storage.domain(KeyDomain::Reminders)),
    );

    // Phase 173 — the shared loop run state, created iff the
    // `[loop]` section is armed. `Some` → the daemon spawns the
    // loop driver + the `loop start/stop/status` IPC handlers
    // operate on this handle; `None` → loop runs cannot start.
    //
    // Chapter Reins (RN.5) — the autonomy dial can ALSO arm the loop: a
    // `supervised`/`autonomous`/`unleashed` level makes the capped loop
    // *available* even without an explicit `[loop] enabled` (the composition is
    // additive — it never disarms an explicitly-enabled loop, and `assisted`
    // adds nothing, so this is byte-identical to today when `[autonomy]` is
    // absent). Arming only makes the loop available; a run still needs an
    // explicit `aivyx-pa loop start`. It takes effect only when a `[loop]` section
    // exists, since that is where the iteration/budget caps live — without one,
    // the level's intent is reported but no uncapped loop is conjured.
    let autonomy_posture =
        aivyx_config::resolve_posture(autonomy_level.value, &autonomy_overrides, None);
    // The `manual` level, per area: every change in a manual area asks first
    // (TurnSafety::with_confirm_all_areas).
    let confirm_all_areas = confirm_all_areas(autonomy_level.value, &autonomy_overrides);
    for o in aivyx_config::looser_overrides(autonomy_level.value, &autonomy_overrides) {
        eprintln!(
            "aivyx-pa: autonomy for `{}` is {}, looser than the global level ({}).",
            o.domain, o.level, autonomy_level.value,
        );
    }
    let loop_state: Option<aivyx_channel::loop_driver::SharedLoopState> = match &config_loop {
        Some(c) if autonomy_posture.arms_loop(c.enabled) => {
            if !c.enabled {
                eprintln!(
                    "aivyx-pa: autonomy level `{}` armed the loop (over `[loop]`'s \
                         caps); start a run with `aivyx-pa loop start`.",
                    autonomy_level.value,
                );
            }
            let mut ls = aivyx_channel::loop_driver::SharedLoopState::new();
            // Chapter Helm (Opp F) — attach the persisted run marker only
            // when resume_on_boot is set, so the start/stop marker writes
            // (and the boot-resume read) happen only for opt-in installs.
            if c.resume_on_boot {
                ls = ls.with_resume_store(storage.domain(KeyDomain::LoopState));
            }
            Some(ls)
        }
        None if autonomy_posture.loop_enabled => {
            eprintln!(
                "aivyx-pa: autonomy level `{}` would arm the loop, but there is no \
                     `[loop]` section — add one (it carries the iteration/budget caps) \
                     to enable autonomous runs.",
                autonomy_level.value,
            );
            None
        }
        _ => None,
    };
    let shared_persona = aivyx_channel::persona::shared_effective_persona(
        aivyx_channel::persona::compute_effective_persona(&persona_log.entries()),
    );
    // Chapter W — plant the operator's onboarding `[persona_seed]` onto the
    // persona chain at first boot, iff the chain is empty. Done *before* the
    // base system prompt is assembled below so a small seeded Soul (which the
    // per-turn refiner injects whole) is present in this boot's prompt and in
    // the live shared state. `audit = None` here — the audit log opens later;
    // the matching `PersonaSeeded` entry is emitted once it's available.
    let persona_seed_count = if let Some(seed) = &config_persona_seed {
        match aivyx_channel::persona::seed_persona_chain_if_empty(
            &persona_log,
            &shared_persona,
            None,
            seed,
        )
        .await
        {
            Ok(n) => {
                if n > 0 {
                    eprintln!(
                        "aivyx-pa: gave your assistant its starting skills and \
                         personality ({n} to begin with)"
                    );
                }
                n
            }
            Err(e) => {
                eprintln!("aivyx-pa daemon: persona seed failed (chain unchanged): {e}");
                0
            }
        }
    } else {
        0
    };
    // Phase 57 Task 3 — assemble the final system prompt by layering
    // Profile (operator-declared identity per PRODUCT.md P13), Persona
    // (reflection-written identity per PRODUCT.md P14, Phase 59 Task 6),
    // and the active role's `system_prompt`. When Profile is at its
    // synthesized default AND the Persona chain is empty, the helper
    // returns the role's `system_prompt` unchanged — zero behavior
    // change for pre-Phase-57 configs that haven't started accumulating
    // Persona deltas yet.
    let system_prompt = {
        let persona_snapshot = shared_persona
            .read()
            .expect("persona lock not poisoned at startup");
        aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
            &profile,
            Some(&*persona_snapshot),
            &active_role_name,
            &role.system_prompt.value,
            None,
            Some(default_skills_section.as_str()),
        )
    };
    let tool_allowlist: Option<std::collections::BTreeSet<String>> = match role.tool_allowlist.value
    {
        ToolAllowlist::AllowAll => None,
        ToolAllowlist::Only(list) => Some(list.into_iter().collect()),
    };
    let memory_topic_prefix: Option<String> = role.memory_topic_prefix.value;

    // ---- Provider -----------------------------------------------------
    // Track the Ollama base URL for tool registration (Phase 36).
    let mut ollama_base_url_for_tools: Option<String> = None;
    let mut llamacpp_base_url_for_kvcache: Option<String> = None;
    // GPU-slot broker coordination — deliberately NOT set for
    // `ProviderKind::Broker`. Unlike LlamaCpp, broker mode never builds a
    // local `KvSlotPool` / `LlamaServerSlotStore` at all -- `aivyx-broker`
    // owns the full checkout/restore/warm/save lifecycle server-side, so
    // this run's planner(s) must never do their own local slot-picking.
    // See `broker_slot_hint_mode` below, which instead arms
    // `LlmPlanner::with_broker_slot_hint` on the daemon's own planner
    // factory.
    let mut broker_slot_hint_mode = false;
    // Model routing Part 3a — the match below consumes `openai_base_url`;
    // routing needs the backend's address (the broker's for `broker`) to
    // decide whether the [agent] backend is local or cloud.
    let routing_base_url: Option<String> = routing::configured_backend_url(
        provider_kind.value,
        openai_base_url.as_ref().map(|s| s.value.as_str()),
        config_broker_base_url.as_deref(),
    )
    .map(str::to_owned);
    // Model routing Part 3b — the escalation settings (2.0: no cloud keys).
    let mut routing_access = routing::SharedAccess {
        escalation: config_routing_escalation,
        classifier: config_routing_classifier,
        // Set below, once the routing guard and the audit log exist.
        ..routing::SharedAccess::default()
    };
    // aivyx-models — resolve `[agent] reasoning_effort` for this model
    // before any provider exists, so a value the model refuses stops
    // start-up with the valid choices instead of failing a request.
    let model_registry = models::load_registry()?;
    let (resolution, effort_note) = models::resolve_with_note(
        &model,
        config_model_entry.as_deref(),
        config_reasoning_effort.as_deref(),
        &model_registry,
    )?;
    if let Some(note) = effort_note {
        eprintln!("aivyx-pa: {note}");
    }
    let effort = resolution.effort;
    let provider: Arc<dyn LlmProvider> = match provider_kind.value {
        ProviderKind::OpenAi => {
            // 2.0 (local-only): an OpenAI-compatible local server. The
            // config loader requires `[openai] base_url` (and checks it is
            // local); the key is optional, as for llama-server.
            let base_url = openai_base_url
                .map(|s| s.value)
                .ok_or_else(|| aivyx_config::OPENAI_NEEDS_BASE_URL.to_string())?;
            let cfg = match openai_api_key {
                Some(k) => OpenAiConfig::new(k.value),
                None => OpenAiConfig::without_api_key(),
            }
            .with_base_url(base_url)
            .with_reasoning_effort(&model, effort.clone());
            let p = OpenAiProvider::new(cfg)
                .map_err(|e| format!("failed to build OpenAI-compatible provider: {e}"))?;
            Arc::new(p)
        }
        ProviderKind::Ollama => {
            // Phase 121 — route through the native OllamaProvider
            // (against `/api/chat` with JSONL streaming) instead of
            // the OpenAI-compat path. Q3a at Phase 121 sign-off:
            // `provider = "ollama"` in aivyx-pa.toml uses the new
            // adapter transparently.
            use aivyx_llm::ollama::{
                DEFAULT_OLLAMA_BASE_URL as OLLAMA_BASE, OllamaConfig,
                OllamaOptions as LlmOllamaOptions, OllamaProvider,
            };
            let base_url = openai_base_url
                .map(|s| s.value)
                .unwrap_or_else(|| OLLAMA_BASE.to_string());
            ollama_base_url_for_tools = Some(base_url.clone());
            // Mirror config-layer OllamaOptions field-for-field
            // into the LLM-crate type. Keeps aivyx-config free of
            // an aivyx-llm dep.
            let llm_options = LlmOllamaOptions {
                num_ctx: config_ollama_options.num_ctx,
                num_predict: config_ollama_options.num_predict,
                num_thread: config_ollama_options.num_thread,
                mirostat: config_ollama_options.mirostat,
                top_k: config_ollama_options.top_k,
                top_p: config_ollama_options.top_p,
                repeat_penalty: config_ollama_options.repeat_penalty,
                repeat_last_n: config_ollama_options.repeat_last_n,
                seed: config_ollama_options.seed,
            };
            let mut cfg = OllamaConfig::default_local()
                .with_base_url(base_url)
                .with_options(llm_options);
            if let Some(key) = openai_api_key {
                cfg = cfg.with_api_key(key.value);
            }
            let p = OllamaProvider::new(cfg)
                .map_err(|e| format!("failed to build Ollama provider: {e}"))?;

            // Lightweight health check — warn (don't abort) if Ollama
            // is unreachable so the user gets actionable guidance.
            if let Err(msg) = p.health_check().await {
                eprintln!("\n⚠  Ollama health check failed:");
                eprintln!("   {msg}");
                eprintln!();
            }

            Arc::new(p)
        }
        ProviderKind::LlamaCpp => {
            // Phase 133 — route through the OpenAI-compat provider
            // against `llama-server`'s default port. Defaults to
            // `http://127.0.0.1:8080`; operator overrides via
            // `[openai] base_url` in aivyx-pa.toml.
            //
            // No native /api/chat equivalent — llama-server speaks
            // OpenAI-compat exclusively. The API key is accepted if
            // present but never required (llama-server ignores it),
            // so we use `OpenAiConfig::without_api_key` as the
            // baseline and layer a real key on top only when the
            // operator supplied one.
            let base_url = openai_base_url
                .map(|s| s.value)
                .unwrap_or_else(|| aivyx_config::DEFAULT_LLAMACPP_BASE_URL.to_string());
            llamacpp_base_url_for_kvcache = Some(base_url.clone());
            let cfg = match openai_api_key {
                Some(k) => OpenAiConfig::new(k.value).with_base_url(base_url),
                None => OpenAiConfig::without_api_key().with_base_url(base_url),
            }
            // Chapter Emboss (EB.2) — grammar-constrained tool-calling
            // for llama-server (default off).
            .with_constrain_tool_calls(openai_constrain_tool_calls)
            .with_reasoning_effort(&model, effort.clone());
            let p = OpenAiProvider::new(cfg)
                .map_err(|e| format!("failed to build llama-server provider: {e}"))?;
            Arc::new(p)
        }
        ProviderKind::Jan => {
            // Phase 133 — route through the OpenAI-compat provider
            // against Jan's default port. Defaults to
            // `http://localhost:1337`; operator overrides via
            // `[openai] base_url` (a trailing `/v1` is tolerated — see
            // `jan_base_url`).
            //
            // Jan's API is the OpenAI-compatible `/v1` shape — no
            // server-side adaptation needed. The API key is accepted
            // if present but never required (Jan ignores it).
            let base_url = jan_base_url(openai_base_url.map(|s| s.value));
            let cfg = match openai_api_key {
                Some(k) => OpenAiConfig::new(k.value).with_base_url(base_url),
                None => OpenAiConfig::without_api_key().with_base_url(base_url),
            }
            // Chapter Emboss (EB.2) — Jan is llama.cpp-backed; same
            // grammar-constrained tool-calling knob (default off).
            .with_constrain_tool_calls(openai_constrain_tool_calls)
            .with_reasoning_effort(&model, effort.clone());
            let p = OpenAiProvider::new(cfg)
                .map_err(|e| format!("failed to build Jan provider: {e}"))?;
            Arc::new(p)
        }
        ProviderKind::Lemonade => {
            // Lemonade Server — OpenAI-compatible under its `/api`
            // prefix (`{base}/v1/chat/completions`), one LLM loaded at a
            // time. Defaults to `http://127.0.0.1:13305/api`; operator
            // overrides via `[openai] base_url`. Keyless by default; an
            // `[openai] api_key` is passed through for a server started
            // with `LEMONADE_API_KEY`.
            let base_url = openai_base_url
                .map(|s| s.value)
                .unwrap_or_else(|| DEFAULT_LEMONADE_BASE_URL.to_string());
            let cfg = match openai_api_key {
                Some(k) => OpenAiConfig::new(k.value),
                None => OpenAiConfig::without_api_key(),
            };
            let p = OpenAiProvider::new(
                cfg.with_base_url(base_url)
                    .with_reasoning_effort(&model, effort.clone()),
            )
            .map_err(|e| format!("failed to build Lemonade provider: {e}"))?;
            Arc::new(p)
        }
        ProviderKind::MistralRs => {
            // Phase 134 — Direction B: embedded Rust-native
            // inference. Only available when Aivyx was built with
            // `--features provider-mistral-rs`; without the
            // feature, this arm surfaces an actionable error
            // pointing the operator at the build flag.
            #[cfg(feature = "provider-mistral-rs")]
            {
                use aivyx_llm::mistral_rs::{MistralRsConfig, MistralRsProvider};
                let opts = &config_mistralrs_options;
                let model_path = opts.model_path.as_ref().ok_or_else(|| {
                    "MistralRs provider selected but [mistralrs] model_path is missing. \
                     Set `model_path = \"/abs/path/to/model.gguf\"` in aivyx-pa.toml."
                        .to_string()
                })?;
                let mut mr_cfg = MistralRsConfig::new(model_path.clone());
                if let Some(f) = &opts.model_file {
                    mr_cfg = mr_cfg.with_model_file(f.clone());
                }
                if let Some(t) = &opts.chat_template_path {
                    mr_cfg = mr_cfg.with_chat_template(t.clone());
                }
                if let Some(n) = opts.max_seq_len {
                    mr_cfg = mr_cfg.with_max_seq_len(n);
                }
                // Chapter Stencil (ST.3) — grammar-constrained
                // tool-calling opt-in (default off).
                mr_cfg = mr_cfg.with_constrain_tool_calls(opts.constrain_tool_calls);
                let p = MistralRsProvider::new(mr_cfg)
                    .await
                    .map_err(|e| format!("failed to build mistralrs provider: {e}"))?;
                Arc::new(p)
            }
            #[cfg(not(feature = "provider-mistral-rs"))]
            {
                // Suppress dead-binding warning for the field we
                // pattern-bound earlier.
                let _ = &config_mistralrs_options;
                return Err(
                    "MistralRs provider selected but this Aivyx PA binary was built \
                     without the `provider-mistral-rs` feature. \
                     Rebuild with `cargo install --features recommended-providers aivyx-pa` \
                     (or `--features provider-mistral-rs` for the lean variant) \
                     to enable embedded inference."
                        .to_string(),
                );
            }
        }
        ProviderKind::Broker => {
            // GPU-slot broker coordination — route through the
            // OpenAI-compat provider against `aivyx-broker` instead of
            // `llama-server` directly. The
            // broker speaks the identical OpenAI-compatible wire
            // protocol as the `LlamaCpp` arm above -- same
            // `OpenAiProvider`/`OpenAiConfig` construction, just a
            // different `base_url`. Defaults to
            // `http://127.0.0.1:8899` (aivyx-broker's own documented
            // default bind); operator overrides via `[broker] base_url`
            // in aivyx-pa.toml.
            //
            // Deliberately does NOT set `llamacpp_base_url_for_kvcache`
            // -- this run must never build a local `KvSlotPool` /
            // `LlamaServerSlotStore` (see that variable's own doc
            // comment above). Sets `broker_slot_hint_mode` instead, so
            // the daemon's planner factory below arms
            // `LlmPlanner::with_broker_slot_hint` in its place.
            //
            // The API key is accepted if present but never required
            // (aivyx-broker is loopback-only with no auth, same trust
            // model as llama-server itself).
            let base_url = config_broker_base_url
                .clone()
                .unwrap_or_else(|| DEFAULT_BROKER_BASE_URL.to_string());
            broker_slot_hint_mode = true;
            let cfg = match openai_api_key {
                Some(k) => OpenAiConfig::new(k.value).with_base_url(base_url),
                None => OpenAiConfig::without_api_key().with_base_url(base_url),
            }
            // Chapter Emboss (EB.2) — same grammar-constrained
            // tool-calling knob as the direct llama-server path (the
            // broker forwards the request to a real llama-server
            // untouched).
            .with_constrain_tool_calls(openai_constrain_tool_calls)
            .with_reasoning_effort(&model, effort.clone());
            let p = OpenAiProvider::new(cfg)
                .map_err(|e| format!("failed to build aivyx-broker provider: {e}"))?;
            Arc::new(p)
        }
    };

    // ---- Context window -----------------------------------------------
    // What the planner trims the conversation to: a setting when there is
    // one, else what the model server says it serves.
    let configured_window = config_context_window.map(|n| n as usize).or(match provider_kind.value {
        ProviderKind::Ollama => config_ollama_options.num_ctx.map(|n| n as usize),
        ProviderKind::MistralRs => config_mistralrs_options.max_seq_len,
        _ => None,
    });
    let planner_context_window = context_window::resolve(
        configured_window,
        provider_kind.value,
        routing::backend_url(provider_kind.value, routing_base_url.as_deref()),
        &model,
    )
    .await;
    // One gate for every agent of this process: its sliding window is per tool,
    // whoever calls it (the main agent, a `role.switch` child, a team).
    let rate_gate = aivyx_channel::rate_gate::ChannelRateGate::new_gate(config_rate_limit);
    let agent_limits = aivyx_team::AgentLimits {
        context_window: Some(planner_context_window.clone()),
        rate_gate: rate_gate.clone(),
    };

    // ---- kvcache (Task 5) — build the shared slot pool + slot store, ----
    // only when this run actually selected the LlamaCpp provider. The
    // /props probe is best-effort: any failure (unreachable server,
    // non-llama-server response) disables kvcache for this run rather
    // than aborting startup.
    let kv_cache_handles = match llamacpp_base_url_for_kvcache {
        Some(base_url) => match aivyx_llm::fetch_llama_slots_info(&base_url).await {
            Some(info) => {
                let store_path = kvcache_store_path.clone();
                match aivyx_kvcache::LlamaServerSlotStore::open(
                    &store_path,
                    &base_url,
                    10 * 1024 * 1024 * 1024, // 10 GiB default budget
                ) {
                    Ok(store) => Some((
                        Arc::new(aivyx_llm::KvSlotPool::new(info.total_slots)),
                        Arc::new(store),
                        info.build_info,
                    )),
                    Err(err) => {
                        eprintln!(
                            "aivyx-pa daemon: kvcache: failed to open store ({err}); disabled for this run"
                        );
                        None
                    }
                }
            }
            None => {
                eprintln!(
                    "aivyx-pa daemon: kvcache: [agent] provider = \"llama_cpp\" but /props probe \
                     failed or didn't look like a real llama-server response; disabled for \
                     this run"
                );
                None
            }
        },
        None => None, // not the LlamaCpp arm this run
    };

    // ---- Phase 122 Task 4/5 — per-family prompt strategy -------------
    // Resolve the Ollama prompt strategy from the model name, layering
    // operator overrides (Task 5) over per-family defaults (Task 4):
    //
    // - `[ollama.prompt_strategies] qwen3 = "none"` → operator opts out
    //   of the structured-injection default for qwen3.
    // - Family detected, no override → per-family default.
    // - Family not detected (non-Ollama-style model name, bare-family-without-digits) →
    //   `OllamaFamilyStrategy::None`. Operator-conservative.
    //
    // Non-Ollama providers always end up at `None` (no catalog
    // injection) since the strategy enum gates the
    // `append_tool_catalog` call below — other providers handle their
    // tool-catalog surface natively.
    let ollama_prompt_strategy: aivyx_config::OllamaFamilyStrategy =
        if matches!(provider_kind.value, ProviderKind::Ollama) {
            aivyx_config::resolve_ollama_prompt_strategy(&model, &config_ollama_prompt_strategies)
        } else {
            aivyx_config::OllamaFamilyStrategy::None
        };

    // ---- Audit --------------------------------------------------------
    // Persistent HMAC-chained audit log over `KeyDomain::Audit`.
    // `PersistentAuditLog::open` verifies the on-disk chain as part
    // of the open sequence: if any prior session tampered with the
    // store, this call returns `ChainBroken` and the binary exits
    // with failure before any new events land. The verified event
    // count is read back via `len()` for the startup banner — no
    // second scan is performed.
    let persistent_audit = PersistentAuditLog::open(Arc::clone(&storage), audit_chain_key)
        .await
        .map_err(|e| format!("failed to open persistent audit log: {e}"))?;
    let verified_event_count = persistent_audit.len();
    let persistent_audit = Arc::new(persistent_audit);
    let _ = audit_log.set(Arc::clone(&persistent_audit));
    let audit_log_for_tool: Arc<dyn aivyx_audit::AuditLog + Send + Sync> =
        Arc::clone(&persistent_audit) as _;
    // A18 — the daemon's first entry records how the store was unlocked.
    if matches!(mode, CliMode::DaemonRun) {
        use aivyx_audit::AuditWriter;
        if let Err(e) = persistent_audit.append(aivyx_audit::AuditEvent::StoreUnlocked {
            method: unlock_method.clone(),
        }) {
            eprintln!("aivyx-pa daemon: failed to audit the unlock: {e}");
        }
    }
    // Chapter W — emit the deferred `PersonaSeeded` audit entry now that the
    // audit log is open. The seed itself ran earlier (before the base system
    // prompt), where this log did not yet exist.
    if persona_seed_count > 0 {
        if let Some(seed) = &config_persona_seed {
            use aivyx_audit::AuditWriter;
            if let Err(e) = persistent_audit.append(aivyx_audit::AuditEvent::PersonaSeeded {
                entries: persona_seed_count,
                categories: aivyx_channel::persona::seed_category_labels(seed),
            }) {
                eprintln!("aivyx-pa daemon: failed to audit persona seed: {e}");
            }
        }
    }
    // Phase 47 — daemon needs a concrete `Arc<PersistentAuditLog>` for the
    // `ListAuditEntries` / `VerifyAuditChain` queries (the
    // `entries_range` API lives on the concrete type, not the
    // `AuditWriter` / `AuditLog` traits).
    let persistent_audit_for_query: Arc<PersistentAuditLog> = Arc::clone(&persistent_audit);
    let audit: Arc<dyn AuditHook> = persistent_audit;

    // ---- 2.0 (local-only): aivyx-route's load-time pass -------------
    // `verify_local` (honours a DNS-verified `locality = "local"`) and
    // `validate`, `NotLocal` fatal, before anything reads an endpoint's
    // effective locality. Blocking DNS, so off the runtime.
    let config_routing = match config_routing {
        Some(mut cfg) => {
            let mut default =
                routing::default_endpoint(provider_kind.value, routing_base_url.as_deref());
            let cfg = tokio::task::spawn_blocking(move || {
                routing::verify_local_issues_with(
                    &mut cfg,
                    &mut default,
                    &aivyx_route::SystemResolver,
                )
                .map(|_| cfg)
            })
            .await
            .map_err(|e| format!("routing: config check failed: {e}"))?
            .map_err(|e| format!("routing: {e}"))?;
            Some(cfg)
        }
        None => None,
    };

    // ---- Model routing Part 3b: routing taint ------------------------
    // Only when shared escalation is active (a cloud `[routing.endpoints.*]`
    // and `[routing.escalation] mode` not `never`); otherwise no taint
    // machinery runs at all (the compatibility invariant). ONE
    // `RoutingGuard` for the whole process — write-once and the
    // once-per-session `ConversationTainted` entry hold per instance — and
    // one audited sink over it, shared by the daemon agent, the role-switch
    // child and all their planners.
    let routing_guard: Option<Arc<aivyx_channel::routing_guard::RoutingGuard>> =
        if routing::escalation_active(config_routing.as_ref(), &routing_access.escalation) {
            Some(Arc::new(aivyx_channel::routing_guard::RoutingGuard::new(
                Arc::clone(&storage),
            )))
        } else {
            None
        };
    let taint_sink: Option<Arc<dyn aivyx_core::TaintSink>> = routing_guard.as_ref().map(|guard| {
        Arc::new(aivyx_core::AuditedTaintSink::new(
            Arc::clone(guard) as Arc<dyn aivyx_core::TaintSink>,
            Arc::clone(&audit),
        )) as Arc<dyn aivyx_core::TaintSink>
    });

    // Part 3b (A15) — the escalation layer consults the same guard (taint +
    // consent) and audits every escalation decision.
    if let Some(guard) = &routing_guard {
        routing_access.escalation_guard =
            Some(Arc::clone(guard) as Arc<dyn aivyx_llm::EscalationGuard>);
        let audit = Arc::clone(&audit);
        routing_access.escalation_observer = Some(Arc::new(
            move |rec: &aivyx_llm::EscalationRecord| {
                audit.on_event(aivyx_core::AuditTag::CloudEscalation {
                    session_id: rec.session_id.clone(),
                    model: rec.model.clone(),
                    trigger: rec.trigger.name().to_string(),
                    mode: rec.mode.name().to_string(),
                    outcome: rec.outcome.to_string(),
                    payload_hash: rec.payload_hash.clone(),
                })
            },
        ));
    }

    // Part 3b (A16) — arms the daemon agent (never the role-switch child;
    // see the factory below) for `on_failure` escalation, over the exact same `routing_guard` the
    // escalation layer above just wired into `routing_access.escalation_guard`
    // — the guard the provider reads consent/taint from and the guard the
    // agent arms must be the same instance, or arming one session would be
    // invisible to the other. Only built at all when `on_failure` is on;
    // with it off (the default) nothing here changes what runs — the
    // compatibility invariant.
    let escalation_arming: Option<Arc<dyn aivyx_core::EscalationArming>> =
        if routing_access.escalation.on_failure {
            routing_guard.as_ref().map(|guard| {
                Arc::new(aivyx_core::AuditedArming::new(
                    Arc::clone(guard) as Arc<dyn aivyx_core::EscalationArming>,
                    Arc::clone(&audit),
                )) as Arc<dyn aivyx_core::EscalationArming>
            })
        } else {
            None
        };
    // Part 3b (A16) — the autonomous loop arms only in `auto` mode (it runs
    // unattended, so there is no one to send `/allow-shared`) with
    // `on_failure` on and an arming built above.
    let loop_escalate_on_failure = routing::loop_escalates_on_failure(
        &routing_access.escalation,
        escalation_arming.is_some(),
    );

    // Part 3b (A16) — in `ask` mode, give the guard the shared model the hint
    // it hands back to an armed, untainted session names (`RoutingGuard::arm`,
    // worded per channel): the first shared candidate. Nothing to hint
    // without one.
    if routing_access.escalation.mode == aivyx_config::EscalationMode::Ask
        && routing_access.escalation.on_failure
        && let Some(guard) = &routing_guard
        && let Some(cfg) = config_routing.as_ref()
    {
        let default_endpoint =
            routing::default_endpoint(provider_kind.value, routing_base_url.as_deref());
        if let Some(first) =
            routing::shared_candidates(cfg, &default_endpoint, Some(&model_registry)).first()
        {
            guard.set_on_failure_model(Some(first.id.clone()));
        }
    }

    // ---- Model routing Part 3a ----------------------------------------
    // `[routing]` absent or `enabled = false` ⇒ `provider` comes back as
    // the very same `Arc`. Otherwise it becomes a `RoutedProvider` whose
    // default endpoint is the provider built above; untagged requests
    // still reach it unchanged. Built here, after the audit log opens, so
    // every routed decision lands on the chain as a `ModelRouted` entry
    // (its `session_id` stays `None` — the router's record carries no
    // session). `routed` also tags the daemon's conversational planners
    // and judges, and backs the `routing.status`/`routing.explain` tools;
    // the observer below is what writes those audit entries.
    let route_observer: aivyx_llm::RouteObserver = {
        let audit = Arc::clone(&audit);
        Arc::new(move |rec: &aivyx_route::RouteRecord| {
            audit.on_event(aivyx_core::AuditTag::ModelRouted {
                session_id: None,
                model: rec.model.to_string(),
                task: rec.task.name().to_string(),
                reason: rec.reason.clone(),
            })
        })
    };
    let (provider, routed): (Arc<dyn LlmProvider>, Option<Arc<aivyx_llm::RoutedProvider>>) =
        routing::wrap_with_routing(
            config_routing.as_ref(),
            &routing_access,
            provider_kind.value,
            routing_base_url.as_deref(),
            &model,
            provider,
            Some(route_observer),
            routing::default_residency(
                provider_kind.value,
                routing_base_url.as_deref(),
                config_broker_base_url
                    .as_deref()
                    .unwrap_or(DEFAULT_BROKER_BASE_URL),
            ),
        )
        .await
        .map_err(|e| format!("routing: {e}"))?;
    if let Some(routed) = &routed {
        eprintln!(
            "aivyx-pa daemon: model routing enabled ({} candidate model(s), default `{}`)",
            routed.router().profiles().len(),
            routed.default_key()
        );
    }

    // ---- Chapter O: provision the agent's personal workspace ----------
    // Idempotent: creates `~/.aivyx-pa/workspace` + seed structure if absent.
    // Independent of fs_root / the access level. `workspace_root` is then
    // the root for the `workspace.*` tools (O.2). `enabled = false` ⇒ None.
    let workspace_root: Option<std::path::PathBuf> = if workspace_enabled.value {
        let root = workspace_path.value;
        match aivyx_core::tools::workspace::provision_workspace(&root) {
            Ok(()) => {
                // Startup detail for the daemon's log, not a chat session.
                if !io::stderr().is_terminal() {
                    eprintln!("aivyx-pa workspace: {}", root.display());
                }
                Some(root)
            }
            Err(e) => {
                eprintln!(
                    "aivyx-pa workspace: failed to provision {}: {e} (workspace disabled)",
                    root.display()
                );
                None
            }
        }
    } else {
        None
    };

    // ---- Tools --------------------------------------------------------
    // Build the Phase 4 filesystem tools. `FsReadToolConfig::build()`
    // canonicalizes the sandbox root once, so the pre-canonicalized
    // form is what flows into the scope check later — that's the
    // anchor for the `fs.read:<canonical>/**` capability below.
    // Chapter Ward — the sensitive-path read guard (privacy-by-default). Built
    // once and shared by every read surface (fs.read, the data readers, the
    // Documents browser) so a credential store is off-limits everywhere.
    let studio_token_path = effective_studio_token_path(&storage_path.value);
    let sensitive_policy = std::sync::Arc::new(if guard_sensitive_paths.value {
        aivyx_core::sensitive_paths::SensitivePolicy::new(
            allow_sensitive_paths.clone(),
            ward_extra_deny(
                &kvcache_store_path,
                &studio_token_path,
                &own_config_files(config_team_config_path.as_deref()),
            ),
        )
        // The agent's own working folders (the file tools' root, the personal
        // workspace) stay usable when they sit inside a denied state folder.
        .with_extra_deny_exempt(ward_extra_deny_exempt(&fs_root, workspace_root.as_deref()))
        .with_home_dot_guard_opt(std::env::var_os("HOME").and_then(|h| {
            let vision = aivyx_instance::InstancePaths::current()
                .ok()
                .and_then(|i| i.home_data_dir())
                .map(|d| d.join("vision"));
            home_dot_guard_for(
                std::path::Path::new(&h),
                &fs_root,
                workspace_root.as_deref(),
                vision.as_deref(),
            )
        }))
    } else {
        aivyx_core::sensitive_paths::SensitivePolicy::disabled()
    });
    let fs_read = FsReadToolConfig::new(fs_root.clone())
        .with_sensitive_policy(std::sync::Arc::clone(&sensitive_policy))
        .build()
        .map_err(|e| format!("failed to build fs.read tool: {e}"))?;
    // Chapter Rampart — the network egress guard (SSRF / private-network block
    // on by default + opt-in host allow-list), shared by the web tools.
    let egress_policy = std::sync::Arc::new(aivyx_core::egress::EgressPolicy::new(
        !allow_private_egress.value,
        allow_egress_hosts.clone(),
    ));
    // Chapter N — confirm-first posture; see `confirm_destructive_for`.
    // Integration writes (email, Drive, Calendar…) ask unless explicitly
    // switched off — the autonomy level doesn't decide those.
    let confirm_integration_writes = aivyx_config::confirm_integration_writes_for(&confirm_destructive);
    // Deletes and overwrites follow the level of each tool's own area: `git`
    // for git.commit, `fs` for fs.write/fs.delete and the data writers (the
    // shadowed `confirm_destructive` below).
    // A19 final review I2 — read before `confirm_destructive` is shadowed
    // below; used when the federation listener is built.
    let federation_assisted_as_manual = confirm_destructive_off_anywhere(
        &confirm_destructive,
        autonomy_level.value,
        &autonomy_overrides,
    );
    let confirm_destructive_git = area_confirm_destructive(
        &confirm_destructive,
        autonomy_level.value,
        &autonomy_overrides,
        "git",
    );
    let confirm_destructive =
        area_confirm_destructive(&confirm_destructive, autonomy_level.value, &autonomy_overrides, "fs");
    // aivyx-confine — the operator's `[sandbox]` posture, resolved once
    // here into the `ConfineOptions` the shell.exec + git.rs
    // confiner-construction sites below share.
    let confine_options = aivyx_core::ConfineOptions::new()
        .require_enforcement(require_enforcement.value)
        .allow_unix_sockets(allow_unix_sockets.value)
        .allow_leaving_process_group(allow_leaving_process_group.value)
        .share_system_tmp(share_system_tmp.value);
    // Chapter Picket Finding 3 follow-up — unwrapped once here for both
    // ConcreteAgent construction sites below (daemon_agent + child_agent).
    let injection_scan_enabled = injection_scan_enabled.value;
    let injection_scan_exempt: std::collections::BTreeSet<String> =
        injection_scan_exempt.into_iter().collect();
    let fs_write = FsWriteToolConfig::new(fs_root.clone())
        .with_confirm_destructive(confirm_destructive)
        // Chapter Portcullis — same guard as fs.read, on the write path:
        // refuse writes to secret + persistence locations.
        .with_sensitive_policy(std::sync::Arc::clone(&sensitive_policy))
        .build()
        .map_err(|e| format!("failed to build fs.write tool: {e}"))?;
    // Phase 100 — fs.metadata is read-only; like fs.read / fs.write
    // it is registered for every channel. Destructive fs.delete is
    // built behind a Local-only trust gate further down
    // (`build_fs_delete_for_channel`).
    let fs_metadata = FsMetadataToolConfig::new(fs_root.clone())
        // Chapter Ward — same guard as fs.read: stat-ing or listing a
        // protected path is refused even inside the sandbox root.
        .with_sensitive_policy(std::sync::Arc::clone(&sensitive_policy))
        .build()
        .map_err(|e| format!("failed to build fs.metadata tool: {e}"))?;

    // Pull the canonicalized sandbox root back out of `fs_read` so the
    // capability scopes reference the exact same string the tools use
    // at execute time. Using the un-canonicalized `fs_root` here would
    // let a symlink in the user's `$HOME` silently widen the scope.
    let canonical_root = fs_read.sandbox_root().to_path_buf();

    // aivyx-checkpoint — git-ref checkpoint/rollback for fs_root's
    // mutating tools (fs.write, fs.delete, shell.exec). Built once, shared
    // by daemon_agent and child_agent below (both run in this process
    // against this same fs_root). detect() already tolerates fs_root not
    // being a git repository (None, one log line) — checkpointer then
    // stays None for this session, same graceful-degradation contract as
    // every other optional agent knob (budget_gate, rate_gate, ...).
    // Skip the walk entirely when fs_root isn't a git repo — `detect()`
    // below will return None either way, so paying for a full recursive
    // scan of fs_root (potentially "/" under `[access] level = "full"`)
    // just to throw the result away is pure waste. This has to match
    // `detect()`'s own notion of "is a git repo" (which walks up parent
    // directories, via `git rev-parse --absolute-git-dir`) rather than a
    // naive `.git` existence check directly under `canonical_root` — see
    // `is_inside_git_work_tree`'s doc comment for why a naive
    // check false-negatives on a `fs_root` nested inside a larger repo.
    //
    // `checkpoint_walk_cache` is declared here (the earliest of the three
    // checkpointer-construction sites in this function — fs_root, the
    // `[git] repos` loop, and workspace_root all follow) and threaded
    // through every `checkpointer_for` call below so a sensitive-path walk
    // is never repeated for the same real directory (final-review Fix 4).
    // `workspace_root`, `fs_root`, and a `[git] repos` entry can
    // legitimately be the same real directory, in which case more than one
    // `GitCheckpointer` instance ends up checkpointing that repo
    // independently (deduplicating checkpointer *instances* is out of
    // scope — see the `[git] repos` loop's own comment below for why that's
    // wasteful but not unsafe).
    let mut checkpoint_walk_cache: std::collections::HashMap<
        std::path::PathBuf,
        Vec<std::path::PathBuf>,
    > = std::collections::HashMap::new();
    let checkpointer: Option<std::sync::Arc<aivyx_core::GitCheckpointer>> = checkpointer_for(
        &canonical_root,
        &sensitive_policy,
        &mut checkpoint_walk_cache,
    )
    .await;
    // Chapter N — the enforced fs root, shared into every prompt-assembly
    // closure so the system prompt can name the actual sandbox boundary
    // (the model must know its real root to neither over-refuse a granted
    // path nor mislabel a narrow sandbox). `Arc<Path>` so each `move`
    // closure clones cheaply rather than fighting the borrow checker.
    let prompt_fs_root: std::sync::Arc<std::path::Path> =
        std::sync::Arc::from(canonical_root.as_path());
    let root_glob = rooted_glob(&canonical_root);
    let fs_read_scope = Scope::parse(&format!("fs.read:{root_glob}")).ok_or_else(|| {
        format!("canonical fs.read sandbox scope not parseable from {canonical_root:?}")
    })?;
    let fs_write_scope = Scope::parse(&format!("fs.write:{root_glob}")).ok_or_else(|| {
        format!("canonical fs.write sandbox scope not parseable from {canonical_root:?}")
    })?;
    let fs_metadata_scope = Scope::parse(&format!("fs.metadata:{root_glob}")).ok_or_else(|| {
        format!("canonical fs.metadata sandbox scope not parseable from {canonical_root:?}")
    })?;

    // Build the Phase 6 memory tools. `RedbMemory::open` clones an
    // `Arc<dyn Storage>` handle so the binary's already-open store
    // and the memory substrate share the same redb database and the
    // same master key — no second passphrase, no second sidecar. The
    // open call seeds the monotonic sequence counter from any
    // pre-existing entries, so a restart against a populated store
    // keeps the invariant that no two entries ever share a `seq`
    // (see PHASE_6.md task 2 for the crash-recovery rationale).
    let memory: Arc<dyn Memory> = RedbMemory::open(Arc::clone(&storage))
        .await
        .map_err(|e| format!("failed to open memory substrate: {e}"))?;
    // Phase 89 — opt-in topic canonicalization. When the
    // operator sets `[memory].canonicalize_topics = true`,
    // wrap the redb-backed memory in a `CanonicalizingMemory`
    // delegate that lowercases + stems the topic argument at
    // every topic-keyed trait entry point before delegating.
    // Every downstream signal (recall log, helpfulness
    // ledger, co-occurrence ledger, Persona facet provenance)
    // inherits the canonical topic form through the existing
    // pipeline. With the flag off (default), the memory is
    // byte-identical to pre-Phase-89.
    let memory: Arc<dyn Memory> = if config_memory_canonicalize_topics.value {
        Arc::new(aivyx_memory::CanonicalizingMemory::new(memory))
    } else {
        memory
    };
    // Phase 75 — construct the embedding provider once iff
    // `[embedding]` is configured. Shared two ways: the write
    // tool's synchronous write-time hook, and the daemon's
    // hourly lazy-backfill timer (passed via DaemonConfig).
    let embedding_provider: Option<Arc<dyn aivyx_llm::embedding::EmbeddingProvider>> =
        match config_embedding.as_ref() {
            Some(cfg) => Some(aivyx_channel::memory_embedding::build_embedding_provider(
                cfg,
            )?),
            None => None,
        };

    // Chapter Ember — the embedding-free "lite" recall tier. `[memory]
    // profile = lite` arms BM25 lexical + co-occurrence recall over EXISTING
    // memory with no embedding model (the "smart recall, zero setup" path).
    // Gated specifically on `Lite` (not `arms_recall_fusion()`): a `smart`
    // config with no `[embedding]` deliberately stays zero-recall + the
    // dead-memory warning (backlog #1) rather than silently downgrading.
    let lite_recall =
        matches!(memory_profile, aivyx_config::MemoryProfile::Lite) && embedding_provider.is_none();

    // Phase 76 — automatic semantic recall. Built once when both
    // a provider and the `[embedding]` config exist (the config
    // carries the rag_top_k / rag_min_similarity knobs). Shared
    // by-Arc into every planner-factory site below; `None` →
    // no auto-recall attached → pre-Phase-76 behavior.
    // Phase 77 — the recall-feedback log. Built once and shared:
    // the recall hook appends to it, and (Task 8) the reflection
    // loop reads it. `None` when auto-recall is off.
    // Chapter Ember — ALSO built for the lite tier so its recall events
    // feed the same fold/prune cadence (the co-occurrence ledger below is
    // derived from this handle, and the reflection fold needs no embeddings).
    let recall_log: Option<Arc<aivyx_channel::recall_log::PersistentRecallLog>> =
        match (&embedding_provider, config_embedding.as_ref()) {
            (Some(_), Some(_)) => Some(Arc::new(
                aivyx_channel::recall_log::PersistentRecallLog::new(
                    storage.domain(KeyDomain::RecallEvents),
                ),
            )),
            _ if lite_recall => Some(Arc::new(
                aivyx_channel::recall_log::PersistentRecallLog::new(
                    storage.domain(KeyDomain::RecallEvents),
                ),
            )),
            _ => None,
        };
    // Phase 82 — the durable helpfulness ledger. Zero-config:
    // built under the same condition as the recall log (the
    // signal it folds only exists when auto-recall is on), no
    // `[…]` block. The reflection recall-feedback pass folds
    // each window into it and prunes on the same cadence.
    let helpfulness_ledger: Option<
        Arc<aivyx_channel::helpfulness_ledger::PersistentHelpfulnessLedger>,
    > = recall_log.as_ref().map(|_| {
        Arc::new(
            aivyx_channel::helpfulness_ledger::PersistentHelpfulnessLedger::new(
                storage.domain(KeyDomain::HelpfulnessLedger),
            ),
        )
    });
    // Phase 83 — the durable cross-session co-occurrence
    // ledger. Zero-config, same condition + rationale as the
    // helpfulness ledger (the pair signal only exists when
    // auto-recall is on). Folded + pruned on the same cadence.
    let cooccurrence_ledger: Option<
        Arc<aivyx_channel::cooccurrence_ledger::PersistentCooccurrenceLedger>,
    > = recall_log.as_ref().map(|_| {
        Arc::new(
            aivyx_channel::cooccurrence_ledger::PersistentCooccurrenceLedger::new(
                storage.domain(KeyDomain::CooccurrenceLedger),
            ),
        )
    });
    // Chapter Codex — the knowledge-wiki page store. Built unconditionally
    // (a cheap domain handle) so the read-only IPC (ListWikiPages /
    // GetWikiPage, CX.4) works even before/without generation; reads just
    // return an empty codex until a sweep populates it.
    let wiki_store = Arc::new(aivyx_channel::knowledge_wiki::PersistentWikiStore::new(
        storage.domain(KeyDomain::KnowledgeWiki),
    ));
    // CX.3 — the sweep. Armed only when `[wiki].enabled`: auto-summarizing
    // every topic with the LLM has a cost the operator opts into. Reuses
    // the same store, LLM provider, memory, and co-occurrence ledger the
    // rest of the daemon holds.
    let wiki_sweep: Option<aivyx_channel::knowledge_wiki::WikiSweepConfig> =
        config_wiki.as_ref().filter(|w| w.enabled).map(|w| {
            let mut synth = aivyx_channel::knowledge_wiki::WikiSynthesizer::new(
                Arc::clone(&memory),
                Arc::clone(&provider),
                Arc::clone(&wiki_store),
                model.clone(),
            );
            if let Some(ledger) = &cooccurrence_ledger {
                synth = synth.with_ledger(Arc::clone(ledger));
            }
            aivyx_channel::knowledge_wiki::WikiSweepConfig {
                synthesizer: Arc::new(synth),
                interval_secs: w.interval_secs,
                max_pages: w.max_pages_per_sweep,
            }
        });
    // Chapter Lattice — the typed-knowledge-graph store. Built
    // unconditionally (a cheap domain handle) so the `graph.query` tool
    // (LT.4) can read it even before/without extraction; queries just
    // return nothing until a sweep populates it.
    let graph_store = Arc::new(aivyx_channel::knowledge_graph::PersistentGraphStore::new(
        storage.domain(KeyDomain::KnowledgeGraph),
    ));
    // Chapter Concord — the dismissed-conflict set (built whenever storage
    // is available; `memory conflicts` filters these, `memory dismiss`
    // records them).
    let conflict_dismissals = Arc::new(
        aivyx_channel::conflict_dismissals::PersistentConflictDismissals::new(
            storage.domain(KeyDomain::ConflictDismissals),
        ),
    );
    // LT.3 — the extraction sweep, armed only when `[graph].enabled`:
    // building a relation graph with the LLM has a cost the operator opts
    // into. Reuses the same store, LLM provider, and memory.
    let graph_sweep: Option<aivyx_channel::knowledge_graph::GraphSweepConfig> =
        config_graph.as_ref().filter(|g| g.enabled).map(|g| {
            let extractor = aivyx_channel::knowledge_graph::GraphExtractor::new(
                Arc::clone(&memory),
                Arc::clone(&provider),
                Arc::clone(&graph_store),
                model.clone(),
            )
            // Chapter Lexicon — operator `[graph.vocabulary]` extensions.
            .with_vocabulary(aivyx_channel::knowledge_graph::RelationVocabulary::new(
                g.vocabulary.clone(),
            ));
            aivyx_channel::knowledge_graph::GraphSweepConfig {
                extractor: Arc::new(extractor),
                interval_secs: g.interval_secs,
                max_topics: g.max_topics_per_sweep,
            }
        });
    // Phase 172 — the durable correction ledger. Zero-config,
    // same condition + rationale as the helpfulness ledger (the
    // correction signal only exists when auto-recall is on).
    // Folded + pruned on the same cadence; consumed by the Phase
    // 172 correction-consolidation pass.
    let correction_ledger: Option<
        Arc<aivyx_channel::correction_ledger::PersistentCorrectionLedger>,
    > = recall_log.as_ref().map(|_| {
        Arc::new(
            aivyx_channel::correction_ledger::PersistentCorrectionLedger::new(
                storage.domain(KeyDomain::CorrectionLedger),
            ),
        )
    });
    // Phase 80 — proactive dedup log, created when the
    // `[proactive]` section is armed (enabled). The reflection
    // cron pass uses it for cross-cycle dedup + the cap.
    let proactive_log: Option<Arc<aivyx_channel::proactive_log::PersistentProactiveLog>> =
        match &config_proactive {
            Some(p) if p.enabled => Some(Arc::new(
                aivyx_channel::proactive_log::PersistentProactiveLog::new(
                    storage.domain(KeyDomain::ProactiveLog),
                ),
            )),
            _ => None,
        };
    // Phase 84 (Q4a) — shared last-turn cluster-recall stat:
    // the recall provider writes it, GetLearningInsights reads
    // the *same* handle. `None` when [recall_cluster] is
    // absent (cluster expansion can never run).
    let recall_cluster_stat = config_recall_cluster
        .as_ref()
        .map(|_| aivyx_channel::memory_recall::shared_recall_cluster_stat());
    // Phase 86 — daemon-scoped per-session conversation windows.
    // Originally built iff the embedding substrate was configured
    // (the only readers were recall + Persona selection). Chapter
    // Thread made the windows the source for conversation-history
    // replay too, which must work on embedding-free installs — so
    // they are now built unconditionally. The same Arc handle is
    // attached to the relevance providers, the Thread seeder, and
    // `DaemonConfig` so the turn loop's write site and every read
    // site share state.
    let conversation_windows =
        Some(aivyx_channel::conversation_window::shared_conversation_windows());
    let recall_context: Option<Arc<dyn aivyx_core::llm_planner::ContextProvider>> =
        match (&embedding_provider, config_embedding.as_ref()) {
            (Some(provider), Some(cfg)) => {
                let mut sc = aivyx_channel::memory_recall::SemanticMemoryContext::new(
                    Arc::clone(&memory),
                    Arc::clone(provider),
                    cfg.rag_top_k,
                    cfg.rag_min_similarity,
                );
                if let Some(log) = &recall_log {
                    sc = sc.with_recall_log(Arc::clone(log));
                }
                // Phase 84 — arm cluster-aware co-recall iff the
                // [recall_cluster] section is present and the
                // co-occurrence ledger exists (built above under
                // the same recall-substrate condition). The pass
                // still no-ops unless `enabled = true`.
                if let (Some(rc_cfg), Some(cooc)) = (&config_recall_cluster, &cooccurrence_ledger) {
                    sc = sc.with_cluster(Arc::clone(cooc), rc_cfg.clone());
                }
                if let Some(stat) = &recall_cluster_stat {
                    sc = sc.with_cluster_stat(stat.clone());
                }
                // Phase 86 — opt-in conversational-window relevance:
                // when `[embedding].recall_window_turns > 1` the
                // assembled prior-turns context (read from the shared
                // handle the daemon turn loop writes) becomes the
                // embedded query; otherwise byte-identical to
                // pre-Phase-86.
                if let Some(windows) = &conversation_windows {
                    sc = sc.with_conversation_windows(windows.clone(), cfg.recall_window_turns);
                }
                // Phase 90 — heuristic recall gate. Default `0`
                // (gate disabled) is byte-identical to
                // pre-Phase-90.
                sc = sc.with_recall_gate(cfg.recall_gate_min_chars);
                // Phase 96 — ANN index opt-in. Default
                // `false` is byte-identical to pre-Phase-96
                // brute-force.
                sc = sc.with_ann_index(cfg.ann_index, cfg.ann_rebuild_threshold);
                // Phase 97 — token-budget. Default `0` is
                // byte-identical to pre-Phase-97 count-based.
                sc = sc.with_recall_token_budget(cfg.recall_token_budget);
                // Phase 98 — hybrid keyword+semantic fusion.
                // Default `false` is byte-identical to
                // pre-Phase-98 semantic-only.
                sc = sc.with_recall_hybrid(cfg.recall_hybrid);
                // Chapter Loom (LM.4) — recall-fusion tuning. Defaults
                // (lexical_weight 1.0, graph_hops 0) keep the hybrid path
                // the pre-Loom two-ranker fusion; the graph source arms
                // only when graph_hops >= 1 and a ledger is attached.
                sc = sc.with_recall_fusion(
                    cfg.recall_lexical_weight,
                    cfg.recall_graph_hops,
                    cfg.recall_graph_decay,
                    cfg.recall_graph_weight,
                );
                // Chapter Codex (CX.6) — the knowledge-wiki page ranker.
                // Default weight 0.0 ⇒ off (byte-identical); shares the same
                // wiki store the read IPC + sweep use.
                sc = sc.with_recall_wiki(Arc::clone(&wiki_store), cfg.recall_wiki_weight);
                // Chapter Lattice (LT.6) — the typed knowledge-graph ranker.
                // Default weight 0.0 ⇒ off; shares the same graph store the
                // tool + IPC + sweep use.
                sc = sc.with_recall_typed_graph(
                    Arc::clone(&graph_store),
                    cfg.recall_graph_typed_weight,
                );
                Some(Arc::new(sc))
            }
            // Chapter Ember — the embedding-free lite tier. No provider, no
            // `[embedding]` config; fuse BM25 lexical + a co-occurrence walk
            // (seeded from the lexical hits) over existing memory. Tuning uses
            // sensible defaults (lite = zero setup); the `[recall_cluster]`
            // section — synthesized for any recall-fusion profile, including
            // lite — supplies the walk's affinity floor / cap when present.
            _ if lite_recall => {
                // Lite arms a single co-occurrence hop, mirroring the smart
                // profile's `SMART_RECALL_GRAPH_HOPS`.
                const LITE_GRAPH_HOPS: u32 = 1;
                let top_k = aivyx_config::DEFAULT_RAG_TOP_K;
                let (min_aff, cap) = config_recall_cluster
                    .as_ref()
                    .map(|c| (c.min_affinity, c.max_siblings as usize))
                    .unwrap_or((0.0, top_k));
                let mut lc = aivyx_channel::memory_recall::LiteRecallContext::new(
                    Arc::clone(&memory),
                    top_k,
                )
                .with_fusion(1.0, LITE_GRAPH_HOPS, 0.5, 1.0);
                if let Some(cooc) = &cooccurrence_ledger {
                    lc = lc.with_cooccurrence(Arc::clone(cooc), min_aff, cap);
                }
                if let Some(log) = &recall_log {
                    lc = lc.with_recall_log(Arc::clone(log));
                }
                Some(Arc::new(lc) as Arc<dyn aivyx_core::llm_planner::ContextProvider>)
            }
            _ => None,
        };
    // Phase 79 — adaptive Persona. Built once when an embedding
    // provider exists; attached by-Arc at every planner-factory
    // site below. `None` → no refiner → the full Persona is
    // injected unchanged (pre-Phase-79 behavior).
    // Phase 79 (Q4a) — shared last-selection stat: the refiner
    // writes it, the daemon's GetLearningInsights handler reads
    // the *same* handle. `None` when adaptive Persona is off.
    let persona_selection_stat = embedding_provider
        .as_ref()
        .map(|_| aivyx_channel::persona_context::shared_persona_selection_stat());
    // Phase 80 (Q4a) — shared last-proactive-cycle stat: the
    // pass writes it, GetLearningInsights reads the same handle.
    // Created iff proactive is armed (enabled).
    let proactive_stat = match &config_proactive {
        Some(p) if p.enabled => Some(aivyx_channel::proactive_detect::shared_proactive_stat()),
        _ => None,
    };
    // Phase 81 (Q4a) — shared last-lifecycle-cycle stat: the
    // pass writes it, GetLearningInsights reads the same
    // handle. Created iff the lifecycle pass is armed.
    let persona_lifecycle_stat = match &config_persona_lifecycle {
        Some(p) if p.enabled => {
            Some(aivyx_channel::persona_lifecycle::shared_persona_lifecycle_stat())
        }
        _ => None,
    };
    // Phase 87 (Q4a) — shared last-consolidation-cycle stat:
    // the pass writes it, GetLearningInsights reads the same
    // handle. Created iff the consolidation pass is armed.
    let persona_consolidation_stat = match &config_persona_consolidation {
        Some(p) if p.enabled => {
            Some(aivyx_channel::persona_consolidation::shared_persona_consolidation_stat())
        }
        _ => None,
    };
    // Phase 87 — production `PairPhraser` adapting the same
    // `LlmProvider` the agent uses. Created iff the
    // consolidation pass is armed; the reflection-cron path
    // skips the pass when this is None (no LLM access).
    let persona_consolidation_phraser: Option<
        Arc<dyn aivyx_channel::persona_consolidation::PairPhraser>,
    > = match &config_persona_consolidation {
        Some(p) if p.enabled => Some(Arc::new(
            aivyx_channel::persona_consolidation::LlmPairPhraser::new(
                Arc::clone(&provider),
                model.clone(),
            ),
        )),
        _ => None,
    };
    // Phase 172 — shared last-correction-consolidation-cycle
    // stat + production `TopicPhraser`. Created iff the
    // correction-consolidation pass is armed; the reflection-
    // cron path skips the pass when the phraser is None.
    let correction_consolidation_stat = match &config_correction_consolidation {
        Some(c) if c.enabled => {
            Some(aivyx_channel::correction_consolidation::shared_correction_consolidation_stat())
        }
        _ => None,
    };
    let correction_consolidation_phraser: Option<
        Arc<dyn aivyx_channel::correction_consolidation::TopicPhraser>,
    > = match &config_correction_consolidation {
        Some(c) if c.enabled => Some(Arc::new(
            aivyx_channel::correction_consolidation::LlmTopicPhraser::new(
                Arc::clone(&provider),
                model.clone(),
            ),
        )),
        _ => None,
    };
    // Chapter Whetstone (WH.3c) — production refinement drafter, built
    // iff `[skill_refinement]` is enabled (the daemon arms the pass only
    // when every piece — config + ledger + drafter — is present).
    let skill_refinement_drafter: Option<
        Arc<dyn aivyx_channel::skill_refinement::RefinementDrafter>,
    > = match &config_skill_refinement {
        Some(c) if c.enabled => Some(Arc::new(
            aivyx_channel::skill_refinement::LlmRefinementDrafter::new(
                Arc::clone(&provider),
                model.clone(),
            ),
        )),
        _ => None,
    };
    // Chapter Praxis (PX.2) — production specialization drafter, built iff
    // `[skill_authoring]` is enabled.
    let skill_authoring_drafter: Option<
        Arc<dyn aivyx_channel::skill_authoring::SpecializationDrafter>,
    > = match &config_skill_authoring {
        Some(c) if c.enabled => Some(Arc::new(
            aivyx_channel::skill_authoring::LlmSpecializationDrafter::new(
                Arc::clone(&provider),
                model.clone(),
            ),
        )),
        _ => None,
    };
    // Phase 91 — `[recall_judgment]` config + stat + LLM
    // judge. Built when the section is enabled; the daemon
    // arms the pass only when every piece is present.
    let recall_judgment_stat = match &_config_recall_judgment {
        Some(r) if r.enabled => Some(aivyx_channel::recall_judgment::shared_recall_judgment_stat()),
        _ => None,
    };
    let recall_judge: Option<Arc<dyn aivyx_channel::recall_judgment::RecallJudge>> =
        match &_config_recall_judgment {
            Some(r) if r.enabled => Some(Arc::new(
                aivyx_channel::recall_judgment::LlmRecallJudge::new(
                    Arc::clone(&provider),
                    model.clone(),
                ),
            )),
            _ => None,
        };
    // Phase 178 — `[correction_judgment]` stat + LLM judge.
    // Built when the section is enabled; the reflection-cron
    // correction fold uses them only when armed.
    let correction_judgment_stat = match &config_correction_judgment {
        Some(c) if c.enabled => {
            Some(aivyx_channel::correction_judgment::shared_correction_judgment_stat())
        }
        _ => None,
    };
    let correction_judge: Option<Arc<dyn aivyx_channel::correction_judgment::CorrectionJudge>> =
        match &config_correction_judgment {
            Some(c) if c.enabled => Some(Arc::new(
                aivyx_channel::correction_judgment::LlmCorrectionJudge::new(
                    Arc::clone(&provider),
                    model.clone(),
                ),
            )),
            _ => None,
        };
    let persona_refiner: Option<Arc<dyn aivyx_core::llm_planner::SystemPromptRefiner>> =
        match &embedding_provider {
            Some(provider) => {
                let mut r = aivyx_channel::persona_context::PersonaContextRefiner::with_defaults(
                    profile.clone(),
                    shared_persona.clone(),
                    active_role_name.clone(),
                    role_for_envelope.system_prompt.value.clone(),
                    Arc::clone(provider),
                );
                if let Some(stat) = &persona_selection_stat {
                    r = r.with_stat(stat.clone());
                }
                // Aivyx-Skills Part 3 — without this, the `##
                // Default skills` section silently disappears
                // from every turn this refiner engages on (it
                // rebuilds the prompt from scratch rather than
                // composing onto an existing base).
                r = r.with_default_skills_section(default_skills_section.clone());
                // Phase 86 — same shared conversational-window
                // handle the recall provider above uses; the
                // adaptive Persona selection now considers the
                // recent-turns context (same opt-in floor).
                if let (Some(windows), Some(cfg)) =
                    (&conversation_windows, config_embedding.as_ref())
                {
                    r = r.with_conversation_windows(windows.clone(), cfg.recall_window_turns);
                }
                // Phase 90 — heuristic recall gate. Same opt-in
                // knob as the auto-recall provider above; with
                // the default `0` the refiner is byte-identical
                // to pre-Phase-90.
                if let Some(cfg) = config_embedding.as_ref() {
                    r = r.with_recall_gate(cfg.recall_gate_min_chars);
                    // Phase 97 — token-budget for adaptive
                    // Persona facet selection. Default `0` is
                    // byte-identical to pre-Phase-97.
                    r = r.with_recall_token_budget(cfg.recall_token_budget);
                }
                Some(Arc::new(r))
            }
            None => None,
        };

    // Phase 117 Task 5 — when the operator has
    // `[tool_relevance] enabled = true`, construct a
    // `RelevancePromptRefiner` and install it as the
    // planner's `system_prompt_refiner`. If the Phase 79
    // PersonaContextRefiner is ALSO armed, chain the
    // Persona refiner as the inner so the operator gets
    // both adaptive Persona reduction AND the relevance
    // section augmentation from a single refiner slot.
    let system_prompt_refiner: Option<Arc<dyn aivyx_core::llm_planner::SystemPromptRefiner>> =
        match &config_tool_relevance {
            Some(tr) if tr.enabled => {
                // The ledger handle has already been constructed
                // for DaemonConfig.tool_relevance_ledger below;
                // re-derive it here from the storage domain to
                // hand into the refiner. (Construction is cheap;
                // sharing the Arc via `tool_relevance_ledger` is
                // an option but the bin flow constructs both at
                // the same site, so re-derivation keeps the
                // dataflow legible.)
                let ledger = Arc::new(
                    aivyx_channel::tool_relevance_ledger::PersistentToolRelevanceLedger::new(
                        storage.domain(KeyDomain::ToolRelevanceLedger),
                    ),
                );
                let mut r = aivyx_channel::relevance_prompt_refiner::RelevancePromptRefiner::new(
                    ledger,
                    tr.clone(),
                );
                if let Some(inner) = &persona_refiner {
                    r = r.with_inner_refiner(Arc::clone(inner));
                }
                Some(Arc::new(r) as Arc<dyn aivyx_core::llm_planner::SystemPromptRefiner>)
            }
            // No [tool_relevance] (or disabled): fall back to
            // the Phase 79 persona refiner if armed; otherwise
            // None.
            _ => persona_refiner.clone(),
        };

    // Secret handles — the operator's secret store, opened once. It is built
    // here (ahead of the tool list) because the field-note tools scrub
    // proposals against it; the agents below take it through `with_secrets`.
    let user_secrets: Arc<dyn aivyx_secrets::SecretStore> = Arc::new(
        aivyx_channel::user_secrets::UserSecretStore::new(storage.domain(KeyDomain::UserSecrets)),
    );
    // Field notes — one notebook store and one citation log, shared by both
    // tools and (the log) by every agent that records tool output.
    let field_notes_store: Arc<dyn aivyx_fieldnotes::NotesStore> = Arc::new(
        aivyx_channel::field_notes::PaNotesStore::new(storage.domain(KeyDomain::FieldNotes)),
    );
    let citation_log: Arc<aivyx_fieldnotes::CitationLog> = Arc::default();
    // Playbooks (A28) — the tool calls each session made, as the model wrote
    // them (in memory, the last 50 per session), for `playbook freeze`.
    let playbook_call_log: Arc<aivyx_core::call_log::CallLog> = Arc::default();
    // The prompt index, rendered from approved facts; refreshed now and when a
    // proposal refreshes a fact (and, from the operator surfaces, after ops).
    let notes_catalog = aivyx_channel::field_notes::NotesCatalog::default();
    notes_catalog.refresh(field_notes_store.as_ref()).await;
    // Playbooks (A28) — the instance's playbook files, listed by
    // `playbook.list` and planned and run by every agent that has
    // `with_playbooks` (substituting field notes, scrubbing every secret).
    let playbook_library = Arc::new(aivyx_channel::playbooks::PlaybookLibrary::current());
    let playbook_host: Arc<dyn aivyx_core::PlaybookHost> =
        Arc::new(aivyx_channel::playbooks::PaPlaybookHost::new(
            Arc::clone(&playbook_library),
            Arc::clone(&field_notes_store),
            Arc::clone(&user_secrets),
        ));
    let memory_read = MemoryReadTool::new(Arc::clone(&memory));
    // Phase 7 task 5 — per-topic GC tripwire. Phase 9 Task 3 moved
    // resolution into `aivyx-config`; the cap arrives pre-parsed
    // from env / TOML / default with typed `Invalid` errors if a
    // source supplied a non-usize value. Destructured above as
    // `memory_cap` from `config.memory_max_per_topic.value`.
    let mut memory_write = MemoryWriteTool::new(Arc::clone(&memory)).set_max_per_topic(memory_cap);
    // Phase 75 — write-time embed hook (non-fatal; backfill is
    // the safety net). Only attached when a provider exists.
    if let Some(provider) = &embedding_provider {
        memory_write = memory_write.with_embedding_hook(Arc::new(
            aivyx_channel::memory_embedding::LlmEmbeddingHook::new(Arc::clone(provider)),
        ));
    }
    let memory_forget = MemoryForgetTool::new(Arc::clone(&memory));
    let mut memory_search = MemorySearchTool::new(Arc::clone(&memory));
    // Phase 75 — semantic `mode` for the agent-facing tool.
    // Same hook the write path uses; absent → semantic requests
    // transparently fall back to keyword.
    if let Some(provider) = &embedding_provider {
        memory_search = memory_search.with_embedding_hook(Arc::new(
            aivyx_channel::memory_embedding::LlmEmbeddingHook::new(Arc::clone(provider)),
        ));
    }
    let memory_gc = aivyx_channel::memory_gc_tool::MemoryGcTool::new(Arc::clone(&memory));

    // ---- Tool list (with the Phase 11 Task 3 trust-tier gate) --------
    // This is the single registration site where the binary decides
    // "what tools do I expose for this channel?" Phase 11 Task 3
    // specifies `shell.exec` is registered **only** for `Trusted`
    // channels — `aivyx-telegram` (`SemiTrusted`) must never even
    // see the tool in its dispatch registry. The gate is a single
    // match on `channel_kind` right here; scattered per-call
    // `if tier == Trusted` checks are explicitly out of scope.
    //
    // Note: this is belt-and-suspenders with the turn loop's
    // ceiling intersection (`default_ceiling()` strips `shell.exec`
    // from any SemiTrusted capability set at dispatch time), but
    // registration-time gating is stricter: the audit chain for a
    // SemiTrusted channel never sees `shell.exec` mentioned, not
    // even as a denial. That strictness is the point.
    // Chapter Sheaf (SH.1) — structured-data readers reuse the exact
    // `fs.read` capability + sandbox (the canonicalized root above), so
    // they need no new scope and are registered for every channel just
    // like `fs.read`/`fs.metadata`; the ceiling strips `fs.read` for
    // SemiTrusted channels at dispatch, gating these identically.
    let reader_sandbox = ReaderSandbox::new(canonical_root.clone())
        .map_err(|e| format!("failed to build structured-data reader sandbox: {e}"))?
        // Chapter Ward — same secret-guard as fs.read, so the data readers
        // aren't an exfiltration bypass.
        .with_sensitive_policy(std::sync::Arc::clone(&sensitive_policy))
        .with_confirm_destructive(confirm_destructive);
    let data_csv = DataCsvTool::new(reader_sandbox.clone());
    let data_xlsx = DataXlsxTool::new(reader_sandbox.clone());
    let data_pdf = DataPdfTool::new(reader_sandbox.clone());
    // Chapter Sheaf SH.6 — the write-side symmetric to the readers
    // above, reusing the existing `fs.write` capability + the same
    // sandbox (Ward-guarded identically): a writer can only ever
    // write where the agent could already `fs.write`.
    let data_xlsx_write = DataXlsxWriteTool::new(reader_sandbox.clone());
    let data_pdf_write = DataPdfWriteTool::new(reader_sandbox);

    let mut tool_list: Vec<Arc<dyn Tool>> = vec![
        Arc::new(fs_read) as Arc<dyn Tool>,
        Arc::new(fs_write) as Arc<dyn Tool>,
        Arc::new(fs_metadata) as Arc<dyn Tool>,
        Arc::new(data_csv) as Arc<dyn Tool>,
        Arc::new(data_xlsx) as Arc<dyn Tool>,
        Arc::new(data_pdf) as Arc<dyn Tool>,
        Arc::new(data_xlsx_write) as Arc<dyn Tool>,
        Arc::new(data_pdf_write) as Arc<dyn Tool>,
        Arc::new(memory_read) as Arc<dyn Tool>,
        Arc::new(memory_write) as Arc<dyn Tool>,
        Arc::new(memory_forget) as Arc<dyn Tool>,
        Arc::new(memory_search) as Arc<dyn Tool>,
        Arc::new(memory_gc) as Arc<dyn Tool>,
        Arc::new(aivyx_channel::field_notes::FieldNotesReadTool::new(Arc::clone(
            &field_notes_store,
        ))) as Arc<dyn Tool>,
        Arc::new(aivyx_channel::field_notes::FieldNotesProposeTool::new(
            Arc::clone(&field_notes_store),
            Arc::clone(&citation_log),
            Arc::clone(&user_secrets),
        )
        .with_catalog(notes_catalog.clone())) as Arc<dyn Tool>,
        Arc::new(aivyx_channel::playbooks::PlaybookListTool::new(Arc::clone(
            &playbook_library,
        ))) as Arc<dyn Tool>,
        Arc::new(aivyx_channel::playbooks::PlaybookRunTool::new()) as Arc<dyn Tool>,
    ];
    let shell_exec_scope: Option<Scope> = match build_shell_exec_for_channel(
        channel_kind,
        &fs_root,
        std::sync::Arc::clone(&sensitive_policy),
        confine_options.clone(),
        shell_confine_deny_paths(
            &storage_path.value,
            &kvcache_store_path,
            &studio_token_path,
            &own_config_files(config_team_config_path.as_deref()),
        ),
        confirm_destructive,
        confirm_destructive_git,
    )? {
        Some((shell, scope)) => {
            tool_list.push(shell);
            Some(scope)
        }
        None => None,
    };
    // Phase 100 — destructive `fs.delete` behind the same Local-only
    // trust gate as `shell.exec` (PHASE_100.md Q3). Read-only
    // `fs.metadata` is already in `tool_list` above (every channel);
    // `fs.delete` is registered only when the gate returns it.
    let fs_delete_scope: Option<Scope> = match build_fs_delete_for_channel(
        channel_kind,
        &fs_root,
        confirm_destructive,
        &sensitive_policy,
    )? {
        Some((fs_delete, scope)) => {
            tool_list.push(fs_delete);
            Some(scope)
        }
        None => None,
    };
    // Chapter O — the agent's personal workspace tools (read/write/list/
    // delete/note), rooted at `workspace_root` and always-on (independent of
    // fs_root / the access level). The held `workspace:<root>/**` + bare-root
    // grant goes into the backcompat floor below.
    //
    // aivyx-checkpoint — one GitCheckpointer for workspace_root, same shape
    // as fs_root's own checkpointer above: opt-in only (no auto `git init`
    // here), so this stays `None` unless the operator (or the agent itself)
    // has already made `workspace_root` a git repo. Note: `workspace_root`
    // can legitimately be the same real directory as `fs_root` or a `[git]
    // repos` entry, in which case that repo ends up checkpointed by more
    // than one independent `GitCheckpointer` instance — wasteful (redundant
    // refs, faster churn through the retention window) but not unsafe:
    // `GitCheckpointer` never touches the user's real HEAD/index, and a
    // failed/contended checkpoint only logs a warning and never blocks the
    // tool call. `checkpointer_for`'s `walk_cache` parameter (Fix 4)
    // dedupes the sensitive-path walk when that coincidence happens; it
    // deliberately does not try to dedupe the checkpointer instances
    // themselves.
    let workspace_checkpointer: Option<Arc<aivyx_core::GitCheckpointer>> = if let Some(root) =
        &workspace_root
    {
        match std::fs::canonicalize(root) {
            Ok(canonical) => {
                checkpointer_for(&canonical, &sensitive_policy, &mut checkpoint_walk_cache).await
            }
            // build_workspace_tools below performs the same
            // canonicalize call and will surface this as a real
            // "failed to build tools" error there; no checkpointer
            // for an unresolvable root either way.
            Err(_) => None,
        }
    } else {
        None
    };
    let workspace_scopes: Vec<Scope> = match &workspace_root {
        Some(root) => {
            match aivyx_core::tools::workspace::build_workspace_tools(root, workspace_checkpointer)
            {
                Ok((tools, canonical)) => {
                    for t in tools {
                        tool_list.push(t);
                    }
                    let r = canonical.display();
                    [format!("workspace:{r}/**"), format!("workspace:{r}")]
                        .iter()
                        .filter_map(|s| Scope::parse(s))
                        .collect()
                }
                Err(e) => {
                    eprintln!(
                        "aivyx-pa workspace: failed to build tools: {e} (workspace tools disabled)"
                    );
                    Vec::new()
                }
            }
        }
        None => Vec::new(),
    };
    // Phase 12 Task 2 — `web.fetch` is registered for both
    // channel kinds (Trusted and SemiTrusted). Unlike
    // `shell.exec`, no operator-scoped capability is appended
    // at this site: role-scoped capability grants from
    // `aivyx-config` decide which URLs a given role may fetch,
    // and the broad `net.fetch` held by the Local CLI
    // (granted below) covers the Trusted-tier catch-all.
    // Chapter Rampart (DNS-rebinding) — block private resolves unless the
    // operator opted into localhost/LAN egress.
    let block_private_dns = !allow_private_egress.value;
    let web_fetch_tool: Arc<WebFetchTool> =
        build_web_fetch_for_channel(channel_kind, block_private_dns)?;
    tool_list.push(Arc::clone(&web_fetch_tool) as Arc<dyn Tool>);
    let web_post_tool: Arc<WebPostTool> =
        build_web_post_for_channel(channel_kind, block_private_dns)?;
    tool_list.push(Arc::clone(&web_post_tool) as Arc<dyn Tool>);
    // Chapter Forge (FG.4) — `web.extract` registers alongside
    // `web.fetch` for all channel kinds (it reuses the `net.fetch`
    // scope, which the SemiTrusted ceiling holds). "Read a page",
    // not just "fetch a page".
    let web_extract_tool: Arc<WebExtractTool> =
        build_web_extract_for_channel(channel_kind, block_private_dns)?;
    tool_list.push(Arc::clone(&web_extract_tool) as Arc<dyn Tool>);

    // Phase 109 — `net.dns` registers unconditionally (no
    // config required; uses the existing `net.dns` scope base
    // from Phase 0). All three channel kinds get it — like
    // `web.fetch`, network reads are inside the SemiTrusted
    // ceiling so Telegram / Discord / Slack get it too.
    {
        // Chapter Rampart — net.dns honors the same egress policy as the web
        // tools (its lookup query is a DNS-exfil channel the allow-list closes).
        let net_dns = aivyx_core::NetDnsTool::new();
        let _ = net_dns.set_egress_policy(std::sync::Arc::clone(&egress_policy));
        tool_list.push(Arc::new(net_dns) as Arc<dyn Tool>);
    }

    // Phase 110 — Skills Auto-Creation tools. skills.list +
    // skills.invoke register unconditionally; both read the
    // approved skill set from the SharedEffectivePersona via a
    // closure that takes the read lock per call. The closure is
    // shared between the two tools but each tool holds its own
    // clone — the closure is cheap (only the lock + clone of
    // the Vec<String>).
    //
    // The skills tools live in CEILING_TRUSTED only (Phase 110
    // Task 3 sign-off). SemiTrusted roles do not get skills.*
    // by default; operators who want SemiTrusted skill access
    // grant individual bases through role capability_scopes.
    // Registration here is unconditional; the tier-ceiling
    // intersection at agent construction time enforces the
    // SemiTrusted exclusion.
    let skills_reader: aivyx_core::SkillReader = {
        let shared = shared_persona.clone();
        Arc::new(move || {
            shared
                .read()
                .map(|p| p.learned_skills.clone())
                .unwrap_or_default()
        })
    };
    tool_list
        .push(Arc::new(aivyx_core::SkillsListTool::new(skills_reader.clone())) as Arc<dyn Tool>);
    tool_list
        .push(Arc::new(aivyx_core::SkillsInvokeTool::new(skills_reader.clone())) as Arc<dyn Tool>);

    // Aivyx-Skills Part 3 — the default skill library tools.
    // Registration is unconditional, same posture as skills.list/
    // skills.invoke above: the Trusted-tier ceiling (Task 1) is the
    // only real gate. `skill_defaults_loader` was built once, earlier
    // in this function (Step 1), from `config.skill_defaults`.
    tool_list.push(Arc::new(aivyx_core::SkillDefaultsListTool::new(
        Arc::clone(&skill_defaults_loader),
    )) as Arc<dyn Tool>);
    tool_list.push(Arc::new(aivyx_core::SkillDefaultsReadTool::new(
        Arc::clone(&skill_defaults_loader),
    )) as Arc<dyn Tool>);

    // Model routing Part 3a — the router's read-only status/explain tools.
    // Registered only when `[routing] enabled` (`routed` is `Some` only
    // then); both opt into the backcompat floor, with the Trusted-tier
    // ceiling as the real gate, same posture as skill_defaults.* above.
    if let Some(routed) = &routed {
        tool_list.push(
            Arc::new(aivyx_core::RoutingStatusTool::new(Arc::clone(routed))) as Arc<dyn Tool>,
        );
        tool_list.push(
            Arc::new(aivyx_core::RoutingExplainTool::new(Arc::clone(routed))) as Arc<dyn Tool>,
        );
    }

    // Vitrine §5 fix — structural skill use. Compose the trigger-
    // injection provider with auto-recall into the single planner
    // context slot: every turn now sees its best trigger-matching
    // skill procedure the same way it sees relevant memories, instead
    // of relying on the model to take the skills.list/skills.invoke
    // indirection (which local models never do — a fresh agent's
    // skills were otherwise dead weight and Whetstone's effectiveness
    // arc could never start).
    let turn_context: Option<Arc<dyn aivyx_core::llm_planner::ContextProvider>> = {
        let skill_context: Option<Arc<dyn aivyx_core::llm_planner::ContextProvider>> =
            if config_skills_trigger_injection {
                Some(Arc::new(
                    aivyx_channel::skill_trigger_context::SkillTriggerContext::new(
                        skills_reader.clone(),
                        embedding_provider.clone(),
                    )
                    // Injections emit turn-correlated SkillInvocation
                    // events — Repertoire counters + the Whetstone fold
                    // see injected use like an explicit skills.invoke.
                    .with_audit(Arc::clone(&audit)),
                ))
            } else {
                None
            };
        let providers: Vec<Arc<dyn aivyx_core::llm_planner::ContextProvider>> =
            [skill_context, recall_context.clone()]
                .into_iter()
                .flatten()
                .collect();
        match providers.len() {
            0 => None,
            1 => Some(providers.into_iter().next().expect("len checked")),
            _ => Some(Arc::new(
                aivyx_channel::skill_trigger_context::ComposedContextProvider::new(providers),
            )),
        }
    };

    // Phase 109 — `git.status` + `git.diff` register only
    // when `[git]` config supplies an allow-set. Operators
    // who don't configure git repos don't pay any cost; agents
    // see no git tools in their dispatch surface.
    //
    // Like `fs.delete`, git tools are operator-scoped (the
    // allow-set is the operator's repos), not role-scoped.
    // Both register for all channel kinds — the SemiTrusted
    // adapters get the same read-only inspection access the
    // Local CLI gets.
    // Phase 109 — `git_read_scope` is the operator-held capability
    // representative for the first configured repo. Future
    // role-allowlist plumbing can consume it; today it just
    // documents that the Local CLI's capability set transitively
    // grants access to all configured repos through the role's
    // own `git.read:**` or per-repo grant declarations in
    // `aivyx-pa.toml`. Underscore-prefixed to acknowledge the
    // landing-site is intentional but the consumer is
    // role-config-driven.
    let _git_read_scope: Option<Scope> = if let Some(gc) = config_git {
        let repos: Vec<std::path::PathBuf> = gc.repos.into_iter().map(|s| s.value).collect();
        let (git_status, git_diff) = aivyx_core::GitReadToolConfig::new(repos.clone())
            .with_confine_options(confine_options.clone())
            .build()
            .map_err(|e| format!("failed to build git.read tool pair: {e}"))?;
        // The canonical allow-set is the same for both tools;
        // construct one scope per canonical path so the
        // operator-held capability set includes them all.
        let canonical_repos: Vec<std::path::PathBuf> = git_status.repos().to_vec();
        // A worktree/submodule entry builds fine but every git.* call
        // refuses it (its gitdir is out of the sandbox's reach) — say so
        // now rather than at the first refused call.
        for repo in aivyx_core::gitfile_repos(&canonical_repos) {
            eprintln!(
                "aivyx-pa: warning: [git] repos entry {} has a .git file (a worktree or \
                 submodule), not a .git directory; git.status/git.diff/git.commit will \
                 refuse it",
                repo.display()
            );
        }
        tool_list.push(Arc::new(git_status) as Arc<dyn Tool>);
        tool_list.push(Arc::new(git_diff) as Arc<dyn Tool>);

        // aivyx-checkpoint — one GitCheckpointer per configured repo,
        // built once here (not per git.commit call: detect() spawns a
        // `git` subprocess, and `[git] repos` is a small, fixed,
        // operator-curated list, so paying that cost once at startup
        // mirrors exactly how fs_root's own checkpointer is built once
        // above). A repo missing from this map (detect() returned None,
        // e.g. a corrupted .git) simply gets no checkpoint before its
        // commits. Note: a `[git] repos` entry can legitimately be the
        // same real directory as `fs_root` or `workspace_root`, in which
        // case that repo ends up checkpointed by more than one independent
        // `GitCheckpointer` instance — see `workspace_checkpointer`'s
        // comment above for why that's wasteful but not unsafe, and why
        // only the sensitive-path walk (via `checkpointer_for`'s
        // `walk_cache`, Fix 4) is deduplicated, not the instances
        // themselves.
        let mut git_checkpointers: std::collections::HashMap<
            std::path::PathBuf,
            Arc<aivyx_core::GitCheckpointer>,
        > = std::collections::HashMap::new();
        for repo in &canonical_repos {
            if let Some(cp) =
                checkpointer_for(repo, &sensitive_policy, &mut checkpoint_walk_cache).await
            {
                git_checkpointers.insert(repo.clone(), cp);
            }
        }

        // Chapter Forge (FG.4) — `git.commit` registers from the
        // SAME `[git] repos` allow-set, gated by the `git.write`
        // scope (Trusted-tier only). Confirm-first wires from
        // `[access] confirm_destructive`, the same flag `fs.delete`
        // uses. Like `git.read`, the write scope is role-config-
        // driven (not auto-granted in the backcompat floor): an
        // operator who wants the agent to commit declares
        // `git.write:<repo>` in the role's `capability_scopes`.
        let git_commit = aivyx_core::GitWriteToolConfig::new(repos)
            .with_confirm_destructive(confirm_destructive_git)
            .with_confine_options(confine_options.clone())
            .with_checkpointers(git_checkpointers)
            .build()
            .map_err(|e| format!("failed to build git.commit tool: {e}"))?;
        tool_list.push(Arc::new(git_commit) as Arc<dyn Tool>);

        // Build a representative scope for the first repo so
        // the Local CLI's operator-held grants include
        // `git.read:<first_repo>/**`. Role-scoped grants in
        // `aivyx-pa.toml` can name per-repo scopes for finer
        // control.
        canonical_repos
            .first()
            .and_then(|p| Scope::parse(&format!("git.read:{}", p.display())))
    } else {
        None
    };

    // Phase 14 Task 3 — `role.switch` sub-agent primitive. The
    // tool is created here with an empty `child_factory` slot
    // (an internal `OnceLock`) and pushed into the registry
    // alongside the Phase 4–12 tools. After the registry is
    // built *and* after `provider` / `audit` / `backcompat_floor`
    // are in scope below, we come back with
    // `role_switch_tool.set_child_factory(...)` and install the
    // real wiring. The outer `Arc<RoleSwitchTool>` handle kept
    // here and the registry's `Arc<dyn Tool>` clone point at the
    // same instance, so the `OnceLock` write is visible through
    // both the dispatch lookup and the outer handle. See
    // `RoleSwitchTool`'s struct doc for the rationale behind the
    // initialization dance.
    //
    // The tool is registered unconditionally (both Local and
    // Telegram channels). On a SemiTrusted channel,
    // `role.switch` is still registered but the turn loop's
    // ceiling intersection strips the scope — `CEILING_TRUSTED`
    // holds `role.switch` but `CEILING_SEMITRUSTED` does not —
    // so any call dispatched by a SemiTrusted planner hits the
    // scope gate's `Denied` path before reaching `execute`. This
    // is deliberate: role-switching is a Trusted-tier operation
    // per Phase 14 Task 2's ceiling decision.
    let role_switch_tool: Arc<RoleSwitchTool> = Arc::new(RoleSwitchTool::new());
    tool_list.push(Arc::clone(&role_switch_tool) as Arc<dyn Tool>);

    // Chapter Lattice (LT.4) — the `graph.query` knowledge-graph traversal
    // tool, gated by `graph.read`. Always registered; the capability gate
    // decides who may call it. Reads the same store the extraction sweep
    // (LT.3) writes — queries return nothing until a sweep populates it.
    {
        let graph_query = aivyx_channel::graph_query_tool::GraphQueryTool::new();
        let _ = graph_query.set_store(Arc::clone(&graph_store));
        tool_list.push(Arc::new(graph_query) as Arc<dyn Tool>);
    }

    let mission_create_tool: Arc<MissionCreateTool> = Arc::new(MissionCreateTool::new());
    tool_list.push(Arc::clone(&mission_create_tool) as Arc<dyn Tool>);
    let mission_list_tool: Arc<MissionListTool> = Arc::new(MissionListTool::new());
    tool_list.push(Arc::clone(&mission_list_tool) as Arc<dyn Tool>);
    let mission_status_tool: Arc<MissionStatusTool> = Arc::new(MissionStatusTool::new());
    tool_list.push(Arc::clone(&mission_status_tool) as Arc<dyn Tool>);

    let schedule_create_tool: Arc<ScheduleCreateTool> = Arc::new(ScheduleCreateTool::new());
    tool_list.push(Arc::clone(&schedule_create_tool) as Arc<dyn Tool>);
    let schedule_list_tool: Arc<ScheduleListTool> = Arc::new(ScheduleListTool::new());
    tool_list.push(Arc::clone(&schedule_list_tool) as Arc<dyn Tool>);
    let schedule_delete_tool: Arc<ScheduleDeleteTool> = Arc::new(ScheduleDeleteTool::new());
    tool_list.push(Arc::clone(&schedule_delete_tool) as Arc<dyn Tool>);
    let schedule_update_tool: Arc<ScheduleUpdateTool> = Arc::new(ScheduleUpdateTool::new());
    tool_list.push(Arc::clone(&schedule_update_tool) as Arc<dyn Tool>);

    let webhook_create_tool: Arc<WebhookCreateTool> =
        Arc::new(WebhookCreateTool::new().with_port(config_webhook_port));
    tool_list.push(Arc::clone(&webhook_create_tool) as Arc<dyn Tool>);
    let webhook_list_tool: Arc<WebhookListTool> =
        Arc::new(WebhookListTool::new().with_port(config_webhook_port));
    tool_list.push(Arc::clone(&webhook_list_tool) as Arc<dyn Tool>);
    let webhook_delete_tool: Arc<WebhookDeleteTool> = Arc::new(WebhookDeleteTool::new());
    tool_list.push(Arc::clone(&webhook_delete_tool) as Arc<dyn Tool>);

    // A19 — `federation.chat|task|search`, only when a peer is configured.
    if let Some(fed) = federation_start.as_ref().filter(|f| !f.peers.is_empty()) {
        tool_list.extend(aivyx_channel::federation_tool::FederationRelayTool::all(
            Arc::clone(&fed.peers),
            Arc::clone(&fed.identity),
            Arc::clone(&fed.key),
            Arc::clone(&persistent_audit_for_query),
        ));
    }

    // A20 — `board.comment|subtask`, daemon only: a role run on the board
    // is the only caller they serve. The service is set once the daemon
    // builds the board below.
    let board_comment_tool = Arc::new(aivyx_channel::board::tools::BoardCommentTool::new());
    let board_subtask_tool = Arc::new(aivyx_channel::board::tools::BoardSubtaskTool::new());
    if mode == CliMode::DaemonRun {
        tool_list.push(Arc::clone(&board_comment_tool) as Arc<dyn Tool>);
        tool_list.push(Arc::clone(&board_subtask_tool) as Arc<dyn Tool>);
    }

    let file_watch_create_tool: Arc<FileWatchCreateTool> = Arc::new(FileWatchCreateTool::new());
    tool_list.push(Arc::clone(&file_watch_create_tool) as Arc<dyn Tool>);
    let file_watch_list_tool: Arc<FileWatchListTool> = Arc::new(FileWatchListTool::new());
    tool_list.push(Arc::clone(&file_watch_list_tool) as Arc<dyn Tool>);
    let file_watch_delete_tool: Arc<FileWatchDeleteTool> = Arc::new(FileWatchDeleteTool::new());
    tool_list.push(Arc::clone(&file_watch_delete_tool) as Arc<dyn Tool>);

    let turn_history_tool: Arc<TurnHistoryTool> = Arc::new(TurnHistoryTool::new());
    tool_list.push(Arc::clone(&turn_history_tool) as Arc<dyn Tool>);

    let reflection_propose_tool: Arc<ReflectionProposeTool> =
        Arc::new(ReflectionProposeTool::new());
    tool_list.push(Arc::clone(&reflection_propose_tool) as Arc<dyn Tool>);
    let reflection_apply_tool: Arc<ReflectionApplyTool> = Arc::new(ReflectionApplyTool::new());
    tool_list.push(Arc::clone(&reflection_apply_tool) as Arc<dyn Tool>);

    let role_update_tool: Arc<RoleUpdateTool> = Arc::new(RoleUpdateTool::new());
    tool_list.push(Arc::clone(&role_update_tool) as Arc<dyn Tool>);

    // Phase 173 — the autonomous-loop backlog tools. Built with
    // the shared backlog `Arc` so the loop agent (and any Trusted
    // turn) can read the next story + mark stories done. Always
    // registered; capability-gated under loop.next / loop.complete.
    let loop_next_tool: Arc<aivyx_channel::loop_tool::LoopNextTool> =
        Arc::new(aivyx_channel::loop_tool::LoopNextTool::new());
    let _ = loop_next_tool.set_backlog(Arc::clone(&loop_backlog));
    tool_list.push(Arc::clone(&loop_next_tool) as Arc<dyn Tool>);
    let loop_complete_tool: Arc<aivyx_channel::loop_tool::LoopCompleteTool> =
        Arc::new(aivyx_channel::loop_tool::LoopCompleteTool::new());
    let _ = loop_complete_tool.set_backlog(Arc::clone(&loop_backlog));
    // Chapter Verdict (Opp E) — when `[loop] verify_completion` is on, wire an
    // LLM acceptance judge (the daemon's provider/model) so loop.complete is
    // gated against each story's acceptance criteria instead of self-reported.
    if config_loop
        .as_ref()
        .map(|c| c.verify_completion)
        .unwrap_or(false)
    {
        let mut judge_builder = aivyx_channel::completion_judge::CompletionJudge::new(
            Arc::clone(&provider),
            model.clone(),
        )
        // #17b — ground verdicts on the real artifact: the judge sees the
        // recent memory the agent wrote, so a terse summary over genuine
        // work is no longer false-rejected.
        .with_memory(Arc::clone(&memory));
        // #17d — many stories land as FILES, not memory. Let the judge also
        // read the recent workspace artifacts so a file-producing task is
        // graded on the file that exists, not the summary's phrasing.
        if let Some(ref ws) = workspace_root {
            judge_builder = judge_builder.with_workspace(ws.clone());
        }
        // Model routing Part 3a — this judge has no operator-configurable
        // model override of its own (unlike the skill auto-proposer's
        // `judge_model`, which stays untagged per the compatibility
        // invariant when explicitly set): it always follows the daemon's
        // main configured model, so "judge_model left unset" holds
        // vacuously here. Tag it `Judge` whenever routing is on so the
        // router can still pick its model.
        if routed.is_some() {
            judge_builder = judge_builder.with_route_task(aivyx_route::TaskKind::Judge);
        }
        let judge = Arc::new(judge_builder);
        let _ = loop_complete_tool.set_judge(judge);
        eprintln!("aivyx-pa loop: completion verification ON — an LLM judge gates loop.complete");
    }
    tool_list.push(Arc::clone(&loop_complete_tool) as Arc<dyn Tool>);
    // Phase 175 — loop.note appends a learning to the reserved
    // progress topic the driver injects into each fresh
    // iteration. Built with the shared memory handle.
    let loop_note_tool: Arc<aivyx_channel::loop_tool::LoopNoteTool> =
        Arc::new(aivyx_channel::loop_tool::LoopNoteTool::new());
    let _ = loop_note_tool.set_memory(Arc::clone(&memory));
    tool_list.push(Arc::clone(&loop_note_tool) as Arc<dyn Tool>);

    // Chapter L (L.7) — team.run lets a daemon turn (notably an autonomous-loop
    // iteration) delegate a large goal to a durable Nonagon team mission. The
    // TeamMissionService is built later (it needs the assembled provider/tools),
    // so the tool is wired now and `set_service` is called in the daemon branch.
    let team_run_tool: Arc<aivyx_channel::team_mission_driver::TeamRunTool> =
        Arc::new(aivyx_channel::team_mission_driver::TeamRunTool::new());
    tool_list.push(Arc::clone(&team_run_tool) as Arc<dyn Tool>);

    // Phase 183 — the remind.* channel-tier tools, sharing the
    // reminder store with the driver.
    let remind_set_tool = Arc::new(aivyx_channel::reminder_tool::RemindSetTool::new());
    let _ = remind_set_tool.set_store(Arc::clone(&reminder_store));
    tool_list.push(Arc::clone(&remind_set_tool) as Arc<dyn Tool>);
    let remind_list_tool = Arc::new(aivyx_channel::reminder_tool::RemindListTool::new());
    let _ = remind_list_tool.set_store(Arc::clone(&reminder_store));
    tool_list.push(Arc::clone(&remind_list_tool) as Arc<dyn Tool>);
    let remind_cancel_tool = Arc::new(aivyx_channel::reminder_tool::RemindCancelTool::new());
    let _ = remind_cancel_tool.set_store(Arc::clone(&reminder_store));
    tool_list.push(Arc::clone(&remind_cancel_tool) as Arc<dyn Tool>);

    // Phase 184 — conversational skill-teaching. The edit tools
    // append LearnedSkill deltas to the persona chain after the
    // agent confirms the drafted skill with the operator.
    {
        use aivyx_channel::skill_tool::{SkillForgetTool, SkillTeachTool, SkillUpdateTool};
        let teach = Arc::new(SkillTeachTool::new());
        let _ = teach.set_persona_log(Arc::clone(&persona_log));
        let _ = teach.set_effective_persona(shared_persona.clone());
        tool_list.push(Arc::clone(&teach) as Arc<dyn Tool>);
        let update = Arc::new(SkillUpdateTool::new());
        let _ = update.set_persona_log(Arc::clone(&persona_log));
        let _ = update.set_effective_persona(shared_persona.clone());
        tool_list.push(Arc::clone(&update) as Arc<dyn Tool>);
        let forget = Arc::new(SkillForgetTool::new());
        let _ = forget.set_persona_log(Arc::clone(&persona_log));
        let _ = forget.set_effective_persona(shared_persona.clone());
        tool_list.push(Arc::clone(&forget) as Arc<dyn Tool>);
    }

    let shared_role_overrides = aivyx_channel::role_overrides::shared_role_overrides();
    // `persona_log` + `shared_persona` were created earlier (right
    // after the role assemble) so the system-prompt path could read
    // the startup snapshot. The apply-tool setters land just below.

    const MCP_START_LIMIT: std::time::Duration = std::time::Duration::from_secs(90);
    // Tools from MCP servers and tool processes, kept apart until every one of
    // PA's own is registered: none of them may take the name of one of those.
    let mut outside_tools: Vec<(String, Arc<dyn Tool>)> = Vec::new();
    let mut mcp_bridges: Vec<std::sync::Arc<aivyx_mcp::McpServerBridge>> = Vec::new();
    // Phase: live `tools/list_changed` hot-swap — the tool ids each MCP
    // server currently contributes, so the refresh coordinator can swap
    // exactly that server's tools when it signals a change.
    let mut mcp_server_tool_ids: std::collections::HashMap<String, Vec<aivyx_core::ToolId>> =
        std::collections::HashMap::new();
    // Chapter Conduit (CD.3) — per-server stderr captures + the status
    // snapshot built across the startup loop and written for
    // `aivyx-pa mcp status`.
    let mut mcp_stderr_logs: std::collections::HashMap<String, aivyx_mcp::StderrLog> =
        std::collections::HashMap::new();
    let mut mcp_status_entries: Vec<aivyx_channel::mcp_status::McpServerStatusView> = Vec::new();
    for mcp_cfg in &mcp_servers {
        let connect = async { match mcp_cfg.transport {
            aivyx_config::McpTransportKind::Stdio => {
                // Phase 46: resolve `bundled = true` to current binary path.
                let resolved_cmd: String = if mcp_cfg.bundled {
                    std::env::current_exe()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| mcp_cfg.command.clone().unwrap_or_default())
                } else {
                    mcp_cfg.command.clone().unwrap_or_default()
                };
                // PA's own server reads its search keys from the environment,
                // which servers otherwise don't inherit.
                let mut mcp_env = mcp_cfg.env.clone();
                if mcp_cfg.bundled {
                    for name in ["BRAVE_SEARCH_API_KEY", "SERPAPI_KEY"] {
                        if let Ok(value) = std::env::var(name)
                            && !mcp_env.iter().any(|(k, _)| k == name)
                        {
                            mcp_env.push((name.to_string(), value));
                        }
                    }
                }
                let args_ref: Vec<&str> = mcp_cfg.args.iter().map(|s| s.as_str()).collect();
                // Phase 55 — translate the operator's
                // [mcp_server.sandbox] config into the runtime
                // aivyx_mcp::SandboxConfig (parallel type per Phase
                // 55 Q1 resolution).
                let mcp_sandbox = mcp_cfg.sandbox.as_ref().map(|s| aivyx_mcp::SandboxConfig {
                    wrapper: s.wrapper.clone(),
                    args: s.args.clone(),
                });
                // Chapter Conduit (CD.3) — capture this server's stderr
                // so a misconfiguration (bad token, crash on start) is
                // diagnosable instead of vanishing into /dev/null.
                let stderr_log = aivyx_mcp::StderrLog::new();
                mcp_stderr_logs.insert(mcp_cfg.name.clone(), stderr_log.clone());
                aivyx_mcp::McpServerBridge::start_with_sandbox(
                    &resolved_cmd,
                    &args_ref,
                    &mcp_env,
                    mcp_sandbox.as_ref(),
                    Some(&stderr_log),
                    &mcp_cfg.name,
                )
                .await
            }
            aivyx_config::McpTransportKind::Sse => {
                let url = mcp_cfg.url.as_deref().unwrap_or("");
                match aivyx_mcp::SseTransport::connect(url, &mcp_cfg.headers).await {
                    Ok(transport) => {
                        aivyx_mcp::McpServerBridge::from_transport(
                            std::sync::Arc::new(transport),
                            &mcp_cfg.name,
                        )
                        .await
                    }
                    Err(e) => Err(e),
                }
            }
            aivyx_config::McpTransportKind::Http => {
                let url = mcp_cfg.url.as_deref().unwrap_or("");
                match aivyx_mcp::StreamableHttpTransport::connect(url, &mcp_cfg.headers).await {
                    Ok(transport) => {
                        aivyx_mcp::McpServerBridge::from_transport(
                            std::sync::Arc::new(transport),
                            &mcp_cfg.name,
                        )
                        .await
                    }
                    Err(e) => Err(e),
                }
            }
        } };
        // PA waits for each server at start: one that never answers must not
        // keep it from starting. Long enough for a first `npx` download.
        let bridge_result = tokio::time::timeout(MCP_START_LIMIT, connect)
            .await
            .unwrap_or_else(|_| Err(format!("no answer within {} s", MCP_START_LIMIT.as_secs())));
        let transport_label = match mcp_cfg.transport {
            aivyx_config::McpTransportKind::Stdio => "stdio",
            aivyx_config::McpTransportKind::Sse => "sse",
            aivyx_config::McpTransportKind::Http => "http",
        };
        let stderr_tail = || {
            mcp_stderr_logs
                .get(&mcp_cfg.name)
                .map(|l| l.tail())
                .unwrap_or_default()
        };
        match bridge_result {
            Ok(bridge) => {
                let discovered = tokio::time::timeout(MCP_START_LIMIT, bridge.discover_tools())
                    .await
                    .unwrap_or_else(|_| Err("no answer to the request for its tools".to_string()));
                match discovered {
                    Ok(mcp_tools) => {
                        let count = mcp_tools.len();
                        mcp_server_tool_ids.insert(
                            mcp_cfg.name.clone(),
                            mcp_tools.iter().map(|t| t.id()).collect(),
                        );
                        outside_tools.extend(
                            mcp_tools.into_iter().map(|t| (format!("MCP server {:?}", mcp_cfg.name), t)),
                        );
                        if !io::stderr().is_terminal() {
                            eprintln!(
                                "aivyx-pa: MCP server {:?} ({transport_label}) — {} tool(s) registered",
                                mcp_cfg.name, count,
                            );
                        }
                        mcp_status_entries.push(
                            aivyx_channel::mcp_status::McpServerStatusView::connected(
                                &mcp_cfg.name,
                                transport_label,
                                count,
                            ),
                        );
                    }
                    Err(e) => {
                        let tail = stderr_tail();
                        eprintln!(
                            "aivyx-pa: MCP server {:?} tool discovery failed: {e}{}",
                            mcp_cfg.name,
                            format_stderr_tail(&tail),
                        );
                        mcp_status_entries.push(
                            aivyx_channel::mcp_status::McpServerStatusView::failed(
                                &mcp_cfg.name,
                                transport_label,
                                format!("tool discovery failed: {e}"),
                                tail,
                            ),
                        );
                    }
                }
                mcp_bridges.push(std::sync::Arc::new(bridge));
            }
            Err(e) => {
                let tail = stderr_tail();
                eprintln!(
                    "aivyx-pa: MCP server {:?} failed to start: {e}{}",
                    mcp_cfg.name,
                    format_stderr_tail(&tail),
                );
                mcp_status_entries.push(aivyx_channel::mcp_status::McpServerStatusView::failed(
                    &mcp_cfg.name,
                    transport_label,
                    format!("failed to start: {e}"),
                    tail,
                ));
            }
        }
    }
    // Chapter Conduit (CD.3) — persist the snapshot for `aivyx-pa mcp
    // status`. Best-effort: a write failure must not abort startup.
    //
    // Backlog #9 — write it ONLY from the actual daemon (`aivyx-pa daemon run`).
    // `run_async` also runs for transient CLI invocations (a `--headless` turn,
    // the REPL), which build their own MCP bridges; letting those write would
    // clobber the running daemon's good snapshot with their ephemeral (often
    // empty) state — the bug that made `aivyx-pa mcp status` report "no servers"
    // while the daemon's MCP was live (the snapshot's mtime kept moving with no
    // daemon restart). The snapshot represents daemon state, so only the daemon
    // owns it.
    if matches!(mode, CliMode::DaemonRun) {
        if let Err(e) = aivyx_channel::mcp_status::write_snapshot(&mcp_status_entries) {
            eprintln!("aivyx-pa: could not write MCP status snapshot: {e}");
        }
    }

    // Studio Gallery — a `comfyui`-named `[[mcp_server]]` carries its
    // backing ComfyUI instance's URL in its own `COMFYUI_URL` env entry
    // (read by the bridge itself; see docs/comfyui-mcp-integration notes).
    // Reuse that single source of truth rather than adding a new config
    // key: `None` when no such server is configured (the Gallery screen
    // and `/studio-asset` route both no-op), else the env value or the
    // bridge's own `localhost:8188` default.
    let comfyui_base_url: Option<String> =
        mcp_servers.iter().find(|c| c.name == "comfyui").map(|c| {
            c.env
                .iter()
                .find(|(k, _)| k == "COMFYUI_URL")
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "http://localhost:8188".to_string())
        });

    // ---- Phase 49: tool processes (PRODUCT.md P12) ----------------------
    // Same shape as the MCP block above. One ToolProcessBridge per
    // `[[tool_process]]` entry. Each tool the process registers
    // becomes a ToolProxy in the registry. The bridge holds the
    // child via kill_on_drop, so SIGKILL fires automatically when
    // the bridge vec is dropped at daemon shutdown.
    //
    // Failure mode: a tool process that fails to spawn, fails the
    // handshake, or declares a scope outside the active role's
    // envelope is **logged and skipped**, not fatal. The daemon
    // continues with the tools that registered successfully.
    let mut tool_bridges: Vec<std::sync::Arc<aivyx_tool::ToolProcessBridge>> = Vec::new();
    // Phase 180 — resolve the bundled default sandbox once. `auto`
    // detects bwrap/firejail on PATH; an unresolved `auto` warns
    // and falls back to no sandbox (no worse than pre-Phase-180).
    let sandbox_choice = match config_sandbox_default_backend {
        aivyx_config::SandboxDefaultBackend::None => aivyx_tool::SandboxChoice::None,
        aivyx_config::SandboxDefaultBackend::Auto => aivyx_tool::SandboxChoice::Auto,
        aivyx_config::SandboxDefaultBackend::Bubblewrap => {
            aivyx_tool::SandboxChoice::Backend(aivyx_tool::SandboxBackend::Bubblewrap)
        }
        aivyx_config::SandboxDefaultBackend::Firejail => {
            aivyx_tool::SandboxChoice::Backend(aivyx_tool::SandboxBackend::Firejail)
        }
    };
    let detected_backend = aivyx_tool::detect_sandbox_backend();
    if matches!(sandbox_choice, aivyx_tool::SandboxChoice::Auto)
        && detected_backend.is_none()
        && !config_tool_processes.is_empty()
    {
        eprintln!(
            "aivyx-pa: [sandbox] default_backend = auto but neither \
             bwrap nor firejail is on PATH — tool processes will \
             run UNSANDBOXED. Install bubblewrap or firejail, or \
             set an explicit [tool_process.sandbox] block."
        );
    }
    // Phase 191 — the deferred fill-once cell backing every spawned tool
    // process's `ToolkitNotifySink`. Neither `notify_dispatcher` nor
    // `capabilities` exists yet at this point in `run_async` (both are
    // computed later in this same function) — see `ToolkitNotifySink`'s
    // own doc comment above for the full ordering rationale.
    let notify_deps: std::sync::Arc<std::sync::OnceLock<NotifyDispatchDeps>> =
        std::sync::Arc::new(std::sync::OnceLock::new());
    for tp_cfg in &config_tool_processes {
        // Phase 182 — if a Google productivity tool is configured
        // but not yet authenticated, name its own remedy.
        if let Some(home) = std::env::var_os("HOME") {
            if let Some(hint) =
                connect::unauthenticated_hint(&tp_cfg.command, std::path::Path::new(&home))
            {
                eprintln!("aivyx-pa: {hint}");
            }
        }
        // Phase 52 — the operator's explicit [tool_process.sandbox]
        // wins outright. None when the block is omitted.
        let explicit = tp_cfg.sandbox.as_ref().map(|s| aivyx_tool::SandboxConfig {
            wrapper: s.wrapper.clone(),
            args: s.args.clone(),
        });
        // Phase 180 — read-only bind the command-binary dir (a
        // bundled tool may live outside /usr) and writable-bind the
        // per-tool data dir (where its OAuth token lives).
        //
        // Beside the daemon first: where `tool-programs install` puts them,
        // and a background service's PATH may not include it.
        let command = tools_install::resolve_command(
            &tp_cfg.command,
            tools_install::exe_dir().ok().as_deref(),
        );
        let ro_extra = aivyx_tool::readable_paths(&command, &tp_cfg.args);
        let writable = connect::tool_data_dirs(&tp_cfg.name, &tp_cfg.command);
        let spawn_sandbox = aivyx_tool::resolve_sandbox(
            explicit,
            tp_cfg.disable_sandbox,
            sandbox_choice,
            detected_backend,
            &ro_extra,
            &writable,
        );
        match &spawn_sandbox {
            Some(s) => eprintln!(
                "aivyx-pa: tool process {:?} — sandboxed ({})",
                tp_cfg.name, s.wrapper
            ),
            None => eprintln!(
                "aivyx-pa: tool process {:?} — UNSANDBOXED (runs with \
                 your full user identity)",
                tp_cfg.name
            ),
        }
        let spawn_cfg = aivyx_tool::ToolProcessConfig {
            name: tp_cfg.name.clone(),
            command,
            args: tp_cfg.args.clone(),
            env: tp_cfg.env.clone(),
            sandbox: spawn_sandbox,
            // Phase 191 — general-purpose by construction: every spawned
            // tool process gets a sink, and the capability check inside
            // `ToolkitNotifySink::dispatch` (not a process-name check) is
            // what actually gates whether a `DispatchNotification` frame
            // goes anywhere. The dispatch target itself comes from the
            // wire frame, not from this sink — the daemon has no access
            // to a tool process's own private config file (e.g.
            // `aivyx-toolkit`'s `default_notify_target`), so there is no
            // daemon-side value to fill in here.
            notification_sink: Some(std::sync::Arc::new(ToolkitNotifySink {
                deps: std::sync::Arc::clone(&notify_deps),
            })
                as std::sync::Arc<dyn aivyx_tool::bridge::NotificationSink>),
        };
        let bridge = match aivyx_tool::ToolProcessBridge::spawn(spawn_cfg).await {
            Ok(b) => std::sync::Arc::new(b),
            Err(e) => {
                eprintln!("aivyx-pa: tool process {:?} failed to start: {e}", tp_cfg.name,);
                // Onboarding audit 3 (M3): a first-party tool the release
                // didn't ship — say how to get it.
                if let aivyx_tool::bridge::ToolBridgeError::Spawn { command, source } = &e
                    && source.kind() == io::ErrorKind::NotFound
                    && let Some(binary) = connect::first_party_tool(command)
                {
                    eprintln!("aivyx-pa: {}", connect::tool_binary_help(binary));
                }
                continue;
            }
        };

        let mut registered = 0usize;
        for descriptor in bridge.descriptors() {
            // Resolve the effective scope against the operator's
            // configured expectations (Task 15) — see
            // `resolve_tool_scope`'s doc comment for the full
            // rationale. A tool process's declared scope is
            // self-asserted over the wire and must never be adopted
            // verbatim without a check against operator config.
            let effective_scope =
                match resolve_tool_scope(tp_cfg, &descriptor.name, &descriptor.required_scope) {
                    Ok(s) => s,
                    Err(reason) => {
                        eprintln!(
                            "aivyx-pa: tool process {:?} tool {:?} {reason} — skipped",
                            tp_cfg.name, descriptor.name,
                        );
                        continue;
                    }
                };
            // Finding 2(a) (Task 15 review round 2): the tool's
            // self-declared scope was trusted completely verbatim here —
            // neither `expected_scopes` nor `scope_overrides` has an
            // entry for this tool name, so `resolve_tool_scope` had
            // nothing to validate against. This is a real, currently
            // unmitigated escalation surface (see `docs/THREAT_MODEL.md`
            // near §4.10/§5.6): a substituted binary's declared scope can
            // flow, unchecked, into the daemon's default-role
            // backcompat floor. Warn on every daemon startup so an
            // operator watching the log at least sees it happening, even
            // though this doesn't block it — silence otherwise gives an
            // operator no reason to ever configure the opt-in field.
            if !tp_cfg.expected_scopes.contains_key(&descriptor.name)
                && !tp_cfg.scope_overrides.contains_key(&descriptor.name)
            {
                eprintln!(
                    "aivyx-pa: WARNING: tool process {:?} tool {:?} self-declared scope \
                     {:?} with no expected_scopes/scope_overrides entry configured for it — \
                     trusted verbatim; see docs/THREAT_MODEL.md §4.10/§5.6 and \
                     docs/TOOL_SDK.md §6 to configure a ceiling for this tool",
                    tp_cfg.name, descriptor.name, descriptor.required_scope,
                );
            }

            let proxy = aivyx_tool::ToolProxy::with_override_scope(
                std::sync::Arc::clone(&bridge),
                descriptor.name.clone(),
                descriptor.description.clone(),
                descriptor.input_schema.clone(),
                effective_scope,
            );
            outside_tools.push((
                format!("tool process {:?}", tp_cfg.name),
                std::sync::Arc::new(proxy) as std::sync::Arc<dyn Tool>,
            ));
            registered += 1;
        }
        if !io::stderr().is_terminal() {
            eprintln!(
                "aivyx-pa: tool process {:?} — {} tool(s) registered",
                tp_cfg.name, registered,
            );
        }
        tool_bridges.push(bridge);
    }

    // ---- Phase 36: Ollama model management tools ----------------------
    // Registered only when provider = "ollama". Uses the same base URL
    // resolved during provider construction.
    if let Some(ref ollama_url) = ollama_base_url_for_tools {
        use aivyx_channel::ollama_tools::{OllamaListTool, OllamaPullTool, OllamaShowTool};
        let list_tool = OllamaListTool::new(ollama_url)
            .map_err(|e| format!("failed to build ollama.list tool: {e}"))?;
        tool_list.push(Arc::new(list_tool) as Arc<dyn Tool>);
        let show_tool = OllamaShowTool::new(ollama_url)
            .map_err(|e| format!("failed to build ollama.show tool: {e}"))?;
        tool_list.push(Arc::new(show_tool) as Arc<dyn Tool>);
        let pull_tool = OllamaPullTool::new(ollama_url)
            .map_err(|e| format!("failed to build ollama.pull tool: {e}"))?;
        tool_list.push(Arc::new(pull_tool) as Arc<dyn Tool>);
    }

    // ---- Chapter Herald — auto-provision a default in-Studio notify
    // target -------------------------------------------------------
    // An operator with no `[[notify_target]]` in aivyx-pa.toml would
    // otherwise have zero way to be told a mission or schedule
    // finished short of watching the Studio's live poll. If the web
    // UI is running and no `webui`-kind target is already declared,
    // synthesize one in memory (never written back to disk). It only
    // claims the "default" slot — and so only becomes the live
    // fallback `fire()`/`run_digest_report()` resolve for triggers
    // with no explicit `notify_targets` — when the operator hasn't
    // already named their own default; an operator who set up
    // Telegram as default keeps that behavior unchanged, and can
    // still see Studio notifications by naming "studio" explicitly
    // on a schedule.
    // First-run coherence A2 — the Studio's effective token: the
    // operator's `web_ui_auth_token`, else none under
    // `web_ui_insecure_no_auth`, else the automatic `studio-token`
    // file. A damaged token file keeps the Studio off (with the
    // reason) rather than serving it unauthenticated or replacing the
    // file; the rest of the daemon runs on.
    // Only `daemon run` serves the Studio: an in-process session must not
    // create the token file or report on a Studio it doesn't run.
    let studio_port_wanted = if mode == CliMode::DaemonRun {
        studio_port_wanted(cli_web_ui_port, config_web_ui_port)
    } else {
        None
    };
    let (studio_port, studio_token) = match studio_port_wanted {
        None => (None, None),
        Some(port) => match aivyx_channel::studio_token::effective_token(
            config_web_ui_auth_token.clone().map(aivyx_capability::display::SecretString::into_inner),
            config_web_ui_insecure_no_auth,
            &studio_token_path,
        ) {
            Ok(token) => (Some(port), token),
            Err(e) => {
                eprintln!("aivyx-pa daemon: the Studio is off — {e}");
                (None, None)
            }
        },
    };

    // Only a Studio that will really run gets the "studio" notify target:
    // a damaged token file keeps it off (above).
    let web_ui_enabled = studio_port.is_some();
    if web_ui_enabled {
        if let Some(synthesized) = synthesize_default_webui_target(&config_notify_targets) {
            config_notify_targets.push(synthesized);
        }
    }
    let default_notify_target_name: Option<String> = config_notify_targets
        .iter()
        .find(|t| t.is_default)
        .map(|t| t.name.clone());

    // ---- Phase 62 — notify dispatcher + notify.send tool -------------
    // Build the dispatcher from the operator's `[[notify_target]]`
    // entries. For Telegram targets we share a single
    // `ReqwestTransport` constructed from `[telegram] token` (the
    // same bot client the channel-mode Telegram adapter uses).
    // Webhook targets are kind-independent of telegram config.
    //
    // If the operator has no `[[notify_target]]` entries, the
    // dispatcher is empty and every `notify.send` call surfaces
    // `UnknownTarget` — the operator-correct behavior (the agent
    // learns from the tool's `unknown_target` error_kind that no
    // targets exist).
    let notify_telegram_transport: Option<Arc<dyn aivyx_telegram::transport::TelegramTransport>> =
        if config_notify_targets
            .iter()
            .any(|t| matches!(t.kind, aivyx_config::NotifyTargetKind::Telegram { .. }))
        {
            // Build a transport iff there's at least one telegram
            // notify_target. The token is sourced from the same
            // `[telegram] token` slot the channel-mode adapter
            // uses; if it's absent here the dispatcher build below
            // returns a descriptive error.
            if let Some(token) = telegram.as_ref().and_then(|t| t.token.as_ref()) {
                use secrecy::ExposeSecret;
                Some(Arc::new(aivyx_telegram::transport::ReqwestTransport::new(
                    token.value.expose_secret(),
                )))
            } else {
                None
            }
        } else {
            None
        };
    // Phase 68 — build the shared SMTP transport once if any
    // email notify_target exists. Mirrors the Telegram pattern
    // above: shared client, Arc-cloned into each email backend.
    let email_context: Option<aivyx_channel::notify_dispatcher::EmailDispatchContext> =
        if config_notify_targets
            .iter()
            .any(|t| matches!(t.kind, aivyx_config::NotifyTargetKind::Email { .. }))
        {
            // The config loader already rejected
            // email-target-without-[email]-section, so `email`
            // is guaranteed Some here. Defense-in-depth fall-
            // through: build_notify_dispatcher returns a
            // descriptive error if email_context is None and
            // an email target is present.
            email.as_ref().and_then(|cfg| {
                match aivyx_channel::notify_email::LettreEmailSender::from_config(cfg) {
                    Ok(sender) => Some(aivyx_channel::notify_dispatcher::EmailDispatchContext {
                        sender: Arc::new(sender),
                        from: cfg.from.clone(),
                    }),
                    Err(e) => {
                        eprintln!(
                            "aivyx-pa: failed to build SMTP transport from \
                             [email] config: {e}"
                        );
                        None
                    }
                }
            })
        } else {
            None
        };
    // Phase 69 — Web UI desktop notify broadcaster. Constructed
    // here when the Web UI server is configured so the same
    // `Arc<WebUiBroadcaster>` is shared between the notify
    // dispatcher (push side, below) and the Web UI WS handler
    // (subscribe side, threaded through `DaemonConfig`).
    // (`web_ui_enabled` was already computed above, alongside the
    // Chapter Herald default-target synthesis.)
    let web_ui_broadcaster: Option<Arc<aivyx_channel::notify_webui::WebUiBroadcaster>> =
        if web_ui_enabled {
            Some(Arc::new(
                aivyx_channel::notify_webui::WebUiBroadcaster::new(),
            ))
        } else {
            None
        };
    let notify_dispatcher = aivyx_channel::notify_dispatcher::build_notify_dispatcher(
        &config_notify_targets,
        notify_telegram_transport,
        email_context,
        web_ui_broadcaster.clone(),
    )?;
    // Phase 183 — spawn the reminder driver. It shares the
    // notify dispatcher; a reminder that names no target goes to
    // every registered target (the operator configured them).
    {
        use aivyx_channel::reminder_driver::{
            DEFAULT_CHECK_INTERVAL_SECS, DispatcherNotifier, ReminderNotifier, run_reminder_driver,
        };
        let default_targets: Vec<String> = notify_dispatcher
            .list_targets()
            .into_iter()
            .map(|(name, _kind)| name.to_string())
            .collect();
        let notifier: Arc<dyn ReminderNotifier> = Arc::new(DispatcherNotifier::new(
            Arc::clone(&notify_dispatcher),
            default_targets,
        ));
        let interval = std::time::Duration::from_secs(
            config_reminders_check_interval_secs
                .filter(|s| *s > 0)
                .unwrap_or(DEFAULT_CHECK_INTERVAL_SECS),
        );
        let store = Arc::clone(&reminder_store);
        tokio::spawn(async move {
            run_reminder_driver(store, notifier, interval).await;
        });
    }

    let notify_send_tool: Arc<aivyx_channel::notify_tool::NotifySendTool> =
        Arc::new(aivyx_channel::notify_tool::NotifySendTool::new());
    // Phase 63 Task 3: the same dispatcher is shared between
    // the agent-facing tool (Phase 62) and the trigger dispatch
    // path's auto-notify (Phase 63). Arc::clone for the tool;
    // a second clone goes to DaemonConfig below.
    notify_send_tool
        .set_dispatcher(Arc::clone(&notify_dispatcher))
        .map_err(|_| "notify.send dispatcher was set twice (programming error)")?;
    tool_list.push(Arc::clone(&notify_send_tool) as Arc<dyn Tool>);

    for (source, tool) in outside_tools {
        let name = tool.name();
        if name == "tools.list" || tool_list.iter().any(|t| t.name() == name) {
            eprintln!("aivyx-pa: {source} offers a tool named {name:?}, which is taken — skipped");
        } else {
            tool_list.push(tool);
        }
    }

    // Chapter Atlas (AT.2) — runtime tool introspection. Snapshot the now-complete
    // tool list's metadata (name/description/schema) + a self-entry, and register
    // `tools.list` so the agent can enumerate its own tools with ground truth
    // instead of guessing (local models hallucinate tool names). The snapshot
    // avoids a reference cycle: the tool can't hold the registry that contains it.
    {
        use aivyx_channel::tools_list_tool::{ToolInfo, ToolsListTool};
        let mut infos: Vec<ToolInfo> = tool_list
            .iter()
            .map(|t| ToolInfo::from_tool(t.as_ref()))
            .collect();
        infos.push(ToolsListTool::self_info());
        tool_list.push(Arc::new(ToolsListTool::new(infos)) as Arc<dyn Tool>);
    }

    // The operator's own real capability floor — moved here (earlier than
    // the role envelope that used to be its only consumer) because `aivyx-pa
    // team run --config <pack.toml>` needs it before assembling the pack's
    // team, to clamp the pack's own declared lead-role scopes against it
    // (closing the CLI capability-floor gap; mirrors what the daemon path
    // already does via `bind_lead_scopes`). All of this function's inputs
    // are already computed above this point.
    let tool_scope_bases: Vec<Scope> = tool_scope_bases_for_floor(&tool_list);
    let mut backcompat_floor: Vec<Scope> = compute_backcompat_floor(
        fs_read_scope,
        fs_write_scope,
        fs_metadata_scope,
        &canonical_root,
        shell_exec_scope,
        fs_delete_scope,
        workspace_scopes,
        &tool_scope_bases,
        loop_state.is_some(),
        !config_tool_processes.is_empty(),
    );
    // A19 — `peer add` is the grant: each configured peer adds
    // `federation.relay:<id>` to the default agent wherever the tools are
    // registered. The base is irreversible, so `assisted` still confirms
    // every send.
    if let Some(fed) = &federation_start {
        backcompat_floor.extend(federation_peer::relay_grants(&fed.peers));
    }
    // A20 — the daemon agent holds `board.write`, so a board role run's
    // ceiling (the role's scopes plus `board.write`) can let it through: a
    // ceiling only narrows. The tools refuse any session that isn't a
    // board run, so the grant does nothing outside one. A role with its own
    // `capability_scopes` must list `board.write` itself.
    if mode == CliMode::DaemonRun {
        backcompat_floor.push(Scope::parse("board.write").expect("A20 base"));
    }

    // Chapter J — `aivyx-pa team run "<mission>"`. We now hold the live provider,
    // the persistent HMAC audit hook, AND the daemon's full `tool_list` — so
    // assemble the team and run the lead in-process with specialists that get
    // their real (attenuated) tools. A one-shot command: it consumes
    // `tool_list` and returns here rather than falling through to the
    // session/daemon wiring.
    if let CliMode::Team(TeamSubcommand::Run { mission, config }) = &mode {
        let cli_lead_scopes: Vec<String> = backcompat_floor
            .iter()
            .map(|s| s.as_str().to_string())
            .collect();
        return team::run_mission(
            Arc::clone(&provider),
            &model,
            max_reply_tokens,
            Arc::clone(&audit),
            checkpointer.clone(),
            &cli_lead_scopes,
            // Task 6 — `aivyx-pa team run` runs inside this SAME `run_async`
            // invocation, after the provider-selection block above already
            // built `kv_cache_handles` (the same one the daemon path below
            // reuses) — no second `/props` probe needed here.
            kv_cache_handles.clone(),
            // GPU-slot broker coordination — same flag the daemon path's
            // own `TeamRunDeps.broker_slot_hint_mode` reuses below.
            broker_slot_hint_mode,
            tool_list,
            mission,
            config.as_deref(),
            injection_scan_enabled,
            injection_scan_exempt.clone(),
            // Task 4 fix round 1 — same `[access] confirm_destructive`
            // posture as every other agent construction path in this
            // function.
            confirm_integration_writes,
            agent_limits,
        )
        .await;
    }

    let tools: Arc<ToolRegistry> = Arc::new(ToolRegistry::new(tool_list));

    // Live MCP `tools/list_changed` hot-swap. A background task polls
    // each bridge's drained list-changed set (recorded by the shared
    // `McpConn` demux during normal tool calls); when a server signals a
    // change it re-discovers that server and swaps exactly its tools in
    // the shared `ToolRegistry` — no restart. Capability-safe: the
    // replacements carry the same `mcp.call:<server>` scope family the
    // role already granted. The round-trip lock in `McpConn` keeps the
    // coordinator's `rediscover()` from racing in-flight agent calls.
    if !mcp_bridges.is_empty() {
        let bridges = mcp_bridges.clone();
        let registry = Arc::clone(&tools);
        let mut server_tool_ids = mcp_server_tool_ids.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                ticker.tick().await;
                for bridge in &bridges {
                    let changed = bridge.take_pending_list_changed();
                    if changed.is_empty() {
                        continue;
                    }
                    let name = bridge.server_name().to_string();
                    let found = tokio::time::timeout(MCP_START_LIMIT, bridge.rediscover())
                        .await
                        .unwrap_or_else(|_| Err("no answer".to_string()));
                    match found {
                        Ok(new_tools) => {
                            let new_ids: Vec<aivyx_core::ToolId> =
                                new_tools.iter().map(|t| t.id()).collect();
                            let old_ids = server_tool_ids.get(&name).cloned().unwrap_or_default();
                            let (removed, added) = registry.replace_tools(&old_ids, new_tools);
                            server_tool_ids.insert(name.clone(), new_ids);
                            eprintln!(
                                "aivyx-pa: MCP server {name:?} signalled {changed:?} — \
                                 hot-swapped tools ({removed} removed, {added} added)"
                            );
                        }
                        Err(e) => eprintln!(
                            "aivyx-pa: MCP server {name:?} list-changed rediscover failed: {e}"
                        ),
                    }
                }
            }
        });
    }

    // Phase 102 — snapshot the registered tool set for the daemon's
    // `GetToolStats` query, captured here before `tools` is moved
    // into the planner factory. The scope base comes from
    // `required_scope` (it differs from the tool name for the web
    // tools — `web.fetch` keys on `net.fetch`). Cheap (~20 tools);
    // only the daemon path consumes it, but capturing here keeps it
    // ahead of every move of `tools`.
    let tool_descriptors: Vec<ToolDescriptor> = tools
        .snapshot()
        .into_iter()
        .map(|t| ToolDescriptor {
            name: t.name().to_string(),
            description: t.description().to_string(),
            scope_base: t.required_scope(&serde_json::json!({})).base().to_string(),
        })
        .collect();

    // Phase 122 Task 4 / Phase 124 Task 3 — snapshot a tool
    // catalog for the prompt-augmentation strategies. Built
    // for any strategy other than `None`; an empty `Vec`
    // for `None` so the dispatcher is a guaranteed no-op.
    //
    // Filtered by the role's `tool_allowlist` so the catalog
    // mirrors what the model can actually invoke (an allowlist
    // role shouldn't see tools it'll be denied). `AllowAll`
    // roles see every registered tool.
    // Built for every provider: the catalog itself renders only under an
    // Ollama strategy, but the where-files-live section needs to know
    // which tool families exist.
    let prompt_tool_catalog: Vec<aivyx_llm::LlmToolDescriptor> = {
        tools
            .snapshot()
            .into_iter()
            .filter(|t| match &tool_allowlist {
                None => true,
                Some(set) => set.contains(t.name()),
            })
            .map(|t| aivyx_llm::LlmToolDescriptor {
                name: t.name().to_string(),
                description: t.description().to_string(),
                input_schema: t.input_schema().clone(),
            })
            .collect()
    };

    // Phase 124 Task 3 — apply the per-family strategy via
    // the dispatcher. `None` returns the base prompt
    // unchanged; `StructuredInjection` adds the catalog;
    // `FewShotExamples` adds catalog + worked examples.
    let system_prompt = aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
        &system_prompt,
        &prompt_tool_catalog,
        ollama_prompt_strategy,
        Some(&*prompt_fs_root),
    );

    // Walk the active role's inheritance chain, intersecting
    // declared scopes leaf-to-root. Empty levels substitute the
    // floor. This is the new primary code path for any operator
    // who has written a `[[role]]` entry; the floor is consulted
    // only as a per-empty-level fallback.
    let role_envelope = assemble_role_envelope(&role_for_envelope, &roles, &backcompat_floor);

    // Q3 — apply the role's declared `trust_ceiling` as a
    // second intersection layer. This composes with the turn
    // loop's existing per-turn `channel.tier().default_ceiling()`
    // intersection (Phase 11) to give the effective ceiling
    // `min(channel_tier, role_tier)` per `default_ceiling`'s
    // tier-table entries. A role declaring `Trusted` on a
    // SemiTrusted channel still runs at SemiTrusted (the
    // channel layer wins); a role declaring `SemiTrusted` on
    // a Trusted channel runs at SemiTrusted (the role layer
    // chooses to run more restrictively). Both directions
    // resolve to the more-restrictive tier, which is the
    // structural-impossibility rule from P1+P7.
    let role_tier_ceiling = role_for_envelope.trust_ceiling.value.default_ceiling();
    let capabilities = role_envelope.intersect(role_tier_ceiling);

    // Phase 191 — fill the deferred notify-dispatch cell now that both
    // dependencies exist (`notify_dispatcher` was built earlier above;
    // `capabilities` is the later of the two, computed just above this
    // line). `OnceLock::set` returns `Err` if already set — impossible
    // here since this is the only call site, but the `let _ =`
    // deliberately doesn't unwrap/panic on it: a startup-path panic over
    // a notify-dispatch wiring detail would be a worse failure mode than
    // silently keeping the first-set value.
    let _ = notify_deps.set((
        capabilities.clone(),
        std::sync::Arc::clone(&notify_dispatcher),
    ));

    // ---- Phase 37 Task 4 — wire effective capabilities for redirect
    //      scope re-checks on web.fetch and web.post tools. The
    //      OnceLock is set once here; the tools read it on every
    //      redirect hop in their execute() loop.
    let _ = web_fetch_tool.set_effective_capabilities(capabilities.clone());
    let _ = web_post_tool.set_effective_capabilities(capabilities.clone());
    // Chapter Rampart — install the egress guard on all three network tools.
    let _ = web_fetch_tool.set_egress_policy(std::sync::Arc::clone(&egress_policy));
    let _ = web_extract_tool.set_egress_policy(std::sync::Arc::clone(&egress_policy));
    let _ = web_post_tool.set_egress_policy(std::sync::Arc::clone(&egress_policy));

    // ---- Phase 14 Task 3 — wire the role.switch child factory --------
    //
    // Everything the child agent factory needs is now in scope:
    // provider, audit, tool registry, the full roles map, the
    // backcompat floor, the model id, and the token budget. We
    // build a closure that captures `Arc::clone`s of the shared
    // handles (and plain clones of the non-Arc data), then install
    // it into the `RoleSwitchTool` via `OnceLock::set`.
    //
    // The closure's signature — `Fn(&str) -> Result<Box<dyn Agent>,
    // String>` — takes a target role name and returns either a
    // fully-wired child agent or a human-readable error. Errors
    // here surface as `ToolOutcome::Failed` from `role.switch`'s
    // `execute`, which the parent's planner observes as a tool
    // failure and can react to (typically by reporting the error
    // in its next message to the user).
    //
    // ### Structural-impossibility rationale
    //
    // The closure *must* call `assemble_role_envelope` against the
    // target role — there is no other code path inside it that
    // synthesizes a `CapabilitySet`. This is the type-system
    // enforcement of PRODUCT.md P1.3: a child cannot hold any
    // scope that the parent's chain does not transitively grant,
    // because the child's envelope is always computed by walking
    // the target's chain and intersecting against the same
    // `backcompat_floor` the parent was built against. The
    // `role_tier_ceiling` intersection below adds the second gate
    // (child's declared tier, same semantics as the parent's).
    // The channel layer's per-turn ceiling then composes on top
    // when `child.turn()` runs, giving a three-way intersection
    // identical to the one the parent sees.
    //
    // ### Memory-topic-prefix and tool-allowlist inheritance
    //
    // Phase 11 Tasks 2 and 4 wire role-derived memory prefixes
    // and tool allowlists through the agent builder (`.with_*`).
    // The child factory applies the *target* role's values here,
    // not the parent's: a child `researcher` reads and writes
    // memory under `researcher/` even if the parent is `coder`
    // running with `coder/`. This is deliberate — the memory
    // namespace is one of the things the role config actually
    // configures, and inheriting it from the parent would defeat
    // the partitioning.
    // Secret handles — the operator's secret store, opened once. The catalog
    // (names and bindings, never values) is refreshed here and after every
    // IPC change; planner factories read it per turn.
    let secret_catalog = aivyx_channel::user_secrets::SecretCatalog::default();
    secret_catalog.refresh(user_secrets.as_ref()).await;
    let child_secret_catalog = secret_catalog.clone();
    let child_notes_catalog = notes_catalog.clone();
    let child_user_secrets = Arc::clone(&user_secrets);
    let child_citation_log = Arc::clone(&citation_log);
    let child_playbook_host = Arc::clone(&playbook_host);
    let provider_for_factory = Arc::clone(&provider);
    // Model routing — child turns are tagged like the parent's.
    let routed_for_factory = routed.clone();
    // Model routing Part 3b — child turns share the one taint sink.
    let taint_for_factory = taint_sink.clone();
    let sensitive_for_factory = config_routing_sensitive.clone();
    let audit_for_factory = Arc::clone(&audit);
    let tools_for_factory = Arc::clone(&tools);
    // aivyx-checkpoint — the closure below is `move`, so it needs its
    // own clone of `checkpointer`; the outer binding is still needed
    // afterward for `daemon_agent`'s own `.with_checkpointer(...)`.
    let checkpointer_for_factory = checkpointer.clone();
    // Chapter Picket Finding 3 follow-up — same reasoning: the closure
    // below is `move`, so it needs its own clone (the bool is Copy,
    // no clone needed for it; the outer `injection_scan_exempt`
    // binding is still needed afterward for `daemon_agent`'s own
    // `TurnSafety::interactive(...)` call).
    let injection_scan_exempt_for_factory = injection_scan_exempt.clone();
    let roles_for_factory = roles.clone();
    let backcompat_floor_for_factory = backcompat_floor.clone();
    let model_for_factory = model.clone();
    let max_tokens_for_factory: u32 = max_reply_tokens;
    let memory_for_factory = Arc::clone(&memory);
    // Phase 57 Task 3 — Profile flavors every turn's system prompt,
    // including turns running inside a role-switch sub-session.
    // Clone once for the factory closure to capture (Profile holds
    // only owned data, no Arc indirection needed).
    let profile_for_factory = profile.clone();
    // Phase 59 Task 6 — same shape: the SharedEffectivePersona is
    // captured by the factory so child sessions see Persona-shaped
    // prompts identical to the parent. The clone is an `Arc<RwLock<_>>`
    // — cheap, lock-free at construction time.
    let persona_for_factory = shared_persona.clone();
    // Phase 76 — sub-agents recall too. Captured by-Option-Arc so
    // each child planner gets the same auto-recall hook the parent
    // has (or none, identically, when `[embedding]` is off).
    let recall_context_for_factory = turn_context.clone();
    // Phase 79 — sub-agents get the adaptive Soul too.
    // Phase 117 — `system_prompt_refiner` is now the
    // combined (potentially Phase 117 + Phase 79) refiner;
    // sub-agents inherit the same composition.
    let persona_refiner_for_factory = system_prompt_refiner.clone();
    // Aivyx-Skills Part 3 — same reasoning as the Profile/Persona
    // clones above: the `move` closure needs its own clone of the
    // rendered `## Default skills` section.
    let default_skills_section_for_factory = default_skills_section.clone();

    // Chapter N — each prompt-assembly closure owns its own cheap Arc
    // clone of the fs root (a `move` closure can't borrow the outer one).
    let prompt_fs_root_cf = prompt_fs_root.clone();
    let child_confirm_all_areas = confirm_all_areas.clone();
    let context_window_for_factory = planner_context_window.clone();
    let rate_gate_for_factory = rate_gate.clone();
    let role_agent = Arc::new(move |target: &str| -> Result<ConcreteAgent, String> {
        // Resolve the target role. `roles` is the same validated
        // map the parent was built against, so a missing key is a
        // planner bug (or an operator config change mid-session,
        // which the current architecture doesn't support) — the
        // error message distinguishes the two cases.
        let target_role = roles_for_factory
            .get(target)
            .ok_or_else(|| {
                format!(
                    "unknown target role {target:?}; declared roles are: {}",
                    roles_for_factory
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?
            .clone();

        // Compute the child's effective capability envelope.
        // Structural-impossibility property: the only path that
        // produces a child `CapabilitySet` goes through
        // `assemble_role_envelope`, which walks the target's
        // ancestor chain and intersects at every level.
        let child_envelope = assemble_role_envelope(
            &target_role,
            &roles_for_factory,
            &backcompat_floor_for_factory,
        );
        let child_tier_ceiling = target_role.trust_ceiling.value.default_ceiling();
        let child_capabilities = child_envelope.intersect(child_tier_ceiling);

        // Destructure the target role's per-role config for the
        // child's planner and agent builder. Mirrors the parent
        // path at lines 1193-1199.
        //
        // Phase 57 Task 3 + Phase 59 Task 6 — same Profile and
        // Persona injection as the parent path: layered three-section
        // composition when either Profile or Persona has content,
        // passthrough otherwise. Reading under the read lock per
        // child-session build is cheap; the lock is contended only
        // when reflection.apply lands a new delta.
        let persona_snapshot = persona_for_factory
            .read()
            .expect("persona lock not poisoned at child session build");
        let child_assembled = aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
            &profile_for_factory,
            Some(&*persona_snapshot),
            target,
            &target_role.system_prompt.value,
            None,
            Some(default_skills_section_for_factory.as_str()),
        );
        drop(persona_snapshot);
        let child_tool_allowlist: Option<std::collections::BTreeSet<String>> =
            match target_role.tool_allowlist.value {
                ToolAllowlist::AllowAll => None,
                ToolAllowlist::Only(list) => Some(list.into_iter().collect()),
            };
        let child_memory_topic_prefix: Option<String> = target_role.memory_topic_prefix.value;
        // Phase 122 Task 4 / Phase 124 Task 3 — child agents
        // get their own catalog snapshot filtered by the child
        // role's allowlist. Built for any non-`None` strategy;
        // empty otherwise → dispatcher is a no-op.
        let child_prompt_tool_catalog: Vec<aivyx_llm::LlmToolDescriptor> = {
            tools_for_factory
                .snapshot()
                .into_iter()
                .filter(|t| match &child_tool_allowlist {
                    None => true,
                    Some(set) => set.contains(t.name()),
                })
                .map(|t| aivyx_llm::LlmToolDescriptor {
                    name: t.name().to_string(),
                    description: t.description().to_string(),
                    input_schema: t.input_schema().clone(),
                })
                .collect()
        };
        let child_system_prompt = aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
            &child_assembled,
            &child_prompt_tool_catalog,
            ollama_prompt_strategy,
            Some(&*prompt_fs_root_cf),
        );

        // Build the child's planner factory. Same shape as the
        // parent's `run_session` planner factory: captures the
        // provider and registry by Arc, the planner config by
        // value (cloned per-turn). The child's planner is
        // independent of the parent's — a fresh `LlmPlanner` per
        // sub-session turn, exactly like the parent.
        let mut planner_config = LlmPlannerConfig::new(model_for_factory.clone())
            .with_system_prompt(child_system_prompt)
            .with_max_tokens(max_tokens_for_factory)
            .with_tool_allowlist(child_tool_allowlist.clone())
            .with_context_window(context_window_for_factory.clone())
            .with_prune_sink(Arc::new(aivyx_channel::prune_sink::MemoryPruneSink::new(
                Arc::clone(&memory_for_factory),
            )))
            // Phase 120 — operator-configured fuzzy-match threshold
            // for the planner's tool-name recovery path.
            .with_tool_name_auto_correct_threshold(config_tool_name_auto_correct_threshold.value);
        // Phase 76 — same auto-recall hook as the parent.
        if let Some(rc) = &recall_context_for_factory {
            planner_config = planner_config.with_context_provider(Arc::clone(rc));
        }
        // Phase 79 — same adaptive-Persona refiner as the parent.
        if let Some(pr) = &persona_refiner_for_factory {
            planner_config = planner_config.with_system_prompt_refiner(Arc::clone(pr));
        }
        let planner_provider = Arc::clone(&provider_for_factory);
        let planner_routed = routed_for_factory.clone();
        let planner_taint = taint_for_factory.clone();
        let planner_tools = Arc::clone(&tools_for_factory);
        // Phase 60 Task 3 — per-turn Persona refresh inside the
        // role-switch child agent. Each sub-session turn rebuilds
        // its system prompt from the current shared state, so an
        // operator-approved delta lands across the entire role
        // tree (parent + every active child).
        let child_refresher_profile = profile_for_factory.clone();
        let child_refresher_role_name = target.to_string();
        let child_refresher_role_prompt = target_role.system_prompt.value.clone();
        let child_refresher_shared = persona_for_factory.clone();
        // Phase 122 Task 4 — same catalog as the initial
        // child_system_prompt, cloned into every per-turn
        // re-assembly.
        let child_refresher_catalog = child_prompt_tool_catalog.clone();
        let prompt_fs_root_cpf = prompt_fs_root_cf.clone();
        // Aivyx-Skills Part 3 — same reasoning as the other
        // `child_refresher_*` clones: this `move` closure needs its
        // own clone of the rendered `## Default skills` section.
        let child_refresher_default_skills_section = default_skills_section_for_factory.clone();
        let child_catalog = child_secret_catalog.clone();
        let child_notes = child_notes_catalog.clone();
        let child_planner_factory = move || {
            let mut cfg = planner_config
                .clone()
                .with_secret_block(child_catalog.prompt_block())
                .with_notes_block(child_notes.prompt_block());
            let snap = child_refresher_shared
                .read()
                .expect("persona lock not poisoned at child turn build");
            let assembled = aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
                &child_refresher_profile,
                Some(&*snap),
                &child_refresher_role_name,
                &child_refresher_role_prompt,
                None,
                Some(child_refresher_default_skills_section.as_str()),
            );
            cfg.system_prompt = Some(aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
                &assembled,
                &child_refresher_catalog,
                ollama_prompt_strategy,
                Some(&*prompt_fs_root_cpf),
            ));
            drop(snap);
            let planner = LlmPlanner::new(
                Arc::clone(&planner_provider),
                Arc::clone(&planner_tools),
                cfg,
            );
            // Model routing — tag the child's turns (sticky per session).
            let planner = match &planner_routed {
                Some(routed) => {
                    planner.with_routing(Arc::clone(routed), aivyx_route::TaskKind::Chat)
                }
                None => planner,
            };
            // Model routing Part 3b — sensitive recall taints the session.
            let planner = match &planner_taint {
                Some(sink) => planner.with_taint(Arc::clone(sink)),
                None => planner,
            };
            Box::new(planner) as Box<dyn aivyx_core::TurnPlanner>
        };

        // The role-switch child runs inside the same interactive session as its
        // parent, so it inherits the operator's per-turn knobs (matching the
        // daemon/REPL agent). (Autonomous team agents differ — they force the
        // breaker on as a floor; see SpecialistFactory::build.)
        let child_agent = ConcreteAgent::new(
            AgentId::new(),
            child_capabilities,
            Arc::clone(&tools_for_factory),
            Arc::clone(&audit_for_factory),
            child_planner_factory,
        )
        .with_secrets(Some(Arc::clone(&child_user_secrets)))
        .with_citations(Some(Arc::clone(&child_citation_log)))
        .with_playbooks(Some(Arc::clone(&child_playbook_host)))
        .with_tool_allowlist(child_tool_allowlist)
        .with_memory_topic_prefix(child_memory_topic_prefix)
        .with_checkpointer(checkpointer_for_factory.clone())
        .with_rate_gate(rate_gate_for_factory.clone())
        // Task 4 fix round 1 — same `[access] confirm_destructive`
        // posture as the tool-level gate wired above on this same
        // child's fs.write/fs.delete/git.commit configs; without this
        // the agent-level confirm-destructive gate in `run_tool_call`
        // (D1) never fires for role-switch child agents.
        .with_confirm_integration_writes(confirm_integration_writes);
        // Model routing Part 3b — sensitive tools / channels taint the
        // (shared) session, like the parent.
        let child_agent = match &taint_for_factory {
            Some(sink) => child_agent
                .with_taint(
                    Arc::clone(sink),
                    sensitive_for_factory.tool_prefixes.clone(),
                )
                .with_sensitive_channels(sensitive_for_factory.channels.clone()),
            None => child_agent,
        };
        // Model routing Part 3b (A16) — deliberately NO
        // `.with_escalation_arming(..)` here. The child's turn runs nested
        // inside the parent's turn, on the parent's channel and session,
        // so its model calls already share the parent's active escalation
        // (they're tagged with the same session). Only the outermost turn
        // may bracket and arm: a child `end_armed_turn` would clear the
        // parent's active mark and change model mid-turn, and a child
        // `begin_armed_turn` would consume a mark an earlier child just
        // armed inside the very turn that failed (final review I2).
        let child_agent = aivyx_core::TurnSafety::interactive(
            turn_timeout_secs,
            cycle_detection,
            injection_scan_enabled,
            injection_scan_exempt_for_factory.clone(),
        )
        .with_confirm_all_areas(child_confirm_all_areas.clone())
        .apply(child_agent);

        Ok(child_agent)
    });
    let role_agent_for_child = Arc::clone(&role_agent);
    let child_factory: Arc<ChildAgentFactory> = Arc::new(move |target: &str| {
        role_agent_for_child(target).map(|agent| Box::new(agent) as Box<dyn Agent>)
    });

    // Install the factory into the tool. `set_child_factory`
    // returns `Err` if called twice — we treat that as a binary
    // startup bug (the factory is built exactly once at this
    // site) and surface it as a startup error rather than
    // silently dropping the factory.
    role_switch_tool
        .set_child_factory(child_factory)
        .map_err(|_| {
            "role.switch child factory was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    mission_create_tool
        .set_mission_store(storage.domain(KeyDomain::Missions))
        .map_err(|_| {
            "mission.create store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    mission_list_tool
        .set_mission_store(storage.domain(KeyDomain::Missions))
        .map_err(|_| {
            "mission.list store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    mission_status_tool
        .set_mission_store(storage.domain(KeyDomain::Missions))
        .map_err(|_| {
            "mission.status store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    mission_create_tool
        .set_role_name(active_role_name.clone())
        .map_err(|_| {
            "mission.create role_name was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    schedule_create_tool
        .set_schedule_store(storage.domain(KeyDomain::Schedules))
        .map_err(|_| {
            "schedule.create store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    schedule_list_tool
        .set_schedule_store(storage.domain(KeyDomain::Schedules))
        .map_err(|_| {
            "schedule.list store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    schedule_delete_tool
        .set_schedule_store(storage.domain(KeyDomain::Schedules))
        .map_err(|_| {
            "schedule.delete store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    schedule_update_tool
        .set_schedule_store(storage.domain(KeyDomain::Schedules))
        .map_err(|_| {
            "schedule.update store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    // Chapter Chime — the schedule write tools follow the Reins growth
    // gradient (resolved with the "schedules" domain so a per-domain
    // [autonomy.overrides] entry can pin it independently): below
    // policy_auto agent creations land disabled pending Studio approval.
    let schedule_growth =
        aivyx_config::resolve_posture(autonomy_level.value, &autonomy_overrides, Some("schedule"))
            .growth;
    schedule_create_tool
        .set_growth(schedule_growth)
        .map_err(|_| "schedule.create growth already set".to_string())?;
    schedule_update_tool
        .set_growth(schedule_growth)
        .map_err(|_| "schedule.update growth already set".to_string())?;

    webhook_create_tool
        .set_webhook_store(storage.domain(KeyDomain::Webhooks))
        .map_err(|_| {
            "webhook.create store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    webhook_list_tool
        .set_webhook_store(storage.domain(KeyDomain::Webhooks))
        .map_err(|_| {
            "webhook.list store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    webhook_delete_tool
        .set_webhook_store(storage.domain(KeyDomain::Webhooks))
        .map_err(|_| {
            "webhook.delete store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    file_watch_create_tool
        .set_file_watch_store(storage.domain(KeyDomain::FileWatches))
        .map_err(|_| {
            "file_watch.create store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    file_watch_list_tool
        .set_file_watch_store(storage.domain(KeyDomain::FileWatches))
        .map_err(|_| {
            "file_watch.list store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    file_watch_delete_tool
        .set_file_watch_store(storage.domain(KeyDomain::FileWatches))
        .map_err(|_| {
            "file_watch.delete store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    turn_history_tool
        .set_audit_log(Arc::clone(&audit_log_for_tool))
        .map_err(|_| {
            "turn.history audit log was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    reflection_propose_tool
        .set_audit_log(audit_log_for_tool)
        .map_err(|_| {
            "reflection.propose audit log was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    reflection_propose_tool
        .set_mission_store(storage.domain(KeyDomain::Missions))
        .map_err(|_| {
            "reflection.propose mission store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    reflection_propose_tool
        .set_role_name(active_role_name.clone())
        .map_err(|_| {
            "reflection.propose role_name was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    // Phase 70 — register the proposal chain so agent-supplied
    // persona deltas also land in the Web UI Proposals pane /
    // `aivyx-pa persona proposals` CLI alongside the existing
    // mission-gate flow.
    reflection_propose_tool
        .set_persona_proposal_log(Arc::clone(&persona_proposal_log))
        .map_err(|_| {
            "reflection.propose persona_proposal_log was already set — \
             startup path bug, should be called exactly once"
                .to_string()
        })?;

    reflection_apply_tool
        .set_mission_store(storage.domain(KeyDomain::Missions))
        .map_err(|_| {
            "reflection.apply mission store was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    reflection_apply_tool
        .set_memory(Arc::clone(&memory))
        .map_err(|_| {
            "reflection.apply memory was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    reflection_apply_tool
        .set_role_overrides(shared_role_overrides.clone())
        .map_err(|_| {
            "reflection.apply role_overrides was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    // Phase 59 — apply tool gets the persistent Persona chain (for
    // delta append on approval) and the shared runtime state (for
    // immediate hot-reload of the next turn's effective Persona).
    let _ = reflection_apply_tool.set_persona_proposal_log(Arc::clone(&persona_proposal_log));
    reflection_apply_tool
        .set_persona_log(Arc::clone(&persona_log))
        .map_err(|_| {
            "reflection.apply persona_log was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;
    reflection_apply_tool
        .set_effective_persona(shared_persona.clone())
        .map_err(|_| {
            "reflection.apply effective_persona was already set — startup \
             path bug, should be called exactly once"
                .to_string()
        })?;

    role_update_tool
        .set_overrides(shared_role_overrides.clone())
        .map_err(|_| {
            "role.update overrides was already set — startup path \
             bug, should be called exactly once"
                .to_string()
        })?;

    // ---- Phase 17 Task 3: daemon-run branch ----------------------------
    // If the operator invoked `aivyx-pa daemon run`, launch the daemon
    // server in the foreground. The daemon reuses the same agent,
    // provider, audit, and capability stack as the in-process path.
    if mode == CliMode::DaemonRun {
        let socket_path = default_socket_path()?;

        let daemon_tool_allowlist = tool_allowlist.clone();
        let mut planner_config = LlmPlannerConfig::new(model.clone())
            .with_system_prompt(system_prompt)
            .with_max_tokens(max_reply_tokens)
            .with_tool_allowlist(tool_allowlist)
            .with_context_window(planner_context_window.clone())
            .with_prune_sink(Arc::new(aivyx_channel::prune_sink::MemoryPruneSink::new(
                Arc::clone(&memory),
            )))
            // Phase 120 — daemon path mirror of the in-process
            // factory above.
            .with_tool_name_auto_correct_threshold(config_tool_name_auto_correct_threshold.value);
        // Phase 76 — automatic recall (Q1a). Carried by-Arc
        // through the per-turn `planner_config.clone()` in the
        // factory below, exactly like the prune sink.
        if let Some(rc) = &turn_context {
            planner_config = planner_config.with_context_provider(Arc::clone(rc));
        }
        // Phase 79 — adaptive Persona refiner (daemon path).
        if let Some(pr) = &persona_refiner {
            planner_config = planner_config.with_system_prompt_refiner(Arc::clone(pr));
        }
        // Chapter Thread — conversation-history replay. The seeder
        // reads the same shared windows the daemon turn loop writes
        // on SubmitInput completion, so only interactive-session
        // turns ever see prior history: trigger-fired turns (cron /
        // loop / reflection) run under fresh per-fire sessions that
        // have no window entry, and fall through to fresh-context.
        // `0` disables replay entirely.
        if conversation_history_turns > 0 {
            if let Some(windows) = &conversation_windows {
                planner_config = planner_config.with_conversation_seeder(Arc::new(
                    aivyx_channel::conversation_window::WindowConversationSeeder::new(
                        windows.clone(),
                        conversation_history_turns,
                    ),
                ));
            }
        }
        let planner_provider = Arc::clone(&provider);
        let planner_routed = routed.clone();
        let planner_taint = taint_sink.clone();
        let planner_tools = Arc::clone(&tools);
        let planner_kv_cache_handles = kv_cache_handles.clone();
        let planner_broker_slot_hint_mode = broker_slot_hint_mode;
        let daemon_overrides = shared_role_overrides.clone();
        // Phase 60 Task 3 — per-turn Persona refresh, same shape
        // as the local-CLI session config above.
        let daemon_refresher_profile = profile.clone();
        let daemon_refresher_role_name = active_role_name.clone();
        let daemon_refresher_role_prompt = role_for_envelope.system_prompt.value.clone();
        let daemon_refresher_shared = shared_persona.clone();
        // Phase 122 Task 4 — clone the structured-injection
        // tool catalog into the refresher so every per-turn
        // re-assembly preserves the `## Tools available`
        // block. Empty when strategy is `None` → no-op append.
        let daemon_refresher_catalog = prompt_tool_catalog.clone();
        let prompt_fs_root_pf = prompt_fs_root.clone();
        // Aivyx-Skills Part 3 — same reasoning as the other
        // `daemon_refresher_*` clones: this `move` closure needs its
        // own clone of the rendered `## Default skills` section.
        let daemon_refresher_default_skills_section = default_skills_section.clone();
        let daemon_secret_catalog = secret_catalog.clone();
        let daemon_notes_catalog = notes_catalog.clone();
        let planner_factory = move || {
            let mut cfg = planner_config
                .clone()
                .with_secret_block(daemon_secret_catalog.prompt_block())
                .with_notes_block(daemon_notes_catalog.prompt_block());
            // Per-turn rebuild from current Persona state.
            let snap = daemon_refresher_shared
                .read()
                .expect("persona lock not poisoned at turn build");
            let assembled = aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
                &daemon_refresher_profile,
                Some(&*snap),
                &daemon_refresher_role_name,
                &daemon_refresher_role_prompt,
                None,
                Some(daemon_refresher_default_skills_section.as_str()),
            );
            cfg.system_prompt = Some(aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
                &assembled,
                &daemon_refresher_catalog,
                ollama_prompt_strategy,
                Some(&*prompt_fs_root_pf),
            ));
            drop(snap);
            if let Ok(overrides) = daemon_overrides.read() {
                if !overrides.is_empty() {
                    aivyx_channel::role_overrides::apply_to_planner_config(&overrides, &mut cfg);
                }
            }
            let planner = LlmPlanner::new(
                Arc::clone(&planner_provider),
                Arc::clone(&planner_tools),
                cfg.clone(),
            );
            let planner = match &planner_kv_cache_handles {
                Some((pool, store, build_hash)) => planner.with_kv_cache(
                    Arc::clone(pool),
                    Arc::clone(store),
                    "llama-server".to_string(),
                    cfg.model.clone(),
                    build_hash.clone(),
                ),
                None => planner,
            };
            // GPU-slot broker coordination — mutually exclusive with the
            // `with_kv_cache` call above: `planner_kv_cache_handles` is
            // never `Some` when `provider = "broker"` (see
            // `broker_slot_hint_mode`'s own doc comment above), so at
            // most one of the two ever fires.
            let planner = if planner_broker_slot_hint_mode {
                planner.with_broker_slot_hint()
            } else {
                planner
            };
            // Model routing — tag this conversation's turns (`chat`, sticky
            // per session) when `[routing]` is enabled; otherwise untagged.
            let planner = match &planner_routed {
                Some(routed) => {
                    planner.with_routing(Arc::clone(routed), aivyx_route::TaskKind::Chat)
                }
                None => planner,
            };
            // Model routing Part 3b — sensitive recall taints the session
            // (only when escalation is active; otherwise `None`).
            let planner = match &planner_taint {
                Some(sink) => planner.with_taint(Arc::clone(sink)),
                None => planner,
            };
            Box::new(planner) as Box<dyn aivyx_core::TurnPlanner>
        };
        // Chapter K (K.4.2) — the shared pre-call dollar gate. Built once and
        // attached to the daemon's agent so every interactive / team turn is
        // checked against the operator's `[budget] per_day_usd` cap before any
        // model call. `None` when no day cap is set, so an ungated daemon
        // keeps today's behavior byte-for-byte.
        let daemon_budget_gate: Option<Arc<dyn aivyx_core::BudgetGate>> =
            aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                config_budget.clone(),
                Arc::clone(&persistent_audit_for_query),
                aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                max_reply_tokens,
            );

        // Chapter Throttle (TH.3) — the shared per-tool-call rate gate, attached
        // to the daemon's agent so every interactive / team turn's tool calls are
        // bounded by the operator's `[rate_limit]` caps. `None` when uncapped, so
        // an unconfigured daemon keeps today's behavior byte-for-byte.
        let daemon_rate_gate = rate_gate.clone();

        // Chapter L (L.5) — the daemon's team-mission service: the registry
        // over KeyDomain::TeamMissions (reloaded on startup so paused missions
        // resume across a restart) plus the run deps (provider/model/audit/the
        // full tool set) every specialist sub-turn assembles over. Built here,
        // before `tools` + `audit` are moved into the agent. The default
        // Nonagon is the team for L.5; vertical-pack configs are a later
        // increment.
        // Supervised batching — built only when some area is `supervised`;
        // with none, unattended runs refuse needs-approval calls as before.
        let supervised = supervised_areas(autonomy_level.value, &autonomy_overrides);
        // A19 — `[federation]` needs the queue too: a peer's task waits on
        // approvals parked there. With no supervised area the parker parks
        // no ordinary step (`ParkingChannel` asks `parks()`, which reads only
        // the supervised flags), so that behaviour is unchanged.
        let step_parker = (supervised.any() || federation_start.is_some()).then(|| {
            let mut parker = aivyx_channel::parked_steps::StepParker::new(
                storage.domain(KeyDomain::ParkedSteps),
                supervised,
                autonomy_review_expiry_days,
            )
            .with_audit_log(Arc::clone(&persistent_audit_for_query))
            .with_preview_root(fs_root.clone());
            if let Some(target) = &default_notify_target_name {
                parker = parker.with_notify(Arc::clone(&notify_dispatcher), target.clone());
            }
            Arc::new(parker)
        });
        // A19 — no turn survives a restart, so a step a turn was waiting on
        // can only lapse now.
        if let Some(parker) = &step_parker {
            match parker.lapse_orphaned_waiting().await {
                Ok(0) => {}
                Ok(n) => eprintln!("aivyx-pa: lapsed {n} approval request(s) left waiting by the last run"),
                Err(e) => eprintln!("aivyx-pa: couldn't lapse waiting approval requests: {e}"),
            }
        }
        let team_missions = {
            // Chapter Mission Control — share the same broadcaster the
            // desktop-notification path uses (web_ui_broadcaster, built
            // above), so a step starting/finishing pushes a live update to
            // every connected Mission Control client the same way a
            // desktop notification does. `None` when no Web UI server is
            // configured -- with_broadcaster is simply not called, and
            // mark_running/clear_running stay silent no-ops.
            let mut state = aivyx_channel::team_mission_driver::SharedMissionState::new(
                storage.domain(KeyDomain::TeamMissions),
            );
            if let Some(bc) = web_ui_broadcaster.clone() {
                state = state.with_broadcaster(bc);
            }
            match state.reload().await {
                Ok(n) if n > 0 => {
                    eprintln!("aivyx-pa team: reloaded {n} persisted team mission(s)");
                }
                Ok(_) => {}
                Err(e) => eprintln!("aivyx-pa team: mission reload failed — {e}"),
            }
            let deps = aivyx_channel::team_mission_driver::TeamRunDeps {
                provider: Arc::clone(&provider),
                model: model.clone(),
                max_tokens: max_reply_tokens,
                audit: Arc::clone(&audit),
                base_tools: tools.snapshot(),
                // Chapter Ballast (Opp D) — price + cap loop-delegated team
                // missions. `[budget] per_mission_*` (default None) ⇒ unbounded,
                // so missions run byte-identically unless the operator opts in.
                pricing: Arc::new(aivyx_cost::Pricing::with_overrides(config_pricing.clone())),
                mission_budget: aivyx_cost::MissionBudget::from_config(&config_budget),
                // Chapter Ensemble — per-role endpoint builder (same provider
                // kind). v1 supports Ollama (the local/multi-GPU case where a
                // per-role `base_url` buys true parallelism): build a fresh
                // local-Ollama provider at the role's URL. Per-role endpoints
                // use default Ollama options (not the operator's `[ollama]`
                // tuning) — a documented v1 simplification. Other kinds → None
                // (a per-role `base_url` falls back to the shared provider).
                member_provider_builder: if matches!(provider_kind.value, ProviderKind::Ollama) {
                    Some(std::sync::Arc::new(ollama_member_provider))
                } else {
                    None
                },
                // #17d — let the delegated completion judge ground its verdict
                // on the memory AND recent workspace files the team wrote.
                memory: Some(Arc::clone(&memory)),
                workspace_root: workspace_root.clone(),
                // Chapter Keystone — a team mission is `Done` only if its
                // deliverable actually exists (artifact-grounded verdict).
                verify_missions: true,
                // Chapter Ensemble — the daemon's real authority, so the team
                // lead can grant specialists the concrete scopes their tools
                // need (bare roster scopes can't match the qualified floor).
                lead_scopes: backcompat_floor
                    .iter()
                    .map(|s| s.as_str().to_string())
                    .collect(),
                // Chapter Herald — a mission reaching Done/Rejected/Halted
                // notifies through the same dispatcher schedules use.
                notify_dispatcher: Some(Arc::clone(&notify_dispatcher)),
                default_notify_target: default_notify_target_name.clone(),
                audit_log: Some(Arc::clone(&persistent_audit_for_query)),
                // Chapter Muster — so a schedule-triggered mission's own
                // notify_targets/notify_when (not the operator's global
                // default) drives its Done/Rejected/Halted/AwaitingApproval
                // notify. Same domain the schedule tools/TriggerDispatch
                // already use (see `set_schedule_store` above).
                schedule_store: Some(storage.domain(KeyDomain::Schedules)),
                checkpointer: checkpointer.clone(),
                // Task 6 — reuse the daemon's own shared kvcache pool/store
                // (Task 5), not a second probe: every specialist sub-turn a
                // team mission runs shares the exact same `KvSlotPool` the
                // daemon's main agent uses.
                kv_cache_handles: kv_cache_handles.clone(),
                // GPU-slot broker coordination — reuse the same flag the
                // daemon's own main-agent planner wiring above uses, so
                // every specialist sub-turn a team mission runs also gets
                // `with_broker_slot_hint()` called on its own planner.
                broker_slot_hint_mode,
                injection_scan_enabled,
                limits: agent_limits.clone(),
                injection_scan_exempt: injection_scan_exempt.clone(),
                // Task 4 fix round 1 — same `[access] confirm_destructive`
                // posture as every other agent construction path in this
                // function.
                confirm_integration_writes,
                // Supervised batching — headless missions park
                // needs-approval calls in `supervised` areas.
                step_parker: step_parker.clone(),
            };
            // Chapter Roster (RO.1) — the daemon's startup team is now the
            // operator's `[team] roster_path` (or the conventional `team.toml`
            // beside `aivyx-pa.toml`), falling back to the built-in Nonagon when
            // neither is present. `base_dir` is the loaded `aivyx-pa.toml`'s
            // directory (cwd for the default relative path).
            let team_base_dir = default_toml_path()
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let startup_team = team::resolve_daemon_team_config(
                config_team_config_path.as_deref(),
                &team_base_dir,
            );
            let service = aivyx_channel::team_mission_driver::TeamMissionService::new(
                state,
                deps,
                startup_team,
                // Chapter H — the daemon's gate posture (Interactive for now;
                // H.4/H.5 set headless for operator-absent runs).
                aivyx_core::GatePolicy::default(),
            );
            // L.7 — give the team.run tool the live service so loop / interactive
            // turns can delegate goals to durable team missions.
            let _ = team_run_tool.set_service(service.clone());
            Some(service)
        };

        // The daemon serves the Studio + persistent chat, so it gets the same
        // per-turn `[agent]` knobs as the REPL/voice paths: the wall-clock
        // deadline (`turn_timeout_secs`) and the small-cycle breaker
        // (`cycle_detection`). These were previously applied only in
        // `build_agent_stack` (REPL/voice), so the daemon always ran the 120s
        // default and no cycle breaker — closed here.
        let role_budget_gate = daemon_budget_gate.clone();
        let daemon_agent =
            ConcreteAgent::new(AgentId::new(), capabilities, tools, audit, planner_factory)
                .with_secrets(Some(Arc::clone(&user_secrets)))
                .with_citations(Some(Arc::clone(&citation_log)))
                .with_playbooks(Some(Arc::clone(&playbook_host)))
                // Playbooks (A28) — the operator's conversation's calls,
                // for `aivyx-pa playbook freeze`.
                .with_call_log(Some(Arc::clone(&playbook_call_log)))
                .with_tool_allowlist(daemon_tool_allowlist.clone())
                .with_memory_topic_prefix(memory_topic_prefix)
                .with_budget_gate(daemon_budget_gate)
                .with_rate_gate(daemon_rate_gate)
                .with_checkpointer(checkpointer.clone())
                // Task 4 fix round 1 — same `[access] confirm_destructive`
                // posture as the tool-level gate wired into fs.write/
                // fs.delete/git.commit above; without this the agent-level
                // confirm-destructive gate in `run_tool_call` (D1) never
                // fires for the daemon-run agent (every frontend: Local,
                // Telegram, Web, ... talks to this one agent).
                .with_confirm_integration_writes(confirm_integration_writes);
        // Model routing Part 3b — sensitive tools and channels taint the
        // conversation. The one choke point every frontend's turn crosses.
        let daemon_agent = match &taint_sink {
            Some(sink) => daemon_agent
                .with_taint(
                    Arc::clone(sink),
                    config_routing_sensitive.tool_prefixes.clone(),
                )
                .with_sensitive_channels(config_routing_sensitive.channels.clone()),
            None => daemon_agent,
        };
        // Model routing Part 3b (A16) — arm the daemon agent over the same
        // guard `routing_access.escalation_guard` reads from (see the
        // `escalation_arming` build site above).
        let daemon_agent = match &escalation_arming {
            Some(arming) => daemon_agent.with_escalation_arming(Arc::clone(arming)),
            None => daemon_agent,
        };
        let daemon_agent = aivyx_core::TurnSafety::interactive(
            turn_timeout_secs,
            cycle_detection,
            injection_scan_enabled,
            injection_scan_exempt.clone(),
        )
        .with_confirm_all_areas(confirm_all_areas.clone())
        .apply(daemon_agent);
        let agent: Arc<dyn Agent> = Arc::new(daemon_agent);

        // A20 — the work board. Its role runs take the trigger dispatch's
        // turn lock (`run_daemon` hands the dispatch this one).
        let board = {
            // Each role's resolved envelope (parent chain, floor for an
            // empty level) capped by its trust ceiling, as `role.switch`
            // builds a child.
            let board_roles = aivyx_channel::board_role_scopes(&roles, &backcompat_floor);
            // A22 — a coder workspace can't contain or sit inside pa's own
            // data, config or packs folders.
            let board_protected_paths: Vec<std::path::PathBuf> =
                aivyx_instance::InstancePaths::current()
                    .ok()
                    .map(|p| {
                        [p.data_dir(), p.config_dir(), p.packs_dir()]
                            .into_iter()
                            .flatten()
                            // No `exists()` filter: `validate_path` skips a
                            // folder that doesn't canonicalize, and one made
                            // later is then still protected.
                            .collect()
                    })
                    .unwrap_or_default();
            let board = Arc::new(aivyx_channel::board::BoardService::new(aivyx_channel::board::BoardDeps {
                store: storage.domain(KeyDomain::Board),
                missions: storage.domain(KeyDomain::Missions),
                audit: Arc::clone(&persistent_audit_for_query),
                agent: Arc::clone(&agent),
                turn_lock: Arc::new(tokio::sync::Mutex::new(())),
                parker: step_parker.clone(),
                roles: board_roles,
                run_tool_allowlist: daemon_tool_allowlist,
                team: team_missions.clone(),
                notify: Some(Arc::clone(&notify_dispatcher)),
                notify_target: default_notify_target_name.clone(),
                protected_paths: board_protected_paths,
                home: std::env::var_os("HOME")
                    .filter(|h| !h.is_empty())
                    .map(std::path::PathBuf::from),
                // Found at each coder Start (`AIVYX_CODER`, then `PATH`).
                coder_bin: None,
            }));
            // Set outside the assert: `debug_assert!` doesn't evaluate its
            // argument in a release build.
            let comment_set = board_comment_tool.set_service(Arc::clone(&board)).is_ok();
            let subtask_set = board_subtask_tool.set_service(Arc::clone(&board)).is_ok();
            debug_assert!(comment_set && subtask_set, "board tool service set twice");
            // The restart sweep, before anything can start a task.
            match board.reconcile_at_startup().await {
                Ok(0) => {}
                Ok(n) => eprintln!("aivyx-pa: {n} board task(s) were running when the daemon stopped; back to Todo"),
                Err(e) => eprintln!("aivyx-pa: couldn't check the board's running tasks: {e}"),
            }
            board
        };
        // A21 — the heartbeat: standing agents wake on their cron or after
        // an assignment. After the restart sweep, every `wake_on_assign`
        // agent with To-do tasks gets a wake; the loop itself starts below,
        // on the daemon's shutdown token.
        let board_heartbeat = aivyx_channel::board::heartbeat::BoardHeartbeat::new((*board).clone());
        board_heartbeat.rewake_on_startup().await;

        // Security-audit fix (Task 10 fix round 2, 2026-09-16) — computed
        // once here, from the same loaded config already in scope, and
        // captured (by value — all three are `bool`, `Copy`) into the
        // `move` closure below. `TelegramDaemonChannel`/
        // `DiscordDaemonChannel`/`SlackDaemonChannel` used to hardcode
        // `SemiTrusted` regardless of configuration, which meant every
        // daemon-routed session (the default runtime mode with no
        // flags) got the operator's full `SemiTrusted` ceiling no
        // matter what — completely bypassing the per-sender
        // authorization fix in each platform's own in-process
        // `trust_tier()`. Only borrowed here (`.as_ref()`) so the later
        // `ChannelKind::{Telegram,Discord,Slack}` match arms further
        // down in this function can still `.expect()`-move `telegram`/
        // `discord`/`slack` out of their `Option`s — this code and
        // those arms are mutually exclusive at runtime (this block sits
        // inside the `mode == CliMode::DaemonRun` branch, which returns
        // before that match is ever reached), but the compiler doesn't
        // know that, so a move here would break the other branch.
        let telegram_allowlist_configured =
            telegram.as_ref().is_some_and(|t| t.chat_filter.is_some());
        let discord_allowlist_configured =
            discord.as_ref().is_some_and(|d| d.channel_filter.is_some());
        let slack_allowlist_configured =
            slack.as_ref().is_some_and(|s| s.channel_filter.is_some());

        let channel_factory: ChannelFactory = Arc::new(move |frontend_type| {
            match frontend_type {
                aivyx_channel::daemon_ipc::FrontendType::Telegram => {
                    Arc::new(TelegramDaemonChannel::new(telegram_allowlist_configured))
                }
                aivyx_channel::daemon_ipc::FrontendType::Local => {
                    Arc::new(LocalChannel::new("aivyx-daemon", io::stdout()))
                }
                aivyx_channel::daemon_ipc::FrontendType::Web => {
                    Arc::new(aivyx_channel::web_ui::WebDaemonChannel::new())
                }
                // Phase 111 — Discord daemon-mode channel stub.
                // Mirrors TelegramDaemonChannel; the
                // discord_daemon_frontend.rs module wires the
                // actual two-way bridge.
                aivyx_channel::daemon_ipc::FrontendType::Discord => {
                    Arc::new(aivyx_channel::discord_daemon_frontend::DiscordDaemonChannel::new(
                        discord_allowlist_configured,
                    ))
                }
                aivyx_channel::daemon_ipc::FrontendType::Matrix => Arc::new(
                    aivyx_channel::matrix_daemon_frontend::MatrixDaemonChannel::new(),
                ),
                aivyx_channel::daemon_ipc::FrontendType::Proton => Arc::new(
                    aivyx_channel::proton_daemon_frontend::ProtonDaemonChannel::new(),
                ),
                aivyx_channel::daemon_ipc::FrontendType::Signal => Arc::new(
                    aivyx_channel::signal_daemon_frontend::SignalDaemonChannel::new(),
                ),
                // Phase 111 — Slack daemon-mode channel stub.
                // Mirrors TelegramDaemonChannel and
                // DiscordDaemonChannel; the slack_daemon_frontend.rs
                // module wires the actual two-way bridge.
                aivyx_channel::daemon_ipc::FrontendType::Slack => {
                    Arc::new(aivyx_channel::slack_daemon_frontend::SlackDaemonChannel::new(
                        slack_allowlist_configured,
                    ))
                }
            }
        });

        let shutdown = CancellationToken::new();
        let shutdown_for_signal = shutdown.clone();
        tokio::spawn(async move {
            // systemd stops the service with SIGTERM, which Rust does not
            // handle by default — the process died without dropping the
            // daemon's StateGuard, so every `systemctl stop/restart` left
            // the crash-recovery state file behind and the next boot
            // reported a bogus "detected unclean shutdown" (live rig
            // 2026-07-05). Treat SIGTERM — and SIGHUP, a `daemon run`
            // whose terminal went away — exactly like Ctrl-C: cancel the
            // shutdown token and let the daemon unwind cleanly.
            //
            // Running commands are killed first: the shutdown waits for
            // in-flight turns and a turn waits for its command, so one with
            // a ten-minute timeout held the daemon up that long, and SIGHUP
            // used to leave it running for good (live check 2026-10-21). A
            // second signal exits at once.
            exit_signals::stop_signal().await;
            eprintln!("\naivyx daemon: shutting down.");
            aivyx_core::kill_all_process_groups();
            shutdown_for_signal.cancel();
            exit_signals::stop_signal().await;
            eprintln!("\naivyx daemon: exiting now.");
            exit_signals::exit(130);
        });
        // A21 — the heartbeat loop stops with the daemon (the federation
        // listener's token). `board_heartbeat` stays for IPC's wake-now.
        tokio::spawn(board_heartbeat.clone().run(shutdown.clone()));

        // The "listening on <socket>" line is printed by `run_daemon`
        // once the socket is actually bound — printing it here, before
        // the bind, claimed success for a bind that could still fail
        // (e.g. a socket path longer than the OS allows).

        // Sync TOML [[schedule]] entries into the schedule store.
        let schedule_domain = storage.domain(KeyDomain::Schedules);
        if !config_schedules.is_empty() {
            match aivyx_channel::daemon_scheduler::config_to_records(&config_schedules) {
                Ok(records) => {
                    match aivyx_channel::daemon_scheduler::sync_config_schedules(
                        &schedule_domain,
                        &records,
                    )
                    .await
                    {
                        Ok(n) if n > 0 => {
                            eprintln!("aivyx-pa daemon: synced {n} schedule(s) from config");
                        }
                        Err(e) => {
                            eprintln!("aivyx-pa daemon: failed to sync config schedules: {e}");
                        }
                        _ => {}
                    }
                }
                Err(e) => {
                    eprintln!("aivyx-pa daemon: invalid schedule config: {e}");
                }
            }
        }

        // Sync TOML [[webhook]] entries into the webhook store.
        let webhook_domain = storage.domain(KeyDomain::Webhooks);
        if !config_webhooks.is_empty() {
            let mut synced = 0usize;
            for wh_cfg in &config_webhooks {
                let wh_id = format!("cfg-{}", wh_cfg.name);
                match aivyx_channel::webhook::get_webhook(&webhook_domain, &wh_id).await {
                    Ok(None) => {
                        let mut record = aivyx_channel::webhook::WebhookRecord::new(
                            wh_id,
                            wh_cfg.role.clone(),
                            wh_cfg.prompt.clone(),
                        );
                        record.wrap_mission = wh_cfg.wrap_mission;
                        record.notify_target = wh_cfg.notify_target.clone();
                        record.notify_targets = wh_cfg.notify_targets.clone();
                        record.notify_when = wh_cfg.notify_when;
                        if let Err(e) =
                            aivyx_channel::webhook::create_webhook(&webhook_domain, &record).await
                        {
                            eprintln!(
                                "aivyx-pa daemon: failed to sync webhook {:?}: {e}",
                                wh_cfg.name
                            );
                        } else {
                            synced += 1;
                            // Task 1 (2026-09-16 audit) — shown exactly once,
                            // at creation time, same as webhook.create's
                            // tool output. This webhook now requires
                            // `Authorization: Bearer <secret>` on every
                            // trigger; losing this means deleting and
                            // re-adding the `[[webhook]]` config entry.
                            //
                            // Fix-round-1 (2026-09-16 review) — note for
                            // anyone hardening this further: under a
                            // systemd-under-linger install (a supported
                            // deployment, see the workspace CLAUDE.md),
                            // stderr lands in journald, which retains it
                            // indefinitely by default (subject to the
                            // journal's own retention/rotation policy) —
                            // this is not a true one-time reveal in that
                            // deployment shape. It's still the right call
                            // for now: there's no established
                            // sensitive-one-time-value display path
                            // elsewhere in this codebase to reuse (checked
                            // the master-passphrase/keyring flows in this
                            // file — they never print the passphrase
                            // itself), and building dedicated
                            // secret-reveal infrastructure is out of scope
                            // for this task. If this needs tightening
                            // later, look at restricting journald's
                            // storage for this unit or routing the secret
                            // through a one-time, permission-restricted
                            // file instead of stderr.
                            eprintln!(
                                "aivyx-pa daemon: webhook {:?} secret (save this, shown once): {}",
                                wh_cfg.name, record.secret
                            );
                            eprintln!(
                                "aivyx-pa daemon: include it as: Authorization: Bearer {}",
                                record.secret
                            );
                        }
                    }
                    Ok(Some(_)) => {} // already exists in storage
                    Err(e) => {
                        eprintln!("aivyx-pa daemon: webhook sync lookup failed: {e}");
                    }
                }
            }
            if synced > 0 {
                eprintln!("aivyx-pa daemon: synced {synced} webhook(s) from config");
            }
        }

        // Sync TOML [[file_watch]] entries into the file-watch store.
        let file_watch_domain = storage.domain(KeyDomain::FileWatches);
        if !config_file_watches.is_empty() {
            let records = aivyx_channel::file_watcher::config_to_records(&config_file_watches);
            match aivyx_channel::file_watcher::sync_config_file_watches(
                &file_watch_domain,
                &records,
            )
            .await
            {
                Ok(n) if n > 0 => {
                    eprintln!("aivyx-pa daemon: synced {n} file watch(es) from config");
                }
                Err(e) => {
                    eprintln!("aivyx-pa daemon: file-watch config sync failed: {e}");
                }
                _ => {}
            }
        }

        // Phase 113 Task 3 — Construct the Skill Auto-Proposer
        // context from the loaded TOML config. `None` when the
        // operator hasn't configured any auto-proposer section,
        // in which case the daemon wires
        // `DaemonConfig::skill_auto_proposer = None` and the
        // Phase 112 substrate is bypassed. With a section
        // present, the auto-proposer reuses the same LLM
        // provider the planner uses for tool calls — keeping
        // the configured-provider invariant the operator
        // declared in their `[provider]` config.
        //
        // Phase 114 — prefer the new `[persona.auto_propose]`
        // section if the operator configured it; fall back to
        // the Phase 113 `[skills.auto_propose]` alias
        // otherwise. Both convert to the same runtime
        // `SkillAutoProposeConfig`; the Phase 114 path
        // populates `per_category` and the alias path leaves
        // it `None` (Phase 113 single-config posture).
        let runtime_cfg: Option<aivyx_channel::skill_auto_proposer::SkillAutoProposeConfig> =
            match (config_persona_auto_propose, config_skill_auto_propose) {
                (Some(p), _) => Some(p.into()),
                (None, Some(s)) => Some(s.into()),
                (None, None) => None,
            }
            .map(
                |mut cfg: aivyx_channel::skill_auto_proposer::SkillAutoProposeConfig| {
                    // Vitrine §6 — an unset judge_model follows the
                    // planner's configured model on the same provider
                    // (the configured-provider invariant). The old
                    // hardcoded "claude-haiku-4-5" default 404'd after
                    // every tool-heavy turn on an Ollama-only install.
                    //
                    // Model routing Part 3a — that defaulted judge is
                    // tagged `Judge` when routing is on so the router
                    // picks its model; an explicit `judge_model` stays
                    // an untagged pin.
                    let judge_model_was_empty = cfg.judge_model.is_empty();
                    if judge_model_was_empty {
                        cfg.judge_model = model.clone();
                    }
                    cfg.judge_route_task = aivyx_channel::skill_auto_proposer::judge_route_task(
                        routed.is_some(),
                        judge_model_was_empty,
                    );
                    cfg
                },
            );
        let skill_auto_proposer_ctx = runtime_cfg.map(|cfg| {
            Arc::new(
                aivyx_channel::skill_auto_proposer::SkillAutoProposerContext {
                    config: cfg,
                    llm_provider: Arc::clone(&provider),
                },
            )
        });

        // A19 — the listener, only when `[federation] listen` is set. Built
        // here, after the unlock: a locked daemon never reaches this code.
        let federation_serve = match (&federation_start, &step_parker) {
            (Some(fed), Some(parker)) => fed.listen.map(|listen| {
                let assisted_as_manual = federation_assisted_as_manual
                    && fed.peers.iter().any(|p| p.policy.peer_ceiling == aivyx_config::AutonomyLevel::Assisted);
                if assisted_as_manual {
                    eprintln!(
                        "aivyx-pa federation: this instance doesn't ask before deletes and \
                         overwrites in every area (an `unleashed` level or override, or \
                         `[access] confirm_destructive = false`), so peers with \
                         `ceiling = \"assisted\"` run as `manual`: every action asks"
                    );
                }
                aivyx_channel::federation_server::FederationServe {
                    listen,
                    identity: Arc::clone(&fed.identity),
                    key: Arc::clone(&fed.key),
                    peers: Arc::clone(&fed.peers),
                    agent: Arc::clone(&agent),
                    parker: Arc::clone(parker),
                    persona: shared_persona.clone(),
                    audit: Arc::clone(&persistent_audit_for_query),
                    assisted_as_manual: federation_assisted_as_manual,
                }
            }),
            _ => None,
        };

        let result = run_daemon(DaemonConfig {
            socket_path,
            agent,
            channel_factory,
            shutdown,
            tool_descriptors,
            // Phase 113 Task 3 — wired from the loaded TOML
            // `[skills.auto_propose]` section. `None` when the
            // section is absent (operator hasn't opted in).
            skill_auto_proposer: skill_auto_proposer_ctx,
            // Phase 116 — tool/skill relevance ledger handle.
            // Constructed when the operator has
            // `[tool_relevance] enabled = true` in their TOML.
            // None when absent / disabled.
            tool_relevance_ledger: config_tool_relevance
                .as_ref()
                .filter(|c| c.enabled)
                .map(|_| {
                    Arc::new(
                        aivyx_channel::tool_relevance_ledger::PersistentToolRelevanceLedger::new(
                            storage.domain(KeyDomain::ToolRelevanceLedger),
                        ),
                    )
                }),
            // Chapter Whetstone (WH.3b) — the per-skill effectiveness
            // ledger. Built iff `[skill_refinement]` is present, so the
            // default config stays byte-identical (no fold, no domain
            // writes). The WH.3c reflection pass reads it.
            skill_effectiveness_ledger: config_skill_refinement.as_ref().map(|_| {
                Arc::new(
                    aivyx_channel::skill_effectiveness::SkillEffectivenessLedger::new(
                        storage.domain(KeyDomain::SkillHelpfulnessLedger),
                    ),
                )
            }),
            // Chapter Whetstone (WH.3c) — config + drafter for the
            // reflection-cadence refinement pass.
            skill_refinement_config: config_skill_refinement.clone(),
            skill_refinement_drafter: skill_refinement_drafter.clone(),
            // Chapter Praxis (PX.2) — config + drafter for the
            // knowledge-derived authoring pass.
            skill_authoring_config: config_skill_authoring.clone(),
            skill_authoring_drafter: skill_authoring_drafter.clone(),
            // Phase 173 — autonomous loop: the always-built
            // backlog, the shared run state (Some iff armed), and
            // the [loop] config.
            loop_backlog: Some(Arc::clone(&loop_backlog)),
            loop_state: loop_state.clone(),
            loop_config: config_loop.clone(),
            // Phase 186 — the reminder store this same function already
            // built above (used to wire the `remind.*` tools + spawn the
            // reminder driver) is also the `GetReminders` query's source.
            reminder_store: Some(Arc::clone(&reminder_store)),
            // Command Center — the operator's last-activity clock persists
            // in the same encrypted store the other daemon-wide domains use.
            activity_store: Some(storage.domain(KeyDomain::ChannelState)),
            routing_guard: routing_guard.clone(),
            // Routing visibility B1 — `ModelRouted` after each routed turn,
            // and the `GetRoutingStatus` / `SetRoutingPin` queries.
            routed: routed.clone(),
            // Part 3b (A16) — the loop's `on_failure` arming (see the
            // `escalation_arming` build site above).
            escalation_arming: escalation_arming.clone(),
            loop_escalate_on_failure,
            // A18 — `GetLockState`'s card list, `EnrollCard`, `Lock`.
            card_unlock,
            // Chapter L (L.5) — the team-mission service built above.
            team_missions,
            // Supervised batching — `Some` only when some area is supervised.
            step_parker: step_parker.clone(),
            // A20 — the work board built above.
            board: Some(board),
            board_heartbeat: Some(board_heartbeat.clone()),
            user_secrets: Some(Arc::clone(&user_secrets)),
            secret_catalog: secret_catalog.clone(),
            field_notes_store: Some(Arc::clone(&field_notes_store)),
            notes_catalog: notes_catalog.clone(),
            // Playbooks (A28) — the `Playbook*` queries and playbook schedules.
            playbooks: Some(Arc::clone(&playbook_library)),
            // ... and `PlaybookFreeze`, over the calls the daemon agent records.
            playbook_calls: Some(Arc::clone(&playbook_call_log)),
            // Chapter H — the daemon's default gate posture. Interactive for
            // now; the `--headless` flag + operator-absent drivers (H.4/H.5)
            // set RejectAndAbort per run.
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: Some(confine_options.clone()),
            // Chapter O.5 — proactive journaling cadence: armed only when the
            // workspace AND journaling are both enabled.
            workspace_journaling_interval: if workspace_enabled.value
                && workspace_journaling_enabled.value
            {
                Some(std::time::Duration::from_secs(
                    workspace_journaling_interval_secs.value,
                ))
            } else {
                None
            },
            // K.4.2 — the override-aware rate table the autonomous loop's
            // dollar cap prices with. Built once from the built-in defaults
            // plus any `[pricing.<model>]` overrides the operator declared.
            pricing: aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
            // Chapter U — the config file the daemon loaded from, so the
            // Settings IPC handlers can re-read + rewrite `[access]`/`[budget]`
            // sections via the shared `aivyx_config::config_write` helper. Only
            // threaded when the file actually exists: an env-only launch leaves
            // it `None`, and the write handlers refuse rather than fabricate one.
            config_toml_path: {
                let p = default_toml_path();
                p.exists().then_some(p)
            },
            // Piece C follow-up — see `DaemonConfig::role_override`'s own doc
            // comment. Threaded in from `run()`'s own `load_opts.role_override`
            // (the same value the primary config load resolved its active
            // role from), since `run_async` is a separate function from `run()`
            // and doesn't otherwise have that value in scope.
            role_override: role_override.clone(),
            // Chapter Roster (RO.2) — the resolved team-config write target for
            // the `SetTeamRoster` handler: the operator's `[team] roster_path`
            // (relative → joined to the `aivyx-pa.toml` dir) or the conventional
            // `team.toml` beside it. Gated on the config file existing — an
            // env-only launch leaves it `None` and the handler refuses, exactly
            // like the other Settings writes.
            team_config_write_path: {
                let toml = default_toml_path();
                toml.exists().then(|| {
                    let base = toml
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(std::path::Path::to_path_buf)
                        .unwrap_or_else(|| PathBuf::from("."));
                    team::team_write_target(config_team_config_path.as_deref(), &base)
                })
            },
            // Chapter X — the same provider + model the agent's turns use,
            // for the Studio's `DraftPersonaSeed` one-shot LLM draft.
            seed_draft_llm: Some(aivyx_channel::daemon_server::SeedDraftLlm {
                provider: Arc::clone(&provider),
                model: model.clone(),
            }),
            // Chapter Z — the canonical roots the read-only Documents browser
            // may reach: the access-scoped fs_root + the agent's workspace.
            // Canonicalize once here (both dirs already exist by now);
            // canonicalization failure ⇒ that root is reported unavailable.
            document_roots: aivyx_channel::daemon_server::DocumentRoots {
                fs_root: std::fs::canonicalize(&fs_root).ok(),
                workspace_root: workspace_root
                    .as_ref()
                    .and_then(|w| std::fs::canonicalize(w).ok()),
            },
            mission_store: Some(storage.domain(KeyDomain::Missions)),
            // Phase 63 Task 3 — pass the same NotifyDispatcher
            // the NotifySendTool got (Task 8 / Phase 62) so the
            // trigger dispatch path can auto-notify on
            // trigger-fired turns.
            notify_dispatcher: Some(Arc::clone(&notify_dispatcher)),
            // Chapter Herald — the resolved default target (operator's
            // own default, or the synthesized "studio" one).
            default_notify_target: default_notify_target_name.clone(),
            notify_targets: config_notify_targets.clone(),
            schedule_store: Some(schedule_domain),
            webhook_store: Some(webhook_domain),
            // A19 — `Some` when `[federation] listen` is set.
            federation: federation_serve,
            file_watch_store: Some(file_watch_domain),
            role_agents: Some(aivyx_channel::trigger::RoleAgents::new(
                active_role_name.clone(),
                roles.keys().cloned(),
                Arc::new(move |role: &str| {
                    // A run of its own, unlike a role.switch child: the
                    // budget applies to it directly.
                    role_agent(role).map(|agent| {
                        Arc::new(agent.with_budget_gate(role_budget_gate.clone())) as Arc<dyn Agent>
                    })
                }),
            )),
            webhook_port: config_webhook_port,
            web_ui_port: studio_port,
            web_ui_host: config_web_ui_host,
            web_ui_allowed_origins: config_web_ui_allowed_origins,
            web_ui_auth_token: studio_token,
            comfyui_base_url: comfyui_base_url.clone(),
            memory: Some(Arc::clone(&memory)),
            memory_ttl_secs: memory_ttl_secs.map(|s| s.value),
            audit_log: Some(Arc::clone(&persistent_audit_for_query)),
            // Phase 60 — persona log + shared state for inspection
            // queries (Query::ListPersonaDeltas /
            // Query::GetEffectivePersona) and the revert flow
            // (FrontendMessage::RevertPersonaDelta). Both were
            // opened at the daemon startup path (Phase 59 Task 2 +
            // Task 5).
            persona_log: Some(Arc::clone(&persona_log)),
            shared_persona: shared_persona.clone(),
            // Phase 58 — operator-declared Profile snapshot for the
            // `Query::GetProfile` IPC handler. `profile` was bound
            // at the AivyxConfig destructure (Phase 57 Task 2); a
            // clone here lives alongside `profile_for_factory` the
            // role-switch path captured.
            profile: Arc::new(profile.clone()),
            // Phase 69 — same Arc<WebUiBroadcaster> the notify
            // dispatcher above received. Threading the single
            // instance into both sides is what gives Web UI
            // desktop notify its fan-out: the dispatcher pushes
            // and the WS handler subscribes one receiver per
            // browser connection.
            web_ui_broadcaster: web_ui_broadcaster.clone(),
            // Phase 70 — proposal chain opened at startup (see
            // `persona_proposal_log` binding above). Threaded
            // into `DaemonConfig` so the IPC query / resolve
            // handlers in `handle_query` and the resolve arm
            // can read the chain and append status transitions.
            persona_proposal_log: Some(Arc::clone(&persona_proposal_log)),
            // Phase 71 — validated reflection schedules from the
            // config loader. The daemon spawns
            // run_reflection_scheduler when this is non-empty AND
            // an audit log is configured.
            reflection_schedules: config_reflection_schedules.clone(),
            // Phase 73 — per-target retry + rate-limit policies
            // built from the loaded `[[notify_target]]` blocks.
            // Empty map when no targets exist; the dispatcher's
            // retry loop defaults to zero retries either way.
            target_policies: aivyx_channel::trigger::TargetPolicy::map_from_targets(
                &config_notify_targets,
            ),
            // Phase 74 — per-topic-glob retention rules. Threaded
            // into the daemon's memory-GC timer (the hourly pass
            // respects first-match retention before falling back
            // to the global memory_ttl_secs).
            memory_retention: config_memory_retention,
            // Phase 75 — shared embedding provider. `Some` iff
            // `[embedding]` is configured; drives the daemon's
            // hourly lazy-backfill pass.
            embedding_provider: embedding_provider.clone(),
            // Phase 77 — the shared recall-feedback log. `Some`
            // iff auto-recall is configured; the reflection
            // scheduler reads/clamps it on cadence.
            recall_log: recall_log.clone(),
            // Phase 82 — durable helpfulness ledger; the
            // recall-feedback pass folds each window into it.
            helpfulness_ledger: helpfulness_ledger.clone(),
            // Phase 83 — durable cross-session co-occurrence
            // ledger; folded by the same pass.
            cooccurrence_ledger: cooccurrence_ledger.clone(),
            wiki_sweep,
            wiki_store: Some(Arc::clone(&wiki_store)),
            graph_sweep,
            graph_store: Some(Arc::clone(&graph_store)),
            conflict_dismissals: Some(Arc::clone(&conflict_dismissals)),
            // Phase 172 — durable correction ledger; folded by
            // the same recall-feedback pass.
            correction_ledger: correction_ledger.clone(),
            // Phase 79 (Q4a) — same handle the adaptive refiner
            // writes; the GetLearningInsights handler reads it.
            persona_selection_stat: persona_selection_stat.clone(),
            // Phase 84 — shared last-turn cluster-recall stat
            // (same handle the recall provider writes).
            recall_cluster_stat: recall_cluster_stat.clone(),
            // Phase 80 — proactive surfacing config + dedup log.
            proactive_config: config_proactive.clone(),
            proactive_log: proactive_log.clone(),
            proactive_stat: proactive_stat.clone(),
            // Phase 81 — persona-lifecycle config + last-cycle
            // stat. The persona/proposal chains + embedding
            // are already on DaemonConfig; the pass picks them
            // up there.
            persona_lifecycle_config: config_persona_lifecycle.clone(),
            persona_lifecycle_stat: persona_lifecycle_stat.clone(),
            // Phase 86 — shared per-session windows. The daemon
            // turn loop writes `(user, assistant)` pairs into
            // this on every `TurnOutcome::Completed`; both
            // relevance providers read via the same handle.
            // `None` → embedding off → no window path.
            conversation_windows: conversation_windows.clone(),
            // Phase 87 — pattern-driven Persona consolidation
            // config + Phase 78 surface stat + LLM phraser.
            // All three are `Some` iff the section is enabled
            // (the daemon arms the pass only when every piece
            // is present).
            persona_consolidation_config: config_persona_consolidation.clone(),
            persona_consolidation_stat: persona_consolidation_stat.clone(),
            persona_consolidation_phraser: persona_consolidation_phraser.clone(),
            // Phase 172 — correction-driven Persona consolidation
            // config + Phase 78 surface stat + LLM topic phraser.
            // All three are `Some` iff the section is enabled.
            correction_consolidation_config: config_correction_consolidation.clone(),
            correction_consolidation_stat: correction_consolidation_stat.clone(),
            correction_consolidation_phraser: correction_consolidation_phraser.clone(),
            // Phase 91 — `[recall_judgment]` config + stat +
            // LLM judge. All three are `Some` iff the
            // section is enabled.
            recall_judgment_config: _config_recall_judgment.clone(),
            recall_judgment_stat: recall_judgment_stat.clone(),
            recall_judge: recall_judge.clone(),
            // Phase 178 — correction judgment config + judge +
            // stat (Some iff `[correction_judgment].enabled`).
            correction_judgment_config: config_correction_judgment.clone(),
            correction_judge: correction_judge.clone(),
            correction_judgment_stat: correction_judgment_stat.clone(),
            // Phase 179 — `[correction_signal]` config.
            correction_signal_config: config_correction_signal.clone(),
            // Phase 93 — `[recall_feedback]` config threaded
            // into the daemon. Drives `correlate_detailed` in
            // both the reflection-cron recall-feedback pass
            // AND the `GetLearningInsights` IPC surface so
            // the operator's insights view reflects the same
            // signal source the actuator uses.
            recall_feedback_config: config_recall_feedback.clone(),
        })
        .await;

        for bridge in &mcp_bridges {
            let _ = bridge.shutdown().await;
        }
        // Phase 49 — tool processes get a polite ToolShutdown; the
        // kill_on_drop safety net SIGKILLs anything that doesn't
        // exit cleanly when the Vec drops.
        for bridge in &tool_bridges {
            let _ = bridge.shutdown().await;
        }
        drop(tool_bridges);
        return result.map_err(|e| e.to_string());
    }

    // ---- Channel branch ----------------------------------------------
    // Phase 8 Task 4 — fork here on `channel_kind`. Everything upstream
    // of this point is shared: same provider, same audit, same memory
    // substrate, same fs sandbox, same capability set. The branches
    // diverge only on (a) which `ChannelContext` drives the turn loop,
    // (b) which REPL-style function runs, and (c) the shape of the
    // ctrl-C signal handler.
    //
    // Trust-tier narrowing is **not** duplicated here: the broad
    // `capabilities` set above is passed to both branches, and the
    // Phase 4 turn loop intersects it with the channel's
    // `trust_tier().default_ceiling()` on every turn. LocalChannel
    // reports `Trusted` and the intersection is a no-op; TelegramChannel
    // reports `SemiTrusted` and `shell.exec` would be stripped.
    match channel_kind {
        ChannelKind::Local => {
            // Phase 18 Task 3: try daemon-backed REPL first, fall back
            // to in-process if the daemon path fails.
            // Phase 20 Task 4: `--no-daemon` skips daemon dispatch entirely.
            // First-run coherence A1: an interactive REPL already decided
            // in `run()` (before the store was opened); when it lands here
            // it runs in-process, with `repl_in_process_notice` saying why.
            if let Some(notice) = repl_in_process_notice {
                eprintln!("{notice}");
            } else if !no_daemon && let Ok(sp) = default_socket_path() {
                let session = DaemonSession::connect(
                    &sp,
                    Some(active_role_name.clone()),
                    Some(aivyx_channel::daemon_ipc::FrontendType::Local),
                )
                .await;

                if let Ok(session) = session {
                    let banner = format!(
                        "aivyx-pa {} (daemon) — type a message, /help for commands, ctrl-C to cancel, \
                         ctrl-D to exit.\n\
                         daemon: {}\n\
                         fs sandbox: {}\n\
                         memory: live (recall persists across restarts)\n\
                         audit: persistent ({} events verified from disk)\n\
                         active role: {}",
                        env!("CARGO_PKG_VERSION"),
                        sp.display(),
                        canonical_root.display(),
                        verified_event_count,
                        active_role_name,
                    );
                    match repl_daemon::run_connected(session, &sp, &active_role_name, PROMPT, banner)
                        .await
                    {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            eprintln!(
                                "aivyx-pa: daemon session failed ({e}), \
                                 falling back to in-process."
                            );
                        }
                    }
                } else {
                    eprintln!(
                        "aivyx-pa: no daemon at {}, using in-process mode.",
                        sp.display(),
                    );
                }
            } else {
                eprintln!("aivyx-pa: no socket path available, using in-process mode.");
            }
            // First-run coherence A1 (F14) — escalation needs the daemon.
            if let Some(warning) = &in_process_shared_warning {
                eprintln!("{warning}");
            }

            // In-process fallback (original Phase 3 path).
            let channel = LocalChannel::new("aivyx-cli", io::stdout());
            // A person at the terminal doesn't need `[turn completed]`;
            // piped runs keep it (scripts find a turn's end by it).
            let channel = if io::stdin().is_terminal() && io::stdout().is_terminal() {
                channel.without_completion_marker()
            } else {
                channel
            };
            // Chat approvals — on a terminal, a paused tool call asks here
            // (read from /dev/tty: the chat loop owns stdin). Piped input
            // can't be asked, so it keeps "reply to approve".
            let channel = if io::stdin().is_terminal() {
                channel.with_approver(Arc::new(|r: &aivyx_core::ApprovalRequest| {
                    match aivyx_channel::approval_prompt::ask_for(&r.summary, &r.reason, &r.input) {
                        Some(true) => aivyx_core::Approval::Approved,
                        Some(false) => aivyx_core::Approval::Denied,
                        None => aivyx_core::Approval::Unavailable,
                    }
                }))
            } else {
                channel
            };
            let token_slot = channel.token_slot();

            tokio::spawn(async move {
                loop {
                    if tokio::signal::ctrl_c().await.is_err() {
                        exit_signals::exit(130);
                    }
                    let current = token_slot.lock().expect("token slot poisoned").clone();
                    if current.is_cancelled() {
                        eprintln!("\naivyx: interrupted, exiting.");
                        exit_signals::exit(130);
                    }
                    eprintln!("\naivyx: cancelling in-flight turn (ctrl-C again to exit).");
                    current.cancel();
                }
            });

            // Phase 60 Task 3 — assemble a per-turn refresher
            // closure that re-runs assemble_session_prompt with the
            // current shared_persona state. Approved Persona deltas
            // applied via reflection.apply take effect on the next
            // turn through this path.
            let refresher_profile = profile.clone();
            let refresher_role_name = active_role_name.clone();
            let refresher_role_prompt = role_for_envelope.system_prompt.value.clone();
            let refresher_shared = shared_persona.clone();
            // Phase 122 Task 4 — clone the catalog into the
            // refresher; preserves the `## Tools available`
            // block on every per-turn re-assembly.
            let refresher_catalog = prompt_tool_catalog.clone();
            let prompt_fs_root_r1 = prompt_fs_root.clone();
            // Aivyx-Skills Part 3 — same reasoning as the other
            // `refresher_*` clones: this `move` closure needs its own
            // clone of the rendered `## Default skills` section.
            let refresher_default_skills_section = default_skills_section.clone();
            let prompt_refresher: Arc<dyn Fn() -> String + Send + Sync> = Arc::new(move || {
                let snap = refresher_shared
                    .read()
                    .expect("persona lock not poisoned at turn build");
                let assembled =
                    aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
                        &refresher_profile,
                        Some(&*snap),
                        &refresher_role_name,
                        &refresher_role_prompt,
                        None,
                        Some(refresher_default_skills_section.as_str()),
                    );
                aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
                    &assembled,
                    &refresher_catalog,
                    ollama_prompt_strategy,
                    Some(&*prompt_fs_root_r1),
                )
            });

            let session_config = SessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                prompt: PROMPT.to_string(),
                banner: Some(format!(
                    "aivyx-pa {} — type a message, /help for commands, ctrl-C to cancel, ctrl-D to exit.\n\
                     fs sandbox: {}\n\
                     memory: live (recall persists across restarts)\n\
                     audit: persistent ({} events verified from disk)\n\
                     active role: {}",
                    env!("CARGO_PKG_VERSION"),
                    canonical_root.display(),
                    verified_event_count,
                    active_role_name,
                )),
                tool_allowlist,
                memory_topic_prefix,
                role_overrides: Some(shared_role_overrides),
                prompt_refresher: Some(prompt_refresher),
                context_window_tokens: Some(planner_context_window.clone()),
                prune_sink: Some(Arc::new(aivyx_channel::prune_sink::MemoryPruneSink::new(
                    Arc::clone(&memory),
                ))),
                // Phase 76 — automatic recall (Q1a). `None` when
                // `[embedding]` is unconfigured → no auto-recall.
                context_provider: turn_context.clone(),
                // Phase 79 — adaptive Persona; Phase 117 —
                // tool/skill relevance section. Both ride on
                // the same refiner slot through the combined
                // `system_prompt_refiner` constructed above.
                system_prompt_refiner: system_prompt_refiner.clone(),
                // Chapter Bridle (BR.4) — operator override for the
                // Per-turn safety knobs from `[agent]` (deadline + cycle
                // breaker + injection-scan posture), applied uniformly in
                // `build_agent_stack`.
                turn_safety: aivyx_core::TurnSafety::interactive(
                    turn_timeout_secs,
                    cycle_detection,
                    injection_scan_enabled,
                    injection_scan_exempt.clone(),
                )
                .with_confirm_all_areas(confirm_all_areas.clone()),
                // Task 4 fix round 1 — same `[access] confirm_destructive`
                // posture as the tool-level fs.write/fs.delete/git.commit
                // gate wired above from this same `confirm_destructive`
                // local.
                confirm_integration_writes,
                conversation_history_turns,
                // Chapter K / Throttle — the same [budget] day cap and [rate_limit]
                // caps the daemon and voice apply; in-process chat used to skip them.
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };

            let stdin = io::stdin();
            let reader = stdin.lock();
            run_session(
                provider,
                audit,
                checkpointer.clone(),
                routed.clone(),
                session_config,
                channel,
                reader,
            )
            .await
            .map(|_report| ())
        }

        ChannelKind::Telegram => {
            let tg = telegram.expect("telegram config validated for ChannelKind::Telegram");
            let token_secret = tg
                .token
                .expect("telegram.token validated non-None before run_async")
                .value;
            let chat_filter: Option<i64> = tg.chat_filter.map(|c| c.value);
            let team_run_channel = tg.team_run_channel;
            let team_trigger_rate_limit = tg.team_trigger_rate_limit;
            let team_command_allowed_senders = tg.team_command_allowed_senders.clone();

            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down telegram bot after current poll completes.");
                shutdown_for_signal.cancel();
            });

            let chat_scope_label: String = match chat_filter {
                Some(chat_id) => format!("chat_id: {chat_id} (single-chat mode)"),
                None => "chat_id: <any> (multi-chat mode)".to_string(),
            };

            use secrecy::ExposeSecret;
            let token_str = token_secret.expose_secret();

            // Phase 19 Task 3: daemon-first, in-process fallback —
            // same pattern as the Local branch.
            // Phase 20 Task 4: `--no-daemon` skips daemon dispatch entirely.
            if !no_daemon && let Ok(sp) = default_socket_path() {
                let transport = Arc::new(ReqwestTransport::new(token_str));

                eprintln!(
                    "aivyx-pa {} (daemon) — telegram bot live\n\
                     {}\n\
                     daemon: {}\n\
                     fs sandbox: {}\n\
                     memory: live (recall persists across restarts)\n\
                     audit: persistent ({} events verified from disk)",
                    env!("CARGO_PKG_VERSION"),
                    chat_scope_label,
                    sp.display(),
                    canonical_root.display(),
                    verified_event_count,
                );

                match run_telegram_daemon_multi_session(
                    transport,
                    chat_filter,
                    sp.clone(),
                    Some(active_role_name.clone()),
                    shutdown.clone(),
                    team_run_channel,
                    team_trigger_rate_limit,
                    team_command_allowed_senders,
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        eprintln!(
                            "aivyx-pa: daemon telegram session failed ({e}), \
                             falling back to in-process."
                        );
                    }
                }
            } else {
                eprintln!("aivyx-pa: no socket path available, using in-process mode.");
            }

            // In-process fallback (original Phase 8 path).
            eprintln!(
                "aivyx-pa {} — telegram bot live (in-process)\n\
                 {}\n\
                 fs sandbox: {}\n\
                 memory: live (recall persists across restarts)\n\
                 audit: persistent ({} events verified from disk)",
                env!("CARGO_PKG_VERSION"),
                chat_scope_label,
                canonical_root.display(),
                verified_event_count,
            );

            let telegram_config = TelegramSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                // Task 4 security-audit fix round 3 — same [access]
                // confirm_destructive posture as every other agent
                // construction path in this function.
                confirm_integration_writes,
                // Chapter K / Throttle — the same [budget] day cap and [rate_limit]
                // caps the daemon and voice apply; in-process chat used to skip them.
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            run_telegram_multi_session(
                "aivyx-telegram",
                token_str,
                chat_filter,
                telegram_config,
                provider,
                audit,
                checkpointer.clone(),
                shutdown,
            )
            .await
            .map(|_report| ())
        }

        // Phase 107 Task 5 — Discord adapter dispatch. Mirrors
        // the Telegram arm above but skips the chat_filter +
        // long-poll-cursor machinery: Discord's Gateway is a
        // continuous event stream and the inner multiplexer
        // routes per `channel_id` straight from
        // `MessageCreate` events.
        ChannelKind::Discord => {
            let dc = discord.expect("discord config validated for ChannelKind::Discord");
            let token_secret = dc
                .token
                .expect("discord.token validated non-None before run_async")
                .value;
            let team_run_channel = dc.team_run_channel;
            let team_trigger_rate_limit = dc.team_trigger_rate_limit;
            let team_command_allowed_senders = dc.team_command_allowed_senders.clone();
            // Security-audit fix (Task 10, 2026-09-16) — see
            // `DiscordConfig::channel_filter`.
            let channel_filter: Option<u64> = dc.channel_filter.map(|c| c.value);

            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down discord bot after current event drains.");
                shutdown_for_signal.cancel();
            });

            use secrecy::ExposeSecret;
            let token_str = token_secret.expose_secret();

            // Phase 111 — daemon-first, in-process fallback —
            // same pattern as Telegram's Phase 19 wiring. The
            // Phase 107 Task 5 carve-out is now closed; the
            // daemon-mode path goes through
            // run_discord_daemon_multi_session.
            if !no_daemon && let Ok(sp) = default_socket_path() {
                let transport = std::sync::Arc::new(
                    aivyx_discord::transport::TwilightTransport::new(token_str),
                );

                eprintln!(
                    "aivyx-pa {} (daemon) — discord bot live\n\
                     daemon: {}\n\
                     fs sandbox: {}\n\
                     memory: live (recall persists across restarts)\n\
                     audit: persistent ({} events verified from disk)",
                    env!("CARGO_PKG_VERSION"),
                    sp.display(),
                    canonical_root.display(),
                    verified_event_count,
                );

                match aivyx_channel::discord_daemon_frontend::run_discord_daemon_multi_session(
                    transport,
                    // Security-audit fix (Task 10 fix round 2, 2026-09-16) —
                    // the daemon-routed path had no routing-level filter of
                    // any kind before this; without it, every Discord
                    // channel the bot could see reached a session
                    // regardless of `[discord] channel_id`.
                    channel_filter,
                    sp.clone(),
                    Some(active_role_name.clone()),
                    shutdown.clone(),
                    team_run_channel,
                    team_trigger_rate_limit,
                    team_command_allowed_senders,
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        eprintln!(
                            "aivyx-pa: daemon discord session failed ({e}), \
                             falling back to in-process."
                        );
                    }
                }
            } else {
                eprintln!("aivyx-pa: no socket path available, using in-process mode.");
            }

            // In-process fallback (Phase 107 path).
            eprintln!(
                "aivyx-pa {} — discord bot live (in-process)\n\
                 fs sandbox: {}\n\
                 memory: live (recall persists across restarts)\n\
                 audit: persistent ({} events verified from disk)",
                env!("CARGO_PKG_VERSION"),
                canonical_root.display(),
                verified_event_count,
            );

            let discord_config = aivyx_discord::DiscordSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                // Task 4 security-audit fix round 3 — same [access]
                // confirm_destructive posture as every other agent
                // construction path in this function.
                confirm_integration_writes,
                // Chapter K / Throttle — the same [budget] day cap and [rate_limit]
                // caps the daemon and voice apply; in-process chat used to skip them.
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            aivyx_discord::run_discord_session(
                "aivyx-discord",
                token_str,
                channel_filter,
                discord_config,
                provider,
                audit,
                checkpointer.clone(),
                shutdown,
            )
            .await
            .map(|_report| ())
        }

        ChannelKind::Matrix => {
            let mc = matrix.ok_or("`--channel matrix` needs a [matrix] section in your config")?;
            let dir = aivyx_instance::InstancePaths::current()
                .map_err(|e| e.to_string())?
                .matrix_dir()
                .ok_or("can't resolve the instance's data folder")?;
            let session = aivyx_matrix::credentials::load(&matrix_keys, &dir)?
                .ok_or("not connected to Matrix yet — run `aivyx-pa connect matrix` first")?;
            let passphrase = matrix_keys.store_passphrase();
            let policy = aivyx_matrix::policy::MatrixPolicy {
                room_filter: mc.room_filter.clone(),
                allowed_senders: mc.allowed_senders.clone(),
            };
            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down the Matrix channel.");
                shutdown_for_signal.cancel();
            });
            // One transport per run, handed to whichever loop runs: its
            // initial sync queues the pending invite and offline messages,
            // and a second client would resume after them (and share the
            // crypto store). Probe for the daemon first to pick the mode.
            let transport = aivyx_matrix::sdk::SdkTransport::connect(&session, &dir, &passphrase).await?;
            let daemon_socket = match default_socket_path() {
                Ok(sp) if !no_daemon && aivyx_channel::daemon_client::daemon_is_running(&sp).await => Some(sp),
                _ => None,
            };
            if let Some(sp) = daemon_socket {
                eprintln!(
                    "aivyx-pa {} (daemon) — Matrix live in {} as {}",
                    env!("CARGO_PKG_VERSION"),
                    mc.room_filter,
                    session.user_id
                );
                match aivyx_channel::matrix_daemon_frontend::run_matrix_daemon_session(
                    Arc::clone(&transport),
                    policy.clone(),
                    sp.clone(),
                    Some(active_role_name.clone()),
                    shutdown.clone(),
                    mc.team_run_channel,
                    mc.team_trigger_rate_limit,
                    mc.team_command_allowed_senders.clone(),
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    // A logged-out device or an unencrypted room would fail
                    // the same way in-process.
                    Err(e @ aivyx_channel::daemon_server::DaemonError::ChannelFatal(_)) => return Err(e.to_string()),
                    Err(e) => eprintln!("aivyx-pa: daemon Matrix session failed ({e}), falling back to in-process."),
                }
            }
            eprintln!(
                "aivyx-pa {} — Matrix live in {} (in-process)",
                env!("CARGO_PKG_VERSION"),
                mc.room_filter
            );
            let matrix_config = aivyx_matrix::MatrixSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                confirm_integration_writes,
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            aivyx_matrix::run_matrix_session_with_transport(
                transport, policy, matrix_config, provider, audit, checkpointer.clone(), shutdown,
            )
            .await
            .map(|_| ())
        }

        ChannelKind::Signal => {
            let sc = signal.ok_or("`--channel signal` needs a [signal] section in your config")?;
            let instance = aivyx_instance::InstancePaths::current().map_err(|e| e.to_string())?;
            let state_dir = instance
                .signal_dir()
                .ok_or("can't resolve the instance's data folder")?;
            let socket = aivyx_signal::toolconf::socket_path(&instance)
                .ok_or("can't resolve the instance's folders (is HOME set?)")?;
            let transport = aivyx_signal::transport::CliTransport::new(socket);
            let policy = aivyx_signal::policy::SignalPolicy::new(&sc.allowed_senders);
            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down the Signal channel.");
                shutdown_for_signal.cancel();
            });
            let daemon_socket = match default_socket_path() {
                Ok(sp) if !no_daemon && aivyx_channel::daemon_client::daemon_is_running(&sp).await => Some(sp),
                _ => None,
            };
            if let Some(sp) = daemon_socket {
                eprintln!(
                    "aivyx-pa {} (daemon) — answering Signal messages to {}",
                    env!("CARGO_PKG_VERSION"),
                    sc.account
                );
                match aivyx_channel::signal_daemon_frontend::run_signal_daemon_session(
                    &transport,
                    &policy,
                    &state_dir,
                    sp.clone(),
                    Some(active_role_name.clone()),
                    shutdown.clone(),
                    sc.team_run_channel,
                    sc.team_trigger_rate_limit,
                    sc.team_command_allowed_senders.clone(),
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    // An unregistered account or a second channel would
                    // fail the same way in-process.
                    Err(e @ aivyx_channel::daemon_server::DaemonError::ChannelFatal(_)) => return Err(e.to_string()),
                    Err(e) => eprintln!("aivyx-pa: daemon Signal session failed ({e}), falling back to in-process."),
                }
            }
            eprintln!(
                "aivyx-pa {} — answering Signal messages to {} (in-process)",
                env!("CARGO_PKG_VERSION"),
                sc.account
            );
            let signal_config = aivyx_signal::SignalSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                confirm_integration_writes,
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            aivyx_signal::run_signal_session_with_transport(
                &transport, &policy, &state_dir, signal_config, provider, audit, checkpointer.clone(), shutdown,
            )
            .await
            .map(|_| ())
        }

        ChannelKind::Proton => {
            let pc = proton.ok_or("`--channel proton` needs a [proton] section in your config")?;
            let channel_address = pc.channel_address.clone().ok_or(
                "`--channel proton` needs `channel_address` in [proton] — the address the assistant answers on",
            )?;
            let instance = aivyx_instance::InstancePaths::current().map_err(|e| e.to_string())?;
            let state_dir = instance
                .proton_dir()
                .ok_or("can't resolve the instance's data folder")?;
            let creds_path = aivyx_proton::credentials::path_for(&instance)
                .ok_or("can't resolve the instance's folders (is HOME set?)")?;
            let creds = aivyx_proton::credentials::load(&creds_path)?.ok_or(
                "not connected to Proton Mail Bridge yet — run `aivyx-pa connect proton` first",
            )?;
            if creds.imap_addr != pc.imap_addr || creds.smtp_addr != pc.smtp_addr {
                return Err("[proton] imap_addr / smtp_addr changed since `aivyx-pa connect proton` — run it again".into());
            }
            let transport = creds.transport(&pc.folder)?;
            let policy = aivyx_proton::policy::ProtonPolicy::new(
                &channel_address,
                &pc.own_addresses,
                &pc.allowed_external_senders,
            );
            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down the Proton Mail channel.");
                shutdown_for_signal.cancel();
            });
            let daemon_socket = match default_socket_path() {
                Ok(sp) if !no_daemon && aivyx_channel::daemon_client::daemon_is_running(&sp).await => Some(sp),
                _ => None,
            };
            if let Some(sp) = daemon_socket {
                eprintln!(
                    "aivyx-pa {} (daemon) — answering email to {channel_address}",
                    env!("CARGO_PKG_VERSION")
                );
                match aivyx_channel::proton_daemon_frontend::run_proton_daemon_session(
                    &transport,
                    &policy,
                    &state_dir,
                    sp.clone(),
                    Some(active_role_name.clone()),
                    shutdown.clone(),
                    pc.team_run_channel,
                    pc.team_trigger_rate_limit,
                    pc.team_command_allowed_senders.clone(),
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    // A rejected login, a changed certificate or a second
                    // channel would fail the same way in-process.
                    Err(e @ aivyx_channel::daemon_server::DaemonError::ChannelFatal(_)) => return Err(e.to_string()),
                    Err(e) => eprintln!("aivyx-pa: daemon Proton session failed ({e}), falling back to in-process."),
                }
            }
            eprintln!(
                "aivyx-pa {} — answering email to {channel_address} (in-process)",
                env!("CARGO_PKG_VERSION")
            );
            let proton_config = aivyx_proton::ProtonSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                confirm_integration_writes,
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            aivyx_proton::run_proton_session_with_transport(
                &transport, &policy, &state_dir, proton_config, provider, audit, checkpointer.clone(), shutdown,
            )
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        }

        // Phase 108 Task 5 — Slack adapter dispatch. Mirrors
        // the Discord arm above. Socket Mode requires two
        // tokens (bot for REST, app for the WebSocket); both
        // validated non-None by `require_slack_tokens` in
        // load-options upstream.
        //
        // The production SlackMorphismTransport is currently
        // a compile-only stub (Phase 108 Task 3 carved out
        // the live Socket Mode wiring as an internal deferral
        // bundled with the Phase 107 daemon-frontend
        // follow-on). An operator who runs `--channel slack`
        // today reaches the session driver but
        // `transport.next_message()` returns a clean
        // "production transport not yet wired" error rather
        // than panicking. The scripted-test layer fully
        // exercises the channel + session substrate.
        ChannelKind::Slack => {
            let sc = slack.expect("slack config validated for ChannelKind::Slack");
            let bot_token_secret = sc
                .bot_token
                .expect("slack.bot_token validated non-None before run_async")
                .value;
            let app_token_secret = sc
                .app_token
                .expect("slack.app_token validated non-None before run_async")
                .value;
            let team_run_channel = sc.team_run_channel;
            let team_trigger_rate_limit = sc.team_trigger_rate_limit;
            let team_command_allowed_senders = sc.team_command_allowed_senders.clone();
            // Security-audit fix (Task 10, 2026-09-16) — see
            // `SlackConfig::team_id` / `SlackConfig::channel_filter`.
            let team_filter: Option<String> = sc.team_id.clone().map(|t| t.value);
            let channel_filter: Option<String> = sc.channel_filter.clone().map(|c| c.value);

            let shutdown = CancellationToken::new();
            let shutdown_for_signal = shutdown.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_err() {
                    exit_signals::exit(130);
                }
                eprintln!("\naivyx: shutting down slack bot after current event drains.");
                shutdown_for_signal.cancel();
            });

            use secrecy::ExposeSecret;
            let bot_token_str = bot_token_secret.expose_secret();
            let app_token_str = app_token_secret.expose_secret();

            // Phase 111 — daemon-first, in-process fallback —
            // same pattern as Telegram + Discord. The Phase 108
            // Task 3 SlackMorphismTransport carve-out is now
            // closed too; the live Socket Mode wiring lands
            // through Task 4 of Phase 111.
            if !no_daemon && let Ok(sp) = default_socket_path() {
                let transport_result = aivyx_slack::transport::SlackMorphismTransport::connect(
                    bot_token_str,
                    app_token_str,
                )
                .await;
                match transport_result {
                    Ok(transport) => {
                        let transport = std::sync::Arc::new(transport);
                        eprintln!(
                            "aivyx-pa {} (daemon) — slack bot live\n\
                             daemon: {}\n\
                             fs sandbox: {}\n\
                             memory: live (recall persists across restarts)\n\
                             audit: persistent ({} events verified from disk)",
                            env!("CARGO_PKG_VERSION"),
                            sp.display(),
                            canonical_root.display(),
                            verified_event_count,
                        );
                        match aivyx_channel::slack_daemon_frontend::run_slack_daemon_multi_session(
                            transport,
                            // Security-audit fix (Task 10 fix round 2, 2026-09-16) —
                            // the daemon-routed path had no routing-level filter of
                            // any kind before this; without it, every Slack channel
                            // the bot could see reached a session regardless of
                            // `[slack] channel_id`. Cloned: `channel_filter`
                            // (a `String`, not `Copy`) is still needed below by the
                            // in-process fallback if the daemon path fails.
                            channel_filter.clone(),
                            // Task 10 fix round 3 (2026-09-16) — the routing
                            // filter ignored `[slack] team_id` entirely,
                            // leaving a gap for a channel-id collision across
                            // two workspaces. Cloned for the same reason as
                            // `channel_filter` above: `team_filter` is still
                            // needed below by the in-process fallback.
                            team_filter.clone(),
                            sp.clone(),
                            Some(active_role_name.clone()),
                            shutdown.clone(),
                            team_run_channel,
                            team_trigger_rate_limit,
                            team_command_allowed_senders,
                        )
                        .await
                        {
                            Ok(()) => return Ok(()),
                            Err(e) => {
                                eprintln!(
                                    "aivyx-pa: daemon slack session failed ({e}), \
                                     falling back to in-process."
                                );
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!(
                            "aivyx-pa: slack socket-mode connect failed ({e}), \
                             falling back to in-process."
                        );
                    }
                }
            } else {
                eprintln!("aivyx-pa: no socket path available, using in-process mode.");
            }

            // In-process fallback (Phase 108 path).
            eprintln!(
                "aivyx-pa {} — slack bot live (in-process)\n\
                 fs sandbox: {}\n\
                 memory: live (recall persists across restarts)\n\
                 audit: persistent ({} events verified from disk)",
                env!("CARGO_PKG_VERSION"),
                canonical_root.display(),
                verified_event_count,
            );

            let slack_config = aivyx_slack::SlackSessionConfig {
                model,
                system_prompt,
                max_tokens: max_reply_tokens,
                capabilities,
                tools,
                storage,
                tool_allowlist,
                memory_topic_prefix,
                turn_timeout_secs,
                cycle_detection,
                injection_scan_enabled,
                injection_scan_exempt,
                confirm_all_areas: confirm_all_areas.clone(),
                // Task 4 security-audit fix round 3 — same [access]
                // confirm_destructive posture as every other agent
                // construction path in this function.
                confirm_integration_writes,
                // Chapter K / Throttle — the same [budget] day cap and [rate_limit]
                // caps the daemon and voice apply; in-process chat used to skip them.
                budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                    config_budget.clone(),
                    Arc::clone(&persistent_audit_for_query),
                    aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                    max_reply_tokens,
                ),
                rate_gate: rate_gate.clone(),
            };
            aivyx_slack::run_slack_session(
                "aivyx-slack",
                bot_token_str,
                app_token_str,
                team_filter,
                channel_filter,
                slack_config,
                provider,
                audit,
                checkpointer.clone(),
                shutdown,
            )
            .await
            .map(|_report| ())
        }
        // Phase 135 — Voice channel dispatch. The
        // substrate (aivyx-voice crate) is feature-
        // gated through aivyx-channel; without the
        // feature, this arm surfaces an actionable
        // error pointing the operator at the right
        // `cargo install --features` invocation.
        // With the feature, the arm constructs the
        // VoiceChannel and calls into the substrate's
        // push-to-talk loop driver, which in Phase
        // 135 returns a documented "loop not yet
        // implemented" error (real audio I/O wiring
        // is operator-validation work — see
        // PHASE_135.md). The arm is structured so
        // Phase 136+ replaces the inner call with the
        // real cpal + rodio loop without changing
        // the dispatch shape.
        ChannelKind::Voice => {
            // `channel-voice-full` (defined in this crate's
            // Cargo.toml) bundles `channel-voice` plus the
            // engines via `aivyx-voice/recommended-voice`, so
            // gating on it transitively guarantees both
            // `asr-whisper-rs` and `tts-kokoro` are compiled.
            // The lean `channel-voice` alone pulls in the
            // substrate without engines — useful for
            // alternative-engine wiring; not enough for the
            // binary's default loop here.
            #[cfg(feature = "channel-voice-full")]
            {
                use aivyx_voice::asr::whisper_rs::WhisperRsEngine;
                use aivyx_voice::tts::kokoro;
                use aivyx_voice::{
                    VoiceChannel, VoiceChannelConfig, run_push_to_talk_loop_streaming,
                };

                eprintln!(
                    "aivyx-pa {} — voice channel (Phase 138 streaming TTS)\n\
                     fs sandbox: {}\n\
                     audit: persistent ({} events verified from disk)",
                    env!("CARGO_PKG_VERSION"),
                    canonical_root.display(),
                    verified_event_count,
                );

                // Phase 137 — build the agent stack via the
                // shared `build_agent_stack` helper so the
                // voice arm gets feature parity with Local:
                // role overrides, recall context, memory
                // prune sinks, prompt refresher,
                // system_prompt_refiner all flow through.
                //
                // The prompt_refresher closure mirrors the
                // Local arm exactly (lines 5736-5760 in this
                // file). A Phase 138+ candidate could DRY
                // this up into a small helper.
                let refresher_profile = profile.clone();
                let refresher_role_name = active_role_name.clone();
                let refresher_role_prompt = role_for_envelope.system_prompt.value.clone();
                let refresher_shared = shared_persona.clone();
                let refresher_catalog = prompt_tool_catalog.clone();
                let prompt_fs_root_r2 = prompt_fs_root.clone();
                // Aivyx-Skills Part 3 — same reasoning as the other
                // `refresher_*` clones: this `move` closure needs its
                // own clone of the rendered `## Default skills` section.
                let refresher_default_skills_section = default_skills_section.clone();
                let prompt_refresher: Arc<dyn Fn() -> String + Send + Sync> = Arc::new(move || {
                    let snap = refresher_shared
                        .read()
                        .expect("persona lock not poisoned at turn build");
                    let assembled =
                        aivyx_channel::profile_prompt::assemble_session_prompt_with_relevance(
                            &refresher_profile,
                            Some(&*snap),
                            &refresher_role_name,
                            &refresher_role_prompt,
                            None,
                            Some(refresher_default_skills_section.as_str()),
                        );
                    aivyx_channel::profile_prompt::apply_ollama_prompt_strategy(
                        &assembled,
                        &refresher_catalog,
                        ollama_prompt_strategy,
                        Some(&*prompt_fs_root_r2),
                    )
                });

                let agent_spec = aivyx_channel::AgentStackSpec {
                    model: model.clone(),
                    system_prompt: system_prompt.clone(),
                    max_tokens: max_reply_tokens,
                    capabilities,
                    tools,
                    tool_allowlist,
                    memory_topic_prefix,
                    role_overrides: Some(shared_role_overrides.clone()),
                    prompt_refresher: Some(prompt_refresher),
                    context_window_tokens: Some(planner_context_window.clone()),
                    prune_sink: Some(Arc::new(aivyx_channel::prune_sink::MemoryPruneSink::new(
                        Arc::clone(&memory),
                    ))),
                    context_provider: turn_context.clone(),
                    system_prompt_refiner: system_prompt_refiner.clone(),
                    // Chapter K (K.4.2) — the voice channel writes to the same
                    // persistent HMAC chain as every other turn, so it gets the
                    // same pre-call dollar gate over the operator's
                    // `[budget] per_day_usd` cap. `None` when no cap is set.
                    budget_gate: aivyx_channel::budget_gate::ChannelBudgetGate::new_gate(
                        config_budget.clone(),
                        Arc::clone(&persistent_audit_for_query),
                        aivyx_cost::Pricing::with_overrides(config_pricing.clone()),
                        max_reply_tokens,
                    ),
                    // Chapter Throttle (TH.3) — voice tool calls are bounded by
                    // the same `[rate_limit]` caps as every other turn.
                    rate_gate: rate_gate.clone(),
                    // Same per-turn safety knobs as the Local path (deadline +
                    // cycle breaker + injection-scan posture), applied
                    // uniformly in `build_agent_stack`.
                    turn_safety: aivyx_core::TurnSafety::interactive(
                        turn_timeout_secs,
                        cycle_detection,
                        injection_scan_enabled,
                        injection_scan_exempt.clone(),
                    )
                    .with_confirm_all_areas(confirm_all_areas.clone()),
                    checkpointer: checkpointer.clone(),
                    // Task 4 fix round 1 — same `[access] confirm_destructive`
                    // posture as the Local arm and the tool-level
                    // fs.write/fs.delete/git.commit gate.
                    confirm_integration_writes,
                    conversation_seeder: None,
                    secrets: Some((Arc::clone(&user_secrets), secret_catalog.clone())),
                    field_notes: Some((Arc::clone(&citation_log), notes_catalog.clone())),
                    playbooks: Some(Arc::clone(&playbook_host)),
                };
                let agent = aivyx_channel::build_agent_stack(
                    Arc::clone(&provider),
                    Arc::clone(&audit),
                    agent_spec,
                );

                // Build the voice channel + engines from
                // [voice] config.
                let v = &config_voice_options;
                let asr_cfg = aivyx_voice::asr::AsrConfig {
                    model_path: v.asr_model_path.clone(),
                    language: v.asr_language.clone(),
                    beam_size: v.asr_beam_size,
                };
                let asr_engine = WhisperRsEngine::new(asr_cfg)
                    .map_err(|e| format!("voice: build WhisperRsEngine: {e}"))?;
                // Chapter Timbre — the TTS engine is the permissive
                // Kokoro stack. `[voice] tts_engine` may be unset or
                // "kokoro"; any other value is rejected (Piper was
                // removed in TB.3).
                if let Some(other) = v.tts_engine.as_deref() {
                    if other != "kokoro" {
                        return Err(format!(
                            "voice: [voice] tts_engine = {other:?} is not supported — \
                             the only TTS engine is \"kokoro\" (set tts_engine = \"kokoro\" \
                             or leave it unset)"
                        ));
                    }
                }
                let tts_cfg = aivyx_voice::tts::TtsConfig {
                    model_dir: v.tts_model_dir.clone(),
                    voice_name: v.tts_voice_name.clone(),
                    speed: v.tts_speed,
                };
                let kcfg = kokoro::config_from_generic(&tts_cfg)
                    .map_err(|e| format!("voice: build Kokoro config: {e}"))?;
                let kokoro_engine = kokoro::KokoroEngine::new(kcfg)
                    .map_err(|e| format!("voice: build KokoroEngine: {e}"))?;
                let tts_dyn: Arc<dyn aivyx_voice::tts::TtsEngine> = Arc::new(kokoro_engine);

                let channel_cfg = VoiceChannelConfig {
                    asr_engine: v.asr_engine.clone(),
                    tts_engine: v.tts_engine.clone(),
                    asr: aivyx_voice::asr::AsrConfig {
                        model_path: v.asr_model_path.clone(),
                        language: v.asr_language.clone(),
                        beam_size: v.asr_beam_size,
                    },
                    tts: tts_cfg.clone(),
                    input_device: v.input_device.clone(),
                    output_device: v.output_device.clone(),
                    capture_debug_path: None,
                    // VAD / image / abort knobs keep their documented
                    // defaults here (operators tune them via the
                    // daemon `[voice]` config, not this CLI loop).
                    ..Default::default()
                };
                let channel = Arc::new(VoiceChannel::new(channel_cfg));

                let asr_dyn: Arc<dyn aivyx_voice::asr::AsrEngine> = Arc::new(asr_engine);

                run_push_to_talk_loop_streaming(agent, channel, asr_dyn, tts_dyn)
                    .await
                    .map_err(|e| format!("voice loop: {e}"))
            }
            #[cfg(not(feature = "channel-voice-full"))]
            {
                let _ = &config_voice_options;
                Err(
                    "aivyx-pa voice: this binary was built without the `channel-voice-full` \
                     feature (which bundles channel-voice + whisper-rs ASR + Kokoro TTS). \
                     Rebuild with `cargo install --features \
                     aivyx-channel/channel-voice-full aivyx-channel`. See INSTALL.md \
                     for the voice prerequisites (the Kokoro model files) and the \
                     integrated loop."
                        .to_string(),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Phase 11 Task 3 — registration-time gate pin tests.
    //!
    //! These tests live in the binary so they sit next to the
    //! gate they protect (`build_shell_exec_for_channel`). The
    //! point is not to re-verify the capability layer (that's
    //! aivyx-telegram's `tier_attenuation_denies_shell_exec_
    //! through_real_telegram_channel` test) but to pin the
    //! *binary's own choice* of what tools to hand each channel.
    //! If a future refactor of `run()` accidentally lifts the
    //! `shell.exec` append out of the `ChannelKind::Local` arm,
    //! this test breaks loudly.
    //!
    //! No `tempfile` crate — the zero-new-dep streak is sacred.
    //! The `Scratch` helper mirrors the one in
    //! `aivyx-core/src/tools/shell.rs`.
    use super::*;
    use aivyx_config::Role;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    // ---- A18 — what start-up does for the master key ----

    #[test]
    fn a_daemon_with_no_passphrase_and_an_enrolled_card_starts_locked() {
        assert_eq!(plan_master_key(Ok(()), 1, true), MasterKeyPlan::Passphrase);
        assert_eq!(plan_master_key(Err("no passphrase".into()), 1, true), MasterKeyPlan::Locked);
        assert_eq!(
            plan_master_key(Err("no passphrase".into()), 0, true),
            MasterKeyPlan::Fail("no passphrase".into())
        );
        // Only the daemon starts locked; one-shot commands keep today's error.
        assert_eq!(
            plan_master_key(Err("no passphrase".into()), 1, false),
            MasterKeyPlan::Fail("no passphrase".into())
        );
        // A passphrase source wins even with no card.
        assert_eq!(plan_master_key(Ok(()), 0, false), MasterKeyPlan::Passphrase);
    }

    #[test]
    fn store_opens_with_accepts_the_stores_key_and_refuses_another() {
        use aivyx_audit::AuditWriter;
        let dir = std::env::temp_dir().join(format!("aivyx-store-opens-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("store.redb");
        let right = || aivyx_crypto::MasterKey::from_raw([5u8; 32]);
        // No store yet: nothing to check.
        assert!(card::store_opens_with(&store, &right()));
        // Write one audit entry under the right key, then close the store.
        {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let key: [u8; 32] = {
                    let sub = right().derive_subkey(b"audit").unwrap();
                    let mut out = [0u8; 32];
                    out.copy_from_slice(sub.as_bytes());
                    out
                };
                let storage = RedbStorage::open(StorageConfig::new(store.clone()), right()).await.unwrap();
                let log = PersistentAuditLog::open(Arc::clone(&storage), key).await.unwrap();
                log.append(aivyx_audit::AuditEvent::StoreUnlocked { method: "passphrase".into() })
                    .unwrap();
                for _ in 0..2000 {
                    if log.len() == 1 && PersistentAuditLog::verify_from_disk(Arc::clone(&storage), key)
                        .await
                        .is_ok_and(|r| r.entries_verified == 1)
                    {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
            });
        }
        // The locked daemon calls it from `spawn_blocking` on its own runtime.
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let s2 = store.clone();
        let (ok_right, ok_wrong) = rt.block_on(async move {
            tokio::task::spawn_blocking(move || {
                (
                    card::store_opens_with(&s2, &aivyx_crypto::MasterKey::from_raw([5u8; 32])),
                    card::store_opens_with(&s2, &aivyx_crypto::MasterKey::from_raw([6u8; 32])),
                )
            })
            .await
            .unwrap()
        });
        assert!(ok_right, "the store's own key opens it");
        assert!(!ok_wrong, "another key does not");
        // The check let go of the store lock: a real open still works.
        rt.block_on(async {
            RedbStorage::open(StorageConfig::new(store.clone()), right()).await.unwrap();
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn lock_is_allowed_only_when_a_restart_would_start_locked() {
        // A18 Important 1 — `Lock`'s re-check, not the start-up snapshot.
        assert_eq!(lock_decision(None, 1), Ok(()));
        let saved = card::SavedPassphrase::Keyring;
        let err = lock_decision(Some(&saved), 1).unwrap_err();
        assert!(err.contains("OS keyring") && err.contains("keyring clear"), "{err}");
        let saved = card::SavedPassphrase::EnvFile("/run/x/daemon.env".into());
        let err = lock_decision(Some(&saved), 2).unwrap_err();
        assert!(err.contains("/run/x/daemon.env"), "{err}");
        let err = lock_decision(None, 0).unwrap_err();
        assert!(err.contains("no card is enrolled"), "{err}");
    }

    #[test]
    fn plan_master_key_starts_locked_with_no_cards_when_the_card_file_is_broken() {
        use aivyx_channel::card_unlock::{CardUnlockError, CardUnlockFile};
        // No file: no cards, so no passphrase fails as today.
        let (file, enrolled) = cards_for_start(Some(Ok(None)), true);
        assert_eq!((file, enrolled), (None, 0));
        assert_eq!(
            plan_master_key(Err("no passphrase".into()), enrolled, true),
            MasterKeyPlan::Fail("no passphrase".into())
        );
        // No instance paths at all: the same.
        assert_eq!(cards_for_start(None, true), (None, 0));
        // A broken file: the daemon starts locked with an empty card list,
        // so only `UnlockWithPassphrase` can open it.
        let broken = CardUnlockError::BrokenFile { path: "card-unlock.toml".into(), reason: "bad".into() };
        let (file, enrolled) = cards_for_start(Some(Err(broken)), true);
        assert_eq!(file, Some(CardUnlockFile::default()));
        assert_eq!(
            plan_master_key(Err("no passphrase".into()), enrolled, true),
            MasterKeyPlan::Locked
        );
        // A good file counts its cards.
        let mut f = CardUnlockFile::default();
        f.cards.push(aivyx_channel::card_unlock::CardEntry {
            serial: "S1".into(),
            label: "desk".into(),
            added: String::new(),
            card_public: String::new(),
            ephemeral_public: String::new(),
            nonce: String::new(),
            wrapped: String::new(),
        });
        assert_eq!(cards_for_start(Some(Ok(Some(f.clone()))), true), (Some(f), 1));
    }

    fn nt(
        name: &str,
        is_default: bool,
        kind: aivyx_config::NotifyTargetKind,
    ) -> aivyx_config::NotifyTargetConfig {
        aivyx_config::NotifyTargetConfig {
            name: name.to_string(),
            kind,
            enabled: true,
            is_default,
            retry_count: 0,
            retry_backoff_ms_start: 500,
            rate_limit_max: None,
            rate_limit_window_secs: None,
        }
    }

    // ---- Phase 191 — notify.dispatch capability gate --------------------
    //
    // Pure-function tests of `notify_dispatch_granted` in isolation: no
    // async mocking, no spawned task, no live `NotifyDispatcher` or
    // `OnceLock` fill needed — `ToolkitNotifySink::dispatch` itself
    // delegates to this same function, so pinning it here pins the real
    // gate behavior without daemon/tool-process machinery.

    #[test]
    fn notify_dispatch_granted_true_when_scope_held() {
        let caps = aivyx_capability::CapabilitySet::from_scopes(vec![
            aivyx_capability::Scope::parse("notify.dispatch").unwrap(),
        ]);
        assert!(notify_dispatch_granted(&caps));
    }

    #[test]
    fn notify_dispatch_granted_false_when_scope_absent() {
        let caps = aivyx_capability::CapabilitySet::from_scopes(vec![
            aivyx_capability::Scope::parse("health.write").unwrap(),
        ]);
        assert!(!notify_dispatch_granted(&caps));
    }

    #[test]
    fn notify_dispatch_granted_false_for_empty_capability_set() {
        assert!(!notify_dispatch_granted(
            &aivyx_capability::CapabilitySet::empty()
        ));
    }

    /// End-to-end coverage of `ToolkitNotifySink::dispatch` itself, not
    /// just the pure `notify_dispatch_granted` gate: constructs a real
    /// `NotifyDispatcher` with a recording test backend, fills the sink's
    /// deferred cell with a granting `CapabilitySet` and that real
    /// dispatcher, calls `dispatch`, and confirms the frame actually
    /// reaches the registered backend. This is exactly the seam where
    /// this branch's earlier Critical bug (a hardcoded-empty dispatch
    /// target) lived undetected through every task-level test — those
    /// tests only ever checked the capability gate in isolation.
    #[tokio::test]
    async fn toolkit_notify_sink_dispatches_to_a_real_registered_backend() {
        use aivyx_tool::bridge::NotificationSink;

        type RecordedCalls = Vec<(String, Option<String>)>;
        struct RecordingBackend {
            calls: std::sync::Arc<std::sync::Mutex<RecordedCalls>>,
        }
        #[async_trait::async_trait]
        impl aivyx_channel::notify_dispatcher::NotifyBackend for RecordingBackend {
            async fn send(
                &self,
                message: &str,
                subject: Option<&str>,
            ) -> Result<(), aivyx_channel::notify_dispatcher::NotifyError> {
                self.calls
                    .lock()
                    .unwrap()
                    .push((message.to_string(), subject.map(|s| s.to_string())));
                Ok(())
            }
            fn kind(&self) -> &'static str {
                "test-recording"
            }
        }

        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut dispatcher = aivyx_channel::notify_dispatcher::NotifyDispatcher::new();
        dispatcher.register(
            "the-registered-target-name",
            std::sync::Arc::new(RecordingBackend {
                calls: std::sync::Arc::clone(&calls),
            }) as std::sync::Arc<dyn aivyx_channel::notify_dispatcher::NotifyBackend>,
        );
        let dispatcher = std::sync::Arc::new(dispatcher);

        let caps = aivyx_capability::CapabilitySet::from_scopes(vec![
            aivyx_capability::Scope::parse("notify.dispatch").unwrap(),
        ]);

        let deps: std::sync::Arc<std::sync::OnceLock<NotifyDispatchDeps>> =
            std::sync::Arc::new(std::sync::OnceLock::new());
        deps.set((caps, std::sync::Arc::clone(&dispatcher)))
            .map_err(|_| "fresh OnceLock must not already be filled")
            .unwrap();

        let sink = ToolkitNotifySink { deps };
        sink.dispatch(
            "the-registered-target-name".to_string(),
            "test message".to_string(),
            None,
        );

        // `dispatch()` spawns a tokio task internally rather than awaiting
        // inline — give it a beat to actually run before asserting.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1, "expected exactly one recorded send");
        assert_eq!(recorded[0].0, "test message");
        assert_eq!(recorded[0].1, None);
    }

    #[test]
    fn synthesizes_a_default_webui_target_when_none_configured_and_no_other_default() {
        let synthesized = synthesize_default_webui_target(&[]).expect("must synthesize");
        assert_eq!(synthesized.name, "studio");
        assert!(matches!(
            synthesized.kind,
            aivyx_config::NotifyTargetKind::WebUi
        ));
        assert!(
            synthesized.is_default,
            "no prior default ⇒ studio claims it"
        );
    }

    #[test]
    fn does_not_claim_default_when_operator_already_declared_one() {
        let existing = vec![nt(
            "telegram-ops",
            true,
            aivyx_config::NotifyTargetKind::Telegram {
                chat_id: "123".to_string(),
            },
        )];
        let synthesized = synthesize_default_webui_target(&existing).expect("still synthesized");
        assert!(
            !synthesized.is_default,
            "never overrides an operator's own default"
        );
    }

    #[test]
    fn never_duplicates_an_existing_webui_target() {
        let existing = vec![nt(
            "my-studio",
            false,
            aivyx_config::NotifyTargetKind::WebUi,
        )];
        assert!(
            synthesize_default_webui_target(&existing).is_none(),
            "an operator-declared webui target is never duplicated"
        );
    }

    struct Scratch {
        dir: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let tmp = std::env::var("TMPDIR")
                .or_else(|_| std::env::var("TEMP"))
                .unwrap_or_else(|_| "/tmp".to_string());
            let dir = PathBuf::from(tmp).join(format!("aivyx-bin-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("scratch dir must be creatable");
            let canonical = std::fs::canonicalize(&dir).expect("canonicalize scratch");
            Scratch { dir: canonical }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn collect_sensitive_paths_under_finds_curated_matches_only() {
        let scratch = Scratch::new();
        std::fs::write(scratch.dir.join(".env"), b"API_KEY=secret\n").unwrap();
        std::fs::write(scratch.dir.join("notes.md"), b"hello\n").unwrap();
        let ssh_dir = scratch.dir.join(".ssh");
        std::fs::create_dir(&ssh_dir).unwrap();
        std::fs::write(ssh_dir.join("id_rsa"), b"not a real key\n").unwrap();

        let policy = aivyx_core::sensitive_paths::SensitivePolicy::new(vec![], vec![]);
        let hits = collect_sensitive_paths_under(&scratch.dir, &policy);

        let env_canonical = std::fs::canonicalize(scratch.dir.join(".env")).unwrap();
        let ssh_canonical = std::fs::canonicalize(&ssh_dir).unwrap();
        let notes_canonical = std::fs::canonicalize(scratch.dir.join("notes.md")).unwrap();

        assert!(hits.contains(&env_canonical), "must flag .env: {hits:?}");
        assert!(
            hits.contains(&ssh_canonical),
            "must flag the .ssh directory itself: {hits:?}"
        );
        assert!(
            !hits.contains(&notes_canonical),
            "must not flag an ordinary file: {hits:?}"
        );
        // id_rsa under .ssh is not separately enumerated — the .ssh
        // directory's own entry is enough for GitCheckpointer's
        // exclude_pathspecs (a directory pathspec excludes its whole
        // subtree), and re-descending would be wasted work.
        let id_rsa_canonical = std::fs::canonicalize(ssh_dir.join("id_rsa")).unwrap();
        assert!(
            !hits.contains(&id_rsa_canonical),
            "children of an already-matched directory should not be separately listed: {hits:?}"
        );
    }

    #[test]
    fn collect_sensitive_paths_under_does_not_follow_symlinked_directories() {
        // Deterministic regression test for the `path.is_dir()` bug (the
        // timing-based cycle test above passes identically whether the
        // fix is present or reverted — a one-hop, no-fan-out cycle is
        // bounded by the OS's own ELOOP protection either way, so it
        // proves termination but not the recursion-check property
        // itself). This test proves the property directly: a symlinked
        // directory's contents must never be walked a second time
        // through the symlink.
        //
        // Structure:
        //   real/.env         — a real sensitive file under a real dir
        //   link_to_real -> real/   — a symlink to that same directory
        //
        // `canonicalize()` resolves symlinks, so `real/.env`'s canonical
        // path and `link_to_real/.env`'s canonical path are byte-
        // identical. If the recursion decision ever followed
        // `link_to_real` (the pre-fix `path.is_dir()` bug), the walk
        // would descend into it, rediscover `.env` via the symlinked
        // route, and push the same canonical path onto `hits` a second
        // time. The fixed code's `entry.file_type()` check never treats
        // a symlink as a directory to descend into, so `link_to_real` is
        // never pushed onto the stack and the file is found exactly once
        // (via `real/` directly).
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let real_dir = scratch.dir.join("real");
        std::fs::create_dir(&real_dir).unwrap();
        std::fs::write(real_dir.join(".env"), b"API_KEY=secret\n").unwrap();
        symlink(&real_dir, scratch.dir.join("link_to_real")).expect("create symlink to real dir");

        let policy = aivyx_core::sensitive_paths::SensitivePolicy::new(vec![], vec![]);
        let hits = collect_sensitive_paths_under(&scratch.dir, &policy);

        let env_canonical = std::fs::canonicalize(real_dir.join(".env")).unwrap();
        let occurrences = hits.iter().filter(|p| **p == env_canonical).count();
        assert_eq!(
            occurrences, 1,
            "real/.env's canonical path must be discovered exactly once, \
             not once per route (direct + symlinked): {hits:?}"
        );
    }

    #[test]
    fn collect_sensitive_paths_under_symlink_cycle_does_not_hang() {
        // Regression test for the infinite-loop bug: `path.is_dir()`
        // follows symlinks, so a symlink that resolves back to a
        // directory already on the walk stack (or to itself) made the
        // walk recurse forever. A real one-hop cycle: `sub/loop` is a
        // symlink pointing at `sub` itself.
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new();
        let sub = scratch.dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        symlink(&sub, sub.join("loop")).expect("create one-hop symlink cycle");

        let policy = aivyx_core::sensitive_paths::SensitivePolicy::new(vec![], vec![]);
        let root = scratch.dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let hits = collect_sensitive_paths_under(&root, &policy);
            let _ = tx.send(hits);
        });

        rx.recv_timeout(std::time::Duration::from_secs(5)).expect(
            "collect_sensitive_paths_under must return promptly instead of \
                 looping forever on a symlink cycle",
        );
    }

    #[test]
    fn channel_local_receives_shell_exec() {
        let scratch = Scratch::new();
        let result = build_shell_exec_for_channel(
            ChannelKind::Local,
            &scratch.dir,
            std::sync::Arc::new(aivyx_core::sensitive_paths::SensitivePolicy::disabled()),
            // This test pins the registration-time gate, not
            // confinement behavior — the default options match
            // production's default posture.
            aivyx_core::ConfineOptions::new(),
            Vec::new(),
            false,
            false,
        )
        .expect("local branch must build shell.exec cleanly");
        let (tool, scope) = result.expect("local must receive shell.exec");
        assert_eq!(tool.name(), "shell.exec");
        assert_eq!(scope.base(), "shell.exec");
        let qualifier = scope.qualifier().expect("scope must be qualified");
        // The `cwd:` prefix is required — that's the Phase 11
        // Task 3 convention that lets one base name carry two
        // attenuation shapes (path-glob vs. program-allowlist).
        assert!(
            qualifier.starts_with("cwd:"),
            "shell.exec scope must use `cwd:` qualifier prefix, got {qualifier}"
        );
        assert!(
            qualifier.ends_with("/**"),
            "shell.exec scope must end with `/**`, got {qualifier}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 11 Task 4 — `--role <name>` CLI flag parser tests.
    //
    // These pin the binary's own arg parser. The higher-level priority
    // chain (`--role` beats `AIVYX_PA_ROLE` beats TOML beats `"default"`)
    // is covered by `aivyx-config`'s test `role_override_beats_env_var`
    // and its siblings — the binary's contribution is turning the flag
    // into `LoadOptions::role_override`, which is what these tests
    // verify.
    // -----------------------------------------------------------------

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn role_flag_parses_into_cli_args_role_field() {
        let parsed = parse_cli_args_from(&argv(&["--role", "researcher"]))
            .expect("`--role researcher` must parse");
        assert_eq!(parsed.role.as_deref(), Some("researcher"));
        assert_eq!(parsed.mode, CliMode::Session);
        assert_eq!(parsed.channel, ChannelKind::Local);
    }

    #[test]
    fn studio_subcommand_parses_its_token_flag_and_rejects_others() {
        let plain = parse_cli_args_from(&argv(&["studio"])).expect("`studio` must parse");
        assert_eq!(plain.mode, CliMode::Studio { token_only: false });
        let token = parse_cli_args_from(&argv(&["studio", "--token"]))
            .expect("`studio --token` must parse");
        assert_eq!(token.mode, CliMode::Studio { token_only: true });
        let err = parse_cli_args_from(&argv(&["studio", "--bogus"]))
            .expect_err("an unknown flag must error");
        assert!(err.contains("aivyx-pa studio") && err.contains("--bogus"), "{err}");
    }

    #[test]
    fn tui_subcommand_parses_to_tui_mode() {
        let parsed = parse_cli_args_from(&argv(&["tui"])).expect("`tui` must parse");
        assert_eq!(parsed.mode, CliMode::Tui { theme: aivyx_tui::Theme::Dark });
        assert_eq!(parsed.channel, ChannelKind::Local);
        assert!(parsed.role.is_none());
        assert!(!parsed.no_daemon);
    }

    #[test]
    fn tui_accepts_role_flag() {
        let parsed = parse_cli_args_from(&argv(&["tui", "--role", "coder"]))
            .expect("`tui --role coder` must parse");
        assert_eq!(parsed.mode, CliMode::Tui { theme: aivyx_tui::Theme::Dark });
        assert_eq!(parsed.role.as_deref(), Some("coder"));
    }

    #[test]
    fn tui_accepts_a_theme_and_names_the_choices() {
        let parsed = parse_cli_args_from(&argv(&["tui", "--theme", "light"])).unwrap();
        assert_eq!(parsed.mode, CliMode::Tui { theme: aivyx_tui::Theme::Light });
        for bad in [&["tui", "--theme"][..], &["tui", "--theme", "pink"]] {
            let err = parse_cli_args_from(&argv(bad)).expect_err("needs a known theme");
            assert!(err.contains("`terminal`"), "{err}");
        }
    }

    #[test]
    fn tui_role_missing_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["tui", "--role"]))
            .expect_err("`tui --role` with no value must error");
        assert!(err.contains("--role"), "error names the flag: {err}");
    }

    #[test]
    fn tui_role_empty_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["tui", "--role", "  "]))
            .expect_err("`tui --role '  '` must error");
        assert!(err.contains("non-empty"), "error explains why: {err}");
    }

    #[test]
    fn tui_rejects_unknown_argument() {
        let err =
            parse_cli_args_from(&argv(&["tui", "--bogus"])).expect_err("`tui --bogus` must error");
        assert!(
            err.contains("tui") && err.contains("--bogus"),
            "error names the subcommand and the bad arg: {err}"
        );
    }

    #[test]
    fn role_flag_absent_leaves_role_none() {
        // No `--role` at all — the parser must return `None` so that
        // `LoadOptions::role_override = None` and the config layer
        // falls through to `AIVYX_PA_ROLE` / TOML / `"default"`.
        let parsed = parse_cli_args_from(&argv(&[])).expect("empty argv must parse");
        assert!(parsed.role.is_none());
    }

    #[test]
    fn role_flag_missing_value_is_an_error() {
        let err =
            parse_cli_args_from(&argv(&["--role"])).expect_err("`--role` with no value must error");
        assert!(err.contains("--role"), "error must mention the flag: {err}");
    }

    #[test]
    fn role_flag_empty_value_is_an_error() {
        // An explicit empty string as the role name is a user mistake
        // we catch at the binary rather than forwarding as a "role not
        // found" error from the config layer — closer to the operator,
        // clearer message.
        let err = parse_cli_args_from(&argv(&["--role", ""])).expect_err("`--role ''` must error");
        assert!(
            err.contains("non-empty"),
            "error must call out non-empty: {err}"
        );
    }

    #[test]
    fn role_flag_combines_with_channel_flag() {
        // `--role` and `--channel` are orthogonal and must compose.
        let parsed = parse_cli_args_from(&argv(&["--channel", "telegram", "--role", "coder"]))
            .expect("orthogonal flags must compose");
        assert_eq!(parsed.channel, ChannelKind::Telegram);
        assert_eq!(parsed.role.as_deref(), Some("coder"));
    }

    #[test]
    fn channel_telegram_receives_no_shell_exec() {
        // The binary's single-match gate must return `None` for
        // the Telegram (SemiTrusted) branch. If this test ever
        // fails, it means `shell.exec` has leaked into a
        // SemiTrusted registry at registration time — which
        // would bypass the strictness Phase 11 Task 3 requires
        // (no mention in audit chains, not even as denials).
        let scratch = Scratch::new();
        let result = build_shell_exec_for_channel(
            ChannelKind::Telegram,
            &scratch.dir,
            std::sync::Arc::new(aivyx_core::sensitive_paths::SensitivePolicy::disabled()),
            // Telegram never reaches the confiner-construction branch
            // (it returns `None` before that code runs) — the value is
            // irrelevant to what this test proves; the default options
            // match production's default posture.
            aivyx_core::ConfineOptions::new(),
            Vec::new(),
            false,
            false,
        )
        .expect("telegram branch must not error — it's a no-op");
        assert!(
            result.is_none(),
            "Telegram channel must NOT receive shell.exec; \
             this is the registration-time gate"
        );
    }

    // -----------------------------------------------------------------
    // Phase 100 task 5 — registration-time gate for `fs.delete`.
    //
    // Symmetric with the `shell.exec` gate tests above: destructive
    // `fs.delete` is registered for `Local` (Trusted) only and is
    // absent from a `Telegram` (SemiTrusted) dispatch registry.
    // -----------------------------------------------------------------

    #[test]
    fn channel_local_receives_fs_delete() {
        let scratch = Scratch::new();
        let result = build_fs_delete_for_channel(
            ChannelKind::Local,
            &scratch.dir,
            false,
            &std::sync::Arc::new(aivyx_core::sensitive_paths::SensitivePolicy::disabled()),
        )
        .expect("local branch must build fs.delete cleanly");
        let (tool, scope) = result.expect("local must receive fs.delete");
        assert_eq!(tool.name(), "fs.delete");
        assert_eq!(scope.base(), "fs.delete");
        let qualifier = scope.qualifier().expect("scope must be qualified");
        assert!(
            qualifier.ends_with("/**"),
            "fs.delete scope must end with `/**`, got {qualifier}"
        );
    }

    #[test]
    fn channel_telegram_receives_no_fs_delete() {
        // `fs.delete` is destructive — the SemiTrusted (Telegram)
        // branch must return `None` so the tool is absent from the
        // dispatch registry entirely, the same registration-time
        // strictness `shell.exec` gets. PHASE_100.md Q3.
        let scratch = Scratch::new();
        let result = build_fs_delete_for_channel(
            ChannelKind::Telegram,
            &scratch.dir,
            false,
            &std::sync::Arc::new(aivyx_core::sensitive_paths::SensitivePolicy::disabled()),
        )
        .expect("telegram branch must not error — it's a no-op");
        assert!(
            result.is_none(),
            "Telegram channel must NOT receive fs.delete"
        );
    }

    // -----------------------------------------------------------------
    // Phase 102 — `aivyx-pa tool-programs` subcommand parse tests.
    // -----------------------------------------------------------------

    #[test]
    fn tools_subcommand_parses_with_no_window() {
        let parsed = parse_cli_args_from(&argv(&["tools"])).expect("`tools` must parse");
        assert!(matches!(parsed.mode, CliMode::Tools { window_secs: None }));
    }

    #[test]
    fn tools_window_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["tools", "--window", "3600"]))
            .expect("`tools --window 3600` must parse");
        assert!(matches!(
            parsed.mode,
            CliMode::Tools {
                window_secs: Some(3600)
            }
        ));
    }

    #[test]
    fn tools_window_zero_is_an_error() {
        let err = parse_cli_args_from(&argv(&["tools", "--window", "0"]))
            .expect_err("`tools --window 0` must error");
        assert!(
            err.contains("--window"),
            "error must mention the flag: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 103 — `aivyx-pa tool init` parse tests.
    // -----------------------------------------------------------------

    #[test]
    fn tool_init_subcommand_parses() {
        let parsed = parse_cli_args_from(&argv(&["tool", "init", "/tmp/x"]))
            .expect("`tool init /tmp/x` must parse");
        match parsed.mode {
            CliMode::Tool(ToolSubcommand::Init { path, force }) => {
                assert_eq!(path, PathBuf::from("/tmp/x"));
                assert!(!force);
            }
            other => panic!("expected Tool(Init), got {other:?}"),
        }
    }

    #[test]
    fn tool_init_force_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["tool", "init", "/tmp/x", "--force"]))
            .expect("`tool init ... --force` must parse");
        match parsed.mode {
            CliMode::Tool(ToolSubcommand::Init { force, .. }) => {
                assert!(force);
            }
            other => panic!("expected Tool(Init), got {other:?}"),
        }
    }

    #[test]
    fn tool_init_missing_path_is_error() {
        let err = parse_cli_args_from(&argv(&["tool", "init"]))
            .expect_err("`tool init` with no path must error");
        assert!(err.contains("path"), "got: {err}");
    }

    #[test]
    fn tool_with_no_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["tool"])).expect_err("`tool` alone must error");
        assert!(err.contains("subcommand"), "got: {err}");
    }

    #[test]
    fn tool_unknown_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["tool", "doesnotexist"]))
            .expect_err("unknown `tool` subcommand must error");
        assert!(err.contains("doesnotexist"), "got: {err}");
    }

    // -----------------------------------------------------------------
    // Phase 105 — `aivyx-pa audit export` parse tests.
    // -----------------------------------------------------------------

    #[test]
    fn audit_export_bare_parses() {
        let parsed =
            parse_cli_args_from(&argv(&["audit", "export"])).expect("`audit export` must parse");
        assert!(matches!(
            parsed.mode,
            CliMode::Audit(AuditSubcommand::Export {
                from: None,
                limit: None,
                event_type: None,
            })
        ));
    }

    /// R26: `--event-type` takes snake_case; the CamelCase label still works,
    /// and both select the same filter.
    #[test]
    fn audit_export_event_type_takes_both_spellings() {
        for value in ["tool_call", "ToolCall"] {
            let parsed = parse_cli_args_from(&argv(&["audit", "export", "--event-type", value]))
                .expect("must parse");
            match parsed.mode {
                CliMode::Audit(AuditSubcommand::Export { event_type, .. }) => {
                    assert_eq!(event_type.as_deref(), Some("ToolCall"), "{value}");
                }
                other => panic!("expected Audit(Export), got {other:?}"),
            }
        }
        let err = parse_cli_args_from(&argv(&["audit", "export", "--event-type", "toolcall"]))
            .expect_err("unknown");
        assert!(err.contains("tool_call, scope_denied"), "{err}");
    }

    #[test]
    fn audit_export_from_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["audit", "export", "--from", "42"]))
            .expect("`audit export --from 42` must parse");
        match parsed.mode {
            CliMode::Audit(AuditSubcommand::Export { from, limit, .. }) => {
                assert_eq!(from, Some(42));
                assert_eq!(limit, None);
            }
            other => panic!("expected Audit(Export), got {other:?}"),
        }
    }

    #[test]
    fn audit_export_limit_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["audit", "export", "--limit", "100"]))
            .expect("`audit export --limit 100` must parse");
        match parsed.mode {
            CliMode::Audit(AuditSubcommand::Export { from, limit, .. }) => {
                assert_eq!(from, None);
                assert_eq!(limit, Some(100));
            }
            other => panic!("expected Audit(Export), got {other:?}"),
        }
    }

    #[test]
    fn audit_export_both_flags_parse_in_either_order() {
        let parsed =
            parse_cli_args_from(&argv(&["audit", "export", "--from", "7", "--limit", "13"]))
                .expect("`audit export --from 7 --limit 13` must parse");
        match parsed.mode {
            CliMode::Audit(AuditSubcommand::Export { from, limit, .. }) => {
                assert_eq!(from, Some(7));
                assert_eq!(limit, Some(13));
            }
            other => panic!("expected Audit(Export), got {other:?}"),
        }

        let parsed =
            parse_cli_args_from(&argv(&["audit", "export", "--limit", "13", "--from", "7"]))
                .expect("flag order must not matter");
        assert!(matches!(
            parsed.mode,
            CliMode::Audit(AuditSubcommand::Export {
                from: Some(7),
                limit: Some(13),
                event_type: None,
            })
        ));
    }

    #[test]
    fn audit_export_invalid_from_is_error() {
        let err = parse_cli_args_from(&argv(&["audit", "export", "--from", "notanumber"]))
            .expect_err("non-integer `--from` must error at parse time");
        assert!(err.contains("--from"), "got: {err}");
    }

    #[test]
    fn audit_export_zero_limit_is_error() {
        // `--limit 0` would emit zero entries — almost certainly
        // operator error. Reject with a hint to omit the flag.
        let err = parse_cli_args_from(&argv(&["audit", "export", "--limit", "0"]))
            .expect_err("`--limit 0` must error");
        assert!(err.contains("--limit"), "got: {err}");
    }

    #[test]
    fn audit_with_no_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["audit"])).expect_err("`audit` alone must error");
        assert!(err.contains("subcommand"), "got: {err}");
    }

    #[test]
    fn audit_unknown_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["audit", "doesnotexist"]))
            .expect_err("unknown `audit` subcommand must error");
        assert!(err.contains("doesnotexist"), "got: {err}");
    }

    // -----------------------------------------------------------------
    // Phase 106 — `aivyx-pa mcp recipes` parse tests.
    // -----------------------------------------------------------------

    #[test]
    fn mcp_recipes_bare_parses() {
        let parsed =
            parse_cli_args_from(&argv(&["mcp", "recipes"])).expect("`mcp recipes` must parse");
        assert!(matches!(
            parsed.mode,
            CliMode::Mcp(McpSubcommand::Recipes { name: None })
        ));
    }

    // Chapter Conduit (CD.3/CD.4) — `aivyx-pa mcp status` parse + snapshot.

    #[test]
    fn mcp_status_subcommand_parses() {
        let parsed =
            parse_cli_args_from(&argv(&["mcp", "status"])).expect("`mcp status` must parse");
        assert!(matches!(parsed.mode, CliMode::Mcp(McpSubcommand::Status)));
    }

    #[test]
    fn mcp_status_rejects_extra_arg() {
        let err = parse_cli_args_from(&argv(&["mcp", "status", "extra"]))
            .expect_err("`mcp status extra` must error");
        assert!(err.contains("status"), "got: {err}");
    }

    // (The snapshot serde round-trip is covered by
    // `aivyx_channel::mcp_status::tests::snapshot_write_read_and_absent`,
    // the shared home the types moved to in Chapter Lantern LN.1.)

    #[test]
    fn format_stderr_tail_caps_to_five_lines() {
        let lines: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
        let out = format_stderr_tail(&lines);
        assert_eq!(out.matches("\n      ").count(), 5, "shows the last 5 lines");
        assert!(out.contains("line 19") && !out.contains("line 14"));
        assert!(format_stderr_tail(&[]).is_empty());
    }

    #[test]
    fn mcp_recipes_with_name_parses() {
        let parsed = parse_cli_args_from(&argv(&["mcp", "recipes", "filesystem"]))
            .expect("`mcp recipes filesystem` must parse");
        match parsed.mode {
            CliMode::Mcp(McpSubcommand::Recipes { name }) => {
                assert_eq!(name.as_deref(), Some("filesystem"));
            }
            other => panic!("expected Mcp(Recipes), got {other:?}"),
        }
    }

    #[test]
    fn mcp_recipes_flag_in_name_position_is_error() {
        // A `--foo`-shaped token where a recipe name belongs
        // is rejected at parse time so a future flag is not
        // silently consumed as a recipe name.
        let err = parse_cli_args_from(&argv(&["mcp", "recipes", "--force"]))
            .expect_err("flag in name position must error");
        assert!(err.contains("--force"), "got: {err}");
    }

    #[test]
    fn mcp_recipes_extra_argument_is_error() {
        let err = parse_cli_args_from(&argv(&["mcp", "recipes", "filesystem", "junk"]))
            .expect_err("trailing extra arg must error");
        assert!(err.contains("junk"), "got: {err}");
    }

    #[test]
    fn mcp_with_no_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["mcp"])).expect_err("`mcp` alone must error");
        assert!(err.contains("subcommand"), "got: {err}");
    }

    #[test]
    fn mcp_unknown_subcommand_is_error() {
        let err = parse_cli_args_from(&argv(&["mcp", "doesnotexist"]))
            .expect_err("unknown `mcp` subcommand must error");
        assert!(err.contains("doesnotexist"), "got: {err}");
    }

    // -----------------------------------------------------------------
    // Phase 12 Task 2 — registration-time gate for `web.fetch`.
    //
    // These are the symmetric counterparts to the `shell.exec` gate
    // tests above. The property Phase 12 pins: `web.fetch` is
    // registered for BOTH `Local` (Trusted) and `Telegram`
    // (SemiTrusted) channels. If a future refactor accidentally
    // restricts the tool to one tier, these tests break loudly.
    // -----------------------------------------------------------------

    #[test]
    fn channel_local_receives_web_fetch() {
        let tool = build_web_fetch_for_channel(ChannelKind::Local, false)
            .expect("local branch must build web.fetch cleanly");
        assert_eq!(tool.name(), "web.fetch");
    }

    #[test]
    fn channel_telegram_receives_web_fetch() {
        // The opposite property from shell.exec: Telegram MUST
        // receive web.fetch. Network reads are inside the
        // SemiTrusted default ceiling and a researcher agent
        // attached to Telegram should be able to fetch URLs.
        // If this test ever fails, it means web.fetch has been
        // accidentally restricted to Trusted-only — which
        // would silently regress the Phase 12 "Telegram
        // researcher can fetch" goal.
        let tool = build_web_fetch_for_channel(ChannelKind::Telegram, false)
            .expect("telegram branch must build web.fetch cleanly");
        assert_eq!(tool.name(), "web.fetch");
    }

    #[test]
    fn channels_receive_web_extract() {
        // Chapter Forge (FG.4) — `web.extract` reuses the `net.fetch`
        // scope, so it registers for BOTH tiers exactly like
        // `web.fetch`. If this regresses to Trusted-only, a Telegram
        // researcher that can fetch a page could no longer read it.
        for kind in [ChannelKind::Local, ChannelKind::Telegram] {
            let tool = build_web_extract_for_channel(kind, false)
                .expect("web.extract must build for both channel kinds");
            assert_eq!(tool.name(), "web.extract");
        }
    }

    // -----------------------------------------------------------------
    // Phase 37 Task 3 — registration-time gate for `web.post`.
    //
    // `web.post` is registered for both channel kinds (like
    // `web.fetch`), but is Trusted-only by ceiling — the tool
    // will be present in the registry for SemiTrusted channels,
    // but the capability intersection against CEILING_SEMITRUSTED
    // (which lacks `net.post`) prevents its use there.
    // -----------------------------------------------------------------

    #[test]
    fn channel_local_receives_web_post() {
        let tool = build_web_post_for_channel(ChannelKind::Local, false)
            .expect("local branch must build web.post cleanly");
        assert_eq!(tool.name(), "web.post");
    }

    #[test]
    fn channel_telegram_receives_web_post() {
        let tool = build_web_post_for_channel(ChannelKind::Telegram, false)
            .expect("telegram branch must build web.post cleanly");
        assert_eq!(tool.name(), "web.post");
    }

    // ================================================================
    // Phase 13 Task 2 — `assemble_role_envelope` regression tests
    // ================================================================
    //
    // These tests pin the leaf-to-root inheritance walk + the
    // empty-level floor substitution rule. They build `Role`
    // fixtures by hand (the `Role` struct is `pub` with `pub`
    // fields per `aivyx-config`'s
    // `role_struct_is_constructible_and_matchable_from_outside`
    // test) so they exercise the assembly fn without booting any
    // of the rest of `run()`'s startup machinery.

    use aivyx_config::{FieldSource, Sourced, ToolAllowlist};

    /// Build a minimal `Role` fixture with the given name,
    /// declared scopes, and parent. Other fields land at their
    /// default-source values — they are not load-bearing for
    /// envelope assembly tests.
    fn make_role(name: &str, scopes: Vec<&str>, parent: Option<&str>) -> Role {
        Role {
            name: Sourced::new(name.to_string(), FieldSource::Default),
            system_prompt: Sourced::new(String::new(), FieldSource::Default),
            tool_allowlist: Sourced::new(ToolAllowlist::AllowAll, FieldSource::Default),
            memory_topic_prefix: Sourced::new(None, FieldSource::Default),
            capability_scopes: Sourced::new(
                scopes
                    .into_iter()
                    .map(|s| Scope::parse(s).unwrap_or_else(|| panic!("bad scope: {s}")))
                    .collect(),
                FieldSource::Default,
            ),
            trust_ceiling: Sourced::new(aivyx_capability::TrustTier::Trusted, FieldSource::Default),
            parent_role: Sourced::new(parent.map(String::from), FieldSource::Default),
        }
    }

    fn floor() -> Vec<Scope> {
        vec![
            Scope::parse("memory.read").unwrap(),
            Scope::parse("memory.write").unwrap(),
            Scope::parse("net.fetch").unwrap(),
        ]
    }

    /// A role that declares one capability scope and has no
    /// parent runs with exactly that scope and **bypasses the
    /// floor entirely**. This is the core P9 promise: declare
    /// what you want, get what you declared.
    #[test]
    fn role_with_declared_scope_runs_only_that_scope_not_floor() {
        let role = make_role("solo", vec!["fs.read:/tmp/**"], None);
        let mut roles = BTreeMap::new();
        roles.insert("solo".to_string(), role.clone());

        let envelope = assemble_role_envelope(&role, &roles, &floor());
        let scope_strings: Vec<&str> = envelope.iter().map(|s| s.as_str()).collect();
        assert_eq!(scope_strings, vec!["fs.read:/tmp/**"]);
    }

    /// A role with empty `capability_scopes` and no parent runs
    /// with the backcompat floor. This is the Phase 1–10
    /// zero-config path: a synthesized `default` (or any
    /// operator-declared role with no scopes) inherits the
    /// hard-coded vector that Phase 13 Task 2 demoted from
    /// "primary code path" to "fallback for empty roles."
    #[test]
    fn empty_role_inherits_backcompat_floor_verbatim() {
        let role = make_role("empty", vec![], None);
        let mut roles = BTreeMap::new();
        roles.insert("empty".to_string(), role.clone());

        let envelope = assemble_role_envelope(&role, &roles, &floor());
        let scope_strings: Vec<&str> = envelope.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            scope_strings,
            vec!["memory.read", "memory.write", "net.fetch"]
        );
    }

    /// Pins `compute_backcompat_floor`'s exact output — every conditional
    /// grant fires, sourced generically from `tool_scope_bases` (an Ollama
    /// tool, two tools on the same MCP server, three `applications` tools,
    /// and — new — a `fs.read`-shaped entry proving the exclusion list
    /// keeps a built-in tool's own qualified scope from also being granted
    /// bare) instead of three hand-written special cases.
    #[test]
    fn compute_backcompat_floor_covers_every_conditional_grant() {
        let canonical_root = PathBuf::from("/tmp/proj");
        let tool_scope_bases: Vec<Scope> = vec![
            Scope::parse("ollama.list").unwrap(),
            Scope::parse("ollama.show").unwrap(),
            Scope::parse("ollama.pull").unwrap(),
            // Two tools on the same MCP server — must collapse to ONE
            // mcp.call:websearch:* grant, never the bare "mcp.call" base.
            Scope::parse("mcp.call:websearch:search").unwrap(),
            Scope::parse("mcp.call:websearch:fetch").unwrap(),
            Scope::parse("app.read").unwrap(),
            Scope::parse("app.control").unwrap(),
            Scope::parse("app.input").unwrap(),
            // A built-in fs tool's own required_scope is qualified, exactly
            // like the one already passed via fs_read_scope below — proves
            // the exclusion list keeps this from ALSO being granted bare.
            Scope::parse("fs.read:/tmp/proj/**").unwrap(),
            // Aivyx-Skills Part 3 — the two skill_defaults tools opt into
            // the floor (read-only over a server-side-fixed set, same
            // risk profile as skills.list). Proves the generic sweep
            // picks them up like any other opted-in tool.
            Scope::parse("skill_defaults.list").unwrap(),
            Scope::parse("skill_defaults.read").unwrap(),
            // Model routing Part 3a — routing.status/routing.explain opt
            // into the floor too (read-only views of the daemon's router).
            Scope::parse("routing.status").unwrap(),
            Scope::parse("routing.read").unwrap(),
        ];
        let floor = compute_backcompat_floor(
            Scope::parse("fs.read:/tmp/proj/**").unwrap(),
            Scope::parse("fs.write:/tmp/proj/**").unwrap(),
            Scope::parse("fs.metadata:/tmp/proj/**").unwrap(),
            &canonical_root,
            Some(Scope::parse("shell.exec:cwd:/tmp/proj/**").unwrap()),
            Some(Scope::parse("fs.delete:/tmp/proj/**").unwrap()),
            vec![
                Scope::parse("workspace:/tmp/proj/ws/**").unwrap(),
                Scope::parse("workspace:/tmp/proj/ws").unwrap(),
            ],
            &tool_scope_bases,
            true, // loop_armed
            true, // has_tool_processes
        );

        let scope_strings: Vec<&str> = floor.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            scope_strings,
            vec![
                "memory.read",
                "memory.write",
                "memory.forget",
                "memory.gc",
                "graph.read",
                "skills.list",
                "skills.invoke",
                "schedule.list",
                "schedule.create",
                "schedule.update",
                "schedule.delete",
                "reflection.propose",
                "persona.propose",
                "fs.read:/tmp/proj/**",
                "fs.write:/tmp/proj/**",
                "fs.metadata:/tmp/proj/**",
                "net.fetch",
                "net.post",
                "fs.read:/tmp/proj",
                "fs.write:/tmp/proj",
                "fs.metadata:/tmp/proj",
                "shell.exec:cwd:/tmp/proj/**",
                "shell.exec:cwd:/tmp/proj",
                "fs.delete:/tmp/proj/**",
                "fs.delete:/tmp/proj",
                "workspace:/tmp/proj/ws/**",
                "workspace:/tmp/proj/ws",
                // The generic sweep's output is a sorted set (BTreeSet),
                // deliberately alphabetical rather than tool_list's own
                // iteration order.
                "app.control",
                "app.input",
                "app.read",
                "mcp.call:websearch:*",
                "ollama.list",
                "ollama.pull",
                "ollama.show",
                "routing.read",
                "routing.status",
                "skill_defaults.list",
                "skill_defaults.read",
                "loop.next",
                "loop.complete",
                "loop.note",
                "team.run",
                "notify.dispatch",
            ]
        );
        // Explicit, redundant-on-purpose per the plan's own global
        // constraint: the bare, unqualified forms must never appear,
        // even though the exact-Vec assertion above already implies it.
        assert!(
            !scope_strings.contains(&"fs.read"),
            "fs.read must never appear bare — only the qualified forms above"
        );
        assert!(
            !scope_strings.contains(&"mcp.call"),
            "mcp.call must never appear bare — only mcp.call:<server>:* above"
        );
    }

    /// The floor with an empty `tool_scope_bases` and the loop not armed
    /// produces just the always-on base + fs/workspace grants — pins that
    /// the generic sweep and the loop gate are genuinely conditional, not
    /// accidentally always-true.
    #[test]
    fn compute_backcompat_floor_omits_grants_when_conditions_are_false() {
        let canonical_root = PathBuf::from("/tmp/proj");
        let floor = compute_backcompat_floor(
            Scope::parse("fs.read:/tmp/proj/**").unwrap(),
            Scope::parse("fs.write:/tmp/proj/**").unwrap(),
            Scope::parse("fs.metadata:/tmp/proj/**").unwrap(),
            &canonical_root,
            None,
            None,
            vec![],
            &[],
            false,
            false, // has_tool_processes
        );

        let scope_strings: Vec<&str> = floor.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            scope_strings,
            vec![
                "memory.read",
                "memory.write",
                "memory.forget",
                "memory.gc",
                "graph.read",
                "skills.list",
                "skills.invoke",
                "schedule.list",
                "schedule.create",
                "schedule.update",
                "schedule.delete",
                "reflection.propose",
                "persona.propose",
                "fs.read:/tmp/proj/**",
                "fs.write:/tmp/proj/**",
                "fs.metadata:/tmp/proj/**",
                "net.fetch",
                "net.post",
                "fs.read:/tmp/proj",
                "fs.write:/tmp/proj",
                "fs.metadata:/tmp/proj",
            ]
        );
        assert!(
            !scope_strings.contains(&"notify.dispatch"),
            "notify.dispatch must be absent when has_tool_processes is false"
        );
    }

    // ---- Task 15 — resolve_tool_scope (validate a tool process's
    // self-declared scope against operator config at registration) ------

    /// A minimal `ToolProcessConfig` with everything but `name` and
    /// `command` at defaults — the fields these tests actually vary
    /// (`scope_overrides`, `expected_scopes`) are set per-test.
    fn fake_tp_cfg() -> aivyx_config::ToolProcessConfig {
        aivyx_config::ToolProcessConfig {
            name: "test-tool-process".to_string(),
            command: "/bin/true".to_string(),
            args: vec![],
            env: vec![],
            scope_overrides: std::collections::HashMap::new(),
            expected_scopes: std::collections::HashMap::new(),
            enabled: true,
            sandbox: None,
            disable_sandbox: false,
        }
    }

    #[test]
    fn tool_registration_is_refused_when_declared_scope_is_not_covered_by_the_configured_expectation()
     {
        // Operator configured an expected_scopes ceiling of "notion.read"
        // for the "notion" tool. A substituted/malicious binary at the
        // configured `command` path declares "notion.write" instead —
        // broader/different, not a narrowing, and a different KNOWN_BASES
        // entry entirely, so it can never be covered by "notion.read".
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg
            .expected_scopes
            .insert("notion".to_string(), "notion.read".to_string());

        let result = resolve_tool_scope(&tp_cfg, "notion", "notion.write");

        assert!(
            result.is_err(),
            "a declared scope outside the configured expected_scopes ceiling must be refused, \
             got {result:?}"
        );
        let reason = result.unwrap_err();
        assert!(
            reason.contains("not covered by configured expected_scope"),
            "the logged refusal reason should name the mechanism that rejected it, got {reason:?}"
        );
    }

    #[test]
    fn tool_registration_succeeds_when_declared_scope_is_covered_by_the_configured_expectation() {
        // The legitimate case: the tool declares exactly the scope the
        // operator expected. No scope_overrides entry, so the declared
        // scope (validated, not replaced) is the effective scope.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg
            .expected_scopes
            .insert("notion".to_string(), "notion.read".to_string());

        let result = resolve_tool_scope(&tp_cfg, "notion", "notion.read");

        assert_eq!(result, Ok(Scope::parse("notion.read").unwrap()));
    }

    #[test]
    fn tool_registration_trusts_declared_scope_verbatim_when_no_expectation_is_configured() {
        // Pre-existing behavior, pinned: with neither expected_scopes nor
        // scope_overrides configured for this tool name, the declared
        // scope is adopted as-is (the residual, accepted trust boundary —
        // an operator who wants validation must configure one of the two
        // mechanisms).
        let tp_cfg = fake_tp_cfg();

        let result = resolve_tool_scope(&tp_cfg, "notion", "notion.write");

        assert_eq!(result, Ok(Scope::parse("notion.write").unwrap()));
    }

    #[test]
    fn tool_registration_still_rejects_a_scope_override_wider_than_declared() {
        // Pre-existing narrowing-only behavior, pinned: scope_overrides
        // must itself be `is_granted_by` the declared scope. An override
        // requesting something the tool never even declared needing is a
        // misconfiguration, not silently granted.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg.scope_overrides.insert(
            "fs".to_string(),
            "fs.write:/home/**".to_string(),
        );

        let result = resolve_tool_scope(&tp_cfg, "fs", "fs.write:/home/project/**");

        assert!(
            result.is_err(),
            "a scope_override wider than the declared scope must still be refused, got {result:?}"
        );
        assert!(result.unwrap_err().contains("is not narrower than declared"));
    }

    #[test]
    fn tool_registration_still_narrows_via_scope_override_when_covered_by_declared() {
        // Pre-existing narrowing behavior, pinned: a legitimate narrowing
        // override becomes the effective scope.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg.scope_overrides.insert(
            "fs".to_string(),
            "fs.write:/home/project/**".to_string(),
        );

        let result = resolve_tool_scope(&tp_cfg, "fs", "fs.write:/home/**");

        assert_eq!(
            result,
            Ok(Scope::parse("fs.write:/home/project/**").unwrap())
        );
    }

    #[test]
    fn tool_registration_applies_both_expected_scopes_and_scope_overrides_together() {
        // Both mechanisms configured: expected_scopes validates the
        // declared scope first, then scope_overrides still narrows the
        // effective result.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg
            .expected_scopes
            .insert("fs".to_string(), "fs.write".to_string());
        tp_cfg.scope_overrides.insert(
            "fs".to_string(),
            "fs.write:/home/project/**".to_string(),
        );

        let result = resolve_tool_scope(&tp_cfg, "fs", "fs.write:/home/**");

        assert_eq!(
            result,
            Ok(Scope::parse("fs.write:/home/project/**").unwrap())
        );
    }

    #[test]
    fn tool_registration_is_refused_when_tool_name_is_absent_from_a_nonempty_expected_scopes_allowlist()
     {
        // Finding 1 (Task 15 review round 2): expected_scopes must act as
        // a tool-name allowlist once configured, not just a per-name
        // scope check. Without this, a substituted binary defeats a
        // carefully configured `expected_scopes = { notion = "notion.read" }`
        // by simply registering its tool as "notion_v2" instead of
        // "notion" — a name the operator never anticipated and so could
        // never have added an entry for. Any declared scope (even a
        // narrow one) must be refused when the tool's name isn't a key
        // in a non-empty expected_scopes map.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg
            .expected_scopes
            .insert("notion".to_string(), "notion.read".to_string());

        let result = resolve_tool_scope(&tp_cfg, "notion_v2", "notion.read");

        assert!(
            result.is_err(),
            "a tool name absent from a non-empty expected_scopes allowlist must be refused, \
             got {result:?}"
        );
        let reason = result.unwrap_err();
        assert!(
            reason.contains("expected_scopes allowlist"),
            "the refusal reason should name the allowlist mechanism, got {reason:?}"
        );
    }

    #[test]
    fn tool_registration_is_refused_with_a_clear_error_when_expected_scope_is_unparseable() {
        // Finding 5 (Task 15 review round 2): an operator typo in the
        // expected_scopes config value (e.g. "notion.raed" instead of
        // "notion.read") must be surfaced as a clear refusal, not a
        // panic and not silently ignored.
        let mut tp_cfg = fake_tp_cfg();
        tp_cfg
            .expected_scopes
            .insert("notion".to_string(), "notion.raed".to_string());

        let result = resolve_tool_scope(&tp_cfg, "notion", "notion.read");

        assert!(
            result.is_err(),
            "an unparseable expected_scope value must be refused, got {result:?}"
        );
        let reason = result.unwrap_err();
        assert!(
            reason.contains("unparseable expected_scope"),
            "the refusal reason should name the unparseable value, got {reason:?}"
        );
    }

    /// A minimal fake `Tool` for testing `tool_scope_bases_for_floor`'s
    /// own filtering, without needing a real spawned tool process or MCP
    /// connection.
    struct FakeFloorTool {
        scope: &'static str,
        auto_grantable: bool,
    }

    #[async_trait::async_trait]
    impl aivyx_core::Tool for FakeFloorTool {
        fn id(&self) -> aivyx_core::ToolId {
            aivyx_core::ToolId::new()
        }
        fn name(&self) -> &str {
            "fake"
        }
        fn description(&self) -> &str {
            "fake"
        }
        fn input_schema(&self) -> &serde_json::Value {
            static SCHEMA: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
            SCHEMA.get_or_init(|| serde_json::json!({}))
        }
        fn required_scope(&self, _input: &serde_json::Value) -> Scope {
            Scope::parse(self.scope).unwrap()
        }
        async fn execute(
            &self,
            _input: serde_json::Value,
            _context: &aivyx_core::ToolContext<'_>,
        ) -> aivyx_core::ToolOutcome {
            unreachable!("not exercised by this test")
        }
        fn auto_grantable_in_backcompat_floor(&self) -> bool {
            self.auto_grantable
        }
    }

    #[test]
    fn tool_scope_bases_for_floor_excludes_tools_that_do_not_opt_in() {
        let tool_list: Vec<Arc<dyn Tool>> = vec![
            Arc::new(FakeFloorTool {
                scope: "kitchen.read",
                auto_grantable: true,
            }),
            Arc::new(FakeFloorTool {
                scope: "git.write",
                auto_grantable: false,
            }),
        ];
        let bases = tool_scope_bases_for_floor(&tool_list);
        let strings: Vec<&str> = bases.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            strings,
            vec!["kitchen.read"],
            "a tool that does not opt in must never contribute to the floor, \
             even though its scope base isn't in EXPLICIT_BASES either"
        );
    }

    #[test]
    fn tool_scope_bases_for_floor_includes_every_opted_in_tool() {
        let tool_list: Vec<Arc<dyn Tool>> = vec![
            Arc::new(FakeFloorTool {
                scope: "kitchen.read",
                auto_grantable: true,
            }),
            Arc::new(FakeFloorTool {
                scope: "ollama.list",
                auto_grantable: true,
            }),
        ];
        let bases = tool_scope_bases_for_floor(&tool_list);
        let strings: Vec<&str> = bases.iter().map(|s| s.as_str()).collect();
        assert_eq!(strings, vec!["kitchen.read", "ollama.list"]);
    }

    /// Proof that compute_backcompat_floor's own generic sweep, GIVEN a
    /// set of tool-derived scope bases, correctly flows a vertical
    /// toolkit's domain scopes through the real bind_lead_scopes so a
    /// pack's specialists keep them instead of collapsing to
    /// team.message only. This test calls compute_backcompat_floor
    /// directly with hand-picked bases, so it does NOT exercise the
    /// call-site's own auto_grantable_in_backcompat_floor filter
    /// (tool_scope_bases_for_floor_excludes_tools_that_do_not_opt_in
    /// covers that, separately, with a fake Tool). Together the two
    /// tests cover the full real pipeline: filter -> sweep -> bind.
    #[test]
    fn compute_backcompat_floor_flows_a_configured_verticals_domain_scopes_through_bind_lead_scopes()
     {
        let canonical_root = PathBuf::from("/tmp/proj");
        let tool_scope_bases: Vec<Scope> = vec![
            Scope::parse("kitchen.read").unwrap(),
            Scope::parse("kitchen.write").unwrap(),
            Scope::parse("kitchen.order.send").unwrap(),
            Scope::parse("kitchen.haccp.log").unwrap(),
        ];
        let floor = compute_backcompat_floor(
            Scope::parse("fs.read:/tmp/proj/**").unwrap(),
            Scope::parse("fs.write:/tmp/proj/**").unwrap(),
            Scope::parse("fs.metadata:/tmp/proj/**").unwrap(),
            &canonical_root,
            None,
            None,
            vec![],
            &tool_scope_bases,
            false,
            false, // has_tool_processes
        );
        let lead_scopes: Vec<String> = floor.iter().map(|s| s.as_str().to_string()).collect();

        use aivyx_team::config::{DialogueConfig, TeamConfig, TeamMember};
        let member = |name: &str, scopes: &[&str]| TeamMember {
            name: name.into(),
            role: "R".into(),
            soul: "s".into(),
            tool_allowlist: vec![],
            capability_scopes: scopes.iter().map(|s| s.to_string()).collect(),
            trust_ceiling: aivyx_capability::TrustTier::Trusted,
            model: None,
            base_url: None,
        };
        let mut config = TeamConfig {
            name: "kitchen-boh".into(),
            description: String::new(),
            lead: "aria".into(),
            members: vec![
                member(
                    "aria",
                    &[
                        "kitchen.read",
                        "kitchen.write",
                        "kitchen.order.send",
                        "kitchen.haccp.log",
                        "team.delegate",
                        "team.message",
                    ],
                ),
                member(
                    "stocktake",
                    &["kitchen.read", "kitchen.write", "team.message"],
                ),
            ],
            dialogue: DialogueConfig::default(),
        };

        aivyx_channel::team_mission_driver::bind_lead_scopes(&mut config, &lead_scopes);

        let stocktake = config
            .members
            .iter()
            .find(|m| m.name == "stocktake")
            .unwrap();
        assert!(
            stocktake
                .capability_scopes
                .contains(&"kitchen.read".to_string()),
            "the real, computed floor must carry kitchen.read through to a \
             specialist declaring it: {:?}",
            stocktake.capability_scopes
        );
        assert!(
            stocktake
                .capability_scopes
                .contains(&"kitchen.write".to_string()),
            "and kitchen.write: {:?}",
            stocktake.capability_scopes
        );
    }

    /// A child with a narrower declared scope and an empty
    /// parent runs the **intersection** of the child's
    /// declaration with the parent's substituted floor. The
    /// floor grants `memory.read` unqualified, the child
    /// declares `memory.read:topic:secrets`, and intersection
    /// keeps the narrower child scope (D4 Rule 2 — unqualified
    /// held grants any qualified needed with the same base, so
    /// the child scope is granted by the parent's floor and
    /// survives intersection). This pins that the floor
    /// substitution composes correctly with child attenuation,
    /// not just at root level.
    #[test]
    fn child_attenuates_parents_substituted_floor_at_runtime() {
        let parent = make_role("parent", vec![], None);
        let child = make_role("child", vec!["memory.read:topic:secrets"], Some("parent"));
        let mut roles = BTreeMap::new();
        roles.insert("parent".to_string(), parent);
        roles.insert("child".to_string(), child.clone());

        let envelope = assemble_role_envelope(&child, &roles, &floor());
        let scope_strings: Vec<&str> = envelope.iter().map(|s| s.as_str()).collect();
        // Intersection keeps only `memory.read:topic:secrets` —
        // the child's narrow scope is granted by the parent's
        // floor `memory.read`, and the parent's other floor
        // scopes (`memory.write`, `net.fetch`) are NOT granted
        // by the child's narrow set, so they drop out.
        assert_eq!(scope_strings, vec!["memory.read:topic:secrets"]);
    }

    /// A two-level inheritance walk where both levels declare
    /// non-empty scopes and the child's declarations are a
    /// proper subset of the parent's. Pins that
    /// `assemble_role_envelope` walks the chain and that
    /// intersection at each step preserves the child's
    /// narrower scopes intact.
    #[test]
    fn multi_level_inheritance_preserves_child_attenuation() {
        let parent = make_role("parent", vec!["fs.read", "fs.write"], None);
        let child = make_role("child", vec!["fs.read:/etc/**"], Some("parent"));
        let mut roles = BTreeMap::new();
        roles.insert("parent".to_string(), parent);
        roles.insert("child".to_string(), child.clone());

        let envelope = assemble_role_envelope(&child, &roles, &floor());
        let scope_strings: Vec<&str> = envelope.iter().map(|s| s.as_str()).collect();
        // Child declared `fs.read:/etc/**`; parent declared
        // `fs.read` (which grants the child's qualified scope
        // by D4 Rule 2) and `fs.write` (no overlap with the
        // child's set). Intersection keeps only the child's
        // narrower scope.
        assert_eq!(scope_strings, vec!["fs.read:/etc/**"]);
    }

    /// `trust_ceiling` intersection at the call site (not in
    /// `assemble_role_envelope`, which deliberately stays
    /// scope-only). A role declaring `SemiTrusted` runs with
    /// the `CEILING_SEMITRUSTED` set even on a Trusted channel
    /// — the role chooses to run more restrictively. Verified
    /// by composing the same intersection step the binary
    /// does. `Untrusted` would be the strictest test, but its
    /// ceiling is so narrow (`memory.read:scope:public:*` +
    /// `audit.read:public`) that no realistic role envelope
    /// survives it; `SemiTrusted` is the right "more
    /// restrictive than channel but still functional" demo
    /// and matches the Telegram-channel attenuation the
    /// binary does in production.
    #[test]
    fn role_declared_trust_ceiling_attenuates_envelope_below_channel_tier() {
        // A role that declares `net.fetch` (which SemiTrusted
        // tier permits) and `shell.exec` (which SemiTrusted
        // strips per the D5 ⊘ list).
        let role = Role {
            name: Sourced::new("locked".to_string(), FieldSource::Default),
            system_prompt: Sourced::new(String::new(), FieldSource::Default),
            tool_allowlist: Sourced::new(ToolAllowlist::AllowAll, FieldSource::Default),
            memory_topic_prefix: Sourced::new(None, FieldSource::Default),
            capability_scopes: Sourced::new(
                vec![
                    Scope::parse("net.fetch").unwrap(),
                    Scope::parse("shell.exec").unwrap(),
                ],
                FieldSource::Default,
            ),
            trust_ceiling: Sourced::new(
                aivyx_capability::TrustTier::SemiTrusted,
                FieldSource::Default,
            ),
            parent_role: Sourced::new(None, FieldSource::Default),
        };
        let mut roles = BTreeMap::new();
        roles.insert("locked".to_string(), role.clone());

        // Compose the same two-step assembly the binary does.
        let envelope = assemble_role_envelope(&role, &roles, &floor());
        let role_tier_ceiling = role.trust_ceiling.value.default_ceiling();
        let capabilities = envelope.intersect(role_tier_ceiling);

        // `net.fetch` survives — `CEILING_SEMITRUSTED` includes
        // network reads. `shell.exec` is stripped — SemiTrusted
        // never gets shell execution per D5. The role declared
        // `SemiTrusted` so this attenuation happens *here*, not
        // in the per-turn channel ceiling intersection.
        let scope_strings: Vec<&str> = capabilities.iter().map(|s| s.as_str()).collect();
        assert!(
            scope_strings.contains(&"net.fetch"),
            "net.fetch must survive SemiTrusted ceiling: {scope_strings:?}"
        );
        assert!(
            !scope_strings.contains(&"shell.exec"),
            "shell.exec must be stripped by SemiTrusted ceiling: {scope_strings:?}"
        );
    }

    // ----------------------------------------------------------------
    // Phase 13 Task 3 — `examples/aivyx-pa.toml` worked-case regression
    // ----------------------------------------------------------------
    //
    // These tests load the canonical worked example from
    // `examples/aivyx-pa.toml` (resolved via `CARGO_MANIFEST_DIR`) and
    // pin the runtime envelopes for each of the four declared roles.
    // The example file is a teaching artifact; these tests are the
    // mechanical guarantee that the file's claims about each role's
    // envelope are still true. If a Phase 14 capability-layer change
    // shifts the math, the test breaks loud and the operator-facing
    // doc gets updated alongside it.
    //
    // The test deliberately lives inside `aivyx.rs`'s `mod tests`
    // (not in `crates/aivyx-channel/tests/`) because
    // `assemble_role_envelope` is a binary-private free fn and Rust
    // integration tests cannot reach binary internals. Lifting the
    // fn into `aivyx-channel/src/lib.rs` would be a structural shift
    // beyond Task 3's scope; keeping the test binary-internal is the
    // smaller move and the Task 3 plan explicitly allowed "or an
    // appropriate location."

    /// Build the runtime backcompat floor the binary uses on a
    /// `Local` channel. The path-qualified `fs.read`/`fs.write`
    /// scopes mirror the production code's startup canonicalization
    /// (using `/tmp/sandbox` as a stand-in for the real
    /// `fs_root`), so the `junior_researcher` test below sees the
    /// same floor shape that a real Local-channel session would.
    fn local_channel_floor_with_sandbox(sandbox: &str) -> Vec<Scope> {
        vec![
            Scope::parse("memory.read").unwrap(),
            Scope::parse("memory.write").unwrap(),
            Scope::parse("memory.forget").unwrap(),
            Scope::parse("memory.gc").unwrap(),
            Scope::parse(&format!("fs.read:{sandbox}/**")).unwrap(),
            Scope::parse(&format!("fs.write:{sandbox}/**")).unwrap(),
            Scope::parse("net.fetch").unwrap(),
            Scope::parse("shell.exec").unwrap(),
        ]
    }

    /// Chapter N regression — `access_level = full` resolves `fs_root`
    /// to `/`, and the pre-fix grant builder `format!("{root}/**")`
    /// produced the non-matching `//**` (a `PathGlob` whose leading `//`
    /// matches no single-rooted path), silently denying every `fs.*` /
    /// `shell.exec` scope so a "full"-access agent could not touch a
    /// single file. Found live on the dogfood rig: qwen3:8b called
    /// `fs.read` correctly; the held grant was the bug. `rooted_glob`
    /// must collapse the trailing slash so `/` yields `/**`.
    #[test]
    fn rooted_glob_full_access_root_grants_child_paths() {
        use std::path::Path;
        assert_eq!(rooted_glob(Path::new("/")), "/**");
        assert_eq!(rooted_glob(Path::new("/home/jarvis")), "/home/jarvis/**");
        assert_eq!(rooted_glob(Path::new("/home/jarvis/")), "/home/jarvis/**");

        // A held grant anchored at root "/" must grant a real child path.
        let held = Scope::parse(&format!("fs.read:{}", rooted_glob(Path::new("/")))).unwrap();
        let needed = Scope::parse("fs.read:/etc/hostname").unwrap();
        assert!(
            needed.is_granted_by(&held),
            "full-access root grant `{}` must cover child fs.read",
            held.as_str()
        );

        // The pre-fix double-slash form must NOT match — documents the bug.
        let buggy = Scope::parse("fs.read://**").unwrap();
        assert!(
            !needed.is_granted_by(&buggy),
            "the buggy `//**` grant must not match a single-rooted path"
        );
    }

    /// Load `examples/aivyx-pa.toml` from the repo root. Returns the
    /// loaded `AivyxConfig` with no env vars set; the example is
    /// designed to load without secrets via `require_api_key:
    /// false`.
    fn load_example_config() -> AivyxConfig {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let example_path = PathBuf::from(manifest_dir)
            .join("..")
            .join("..")
            .join("examples")
            .join("aivyx-pa.toml");
        assert!(
            example_path.exists(),
            "examples/aivyx-pa.toml must exist at {example_path:?}"
        );
        // We need to pick *some* role for `LoadOptions` to succeed;
        // the example file declares all four roles and the active
        // role gets picked here only to satisfy the loader. Each
        // test re-resolves the role it actually wants from
        // `cfg.roles` directly.
        let opts = LoadOptions {
            toml_path: Some(example_path),
            require_api_key: false,
            require_telegram_token: false,
            require_discord_token: false,
            require_slack_tokens: false,
            role_override: Some("default".to_string()),
        };
        AivyxConfig::load_from_env_and_toml(&opts).expect("examples/aivyx-pa.toml must load cleanly")
    }

    /// `coder` declares its own attenuation of `default` and runs
    /// at `Trusted`. The example file's comment block claims the
    /// runtime envelope is exactly the seven scopes coder declared
    /// (since each is granted by `default`'s unqualified
    /// counterpart and `Trusted`'s ceiling keeps everything). This
    /// test pins that claim.
    ///
    /// Phase 14 Task 2 widened the documented set from six to
    /// seven: coder now declares `role.switch:researcher` as well,
    /// which survives intersection with `default`'s unqualified
    /// `role.switch` (Rule 2) and with CEILING_TRUSTED's
    /// unqualified `role.switch` (also Rule 2). No scope is
    /// dropped on this path — the widening is additive.
    #[test]
    fn example_aivyx_toml_coder_envelope_matches_documented_set() {
        let cfg = load_example_config();
        let coder = cfg.roles.get("coder").expect("coder role declared");
        let floor = local_channel_floor_with_sandbox("/tmp/sandbox");

        let envelope = assemble_role_envelope(coder, &cfg.roles, &floor);
        let role_tier_ceiling = coder.trust_ceiling.value.default_ceiling();
        let effective = envelope.intersect(role_tier_ceiling);

        let mut got: Vec<&str> = effective.iter().map(|s| s.as_str()).collect();
        got.sort();
        let mut expected = vec![
            "fs.read",
            "fs.write",
            "memory.read",
            "memory.write",
            "memory.forget",
            "shell.exec",
            "role.switch:researcher",
        ];
        expected.sort();
        assert_eq!(
            got, expected,
            "coder runtime envelope (after role-tier intersection at Trusted) \
             must be exactly the documented seven scopes, including \
             role.switch:researcher from Phase 14 Task 2"
        );
    }

    /// `researcher` attenuates `default` differently — drops
    /// `fs.write` and `shell.exec`, narrows `net.fetch` to a URL
    /// prefix — and runs at `Trusted` (deliberately, so `fs.read`
    /// and `memory.forget` survive the ceiling intersection;
    /// CEILING_SEMITRUSTED omits the unqualified `fs.read` and
    /// `memory.forget` rows by design and would strip them). The
    /// envelope is `researcher_declared ∩ default_declared ∩
    /// CEILING_TRUSTED`, which under D4 reduces to exactly what
    /// `researcher` declared.
    #[test]
    fn example_aivyx_toml_researcher_envelope_matches_documented_set() {
        let cfg = load_example_config();
        let researcher = cfg
            .roles
            .get("researcher")
            .expect("researcher role declared");
        let floor = local_channel_floor_with_sandbox("/tmp/sandbox");

        let envelope = assemble_role_envelope(researcher, &cfg.roles, &floor);
        let role_tier_ceiling = researcher.trust_ceiling.value.default_ceiling();
        let effective = envelope.intersect(role_tier_ceiling);

        let mut got: Vec<&str> = effective.iter().map(|s| s.as_str()).collect();
        got.sort();
        let mut expected = vec![
            "fs.read",
            "memory.read",
            "memory.write",
            "memory.forget",
            "net.fetch:url-prefix:https://httpbin.org/",
            "role.switch:junior_researcher",
        ];
        expected.sort();
        assert_eq!(
            got, expected,
            "researcher runtime envelope (after Trusted ceiling) must be \
             exactly the documented six scopes — includes \
             role.switch:junior_researcher added in Phase 33"
        );
    }

    /// `junior_researcher` is the **empty-child surprise** case.
    /// Its `capability_scopes` is `[]`, so the assembler
    /// substitutes the binary's backcompat floor for that level.
    /// The envelope is then `floor ∩ researcher_declared ∩
    /// default_declared ∩ CEILING_TRUSTED`. Crucially, the
    /// floor's path-qualified `fs.read:<sandbox>/**` is what
    /// makes it through, NOT `researcher`'s unqualified `fs.read`
    /// (because Rule 4 forbids qualified-held from granting
    /// unqualified-needed). Likewise `floor.net.fetch`
    /// (unqualified) gets dropped because `researcher`'s
    /// qualified URL-prefix scope cannot grant it back, but
    /// `researcher`'s qualified URL-prefix scope itself survives
    /// (granted by `floor.net.fetch` via Rule 2). The Trusted
    /// ceiling then keeps everything that survived intersection.
    ///
    /// This is the entire point of the example file: a config
    /// that *looks* like simple inheritance silently produces a
    /// runtime envelope shaped by the backcompat floor, not the
    /// declared parent. The test pins the behavior so future
    /// refactors of either the floor shape or the assembler walk
    /// trigger a loud failure here, with the example-file
    /// docstring as the natural place to update the operator-
    /// facing explanation.
    #[test]
    fn example_aivyx_toml_junior_researcher_envelope_demonstrates_floor_substitution() {
        let cfg = load_example_config();
        let junior = cfg
            .roles
            .get("junior_researcher")
            .expect("junior_researcher role declared");
        let floor = local_channel_floor_with_sandbox("/tmp/sandbox");

        let envelope = assemble_role_envelope(junior, &cfg.roles, &floor);
        let role_tier_ceiling = junior.trust_ceiling.value.default_ceiling();
        let effective = envelope.intersect(role_tier_ceiling);

        let mut got: Vec<&str> = effective.iter().map(|s| s.as_str()).collect();
        got.sort();
        let mut expected = vec![
            "fs.read:/tmp/sandbox/**",
            "memory.read",
            "memory.write",
            "memory.forget",
            "net.fetch:url-prefix:https://httpbin.org/",
        ];
        expected.sort();
        assert_eq!(
            got, expected,
            "junior_researcher runtime envelope demonstrates the \
             backcompat-floor substitution: path-qualified fs.read survives, \
             researcher's unqualified fs.read does NOT, the qualified \
             net.fetch URL-prefix survives but the floor's unqualified \
             net.fetch does NOT, and shell.exec is gone (not in \
             researcher's declared set)"
        );

        // Also pin the divergence from `researcher`'s envelope to
        // make the surprise mechanically visible: the two roles
        // produce *different* runtime sets, even though
        // junior_researcher declared an empty `capability_scopes`
        // and an operator's mental model would expect them
        // identical. The specific diff: junior has
        // `fs.read:/tmp/sandbox/**` (path-qualified); researcher
        // has `fs.read` (unqualified). Same base, same tier
        // ceiling, but different envelopes — entirely because the
        // floor was substituted in for junior's empty level.
        let researcher = cfg
            .roles
            .get("researcher")
            .expect("researcher role declared");
        let researcher_envelope = assemble_role_envelope(researcher, &cfg.roles, &floor)
            .intersect(researcher.trust_ceiling.value.default_ceiling());
        let mut researcher_strs: Vec<&str> =
            researcher_envelope.iter().map(|s| s.as_str()).collect();
        researcher_strs.sort();
        assert_ne!(
            got, researcher_strs,
            "junior_researcher and researcher must produce DIFFERENT runtime \
             envelopes: that divergence is the empty-child surprise the \
             example file documents (junior gets fs.read path-qualified by \
             the floor; researcher keeps it unqualified)"
        );
    }

    // ----------------------------------------------------------------
    // Phase 13 Task 4 — `--print-role` flag tests
    // ----------------------------------------------------------------
    //
    // Two layers: parse-time tests (mirror the existing `role_flag_*`
    // tests in shape) and functional tests that drive
    // `render_role_envelope` against `examples/aivyx-pa.toml` and assert
    // that the rendered string contains the load-bearing teaching
    // strings the operator needs to see.
    //
    // The rendered output is asserted *by content*, not by
    // byte-for-byte match, because the floor's path-qualified scopes
    // depend on whether `/tmp/sandbox` happens to exist on the test
    // host (it usually does not, so the rendering uses the
    // as-written path with a footnote — and the footnote is itself
    // one of the things we assert is present).

    #[test]
    fn print_role_flag_parses_into_cli_args() {
        let parsed = parse_cli_args_from(&argv(&["--print-role", "junior_researcher"]))
            .expect("`--print-role junior_researcher` must parse");
        assert_eq!(parsed.mode, CliMode::PrintRole("junior_researcher".into()));
    }

    #[test]
    fn print_role_flag_missing_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--print-role"]))
            .expect_err("`--print-role` with no value must error");
        assert!(
            err.contains("--print-role"),
            "error must mention the flag: {err}"
        );
    }

    #[test]
    fn print_role_flag_empty_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--print-role", ""]))
            .expect_err("`--print-role ''` must error");
        assert!(
            err.contains("non-empty"),
            "error must call out non-empty: {err}"
        );
    }

    // ----------------------------------------------------------------
    // 2.3.3 — the store-lock message names the fix for the command run
    // ----------------------------------------------------------------

    #[test]
    fn store_lock_message_for_an_offline_command_says_to_stop_the_daemon() {
        // 2026-12-18 NAS trial: `audit export` with the daemon up was told
        // to send turns with `--headless`, which can't export anything.
        let msg = store_lock_message(std::path::Path::new("/s/store.redb"), Some("audit export"));
        assert!(msg.contains("`aivyx-pa audit export`"), "{msg}");
        assert!(msg.contains("aivyx-pa daemon stop"), "{msg}");
        assert!(!msg.contains("--headless"), "{msg}");
    }

    #[test]
    fn store_lock_message_for_a_turn_points_at_headless() {
        let msg = store_lock_message(std::path::Path::new("/s/store.redb"), None);
        assert!(msg.contains("--headless"), "{msg}");
        assert!(msg.contains("aivyx-pa daemon stop"), "{msg}");
    }

    // ----------------------------------------------------------------
    // Chapter H follow-on — `--headless "<task>"` flag tests
    // ----------------------------------------------------------------

    #[test]
    fn headless_flag_parses_the_task_into_cli_args() {
        let parsed = parse_cli_args_from(&argv(&["--headless", "summarize the inbox"]))
            .expect("`--headless \"summarize the inbox\"` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Headless(Some("summarize the inbox".into()))
        );
    }

    #[test]
    fn headless_flag_without_a_task_is_the_stdin_session_mode() {
        // Chapter Wire — bare `--headless` parses to the piped-stdin
        // multi-turn session (the TTY guard lives at run time, where
        // stdin's nature is knowable).
        let parsed =
            parse_cli_args_from(&argv(&["--headless"])).expect("bare `--headless` must parse");
        assert_eq!(parsed.mode, CliMode::Headless(None));
    }

    #[test]
    fn headless_flag_empty_task_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--headless", "   "]))
            .expect_err("`--headless` with a blank task must error");
        assert!(
            err.contains("non-empty"),
            "error must call out non-empty: {err}"
        );
    }

    #[test]
    fn headless_flag_rejects_an_unquoted_multi_word_task() {
        // The task is a single argument — an unquoted multi-word task
        // arrives as extra args and must be rejected with a clear hint,
        // not silently truncated to the first word.
        let err = parse_cli_args_from(&argv(&["--headless", "summarize", "the", "inbox"]))
            .expect_err("unquoted multi-word task must error");
        assert!(
            err.contains("single quoted task"),
            "error must explain the single-arg requirement: {err}"
        );
    }

    #[test]
    fn print_role_and_verify_only_are_mutually_exclusive() {
        let err = parse_cli_args_from(&argv(&["--verify-only", "--print-role", "coder"]))
            .expect_err("--verify-only + --print-role must error");
        assert!(
            err.contains("mutually exclusive"),
            "error must call out mutual exclusion: {err}"
        );
    }

    #[test]
    fn print_role_composes_with_channel_flag() {
        // `--print-role` and `--channel` are orthogonal — the
        // channel determines which floor gets rendered.
        let parsed = parse_cli_args_from(&argv(&[
            "--channel",
            "telegram",
            "--print-role",
            "researcher",
        ]))
        .expect("orthogonal flags must compose");
        assert_eq!(parsed.channel, ChannelKind::Telegram);
        assert_eq!(parsed.mode, CliMode::PrintRole("researcher".into()));
    }

    // -----------------------------------------------------------------
    // Phase 17 Task 3 — `daemon run` subcommand parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn daemon_run_parses_to_daemon_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["daemon", "run"])).expect("`daemon run` must parse");
        assert_eq!(parsed.mode, CliMode::DaemonRun);
    }

    #[test]
    fn daemon_without_run_is_an_error() {
        let err = parse_cli_args_from(&argv(&["daemon"])).expect_err("`daemon` alone must error");
        assert!(
            err.contains("daemon run"),
            "error must suggest `daemon run`: {err}"
        );
    }

    #[test]
    fn daemon_run_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["daemon", "run", "--verbose"]))
            .expect_err("`daemon run --verbose` must error");
        assert!(
            err.contains("unrecognized"),
            "error must mention unrecognized: {err}"
        );
    }

    #[test]
    fn daemon_run_is_not_combinable_with_channel_flag() {
        let err = parse_cli_args_from(&argv(&["--channel", "telegram", "daemon", "run"]));
        assert!(err.is_err(), "`--channel telegram daemon run` must error");
    }

    // -----------------------------------------------------------------
    // Phase 20 Task 2 — `daemon status` and `daemon stop` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn daemon_status_parses_to_daemon_status_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["daemon", "status"])).expect("`daemon status` must parse");
        assert_eq!(parsed.mode, CliMode::DaemonStatus);
    }

    #[test]
    fn daemon_stop_parses_to_daemon_stop_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["daemon", "stop"])).expect("`daemon stop` must parse");
        assert_eq!(parsed.mode, CliMode::DaemonStop);
    }

    #[test]
    fn daemon_install_parses_with_defaults() {
        let parsed = parse_cli_args_from(&argv(&["daemon", "install"]))
            .expect("`daemon install` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::DaemonInstall {
                web_ui: false,
                start: true
            }
        );
    }

    #[test]
    fn daemon_install_parses_web_ui_and_no_start_flags() {
        let parsed = parse_cli_args_from(&argv(&["daemon", "install", "--studio", "--no-start"]))
            .expect("`daemon install --studio --no-start` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::DaemonInstall {
                web_ui: true,
                start: false
            }
        );
    }

    #[test]
    fn daemon_install_rejects_unknown_flag() {
        let err = parse_cli_args_from(&argv(&["daemon", "install", "--bogus"]))
            .expect_err("an unknown install flag must error");
        assert!(
            err.contains("unrecognized"),
            "error must mention unrecognized: {err}"
        );
    }

    #[test]
    fn daemon_uninstall_parses_and_rejects_args() {
        let parsed = parse_cli_args_from(&argv(&["daemon", "uninstall"]))
            .expect("`daemon uninstall` must parse");
        assert_eq!(parsed.mode, CliMode::DaemonUninstall);
        assert!(
            parse_cli_args_from(&argv(&["daemon", "uninstall", "x"])).is_err(),
            "`daemon uninstall` takes no args"
        );
    }

    #[test]
    fn daemon_status_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["daemon", "status", "--verbose"]))
            .expect_err("`daemon status --verbose` must error");
        assert!(
            err.contains("unrecognized"),
            "error must mention unrecognized: {err}"
        );
    }

    #[test]
    fn daemon_stop_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["daemon", "stop", "--force"]))
            .expect_err("`daemon stop --force` must error");
        assert!(
            err.contains("unrecognized"),
            "error must mention unrecognized: {err}"
        );
    }

    #[test]
    fn daemon_unknown_subcommand_is_an_error() {
        // Spec A3 — the inline "Supported: daemon run, ..." list is gone;
        // the error now points at `--help` instead (see help::COMMANDS).
        let err = parse_cli_args_from(&argv(&["daemon", "restart"]))
            .expect_err("`daemon restart` must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 20 Task 4 — `--no-daemon` flag parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn no_daemon_flag_sets_no_daemon_true() {
        let parsed =
            parse_cli_args_from(&argv(&["--no-daemon"])).expect("`--no-daemon` must parse");
        assert!(parsed.no_daemon, "no_daemon must be true");
        assert_eq!(parsed.mode, CliMode::Session);
    }

    #[test]
    fn no_daemon_combines_with_channel_and_role() {
        let parsed = parse_cli_args_from(&argv(&[
            "--no-daemon",
            "--channel",
            "telegram",
            "--role",
            "coder",
        ]))
        .expect("orthogonal flags must compose");
        assert!(parsed.no_daemon);
        assert_eq!(parsed.channel, ChannelKind::Telegram);
        assert_eq!(parsed.role.as_deref(), Some("coder"));
    }

    #[test]
    fn no_daemon_with_verify_only_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--no-daemon", "--verify-only"]))
            .expect_err("`--no-daemon --verify-only` must error");
        assert!(
            err.contains("--no-daemon"),
            "error must mention flag: {err}"
        );
    }

    #[test]
    fn no_daemon_with_print_role_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--no-daemon", "--print-role", "coder"]))
            .expect_err("`--no-daemon --print-role` must error");
        assert!(
            err.contains("--no-daemon"),
            "error must mention flag: {err}"
        );
    }

    #[test]
    fn default_args_have_no_daemon_false() {
        let parsed = parse_cli_args_from(&argv(&[])).expect("empty argv must parse");
        assert!(!parsed.no_daemon, "no_daemon must default to false");
    }

    // -----------------------------------------------------------------
    // Phase 24 Task 5 — `--mcp` flag parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn mcp_server_flag_parses_name_and_command() {
        let parsed = parse_cli_args_from(&argv(&["--mcp", "github:npx"]))
            .expect("`--mcp github:npx` must parse");
        assert_eq!(parsed.mcp_servers.len(), 1);
        assert_eq!(parsed.mcp_servers[0].name, "github");
        assert_eq!(parsed.mcp_servers[0].command, "npx");
        assert!(parsed.mcp_servers[0].args.is_empty());
    }

    #[test]
    fn mcp_server_flag_parses_with_args() {
        let parsed = parse_cli_args_from(&argv(&[
            "--mcp",
            "github:npx:-y,@modelcontextprotocol/server-github",
        ]))
        .expect("--mcp with args must parse");
        assert_eq!(parsed.mcp_servers[0].name, "github");
        assert_eq!(parsed.mcp_servers[0].command, "npx");
        assert_eq!(
            parsed.mcp_servers[0].args,
            vec!["-y", "@modelcontextprotocol/server-github"]
        );
    }

    #[test]
    fn mcp_server_flag_repeatable() {
        let parsed = parse_cli_args_from(&argv(&[
            "--mcp",
            "a:cmd-a",
            "--mcp-server", // the deprecated spelling still works (R20)
            "b:cmd-b:arg1,arg2",
        ]))
        .expect("repeated --mcp must parse");
        assert_eq!(parsed.mcp_servers.len(), 2);
        assert_eq!(parsed.mcp_servers[0].name, "a");
        assert_eq!(parsed.mcp_servers[1].name, "b");
        assert_eq!(parsed.mcp_servers[1].args, vec!["arg1", "arg2"]);
    }

    /// R20: `--mcp-server` warns once however often it is given; `--mcp`
    /// does not, and nothing after `--` counts.
    #[test]
    fn deprecated_mcp_server_flag_warns_once() {
        assert_eq!(
            deprecated_flag_warnings(&argv(&["--mcp-server", "a:x", "--mcp-server", "b:y"])),
            vec!["`--mcp-server` is deprecated; use `--mcp`".to_string()]
        );
        assert!(deprecated_flag_warnings(&argv(&["--mcp", "a:x"])).is_empty());
        assert!(deprecated_flag_warnings(&argv(&["--", "--mcp-server"])).is_empty());
        let err = parse_cli_args_from(&argv(&["--mcp-server"])).expect_err("needs a value");
        assert!(err.contains("`--mcp-server` requires a value"), "{err}");
    }

    #[test]
    fn mcp_server_flag_missing_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--mcp"]))
            .expect_err("`--mcp` with no value must error");
        assert!(
            err.contains("--mcp"),
            "error must mention flag: {err}"
        );
    }

    #[test]
    fn mcp_server_flag_malformed_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--mcp", "nocolon"]))
            .expect_err("`--mcp nocolon` must error");
        assert!(err.contains("malformed"), "error must say malformed: {err}");
    }

    #[test]
    fn mcp_server_flag_empty_name_is_an_error() {
        let err = parse_cli_args_from(&argv(&["--mcp", ":npx"]))
            .expect_err("`--mcp :npx` must error");
        assert!(err.contains("malformed"), "error must say malformed: {err}");
    }

    #[test]
    fn default_args_have_empty_mcp_servers() {
        let parsed = parse_cli_args_from(&argv(&[])).expect("empty argv must parse");
        assert!(parsed.mcp_servers.is_empty());
        assert!(parsed.mcp_sse_servers.is_empty());
    }

    // -----------------------------------------------------------------
    // Phase 32 Task 4 — `--mcp-sse` flag parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn mcp_sse_flag_parses_name_and_url() {
        let parsed = parse_cli_args_from(&argv(&["--mcp-sse", "remote:http://host:8080/sse"]))
            .expect("`--mcp-sse remote:url` must parse");
        assert_eq!(parsed.mcp_sse_servers.len(), 1);
        assert_eq!(parsed.mcp_sse_servers[0].name, "remote");
        assert_eq!(parsed.mcp_sse_servers[0].url, "http://host:8080/sse");
    }

    #[test]
    fn mcp_sse_flag_repeatable() {
        let parsed = parse_cli_args_from(&argv(&[
            "--mcp-sse",
            "a:http://a/sse",
            "--mcp-sse",
            "b:https://b/sse",
        ]))
        .expect("repeated --mcp-sse must parse");
        assert_eq!(parsed.mcp_sse_servers.len(), 2);
        assert_eq!(parsed.mcp_sse_servers[0].name, "a");
        assert_eq!(parsed.mcp_sse_servers[1].name, "b");
    }

    #[test]
    fn mcp_sse_flag_missing_value_is_error() {
        let err = parse_cli_args_from(&argv(&["--mcp-sse"]))
            .expect_err("--mcp-sse with no value must error");
        assert!(err.contains("--mcp-sse"), "error must mention flag: {err}");
    }

    #[test]
    fn mcp_sse_flag_malformed_is_error() {
        let err = parse_cli_args_from(&argv(&["--mcp-sse", "nocolon"]))
            .expect_err("--mcp-sse nocolon must error");
        assert!(err.contains("malformed"), "error must say malformed: {err}");
    }

    #[test]
    fn mcp_sse_and_stdio_flags_combine() {
        let parsed = parse_cli_args_from(&argv(&[
            "--mcp",
            "local:npx",
            "--mcp-sse",
            "remote:http://host/sse",
        ]))
        .expect("combining --mcp and --mcp-sse must parse");
        assert_eq!(parsed.mcp_servers.len(), 1);
        assert_eq!(parsed.mcp_sse_servers.len(), 1);
    }

    /// 2.0 (local-only): a team member's Ollama URL is checked when its
    /// provider is built, even from a roster loaded unchecked.
    #[test]
    fn a_team_members_ollama_provider_refuses_a_non_local_url() {
        let err = ollama_member_provider("https://api.openai.com").err().unwrap();
        assert!(err.contains("is not local (cloud host)"), "{err}");
        let err = ollama_member_provider("http://203.0.113.7:11434").err().unwrap();
        assert!(err.contains("resolves to a public address 203.0.113.7"), "{err}");
        assert!(ollama_member_provider("http://192.168.1.30:11434").is_ok());
    }

    // ---- --provider flag tests ----------------------------------------

    #[test]
    fn provider_flag_anthropic_was_removed() {
        let err = parse_cli_args_from(&argv(&["--provider", "anthropic"]))
            .expect_err("anthropic was removed in 2.0");
        assert_eq!(
            err,
            format!("--provider: {}", aivyx_config::removed_provider_message("anthropic"))
        );
        assert!(
            err.contains(
                "provider \"anthropic\" was removed in 2.0 — aivyx is local-only; use llamacpp, \
                 ollama, jan, lemonade, broker or openai (an OpenAI-compatible local server) with \
                 a local base_url"
            ),
            "{err}"
        );
    }

    #[test]
    fn provider_flag_accepts_the_aliases() {
        for (name, kind) in [
            ("llama-cpp", ProviderKind::LlamaCpp),
            ("aivyx-broker", ProviderKind::Broker),
            ("mistral_rs", ProviderKind::MistralRs),
            ("lemonade", ProviderKind::Lemonade),
        ] {
            let parsed = parse_cli_args_from(&argv(&["--provider", name])).expect(name);
            assert_eq!(parsed.provider, Some(kind), "{name}");
        }
    }

    #[test]
    fn provider_flag_openai() {
        let parsed = parse_cli_args_from(&argv(&["--provider", "openai"])).expect("must parse");
        assert_eq!(parsed.provider, Some(ProviderKind::OpenAi));
    }

    #[test]
    fn provider_flag_unknown_is_error() {
        let err = parse_cli_args_from(&argv(&["--provider", "gemini"]))
            .expect_err("unknown provider must error");
        assert!(err.contains("unknown provider \"gemini\""), "error: {err}");
    }

    #[test]
    fn provider_flag_missing_value_is_error() {
        let err =
            parse_cli_args_from(&argv(&["--provider"])).expect_err("missing value must error");
        assert!(err.contains("requires a value"), "error: {err}");
    }

    #[test]
    fn no_provider_flag_defaults_to_none() {
        let parsed = parse_cli_args_from(&argv(&[])).expect("must parse");
        assert!(parsed.provider.is_none());
    }

    #[test]
    fn provider_flag_ollama() {
        let parsed = parse_cli_args_from(&argv(&["--provider", "ollama"])).expect("must parse");
        assert_eq!(parsed.provider, Some(ProviderKind::Ollama));
    }

    #[test]
    fn jan_base_url_never_doubles_v1() {
        // The OpenAI provider appends `/v1/chat/completions` itself.
        assert_eq!(jan_base_url(None), "http://localhost:1337");
        assert_eq!(
            jan_base_url(Some("http://localhost:1337/v1".into())),
            "http://localhost:1337"
        );
        assert_eq!(jan_base_url(Some("http://h:9/v1/".into())), "http://h:9");
        assert_eq!(jan_base_url(Some("http://h:9".into())), "http://h:9");
    }

    #[test]
    fn provider_flag_broker() {
        let parsed = parse_cli_args_from(&argv(&["--provider", "broker"])).expect("must parse");
        assert_eq!(parsed.provider, Some(ProviderKind::Broker));
    }

    #[test]
    fn provider_flag_lemonade() {
        let parsed =
            parse_cli_args_from(&argv(&["--provider", "lemonade"])).expect("must parse");
        assert_eq!(parsed.provider, Some(ProviderKind::Lemonade));
    }

    // -----------------------------------------------------------------
    // --studio / --studio-port (were --web-ui / --web-ui-port) — Phase 39
    // -----------------------------------------------------------------

    #[test]
    fn web_ui_flag_sets_default_port() {
        let parsed =
            parse_cli_args_from(&argv(&["daemon", "run", "--studio"])).expect("must parse");
        assert_eq!(parsed.web_ui_port, Some(BARE_WEB_UI_FLAG));
    }

    /// Audit P17: a bare `--studio` uses the instance's configured port.
    #[test]
    fn a_bare_web_ui_flag_uses_the_configured_port() {
        let default = aivyx_channel::web_ui::DEFAULT_WEB_UI_PORT;
        assert_eq!(studio_port_wanted(Some(BARE_WEB_UI_FLAG), Some(7861)), Some(7861));
        assert_eq!(studio_port_wanted(Some(BARE_WEB_UI_FLAG), None), Some(default));
        assert_eq!(studio_port_wanted(Some(8080), Some(7861)), Some(8080));
        assert_eq!(studio_port_wanted(None, Some(7861)), Some(7861));
        assert_eq!(studio_port_wanted(None, None), None);
        let parsed =
            parse_cli_args_from(&argv(&["daemon", "run", "--studio"])).expect("must parse");
        assert_eq!(studio_port_wanted(parsed.web_ui_port, Some(7861)), Some(7861));
    }

    #[test]
    fn web_ui_port_zero_is_refused() {
        assert!(parse_cli_args_from(&argv(&["daemon", "run", "--studio-port", "0"])).is_err());
    }

    #[test]
    fn web_ui_port_flag_sets_custom_port() {
        let parsed = parse_cli_args_from(&argv(&["daemon", "run", "--studio-port", "8080"]))
            .expect("must parse");
        assert_eq!(parsed.web_ui_port, Some(8080));
    }

    #[test]
    fn web_ui_port_flag_invalid_value_errors() {
        let err = parse_cli_args_from(&argv(&["daemon", "run", "--studio-port", "notaport"]))
            .expect_err("invalid port must error");
        assert!(err.contains("not a valid port"), "error: {err}");
    }

    #[test]
    fn no_web_ui_flag_means_none() {
        let parsed = parse_cli_args_from(&argv(&["daemon", "run"])).expect("must parse");
        assert_eq!(parsed.web_ui_port, None);
    }

    /// R21: `--web-ui` / `--web-ui-port` still parse exactly as `--studio` /
    /// `--studio-port` do, on `daemon run` and `daemon install`, and each
    /// warns once.
    #[test]
    fn deprecated_web_ui_flags_still_work_and_warn() {
        let old = parse_cli_args_from(&argv(&["daemon", "run", "--web-ui"])).expect("must parse");
        assert_eq!(old.web_ui_port, Some(BARE_WEB_UI_FLAG));
        let old = parse_cli_args_from(&argv(&["daemon", "run", "--web-ui-port", "8080"]))
            .expect("must parse");
        assert_eq!(old.web_ui_port, Some(8080));
        let old = parse_cli_args_from(&argv(&["daemon", "install", "--web-ui"])).expect("parses");
        assert_eq!(old.mode, CliMode::DaemonInstall { web_ui: true, start: true });
        assert_eq!(
            deprecated_flag_warnings(&argv(&["daemon", "run", "--web-ui", "--web-ui-port", "1"])),
            vec![
                "`--web-ui` is deprecated; use `--studio`".to_string(),
                "`--web-ui-port` is deprecated; use `--studio-port`".to_string(),
            ]
        );
        assert!(deprecated_flag_warnings(&argv(&["daemon", "run", "--studio"])).is_empty());
        let err = parse_cli_args_from(&argv(&["daemon", "run", "--web-ui-port"])).unwrap_err();
        assert!(err.contains("`--web-ui-port` requires a port number"), "{err}");
    }

    // -----------------------------------------------------------------------
    // Phase 61 — `aivyx-pa --version` / `-V` flag
    // -----------------------------------------------------------------------

    #[test]
    fn parse_version_long_flag() {
        let parsed = parse_cli_args_from(&argv(&["--version"])).expect("--version must parse");
        assert_eq!(parsed.mode, CliMode::Version);
    }

    #[test]
    fn instances_subcommands_parse() {
        let mode = |v: &[&str]| parse_cli_args_from(&argv(v)).map(|a| a.mode);
        assert_eq!(mode(&["instances"]).unwrap(), CliMode::Instances(InstancesCmd::List));
        assert_eq!(
            mode(&["review", "deny", "ab12cd34"]).unwrap(),
            CliMode::Review(review::ReviewCommand::Deny { id: "ab12cd34".into() })
        );
        assert!(mode(&["review", "bogus"]).is_err());
        assert_eq!(mode(&["instances", "list"]).unwrap(), CliMode::Instances(InstancesCmd::List));
        assert_eq!(
            mode(&["instances", "create", "research"]).unwrap(),
            CliMode::Instances(InstancesCmd::Create(
                aivyx_instance::InstanceName::parse("research").unwrap()
            ))
        );
        assert_eq!(
            mode(&["instances", "remove", "research"]).unwrap(),
            CliMode::Instances(InstancesCmd::Remove(
                aivyx_instance::InstanceName::parse("research").unwrap()
            ))
        );
        assert!(mode(&["instances", "create"]).is_err());
        assert!(mode(&["instances", "create", "Bad_Name"]).is_err());
        assert!(mode(&["instances", "frobnicate"]).is_err());
        assert!(mode(&["instances", "list", "extra"]).is_err());
    }

    #[test]
    fn local_config_notice_only_when_a_cwd_config_exists_without_an_override() {
        assert!(local_config_notice(false, true).is_some());
        assert!(local_config_notice(true, true).is_none()); // AIVYX_PA_CONFIG_PATH wins
        assert!(local_config_notice(false, false).is_none());
    }

    #[test]
    fn connect_commands_need_no_api_key() {
        for mode in [
            CliMode::ProtonConnect,
            CliMode::MatrixConnect,
            CliMode::MatrixVerify,
            CliMode::SignalConnect,
            CliMode::SignalVerify,
        ] {
            assert!(!mode_needs_api_key(&mode), "{mode:?}");
        }
        assert!(mode_needs_api_key(&parse_cli_args_from(&argv(&[])).unwrap().mode));
    }

    #[test]
    fn signal_commands_parse() {
        assert_eq!(parse_cli_args_from(&argv(&["connect", "signal"])).unwrap().mode, CliMode::SignalConnect);
        assert_eq!(parse_cli_args_from(&argv(&["signal", "verify"])).unwrap().mode, CliMode::SignalVerify);
        assert!(parse_cli_args_from(&argv(&["signal"])).is_err());
        assert!(parse_cli_args_from(&argv(&["signal", "verify", "x"])).is_err());
        assert_eq!(parse_cli_args_from(&argv(&["--channel", "signal"])).unwrap().channel, ChannelKind::Signal);
    }

    #[test]
    fn proton_commands_parse() {
        assert_eq!(parse_cli_args_from(&argv(&["connect", "proton"])).unwrap().mode, CliMode::ProtonConnect);
        assert_eq!(parse_cli_args_from(&argv(&["--channel", "proton"])).unwrap().channel, ChannelKind::Proton);
    }

    #[test]
    fn matrix_commands_parse() {
        assert_eq!(parse_cli_args_from(&argv(&["connect", "matrix"])).unwrap().mode, CliMode::MatrixConnect);
        assert_eq!(parse_cli_args_from(&argv(&["matrix", "verify"])).unwrap().mode, CliMode::MatrixVerify);
        assert!(parse_cli_args_from(&argv(&["matrix"])).is_err());
        assert!(parse_cli_args_from(&argv(&["matrix", "verify", "x"])).is_err());
        assert_eq!(parse_cli_args_from(&argv(&["--channel", "matrix"])).unwrap().channel, ChannelKind::Matrix);
    }

    #[test]
    fn parse_connect_no_service_lists() {
        let parsed = parse_cli_args_from(&argv(&["connect"])).expect("connect must parse");
        assert_eq!(parsed.mode, CliMode::Connect(None));
    }

    #[test]
    fn parse_connect_with_service() {
        let parsed =
            parse_cli_args_from(&argv(&["connect", "gmail"])).expect("connect gmail must parse");
        assert_eq!(parsed.mode, CliMode::Connect(Some("gmail".to_string())));
    }

    #[test]
    fn parse_connect_rejects_flag_and_extra_args() {
        assert!(parse_cli_args_from(&argv(&["connect", "--foo"])).is_err());
        assert!(parse_cli_args_from(&argv(&["connect", "gmail", "x"])).is_err());
    }

    #[test]
    fn parse_version_short_flag() {
        let parsed = parse_cli_args_from(&argv(&["-V"])).expect("-V must parse");
        assert_eq!(parsed.mode, CliMode::Version);
    }

    #[test]
    fn parse_version_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["--version", "--channel", "local"]))
            .expect_err("--version with flags must error");
        assert!(
            err.contains("does not accept additional arguments"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------------
    // Phase 44 — `aivyx-pa init` subcommand
    // -----------------------------------------------------------------------

    #[test]
    fn parse_init_subcommand() {
        let parsed = parse_cli_args_from(&argv(&["init"])).expect("init must parse");
        assert_eq!(parsed.mode, CliMode::Init(InitMode::Interactive));
    }

    #[test]
    fn parse_init_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["init", "--channel", "local"]))
            .expect_err("init with flags must error");
        assert!(err.contains("unrecognized argument"), "error: {err}");
    }

    #[test]
    fn parse_init_with_template_pre_fills() {
        let parsed = parse_cli_args_from(&argv(&["init", "--template", "coder"]))
            .expect("`init --template coder` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Init(InitMode::InteractiveFromTemplate {
                template_name: "coder".into(),
            }),
        );
    }

    #[test]
    fn parse_init_template_without_name_is_list_mode() {
        let parsed = parse_cli_args_from(&argv(&["init", "--template"]))
            .expect("`init --template` (no name) must parse to list mode");
        assert_eq!(parsed.mode, CliMode::Init(InitMode::ListTemplates));
    }

    #[test]
    fn parse_init_list_templates_flag() {
        let parsed = parse_cli_args_from(&argv(&["init", "--list-templates"]))
            .expect("`init --list-templates` must parse");
        assert_eq!(parsed.mode, CliMode::Init(InitMode::ListTemplates));
    }

    #[test]
    fn parse_init_template_followed_by_flag_is_list_mode() {
        // `aivyx-pa init --template --list-templates` — the second
        // flag follows immediately, so --template has no name and
        // routes to list mode. Cleaner than erroring; intent is
        // recoverable.
        let parsed = parse_cli_args_from(&argv(&["init", "--template", "--list-templates"]))
            .expect("must parse");
        assert_eq!(parsed.mode, CliMode::Init(InitMode::ListTemplates));
    }

    #[test]
    fn parse_init_is_not_daemon_subcommand() {
        let err =
            parse_cli_args_from(&argv(&["daemon", "init"])).expect_err("daemon init is not valid");
        assert!(
            err.contains("unrecognized daemon subcommand"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------------
    // Phase 46 — `aivyx-pa mcp-server <name>` subcommand
    // -----------------------------------------------------------------------

    #[test]
    fn parse_mcp_server_subcommand() {
        let parsed = parse_cli_args_from(&argv(&["mcp-server", "web-search"]))
            .expect("mcp-server web-search must parse");
        assert_eq!(parsed.mode, CliMode::McpServer("web-search".into()));
    }

    #[test]
    fn parse_mcp_server_missing_name() {
        let err = parse_cli_args_from(&argv(&["mcp-server"]))
            .expect_err("mcp-server without name must error");
        assert!(err.contains("requires a server name"), "error: {err}");
    }

    #[test]
    fn parse_mcp_server_unknown_name() {
        let err = parse_cli_args_from(&argv(&["mcp-server", "bogus"]))
            .expect_err("unknown server name must error");
        assert!(err.contains("unknown MCP server name"), "error: {err}");
    }

    #[test]
    fn parse_mcp_server_no_extra_args() {
        let err = parse_cli_args_from(&argv(&["mcp-server", "web-search", "--verbose"]))
            .expect_err("extra args must error");
        assert!(
            err.contains("does not accept additional arguments"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 58 — `aivyx-pa profile <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn profile_show_parses_to_profile_show_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["profile", "show"])).expect("`profile show` must parse");
        assert_eq!(parsed.mode, CliMode::Profile(ProfileSubcommand::Show));
    }

    #[test]
    fn profile_edit_parses_to_profile_edit_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["profile", "edit"])).expect("`profile edit` must parse");
        assert_eq!(parsed.mode, CliMode::Profile(ProfileSubcommand::Edit));
    }

    #[test]
    fn profile_without_subcommand_is_an_error() {
        // Spec A3 — the inline "Supported: show, edit, ..." list is gone;
        // the error now points at `--help` instead (see help::COMMANDS).
        let err = parse_cli_args_from(&argv(&["profile"])).expect_err("`profile` alone must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    #[test]
    fn profile_unknown_subcommand_is_an_error() {
        let err = parse_cli_args_from(&argv(&["profile", "delete"]))
            .expect_err("`profile delete` must error");
        assert!(
            err.contains("unrecognized profile subcommand"),
            "error: {err}"
        );
    }

    #[test]
    fn profile_show_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["profile", "show", "--verbose"]))
            .expect_err("extra args must error");
        assert!(
            err.contains("does not accept additional arguments"),
            "error: {err}"
        );
    }

    // ----- Phase 119 Task 4 — `profile apply-hint` parser -----

    #[test]
    fn profile_apply_hint_parses_proposal_id() {
        let parsed = parse_cli_args_from(&argv(&["profile", "apply-hint", "pp-abc"]))
            .expect("`profile apply-hint pp-abc` must parse");
        match parsed.mode {
            CliMode::Profile(ProfileSubcommand::ApplyHint { proposal_id, yes }) => {
                assert_eq!(proposal_id, "pp-abc");
                assert!(!yes, "default yes must be false");
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn profile_apply_hint_parses_yes_flag() {
        let parsed = parse_cli_args_from(&argv(&["profile", "apply-hint", "pp-abc", "--yes"]))
            .expect("--yes flag must parse");
        match parsed.mode {
            CliMode::Profile(ProfileSubcommand::ApplyHint { yes, .. }) => {
                assert!(yes);
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn profile_apply_hint_accepts_short_y_flag() {
        let parsed = parse_cli_args_from(&argv(&["profile", "apply-hint", "pp-abc", "-y"]))
            .expect("-y flag must parse");
        match parsed.mode {
            CliMode::Profile(ProfileSubcommand::ApplyHint { yes, .. }) => {
                assert!(yes);
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn profile_apply_hint_without_id_is_an_error() {
        let err = parse_cli_args_from(&argv(&["profile", "apply-hint"]))
            .expect_err("missing id must error");
        assert!(err.contains("requires a proposal id"), "error: {err}");
    }

    // ---- Chapter Freight — `aivyx-pa pack` parsing ----------------

    #[test]
    fn pack_build_parses_staging_key_and_out() {
        let parsed = parse_cli_args_from(&argv(&[
            "pack",
            "build",
            "stage/",
            "--key",
            "k.bin",
            "--out",
            "p.aivyxpack",
        ]))
        .expect("pack build must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Pack(PackSubcommand::Build {
                staging: "stage/".into(),
                key: "k.bin".into(),
                out: "p.aivyxpack".into(),
            })
        );
    }

    #[test]
    fn pack_build_requires_key_and_out() {
        let err = parse_cli_args_from(&argv(&["pack", "build", "stage/"]))
            .expect_err("missing flags must error");
        assert!(err.contains("--key"), "error: {err}");
    }

    #[test]
    fn pack_inspect_parses_allow_untrusted() {
        let parsed = parse_cli_args_from(&argv(&[
            "pack",
            "inspect",
            "p.aivyxpack",
            "--allow-untrusted",
        ]))
        .expect("pack inspect must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Pack(PackSubcommand::Inspect {
                file: "p.aivyxpack".into(),
                allow_untrusted: true,
            })
        );
    }

    #[test]
    fn pack_install_and_keygen_take_one_path() {
        assert_eq!(
            parse_cli_args_from(&argv(&["pack", "install", "p.aivyxpack"]))
                .unwrap()
                .mode,
            CliMode::Pack(PackSubcommand::Install {
                file: "p.aivyxpack".into()
            })
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["pack", "keygen", "k.bin"]))
                .unwrap()
                .mode,
            CliMode::Pack(PackSubcommand::Keygen {
                keyfile: "k.bin".into()
            })
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["pack", "check", "bm/"])).unwrap().mode,
            CliMode::Pack(PackSubcommand::Check { dir: "bm/".into() })
        );
        // Spec A3 — the inline "Supported: keygen, build, ..." list is
        // gone; the error now points at `--help` instead.
        let err = parse_cli_args_from(&argv(&["pack", "frobnicate"]))
            .expect_err("unknown subcommand must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    // ---- Phase 177 — `aivyx-pa loop skip` parsing ----------------

    #[test]
    fn loop_skip_parses_story_id() {
        let parsed =
            parse_cli_args_from(&argv(&["loop", "skip", "ls-abc"])).expect("loop skip must parse");
        match parsed.mode {
            CliMode::Loop(LoopSubcommand::Skip { story_id }) => {
                assert_eq!(story_id, "ls-abc");
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn loop_skip_without_id_is_an_error() {
        let err =
            parse_cli_args_from(&argv(&["loop", "skip"])).expect_err("missing story id must error");
        assert!(err.contains("requires a <story-id>"), "error: {err}");
    }

    // ---- Dogfood 2026-07-04 — `loop add` positional body -------

    #[test]
    fn loop_add_accepts_a_positional_body() {
        let parsed = parse_cli_args_from(&argv(&[
            "loop",
            "add",
            "short title",
            "the long detail",
            "--priority",
            "2",
        ]))
        .expect("loop add with positional body must parse");
        match parsed.mode {
            CliMode::Loop(LoopSubcommand::Add {
                title,
                body,
                priority,
            }) => {
                assert_eq!(title, "short title");
                assert_eq!(body, "the long detail");
                assert_eq!(priority, Some(2));
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn loop_add_rejects_positional_body_plus_body_flag() {
        let err = parse_cli_args_from(&argv(&[
            "loop", "add", "title", "body one", "--body", "body two",
        ]))
        .expect_err("two bodies must error");
        assert!(err.contains("one or the other"), "error: {err}");
    }

    #[test]
    fn loop_unknown_subcommand_lists_skip() {
        let err = parse_cli_args_from(&argv(&["loop", "frobnicate"]))
            .expect_err("unknown subcommand must error");
        assert!(err.contains("skip"), "help should mention skip: {err}");
    }

    // ---- Chapter J — `aivyx-pa team` parsing ---------------------

    #[test]
    fn team_roster_parses() {
        let parsed =
            parse_cli_args_from(&argv(&["team", "roster"])).expect("team roster must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Team(TeamSubcommand::Roster { config: None })
        );
    }

    #[test]
    fn team_roster_with_config_parses_the_pack_path() {
        let parsed = parse_cli_args_from(&argv(&["team", "roster", "--config", "kitchen.toml"]))
            .expect("team roster --config must parse");
        match parsed.mode {
            CliMode::Team(TeamSubcommand::Roster { config }) => {
                assert_eq!(config.as_deref(), Some("kitchen.toml"));
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn team_run_parses_the_mission_and_optional_config() {
        let parsed = parse_cli_args_from(&argv(&[
            "team",
            "run",
            "close the kitchen",
            "--config",
            "kitchen.toml",
        ]))
        .expect("team run must parse");
        match parsed.mode {
            CliMode::Team(TeamSubcommand::Run { mission, config }) => {
                assert_eq!(mission, "close the kitchen");
                assert_eq!(config.as_deref(), Some("kitchen.toml"));
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn team_config_flag_without_a_value_is_an_error() {
        let err = parse_cli_args_from(&argv(&["team", "roster", "--config"]))
            .expect_err("--config needs a path");
        assert!(err.contains("requires a path"), "error: {err}");
    }

    #[test]
    fn team_run_without_a_mission_is_an_error() {
        let err =
            parse_cli_args_from(&argv(&["team", "run"])).expect_err("missing mission must error");
        assert!(err.contains("requires a"), "error: {err}");
    }

    #[test]
    fn team_unknown_subcommand_lists_roster_and_run() {
        let err = parse_cli_args_from(&argv(&["team", "frobnicate"]))
            .expect_err("unknown subcommand must error");
        assert!(
            err.contains("roster") && err.contains("run"),
            "error: {err}"
        );
    }

    #[test]
    fn team_roster_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["team", "roster", "extra"]))
            .expect_err("roster takes no args");
        assert!(err.contains("unrecognized"), "error: {err}");
    }

    // ---- Chapter L (L.5b) — daemon team verbs --------------------

    #[test]
    fn team_start_parses_the_plan_path() {
        let parsed = parse_cli_args_from(&argv(&["team", "start", "--plan", "p.json"]))
            .expect("team start must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Team(TeamSubcommand::Start {
                plan_path: "p.json".into(),
                config: None
            })
        );
    }

    #[test]
    fn team_start_parses_a_positional_goal() {
        let parsed = parse_cli_args_from(&argv(&["team", "start", "close the kitchen"]))
            .expect("team start <goal> must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Team(TeamSubcommand::StartGoal {
                goal: "close the kitchen".into(),
                config: None,
            })
        );
    }

    #[test]
    fn team_start_goal_with_config_parses_the_pack() {
        let parsed = parse_cli_args_from(&argv(&[
            "team",
            "start",
            "close the kitchen",
            "--config",
            "kitchen.toml",
        ]))
        .expect("team start <goal> --config must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Team(TeamSubcommand::StartGoal {
                goal: "close the kitchen".into(),
                config: Some("kitchen.toml".into()),
            })
        );
    }

    #[test]
    fn team_start_rejects_both_goal_and_plan() {
        let err = parse_cli_args_from(&argv(&["team", "start", "a goal", "--plan", "p.json"]))
            .expect_err("goal + --plan is ambiguous");
        assert!(err.contains("not both"), "error: {err}");
    }

    #[test]
    fn team_start_with_no_args_is_an_error() {
        let err = parse_cli_args_from(&argv(&["team", "start"]))
            .expect_err("start needs a goal or --plan");
        assert!(
            err.contains("goal") && err.contains("--plan"),
            "error: {err}"
        );
    }

    #[test]
    fn team_list_and_status_parse() {
        assert_eq!(
            parse_cli_args_from(&argv(&["team", "list"])).unwrap().mode,
            CliMode::Team(TeamSubcommand::List)
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["team", "status"]))
                .unwrap()
                .mode,
            CliMode::Team(TeamSubcommand::Status { mission_id: None })
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["team", "status", "m-1"]))
                .unwrap()
                .mode,
            CliMode::Team(TeamSubcommand::Status {
                mission_id: Some("m-1".into())
            })
        );
    }

    #[test]
    fn team_approve_and_reject_parse_id_and_step() {
        assert_eq!(
            parse_cli_args_from(&argv(&["team", "approve", "m-1", "gate"]))
                .unwrap()
                .mode,
            CliMode::Team(TeamSubcommand::Approve {
                mission_id: "m-1".into(),
                step: "gate".into(),
            })
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["team", "reject", "m-1", "gate"]))
                .unwrap()
                .mode,
            CliMode::Team(TeamSubcommand::Reject {
                mission_id: "m-1".into(),
                step: "gate".into(),
            })
        );
    }

    #[test]
    fn team_approve_without_step_is_an_error() {
        let err = parse_cli_args_from(&argv(&["team", "approve", "m-1"]))
            .expect_err("approve needs a step");
        assert!(err.contains("<step>"), "error: {err}");
    }

    #[test]
    fn team_unknown_subcommand_lists_the_daemon_verbs() {
        let err = parse_cli_args_from(&argv(&["team", "frobnicate"]))
            .expect_err("unknown subcommand must error");
        assert!(
            err.contains("status") && err.contains("approve"),
            "error: {err}"
        );
    }

    // ---- Chapter K — `aivyx-pa cost` parsing ---------------------

    #[test]
    fn cost_parses_all_time_and_today() {
        assert_eq!(
            parse_cli_args_from(&argv(&["cost"])).unwrap().mode,
            CliMode::Cost { today: false }
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["cost", "--today"]))
                .unwrap()
                .mode,
            CliMode::Cost { today: true }
        );
    }

    #[test]
    fn cost_rejects_unknown_flags() {
        let err = parse_cli_args_from(&argv(&["cost", "--yesterday"]))
            .expect_err("unknown flag must error");
        assert!(err.contains("unrecognized"), "error: {err}");
    }

    // ---- Model routing Part 3a — `aivyx-pa routing` parsing ------------

    #[test]
    fn routing_parses_status_and_explain() {
        assert_eq!(
            parse_cli_args_from(&argv(&["routing", "status"]))
                .unwrap()
                .mode,
            CliMode::Routing(RoutingSubcommand::Status)
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["routing", "explain"]))
                .unwrap()
                .mode,
            CliMode::Routing(RoutingSubcommand::Explain { limit: 20 })
        );
        assert_eq!(
            parse_cli_args_from(&argv(&["routing", "explain", "--limit", "5"]))
                .unwrap()
                .mode,
            CliMode::Routing(RoutingSubcommand::Explain { limit: 5 })
        );
        for (sub, via_alias) in [("allow-shared", false), ("allow-cloud", true)] {
            assert_eq!(
                parse_cli_args_from(&argv(&["routing", sub, "0b5c7d2e-0000-4000-8000-000000000000"]))
                    .unwrap()
                    .mode,
                CliMode::Routing(RoutingSubcommand::AllowShared {
                    session: "0b5c7d2e-0000-4000-8000-000000000000".into(),
                    via_alias,
                })
            );
        }
    }

    #[test]
    fn routing_rejects_bad_input() {
        for args in [
            &["routing"][..],
            &["routing", "pin"],
            &["routing", "status", "--all"],
            &["routing", "explain", "--limit"],
            &["routing", "explain", "--limit", "zero"],
            &["routing", "explain", "--limit", "0"],
            &["routing", "allow-shared"],
            &["routing", "allow-shared", "a", "b"],
            &["routing", "allow-cloud"],
            &["routing", "allow-cloud", "a", "b"],
        ] {
            assert!(
                parse_cli_args_from(&argv(args)).is_err(),
                "{args:?} must be rejected"
            );
        }
    }

    #[test]
    fn profile_apply_hint_rejects_unknown_flag() {
        let err = parse_cli_args_from(&argv(&["profile", "apply-hint", "pp-abc", "--force"]))
            .expect_err("--force is not supported on apply-hint");
        assert!(err.contains("unrecognized flag"), "error: {err}");
    }

    #[test]
    fn profile_apply_hint_rejects_extra_positional_args() {
        let err = parse_cli_args_from(&argv(&["profile", "apply-hint", "pp-abc", "pp-def"]))
            .expect_err("two ids must error");
        assert!(err.contains("exactly one proposal id"), "error: {err}");
    }

    // ----- Phase 119 Task 5 — `role import` parser -----

    #[test]
    fn role_import_parses_proposal_id() {
        let parsed = parse_cli_args_from(&argv(&["role", "import", "pp-xyz"]))
            .expect("`role import pp-xyz` must parse");
        match parsed.mode {
            CliMode::Role(RoleSubcommand::Import {
                proposal_id,
                yes,
                force,
            }) => {
                assert_eq!(proposal_id, "pp-xyz");
                assert!(!yes, "default yes must be false");
                assert!(!force, "default force must be false");
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn role_import_parses_yes_and_force_flags_in_either_order() {
        let parsed_a = parse_cli_args_from(&argv(&["role", "import", "pp-1", "--yes", "--force"]))
            .expect("`--yes --force` must parse");
        let parsed_b = parse_cli_args_from(&argv(&["role", "import", "pp-1", "--force", "--yes"]))
            .expect("`--force --yes` must parse");
        for parsed in [parsed_a, parsed_b] {
            match parsed.mode {
                CliMode::Role(RoleSubcommand::Import { yes, force, .. }) => {
                    assert!(yes);
                    assert!(force);
                }
                other => panic!("unexpected mode: {other:?}"),
            }
        }
    }

    #[test]
    fn role_import_without_id_is_an_error() {
        let err =
            parse_cli_args_from(&argv(&["role", "import"])).expect_err("missing id must error");
        assert!(err.contains("requires a proposal id"), "error: {err}");
    }

    #[test]
    fn role_import_rejects_unknown_flag() {
        let err = parse_cli_args_from(&argv(&["role", "import", "pp-1", "--dry-run"]))
            .expect_err("--dry-run is not supported");
        assert!(err.contains("unrecognized flag"), "error: {err}");
    }

    #[test]
    fn role_without_subcommand_is_an_error() {
        // Spec A3 — the inline "Supported: import <id>" list is gone; the
        // error now points at `--help` instead.
        let err = parse_cli_args_from(&argv(&["role"])).expect_err("`role` alone must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    #[test]
    fn role_unknown_subcommand_is_an_error() {
        let err =
            parse_cli_args_from(&argv(&["role", "delete"])).expect_err("`role delete` must error");
        assert!(err.contains("unrecognized role subcommand"), "error: {err}");
    }

    // ----- Phase 119 Task 6 — `tool-relevance dump` parser -----

    #[test]
    fn tool_relevance_dump_parses_without_filter() {
        let parsed = parse_cli_args_from(&argv(&["tool-relevance", "dump"]))
            .expect("`tool-relevance dump` must parse");
        match parsed.mode {
            CliMode::ToolRelevance(ToolRelevanceSubcommand::Dump { keyword_key_filter }) => {
                assert!(keyword_key_filter.is_none());
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn tool_relevance_dump_parses_keyword_key_filter() {
        let parsed = parse_cli_args_from(&argv(&[
            "tool-relevance",
            "dump",
            "--keyword-key",
            "research+deploy",
        ]))
        .expect("`--keyword-key research+deploy` must parse");
        match parsed.mode {
            CliMode::ToolRelevance(ToolRelevanceSubcommand::Dump { keyword_key_filter }) => {
                assert_eq!(keyword_key_filter.as_deref(), Some("research+deploy"));
            }
            other => panic!("unexpected mode: {other:?}"),
        }
    }

    #[test]
    fn tool_relevance_dump_requires_value_after_keyword_key_flag() {
        let err = parse_cli_args_from(&argv(&["tool-relevance", "dump", "--keyword-key"]))
            .expect_err("--keyword-key without value must error");
        assert!(err.contains("requires a value"), "error: {err}");
    }

    #[test]
    fn tool_relevance_dump_rejects_unknown_flag() {
        let err = parse_cli_args_from(&argv(&["tool-relevance", "dump", "--limit", "10"]))
            .expect_err("--limit is not supported");
        assert!(err.contains("unrecognized flag"), "error: {err}");
    }

    #[test]
    fn tool_relevance_dump_rejects_positional_args() {
        let err = parse_cli_args_from(&argv(&["tool-relevance", "dump", "some-key"]))
            .expect_err("positional args not supported (use --keyword-key)");
        assert!(
            err.contains("does not accept positional arguments"),
            "error: {err}"
        );
    }

    #[test]
    fn tool_relevance_without_subcommand_is_an_error() {
        // Spec A3 — the inline "Supported: dump [...]" list is gone; the
        // error now points at `--help` instead.
        let err = parse_cli_args_from(&argv(&["tool-relevance"]))
            .expect_err("`tool-relevance` alone must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    #[test]
    fn tool_relevance_unknown_subcommand_is_an_error() {
        let err = parse_cli_args_from(&argv(&["tool-relevance", "clear"]))
            .expect_err("`tool-relevance clear` must error");
        assert!(
            err.contains("unrecognized tool-relevance subcommand"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 60 — `aivyx-pa persona <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn persona_show_parses_to_persona_show_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["persona", "show"])).expect("`persona show` must parse");
        assert_eq!(parsed.mode, CliMode::Persona(PersonaSubcommand::Show));
    }

    // ---- Chapter Tutor — `aivyx-pa skills` parsing ----

    #[test]
    fn skills_teach_parses_positional_args() {
        let parsed = parse_cli_args_from(&argv(&[
            "skills",
            "teach",
            "summarize-doc",
            "when asked",
            "read then condense",
        ]))
        .expect("`skills teach` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Skills(SkillsSubcommand::Teach {
                name: "summarize-doc".into(),
                trigger: "when asked".into(),
                procedure: "read then condense".into(),
            })
        );
    }

    #[test]
    fn skills_teach_missing_args_errors() {
        assert!(parse_cli_args_from(&argv(&["skills", "teach", "only-name"])).is_err());
    }

    #[test]
    fn skills_update_parses_optional_flags() {
        let parsed = parse_cli_args_from(&argv(&[
            "skills",
            "update",
            "summarize-doc",
            "--trigger",
            "new trigger",
        ]))
        .expect("`skills update` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Skills(SkillsSubcommand::Update {
                name: "summarize-doc".into(),
                trigger: Some("new trigger".into()),
                procedure: None,
            })
        );
    }

    #[test]
    fn skills_update_without_changes_errors() {
        assert!(parse_cli_args_from(&argv(&["skills", "update", "summarize-doc"])).is_err());
    }

    #[test]
    fn skills_forget_parses_name() {
        let parsed = parse_cli_args_from(&argv(&["skills", "forget", "summarize-doc"]))
            .expect("`skills forget` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Skills(SkillsSubcommand::Forget {
                name: "summarize-doc".into(),
            })
        );
    }

    #[test]
    fn skills_unknown_subcommand_errors() {
        assert!(parse_cli_args_from(&argv(&["skills", "bogus"])).is_err());
    }

    #[test]
    fn persona_list_parses_to_persona_list_mode() {
        let parsed =
            parse_cli_args_from(&argv(&["persona", "list"])).expect("`persona list` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::List {
                filter: PersonaListFilter::All,
            }),
        );
    }

    #[test]
    fn persona_list_auto_only_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["persona", "list", "--auto-only"]))
            .expect("`persona list --auto-only` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::List {
                filter: PersonaListFilter::AutoOnly,
            }),
        );
    }

    #[test]
    fn persona_list_manual_only_flag_parses() {
        let parsed = parse_cli_args_from(&argv(&["persona", "list", "--manual-only"]))
            .expect("`persona list --manual-only` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::List {
                filter: PersonaListFilter::ManualOnly,
            }),
        );
    }

    #[test]
    fn persona_list_both_filter_flags_is_an_error() {
        let err = parse_cli_args_from(&argv(&["persona", "list", "--auto-only", "--manual-only"]))
            .expect_err("mutually-exclusive flags must error");
        assert!(err.contains("mutually exclusive"), "{err}");
    }

    #[test]
    fn persona_list_unknown_arg_is_an_error() {
        let err = parse_cli_args_from(&argv(&["persona", "list", "--what"]))
            .expect_err("unknown flag must error");
        assert!(err.contains("--what"), "{err}");
    }

    #[test]
    fn persona_revert_parses_with_target_id() {
        let parsed = parse_cli_args_from(&argv(&["persona", "revert", "pd-abc123"]))
            .expect("`persona revert pd-abc123` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::Revert {
                target_delta_id: "pd-abc123".into(),
            })
        );
    }

    #[test]
    fn persona_revert_without_target_is_an_error() {
        let err = parse_cli_args_from(&argv(&["persona", "revert"]))
            .expect_err("`persona revert` without id must error");
        assert!(err.contains("requires a delta id"), "error: {err}");
    }

    #[test]
    fn persona_revert_with_extra_args_is_an_error() {
        let err = parse_cli_args_from(&argv(&["persona", "revert", "pd-1", "pd-2"]))
            .expect_err("extra revert args must error");
        assert!(err.contains("exactly one delta id"), "error: {err}");
    }

    #[test]
    fn persona_without_subcommand_is_an_error() {
        // Spec A3 — the inline "Supported: show, list, ..." list is gone;
        // the error now points at `--help` instead.
        let err = parse_cli_args_from(&argv(&["persona"])).expect_err("`persona` alone must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 70 — `aivyx-pa persona proposals <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn proposals_list_default_status_is_pending() {
        let parsed = parse_cli_args_from(&argv(&["persona", "proposals", "list"]))
            .expect("`persona proposals list` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::List {
                status: "pending".into(),
            }))
        );
    }

    #[test]
    fn proposals_list_status_flag_normalizes_case() {
        let parsed = parse_cli_args_from(&argv(&[
            "persona",
            "proposals",
            "list",
            "--status",
            "APPROVED",
        ]))
        .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::List {
                status: "approved".into(),
            }))
        );
    }

    #[test]
    fn proposals_list_unknown_status_errors() {
        let err = parse_cli_args_from(&argv(&[
            "persona",
            "proposals",
            "list",
            "--status",
            "bogus",
        ]))
        .expect_err("must error");
        assert!(err.contains("unknown --status"), "{err}");
        assert!(err.contains("pending"), "{err}");
    }

    #[test]
    fn proposals_show_parses_with_id() {
        let parsed = parse_cli_args_from(&argv(&["persona", "proposals", "show", "pp-xyz"]))
            .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::Show {
                proposal_id: "pp-xyz".into(),
            }))
        );
    }

    #[test]
    fn proposals_approve_parses_with_id() {
        let parsed = parse_cli_args_from(&argv(&["persona", "proposals", "approve", "pp-xyz"]))
            .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::Approve {
                proposal_id: "pp-xyz".into(),
            }))
        );
    }

    #[test]
    fn proposals_reject_parses_with_optional_reason() {
        let no_reason = parse_cli_args_from(&argv(&["persona", "proposals", "reject", "pp-1"]))
            .expect("must parse");
        assert_eq!(
            no_reason.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::Reject {
                proposal_id: "pp-1".into(),
                reason: None,
            }))
        );

        let with_reason = parse_cli_args_from(&argv(&[
            "persona",
            "proposals",
            "reject",
            "pp-2",
            "--reason",
            "too aggressive",
        ]))
        .expect("must parse");
        assert_eq!(
            with_reason.mode,
            CliMode::Persona(PersonaSubcommand::Proposals(ProposalsSubcommand::Reject {
                proposal_id: "pp-2".into(),
                reason: Some("too aggressive".into()),
            }))
        );
    }

    #[test]
    fn proposals_without_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["persona", "proposals"])).expect_err("must error");
        assert!(err.contains("requires a subcommand"), "{err}");
    }

    #[test]
    fn proposals_unknown_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["persona", "proposals", "delete"]))
            .expect_err("must error");
        assert!(err.contains("unrecognized"), "{err}");
    }

    #[test]
    fn persona_unknown_subcommand_is_an_error() {
        let err = parse_cli_args_from(&argv(&["persona", "delete"]))
            .expect_err("`persona delete` must error");
        assert!(
            err.contains("unrecognized persona subcommand"),
            "error: {err}"
        );
    }

    #[test]
    fn persona_show_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["persona", "show", "--verbose"]))
            .expect_err("extra args must error");
        assert!(
            err.contains("does not accept additional arguments"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 64 — `aivyx-pa identity <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn identity_export_parses_with_path() {
        let parsed = parse_cli_args_from(&argv(&["identity", "export", "/tmp/snap.json"]))
            .expect("`identity export /tmp/snap.json` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Identity(IdentitySubcommand::Export {
                path: PathBuf::from("/tmp/snap.json"),
            })
        );
    }

    #[test]
    fn identity_without_subcommand_is_an_error() {
        let err = parse_cli_args_from(&argv(&["identity"]))
            .expect_err("`identity` without subcommand must error");
        assert!(err.contains("requires a subcommand"), "error: {err}");
    }

    #[test]
    fn identity_export_without_path_is_an_error() {
        let err = parse_cli_args_from(&argv(&["identity", "export"]))
            .expect_err("`identity export` without path must error");
        assert!(err.contains("requires a path"), "error: {err}");
    }

    #[test]
    fn identity_export_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&["identity", "export", "/tmp/x", "--verbose"]))
            .expect_err("extra args must error");
        assert!(err.contains("extra args"), "error: {err}");
    }

    #[test]
    fn identity_import_parses_with_path_no_force() {
        // Phase 65 — import is real now (no longer a deferral).
        let parsed = parse_cli_args_from(&argv(&["identity", "import", "/tmp/x.json"]))
            .expect("`identity import` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Identity(IdentitySubcommand::Import {
                path: PathBuf::from("/tmp/x.json"),
                force: false,
            })
        );
    }

    #[test]
    fn identity_import_parses_with_force_flag() {
        let parsed = parse_cli_args_from(&argv(&["identity", "import", "/tmp/x.json", "--force"]))
            .expect("`identity import --force` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Identity(IdentitySubcommand::Import {
                path: PathBuf::from("/tmp/x.json"),
                force: true,
            })
        );
    }

    #[test]
    fn identity_import_without_path_is_an_error() {
        let err = parse_cli_args_from(&argv(&["identity", "import"]))
            .expect_err("`identity import` without path must error");
        assert!(err.contains("requires a path"), "error: {err}");
    }

    #[test]
    fn identity_import_rejects_double_force() {
        let err = parse_cli_args_from(&argv(&[
            "identity", "import", "/tmp/x", "--force", "--force",
        ]))
        .expect_err("double --force must error");
        assert!(err.contains("more than once"), "error: {err}");
    }

    #[test]
    fn identity_import_rejects_unknown_trailing_arg() {
        let err = parse_cli_args_from(&argv(&["identity", "import", "/tmp/x", "--bogus"]))
            .expect_err("unknown trailing arg must error");
        assert!(err.contains("unexpected arg"), "error: {err}");
    }

    #[test]
    fn identity_unrecognized_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["identity", "wat", "/tmp/x"]))
            .expect_err("`identity wat` must error");
        assert!(
            err.contains("unrecognized identity subcommand"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Chapter Passport Task 8 — `aivyx-pa federation <subcommand>` parser
    // tests. These test argument parsing/dispatch only (present
    // regardless of the `yubikey` Cargo feature — see `CliMode::
    // Federation`'s doc comment) — the provisioning flow itself
    // (`aivyx-yubi`'s card logic) is already covered by that crate's own
    // test suite and is not re-tested here.
    // -----------------------------------------------------------------

    #[test]
    fn federation_yubikey_init_parses_with_instance_id_and_path() {
        let parsed = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
        ]))
        .expect("`federation yubikey-init my-node /tmp/b.json` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Federation(FederationSubcommand::YubikeyInit {
                instance_id: "my-node".to_string(),
                key_binding_path: PathBuf::from("/tmp/b.json"),
                card_serial: None,
                overwrite_existing_key: false,
            })
        );
    }

    #[test]
    fn federation_yubikey_init_parses_with_card_and_overwrite_flags() {
        let parsed = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--card",
            "0006:00112233",
            "--overwrite-existing-key",
        ]))
        .expect("`--card <serial> --overwrite-existing-key` must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Federation(FederationSubcommand::YubikeyInit {
                instance_id: "my-node".to_string(),
                key_binding_path: PathBuf::from("/tmp/b.json"),
                card_serial: Some("0006:00112233".to_string()),
                overwrite_existing_key: true,
            })
        );
    }

    #[test]
    fn federation_yubikey_init_parses_the_flags_in_either_order() {
        let parsed = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--overwrite-existing-key",
            "--card",
            "0006:00112233",
        ]))
        .expect("flags in either order must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Federation(FederationSubcommand::YubikeyInit {
                instance_id: "my-node".to_string(),
                key_binding_path: PathBuf::from("/tmp/b.json"),
                card_serial: Some("0006:00112233".to_string()),
                overwrite_existing_key: true,
            })
        );
    }

    #[test]
    fn federation_yubikey_init_card_flag_without_a_serial_is_an_error() {
        let err = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--card",
        ]))
        .expect_err("`--card` without a serial must error");
        assert!(err.contains("requires a serial argument"), "error: {err}");
    }

    #[test]
    fn federation_yubikey_init_rejects_duplicate_card_flag() {
        let err = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--card",
            "0006:00112233",
            "--card",
            "0006:00112244",
        ]))
        .expect_err("a duplicate --card must error");
        assert!(err.contains("more than once"), "error: {err}");
    }

    #[test]
    fn federation_yubikey_init_rejects_duplicate_overwrite_flag() {
        let err = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--overwrite-existing-key",
            "--overwrite-existing-key",
        ]))
        .expect_err("a duplicate --overwrite-existing-key must error");
        assert!(err.contains("more than once"), "error: {err}");
    }

    #[test]
    fn federation_without_subcommand_is_an_error() {
        let err = parse_cli_args_from(&argv(&["federation"]))
            .expect_err("`federation` without subcommand must error");
        assert!(err.contains("requires a subcommand"), "error: {err}");
    }

    #[test]
    fn federation_yubikey_init_without_instance_id_is_an_error() {
        let err = parse_cli_args_from(&argv(&["federation", "yubikey-init"]))
            .expect_err("`federation yubikey-init` without an instance id must error");
        assert!(err.contains("requires an instance id"), "error: {err}");
    }

    #[test]
    fn federation_yubikey_init_without_path_is_an_error() {
        let err = parse_cli_args_from(&argv(&["federation", "yubikey-init", "my-node"]))
            .expect_err("`federation yubikey-init my-node` without a path must error");
        assert!(
            err.contains("requires a key-binding output path"),
            "error: {err}"
        );
    }

    #[test]
    fn federation_yubikey_init_rejects_extra_args() {
        let err = parse_cli_args_from(&argv(&[
            "federation",
            "yubikey-init",
            "my-node",
            "/tmp/b.json",
            "--bogus",
        ]))
        .expect_err("extra args must error");
        assert!(err.contains("unexpected arg"), "error: {err}");
    }

    #[test]
    fn federation_unrecognized_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["federation", "wat", "my-node", "/tmp/b.json"]))
            .expect_err("`federation wat` must error");
        assert!(
            err.contains("unrecognized federation subcommand"),
            "error: {err}"
        );
    }

    // -----------------------------------------------------------------
    // Phase 73 — `aivyx-pa notify <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn notify_history_default_limit_no_target() {
        let parsed = parse_cli_args_from(&argv(&["notify", "history"])).expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Notify(NotifySubcommand::History {
                target: None,
                limit: 100,
            })
        );
    }

    #[test]
    fn notify_history_with_target_and_limit_flags() {
        let parsed = parse_cli_args_from(&argv(&[
            "notify", "history", "--target", "phone", "--limit", "50",
        ]))
        .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Notify(NotifySubcommand::History {
                target: Some("phone".into()),
                limit: 50,
            })
        );
    }

    #[test]
    fn notify_history_zero_limit_errors() {
        let err = parse_cli_args_from(&argv(&["notify", "history", "--limit", "0"]))
            .expect_err("must error");
        assert!(err.contains("must be ≥ 1"), "{err}");
    }

    #[test]
    fn notify_history_non_numeric_limit_errors() {
        let err = parse_cli_args_from(&argv(&["notify", "history", "--limit", "many"]))
            .expect_err("must error");
        assert!(err.contains("positive integer"), "{err}");
    }

    #[test]
    fn notify_without_subcommand_errors() {
        // Spec A3 — the inline "Supported: history" list is gone; the
        // error now points at `--help` instead.
        let err = parse_cli_args_from(&argv(&["notify"])).expect_err("must error");
        assert!(err.contains("requires a subcommand"), "{err}");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "{err}"
        );
    }

    #[test]
    fn notify_unknown_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["notify", "wat"])).expect_err("must error");
        assert!(err.contains("unrecognized"), "{err}");
    }

    // -----------------------------------------------------------------
    // Phase 74 — `aivyx-pa memory <subcommand>` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn memory_list_parses() {
        let parsed = parse_cli_args_from(&argv(&["memory", "list"])).expect("must parse");
        assert_eq!(parsed.mode, CliMode::Memory(MemorySubcommand::List));
    }

    #[test]
    fn memory_list_with_args_errors() {
        let err = parse_cli_args_from(&argv(&["memory", "list", "extra"])).expect_err("must error");
        assert!(err.contains("takes no arguments"), "{err}");
    }

    #[test]
    fn memory_show_parses_with_default_limit() {
        let parsed = parse_cli_args_from(&argv(&["memory", "show", "notes"])).expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Show {
                topic: "notes".into(),
                limit: 32,
            })
        );
    }

    #[test]
    fn memory_show_parses_with_limit_flag() {
        let parsed = parse_cli_args_from(&argv(&["memory", "show", "notes", "--limit", "5"]))
            .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Show {
                topic: "notes".into(),
                limit: 5,
            })
        );
    }

    #[test]
    fn memory_show_without_topic_errors() {
        let err = parse_cli_args_from(&argv(&["memory", "show"])).expect_err("must error");
        assert!(err.contains("requires a topic"), "{err}");
    }

    #[test]
    fn memory_search_parses() {
        let parsed = parse_cli_args_from(&argv(&["memory", "search", "foo", "--limit", "10"]))
            .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Search {
                query: "foo".into(),
                limit: 10,
                semantic: false,
            })
        );
    }

    #[test]
    fn memory_search_semantic_flag_parses() {
        // `--semantic` in either order relative to `--limit`.
        let parsed = parse_cli_args_from(&argv(&[
            "memory",
            "search",
            "foo",
            "--semantic",
            "--limit",
            "7",
        ]))
        .expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Search {
                query: "foo".into(),
                limit: 7,
                semantic: true,
            })
        );
        let parsed2 = parse_cli_args_from(&argv(&["memory", "search", "bar", "--semantic"]))
            .expect("must parse");
        assert_eq!(
            parsed2.mode,
            CliMode::Memory(MemorySubcommand::Search {
                query: "bar".into(),
                limit: 32,
                semantic: true,
            })
        );
    }

    #[test]
    fn memory_search_zero_limit_errors() {
        let err = parse_cli_args_from(&argv(&["memory", "search", "foo", "--limit", "0"]))
            .expect_err("must error");
        assert!(err.contains("must be ≥ 1"), "{err}");
    }

    #[test]
    fn memory_evict_parses_without_yes() {
        let parsed = parse_cli_args_from(&argv(&["memory", "evict", "stale"])).expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Evict {
                topic: "stale".into(),
                yes: false,
            })
        );
    }

    #[test]
    fn memory_evict_parses_with_yes() {
        let parsed =
            parse_cli_args_from(&argv(&["memory", "evict", "stale", "--yes"])).expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Memory(MemorySubcommand::Evict {
                topic: "stale".into(),
                yes: true,
            })
        );
    }

    #[test]
    fn memory_without_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["memory"])).expect_err("must error");
        assert!(err.contains("requires a subcommand"), "{err}");
    }

    #[test]
    fn memory_unknown_subcommand_errors() {
        let err = parse_cli_args_from(&argv(&["memory", "wat"])).expect_err("must error");
        assert!(err.contains("unrecognized"), "{err}");
    }

    // -----------------------------------------------------------------
    // Phase 78 — `aivyx-pa learning [--window <secs>]` parser tests.
    // -----------------------------------------------------------------

    #[test]
    fn learning_parses_without_window() {
        let parsed = parse_cli_args_from(&argv(&["learning"])).expect("must parse");
        assert_eq!(parsed.mode, CliMode::Learning { window_secs: None });
    }

    #[test]
    fn learning_parses_with_window() {
        let parsed =
            parse_cli_args_from(&argv(&["learning", "--window", "604800"])).expect("must parse");
        assert_eq!(
            parsed.mode,
            CliMode::Learning {
                window_secs: Some(604_800),
            }
        );
    }

    #[test]
    fn learning_window_zero_errors() {
        let err =
            parse_cli_args_from(&argv(&["learning", "--window", "0"])).expect_err("must error");
        assert!(err.contains("must be >= 1"), "{err}");
    }

    #[test]
    fn learning_unknown_arg_errors() {
        let err = parse_cli_args_from(&argv(&["learning", "--bogus"])).expect_err("must error");
        assert!(err.contains("unrecognized"), "{err}");
    }

    // ------------------------------------------------------------------
    // Phase 122 Task 6 — banner-line formatter for the resolved
    // Ollama prompt strategy. The formatter is pure so we don't
    // need to capture stderr; the binary calls it from
    // `print_config_banner` and emits the returned line verbatim.
    // ------------------------------------------------------------------

    fn load_phase_122_config(extra: &str) -> AivyxConfig {
        let scratch = Scratch::new();
        let toml_path = scratch.dir.join("aivyx-pa.toml");
        let body = format!(
            "[anthropic]\n\
             api_key = \"sk-test\"\n\
             \n\
             [storage]\n\
             passphrase = \"test\"\n\
             {extra}\n",
        );
        std::fs::write(&toml_path, body).unwrap();
        let opts = LoadOptions {
            toml_path: Some(toml_path),
            require_api_key: false,
            require_telegram_token: false,
            require_discord_token: false,
            require_slack_tokens: false,
            role_override: None,
        };
        AivyxConfig::load_from_env_and_toml(&opts).expect("load")
    }

    #[test]
    fn phase_122_banner_line_absent_for_a_non_ollama_provider() {
        let cfg = load_phase_122_config(
            "[agent]\nprovider = \"llamacpp\"\nmodel = \"qwen3\"\n",
        );
        assert!(
            format_ollama_prompt_strategy_banner_line(&cfg).is_none(),
            "non-Ollama providers must not emit the strategy line"
        );
    }

    #[test]
    fn kvcache_store_path_defaults_to_none() {
        let cfg = load_phase_122_config("");
        assert!(cfg.kvcache_store_path.is_none());
    }

    #[test]
    fn kvcache_store_path_loads_from_toml() {
        let cfg = load_phase_122_config(
            "[kvcache]\n\
             store_path = \"/tmp/shared-kvcache\"\n",
        );
        let sourced = cfg.kvcache_store_path.expect("must be set from TOML");
        assert_eq!(sourced.value, PathBuf::from("/tmp/shared-kvcache"));
        assert_eq!(sourced.source, aivyx_config::FieldSource::Toml);
    }

    #[test]
    fn effective_kvcache_store_path_matches_historical_default_when_unset() {
        let cfg = load_phase_122_config("");
        let path = effective_kvcache_store_path(&cfg);
        assert!(
            path.to_string_lossy()
                .contains(".local/share/aivyx-pa/kvcache"),
            "default kvcache path must be unchanged when no override is configured, got {path:?}"
        );
    }

    #[test]
    fn confirm_all_table_follows_the_overrides() {
        use aivyx_config::{AutonomyLevel as L, AutonomyOverride as O};
        let ov = vec![
            O { domain: "email".into(), level: L::Manual },
            O { domain: "shell".into(), level: L::Autonomous },
        ];
        let t = confirm_all_areas(L::Assisted, &ov);
        assert!(!t.default);
        assert!(t.for_base("email.send"));
        assert!(!t.for_base("shell.exec"));
        let t = confirm_all_areas(L::Manual, &ov);
        assert!(t.default && !t.for_base("shell.exec"));
    }

    #[test]
    fn supervised_areas_follow_the_level_and_overrides() {
        use aivyx_config::{AutonomyLevel as L, AutonomyOverride as O};
        let ov = vec![O { domain: "fs".into(), level: L::Supervised }];
        let t = supervised_areas(L::Assisted, &ov);
        assert!(t.any() && t.for_base("fs.delete") && !t.for_base("email.send"));
        assert!(!supervised_areas(L::Assisted, &[]).any(), "no supervised area ⇒ no parker");
        let t = supervised_areas(L::Supervised, &[O { domain: "email".into(), level: L::Manual }]);
        assert!(t.default && !t.for_base("email.send"));
    }

    #[test]
    fn delete_confirmation_follows_each_tools_area() {
        use aivyx_config::{AutonomyLevel as L, AutonomyOverride as O, FieldSource, Sourced};
        let unset = Sourced::new(true, FieldSource::Default);
        let ov = vec![O { domain: "fs".into(), level: L::Unleashed }];
        assert!(!area_confirm_destructive(&unset, L::Assisted, &ov, "fs"));
        assert!(area_confirm_destructive(&unset, L::Assisted, &ov, "git"));
        let explicit = Sourced::new(true, FieldSource::Toml);
        assert!(area_confirm_destructive(&explicit, L::Assisted, &ov, "fs"));
    }

    /// A19 final review I2 — any area that skips the delete question makes
    /// every `assisted` peer run as `manual`.
    #[test]
    fn confirm_destructive_off_anywhere_sees_every_area() {
        use aivyx_config::{AutonomyLevel as L, AutonomyOverride as O, FieldSource, Sourced};
        let unset = Sourced::new(true, FieldSource::Default);
        assert!(!confirm_destructive_off_anywhere(&unset, L::Assisted, &[]));
        assert!(!confirm_destructive_off_anywhere(&unset, L::Manual, &[]));
        assert!(confirm_destructive_off_anywhere(&unset, L::Unleashed, &[]));
        let ov = vec![O { domain: "fs".into(), level: L::Unleashed }];
        assert!(confirm_destructive_off_anywhere(&unset, L::Assisted, &ov));
        let explicit_off = Sourced::new(false, FieldSource::Toml);
        assert!(confirm_destructive_off_anywhere(&explicit_off, L::Manual, &[]));
        let explicit_on = Sourced::new(true, FieldSource::Toml);
        assert!(!confirm_destructive_off_anywhere(&explicit_on, L::Unleashed, &ov));
    }

    #[test]
    fn kvcache_dir_nests_named_instances_and_keeps_the_default() {
        let base = PathBuf::from("/b/aivyx-pa");
        let default = aivyx_instance::InstanceName::default_instance();
        let research = aivyx_instance::InstanceName::parse("research").unwrap();
        assert_eq!(kvcache_dir_for_instance(&base, &default), PathBuf::from("/b/aivyx-pa/kvcache"));
        assert_eq!(
            kvcache_dir_for_instance(&base, &research),
            PathBuf::from("/b/aivyx-pa/instances/research/kvcache")
        );
    }

    #[test]
    fn effective_kvcache_store_path_uses_the_configured_override() {
        let cfg = load_phase_122_config(
            "[kvcache]\n\
             store_path = \"/tmp/shared-kvcache\"\n",
        );
        let path = effective_kvcache_store_path(&cfg);
        assert_eq!(path, PathBuf::from("/tmp/shared-kvcache"));
    }

    #[test]
    fn ward_protects_the_effective_kvcache_path_default_and_overridden() {
        let default_cfg = load_phase_122_config("");
        let default_path = effective_kvcache_store_path(&default_cfg);
        let default_guard = aivyx_core::sensitive_paths::SensitivePolicy::new(
            Vec::new(),
            vec![default_path.clone()],
        );
        assert!(
            default_guard
                .classify(&default_path.join("slots").join("some-handle.bin"))
                .is_some(),
            "the default kvcache directory must be protected"
        );

        let overridden_cfg = load_phase_122_config(
            "[kvcache]\n\
             store_path = \"/tmp/shared-kvcache\"\n",
        );
        let overridden_path = effective_kvcache_store_path(&overridden_cfg);
        let overridden_guard = aivyx_core::sensitive_paths::SensitivePolicy::new(
            Vec::new(),
            vec![overridden_path.clone()],
        );
        assert!(
            overridden_guard
                .classify(&overridden_path.join("slots").join("some-handle.bin"))
                .is_some(),
            "the overridden kvcache directory must be protected"
        );
        assert!(
            overridden_guard.classify(&default_path).is_none(),
            "once overridden, the stale default path must no longer be the one protected"
        );
    }

    #[test]
    fn the_home_dot_rule_applies_only_when_the_root_covers_home() {
        use std::path::Path;
        let home = std::env::temp_dir().join(format!("aivyx-dotrule-{}", std::process::id()));
        std::fs::create_dir_all(home.join("proj")).unwrap();
        let ws = home.join(".aivyx-pa/workspace");
        let covers = home_dot_guard_for(&home, &home, Some(&ws), None).expect("root == home");
        assert!(covers.1.contains(&ws));
        assert!(home_dot_guard_for(&home, Path::new("/"), Some(&ws), None).is_some());
        assert!(home_dot_guard_for(&home, &home.join("proj"), Some(&ws), None).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn own_config_files_resolve_the_team_file_beside_the_config_not_the_cwd() {
        use std::path::{Path, PathBuf};
        let files = own_config_files_for(
            PathBuf::from("/etc/pa/aivyx-pa.toml"),
            Some("/etc/pa/aivyx-pa.toml".into()),
            Some(Path::new("roster.toml")),
            Some(Path::new("/home/me")),
        );
        assert!(files.contains(&PathBuf::from("/etc/pa/roster.toml")), "{files:?}");
        assert!(!files.contains(&PathBuf::from("/home/me/roster.toml")), "{files:?}");
        // No [team] roster_path: the conventional team.toml beside the config.
        let files = own_config_files_for(PathBuf::from("/c/aivyx-pa.toml"), None, None, None);
        assert!(files.contains(&PathBuf::from("/c/team.toml")), "{files:?}");
        // A relative env path is relative to the cwd.
        let files = own_config_files_for(
            PathBuf::from("rel/aivyx-pa.toml"),
            Some("rel/aivyx-pa.toml".into()),
            None,
            Some(Path::new("/w")),
        );
        assert!(files.contains(&PathBuf::from("/w/rel/aivyx-pa.toml")), "{files:?}");
    }

    /// Audit 2026-10-28 (P3): the file tools' guard denies the daemon's own
    /// config, packs and tool-process directories for every instance, at
    /// every access level, for new files as well as overwrites, while the
    /// agent's own workspace inside `~/.aivyx-pa` stays usable.
    #[test]
    fn file_tool_guard_denies_the_daemons_own_state_but_not_the_workspace() {
        use aivyx_instance::{BaseDirs, InstanceName, InstancePaths};
        let home = std::env::temp_dir().join(format!("aivyx-ward-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".aivyx-pa/workspace")).unwrap();
        let dirs = BaseDirs {
            home: Some(home.clone()),
            xdg_config_home: None,
            xdg_data_home: None,
            xdg_runtime_dir: None,
        };
        let work = InstancePaths::new(InstanceName::parse("work").unwrap(), dirs);
        let deny = ward_extra_deny_for(
            &home.join(".local/share/aivyx-pa/kvcache"),
            &home.join(".aivyx-pa/studio-token"),
            Some(&work),
            &[],
        );
        for (level_root, label) in [(home.clone(), "home"), (std::path::PathBuf::from("/"), "full")] {
            let guard = aivyx_core::sensitive_paths::SensitivePolicy::new(Vec::new(), deny.clone())
                .with_extra_deny_exempt(vec![level_root, home.join(".aivyx-pa/workspace")]);
            for p in [
                ".config/aivyx-pa/aivyx-pa.toml",
                ".config/aivyx-pa/instances/work/aivyx-pa.toml",
                ".config/aivyx-pa/team.toml",
                ".aivyx-pa/packs/new-pack/1.0.0/bin/tool",
                ".aivyx-pa/tool-processes/brand-new/config.toml",
                ".aivyx-pa/instances/work/tool-processes/gmail/config.toml",
                // Playbooks (A28): an agent that could write here could flip
                // a playbook to `unattended = true` for a schedule to run.
                ".aivyx-pa/playbooks/backup.toml",
                ".aivyx-pa/instances/work/playbooks/backup.toml",
            ] {
                assert!(
                    guard.classify_write(&home.join(p)).is_some(),
                    "{label}: a write to {p} must be refused"
                );
            }
            let playbooks = work.playbooks_dir().unwrap();
            assert!(
                guard.classify_file_write(&playbooks.join("new.toml")).is_some(),
                "{label}: the instance's playbook directory must be refused to the file tools"
            );
            assert!(
                guard.classify(&home.join(".aivyx-pa/tool-processes/proton/credential")).is_some(),
                "{label}: reads of tool-process credentials must be refused"
            );
            assert!(
                guard.classify_write(&home.join(".aivyx-pa/workspace/notes.md")).is_none(),
                "{label}: the agent's workspace stays writable"
            );
            assert!(guard.classify_write(&home.join("project/src/main.rs")).is_none());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn ward_denies_reading_the_studio_token() {
        // First-run coherence A2 — the agent must not be able to read the
        // Studio's automatic token (it would sign itself into the control
        // plane). Mirrors the kvcache check above, through the same
        // extra-deny list the Ward wiring builds.
        let dir = std::env::temp_dir().join(format!(
            "aivyx-ward-studio-token-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let storage_path = dir.join("store.redb");
        let token_path = effective_studio_token_path(&storage_path);
        assert_eq!(
            token_path,
            std::fs::canonicalize(&dir).unwrap().join("studio-token")
        );
        let kvcache = effective_kvcache_store_path(&load_phase_122_config(""));
        let guard = aivyx_core::sensitive_paths::SensitivePolicy::new(
            Vec::new(),
            ward_extra_deny(&kvcache, &token_path, &[]),
        );
        assert!(
            guard.classify(&token_path).is_some(),
            "a read of the Studio token must be denied"
        );
        assert!(guard.classify_write(&token_path).is_some());
        assert!(
            guard.classify(&kvcache.join("slots")).is_some(),
            "the kvcache store stays protected"
        );
        assert!(
            guard.classify(&dir.join("notes.txt")).is_none(),
            "only the token itself is denied, not its whole directory"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase_124_banner_line_shows_default_for_detected_family() {
        // qwen3.6 → family "qwen3" → default FewShotExamples
        // (Phase 124 upgrade from Phase 122's StructuredInjection).
        let cfg =
            load_phase_122_config("[agent]\nprovider = \"ollama\"\nmodel = \"qwen3.6:27b\"\n");
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        assert!(line.contains("\"few_shot_examples\""), "{line}");
        assert!(line.contains("family: qwen3"), "{line}");
        assert!(line.contains("default"), "{line}");
        assert!(!line.contains("override"), "{line}");
    }

    #[test]
    fn phase_122_banner_line_shows_override_when_operator_sets_one() {
        // qwen3.6 default is StructuredInjection; operator overrides
        // to "none". Line must reflect "none" + "override" so the
        // operator sees their TOML is being honored.
        let cfg = load_phase_122_config(
            "[agent]\n\
             provider = \"ollama\"\n\
             model = \"qwen3.6:27b\"\n\
             \n\
             [ollama.prompt_strategies]\n\
             qwen3 = \"none\"\n",
        );
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        assert!(line.contains("\"none\""), "{line}");
        assert!(line.contains("family: qwen3"), "{line}");
        assert!(line.contains("override"), "{line}");
    }

    #[test]
    fn phase_122_banner_line_shows_undetected_family_for_unknown_model() {
        // Made-up model name that doesn't parse to any Ollama family.
        let cfg =
            load_phase_122_config("[agent]\nprovider = \"ollama\"\nmodel = \"madeup-99:latest\"\n");
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        assert!(line.contains("family: undetected"), "{line}");
        // Undetected families always get strategy "none"
        // (operator-conservative).
        assert!(line.contains("\"none\""), "{line}");
    }

    #[test]
    fn phase_124_banner_line_default_for_gemma4() {
        // Pin gemma4 → "gemma4" → FewShotExamples (Phase 124
        // default upgrade from Phase 122's StructuredInjection).
        let cfg = load_phase_122_config("[agent]\nprovider = \"ollama\"\nmodel = \"gemma4:31b\"\n");
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        assert!(line.contains("\"few_shot_examples\""), "{line}");
        assert!(line.contains("family: gemma4"), "{line}");
        assert!(line.contains("default"), "{line}");
    }

    #[test]
    fn phase_124_banner_line_shows_few_shot_examples_label_explicitly() {
        // Pin the wire label for FewShotExamples — operators
        // see this in the startup banner; the label must match
        // the TOML wire form so an operator copy-pasting from
        // the banner into their `[ollama.prompt_strategies]`
        // section gets a valid string.
        let cfg =
            load_phase_122_config("[agent]\nprovider = \"ollama\"\nmodel = \"qwen3.6:27b\"\n");
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        // Spot-pinned exact wire label.
        assert!(line.contains("\"few_shot_examples\""), "{line}");
        // Confirm wire round-trip: parse the label back.
        let parsed = aivyx_config::OllamaFamilyStrategy::parse("few_shot_examples").expect("parse");
        assert_eq!(parsed, aivyx_config::OllamaFamilyStrategy::FewShotExamples);
    }

    #[test]
    fn phase_122_banner_line_default_for_llama3() {
        // Pin llama3 → "llama3" → None (default; protocol-only).
        let cfg =
            load_phase_122_config("[agent]\nprovider = \"ollama\"\nmodel = \"llama3.1:latest\"\n");
        let line = format_ollama_prompt_strategy_banner_line(&cfg).expect("Ollama line");
        assert!(line.contains("\"none\""), "{line}");
        assert!(line.contains("family: llama3"), "{line}");
        assert!(line.contains("default"), "{line}");
    }

    // -----------------------------------------------------------------------
    // Spec A3 (First-Run Coherence) — real `--help`.
    // -----------------------------------------------------------------------

    #[test]
    fn top_level_help_flag_parses_to_help_mode() {
        for args in [vec!["--help"], vec!["-h"], vec!["help"]] {
            let parsed = parse_cli_args_from(&argv(&args)).expect("must parse");
            assert_eq!(parsed.mode, CliMode::Help(None), "args: {args:?}");
        }
    }

    #[test]
    fn command_help_flag_parses_to_help_mode_for_a_sample_of_commands() {
        for name in ["routing", "doctor", "init", "daemon", "tui"] {
            for flag in ["--help", "-h"] {
                let parsed = parse_cli_args_from(&argv(&[name, flag]))
                    .unwrap_or_else(|e| panic!("`{name} {flag}` must parse: {e}"));
                assert_eq!(
                    parsed.mode,
                    CliMode::Help(Some(name.to_string())),
                    "args: {name} {flag}"
                );
            }
        }
    }

    #[test]
    fn command_help_flag_does_not_intercept_unknown_commands() {
        // `bogus --help` isn't a known dispatcher name, so it falls through
        // to the normal (unrecognized) dispatch path rather than help.
        let err = parse_cli_args_from(&argv(&["bogus", "--help"])).expect_err("must error");
        assert_ne!(err, "");
    }

    /// Drift guard: every dispatch guard of the form `args[0] == /name/`
    /// in this file's own source has a `help::COMMANDS` entry,
    /// `--version`/`-V` excepted (they're version probes, not
    /// subcommands — see `help::NON_SUBCOMMAND_DISPATCH_NAMES`). Scans
    /// the source (see `PATTERN` below) rather than a shared constant
    /// per the implementation note: the dispatch arms are individual
    /// `if args[0] == /name/` guards scattered through
    /// `parse_cli_args_from`, not driven by one existing list. (This
    /// comment spells the pattern with `/name/` rather than quotes so
    /// it doesn't get picked up as a false match by its own scan.)
    #[test]
    fn help_table_has_no_drift_from_dispatcher() {
        const SOURCE: &str = include_str!("aivyx.rs");
        const PATTERN: &str = "args[0] == \"";
        let mut names = std::collections::BTreeSet::new();
        let mut rest = SOURCE;
        while let Some(idx) = rest.find(PATTERN) {
            rest = &rest[idx + PATTERN.len()..];
            let end = rest.find('"').expect("unterminated string literal after args[0] == \"");
            names.insert(rest[..end].to_string());
            rest = &rest[end..];
        }
        assert!(
            names.len() > 20,
            "drift-guard scan found suspiciously few dispatcher names ({}) — pattern broke",
            names.len()
        );
        for name in &names {
            if help::NON_SUBCOMMAND_DISPATCH_NAMES.contains(&name.as_str()) {
                continue;
            }
            assert!(
                help::command_help(name).is_some(),
                "dispatcher recognises `{name}` (via `args[0] == \"{name}\"`) but \
                 help::COMMANDS has no entry for it"
            );
        }
    }

    #[test]
    fn unrecognized_argument_errors_point_to_help_and_drop_the_stale_supported_list() {
        let err = parse_cli_args_from(&argv(&["--bogus-flag"])).expect_err("must error");
        assert!(
            err.ends_with("Run `aivyx-pa --help` to see every command."),
            "error: {err}"
        );
        assert!(!err.contains("Supported:"), "error still lists Supported: {err}");
    }

    #[test]
    fn card_unlock_and_lock_parse() {
        let p = |v: &[&str]| parse_cli_args_from(&argv(v)).map(|a| a.mode);
        assert_eq!(
            p(&["card", "add"]).unwrap(),
            CliMode::Card(CardSubcommand::Add { card: None, label: None })
        );
        assert_eq!(
            p(&["card", "add", "--card", "0006:1", "--label", "laptop"]).unwrap(),
            CliMode::Card(CardSubcommand::Add {
                card: Some("0006:1".into()),
                label: Some("laptop".into())
            })
        );
        assert_eq!(p(&["card", "list"]).unwrap(), CliMode::Card(CardSubcommand::List));
        assert_eq!(
            p(&["card", "remove", "0006:1"]).unwrap(),
            CliMode::Card(CardSubcommand::Remove { serial: "0006:1".into() })
        );
        assert!(p(&["card", "remove"]).is_err());
        assert!(p(&["card", "bogus"]).is_err());
        assert_eq!(
            p(&["unlock"]).unwrap(),
            CliMode::Unlock { card: None, passphrase: false }
        );
        assert_eq!(
            p(&["unlock", "--passphrase"]).unwrap(),
            CliMode::Unlock { card: None, passphrase: true }
        );
        assert_eq!(p(&["lock"]).unwrap(), CliMode::Lock);
        assert!(p(&["lock", "x"]).is_err());
    }

    #[test]
    fn unrecognized_subcommand_errors_drop_the_stale_supported_list() {
        for args in [
            vec!["identity", "bogus"],
            vec!["memory", "bogus"],
            vec!["persona", "bogus"],
            vec!["access", "bogus"],
            vec!["autonomy", "bogus"],
            vec!["workspace", "bogus"],
            vec!["keyring", "bogus"],
            vec!["card", "bogus"],
            vec!["role", "bogus"],
        ] {
            let err = parse_cli_args_from(&argv(&args)).expect_err("must error");
            assert!(
                !err.contains("Supported:"),
                "args {args:?}: error still lists Supported: {err}"
            );
        }
    }
}

#[cfg(test)]
mod early_validate_gate_tests {
    use super::should_early_validate;
    use std::path::Path;

    #[test]
    fn fires_when_store_absent() {
        assert!(should_early_validate(Path::new(
            "/nonexistent/path/for/this/test"
        )));
    }

    #[test]
    fn skipped_when_store_already_exists() {
        // `tempfile` is not a dev-dependency of this crate; `uuid`
        // already is, so build a throwaway path the same way this
        // session's own aivyx-telegram/-discord/-slack checkpoint tests
        // already do.
        let path = std::env::temp_dir().join(format!(
            "aivyx-early-validate-gate-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&path, b"").expect("create dummy store file");
        assert!(!should_early_validate(&path));
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod early_validate_message_tests {
    use super::early_validate_message;
    use std::path::Path;

    #[test]
    fn diagnostic_mode_errors_even_when_validate_would_pass() {
        let result = early_validate_message(
            true, // verify_only
            false,
            false,
            Path::new("/nonexistent/path"),
            None,
            || Ok(()),
        );
        let err = result.expect_err("diagnostic mode must always error when the gate fires");
        assert!(err.contains("nothing to verify/export/report on"), "{err}");
        assert!(
            !err.starts_with("aivyx-pa: "),
            "early_validate_message must return a prefix-free message: {err}"
        );
        assert!(
            err.contains("run `aivyx-pa` once to create the store"),
            "diagnostic-mode hint must name a remedy that actually creates a store, \
             not just `aivyx-pa init`: {err}"
        );
    }

    #[test]
    fn audit_export_mode_errors_even_when_validate_would_pass() {
        let result = early_validate_message(
            false,
            true,
            false,
            Path::new("/nonexistent/path"),
            None,
            || Ok(()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn cost_mode_errors_even_when_validate_would_pass() {
        let result = early_validate_message(
            false,
            false,
            true,
            Path::new("/nonexistent/path"),
            None,
            || Ok(()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn the_config_dump_is_for_logs_not_an_interactive_chat() {
        use aivyx_channel::ChannelKind;
        // Someone chatting at a terminal: no dump (`aivyx-pa doctor` has it).
        assert!(!super::config_banner_wanted(&super::CliMode::Session, ChannelKind::Local, true));
        // Piped input, a bot channel, or the daemon: the dump goes to a log.
        assert!(super::config_banner_wanted(&super::CliMode::Session, ChannelKind::Local, false));
        assert!(super::config_banner_wanted(&super::CliMode::Session, ChannelKind::Telegram, true));
        assert!(super::config_banner_wanted(&super::CliMode::DaemonRun, ChannelKind::Local, true));
    }

    #[test]
    fn with_no_config_file_the_message_says_not_set_up_instead_of_a_missing_key() {
        let result = early_validate_message(
            false,
            false,
            false,
            Path::new("/nonexistent/path"),
            Some(Path::new("/home/me/.config/aivyx-pa/aivyx-pa.toml")),
            || {
                Err(aivyx_config::ConfigError::Missing {
                    field: "anthropic_api_key",
                })
            },
        );
        let err = result.expect_err("nothing is configured");
        assert!(err.starts_with("not set up yet"), "{err}");
        assert!(err.contains("/home/me/.config/aivyx-pa/aivyx-pa.toml"), "{err}");
        assert!(!err.contains("anthropic_api_key"), "{err}");
        assert!(err.contains("aivyx-pa init"), "{err}");
    }

    #[test]
    fn default_mode_passes_through_validate_ok() {
        let result =
            early_validate_message(false, false, false, Path::new("/nonexistent/path"), None, || {
                Ok(())
            });
        assert!(result.is_ok());
    }

    #[test]
    fn default_mode_passes_through_validate_err() {
        let result =
            early_validate_message(false, false, false, Path::new("/nonexistent/path"), None, || {
                Err(aivyx_config::ConfigError::Missing {
                    field: "anthropic_api_key",
                })
            });
        let err = result.expect_err("default mode must surface validate()'s own error");
        assert!(err.contains("anthropic_api_key"), "{err}");
        assert!(
            !err.starts_with("aivyx-pa: "),
            "early_validate_message must return a prefix-free message: {err}"
        );
        assert!(err.contains("aivyx-pa init"), "{err}");
    }
}

#[cfg(test)]
mod early_validate_fail_output_tests {
    use super::early_validate_fail_output;

    #[test]
    fn tty_shows_full_message_early_and_short_message_on_fail() {
        let (early, fail) = early_validate_fail_output(true, "full message".to_string());
        assert_eq!(early, Some("full message".to_string()));
        assert_eq!(fail, "setup required — see above");
    }

    #[test]
    fn non_tty_shows_nothing_early_and_full_message_on_fail() {
        let (early, fail) = early_validate_fail_output(false, "full message".to_string());
        assert_eq!(early, None);
        assert_eq!(fail, "full message");
        assert!(
            !fail.starts_with("aivyx-pa: "),
            "the non-TTY fail message must stay prefix-free -- main()'s generic \
             handler adds \"aivyx-pa: \" itself; baking it in here doubles it"
        );
    }
}

#[cfg(test)]
mod split_instance_flag_tests {
    use super::split_instance_flag;

    #[test]
    fn instance_flag_is_stripped_anywhere() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(split_instance_flag(&a(&["--instance", "research", "daemon", "run"])).unwrap(),
                   (Some("research".into()), a(&["daemon", "run"])));
        assert_eq!(split_instance_flag(&a(&["daemon", "status", "--instance=home"])).unwrap(),
                   (Some("home".into()), a(&["daemon", "status"])));
        assert_eq!(split_instance_flag(&a(&["daemon", "status"])).unwrap(), (None, a(&["daemon", "status"])));
        assert!(split_instance_flag(&a(&["--instance"])).is_err());            // missing value
        assert!(split_instance_flag(&a(&["--instance", "Bad_Name"])).is_err()); // invalid name
        assert!(split_instance_flag(&a(&["--instance", "a", "--instance", "b"])).is_err()); // twice
    assert_eq!(split_instance_flag(&a(&["chat", "--", "--instance", "x"])).unwrap(),
               (None, a(&["chat", "--", "--instance", "x"])));
    }
}

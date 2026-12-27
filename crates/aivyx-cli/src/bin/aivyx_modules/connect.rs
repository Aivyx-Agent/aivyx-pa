//! Phase 182 — guided in-agent credential onboarding.
//!
//! `aivyx-pa connect [service]` turns the undocumented "create a
//! Google Cloud OAuth app → hand-write `config.toml` → run a
//! separate `aivyx-<service>` binary's `auth init` → wire
//! `[[tool_process]]`" sequence into one guided command.
//!
//! This module owns the *pure* pieces — the service registry,
//! the `config.toml` writer, the per-service paths, and the
//! connected-status check. The guided flow (Task 3) and the
//! `[[tool_process]]` auto-wire (Task 4) build on top. The OAuth
//! dance itself stays in the per-service `auth init` (we shell
//! out to it) and is operator-verified, not unit-tested.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use aivyx_instance::InstancePaths;

/// A connectable Google OAuth service. The registry is the source
/// of truth for what `aivyx-pa connect` can onboard; Notion / n8n
/// (API-key paste) are a deferred follow-on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectService {
    /// Stable key — the `~/.aivyx-pa/tool-processes/<key>/` subdir
    /// and the CLI argument (`aivyx-pa connect <key>`).
    pub key: &'static str,
    /// Operator-facing name.
    pub display: &'static str,
    /// The tool-process binary whose `auth init` runs the dance.
    pub binary: &'static str,
    /// The Google Cloud API the operator must enable.
    pub google_api: &'static str,
    /// The loopback port the consent redirect lands on. Desktop
    /// OAuth clients accept any loopback port; a fixed default
    /// keeps the operator's registered redirect_uri stable.
    pub redirect_port: u16,
}

/// The connectable Google services (Phase 182).
pub const SERVICES: &[ConnectService] = &[
    ConnectService {
        key: "gmail",
        display: "Gmail",
        binary: "aivyx-gmail",
        google_api: "Gmail API",
        redirect_port: 8765,
    },
    ConnectService {
        key: "calendar",
        display: "Google Calendar",
        binary: "aivyx-calendar",
        google_api: "Google Calendar API",
        redirect_port: 8766,
    },
    ConnectService {
        key: "drive",
        display: "Google Drive",
        binary: "aivyx-drive",
        google_api: "Google Drive API",
        redirect_port: 8767,
    },
    ConnectService {
        key: "contacts",
        display: "Google Contacts",
        binary: "aivyx-contacts",
        google_api: "People API",
        redirect_port: 8768,
    },
];

/// Look up a service by its key (case-insensitive).
/// For an integration that runs as a tool process (a pack may list
/// `toolkit`, `notion`, … in `requires` beside the ones `connect` signs in
/// to), how to set it up instead — `None` for anything else.
pub fn tool_process_hint(key: &str) -> Option<String> {
    let k = key.trim().to_ascii_lowercase();
    let tool_process = crate::pack_check::KNOWN_INTEGRATIONS.contains(&k.as_str())
        && !crate::pack_check::CONNECTABLE.contains(&k.as_str());
    tool_process.then(|| {
        let binary = format!("aivyx-{k}");
        // Onboarding audit 3 (M3): say where the program comes from.
        let get_it = first_party_tool(&binary)
            .map(tool_source_help)
            .unwrap_or_default();
        format!(
            "`{k}` has nothing to sign in to here: it runs as a tool process. Install \
             `aivyx-{k}` and add it to aivyx-pa.toml:\n\n[[tool_process]]\nname = \"{k}\"\n\
             command = \"aivyx-{k}\"\n\nThen restart the daemon. See docs/INSTALL.md for \
             its own settings.\n\n{get_it}"
        )
    })
}

pub fn find_service(key: &str) -> Option<&'static ConnectService> {
    let k = key.trim().to_ascii_lowercase();
    SERVICES.iter().find(|s| s.key == k)
}

impl ConnectService {
    /// The loopback redirect URI written into `config.toml` and
    /// registered against the operator's Google Cloud OAuth app.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.redirect_port)
    }

    /// `~/.aivyx-pa/tool-processes/<key>/` for a given instance.
    pub fn process_dir_for(&self, instance: &InstancePaths) -> Option<PathBuf> {
        instance.tool_process_dir(self.key)
    }

    pub fn config_path_for(&self, instance: &InstancePaths) -> Option<PathBuf> {
        self.process_dir_for(instance).map(|d| d.join("config.toml"))
    }

    pub fn token_path_for(&self, instance: &InstancePaths) -> Option<PathBuf> {
        self.process_dir_for(instance).map(|d| d.join("tokens.json"))
    }

    /// `~/.aivyx-pa/tool-processes/<key>/` — the per-tool-process dir
    /// (the same one the service binary + the Phase 180 sandbox
    /// preset use). Kept for test compatibility.
    #[allow(dead_code)]
    pub fn process_dir(&self, home: &Path) -> PathBuf {
        InstancePaths::with_home_or_default(home)
            .tool_process_dir(self.key)
            .unwrap_or_else(|| home.to_path_buf())
    }

    #[allow(dead_code)]
    pub fn config_path(&self, home: &Path) -> PathBuf {
        self.process_dir(home).join("config.toml")
    }

    #[allow(dead_code)]
    pub fn token_path(&self, home: &Path) -> PathBuf {
        self.process_dir(home).join("tokens.json")
    }

    /// Connected iff a `tokens.json` exists (the per-service
    /// `auth init` wrote it after a successful consent).
    pub fn is_connected(&self, home: &Path) -> bool {
        InstancePaths::with_home(home)
            .ok()
            .and_then(|instance| self.token_path_for(&instance))
            .is_some_and(|p| p.exists())
    }
}

/// Render the minimal OAuth `config.toml` the service binary
/// loads. Scopes are omitted on purpose — each service's
/// `load_oauth_config` injects its own `DEFAULT_*_SCOPES` when the
/// field is absent, so the operator never has to know scope URLs.
pub fn render_oauth_config_toml(
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
) -> String {
    format!(
        "# Generated by `aivyx-pa connect`. Operator-provided OAuth \
         app credentials.\n\
         # client_secret is sensitive; this file is written 0600.\n\
         client_id = \"{}\"\n\
         client_secret = \"{}\"\n\
         redirect_uri = \"{}\"\n",
        escape(client_id),
        escape(client_secret),
        escape(redirect_uri),
    )
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Write the OAuth `config.toml` for `service` to its instance-aware path,
/// creating the per-tool-process dir and writing the file at
/// `0600` atomically (no window at a wider mode). Returns the
/// path written.
pub fn write_oauth_config(
    service: &ConnectService,
    home: &Path,
    client_id: &str,
    client_secret: &str,
) -> Result<PathBuf, String> {
    // Use home-based paths for tests (when home is a temp dir), otherwise use instance
    let instance = InstancePaths::with_home(home)?;
    let dir = service
        .process_dir_for(&instance)
        .ok_or_else(|| "cannot resolve tool-process directory".to_string())?;
    let path = service
        .config_path_for(&instance)
        .ok_or_else(|| "cannot resolve config path".to_string())?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    let body = render_oauth_config_toml(client_id, client_secret, &service.redirect_uri());
    write_file_at_0600(&path, body.as_bytes())
        .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok(path)
}

/// Write `body` to `path`, readable by its owner only from the moment it
/// exists, also when it replaces a file others could read.
pub(crate) fn write_file_at_0600(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let text = std::str::from_utf8(body).map_err(std::io::Error::other)?;
    aivyx_config::config_write::write_0600(path, text)
}

// ---------------------------------------------------------------------------
// The guided flow.
// ---------------------------------------------------------------------------

pub(crate) fn prompt_line(
    prompt: &str,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<String, String> {
    write!(writer, "{prompt}").map_err(|e| format!("write error: {e}"))?;
    writer.flush().map_err(|e| format!("flush error: {e}"))?;
    let mut buf = String::new();
    reader
        .read_line(&mut buf)
        .map_err(|e| format!("read error: {e}"))?;
    Ok(buf.trim().to_string())
}

pub(crate) fn prompt_yes_no(
    prompt: &str,
    default: bool,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<bool, String> {
    let hint = if default { "Y/n" } else { "y/N" };
    let input = prompt_line(&format!("{prompt} [{hint}]: "), reader, writer)?;
    match input.to_ascii_lowercase().as_str() {
        "" => Ok(default),
        "y" | "yes" => Ok(true),
        "n" | "no" => Ok(false),
        _ => prompt_yes_no(prompt, default, reader, writer),
    }
}

/// `aivyx-pa connect` (no service) — list the connectable services
/// and their connection status.
pub fn list_services(writer: &mut dyn Write, home: &Path) -> Result<(), String> {
    writeln!(writer, "Connectable services:\n").map_err(|e| format!("write error: {e}"))?;
    for s in SERVICES {
        let status = if s.is_connected(home) {
            "connected"
        } else {
            "not connected"
        };
        writeln!(writer, "  {:<16} {} — {status}", s.key, s.display)
            .map_err(|e| format!("write error: {e}"))?;
    }
    // Chapter Mise — the kitchen vertical (non-OAuth: KitchenDB connection).
    writeln!(
        writer,
        "  {:<16} Kitchen / BOH — vertical pack (KitchenDB)",
        "kitchen"
    )
    .map_err(|e| format!("write error: {e}"))?;
    writeln!(
        writer,
        "\nRun `aivyx-pa connect <service>` to set one up.\n\
         (Notion / n8n token-based connect is coming in a follow-on.)"
    )
    .map_err(|e| format!("write error: {e}"))?;
    Ok(())
}

/// Print the Google Cloud app setup steps + collect the operator's
/// client id / secret. Testable (no shell-out).
pub fn collect_credentials(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
    svc: &ConnectService,
) -> Result<(String, String), String> {
    let w = |writer: &mut dyn Write, s: &str| -> Result<(), String> {
        writeln!(writer, "{s}").map_err(|e| format!("write error: {e}"))
    };
    w(writer, &format!("\n— Connect {} —\n", svc.display))?;
    w(
        writer,
        "You'll need an OAuth client from Google Cloud Console (one-time, \
         about five minutes):",
    )?;
    w(
        writer,
        "  1. Open https://console.cloud.google.com/ and pick (or \
         create) a project.",
    )?;
    w(
        writer,
        &format!(
            "  2. Enable the {} for that project (APIs & Services → \
             Library).",
            svc.google_api
        ),
    )?;
    w(
        writer,
        "  3. Set up the OAuth consent screen (APIs & Services → OAuth \
         consent screen): any app name, your email, audience External.",
    )?;
    w(
        writer,
        "  4. Under Audience → Test users, add your own Google account as a \
         test user — until then Google refuses the sign-in.",
    )?;
    w(
        writer,
        "  5. APIs & Services → Credentials → Create credentials → \
         OAuth client ID, Application type: Desktop app.",
    )?;
    w(
        writer,
        "  6. Copy the Client ID and Client secret below (Enter on a \
         blank Client ID cancels).\n",
    )?;

    let client_id = prompt_line("Client ID: ", reader, writer)?;
    if client_id.is_empty() {
        return Err(format!(
            "No Client ID given, so nothing was changed. Run `aivyx-pa connect {}` \
             again once you have one.",
            svc.key
        ));
    }
    // Bounded: at end of input `prompt_line` returns "" forever.
    let mut client_secret = String::new();
    for _ in 0..3 {
        client_secret = prompt_line("Client secret: ", reader, writer)?;
        if !client_secret.is_empty() {
            break;
        }
        w(writer, "  (Client secret can't be empty.)")?;
    }
    if client_secret.is_empty() {
        return Err(format!(
            "No Client secret given, so nothing was changed. Run `aivyx-pa connect {}` \
             again once you have one.",
            svc.key
        ));
    }
    Ok((client_id, client_secret))
}

/// Resolve the service's `auth init` binary: a sibling of the
/// running `aivyx-pa` binary first (covers both from-source
/// `target/release` and packaged `/usr/bin` installs), then a
/// `PATH` lookup. `None` → the caller prompts.
pub fn resolve_service_binary(svc: &ConnectService, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = exe_dir {
        let sibling = dir.join(svc.binary);
        if sibling.exists() {
            return Some(sibling);
        }
    }
    binary_on_path(svc.binary)
}

/// The first-party tool programs this repository builds (the Docker
/// image ships them; the shell installer and the `.deb` don't).
pub(crate) const FIRST_PARTY_TOOLS: &[&str] = &[
    "aivyx-gmail",
    "aivyx-calendar",
    "aivyx-drive",
    "aivyx-contacts",
    "aivyx-notion",
    "aivyx-obsidian",
    "aivyx-n8n",
    "aivyx-toolkit",
    // The YubiKey-unlock helper (A18); shipped in the same archive.
    "aivyx-pa-card",
];

/// The first-party tool a `[[tool_process]] command` names, by its file
/// name (so `/usr/local/bin/aivyx-gmail` counts too).
pub fn first_party_tool(command: &str) -> Option<&'static str> {
    let name = program_name(command)?;
    FIRST_PARTY_TOOLS.iter().copied().find(|t| *t == name)
}

/// The folders a sandboxed tool process may write to: the one named after its
/// config entry, and the one a first-party program uses whatever its entry is
/// called (`aivyx-drive` keeps its sign-in in `tool-processes/drive`). Created
/// here: the sandbox can't show a folder that doesn't exist.
pub fn tool_data_dirs(entry: &str, command: &str) -> Vec<PathBuf> {
    let Ok(paths) = InstancePaths::current() else {
        return Vec::new();
    };
    let own = own_folder(command);
    let mut dirs: Vec<PathBuf> =
        std::iter::once(entry).chain(own).filter_map(|n| paths.tool_process_dir(n)).collect();
    dirs.dedup();
    dirs.retain(|dir| private_dir(dir).is_ok());
    if own == Some("obsidian") {
        dirs.extend(paths.tool_process_dir("obsidian").and_then(|dir| obsidian_vault(&dir)));
    }
    if own == Some("vision") {
        let settings = paths.tool_process_dir("vision");
        dirs.extend(settings.and_then(|dir| vision_output(&paths, &dir)));
    }
    dirs
}

/// The folder in `tool-processes/` a program of ours keeps its settings in.
fn own_folder(command: &str) -> Option<&str> {
    let own = program_name(command)?.strip_prefix("aivyx-")?;
    if own == "kitchen-toolkit" {
        return Some("kitchen");
    }
    (first_party_tool(command).is_some() || own == "vision").then_some(own)
}

/// The folder `aivyx-vision` puts its images in, by its settings in `dir`, made
/// here for the same reason; none without an image backend. The same rule as
/// that program's own `config.rs`.
fn vision_output(paths: &InstancePaths, dir: &Path) -> Option<PathBuf> {
    let settings = std::fs::read_to_string(dir.join("config.toml")).ok()?;
    let settings: toml_edit::DocumentMut = settings.parse().ok()?;
    let output = match settings.get("mold")?.get("output_dir").and_then(|d| d.as_str()) {
        None => paths.home_data_dir()?.join("vision"),
        Some(dir) => match dir.strip_prefix("~/") {
            Some(rest) => paths.user_home()?.join(rest),
            None => PathBuf::from(dir),
        },
    };
    (output.is_absolute() && private_dir(&output).is_ok()).then_some(output)
}

/// What a tool program needs from PA's own environment beyond what every one
/// gets: the desktop's display for the one that works its windows, and
/// `access` (the `[access]` rules) for the one whose health checks reach the web.
pub fn tool_program_env(
    entry: &str,
    command: &str,
    access: &[(String, String)],
    var: impl Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    match program_name(command) {
        Some("aivyx-toolkit") => access.to_vec(),
        name if name == Some("aivyx-apps") || entry == aivyx_config::APPLICATIONS_PROCESS => {
            ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"]
                .into_iter()
                .filter_map(|name| Some((name.to_string(), var(name)?)))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn program_name(command: &str) -> Option<&str> {
    Path::new(command).file_name()?.to_str()
}

/// The vault that `aivyx-obsidian`'s settings in `dir` name: its tools work
/// there, and the sandbox hides everything it isn't told about.
fn obsidian_vault(dir: &Path) -> Option<PathBuf> {
    let settings = std::fs::read_to_string(dir.join("config.toml")).ok()?;
    let settings: toml_edit::DocumentMut = settings.parse().ok()?;
    let vault = PathBuf::from(settings.get("vault_path")?.as_str()?);
    (vault.is_absolute() && vault.is_dir()).then_some(vault)
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// How to get a tool program: the shell installer and the `.deb` ship
/// only `aivyx-pa`; the Docker image has them all.
pub fn tool_binary_help(binary: &str) -> String {
    format!("`{binary}` isn't installed. {}", tool_source_help(binary))
}

/// Where a first-party tool program comes from: `aivyx-pa tool-programs install`
/// first, then the Docker image or a build from source.
fn tool_source_help(binary: &str) -> String {
    format!(
        "Install the tool programs for this version with:\n\
         \n    aivyx-pa tool-programs install\n\
         \nThe .deb and the Docker image include them already. Or build `{binary}` from \
         source:\n\
         \n    git clone https://github.com/Aivyx-Agent/aivyx-pa && cd aivyx-pa\n    \
         cargo install --locked --path crates/{binary}\n"
    )
}

/// A tool program beside `aivyx-pa` (`exe_dir`), else on `PATH`.
pub(crate) fn find_tool_program(name: &str, exe_dir: Option<&Path>) -> Option<PathBuf> {
    exe_dir
        .map(|dir| dir.join(name))
        .filter(|p| p.is_file())
        .or_else(|| binary_on_path(name))
}

/// The tool program `found`, or, when it wasn't, how to get it and its
/// path if the operator has one. `None`: stop (a blank answer).
fn binary_or_ask(
    binary: &str,
    found: Option<PathBuf>,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<Option<PathBuf>, String> {
    if found.is_some() {
        return Ok(found);
    }
    writeln!(writer, "\n{}", tool_binary_help(binary)).map_err(|e| format!("write error: {e}"))?;
    let typed = prompt_line(
        &format!("If you have `{binary}` elsewhere, its path (Enter to stop here): "),
        reader,
        writer,
    )?;
    Ok((!typed.is_empty()).then(|| PathBuf::from(typed)))
}

fn binary_on_path(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|d| d.join(program))
        .find(|p| p.exists())
}

/// `aivyx-pa connect [service]` entry point.
pub async fn run_connect(service: Option<&str>) -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "$HOME is unset; cannot locate config".to_string())?;
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut writer = std::io::stderr();

    let key = match service {
        None => return list_services(&mut writer, &home),
        Some(k) => k,
    };
    // Chapter Mise — the kitchen vertical is non-OAuth; route it to its own flow.
    if key.trim().eq_ignore_ascii_case("kitchen") {
        return crate::connect_kitchen::run_connect_kitchen(&mut reader, &mut writer, &home).await;
    }
    if let Some(hint) = tool_process_hint(key) {
        return Err(hint);
    }
    let svc = find_service(key).ok_or_else(|| {
        let known = SERVICES
            .iter()
            .map(|s| s.key)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "unknown service `{key}`. Connectable: {known}. \
             Run `aivyx-pa connect` to list them."
        )
    })?;

    run_onboarding(&mut reader, &mut writer, svc, &home).await
}

async fn run_onboarding(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
    svc: &ConnectService,
    home: &Path,
) -> Result<(), String> {
    if svc.is_connected(home)
        && !prompt_yes_no(
            &format!(
                "{} is already connected. Re-connect (replaces the \
                 stored credentials)?",
                svc.display
            ),
            false,
            reader,
            writer,
        )?
    {
        writeln!(writer, "Keeping the existing connection.")
            .map_err(|e| format!("write error: {e}"))?;
        return Ok(());
    }

    // Onboarding audit 3 (M3): find the tool program before the Google
    // Cloud steps, since the released installer ships only `aivyx-pa`.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let mut found = resolve_service_binary(svc, exe_dir.as_deref());
    // Offer to fetch the tool programs right here (pre-launch audit S2).
    if found.is_none()
        && let Some(target) = crate::tools_install::release_target()
        && let Some(dir) = exe_dir.as_deref()
        && prompt_yes_no(
            &format!(
                "`{}` isn't installed. Download the tool programs for this version now \
                 (`aivyx-pa tool-programs install`)?",
                svc.binary
            ),
            true,
            reader,
            writer,
        )?
    {
        match crate::tools_install::install(
            crate::tools_install::RELEASES,
            env!("CARGO_PKG_VERSION"),
            target,
            dir,
            writer,
        )
        .await
        {
            Ok(_) => found = resolve_service_binary(svc, exe_dir.as_deref()),
            Err(e) => writeln!(writer, "  {e}").map_err(|e| format!("write error: {e}"))?,
        }
    }
    let Some(binary) = binary_or_ask(svc.binary, found, reader, writer)? else {
        writeln!(writer, "Stopped before changing anything.")
            .map_err(|e| format!("write error: {e}"))?;
        return Ok(());
    };

    let (client_id, client_secret) = collect_credentials(reader, writer, svc)?;
    let path = write_oauth_config(svc, home, &client_id, &client_secret)?;
    writeln!(writer, "\nWrote {}.", path.display()).map_err(|e| format!("write error: {e}"))?;

    writeln!(
        writer,
        "\nOpening the consent flow via {} — follow the browser \
         prompt…",
        binary.display()
    )
    .map_err(|e| format!("write error: {e}"))?;

    // Shell out to the tested per-service `auth init` (loopback +
    // consent + token exchange). Inherits stdio so the consent URL
    // and the operator's browser interaction happen live. The dance
    // itself is operator-verified, not unit-tested (no Google in CI).
    let status = tokio::process::Command::new(&binary)
        .arg("auth")
        .arg("init")
        .status()
        .await
        .map_err(|e| format!("failed to run {}: {e}", binary.display()))?;

    if !status.success() || !svc.is_connected(home) {
        return Err(format!(
            "{} connection did not complete. Re-run `aivyx-pa connect {}` \
             to try again.",
            svc.display, svc.key
        ));
    }

    writeln!(writer, "\n✓ {} is connected.", svc.display)
        .map_err(|e| format!("write error: {e}"))?;

    offer_tool_process_wiring(reader, writer, svc, &binary)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Part A — offer to wire [[tool_process]] into aivyx-pa.toml.
// ---------------------------------------------------------------------------

/// Find the operator's `aivyx-pa.toml` where every command looks for it
/// (`aivyx_config::resolve_config_path`), if it exists.
pub fn find_aivyx_toml() -> Option<PathBuf> {
    let path = aivyx_config::resolve_config_path();
    path.exists().then_some(path)
}

/// Is a `[[tool_process]]` with this `name` already present?
pub fn tool_process_present(doc: &toml_edit::DocumentMut, name: &str) -> bool {
    doc.get("tool_process")
        .and_then(|i| i.as_array_of_tables())
        .map(|arr| {
            arr.iter()
                .any(|t| t.get("name").and_then(|v| v.as_str()) == Some(name))
        })
        .unwrap_or(false)
}

/// Whether a `[[tool_process]]` runs `binary`, whatever the entry is called
/// and wherever the program is: a pack names its entries itself.
pub fn tool_program_present(doc: &toml_edit::DocumentMut, binary: &str) -> bool {
    doc.get("tool_process").and_then(|i| i.as_array_of_tables()).is_some_and(|entries| {
        entries.iter().any(|t| {
            t.get("command").and_then(|v| v.as_str()).and_then(program_name) == Some(binary)
        })
    })
}

/// `text`, read from the `aivyx-pa.toml` at `path`, to edit. The error names
/// the line without quoting it: the file may hold tokens.
pub(crate) fn parse_config(path: &Path, text: &str) -> Result<toml_edit::DocumentMut, String> {
    text.parse().map_err(|e: toml_edit::TomlError| {
        let problem = aivyx_instance::toml_problem(text, e.message(), e.span());
        format!("parse {}: {problem}", path.display())
    })
}

/// Append a `[[tool_process]]` entry (name + command) to the doc,
/// preserving everything else. Caller checks
/// [`tool_process_present`] first.
pub fn append_tool_process(doc: &mut toml_edit::DocumentMut, name: &str, command: &str) {
    use toml_edit::{Item, Table, value};
    let mut t = Table::new();
    t["name"] = value(name);
    t["command"] = value(command);
    let entry = doc
        .entry("tool_process")
        .or_insert_with(|| Item::ArrayOfTables(Default::default()));
    if let Some(aot) = entry.as_array_of_tables_mut() {
        aot.push(t);
    }
}

fn offer_tool_process_wiring(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
    svc: &ConnectService,
    binary: &Path,
) -> Result<(), String> {
    let Some(toml_path) = find_aivyx_toml() else {
        writeln!(
            writer,
            "\nAdd this to your aivyx-pa.toml to enable the tool:\n\n\
             [[tool_process]]\nname = \"{}\"\ncommand = \"{}\"",
            svc.key,
            binary.display()
        )
        .map_err(|e| format!("write error: {e}"))?;
        return Ok(());
    };

    let body = std::fs::read_to_string(&toml_path)
        .map_err(|e| format!("read {}: {e}", toml_path.display()))?;
    let mut doc = parse_config(&toml_path, &body)?;
    if tool_process_present(&doc, svc.key) {
        writeln!(
            writer,
            "Your aivyx-pa.toml already has a `{}` tool — you're all set.",
            svc.key
        )
        .map_err(|e| format!("write error: {e}"))?;
        return Ok(());
    }
    if !prompt_yes_no(
        &format!(
            "Add a [[tool_process]] entry for {} to {}?",
            svc.display,
            toml_path.display()
        ),
        true,
        reader,
        writer,
    )? {
        return Ok(());
    }
    append_tool_process(&mut doc, svc.key, &binary.to_string_lossy());
    aivyx_config::config_write::write_toml_0600(&toml_path, &doc.to_string()).map_err(|e| e.to_string())?;
    writeln!(
        writer,
        "Added `{}` to {}. Restart the daemon to load it.",
        svc.key,
        toml_path.display()
    )
    .map_err(|e| format!("write error: {e}"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Part B — conversational surfacing of an unauthenticated tool.
// ---------------------------------------------------------------------------

/// Map a `[[tool_process]]` `command` to a known connectable
/// service by binary file name (e.g. `/opt/bin/aivyx-gmail` →
/// gmail).
pub fn service_for_command(command: &str) -> Option<&'static ConnectService> {
    let file = Path::new(command)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(command);
    SERVICES.iter().find(|s| s.binary == file)
}

/// If `command` is a Google service that is configured but NOT yet
/// authenticated (no `tokens.json`), return the operator-facing
/// fix. The daemon surfaces this at tool-process startup so a
/// missing connection names its own remedy.
pub fn unauthenticated_hint(command: &str, home: &Path) -> Option<String> {
    let svc = service_for_command(command)?;
    if svc.is_connected(home) {
        return None;
    }
    Some(format!(
        "tool process {:?} is configured but not authenticated — \
         run `aivyx-pa connect {}` to connect {}",
        svc.binary, svc.key, svc.display
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_lookup_is_case_insensitive_and_total() {
        assert_eq!(find_service("gmail").unwrap().binary, "aivyx-gmail");
        assert_eq!(find_service("  Drive ").unwrap().key, "drive");
        assert_eq!(find_service("CALENDAR").unwrap().display, "Google Calendar");
        assert!(find_service("notion").is_none()); // deferred
        assert!(find_service("nope").is_none());
        // Every service has a distinct loopback port.
        let mut ports: Vec<u16> = SERVICES.iter().map(|s| s.redirect_port).collect();
        ports.sort();
        ports.dedup();
        assert_eq!(ports.len(), SERVICES.len());
    }

    #[test]
    fn paths_anchor_under_the_tool_process_dir() {
        let svc = find_service("gmail").unwrap();
        let home = Path::new("/home/op");
        assert_eq!(
            svc.config_path(home),
            Path::new("/home/op/.aivyx-pa/tool-processes/gmail/config.toml")
        );
        assert_eq!(
            svc.token_path(home),
            Path::new("/home/op/.aivyx-pa/tool-processes/gmail/tokens.json")
        );
        assert_eq!(svc.redirect_uri(), "http://127.0.0.1:8765/callback");
    }

    #[test]
    fn config_toml_renders_minimal_and_escapes() {
        let s = render_oauth_config_toml(
            "id.apps.googleusercontent.com",
            "sec\"ret\\x",
            "http://127.0.0.1:8765/callback",
        );
        // Parses as valid TOML with the three fields, no scopes.
        let doc: toml_edit::DocumentMut = s.parse().expect("valid TOML");
        assert_eq!(
            doc["client_id"].as_str(),
            Some("id.apps.googleusercontent.com")
        );
        assert_eq!(doc["client_secret"].as_str(), Some("sec\"ret\\x"));
        assert_eq!(
            doc["redirect_uri"].as_str(),
            Some("http://127.0.0.1:8765/callback")
        );
        assert!(doc.get("scopes").is_none());
    }

    #[test]
    fn a_tool_process_integration_gets_setup_steps_not_unknown_service() {
        let hint = tool_process_hint("Toolkit").expect("toolkit is a known integration");
        assert!(hint.contains("[[tool_process]]\nname = \"toolkit\"\ncommand = \"aivyx-toolkit\""), "{hint}");
        assert!(hint.contains("docs/INSTALL.md"), "{hint}");
        assert!(!hint.contains("unknown service"), "{hint}");
        // Where the program comes from (the installer ships only aivyx-pa).
        assert!(hint.contains("cargo install --locked --path crates/aivyx-toolkit"), "{hint}");
        // aivyx-vision lives in its own repository: no build line from this one.
        let vision = tool_process_hint("vision").unwrap();
        assert!(!vision.contains("crates/aivyx-vision"), "{vision}");
        for key in ["notion", "obsidian", "n8n", "vision"] {
            assert!(tool_process_hint(key).is_some(), "{key}");
        }
        for key in ["gmail", "calendar", "nonsense"] {
            assert!(tool_process_hint(key).is_none(), "{key}");
        }
    }

    #[test]
    fn list_services_shows_status() {
        let tmp = std::env::temp_dir().join(format!("aivyx-list-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        // Mark gmail connected.
        let g = find_service("gmail").unwrap();
        std::fs::create_dir_all(g.process_dir(&tmp)).unwrap();
        std::fs::write(g.token_path(&tmp), "{}").unwrap();
        let mut out: Vec<u8> = Vec::new();
        list_services(&mut out, &tmp).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("gmail") && s.contains("connected"));
        assert!(s.contains("calendar") && s.contains("not connected"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn collect_credentials_guides_through_the_steps_google_requires() {
        let svc = find_service("gmail").unwrap();
        // A blank Client Secret is re-asked; the values come back.
        let input = b"the-client-id\n\nthe-secret\n".to_vec();
        let mut reader = std::io::Cursor::new(input);
        let mut writer: Vec<u8> = Vec::new();
        let (id, secret) = collect_credentials(&mut reader, &mut writer, svc).unwrap();
        assert_eq!(id, "the-client-id");
        assert_eq!(secret, "the-secret");
        let shown = String::from_utf8_lossy(&writer);
        assert!(shown.contains("Gmail API"), "{shown}");
        // Google refuses to create the client, or to sign in, without these.
        assert!(shown.contains("OAuth consent screen"), "{shown}");
        assert!(shown.contains("test user"), "{shown}");
        assert!(shown.contains("Desktop app"), "{shown}");
        // A Desktop app client has no redirect-URI field to fill in.
        assert!(!shown.contains("Authorized redirect URI"), "{shown}");
        assert!(shown.contains("can't be empty"), "{shown}");
    }

    #[test]
    fn a_blank_client_id_cancels_instead_of_asking_forever() {
        let svc = find_service("gmail").unwrap();
        let mut reader = std::io::Cursor::new(b"\n".to_vec());
        let mut writer: Vec<u8> = Vec::new();
        let err = collect_credentials(&mut reader, &mut writer, svc).unwrap_err();
        assert!(err.contains("nothing was changed"), "{err}");
        assert!(err.contains("aivyx-pa connect gmail"), "{err}");
    }

    #[test]
    fn first_party_tools_are_known_by_file_name() {
        assert_eq!(first_party_tool("aivyx-gmail"), Some("aivyx-gmail"));
        assert_eq!(first_party_tool("/usr/local/bin/aivyx-toolkit"), Some("aivyx-toolkit"));
        assert_eq!(first_party_tool("my-own-tool"), None);
        assert_eq!(first_party_tool("aivyx-pa"), None);
        for svc in SERVICES {
            assert_eq!(first_party_tool(svc.binary), Some(svc.binary), "{}", svc.binary);
        }
    }

    #[test]
    fn an_image_program_may_write_where_its_settings_say() {
        let home = tempfile::tempdir().unwrap();
        let settings = home.path().join("settings");
        std::fs::create_dir_all(&settings).unwrap();
        let paths = InstancePaths::with_home(home.path()).unwrap();
        // No image backend, so no folder of images.
        std::fs::write(settings.join("config.toml"), "model = \"m\"").unwrap();
        assert_eq!(vision_output(&paths, &settings), None);
        std::fs::write(settings.join("config.toml"), "[mold]\nbroker_url = \"x\"").unwrap();
        let usual = home.path().join(".local/share/aivyx-pa/vision");
        assert_eq!(vision_output(&paths, &settings), Some(usual.clone()));
        assert!(usual.is_dir(), "the sandbox can't show a folder that isn't there");
        std::fs::write(settings.join("config.toml"), "[mold]\noutput_dir = \"~/pictures\"").unwrap();
        assert_eq!(vision_output(&paths, &settings), Some(home.path().join("pictures")));
        std::fs::write(settings.join("config.toml"), "[mold]\noutput_dir = \"pictures\"").unwrap();
        assert_eq!(vision_output(&paths, &settings), None);
    }

    #[test]
    fn only_the_programs_that_need_it_get_the_display_and_the_access_rules() {
        let access = [("AIVYX_PA_WEB_ALLOW_PRIVATE".to_string(), "1".to_string())];
        let var = |name: &str| (name != "XAUTHORITY").then(|| format!("<{name}>"));
        let names = |name: &str, command: &str| -> Vec<String> {
            let env = tool_program_env(name, command, &access, var);
            env.into_iter().map(|(k, _)| k).collect()
        };
        // `[applications] binary_path` may be called anything.
        assert_eq!(
            names("applications", "/opt/desktop-hands"),
            ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR"]
        );
        assert_eq!(names("mine", "/usr/bin/aivyx-apps").len(), 3);
        assert_eq!(names("toolkit", "aivyx-toolkit"), ["AIVYX_PA_WEB_ALLOW_PRIVATE"]);
        assert!(names("gmail", "aivyx-gmail").is_empty());
    }

    #[test]
    fn binary_or_ask_explains_how_to_get_a_missing_tool() {
        let mut out = Vec::new();
        let got = binary_or_ask("aivyx-gmail", None, &mut std::io::Cursor::new(b"\n" as &[u8]), &mut out)
            .unwrap();
        assert_eq!(got, None);
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("aivyx-pa tool-programs install"), "{shown}");
        assert!(shown.contains("cargo install --locked --path crates/aivyx-gmail"), "{shown}");

        let typed = binary_or_ask(
            "aivyx-gmail",
            None,
            &mut std::io::Cursor::new(b"/opt/aivyx-gmail\n" as &[u8]),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(typed, Some(PathBuf::from("/opt/aivyx-gmail")));

        let found = Some(PathBuf::from("/usr/bin/aivyx-gmail"));
        let mut quiet = Vec::new();
        let got = binary_or_ask(
            "aivyx-gmail",
            found.clone(),
            &mut std::io::Cursor::new(b"" as &[u8]),
            &mut quiet,
        )
        .unwrap();
        assert_eq!(got, found);
        assert!(quiet.is_empty(), "nothing asked when it's found");
    }

    #[test]
    fn resolve_binary_prefers_exe_sibling() {
        let tmp = std::env::temp_dir().join(format!("aivyx-bin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let svc = find_service("drive").unwrap();
        // A sibling of the exe dir resolves first (deterministic —
        // independent of whatever is on PATH).
        let sibling = tmp.join("aivyx-drive");
        std::fs::write(&sibling, "#!/bin/sh\n").unwrap();
        assert_eq!(resolve_service_binary(svc, Some(&tmp)), Some(sibling));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn append_tool_process_adds_when_absent_and_detects_present() {
        let mut doc: toml_edit::DocumentMut = "[agent]\nprovider = \"ollama\"\n".parse().unwrap();
        assert!(!tool_process_present(&doc, "gmail"));
        append_tool_process(&mut doc, "gmail", "/opt/bin/aivyx-gmail");
        assert!(tool_process_present(&doc, "gmail"));
        let s = doc.to_string();
        assert!(s.contains("[[tool_process]]"));
        assert!(s.contains("name = \"gmail\""));
        assert!(s.contains("command = \"/opt/bin/aivyx-gmail\""));
        // The original section survived.
        assert!(s.contains("[agent]"));
        // A second service appends a second entry.
        append_tool_process(&mut doc, "drive", "/opt/bin/aivyx-drive");
        assert!(tool_process_present(&doc, "drive"));
        assert!(tool_process_present(&doc, "gmail"));
    }

    #[test]
    fn service_for_command_matches_by_binary_basename() {
        assert_eq!(
            service_for_command("/opt/aivyx/bin/aivyx-gmail")
                .unwrap()
                .key,
            "gmail"
        );
        assert_eq!(service_for_command("aivyx-drive").unwrap().key, "drive");
        assert!(service_for_command("/usr/bin/some-other-tool").is_none());
    }

    #[test]
    fn unauthenticated_hint_only_when_configured_but_no_tokens() {
        let tmp = std::env::temp_dir().join(format!("aivyx-hint-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cmd = "/opt/bin/aivyx-gmail";
        // No tokens.json → hint names the fix.
        let hint = unauthenticated_hint(cmd, &tmp).expect("hint");
        assert!(hint.contains("aivyx-pa connect gmail"));
        // A non-service command → no hint.
        assert!(unauthenticated_hint("/usr/bin/ripgrep", &tmp).is_none());
        // Once tokens.json exists → no hint.
        let g = find_service("gmail").unwrap();
        std::fs::create_dir_all(g.process_dir(&tmp)).unwrap();
        std::fs::write(g.token_path(&tmp), "{}").unwrap();
        assert!(unauthenticated_hint(cmd, &tmp).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn write_then_connected_check_round_trips() {
        let tmp = std::env::temp_dir().join(format!("aivyx-connect-{}", uuid::Uuid::new_v4()));
        let svc = find_service("calendar").unwrap();
        // Not connected before, and no config yet.
        assert!(!svc.is_connected(&tmp));
        let path = write_oauth_config(svc, &tmp, "the-id", "the-secret").unwrap();
        assert!(path.exists());
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("client_id = \"the-id\""));
        assert!(body.contains("127.0.0.1:8766")); // calendar's port
        // Still "not connected" — config exists but no tokens.json.
        assert!(!svc.is_connected(&tmp));
        // Simulate a successful auth init writing tokens.json.
        std::fs::write(svc.token_path(&tmp), "{}").unwrap();
        assert!(svc.is_connected(&tmp));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn write_oauth_config_is_0600() {
        // Task 5 follow-up (final review) -- this write site was found to
        // still use a write-then-chmod two-step (a real, if narrow, window
        // at the default/umask mode) after the rest of Task 5 moved every
        // other config.toml write onto an atomic create-at-0600 pattern.
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir().join(format!("aivyx-connect-mode-{}", uuid::Uuid::new_v4()));
        let svc = find_service("gmail").unwrap();
        let path = write_oauth_config(svc, &tmp, "id", "secret").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn process_dir_for_named_instance() {
        use aivyx_instance::{BaseDirs, InstanceName};
        let dirs = BaseDirs {
            home: Some(PathBuf::from("/home/user")),
            xdg_config_home: Some(PathBuf::from("/etc/config")),
            xdg_data_home: Some(PathBuf::from("/var/data")),
            xdg_runtime_dir: Some(PathBuf::from("/run")),
        };
        let instance = InstancePaths::new(InstanceName::parse("research").unwrap(), dirs);
        let svc = find_service("gmail").unwrap();
        let p = svc.process_dir_for(&instance).expect("path");
        assert_eq!(
            p,
            PathBuf::from("/home/user/.aivyx-pa/instances/research/tool-processes/gmail")
        );
    }

    #[test]
    fn the_obsidian_tool_gets_its_vault() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("My Vault");
        assert_eq!(obsidian_vault(dir.path()), None);
        std::fs::write(dir.path().join("config.toml"), format!("vault_path = {vault:?}\n")).unwrap();
        assert_eq!(obsidian_vault(dir.path()), None, "bubblewrap can't show what isn't there");
        std::fs::create_dir(&vault).unwrap();
        assert_eq!(obsidian_vault(dir.path()), Some(vault));
        std::fs::write(dir.path().join("config.toml"), "vault_path = \"notes\"\n").unwrap();
        assert_eq!(obsidian_vault(dir.path()), None);
    }

    /// The sandbox hides every folder it isn't told about. The kitchen pack's
    /// entry is called `kitchen-toolkit`, its settings are in `kitchen`.
    #[test]
    fn each_program_sees_the_folder_its_settings_are_in() {
        assert_eq!(own_folder("/usr/bin/aivyx-drive"), Some("drive"));
        assert_eq!(own_folder("aivyx-vision"), Some("vision"));
        assert_eq!(own_folder("/packs/kitchen/1/bin/aivyx-kitchen-toolkit"), Some("kitchen"));
        assert_eq!(own_folder("/usr/bin/someone-elses"), None);
        assert_eq!(own_folder("/usr/bin/aivyx-someone-elses"), None);
    }
}

//! `aivyx-pa daemon install` — first-class persistent service (Chapter Anchor).
//!
//! A local-first agent meant to run for *days* needs a supported way to stay
//! running. Today the only paths are the Docker appliance (Chapter Harbor) and
//! the desktop app's autostart; the **bare daemon** — the default install — has
//! none, so on the dogfood rig we hand-rolled `loginctl enable-linger` +
//! `systemd-run`. No real user will do that. This module turns it into one
//! command.
//!
//! ## AN.0 design decisions
//!
//! - **Linux = a systemd *user* unit** at `~/.config/systemd/user/aivyx-pa-daemon.service`,
//!   plus `loginctl enable-linger <user>` so it runs **without an active login
//!   session** (the runs-for-days requirement). Not a system unit — no root, no
//!   sudo; the agent is the user's, not the machine's.
//! - **macOS = a launchd `LaunchAgent`** plist at
//!   `~/Library/LaunchAgents/com.aivyx-pa.daemon.plist` (rendered in AN.2).
//! - **Windows = out of scope** for now (documented; the desktop app covers it).
//! - **Command surface:** `aivyx-pa daemon install [--studio] [--no-start]` and
//!   `aivyx-pa daemon uninstall` (wired in AN.1).
//! - **Secret handling (the real decision):** the unit references an *optional*
//!   env file (`EnvironmentFile=-<path>`, mode `0o600`) rather than baking the
//!   passphrase into the unit (the hand-rolled rig version put `AIVYX_PA_PASSPHRASE`
//!   plaintext into the unit's `--setenv`, world-readable in `systemctl cat`).
//!   `daemon install` captures the passphrase (from the env or a prompt) and
//!   writes the `0o600` env file (AN.1); the **rendered unit carries no secret**,
//!   only the file path. Plaintext-at-rest under `0o600` is the same protection
//!   level as the redb store passphrase and the federation key; a keyring
//!   backend is a future enhancement.
//! - **Idempotent:** re-install overwrites the unit + reloads; uninstall stops,
//!   disables, and removes it. **No new capability base / no P10** — this is
//!   operator-facing management that shells out to `systemctl`/`launchctl`, not
//!   an agent tool.
//!
//! AN.0 ships the pure, tested render/plan layer below; AN.1 wires the CLI and
//! performs the side effects (write the unit, enable linger, `enable --now`).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The host service manager Anchor targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// systemd user unit + linger.
    Linux,
    /// launchd LaunchAgent (AN.2).
    MacOs,
    /// No supported service manager — `install` errors with guidance.
    Unsupported,
}

impl Platform {
    /// Detect the current host's service manager.
    pub fn detect() -> Self {
        if cfg!(target_os = "linux") {
            Platform::Linux
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Unsupported
        }
    }
}

/// The default instance's systemd unit name. Runtime code takes the
/// selected instance's name from [`selected_instance`] instead.
#[cfg(test)]
pub const SERVICE_UNIT: &str = "aivyx-pa-daemon.service"; // instance-paths: ok — default instance's name, asserted equal to InstancePaths in tests
/// The default instance's launchd label (macOS, AN.2).
#[cfg(test)]
pub const LAUNCHD_LABEL: &str = "com.aivyx-pa.daemon"; // instance-paths: ok — default instance's label, asserted equal to InstancePaths in tests

/// The instance this process serves (validated at startup in `main`).
fn selected_instance() -> aivyx_instance::InstancePaths {
    aivyx_instance::InstancePaths::current().unwrap_or_else(|_| default_instance())
}

fn default_instance() -> aivyx_instance::InstancePaths {
    aivyx_instance::InstancePaths::new(
        aivyx_instance::InstanceName::default_instance(),
        aivyx_instance::BaseDirs::from_process(),
    )
}

/// The `daemon.env` for `paths`, under the user config dir `config_dir`:
/// `<config_dir>/aivyx-pa/daemon.env` for the default instance (unchanged),
/// `<config_dir>/aivyx-pa/instances/<n>/daemon.env` otherwise.
fn env_file_path_in(config_dir: &Path, paths: &aivyx_instance::InstancePaths) -> PathBuf {
    aivyx_instance::InstancePaths::new(
        paths.name().clone(),
        aivyx_instance::BaseDirs {
            home: None,
            xdg_config_home: Some(config_dir.to_path_buf()),
            xdg_data_home: None,
            xdg_runtime_dir: None,
        },
    )
    .config_dir()
    .map(|d| d.join("daemon.env"))
    .unwrap_or_else(|| config_dir.join(ENV_FILE_REL))
}

/// Where the secret env file lives (referenced by the unit, written 0o600 by
/// `install`). Relative to the user's config dir.
pub const ENV_FILE_REL: &str = "aivyx-pa/daemon.env";

/// Compute the systemd unit name for a given instance.
pub fn systemd_unit_for(paths: &aivyx_instance::InstancePaths) -> String {
    paths.systemd_unit()
}

/// Compute the launchd label for a given instance.
pub fn launchd_label_for(paths: &aivyx_instance::InstancePaths) -> String {
    paths.launchd_label()
}

/// A resolved install plan — the concrete paths + contents an install will
/// write. Pure data so a `--dry-run`/preview (AN.1) can show exactly what will
/// happen before any side effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServicePlan {
    /// Where the unit/plist file goes.
    pub unit_path: PathBuf,
    /// The rendered unit/plist contents (carries **no secret**).
    pub unit_contents: String,
    /// The 0o600 env file the unit references (written separately by install).
    pub env_file_path: PathBuf,
}

/// Render the systemd **user** unit. Pure over its inputs so the exact bytes are
/// testable. The unit references the env file via `EnvironmentFile=-` (the `-`
/// makes it optional, so a missing/rotated secret file degrades to a clear
/// startup error rather than a unit that won't load).
/// Render the systemd unit for a given instance. Task 3: adds --instance for named instances.
pub fn render_systemd_unit_for(
    bin_path: &str,
    web_ui: bool,
    env_file: &str,
    working_dir: &str,
    paths: &aivyx_instance::InstancePaths,
) -> String {
    let web_ui_flag = if web_ui { " --studio" } else { "" };
    let instance_flag = if !paths.name().is_default() {
        format!(" --instance {}", paths.name().as_str())
    } else {
        String::new()
    };
    let config_env = explicit_config_path(working_dir)
        .map(|p| format!("Environment=AIVYX_PA_CONFIG_PATH={}\n", systemd_quote(&p)))
        .unwrap_or_default();
    let exec = systemd_quote(bin_path);
    // These two take the rest of the line as the path: no quoting, only `%`.
    let working_dir = working_dir.replace('%', "%%");
    let env_file = env_file.replace('%', "%%");
    format!(
        "[Unit]\n\
         Description=Aivyx personal-assistant daemon\n\
         Documentation=https://github.com/Aivyx-Agent/aivyx\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exec} daemon run{instance_flag}{web_ui_flag}\n\
         WorkingDirectory={working_dir}\n\
         {config_env}\
         EnvironmentFile=-{env_file}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

#[cfg(test)]
pub fn render_systemd_unit(
    bin_path: &str,
    web_ui: bool,
    env_file: &str,
    working_dir: &str,
) -> String {
    let paths = aivyx_instance::InstancePaths::current()
        .unwrap_or_else(|_| {
            // Fallback for default instance when env resolution fails
            aivyx_instance::InstancePaths::new(
                aivyx_instance::InstanceName::default_instance(),
                aivyx_instance::BaseDirs {
                    home: None,
                    xdg_config_home: None,
                    xdg_data_home: None,
                    xdg_runtime_dir: None,
                },
            )
        });
    render_systemd_unit_for(bin_path, web_ui, env_file, working_dir, &paths)
}

/// Render the 0o600 env file the unit references. The **only** place the
/// passphrase is written, and it lives at rest under owner-only permissions
/// (set by the caller) — never in the unit, never in the process table.
///
/// Anything but a plain word is double-quoted, with `\`, `"`, `$` and a
/// backtick escaped: systemd reads the file the way a shell would.
pub fn render_env_file(passphrase: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%=,".contains(c);
    if passphrase.chars().all(plain) {
        return format!("AIVYX_PA_PASSPHRASE={passphrase}\n");
    }
    let mut quoted = String::new();
    for c in passphrase.chars() {
        if "\\\"$`".contains(c) {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("AIVYX_PA_PASSPHRASE=\"{quoted}\"\n")
}

/// The passphrase in an env-file value: quoted by [`render_env_file`], or as
/// is, which is how older versions wrote it.
fn env_file_value(value: &str) -> String {
    let Some(quoted) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_string();
    };
    let mut out = String::new();
    let mut chars = quoted.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
    }
    out
}

/// Write the `daemon.env` file at `0600` from the moment it exists — never a
/// `write`-then-`chmod` window at a wider mode (Task 8, 2026-09-16 security
/// audit: the prior `std::fs::write` + `set_permissions_600` two-step here
/// left exactly that window, same TOCTOU class as Task 7's socket bind, but
/// for the file holding the actual master passphrase). Reuses
/// `connect::write_file_at_0600` — Task 5 already established this exact
/// atomic-0600 pattern in this crate for `config.toml`; no reason to invent
/// a third variant of it here.
fn write_env_file_secure(path: &Path, passphrase: &str) -> std::io::Result<()> {
    crate::connect::write_file_at_0600(path, render_env_file(passphrase).as_bytes())
}

/// Where a saved passphrase lives on a machine without an OS keyring: the
/// same `0600` file the service unit reads, so `aivyx-pa`, a daemon it
/// starts, and the installed service all find it.
pub fn passphrase_file_path() -> Result<PathBuf, String> {
    Ok(env_file_path_in(&user_config_dir()?, &selected_instance()))
}

/// Save the passphrase to [`passphrase_file_path`] (owner-only from the
/// moment it exists). Used by `init` when there's no keyring.
pub fn save_passphrase_file(passphrase: &str) -> Result<PathBuf, String> {
    let path = passphrase_file_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create config dir {}: {e}", parent.display()))?;
    }
    write_env_file_secure(&path, passphrase)
        .map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(path)
}

/// The passphrase saved in `path`, if there is one. A file other users can
/// read is refused (like ssh with a private key), so a loosened mode never
/// silently becomes the way the store is opened.
pub fn read_passphrase_file(path: &Path) -> Result<Option<String>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(None);
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map(|m| m.permissions().mode())
            .unwrap_or(0);
        if mode & 0o077 != 0 {
            return Err(format!(
                "not using the saved passphrase in {}: other users can read it \
                 (run `chmod 600 {}`)",
                path.display(),
                path.display()
            ));
        }
    }
    Ok(text
        .lines()
        .find_map(|l| l.strip_prefix("AIVYX_PA_PASSPHRASE="))
        .map(env_file_value)
        .filter(|p| !p.is_empty()))
}

/// Whether this machine has a service manager `daemon install` can use: on
/// Linux a reachable systemd *user* session (absent over plain SSH, in
/// containers, or on non-systemd distros).
pub fn service_manager_available() -> bool {
    match Platform::detect() {
        Platform::Linux => std::process::Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success()),
        Platform::MacOs => true,
        Platform::Unsupported => false,
    }
}

/// Why a background service can't be installed here, in the operator's terms.
pub const NO_SERVICE_MANAGER: &str = "there's no systemd user session here (common over SSH, \
     in containers and on non-systemd systems), so aivyx-pa can't install itself as a \
     background service from this shell. Start the daemon with `aivyx-pa daemon run`, or run \
     `aivyx-pa daemon install` from a desktop login.";

/// Compute the concrete Linux install plan — pure over its inputs so the paths
/// and unit contents are testable without touching the real home or running any
/// command.
#[cfg(test)]
pub fn plan_linux(
    config_dir: &Path,
    bin_path: &str,
    working_dir: &str,
    web_ui: bool,
) -> ServicePlan {
    plan_linux_for(config_dir, bin_path, working_dir, web_ui, &default_instance())
}

/// [`plan_linux`] for a specific instance: its own unit name, its own
/// `daemon.env`, and `--instance <n>` in `ExecStart` for a named instance.
pub fn plan_linux_for(
    config_dir: &Path,
    bin_path: &str,
    working_dir: &str,
    web_ui: bool,
    paths: &aivyx_instance::InstancePaths,
) -> ServicePlan {
    let unit_path = config_dir.join("systemd/user").join(systemd_unit_for(paths));
    let env_file_path = env_file_path_in(config_dir, paths);
    let unit_contents = render_systemd_unit_for(
        bin_path,
        web_ui,
        &env_file_path.display().to_string(),
        working_dir,
        paths,
    );
    ServicePlan {
        unit_path,
        unit_contents,
        env_file_path,
    }
}

/// `aivyx-pa daemon install` — install + (by default) start the daemon as a
/// persistent user service. Linux now; macOS in AN.2.
pub fn run_install(web_ui: bool, start: bool) -> Result<(), String> {
    run_install_with(web_ui, start, None)
}

/// [`run_install`] with the passphrase already known (First-run D2: `init`
/// just had the operator choose it), so it isn't asked for again.
pub fn run_install_with(
    web_ui: bool,
    start: bool,
    passphrase: Option<String>,
) -> Result<(), String> {
    match Platform::detect() {
        Platform::Linux => install_linux(web_ui, start, passphrase),
        Platform::MacOs => install_macos(web_ui, start, passphrase),
        Platform::Unsupported => Err(
            "no supported service manager on this platform — run `aivyx-pa daemon run` \
             directly, or use the Docker appliance (https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/INSTALL.md)."
                .into(),
        ),
    }
}

/// `aivyx-pa daemon uninstall` — stop, disable, and remove the service.
pub fn run_uninstall() -> Result<(), String> {
    match Platform::detect() {
        Platform::Linux => uninstall_linux(),
        Platform::MacOs => uninstall_macos(),
        Platform::Unsupported => Err("no service was installed by aivyx-pa on this platform.".into()),
    }
}

/// The installed unit/plist path, if the service is installed on this host.
/// `None` when not installed (or unsupported platform). Used by `aivyx-pa doctor`.
pub fn installed_unit_path() -> Option<PathBuf> {
    installed_unit_path_for(&selected_instance())
}

/// [`installed_unit_path`] for a specific instance (used by
/// `instances remove`, which acts on an instance other than its own).
pub fn installed_unit_path_for(paths: &aivyx_instance::InstancePaths) -> Option<PathBuf> {
    let path = match Platform::detect() {
        Platform::Linux => user_config_dir()
            .ok()?
            .join("systemd/user")
            .join(systemd_unit_for(paths)),
        Platform::MacOs => macos_plist_path_for(paths).ok()?,
        Platform::Unsupported => return None,
    };
    path.exists().then_some(path)
}

/// Best-effort liveness of the installed service. `None` when it can't be
/// determined (unsupported platform, or the query command isn't available).
pub fn is_active() -> Option<bool> {
    match Platform::detect() {
        Platform::Linux => {
            let out = Command::new("systemctl")
                .args(["--user", "is-active", &systemd_unit_for(&selected_instance())])
                .output()
                .ok()?;
            Some(String::from_utf8_lossy(&out.stdout).trim() == "active")
        }
        Platform::MacOs => {
            let uid = current_uid().ok()?;
            let out = Command::new("launchctl")
                .args([
                    "print",
                    &format!("gui/{uid}/{}", launchd_label_for(&selected_instance())),
                ])
                .output()
                .ok()?;
            Some(out.status.success())
        }
        Platform::Unsupported => None,
    }
}

fn install_linux(web_ui: bool, start: bool, known: Option<String>) -> Result<(), String> {
    // Check before writing anything: without a user session every step
    // below fails, and a half-install used to be left behind.
    if !service_manager_available() {
        return Err(NO_SERVICE_MANAGER.to_string());
    }
    let bin = current_exe_path()?;
    let config_dir = user_config_dir()?;
    let working_dir = install_working_dir();
    let instance = selected_instance();
    let unit = systemd_unit_for(&instance);
    let unit_stem = unit.trim_end_matches(".service").to_string();
    let plan = plan_linux_for(&config_dir, &bin, &working_dir, web_ui, &instance);

    // The passphrase: env first (the established policy), else a no-echo prompt.
    let passphrase = match known {
        Some(p) => p,
        None => resolve_passphrase()?,
    };

    crate::card::check_passphrase(&passphrase)?;

    let before = Before::of(&[&plan.unit_path, &plan.env_file_path]);
    let was_installed = plan.unit_path.exists();
    let install = || -> Result<(), String> {
        for path in [&plan.env_file_path, &plan.unit_path] {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create {}: {e}", parent.display()))?;
            }
        }
        // The 0o600 env file (the only secret on disk), then the unit.
        write_env_file_secure(&plan.env_file_path, &passphrase)
            .map_err(|e| format!("write env file: {e}"))?;
        std::fs::write(&plan.unit_path, &plan.unit_contents)
            .map_err(|e| format!("write unit {}: {e}", plan.unit_path.display()))?;
        // Linger so the service runs without an active login session (runs-for-days).
        run_cmd("loginctl", &["enable-linger", &current_user()?])?;
        run_cmd("systemctl", &["--user", "daemon-reload"])?;
        run_cmd("systemctl", &["--user", "enable", &unit])?;
        if start {
            // restart (not just start) so a re-install picks up the new unit/env.
            run_cmd("systemctl", &["--user", "restart", &unit])?;
        }
        Ok(())
    };
    if let Err(e) = install() {
        // Put back what was there: a failed install leaves neither a dead
        // unit nor a stray passphrase, and a failed re-install keeps the
        // service that worked.
        if !was_installed {
            let _ = run_cmd("systemctl", &["--user", "disable", &unit]);
        }
        before.restore();
        let _ = run_cmd("systemctl", &["--user", "daemon-reload"]);
        if was_installed && start {
            let _ = run_cmd("systemctl", &["--user", "restart", &unit]);
        }
        return Err(if was_installed {
            format!("{e} (the service is back as it was)")
        } else {
            format!("{e} (nothing was left installed)")
        });
    }

    eprintln!(
        "aivyx-pa daemon: installed as a user service.\n  \
         unit:   {}\n  \
         env:    {} (0600)\n  \
         status: systemctl --user status {unit_stem}\n  \
         logs:   journalctl --user -u {unit_stem} -f{}",
        plan.unit_path.display(),
        plan.env_file_path.display(),
        if start {
            "\n  (started; runs across reboots via linger)".to_string()
        } else {
            format!("\n  (enabled; start with `systemctl --user start {unit_stem}`)")
        },
    );
    Ok(())
}

fn uninstall_linux() -> Result<(), String> {
    let config_dir = user_config_dir()?;
    let instance = selected_instance();
    let unit = systemd_unit_for(&instance);
    let unit_path = config_dir.join("systemd/user").join(&unit);
    let env_file_path = env_file_path_in(&config_dir, &instance);

    // Stop + disable; ignore failures (the unit may already be gone/stopped).
    let _ = run_cmd("systemctl", &["--user", "disable", "--now", &unit]);

    let removed = remove_installed(&unit_path, &env_file_path)?;
    let _ = run_cmd("systemctl", &["--user", "daemon-reload"]);

    if removed {
        eprintln!(
            "aivyx-pa daemon: service uninstalled (unit + env file removed). \
             Linger was left enabled; disable with `loginctl disable-linger`."
        );
    } else {
        eprintln!("aivyx-pa daemon: no installed service found — nothing to remove.");
    }
    Ok(())
}

/// Render the launchd `LaunchAgent` plist.
///
/// Unlike systemd, launchd has **no `EnvironmentFile` equivalent**, so the
/// passphrase rides the plist's `EnvironmentVariables` (the standard launchd
/// pattern) — the plist itself is therefore written `0o600`. This is the one
/// place macOS differs from Linux's secret-out-of-the-unit design; the at-rest
/// protection (owner-only) is the same. (A future enhancement could teach the
/// daemon a passphrase-*file* source for parity.) All interpolated values are
/// XML-escaped so a `&`/`<` in a path or passphrase can't break the plist.
/// `KeepAlive`/`SuccessfulExit=false` mirrors systemd's `Restart=on-failure`
/// (restart on crash, but honor a clean `daemon stop`).
#[cfg(test)]
pub fn render_launchd_plist(
    bin_path: &str,
    web_ui: bool,
    working_dir: &str,
    passphrase: &str,
) -> String {
    render_launchd_plist_for(bin_path, web_ui, working_dir, passphrase, &default_instance())
}

/// [`render_launchd_plist`] for a specific instance: its own label, and
/// `--instance <n>` in the program arguments for a named instance.
pub fn render_launchd_plist_for(
    bin_path: &str,
    web_ui: bool,
    working_dir: &str,
    passphrase: &str,
    paths: &aivyx_instance::InstancePaths,
) -> String {
    let mut program_args = format!(
        "        <string>{}</string>\n        <string>daemon</string>\n        <string>run</string>\n",
        xml_escape(bin_path),
    );
    if !paths.name().is_default() {
        program_args.push_str(&format!(
            "        <string>--instance</string>\n        <string>{}</string>\n",
            xml_escape(paths.name().as_str()),
        ));
    }
    if web_ui {
        program_args.push_str("        <string>--studio</string>\n");
    }
    let config_env = explicit_config_path(working_dir)
        .map(|p| {
            format!(
                "        <key>AIVYX_PA_CONFIG_PATH</key>\n        <string>{}</string>\n",
                xml_escape(&p)
            )
        })
        .unwrap_or_default();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20   <key>Label</key>\n    <string>{label}</string>\n\
         \x20   <key>ProgramArguments</key>\n    <array>\n{program_args}    </array>\n\
         \x20   <key>WorkingDirectory</key>\n    <string>{workdir}</string>\n\
         \x20   <key>EnvironmentVariables</key>\n    <dict>\n\
         \x20       <key>AIVYX_PA_PASSPHRASE</key>\n        <string>{pass}</string>\n{config_env}    </dict>\n\
         \x20   <key>RunAtLoad</key>\n    <true/>\n\
         \x20   <key>KeepAlive</key>\n    <dict>\n        <key>SuccessfulExit</key>\n        <false/>\n    </dict>\n\
         </dict>\n\
         </plist>\n",
        label = xml_escape(&launchd_label_for(paths)),
        workdir = xml_escape(working_dir),
        pass = xml_escape(passphrase),
    )
}

/// Minimal XML text escaping for plist string values.
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn macos_plist_path() -> Result<PathBuf, String> {
    macos_plist_path_for(&selected_instance())
}

fn macos_plist_path_for(paths: &aivyx_instance::InstancePaths) -> Result<PathBuf, String> {
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", launchd_label_for(paths))))
}

fn install_macos(web_ui: bool, start: bool, known: Option<String>) -> Result<(), String> {
    let bin = current_exe_path()?;
    let working_dir = install_working_dir();
    let passphrase = match known {
        Some(p) => p,
        None => resolve_passphrase()?,
    };
    crate::card::check_passphrase(&passphrase)?;
    let plist_path = macos_plist_path()?;
    let before = Before::of(&[&plist_path]);

    if let Some(parent) = plist_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create LaunchAgents dir: {e}"))?;
    }
    crate::connect::write_file_at_0600(
        &plist_path,
        render_launchd_plist_for(&bin, web_ui, &working_dir, &passphrase, &selected_instance())
            .as_bytes(),
    )
    .map_err(|e| format!("write plist {}: {e}", plist_path.display()))?;

    if start {
        let uid = current_uid()?;
        let domain = format!("gui/{uid}");
        let plist = plist_path.display().to_string();
        // bootout first so a re-install replaces a running agent (idempotent);
        // ignore the error when nothing is loaded yet.
        let _ = run_cmd(
            "launchctl",
            &["bootout", &format!("{domain}/{}", launchd_label_for(&selected_instance()))],
        );
        if let Err(e) = run_cmd("launchctl", &["bootstrap", &domain, &plist]) {
            // The plist carries the passphrase: don't leave it behind for an
            // agent that never loaded (same as the Linux path's rollback).
            before.restore();
            if !plist_path.exists() {
                return Err(format!("{e} (nothing was left installed)"));
            }
            let _ = run_cmd("launchctl", &["bootstrap", &domain, &plist]);
            return Err(format!("{e} (the service is back as it was)"));
        }
        let _ = run_cmd(
            "launchctl",
            &["enable", &format!("{domain}/{}", launchd_label_for(&selected_instance()))],
        );
    }

    eprintln!(
        "aivyx-pa daemon: installed as a launchd LaunchAgent.\n  \
         plist:  {} (0600 — carries the passphrase)\n  \
         logs:   log show --predicate 'process == \"aivyx-pa\"'{}",
        plist_path.display(),
        if start {
            "\n  (started; runs at login)"
        } else {
            "\n  (written; load with `launchctl bootstrap gui/$(id -u) <plist>`)"
        },
    );
    Ok(())
}

fn uninstall_macos() -> Result<(), String> {
    let plist_path = macos_plist_path()?;
    if let Ok(uid) = current_uid() {
        let _ = run_cmd(
            "launchctl",
            &["bootout", &format!("gui/{uid}/{}", launchd_label_for(&selected_instance()))],
        );
    }
    let mut removed = false;
    if plist_path.exists() {
        std::fs::remove_file(&plist_path)
            .map_err(|e| format!("remove plist {}: {e}", plist_path.display()))?;
        removed = true;
    }
    if removed {
        eprintln!("aivyx-pa daemon: launchd service uninstalled (plist removed).");
    } else {
        eprintln!("aivyx-pa daemon: no installed service found — nothing to remove.");
    }
    Ok(())
}

fn current_uid() -> Result<String, String> {
    let out = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|e| format!("resolve uid via `id -u`: {e}"))?;
    if !out.status.success() {
        return Err("`id -u` failed".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The passphrase for the unattended service: `AIVYX_PA_PASSPHRASE` if
/// set+non-empty (the established policy), else the OS keyring (Chapter
/// Keyring — Task 8, 2026-09-16 security audit: this used to skip straight
/// to the prompt/file-write fallback without ever checking the keyring,
/// unlike the daemon's own startup path, `select_passphrase_source` in
/// `aivyx.rs`), else a no-echo prompt.
fn resolve_passphrase() -> Result<String, String> {
    resolve_passphrase_with(aivyx_channel::keyring_store::retrieve)
}

/// Testable core of [`resolve_passphrase`]. Takes the keyring lookup as a
/// parameter rather than calling `keyring_store::retrieve` directly: the OS
/// keyring's `mock` backend builds a fresh, independent credential per
/// `Entry::new` (documented in `keyring_store`'s own tests), so it can't
/// model a store-then-retrieve round trip the way a real Secret Service /
/// Keychain does — dependency injection is what actually makes "the keyring
/// is checked before prompting" testable here.
fn resolve_passphrase_with(
    keyring_retrieve: impl FnOnce() -> Result<
        Option<secrecy::SecretString>,
        aivyx_channel::keyring_store::KeyringError,
    >,
) -> Result<String, String> {
    if let Ok(v) = std::env::var("AIVYX_PA_PASSPHRASE") {
        if !v.is_empty() {
            return Ok(v);
        }
    }
    // Chapter Keyring — prefer the OS keyring over an interactive prompt or
    // writing a fresh plaintext file, mirroring select_passphrase_source's
    // preference order. An unavailable/locked keyring is not fatal — fall
    // through to the prompt, same as that function.
    if let Ok(Some(secret)) = keyring_retrieve() {
        use secrecy::ExposeSecret;
        return Ok(secret.expose_secret().to_string());
    }
    // Saved by `init` on a machine without a keyring — the very file the
    // service will read, so there's nothing new to ask for.
    if let Ok(Some(p)) = passphrase_file_path().and_then(|path| read_passphrase_file(&path)) {
        return Ok(p);
    }
    let p =
        rpassword::prompt_password("Store passphrase for the unattended service (input hidden): ")
            .map_err(|e| format!("failed to read passphrase: {e}"))?;
    if p.is_empty() {
        return Err("passphrase must not be empty".into());
    }
    Ok(p)
}

fn current_exe_path() -> Result<String, String> {
    std::env::current_exe()
        .map_err(|e| format!("resolve aivyx-pa binary path: {e}"))
        .map(|p| p.display().to_string())
}

/// What `init` tells the operator before asking to install the service:
/// the name, what it starts, where its log is and how to remove it. Pure
/// over its inputs; every name and command is the one `install` really uses.
pub fn describe_service_for(
    platform: Platform,
    bin: &str,
    paths: &aivyx_instance::InstancePaths,
) -> String {
    let instance_flag = if paths.name().is_default() {
        String::new()
    } else {
        format!(" --instance {}", paths.name().as_str())
    };
    let remove = format!("aivyx-pa{instance_flag} daemon uninstall");
    match platform {
        Platform::Linux => {
            let unit = systemd_unit_for(paths);
            let stem = unit.trim_end_matches(".service");
            format!(
                "This installs a background service, so the agent keeps running after you \
                 log out or reboot:\n  \
                 Service:  {stem} (a systemd user service; no root needed)\n  \
                 Starts:   {bin} daemon run{instance_flag}\n  \
                 Also:     turns on login-less running for your user (loginctl enable-linger)\n  \
                 Log:      journalctl --user -u {stem}\n  \
                 Remove:   {remove}"
            )
        }
        Platform::MacOs => {
            let label = launchd_label_for(paths);
            format!(
                "This installs a background service, so the agent keeps running after you \
                 log out or reboot:\n  \
                 Service:  {label} (a launchd agent, in ~/Library/LaunchAgents)\n  \
                 Starts:   {bin} daemon run{instance_flag}\n  \
                 Log:      log show --predicate 'process == \"aivyx-pa\"'\n  \
                 Remove:   {remove}"
            )
        }
        Platform::Unsupported => String::new(),
    }
}

/// [`describe_service_for`] for this host, binary and selected instance.
pub fn describe_service() -> String {
    let bin = current_exe_path().unwrap_or_else(|_| "aivyx-pa".to_string());
    describe_service_for(Platform::detect(), &bin, &selected_instance())
}

/// `$XDG_CONFIG_HOME` or `$HOME/.config`.
fn user_config_dir() -> Result<PathBuf, String> {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return Ok(PathBuf::from(x));
        }
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(PathBuf::from(home).join(".config"))
}

/// The service's config, when it lives in its working directory rather than
/// at the instance's standard path: the daemon no longer reads a
/// `./aivyx-pa.toml` implicitly, so the unit names it explicitly
/// (`AIVYX_PA_CONFIG_PATH`). `None` when the directory holds no config.
fn explicit_config_path(working_dir: &str) -> Option<String> {
    let p = std::path::Path::new(working_dir).join("aivyx-pa.toml");
    p.is_file().then(|| p.display().to_string())
}

/// One word in a systemd unit: unquoted when plain, else double-quoted, with
/// `%` doubled (systemd fills in things like `%h`).
fn systemd_quote(value: &str) -> String {
    let value = value.replace('%', "%%");
    if value.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c)) {
        value
    } else {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Where the install is run from: the current directory when it holds an
/// `aivyx-pa.toml` (the unit then names that file explicitly, see
/// [`explicit_config_path`]), else `$HOME`.
fn install_working_dir() -> String {
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("aivyx-pa.toml").exists() {
            return cwd.display().to_string();
        }
    }
    std::env::var("HOME").unwrap_or_else(|_| ".".to_string())
}

fn current_user() -> Result<String, String> {
    if let Some(user) = std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        return Ok(user);
    }
    let out = Command::new("id").arg("-un").output().map_err(|e| format!("`id -un`: {e}"))?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "" => Err("can't tell which user this is (USER is not set)".into()),
        user => Ok(user.to_string()),
    }
}

/// Files as they were before an install, to put back when it fails.
struct Before(Vec<(PathBuf, Option<Vec<u8>>)>);

impl Before {
    fn of(paths: &[&Path]) -> Self {
        Before(paths.iter().map(|p| (p.to_path_buf(), std::fs::read(p).ok())).collect())
    }

    fn restore(&self) {
        for (path, content) in &self.0 {
            let _ = match content {
                Some(content) => crate::connect::write_file_at_0600(path, content),
                None => std::fs::remove_file(path),
            };
        }
    }
}

/// Remove an installed unit and its env file. False when no unit is installed;
/// the env file then stays, since it's where `init` and `keyring set` save the
/// passphrase on a machine without a keyring.
fn remove_installed(unit_path: &Path, env_file: &Path) -> Result<bool, String> {
    if !unit_path.exists() {
        return Ok(false);
    }
    for path in [unit_path, env_file] {
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| format!("remove {}: {e}", path.display()))?;
        }
    }
    Ok(true)
}

/// Run a command, mapping a non-zero exit (or spawn failure) to a readable
/// error that names the command.
fn run_cmd(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("`{program} {}` failed to run: {e}", args.join(" ")))?;
    if !status.success() {
        return Err(format!(
            "`{program} {}` exited with {}",
            args.join(" "),
            status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".into()),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    fn named(n: &str) -> aivyx_instance::InstancePaths {
        aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::parse(n).unwrap(),
            aivyx_instance::BaseDirs {
                home: None,
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: None,
            },
        )
    }

    #[test]
    fn describe_service_names_the_real_unit_log_and_removal() {
        let default = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::default_instance(),
            aivyx_instance::BaseDirs {
                home: None,
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: None,
            },
        );
        let linux = describe_service_for(Platform::Linux, "/opt/aivyx-pa", &default);
        assert!(linux.contains("aivyx-pa-daemon (a systemd user service"), "{linux}");
        assert!(linux.contains("/opt/aivyx-pa daemon run\n"), "{linux}");
        assert!(linux.contains("journalctl --user -u aivyx-pa-daemon"), "{linux}");
        assert!(linux.contains("Remove:   aivyx-pa daemon uninstall"), "{linux}");
        let mac = describe_service_for(Platform::MacOs, "/opt/aivyx-pa", &default);
        assert!(mac.contains("com.aivyx-pa.daemon (a launchd agent"), "{mac}");
        assert!(mac.contains("log show"), "{mac}");
        let work = describe_service_for(Platform::Linux, "/opt/aivyx-pa", &named("work"));
        assert!(work.contains("daemon run --instance work"), "{work}");
        assert!(work.contains("aivyx-pa --instance work daemon uninstall"), "{work}");
        assert!(describe_service_for(Platform::Unsupported, "x", &default).is_empty());
    }

    use super::*;

    #[test]
    fn detect_picks_a_platform() {
        // On the build/CI host (Linux) detection is Linux; the point is it never
        // panics and returns a concrete platform.
        let p = Platform::detect();
        assert!(matches!(
            p,
            Platform::Linux | Platform::MacOs | Platform::Unsupported
        ));
    }

    #[test]
    fn systemd_unit_has_the_load_bearing_directives() {
        let unit = render_systemd_unit(
            "/home/u/.local/bin/aivyx-pa",
            false,
            "/home/u/.config/aivyx-pa/daemon.env",
            "/home/u",
        );
        assert!(unit.contains("ExecStart=/home/u/.local/bin/aivyx-pa daemon run\n"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(unit.contains("WantedBy=default.target")); // user-unit auto-start target
        // optional env-file reference (the `-`), so a missing secret file doesn't
        // wedge the unit at load time.
        assert!(unit.contains("EnvironmentFile=-/home/u/.config/aivyx-pa/daemon.env"));
        assert!(unit.contains("WorkingDirectory=/home/u"));
    }

    #[test]
    fn a_config_in_the_install_dir_is_named_explicitly_in_the_unit() {
        let dir = std::env::temp_dir().join(format!("aivyx-unit-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wd = dir.display().to_string();
        let without = render_systemd_unit("/b/aivyx-pa", false, "/e", &wd);
        assert!(!without.contains("AIVYX_PA_CONFIG_PATH"), "{without}");
        std::fs::write(dir.join("aivyx-pa.toml"), "").unwrap();
        let with = render_systemd_unit("/b/aivyx-pa", false, "/e", &wd);
        assert!(
            with.contains(&format!("Environment=AIVYX_PA_CONFIG_PATH={wd}/aivyx-pa.toml\n")),
            "{with}"
        );
        let paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::default_instance(),
            aivyx_instance::BaseDirs { home: None, xdg_config_home: None, xdg_data_home: None, xdg_runtime_dir: None },
        );
        let plist = render_launchd_plist_for("/b/aivyx-pa", false, &wd, "pw", &paths);
        assert!(plist.contains("<key>AIVYX_PA_CONFIG_PATH</key>"), "{plist}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_ui_flag_is_threaded_into_execstart() {
        let with = render_systemd_unit("/b/aivyx-pa", true, "/e", "/w");
        assert!(with.contains("ExecStart=/b/aivyx-pa daemon run --studio\n"));
        let without = render_systemd_unit("/b/aivyx-pa", false, "/e", "/w");
        assert!(without.contains("ExecStart=/b/aivyx-pa daemon run\n"));
        assert!(!without.contains("--studio") && !without.contains("--web-ui"));
    }

    #[test]
    fn a_saved_passphrase_reads_back_and_a_loose_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("aivyx-pass-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.env");
        assert_eq!(read_passphrase_file(&path), Ok(None), "no file, no passphrase");
        write_env_file_secure(&path, "correct horse").unwrap();
        assert_eq!(read_passphrase_file(&path), Ok(Some("correct horse".to_string())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            let err = read_passphrase_file(&path).unwrap_err();
            assert!(err.contains("chmod 600"), "{err}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unit_never_contains_a_secret() {
        // The rendered unit references the env-file path but never a passphrase.
        let unit = render_systemd_unit("/b/aivyx-pa", true, "/home/u/.config/aivyx-pa/daemon.env", "/w");
        assert!(!unit.to_lowercase().contains("passphrase"));
        assert!(!unit.contains("AIVYX_PA_PASSPHRASE"));
    }

    #[test]
    fn plan_resolves_unit_and_env_paths_under_config_dir() {
        let plan = plan_linux(
            Path::new("/home/u/.config"),
            "/home/u/.local/bin/aivyx-pa",
            "/home/u",
            false,
        );
        assert_eq!(
            plan.unit_path,
            PathBuf::from("/home/u/.config/systemd/user/aivyx-pa-daemon.service")
        );
        assert_eq!(
            plan.env_file_path,
            PathBuf::from("/home/u/.config/aivyx-pa/daemon.env")
        );
        // the unit references that exact env-file path
        assert!(
            plan.unit_contents
                .contains("EnvironmentFile=-/home/u/.config/aivyx-pa/daemon.env")
        );
    }

    #[test]
    fn env_file_holds_the_passphrase_and_nothing_else() {
        assert_eq!(render_env_file("s3cr3t"), "AIVYX_PA_PASSPHRASE=s3cr3t\n");
    }

    #[test]
    fn launchd_plist_is_well_formed_with_load_bearing_keys() {
        let plist = render_launchd_plist("/usr/local/bin/aivyx-pa", false, "/Users/u", "pw");
        assert!(plist.starts_with("<?xml version=\"1.0\""));
        assert!(plist.contains("<key>Label</key>\n    <string>com.aivyx-pa.daemon</string>"));
        assert!(plist.contains("<string>/usr/local/bin/aivyx-pa</string>"));
        assert!(plist.contains("<string>daemon</string>"));
        assert!(plist.contains("<string>run</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
        // KeepAlive/SuccessfulExit=false mirrors Restart=on-failure
        assert!(plist.contains("<key>SuccessfulExit</key>"));
        assert!(plist.contains("</plist>"));
    }

    #[test]
    fn launchd_plist_threads_web_ui_and_carries_the_secret() {
        let with = render_launchd_plist("/b/aivyx-pa", true, "/w", "pw");
        assert!(with.contains("<string>--studio</string>"));
        let without = render_launchd_plist("/b/aivyx-pa", false, "/w", "pw");
        assert!(!without.contains("--studio") && !without.contains("--web-ui"));
        // macOS DOES carry the secret in the plist (0600) — the documented
        // platform difference from Linux's env-file.
        assert!(without.contains("<key>AIVYX_PA_PASSPHRASE</key>\n        <string>pw</string>"));
    }

    #[test]
    fn launchd_plist_xml_escapes_values() {
        // a passphrase with XML-special chars must not break the plist
        let plist = render_launchd_plist("/b/aivyx-pa", false, "/w", "a&b<c>\"d'");
        assert!(plist.contains("a&amp;b&lt;c&gt;&quot;d&apos;"));
        assert!(!plist.contains("a&b<c>"));
    }

    #[cfg(unix)]
    #[test]
    fn env_file_is_never_written_at_a_wider_mode_than_0600() {
        use std::os::unix::fs::PermissionsExt;
        // Deliberately not manipulating the process umask here (Task 7's
        // review found that racy against this crate's own concurrent test
        // suite, since umask is process-global state). Not needed anyway:
        // `write_file_at_0600` passes the mode straight to `open(2)`'s
        // `O_CREAT` argument, and a umask can only ever clear bits from a
        // requested mode, never add them — 0600 has no group/other bits to
        // clear, so it lands at 0600 regardless of the ambient umask.
        let dir = std::env::temp_dir().join(format!(
            "aivyx-daemon-env-secure-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.env");

        write_env_file_secure(&path, "test-passphrase").unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "AIVYX_PA_PASSPHRASE=test-passphrase\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_passphrase_checks_keyring_before_prompting_or_writing_a_file() {
        // AIVYX_PA_PASSPHRASE is asserted absent so the env-var short
        // circuit can't mask a broken keyring check; if some ambient
        // environment happens to have it set, skip rather than false-fail.
        if std::env::var("AIVYX_PA_PASSPHRASE").is_ok() {
            eprintln!(
                "skipping resolve_passphrase_checks_keyring_before_prompting_or_writing_a_file: \
                 AIVYX_PA_PASSPHRASE is set in this environment"
            );
            return;
        }
        // A real `rpassword::prompt_password` call would block/fail reading
        // a TTY under `cargo test` — reaching it at all would fail this
        // test's premise. Never calling it is exactly what proves the
        // keyring is consulted first.
        let result = resolve_passphrase_with(|| {
            Ok(Some(secrecy::SecretString::from(
                "from-the-keyring".to_string(),
            )))
        });
        assert_eq!(result.unwrap(), "from-the-keyring");
        // Deliberately not also exercising the `Ok(None)` (keyring reachable,
        // nothing stored) branch here: it falls through to
        // `rpassword::prompt_password`, which opens `/dev/tty` directly and
        // would hang or misbehave under `cargo test`'s non-interactive
        // environment. The env-var short-circuit above and this keyring-hit
        // case are what's safely testable without a real TTY.
    }

    fn research() -> aivyx_instance::InstancePaths {
        aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::parse("research").unwrap(),
            aivyx_instance::BaseDirs {
                home: Some("/home/u".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: None,
            },
        )
    }

    #[test]
    fn named_instance_plan_has_its_own_unit_env_file_and_flag() {
        let plan = plan_linux_for(
            Path::new("/home/u/.config"),
            "/b/aivyx-pa",
            "/w",
            false,
            &research(),
        );
        assert_eq!(
            plan.unit_path,
            PathBuf::from("/home/u/.config/systemd/user/aivyx-pa-daemon-research.service")
        );
        assert_eq!(
            plan.env_file_path,
            PathBuf::from("/home/u/.config/aivyx-pa/instances/research/daemon.env")
        );
        assert!(plan.unit_contents.contains("ExecStart=/b/aivyx-pa daemon run --instance research\n"));
        assert!(plan.unit_contents.contains(
            "EnvironmentFile=-/home/u/.config/aivyx-pa/instances/research/daemon.env"
        ));
    }

    #[test]
    fn default_env_file_path_is_unchanged() {
        assert_eq!(
            env_file_path_in(Path::new("/home/u/.config"), &default_instance()),
            PathBuf::from("/home/u/.config/aivyx-pa/daemon.env")
        );
    }

    #[test]
    fn named_instance_plist_has_its_label_and_flag() {
        let plist = render_launchd_plist_for("/b/aivyx-pa", false, "/w", "pw", &research());
        assert!(plist.contains("<string>com.aivyx-pa.daemon.research</string>"), "{plist}");
        assert!(plist.contains(
            "<string>run</string>\n        <string>--instance</string>\n        <string>research</string>"
        ), "{plist}");
        let default = render_launchd_plist("/b/aivyx-pa", false, "/w", "pw");
        assert!(!default.contains("--instance"));
    }

    #[test]
    fn systemd_unit_for_default_instance_matches_constant() {
        let default_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::default_instance(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        assert_eq!(systemd_unit_for(&default_paths), SERVICE_UNIT);
    }

    #[test]
    fn systemd_unit_for_named_instance() {
        let research_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::parse("research").unwrap(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        assert_eq!(systemd_unit_for(&research_paths), "aivyx-pa-daemon-research.service");
    }

    #[test]
    fn launchd_label_for_default_instance_matches_constant() {
        let default_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::default_instance(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        assert_eq!(launchd_label_for(&default_paths), LAUNCHD_LABEL);
    }

    #[test]
    fn launchd_label_for_named_instance() {
        let research_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::parse("research").unwrap(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        assert_eq!(launchd_label_for(&research_paths), "com.aivyx-pa.daemon.research");
    }

    #[test]
    fn render_systemd_unit_for_default_instance_has_no_instance_flag() {
        let default_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::default_instance(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        let unit = render_systemd_unit_for(
            "/b/aivyx-pa",
            false,
            "/e",
            "/w",
            &default_paths,
        );
        assert!(unit.contains("ExecStart=/b/aivyx-pa daemon run\n"));
        assert!(!unit.contains("--instance"));
    }

    #[test]
    fn render_systemd_unit_for_named_instance_includes_instance_flag() {
        let research_paths = aivyx_instance::InstancePaths::new(
            aivyx_instance::InstanceName::parse("research").unwrap(),
            aivyx_instance::BaseDirs {
                home: Some("/h".into()),
                xdg_config_home: None,
                xdg_data_home: None,
                xdg_runtime_dir: Some("/r".into()),
            },
        );
        let unit = render_systemd_unit_for(
            "/b/aivyx-pa",
            false,
            "/e",
            "/w",
            &research_paths,
        );
        assert!(unit.contains("ExecStart=/b/aivyx-pa daemon run --instance research\n"));
    }

    /// systemd drops a plain `\\` and outer quotes, and trims spaces.
    #[test]
    fn an_unusual_passphrase_reaches_the_service_unchanged() {
        assert_eq!(render_env_file("plain-1"), "AIVYX_PA_PASSPHRASE=plain-1\n");
        assert_eq!(
            render_env_file("a\\b \"c$`' "),
            "AIVYX_PA_PASSPHRASE=\"a\\\\b \\\"c\\$\\`' \"\n"
        );
        let dir = std::env::temp_dir().join(format!("aivyx-odd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.env");
        for pass in ["plain-1", "a\\b", "\"quoted\"", " spaced ", "it's $5 `x`", "#1", "\\"] {
            write_env_file_secure(&path, pass).unwrap();
            assert_eq!(read_passphrase_file(&path), Ok(Some(pass.to_string())));
        }
        // Written as is by an older version.
        crate::connect::write_file_at_0600(&path, b"AIVYX_PA_PASSPHRASE=a\\b c\n").unwrap();
        assert_eq!(read_passphrase_file(&path), Ok(Some("a\\b c".to_string())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_unit_with_odd_paths_names_the_right_files() {
        let unit = render_systemd_unit("/opt/my apps/100%/aivyx-pa", false, "/c 1/50%.env", "/w 1/5%");
        assert!(unit.contains("ExecStart=\"/opt/my apps/100%%/aivyx-pa\" daemon run"), "{unit}");
        assert!(unit.contains("WorkingDirectory=/w 1/5%%\n"), "{unit}");
        assert!(unit.contains("EnvironmentFile=-/c 1/50%%.env\n"), "{unit}");
        assert_eq!(systemd_quote("/a%b"), "/a%%b");
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_written_over_a_readable_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("aivyx-mode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon.env");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_env_file_secure(&path, "x").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstalling_nothing_keeps_the_saved_passphrase() {
        let dir = std::env::temp_dir().join(format!("aivyx-uninst-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (unit, env) = (dir.join("x.service"), dir.join("daemon.env"));
        std::fs::write(&env, "p").unwrap();
        assert_eq!(remove_installed(&unit, &env), Ok(false));
        assert!(env.exists());
        std::fs::write(&unit, "u").unwrap();
        assert_eq!(remove_installed(&unit, &env), Ok(true));
        assert!(!unit.exists() && !env.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_install_puts_back_what_was_there() {
        let dir = std::env::temp_dir().join(format!("aivyx-before-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (unit, env) = (dir.join("x.service"), dir.join("daemon.env"));
        std::fs::write(&unit, "worked").unwrap();
        let before = Before::of(&[&unit, &env]);
        std::fs::write(&unit, "new").unwrap();
        std::fs::write(&env, "wrong").unwrap();
        before.restore();
        assert_eq!(std::fs::read_to_string(&unit).unwrap(), "worked");
        assert!(!env.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

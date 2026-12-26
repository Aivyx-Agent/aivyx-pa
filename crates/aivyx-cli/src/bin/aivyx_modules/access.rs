//! `aivyx-pa access` — the operator-facing access-level Settings command
//! (Chapter N). `show` prints the resolved access level, the fs-root reach
//! it derives, and the confirm-first posture; `set <level>` rewrites the
//! `[access]` section of `aivyx-pa.toml` (re-confirming the expanded levels).
//!
//! Like `aivyx-pa profile`, these are synchronous file operations — no daemon,
//! no passphrase, no API key. The change takes effect on the next daemon
//! start (access level is load-time, same as roles).

use std::io::{BufRead, Write};

use aivyx_config::{AccessLevel, AivyxConfig, FieldSource, LoadOptions, write_access_section};

/// Module-local copy of the default config path (mirrors
/// [`crate::DEFAULT_TOML_PATH`] without coupling to it, same as the other
/// subcommand modules).
/// The operator's `aivyx-pa.toml` — see `aivyx_config::resolve_config_path`.
fn config_path() -> std::path::PathBuf {
    aivyx_config::resolve_config_path()
}

/// `aivyx-pa access show` — print the current access level + resolved reach.
pub fn run_access_show() -> Result<(), String> {
    let cfg = load_config_for_inspection()?;
    print!("{}", render_access_for_show(&cfg));
    // aivyx-confine carves the home root when a credential store it keeps
    // unreadable is in shell.exec's reach (levels `home`/`full`).
    if let Some(home) = std::env::var_os("HOME")
        && let Some(notice) =
            aivyx_core::carved_home_notice(&cfg.fs_root.value, std::path::Path::new(&home))
    {
        println!("  \u{26a0} note: {notice}");
    }
    Ok(())
}

/// `aivyx-pa access set <level> [--root <dir>] [--yes]` — rewrite the
/// `[access]` section. `workspace`/`custom` require `--root`; expanded
/// levels (anything but `sandbox`) require a confirmation unless `--yes`.
pub fn run_access_set(level: AccessLevel, root: Option<String>, yes: bool) -> Result<(), String> {
    if matches!(level, AccessLevel::Workspace | AccessLevel::Custom) && root.is_none() {
        return Err(format!(
            "access level `{level}` needs a directory — pass `--root <dir>`."
        ));
    }
    if matches!(
        level,
        AccessLevel::Sandbox | AccessLevel::Home | AccessLevel::Full
    ) && root.is_some()
    {
        return Err(format!(
            "access level `{level}` derives its root automatically — `--root` \
             only applies to `workspace`/`custom`."
        ));
    }

    // Expanded levels are deliberate: confirm before granting (unless --yes).
    if level.is_expanded() && !yes {
        let warning = match level {
            AccessLevel::Full => {
                " — this grants access to the ENTIRE filesystem, including \
                 system files"
            }
            AccessLevel::Home => " — this grants full read/write/shell over your home directory",
            _ => "",
        };
        if !confirm(&format!("Grant '{level}' access to the agent{warning}?"))? {
            return Err("aborted — access level unchanged.".into());
        }
    }

    // The actual `[access]` rewrite is the shared `aivyx-config` writer —
    // Chapter U factored it out so the daemon's `SetAccessLevel` IPC handler
    // and this command write the section identically. The CLI keeps its
    // flag-phrased validation above and the stdin confirm; the helper performs
    // the structural rewrite at `0600`.
    let path = &config_path();
    let root = root.as_deref().map(full_root).transpose()?;
    write_access_section(path, level, root.as_deref()).map_err(|e| e.to_string())?;

    if let Some(root) = std::env::var_os("AIVYX_PA_FS_ROOT").filter(|r| !r.is_empty()) {
        eprintln!(
            "  \u{26a0} note: AIVYX_PA_FS_ROOT is set to {} and overrides the level.",
            root.to_string_lossy()
        );
    }

    eprintln!("Access level set to `{level}` in {}.", path.display());
    eprintln!(
        "Restart the daemon for the change to take effect: \
         `aivyx-pa daemon stop && aivyx-pa daemon run`."
    );
    Ok(())
}

/// Parse the `<level>` token of `aivyx-pa access set`.
pub fn parse_level(s: &str) -> Result<AccessLevel, String> {
    // The string⇄level mapping lives once in `aivyx_config::AccessLevel`; this
    // wraps it with the CLI's operator-facing error text.
    AccessLevel::from_wire(s).ok_or_else(|| {
        format!(
            "unknown access level `{s}`. \
             Supported: sandbox, workspace, home, full, custom"
        )
    })
}

fn render_access_for_show(cfg: &AivyxConfig) -> String {
    let src = |s: FieldSource| match s {
        FieldSource::Default => "default",
        FieldSource::Toml => "aivyx-pa.toml",
        FieldSource::Env => "env",
        FieldSource::EncryptedStore => "encrypted-store",
    };
    let mut out = String::new();
    out.push_str("aivyx-pa access:\n");
    out.push_str(&format!(
        "  level              = {} ({})\n",
        cfg.access_level.value,
        src(cfg.access_level.source),
    ));
    out.push_str(&format!(
        "  reach (fs_root)    = {} ({})\n",
        cfg.fs_root.value.display(),
        src(cfg.fs_root.source),
    ));
    out.push_str(&format!(
        "  confirm_destructive = {} ({})\n",
        cfg.effective_confirm_destructive(),
        match cfg.confirm_destructive.source {
            FieldSource::Default => "from the autonomy level",
            other => src(other),
        },
    ));
    out.push_str(
        "  (the access level applies to the local operator; remote channels \
         stay tier-attenuated)\n",
    );
    out
}

/// `root` as the config needs it: the daemon runs in another folder than the
/// shell `--root notes` was typed in. A leading `~` is the config's to fill in.
fn full_root(root: &str) -> Result<String, String> {
    if std::path::Path::new(root).starts_with("~") {
        return Ok(root.to_string());
    }
    std::path::absolute(root)
        .map(|p| p.display().to_string())
        .map_err(|e| format!("can't use `{root}` as the folder: {e}"))
}

/// Prompt the operator for a yes/no on stdin; defaults to NO on empty input.
fn confirm(question: &str) -> Result<bool, String> {
    print!("{question} [y/N]: ");
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| format!("failed to read confirmation: {e}"))?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn load_config_for_inspection() -> Result<AivyxConfig, String> {
    let opts = LoadOptions {
        toml_path: Some(config_path()),
        require_api_key: false,
        require_telegram_token: false,
        require_discord_token: false,
        require_slack_tokens: false,
        role_override: None,
    };
    AivyxConfig::load_from_env_and_toml(&opts)
        .map_err(|e| format!("failed to load {}: {e}", config_path().display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_level_accepts_known_levels() {
        assert_eq!(parse_level("home").unwrap(), AccessLevel::Home);
        assert_eq!(parse_level("full").unwrap(), AccessLevel::Full);
        assert_eq!(parse_level("sandbox").unwrap(), AccessLevel::Sandbox);
        assert!(parse_level("bogus").is_err());
    }

    #[test]
    fn set_workspace_requires_root() {
        let err = run_access_set(AccessLevel::Workspace, None, true).unwrap_err();
        assert!(err.contains("--root"), "got: {err}");
    }

    #[test]
    fn set_home_rejects_explicit_root() {
        let err = run_access_set(AccessLevel::Home, Some("/x".into()), true).unwrap_err();
        assert!(err.contains("derives its root"), "got: {err}");
    }

    #[test]
    fn set_writes_access_section_and_drops_stale_root() {
        // `set home --yes` writes [access] level=home, leaves confirmation to
        // the autonomy level, and removes a stale [access] root, in an
        // isolated temp config.
        let dir = std::env::temp_dir().join(format!("aivyx-access-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let toml = dir.join("aivyx-pa.toml");
        std::fs::write(&toml, "[access]\nlevel = \"workspace\"\nroot = \"/old\"\n").unwrap();
        // The config is named explicitly: it is no longer found from the cwd.
        // SAFETY: the only test in this binary that sets this variable.
        unsafe { std::env::set_var(aivyx_config::ENV_CONFIG_PATH, &toml) };
        let res = run_access_set(AccessLevel::Home, None, true);
        unsafe { std::env::remove_var(aivyx_config::ENV_CONFIG_PATH) };
        res.unwrap();
        let written = std::fs::read_to_string(&toml).unwrap();
        assert!(written.contains("level = \"home\""), "{written}");
        assert!(!written.contains("confirm_destructive"), "{written}");
        assert!(
            !written.contains("/old"),
            "stale root must be dropped: {written}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The daemon has another working directory than the shell.
    #[test]
    fn a_root_is_written_in_full() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(full_root("notes").unwrap(), here.join("notes").display().to_string());
        assert_eq!(full_root("/srv/x").unwrap(), "/srv/x");
        assert_eq!(full_root("~/x").unwrap(), "~/x", "the config fills that in");
    }
}

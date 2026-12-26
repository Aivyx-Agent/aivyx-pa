//! Places where a write plants code that runs later. Pure, so the daemon's
//! guards and every interface's warnings use one list.

use std::path::Path;

/// Directory names a *write* into which plants code that runs later
/// (auto-start, service units, scheduled jobs, git hooks). Chapter Portcullis.
const PERSISTENCE_DIR_SEGMENTS: &[&str] = &[
    "autostart", // ~/.config/autostart/*.desktop
    // Login/session environment: read by the systemd user manager, PAM and
    // the desktop session, then handed to every service (a planted
    // AIVYX_PA_CONFIG_PATH or XDG_CONFIG_HOME would steer the daemon).
    "environment.d",    // ~/.config/environment.d/*.conf
    "plasma-workspace", // ~/.config/plasma-workspace/env/*.sh
    "conf.d",           // ~/.config/fish/conf.d/*.fish
    "Xsession.d",
    "profile.d",
    ".MacOSX", // ~/.MacOSX/environment.plist
    "systemd",   // ~/.config/systemd/user, /etc/systemd
    "cron.d",
    "cron.daily",
    "cron.hourly",
    "crontabs", // /var/spool/cron/crontabs/<user>
    "init.d",
    "hooks", // .git/hooks/*
    "LaunchAgents",
    "LaunchDaemons",
];

/// Exact basenames a *write* to which hijacks a login shell / SSH / cron.
const PERSISTENCE_BASENAMES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    "authorized_keys",
    "crontab",
    ".xprofile",
    ".xsessionrc",
    ".xinitrc",
    ".xsession",
    ".pam_environment",
    "environment.plist",
    "config.fish",
    // pa's own config and team file. The loader no longer reads a working
    // directory config, but a file by these names anywhere is what an
    // operator would point `AIVYX_PA_CONFIG_PATH` at, and the agent must not
    // be able to author it.
    "aivyx-pa.toml",
    "team.toml",
];

/// Chapter Portcullis's persistence rule on its own, for text that may name
/// a path (a file path, a shell command, any string a tool takes): the first
/// word in `text` that names a place where a write plants code that runs
/// later (shell rc files, autostart, systemd/cron, git hooks,
/// `authorized_keys`, pa's own config), and why. Always on: unlike
/// `SensitivePolicy::classify_write` in `aivyx-core` it ignores the operator's
/// enable switch and allow-list, because its callers decide whether to
/// *ask*, not whether to refuse. Words split as `shell.exec`'s command scan
/// splits them; matching is by path component and basename, as for writes.
/// A28 uses it for a playbook step whose input holds a captured value.
pub fn persistence_target_in(text: &str) -> Option<String> {
    text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '|' | '&' | ';' | '<' | '>' | '(' | ')' | '`' | '"' | '\'' | '=' | ','
            )
    })
    .filter(|w| !w.is_empty())
    .find_map(|w| persistence_reason(Path::new(w)).map(|r| format!("{w}: {r}")))
}

/// The write-only persistence/exec match: locations where a *write* plants
/// startup code, an SSH backdoor, a scheduled job, or a service.
pub fn persistence_reason(canonical: &Path) -> Option<String> {
    for comp in canonical.components() {
        if let Some(seg) = comp.as_os_str().to_str() {
            if PERSISTENCE_DIR_SEGMENTS.contains(&seg) {
                return Some(format!(
                    "a persistence/startup location ({seg}) — writing here can \
                     plant code that runs later"
                ));
            }
        }
    }
    if let Some(name) = canonical.file_name().and_then(|n| n.to_str()) {
        if PERSISTENCE_BASENAMES.contains(&name) {
            return Some(format!(
                "a startup/persistence file ({name}) — writing here can plant \
                 code that runs later"
            ));
        }
        // A repository's own config: `core.hooksPath` and `core.fsmonitor`
        // name a program git runs on the next command (like `hooks` above).
        if name == "config"
            && canonical
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|p| p == ".git")
        {
            return Some(
                "a git repository's config (.git/config) — core.hooksPath or \
                 core.fsmonitor set there runs a program on the next git command"
                    .to_string(),
            );
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_target_in_finds_code_later_places_in_any_text() {
        for hit in [
            "~/.bashrc",
            "echo x >> ~/.zshrc",
            "/home/u/.ssh/authorized_keys",
            ".git/hooks/pre-commit",
            "/etc/systemd/system/x.service",
            "--out=/home/u/.config/autostart/a.desktop",
            // core.hooksPath / core.fsmonitor run a program on git commands.
            "repo/.git/config",
            "tee .git/config",
            "/var/spool/cron/crontabs/root",
        ] {
            assert!(persistence_target_in(hit).is_some(), "{hit}");
        }
        for miss in ["notes/today.md", "echo hello", "https://example.com/a", "", "app/config", ".git/HEAD"] {
            assert!(persistence_target_in(miss).is_none(), "{miss}");
        }
    }
}

//! Chapter Deckhand — the Linux/X11 desktop backend.
//!
//! v1 shells out to the standard `xdotool` for window enumeration / focus /
//! input, and a screenshot CLI for captures. The **argv builders and output
//! parsers are pure** so they unit-test without a display (the dogfood rig and
//! CI are headless); [`Desktop`] is the thin layer that runs the commands.
//!
//! ## Platform reality
//! `xdotool` drives X11 and **Xwayland** windows. Native Wayland windows are
//! isolated by the compositor and are NOT reachable this way — a documented
//! limitation (see `docs/APPLICATIONS.md`). The tools surface a clear error
//! rather than silently doing nothing when `xdotool` is missing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::process::Command;

/// One open window, as reported by `app.list`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Window {
    /// The X11 window id (numeric, e.g. "29360131").
    pub id: String,
    /// The window title (`WM_NAME`).
    pub title: String,
    /// Whether this is the currently-focused window.
    pub active: bool,
}

// ---- pure argv builders -------------------------------------------------

/// `xdotool type` argv for literal text. `--clearmodifiers` so a held key
/// doesn't corrupt it; `--` so text starting with `-` isn't parsed as a flag.
/// Text is passed as a single argv element (never through a shell), so no
/// escaping/injection concern.
pub fn type_argv(text: &str) -> Vec<String> {
    vec![
        "type".into(),
        "--clearmodifiers".into(),
        "--".into(),
        text.to_string(),
    ]
}

/// `xdotool key` argv for a key or chord, e.g. `"ctrl+s"`, `"Return"`,
/// `"alt+Tab"`. Validated to key-name characters only — defence-in-depth even
/// though we never pass through a shell.
pub fn key_argv(combo: &str) -> Result<Vec<String>, String> {
    let combo = combo.trim();
    if combo.is_empty() {
        return Err("empty key combo".into());
    }
    if !combo
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-'))
    {
        return Err(format!(
            "invalid key combo {combo:?}: only letters, digits, '+', '_', '-' \
             (e.g. \"ctrl+s\", \"Return\", \"alt+Tab\")"
        ));
    }
    Ok(vec!["key".into(), "--clearmodifiers".into(), combo.into()])
}

/// `xdotool` argv for a mouse click at `(x, y)`. `button`: 1=left, 2=middle,
/// 3=right.
pub fn click_argv(x: i64, y: i64, button: i64) -> Result<Vec<String>, String> {
    if !(1..=3).contains(&button) {
        return Err(format!(
            "button must be 1 (left), 2 (middle), or 3 (right), got {button}"
        ));
    }
    if x < 0 || y < 0 {
        return Err(format!("coordinates must be non-negative, got ({x}, {y})"));
    }
    Ok(vec![
        "mousemove".into(),
        x.to_string(),
        y.to_string(),
        "click".into(),
        button.to_string(),
    ])
}

/// `xdotool windowactivate --sync` argv for raising/focusing a window.
pub fn focus_argv(window_id: &str) -> Result<Vec<String>, String> {
    validate_window_id(window_id)?;
    Ok(vec![
        "windowactivate".into(),
        "--sync".into(),
        window_id.to_string(),
    ])
}

/// A window id must be a bare decimal — both for xdotool and so a crafted
/// "id" can never smuggle extra argv.
pub fn validate_window_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!(
            "invalid window id {id:?}: expected a numeric xdotool window id \
             (use app.list to get one)"
        ));
    }
    Ok(())
}

/// Parse the newline-separated window ids from `xdotool search`. Blank lines
/// and non-numeric noise are dropped.
pub fn parse_window_ids(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_digit()))
        .map(String::from)
        .collect()
}

// ---- running the programs ----------------------------------------------

/// How long a command may take: a window that never comes to the front would
/// keep `windowactivate --sync` waiting for ever.
const TIME_LIMIT: Duration = Duration::from_secs(10);
/// Added for each typed character; `xdotool type` takes 12 ms for one.
const TIME_PER_CHARACTER: Duration = Duration::from_millis(50);

/// The longest side of the picture of a screenshot the model sees, in pixels:
/// enough to read a window by.
const PREVIEW_EDGE: u32 = 1280;

/// How many screenshots are kept.
const KEPT_SHOTS: usize = 20;
const SHOT_PREFIX: &str = "screenshot-";

/// Screenshot programs tried in order (the whole screen, to a file): Wayland
/// (`grim`), then X11.
pub const SCREENSHOT_TOOLS: &[(&str, &[&str])] =
    &[("grim", &[]), ("maim", &[]), ("scrot", &[]), ("import", &["-window", "root"])];

/// The operator's desktop, reached through the programs above.
pub struct Desktop {
    /// Where screenshots are kept.
    shots: PathBuf,
    /// Another `PATH` for the programs (tests put stand-ins there).
    search_path: Option<OsString>,
}

/// One captured screen.
pub struct Screenshot {
    pub path: PathBuf,
    pub tool: &'static str,
    pub width: u32,
    pub height: u32,
    /// A JPEG for the model, `scale` times smaller than the screen.
    pub preview: Vec<u8>,
    pub scale: f64,
}

enum RunError {
    Missing,
    Failed(String),
}

impl Desktop {
    pub fn new(shots: PathBuf) -> Self {
        Self { shots, search_path: None }
    }

    pub fn with_search_path(mut self, path: impl Into<OsString>) -> Self {
        self.search_path = Some(path.into());
        self
    }

    async fn run(
        &self,
        program: &str,
        args: &[OsString],
        limit: Duration,
    ) -> Result<std::process::Output, RunError> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null()).kill_on_drop(true);
        if let Some(path) = &self.search_path {
            command.env("PATH", path);
        }
        match tokio::time::timeout(limit, command.output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(RunError::Missing),
            Ok(Err(e)) => Err(RunError::Failed(format!("{program}: {e}"))),
            Err(_) => Err(RunError::Failed(format!(
                "{program} didn't finish within {} seconds and was stopped",
                limit.as_secs()
            ))),
        }
    }

    /// Run `xdotool` with `args`: its trimmed output, or `None` when it failed
    /// without a word, which is how `search` says that nothing matched.
    async fn ask(&self, args: &[String]) -> Result<Option<String>, String> {
        let typed = match args.first().map(String::as_str) {
            Some("type") => args.last().map_or(0, |text| text.chars().count()),
            _ => 0,
        };
        let limit = TIME_LIMIT + TIME_PER_CHARACTER * u32::try_from(typed).unwrap_or(u32::MAX / 100);
        let argv: Vec<OsString> = args.iter().map(Into::into).collect();
        let output = self.run("xdotool", &argv, limit).await.map_err(|e| match e {
            RunError::Failed(e) => e,
            RunError::Missing => "`xdotool` is not installed — it is required for the \
                 applications tool process on Linux/X11 (install it via your \
                 package manager, e.g. `pacman -S xdotool` / `apt install \
                 xdotool`)"
                .to_string(),
        })?;
        if output.status.success() {
            return Ok(Some(String::from_utf8_lossy(&output.stdout).trim().to_string()));
        }
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if error.contains("DISPLAY") || error.contains("open display") {
            return Err(format!(
                "PA can't reach the screen: it was started outside the desktop session. The \
                 operator can restart PA from a terminal on the desktop, or run `systemctl \
                 --user import-environment DISPLAY XAUTHORITY WAYLAND_DISPLAY` there and restart \
                 the service. ({error})"
            ));
        }
        if error.is_empty() {
            return Ok(None);
        }
        Err(format!("xdotool {} failed: {error}", args.first().map_or("", String::as_str)))
    }

    /// Run `xdotool` with `args`, for what it does.
    pub async fn act(&self, args: &[String]) -> Result<(), String> {
        match self.ask(args).await? {
            Some(_) => Ok(()),
            None => Err(format!("xdotool {} failed", args.first().map_or("", String::as_str))),
        }
    }

    /// The visible windows with their titles. One search and one question per
    /// window — fine for a desktop's handful. A window that closed meanwhile is
    /// left out.
    pub async fn windows(&self) -> Result<Vec<Window>, String> {
        let search = ["search", "--onlyvisible", "--name", ".+"].map(String::from);
        let ids = parse_window_ids(&self.ask(&search).await?.unwrap_or_default());
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // An empty desktop has no active window.
        let active = self.ask(&["getactivewindow".into()]).await.ok().flatten();
        let mut windows = Vec::with_capacity(ids.len());
        for id in ids {
            if let Ok(Some(title)) = self.ask(&["getwindowname".into(), id.clone()]).await {
                let active = active.as_deref() == Some(id.as_str());
                windows.push(Window { id, title, active });
            }
        }
        Ok(windows)
    }

    /// Capture the whole screen with the first program that can.
    pub async fn screenshot(&self) -> Result<Screenshot, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        // The time first, so the names sort by age.
        let path = self.shots.join(format!("{SHOT_PREFIX}{stamp:020}.png"));
        // Only the operator may look at pictures of their screen. The file is
        // there first, so the program fills it instead of making its own.
        prepare(&self.shots, &path)
            .map_err(|e| format!("couldn't make {}: {e}", path.display()))?;
        let found = self.capture(&path).await;
        let shot = match found {
            Ok(tool) => {
                let file = path.clone();
                tokio::task::spawn_blocking(move || read_shot(file, tool))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|shot| shot)
            }
            Err(e) => Err(e),
        };
        if shot.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        forget_old_shots(&self.shots);
        shot
    }

    async fn capture(&self, path: &Path) -> Result<&'static str, String> {
        let mut errors = Vec::new();
        for (program, fixed) in SCREENSHOT_TOOLS {
            let mut args: Vec<OsString> = fixed.iter().map(Into::into).collect();
            if *program == "scrot" {
                // Else it makes a second file beside the one that is there.
                args.push("--overwrite".into());
            }
            args.push(path.as_os_str().to_owned());
            match self.run(program, &args, TIME_LIMIT).await {
                Ok(o) if o.status.success() => return Ok(program),
                Ok(o) => errors.push(format!(
                    "{program}: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                )),
                Err(RunError::Missing) => {}
                Err(RunError::Failed(e)) => errors.push(e),
            }
        }
        Err(if errors.is_empty() {
            "no screenshot program found (tried grim, maim, scrot and import) — install one \
             (e.g. `grim` on Wayland, `maim` or `scrot` on X11)"
                .to_string()
        } else {
            format!("the screen couldn't be captured. {}", errors.join("; "))
        })
    }
}

fn prepare(folder: &Path, file: &Path) -> std::io::Result<()> {
    let mut dir = std::fs::DirBuilder::new();
    let mut open = std::fs::OpenOptions::new();
    dir.recursive(true);
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    }
    dir.create(folder)?;
    open.open(file).map(drop)
}

fn read_shot(path: PathBuf, tool: &'static str) -> Result<Screenshot, String> {
    let unreadable = |e: &dyn std::fmt::Display| format!("{tool} made no readable picture: {e}");
    let screen = image::ImageReader::open(&path)
        .map_err(|e| unreadable(&e))?
        .with_guessed_format()
        .map_err(|e| unreadable(&e))?
        .decode()
        .map_err(|e| unreadable(&e))?;
    let (width, height) = (screen.width(), screen.height());
    let small = if width.max(height) > PREVIEW_EDGE {
        screen.resize(PREVIEW_EDGE, PREVIEW_EDGE, image::imageops::FilterType::Triangle)
    } else {
        screen
    };
    let scale = f64::from(width) / f64::from(small.width());
    let mut preview = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut preview, 80)
        .encode_image(&small.to_rgb8())
        .map_err(|e| unreadable(&e))?;
    Ok(Screenshot { path, tool, width, height, preview, scale })
}

/// Pictures of someone's screen shouldn't pile up: the newest
/// [`KEPT_SHOTS`] stay. Only files named as this program names them.
fn forget_old_shots(folder: &Path) {
    let Ok(files) = std::fs::read_dir(folder) else { return };
    let mut shots: Vec<PathBuf> = files
        .flatten()
        .filter(|f| {
            let name = f.file_name();
            let digits = name
                .to_str()
                .and_then(|n| n.strip_prefix(SHOT_PREFIX))
                .and_then(|n| n.strip_suffix(".png"));
            digits.is_some_and(|d| d.len() >= 20 && d.chars().all(|c| c.is_ascii_digit()))
        })
        .map(|f| f.path())
        .collect();
    shots.sort();
    for old in shots.iter().rev().skip(KEPT_SHOTS) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_argv_passes_text_as_one_element_after_dashdash() {
        let a = type_argv("hello -world");
        assert_eq!(a, vec!["type", "--clearmodifiers", "--", "hello -world"]);
        // The text is a single argv element — no shell, no splitting.
        assert_eq!(a.last().unwrap(), "hello -world");
    }

    #[test]
    fn key_argv_accepts_chords_rejects_junk() {
        assert_eq!(
            key_argv("ctrl+s").unwrap(),
            vec!["key", "--clearmodifiers", "ctrl+s"]
        );
        assert_eq!(key_argv("Return").unwrap()[2], "Return");
        assert!(key_argv("").is_err());
        assert!(key_argv("ctrl+s; rm -rf").is_err(), "rejects shell metachars");
        assert!(key_argv("$(whoami)").is_err());
    }

    #[test]
    fn click_argv_validates_button_and_coords() {
        assert_eq!(
            click_argv(10, 20, 1).unwrap(),
            vec!["mousemove", "10", "20", "click", "1"]
        );
        assert!(click_argv(0, 0, 0).is_err(), "button 0 invalid");
        assert!(click_argv(0, 0, 4).is_err(), "button 4 invalid");
        assert!(click_argv(-1, 0, 1).is_err(), "negative coord invalid");
    }

    #[test]
    fn focus_argv_requires_numeric_id() {
        assert_eq!(
            focus_argv("12345").unwrap(),
            vec!["windowactivate", "--sync", "12345"]
        );
        assert!(focus_argv("not-an-id").is_err());
        assert!(focus_argv("12345; xdotool key Return").is_err());
        assert!(focus_argv("").is_err());
    }

    #[test]
    fn parse_window_ids_keeps_only_numeric_lines() {
        let out = "29360131\n  41943043 \n\ngarbage\n0x0123\n83886082\n";
        assert_eq!(
            parse_window_ids(out),
            vec!["29360131", "41943043", "83886082"]
        );
    }
}

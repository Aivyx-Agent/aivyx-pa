//! The `app.*` tools against stand-ins for `xdotool` and a screenshot
//! program, which write down what they were asked.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aivyx_apps::backend::Desktop;
use aivyx_apps::tools::*;
use aivyx_tool::test_support::{call_err, call_ok};
use base64::Engine;
use serde_json::json;

struct Rig {
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap() }
    }
    fn program(&self, name: &str, body: &str) -> &Self {
        let path = self.dir.path().join(name);
        let log = self.dir.path().join("log");
        let text = format!("#!/bin/sh\necho \"$@\" >> {}\n{body}\n", log.display());
        // Another process writes it. A program this one has open for writing
        // can be inherited by a test that starts something at that moment, and
        // then can't be run ("Text file busy").
        let written = std::process::Command::new("/bin/sh")
            .args(["-c", r#"printf %s "$2" > "$1" && chmod 755 "$1""#, "sh"])
            .arg(&path)
            .arg(text)
            .status()
            .unwrap();
        assert!(written.success());
        self
    }
    fn desktop(&self) -> Arc<Desktop> {
        let path = format!("{}:/usr/bin:/bin", self.dir.path().display());
        Arc::new(Desktop::new(self.dir.path().join("shots")).with_search_path(path))
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }
}

fn png(path: &Path, width: u32, height: u32) {
    image::RgbImage::from_fn(width, height, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .save(path)
        .unwrap();
}

#[tokio::test]
async fn an_empty_desktop_is_an_empty_list() {
    let rig = Rig::new();
    rig.program("xdotool", "exit 1");
    let out = call_ok(&AppList::new(rig.desktop()), json!({})).await;
    assert_eq!(out["windows"], json!([]));
}

#[tokio::test]
async fn without_a_display_the_answer_says_what_to_do() {
    let rig = Rig::new();
    rig.program("xdotool", "echo 'Error: DISPLAY environment variable is empty.' >&2; exit 1");
    let err = call_err(&AppList::new(rig.desktop()), json!({})).await;
    assert!(err.contains("desktop session") && err.contains("restart"), "{err}");
}

#[tokio::test]
async fn numbers_are_understood_as_models_write_them() {
    let rig = Rig::new();
    rig.program("xdotool", "");
    let desktop = rig.desktop();
    call_ok(&AppFocus::new(desktop.clone()), json!({"window_id": 29360131})).await;
    let click = AppClick::new(desktop);
    call_ok(&click, json!({"x": "10", "y": 20.0, "button": 3.0})).await;
    let log = rig.log();
    assert!(log.contains("windowactivate --sync 29360131"), "{log}");
    assert!(log.contains("mousemove 10 20 click 3"), "{log}");
    for (input, name) in [
        (json!({"x": 1, "y": 2, "button": 9}), "9"),
        (json!({"x": 1, "y": 2, "button": "left"}), "left"),
        (json!({"x": 1.5, "y": 2}), "`x`"),
        (json!({"x": 1}), "`y`"),
    ] {
        let err = call_err(&click, input).await;
        assert!(err.contains(name), "{err}");
    }
}

#[tokio::test]
async fn a_window_that_never_comes_up_does_not_hang_the_tool() {
    let rig = Rig::new();
    rig.program("xdotool", "exec sleep 60");
    let started = Instant::now();
    let err = call_err(&AppFocus::new(rig.desktop()), json!({"window_id": "5"})).await;
    assert!(err.contains("didn't finish"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(15));
}

#[tokio::test]
async fn a_screenshot_is_shown_to_the_model_and_kept_private() {
    let rig = Rig::new();
    let screen = rig.dir.path().join("screen.png");
    png(&screen, 2560, 1440);
    rig.program("grim", &format!("for f; do :; done; cp {} \"$f\"", screen.display()));
    let desktop = rig.desktop();
    let out = call_ok(&AppScreenshot::new(desktop.clone()), json!({})).await;
    assert_eq!((&out["width"], &out["height"]), (&json!(2560), &json!(1440)));
    // Where to click: preview position times this.
    assert_eq!(out["preview_scale"], 2.0);

    let picture = &out[aivyx_core::TOOL_IMAGES_KEY][0];
    assert_eq!(picture["media_type"], "image/jpeg");
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(picture["data"].as_str().unwrap())
        .unwrap();
    assert!(jpeg.len() <= aivyx_core::MAX_TOOL_IMAGE_BYTES);
    assert_eq!(image::load_from_memory(&jpeg).unwrap().width(), 1280);

    let path = Path::new(out["path"].as_str().unwrap());
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(path), mode(path.parent().unwrap())), (0o600, 0o700));

    // Pictures of the screen don't pile up, and nothing else is touched.
    let folder = path.parent().unwrap();
    std::fs::write(folder.join("notes.png"), b"mine").unwrap();
    png(&screen, 64, 36);
    for _ in 0..25 {
        call_ok(&AppScreenshot::new(desktop.clone()), json!({})).await;
    }
    let shots = std::fs::read_dir(folder).unwrap().count();
    assert_eq!(shots, 21, "20 screenshots and the operator's own file");
    assert!(folder.join("notes.png").exists());
}

#[tokio::test]
async fn a_screenshot_program_that_fails_gives_its_reason() {
    let rig = Rig::new();
    for name in ["grim", "maim", "scrot", "import"] {
        rig.program(name, "echo \"no output for you\" >&2; exit 1");
    }
    let err = call_err(&AppScreenshot::new(rig.desktop()), json!({})).await;
    assert!(err.contains("no output for you") && !err.contains("install one"), "{err}");
}

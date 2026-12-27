//! `aivyx-apps` binary entry point (Chapter Deckhand).
//!
//! The daemon spawns this binary via `[[tool_process]]` in `aivyx-pa.toml` when
//! the operator opts in with `[applications]`. It registers the six `app.*`
//! tools and runs the multi-tool harness (same shape as `aivyx-toolkit`).
//!
//! No config file, no network, no state but the last screenshots: the tools shell out to `xdotool`
//! (and a screenshot CLI) on demand and report a missing-binary error with an
//! install hint at call time, so an operator who hasn't installed the tools
//! still gets a clean message rather than a startup failure.

use std::process::ExitCode;
use std::sync::Arc;

use aivyx_apps::backend::Desktop;
use aivyx_apps::tools::{AppClick, AppFocus, AppKey, AppList, AppScreenshot, AppType};
use aivyx_core::Tool;
use aivyx_instance::InstancePaths;
use aivyx_tool::run_multi_tool_subprocess;

#[tokio::main]
async fn main() -> ExitCode {
    // Private to the operator, not the `/tmp` everyone shares.
    let folder = InstancePaths::current()
        .ok()
        .and_then(|paths| paths.tool_process_dir("applications"))
        .map(|dir| dir.join("screenshots"));
    let Some(folder) = folder else {
        eprintln!("aivyx-apps: $HOME is unset; no place for screenshots");
        return ExitCode::from(2);
    };
    let desktop = Arc::new(Desktop::new(folder));
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(AppList::new(desktop.clone())),
        Arc::new(AppScreenshot::new(desktop.clone())),
        Arc::new(AppFocus::new(desktop.clone())),
        Arc::new(AppType::new(desktop.clone())),
        Arc::new(AppKey::new(desktop.clone())),
        Arc::new(AppClick::new(desktop.clone())),
    ];

    match run_multi_tool_subprocess(tools, "aivyx-apps", None).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("aivyx-apps: harness exited with error: {e}");
            ExitCode::from(1)
        }
    }
}

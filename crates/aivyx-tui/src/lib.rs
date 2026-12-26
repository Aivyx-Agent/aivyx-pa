//! `aivyx-tui`, the terminal UI: strips around a line that means now.
//!
//! The daemon is the agent; this crate is a **frontend client** over the
//! local Unix socket, like the plain chat and the Studio. It shows three
//! things on one line: the conversation as it happens, what waits for the
//! operator, and what the daemon's briefing says is coming up and has been
//! done. No capability, trust or audit concern lives here.
//!
//! ## Quarantine invariant
//!
//! This is the **only** crate that depends on `ratatui` / `crossterm`, here
//! and through `aivyx-line`. The substrate crates stay free of them.
//!
//! ## Layout
//!
//! What becomes a strip and how one is answered is in `aivyx-desk`, shared
//! with the Studio. Here:
//!
//! - [`news`]: what is asked of the daemon beside the conversation.
//! - [`page`]: how far the open strip is scrolled.
//! - [`app`]: the run loop, the keys and drawing.

mod app;
mod input;
mod news;
mod page;
mod terminal;

pub use aivyx_line::palette::Theme;
pub use app::run;
pub use terminal::put_back;

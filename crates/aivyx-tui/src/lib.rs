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
//! - [`strips`]: what a tool call is called, and what its page shows.
//! - [`board`]: turns events and the briefing into strips.
//! - [`approval`]: which strip the keys answer, and when they count.
//! - [`news`]: what is asked of the daemon beside the conversation.
//! - [`app`]: the run loop and drawing.
//!
//! Text on a strip that waits for an answer goes through
//! [`strips::written_out`]; the widgets write out whatever else could hide.

mod app;
mod approval;
mod board;
mod input;
mod news;
mod strips;
mod terminal;

pub use aivyx_line::palette::Theme;
pub use app::run;

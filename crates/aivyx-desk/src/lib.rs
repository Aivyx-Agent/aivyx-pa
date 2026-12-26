//! The desk behind both interfaces: what the daemon says becomes strips around
//! a now line, and what waits for the operator is answered by one set of
//! rules. The terminal and the Studio only draw it and pass on what is typed.
//!
//! Builds for wasm32: no I/O, and the clock comes from `web-time`.

pub mod approval;
pub mod board;
mod desk;
mod news;
pub mod record;
pub mod strips;

pub use board::{Ask, Board, Part, Words};
pub use desk::{Desk, Do, LOST, Owed};
pub use news::{Answer, News, Told};

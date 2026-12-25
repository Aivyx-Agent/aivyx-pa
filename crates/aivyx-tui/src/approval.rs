//! The strip an answer goes to: which keys it offers, and when they count.
//!
//! This is the last thing between the agent and an action. The rules: a
//! call of this conversation takes the keyboard, because the reply waits
//! for it; anything else has to be picked up with Tab first; nothing is
//! signed that isn't on screen; keys typed for something else don't answer;
//! and whatever goes wrong is a no.

use std::time::{Duration, Instant};

use aivyx_line::{Action, Id};

use crate::board::Ask;
use crate::news::Answer;

/// How long the keyboard must be quiet before a held strip takes its
/// answer. Someone typing their next message while a reply runs keeps
/// typing when one arrives; without this, the `y` in "my" signs it.
const QUIET: Duration = Duration::from_millis(600);

#[derive(Debug)]
pub(crate) struct Approval {
    pub strip: Id,
    /// What is asked. When it changes on the same strip (a mission at its
    /// next gate), nobody has read it yet.
    pub ask: Ask,
    /// Keys go to this strip.
    pub taken: bool,
    /// Keys before this moment were typed for something else.
    quiet_until: Instant,
    /// Some of the page was on screen at the last frame.
    pub on_screen: bool,
    /// The page is longer than the room it has.
    pub clipped: bool,
    /// The note being written after `d`; it goes along with the no.
    pub note: Option<String>,
}

impl Approval {
    pub fn new(strip: Id, ask: &Ask, now: Instant) -> Self {
        Self {
            strip,
            ask: ask.clone(),
            taken: matches!(ask, Ask::Call { .. }),
            quiet_until: now + QUIET,
            on_screen: false,
            clipped: false,
            note: None,
        }
    }

    /// True when a key pressed `now` may answer. A key that comes too soon
    /// is refused and restarts the wait, so a run of typing never answers;
    /// a deliberate press after a short pause does.
    pub fn keys_ready(&mut self, now: Instant) -> bool {
        if now < self.quiet_until {
            self.quiet_until = now + QUIET;
            return false;
        }
        true
    }

    /// The keys to show now.
    pub fn actions(&self) -> Vec<Action> {
        let ask = &self.ask;
        if self.note.is_some() {
            return keys(&[("Enter", "send back with this note"), ("Esc", "go back")]);
        }
        if !self.taken {
            return keys(&[("Tab", "pick up to answer")]);
        }
        let mut list = vec![("y", "sign")];
        list.push(match ask {
            Ask::Call { .. } => ("n", "send back (default)"),
            Ask::Gate { .. } | Ask::Other(Answer::Team { .. }) => ("n", "turn down, which ends the mission"),
            Ask::Other(_) => ("n", "send back"),
        });
        if takes_a_note(ask) {
            list.push(("d", "send back with a note"));
        }
        if self.clipped {
            list.push(("a", "show the end"));
        }
        if !matches!(ask, Ask::Call { .. }) {
            list.push(("Esc", "leave it waiting"));
        }
        keys(&list)
    }
}

/// Whether anyone reads a note: the model does after a call, and a proposal
/// keeps it. A mission that was turned down has ended.
pub(crate) fn takes_a_note(ask: &Ask) -> bool {
    matches!(ask, Ask::Call { .. } | Ask::Other(Answer::Proposal { .. }))
}

fn keys(list: &[(&str, &str)]) -> Vec<Action> {
    list.iter().map(|(k, l)| Action { key: (*k).into(), label: (*l).into() }).collect()
}

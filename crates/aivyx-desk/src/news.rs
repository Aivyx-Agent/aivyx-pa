//! What the daemon knows beside the conversation, and the answers that go
//! back to it.

use aivyx_ipc::TeamMissionRecord;
use aivyx_ipc::briefing::Briefing;
use aivyx_ipc::parked::{ParkedState, ParkedStep};
use aivyx_ipc::protocol::PersonaProposalSummary;

/// One look at the daemon. A part that couldn't be read is `None`, and what
/// the line already shows of it stays.
#[derive(Debug, Clone, Default)]
pub struct News {
    pub briefing: Option<Briefing>,
    pub missions: Option<Vec<TeamMissionRecord>>,
    pub parked: Vec<ParkedStep>,
    pub proposals: Vec<PersonaProposalSummary>,
    /// Runs left in the backlog, while it is being worked through.
    pub backlog: Option<usize>,
}

/// An answer to something that waits outside the conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Team { mission: String, step: String },
    Parked { id: String },
    Proposal { id: String },
}

/// What came of an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    /// Done; holds what there is to say about it.
    Done(Option<String>),
    /// Accepted, but what was signed failed. It can't be signed again.
    Failed(String),
    /// Not accepted, or it never arrived: it waits again.
    NotTaken(String),
}

impl Told {
    pub fn of(step: ParkedStep, signed: bool) -> Self {
        match step.state {
            ParkedState::Failed => Told::Failed(step.result.unwrap_or_else(|| "the step failed".into())),
            _ => Told::Done(step.result.filter(|_| signed)),
        }
    }
}

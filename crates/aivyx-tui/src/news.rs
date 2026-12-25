//! What the daemon knows beside the conversation: the briefing, the team
//! missions and the steps parked for review. Read on its own connections, in
//! the background, so a slow answer never holds up the screen.

use std::path::PathBuf;

use aivyx_channel::daemon_client as client;
use aivyx_channel::daemon_ipc::{PersonaProposalResolution, PersonaProposalSummary};
use aivyx_channel::team_mission::TeamMissionRecord;
use aivyx_ipc::briefing::{Briefing, NeedsYouAction};
use aivyx_ipc::parked::ParkedStep;

/// One look at the daemon. A part that couldn't be read is `None`, and what
/// the line already shows of it stays.
#[derive(Debug, Clone, Default)]
pub(crate) struct News {
    pub briefing: Option<Briefing>,
    pub missions: Option<Vec<TeamMissionRecord>>,
    pub parked: Vec<ParkedStep>,
    pub proposals: Vec<PersonaProposalSummary>,
    /// Runs left in the backlog, while it is being worked through.
    pub backlog: Option<usize>,
}

pub(crate) async fn fetch(socket: PathBuf) -> News {
    let (briefing, missions, status) = tokio::join!(
        client::get_briefing(&socket),
        client::team_mission_list(&socket),
        client::loop_status(&socket),
    );
    let briefing = briefing.ok();
    let asks = |f: fn(&NeedsYouAction) -> bool| {
        briefing.as_ref().is_some_and(|b| b.needs_you.iter().any(|n| f(&n.action)))
    };
    // The briefing gives one sentence; what is signed is the whole of it.
    let parked = match asks(|a| matches!(a, NeedsYouAction::ParkedStep { .. })) {
        true => client::get_parked_steps(&socket).await.unwrap_or_default(),
        false => Vec::new(),
    };
    let proposals = match asks(|a| matches!(a, NeedsYouAction::Review)) {
        true => client::list_persona_proposals(&socket, "Pending", 50).await.map(|p| p.0).unwrap_or_default(),
        false => Vec::new(),
    };
    News {
        briefing,
        missions: missions.ok(),
        parked,
        proposals,
        backlog: status.ok().filter(|s| s.0.active).map(|s| s.1),
    }
}

/// An answer to something that waits outside the conversation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Answer {
    Team { mission: String, step: String },
    Parked { id: String },
    Proposal { id: String },
}

/// Gives the answer. `Ok` holds a word or two for the strip when there is
/// more to say than "signed"; `Err` why it didn't work.
pub(crate) async fn give(
    socket: PathBuf,
    answer: Answer,
    signed: bool,
    note: Option<String>,
) -> Result<Option<String>, String> {
    let told = match answer {
        Answer::Team { mission, step } => {
            client::resolve_team_gate(&socket, mission, step, signed).await.map(|_| None)
        }
        Answer::Parked { id } => match client::resolve_parked_step(&socket, id, signed).await {
            Ok(step) if step.state == aivyx_ipc::parked::ParkedState::Failed => {
                return Err(step.result.unwrap_or_else(|| "the step failed".into()));
            }
            other => other.map(|step| step.result.filter(|_| signed)),
        },
        Answer::Proposal { id } => {
            let how = match signed {
                true => PersonaProposalResolution::Approve,
                false => PersonaProposalResolution::Reject { reason: note },
            };
            client::resolve_persona_proposal(&socket, &id, how).await.map(|_| None)
        }
    };
    told.map_err(|e| e.to_string())
}

//! What the daemon knows beside the conversation: the briefing, the team
//! missions and the steps parked for review. Read on its own connections, in
//! the background, so a slow answer never holds up the screen.

use std::path::PathBuf;

use aivyx_channel::daemon_client as client;
use aivyx_channel::daemon_ipc::PersonaProposalResolution;
use aivyx_desk::{Answer, News, Told};
use aivyx_ipc::briefing::NeedsYouAction;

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

/// Gives the answer.
pub(crate) async fn give(
    socket: PathBuf,
    answer: Answer,
    signed: bool,
    note: Option<String>,
) -> Told {
    let told = match answer {
        Answer::Team { mission, step } => {
            client::resolve_team_gate(&socket, mission, step, signed).await.map(|_| Told::Done(None))
        }
        Answer::Parked { id } => {
            client::resolve_parked_step(&socket, id, signed).await.map(|step| Told::of(step, signed))
        }
        Answer::Proposal { id } => {
            let how = match signed {
                true => PersonaProposalResolution::Approve,
                false => PersonaProposalResolution::Reject { reason: note },
            };
            client::resolve_persona_proposal(&socket, &id, how).await.map(|_| Told::Done(None))
        }
    };
    told.unwrap_or_else(|e| Told::NotTaken(e.to_string()))
}

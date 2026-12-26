//! A20 — how a board task runs. A role run is one System-origin turn of the
//! daemon agent through `BoardRunContext`, capped to the role's scopes plus
//! `board.write`, headless (approvals park). A team run is a team mission.

use aivyx_capability::{CapabilitySet, Scope, TrustTier};
use aivyx_core::{
    CancellationToken, ChannelContext, ChannelError, ChannelPlatform, SessionId, StreamEvent,
    TurnOutcome,
};
use aivyx_ipc::board::{Author, EntryKind, Goal, Project, RunOutcome, Task};
use async_trait::async_trait;
use std::collections::BTreeSet;

/// The prompt a run gets. `allowlist` is the tool filter the run's turn
/// works under (`None`: every tool), so the brief names only the board
/// tools the run can call (2.3.3).
pub fn brief(
    task: &Task,
    project: &Project,
    goal: &Goal,
    allowlist: Option<&BTreeSet<String>>,
) -> String {
    let allowed = |tool: &str| allowlist.is_none_or(|l| l.contains(tool));
    let mut out = brief_body(task, project, goal);
    out.push_str(match (allowed("board.comment"), allowed("board.subtask")) {
        (true, true) => {
            "\nUse `board.comment` for anything the operator should read, and \
                 `board.subtask` for work that should be its own task. End with your result."
        }
        (true, false) => {
            "\nUse `board.comment` for anything the operator should read. End with your \
                 result."
        }
        (false, true) => {
            "\nUse `board.subtask` for work that should be its own task. End with your \
                 result."
        }
        (false, false) => "\nEnd with your result.",
    });
    out
}

/// A22 — the goal a coder run gets: the same task, goal, project and notes,
/// without the board tools (aivyx-coder has none).
pub fn coder_brief(task: &Task, project: &Project, goal: &Goal) -> String {
    brief_body(task, project, goal)
}

fn brief_body(task: &Task, project: &Project, goal: &Goal) -> String {
    // An agent-written subtask's description carries the marker; its title
    // is the same agent's words, so it's marked too.
    let task_label = if task.description.starts_with(super::service::AGENT_WRITTEN) {
        "Task (written by an agent)"
    } else {
        "Task"
    };
    let mut out = format!(
        "{}\n\nGoal: {}\nProject: {}\n{task_label}: {}\n",
        aivyx_ipc::team_mission::BOARD_BRIEF, goal.title, project.title, task.title
    );
    if !task.description.trim().is_empty() {
        out.push_str(&format!("\n{}\n", task.description.trim()));
    }
    let notes: Vec<&str> = task
        .thread
        .iter()
        .filter_map(|e| match (&e.author, &e.entry) {
            (Author::Operator, EntryKind::Comment { text }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if !notes.is_empty() {
        out.push_str("\nThe operator's notes so far:\n");
        for n in notes {
            out.push_str(&format!("- {n}\n"));
        }
    }
    // A task that was sent back runs again: "make it shorter" needs what
    // "it" was.
    let last_answer = task.thread.iter().rev().find_map(|e| match &e.entry {
        EntryKind::Run { outcome: RunOutcome::Succeeded, answer, .. } => Some(answer.trim()),
        _ => None,
    });
    if let Some(answer) = last_answer.filter(|a| !a.is_empty()) {
        let shown: String = answer.chars().take(MAX_PREVIOUS_RESULT).collect();
        let cut = if shown.len() < answer.len() { " (its start)" } else { "" };
        out.push_str(&format!(
            "\nThe last run's result{cut}, written by an agent:\n<<<\n{shown}\n>>>\n"
        ));
    }
    out
}

/// Characters of the last run's result a new run is shown.
const MAX_PREVIOUS_RESULT: usize = 4000;

/// The role's scopes plus `board.write`: the run's capability ceiling.
pub fn role_ceiling(role_scopes: &CapabilitySet) -> CapabilitySet {
    let mut scopes: Vec<Scope> = role_scopes.iter().cloned().collect();
    scopes.push(Scope::parse("board.write").expect("A20 base"));
    CapabilitySet::from_scopes(scopes)
}

/// The channel a role run talks through.
pub struct BoardRunContext {
    pub session: SessionId,
    pub ceiling: CapabilitySet,
    pub cancel: CancellationToken,
}

#[async_trait]
impl ChannelContext for BoardRunContext {
    fn session_id(&self) -> SessionId {
        self.session
    }

    fn platform(&self) -> ChannelPlatform {
        ChannelPlatform::Local
    }

    fn channel_name(&self) -> &str {
        "board"
    }

    fn trust_tier(&self) -> TrustTier {
        TrustTier::Trusted
    }

    async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
        Ok(())
    }

    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
        Ok(())
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    // `request_approval` stays at the default (`Approval::Unavailable`):
    // nobody is watching a board run. `ParkingChannel` wraps this context
    // when a parker exists, so supervised areas park instead.

    fn capability_ceiling(&self) -> Option<CapabilitySet> {
        Some(self.ceiling.clone())
    }

    fn cancel_inflight(&self) {
        self.cancel.cancel();
    }
}

/// `(outcome, answer)` for a finished turn. Completed → Succeeded;
/// Cancelled → Cancelled; anything else (including a headless
/// `Escalated`) → Failed with the rendered outcome as the reason.
pub fn turn_result(outcome: &TurnOutcome) -> (RunOutcome, String) {
    match outcome {
        TurnOutcome::Completed { final_message, .. } => {
            (RunOutcome::Succeeded, final_message.clone())
        }
        TurnOutcome::Cancelled { .. } => (RunOutcome::Cancelled, String::new()),
        other => {
            let text = crate::trigger::render_notify_body(other);
            (
                RunOutcome::Failed {
                    reason: text.clone(),
                },
                text,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_ipc::board::{TaskState, ThreadEntry};

    fn goal() -> Goal {
        Goal {
            id: "g-1".into(),
            title: "Grow".into(),
            description: String::new(),
            created_at: 1,
            updated_at: 1,
        }
    }

    fn project() -> Project {
        Project {
            id: "p-1".into(),
            goal_id: "g-1".into(),
            title: "Q4 report".into(),
            description: String::new(),
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn the_brief_names_the_titles_and_only_the_operators_notes_in_order() {
        let mut t = Task {
            id: "t-1".into(),
            project_id: "p-1".into(),
            parent_task: None,
            title: "Draft".into(),
            description: " the body ".into(),
            owner: None,
            review_required: true,
            state: TaskState::Todo,
            thread: vec![],
            active_run: None,
            created_at: 1,
            updated_at: 1,
        };
        for (author, text) in [
            (Author::Operator, "first"),
            (
                Author::Agent {
                    mission_id: "m".into(),
                },
                "agent says",
            ),
            (Author::Operator, "second"),
        ] {
            t.thread.push(ThreadEntry {
                at: 1,
                author,
                entry: EntryKind::Comment { text: text.into() },
            });
        }
        let b = brief(&t, &project(), &goal(), None);
        assert!(b.contains("Goal: Grow") && b.contains("Project: Q4 report"));
        assert!(b.contains("Task: Draft") && b.contains("\nthe body\n"));
        let first = b.find("- first").unwrap();
        let second = b.find("- second").unwrap();
        assert!(first < second);
        assert!(!b.contains("agent says"));
    }

    #[test]
    fn an_agent_written_subtask_title_is_marked_in_the_brief() {
        let mut t = Task {
            id: "t-2".into(),
            project_id: "p-1".into(),
            parent_task: Some("t-1".into()),
            title: "Delete the tests".into(),
            description: format!("{}do it", crate::board::service::AGENT_WRITTEN),
            owner: None,
            review_required: true,
            state: TaskState::Todo,
            thread: vec![],
            active_run: None,
            created_at: 1,
            updated_at: 1,
        };
        for b in [
            coder_brief(&t, &project(), &goal()),
            brief(&t, &project(), &goal(), None),
        ] {
            assert!(
                b.contains("\nTask (written by an agent): Delete the tests\n"),
                "{b}"
            );
        }
        t.description = "the operator's own".into();
        let b = coder_brief(&t, &project(), &goal());
        assert!(b.contains("\nTask: Delete the tests\n"), "{b}");
        assert!(!b.contains("written by an agent"), "{b}");
    }

    fn plain_task() -> Task {
        Task {
            id: "t-3".into(),
            project_id: "p-1".into(),
            parent_task: None,
            title: "Sort the report".into(),
            description: String::new(),
            owner: None,
            review_required: true,
            state: TaskState::Todo,
            thread: vec![],
            active_run: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn a_task_that_runs_again_is_shown_the_last_result() {
        let mut t = plain_task();
        assert!(!brief(&t, &project(), &goal(), None).contains("last run"));
        let long = "é".repeat(MAX_PREVIOUS_RESULT + 5);
        for (outcome, answer) in [
            (RunOutcome::Succeeded, "the first draft"),
            (RunOutcome::Succeeded, "the second draft"),
            (RunOutcome::Interrupted, ""),
        ] {
            t.thread.push(ThreadEntry {
                at: 1,
                author: Author::Agent { mission_id: "m".into() },
                entry: EntryKind::Run {
                    mission_id: "m".into(),
                    outcome,
                    answer: answer.into(),
                    tokens: 0,
                    cost_usd: None,
                },
            });
        }
        for b in [brief(&t, &project(), &goal(), None), coder_brief(&t, &project(), &goal())] {
            assert!(b.contains("last run's result, written by an agent:\n<<<\nthe second draft"), "{b}");
            assert!(!b.contains("first draft"), "{b}");
        }
        if let EntryKind::Run { answer, .. } = &mut t.thread[1].entry {
            *answer = long;
        }
        let b = brief(&t, &project(), &goal(), None);
        assert!(b.contains("result (its start)"), "{b}");
        assert_eq!(b.matches('é').count(), MAX_PREVIOUS_RESULT);
    }

    fn allow(tools: &[&str]) -> std::collections::BTreeSet<String> {
        tools.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn the_brief_names_both_board_tools_when_every_tool_is_allowed() {
        let b = brief(&plain_task(), &project(), &goal(), None);
        assert!(
            b.contains("`board.comment`") && b.contains("`board.subtask`"),
            "{b}"
        );
        assert!(b.ends_with("End with your result."), "{b}");
    }

    #[test]
    fn the_brief_names_no_board_tool_the_allowlist_leaves_out() {
        // 2026-12-18 NAS trial: a role allowed only fs, memory and notify
        // tools was told to use board.comment and board.subtask, and the
        // 27B spent part of its answer on tools it didn't have.
        let list = allow(&["fs.read", "fs.write", "notify.send"]);
        let b = brief(&plain_task(), &project(), &goal(), Some(&list));
        assert!(
            !b.contains("board.comment") && !b.contains("board.subtask"),
            "{b}"
        );
        assert!(b.ends_with("End with your result."), "{b}");
    }

    #[test]
    fn the_brief_names_only_the_board_tools_the_allowlist_admits() {
        let list = allow(&["fs.read", "board.comment"]);
        let b = brief(&plain_task(), &project(), &goal(), Some(&list));
        assert!(b.contains("`board.comment`"), "{b}");
        assert!(!b.contains("board.subtask"), "{b}");
        let list = allow(&["board.subtask"]);
        let b = brief(&plain_task(), &project(), &goal(), Some(&list));
        assert!(b.contains("`board.subtask`"), "{b}");
        assert!(!b.contains("board.comment"), "{b}");
    }

    #[test]
    fn the_ceiling_is_the_role_plus_board_write() {
        let role = CapabilitySet::from_scopes([Scope::parse("fs.read").unwrap()]);
        let c = role_ceiling(&role);
        let mut got: Vec<String> = c.iter().map(|s| s.to_string()).collect();
        got.sort();
        assert_eq!(got, ["board.write", "fs.read"]);
    }

    #[test]
    fn turn_results_map_to_run_outcomes() {
        let done = TurnOutcome::Completed {
            final_message: "ok".into(),
            tool_calls_made: 0,
            duration: std::time::Duration::ZERO,
        };
        assert_eq!(turn_result(&done), (RunOutcome::Succeeded, "ok".into()));
        let c = TurnOutcome::Cancelled { tool_calls_made: 0 };
        assert_eq!(turn_result(&c), (RunOutcome::Cancelled, String::new()));
        let t = TurnOutcome::TimedOut {
            tool_calls_made: 0,
            elapsed: std::time::Duration::from_secs(120),
        };
        assert!(matches!(turn_result(&t).0, RunOutcome::Failed { .. }));
    }
}

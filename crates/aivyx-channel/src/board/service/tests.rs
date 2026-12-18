//! Tests for the board service: a temp store, a real audit chain, and a
//! scripted agent that records what each turn saw.

use super::*;
use aivyx_capability::Scope;
use aivyx_core::{AgentId, MessageContent, MessageOrigin, TokenUsage, TurnId};
use aivyx_crypto::MasterKey;
use aivyx_ipc::board::{Author, EntryKind, NewAgent, WorksAs};
use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};
use async_trait::async_trait;
use std::sync::Mutex as StdMutex;

const WAIT: Duration = Duration::from_secs(5);

/// What one turn saw.
#[derive(Debug, Clone)]
struct Seen {
    text: String,
    origin: MessageOrigin,
    ceiling: Option<CapabilitySet>,
    session: SessionId,
}

#[derive(Clone)]
enum Reply {
    Done(String),
    Fail(String),
    Panic,
}

/// Records each turn, optionally holds until released (or cancelled),
/// optionally appends an `LlmCost`, then replies as scripted.
struct ScriptedAgent {
    id: AgentId,
    caps: CapabilitySet,
    seen: Arc<StdMutex<Vec<Seen>>>,
    reply: StdMutex<Reply>,
    hold: bool,
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    cost_log: Option<Arc<PersistentAuditLog>>,
}

impl ScriptedAgent {
    fn new(reply: Reply) -> Self {
        ScriptedAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
            seen: Arc::new(StdMutex::new(Vec::new())),
            reply: StdMutex::new(reply),
            hold: false,
            started: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Notify::new()),
            cost_log: None,
        }
    }
}

#[async_trait]
impl aivyx_core::Agent for ScriptedAgent {
    fn id(&self) -> AgentId {
        self.id
    }
    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }
    async fn turn(&self, message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
        let text = match &message.content {
            MessageContent::Text(t) => t.clone(),
            _ => String::new(),
        };
        self.seen.lock().unwrap().push(Seen {
            text,
            origin: message.origin,
            ceiling: channel.capability_ceiling(),
            session: channel.session_id(),
        });
        self.started.notify_one();
        if self.hold {
            let cancel = channel.cancellation_token();
            tokio::select! {
                _ = self.release.notified() => {}
                _ = cancel.cancelled() => return TurnOutcome::Cancelled { tool_calls_made: 0 },
            }
        }
        if let Some(log) = &self.cost_log {
            let usage = TokenUsage {
                input_tokens: 100,
                output_tokens: 20,
                ..TokenUsage::default()
            };
            log.append(AuditEvent::LlmCost {
                turn_id: TurnId::new(),
                model: "m".into(),
                usage,
            })
            .unwrap();
        }
        match self.reply.lock().unwrap().clone() {
            Reply::Done(text) => TurnOutcome::Completed {
                final_message: text,
                tool_calls_made: 0,
                duration: Duration::ZERO,
            },
            Reply::Fail(why) => TurnOutcome::Failed(aivyx_core::AivyxError::Internal(why)),
            Reply::Panic => panic!("scripted agent panic"),
        }
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    storage: Arc<dyn Storage>,
    board: BoardService,
    audit: Arc<PersistentAuditLog>,
    missions: DomainHandle,
}

struct Setup {
    agent: Arc<ScriptedAgent>,
    team: Option<TeamMissionService>,
    notify: Option<Arc<NotifyDispatcher>>,
}

async fn open() -> (tempfile::TempDir, Arc<dyn Storage>, Arc<PersistentAuditLog>) {
    let dir = tempfile::tempdir().unwrap();
    let storage: Arc<dyn Storage> = RedbStorage::open(
        StorageConfig::new(dir.path().join("s.redb")),
        MasterKey::from_raw([3u8; 32]),
    )
    .await
    .unwrap();
    let audit = Arc::new(
        PersistentAuditLog::open(Arc::clone(&storage), [7u8; 32])
            .await
            .unwrap(),
    );
    (dir, storage, audit)
}

fn roles() -> HashMap<String, CapabilitySet> {
    let mut roles = HashMap::new();
    roles.insert(
        "writer".to_string(),
        CapabilitySet::from_scopes([
            Scope::parse("fs.read").unwrap(),
            Scope::parse("memory.read").unwrap(),
        ]),
    );
    roles
}

async fn fixture_with(setup: Setup) -> Fx {
    let (dir, storage, audit) = open().await;
    fixture_on(dir, storage, audit, setup).await
}

async fn fixture_on(
    dir: tempfile::TempDir,
    storage: Arc<dyn Storage>,
    audit: Arc<PersistentAuditLog>,
    setup: Setup,
) -> Fx {
    fixture_timed(dir, storage, audit, setup, Duration::from_millis(500)).await
}

/// [`fixture_on`] with a coder SIGTERM grace of `grace`.
async fn fixture_timed(
    dir: tempfile::TempDir,
    storage: Arc<dyn Storage>,
    audit: Arc<PersistentAuditLog>,
    setup: Setup,
    grace: Duration,
) -> Fx {
    let missions = storage.domain(KeyDomain::Missions);
    let deps = BoardDeps {
        store: storage.domain(KeyDomain::Board),
        missions: missions.clone(),
        audit: Arc::clone(&audit),
        agent: setup.agent,
        turn_lock: Arc::new(tokio::sync::Mutex::new(())),
        parker: None,
        run_tool_allowlist: None,
        roles: roles(),
        team: setup.team,
        notify_target: setup.notify.as_ref().map(|_| "ops".to_string()),
        notify: setup.notify,
        protected_paths: vec![dir.path().join("pa-data")],
        home: Some(dir.path().to_path_buf()),
        // A coder test writes its fake here (`write_coder`).
        coder_bin: Some(dir.path().join("fake-coder")),
    };
    Fx {
        _dir: dir,
        storage,
        board: BoardService::with_timings(
            deps,
            Duration::from_millis(20),
            Duration::from_secs(20),
            grace,
        ),
        audit,
        missions,
    }
}

async fn fixture(agent: Arc<ScriptedAgent>) -> Fx {
    fixture_with(Setup {
        agent,
        team: None,
        notify: None,
    })
    .await
}

/// A goal, a project and one task owned by `owner`.
async fn seed(fx: &Fx, owner: Option<Owner>) -> String {
    let g = fx.board.create_goal("Grow sales", "").await.unwrap();
    let p = fx.board.create_project(&g, "Q4 report", "").await.unwrap();
    fx.board
        .create_task(NewTask {
            project_id: p,
            parent_task: None,
            title: "Draft".into(),
            description: "the numbers".into(),
            owner,
            review_required: true,
        })
        .await
        .unwrap()
}

fn writer() -> Option<Owner> {
    Some(Owner::Role {
        name: "writer".into(),
    })
}

async fn wait_not_running(fx: &Fx, id: &str) -> Task {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let t = fx.board.task(id).await.unwrap();
        if t.state != TaskState::Running {
            // `change_task` writes the task and then its audit event under
            // the write lock; taking the lock once waits out that gap, so
            // callers can assert on the audit ops right away.
            drop(fx.board.inner.write_lock.lock().await);
            return t;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "task {id} still Running"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn mission_state(fx: &Fx, id: &str) -> mission::MissionState {
    mission::get_mission(&fx.missions, id)
        .await
        .unwrap()
        .unwrap()
        .state
}

/// `(op, actor)` of every `BoardChanged` on the chain, in order.
fn ops(audit: &PersistentAuditLog) -> Vec<(String, String)> {
    audit
        .entries()
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            AuditEvent::BoardChanged { op, actor, .. } => Some((op, actor)),
            _ => None,
        })
        .collect()
}

fn op_names(audit: &PersistentAuditLog) -> Vec<String> {
    ops(audit).into_iter().map(|(op, _)| op).collect()
}

fn last_run(t: &Task) -> (String, RunOutcome, String, u64) {
    t.thread
        .iter()
        .rev()
        .find_map(|e| match &e.entry {
            EntryKind::Run {
                mission_id,
                outcome,
                answer,
                tokens,
                ..
            } => Some((mission_id.clone(), outcome.clone(), answer.clone(), *tokens)),
            _ => None,
        })
        .expect("a Run entry")
}

async fn assert_chain_verifies(fx: &Fx) {
    assert!(fx.audit.is_healthy());
    fx.audit.verify().unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let r = PersistentAuditLog::verify_from_disk(Arc::clone(&fx.storage), [7u8; 32]).await;
        match &r {
            Ok(rep) if rep.entries_verified == fx.audit.len() => return,
            _ if tokio::time::Instant::now() >= deadline => {
                panic!("chain does not verify from disk: {r:?}")
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
}

// ---- 1. creation --------------------------------------------------------

#[tokio::test]
async fn creation_persists_and_checks_parents_and_titles() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await;
    let t = seed(&fx, None).await;
    let snap = fx.board.snapshot().await.unwrap();
    assert_eq!(snap.goals.len(), 1);
    assert_eq!(snap.projects.len(), 1);
    assert_eq!(snap.tasks.len(), 1);
    assert_eq!(snap.tasks[0].id, t);
    assert_eq!(snap.projects[0].goal_id, snap.goals[0].id);
    assert_eq!(snap.tasks[0].project_id, snap.projects[0].id);
    assert_eq!(snap.tasks[0].state, TaskState::Todo);

    assert_eq!(
        fx.board.create_project("g-nope", "P", "").await,
        Err(BoardError::NotFound("goal"))
    );
    let bad = NewTask {
        project_id: "p-nope".into(),
        parent_task: None,
        title: "T".into(),
        description: String::new(),
        owner: None,
        review_required: true,
    };
    assert_eq!(
        fx.board.create_task(bad.clone()).await,
        Err(BoardError::NotFound("project"))
    );
    assert_eq!(
        fx.board.create_goal("  ", "").await,
        Err(BoardError::Empty("the title"))
    );
    let g = snap.goals[0].id.clone();
    assert_eq!(
        fx.board.create_project(&g, "", "").await,
        Err(BoardError::Empty("the title"))
    );
    let empty = NewTask {
        project_id: snap.projects[0].id.clone(),
        title: " ".into(),
        ..bad
    };
    assert_eq!(
        fx.board.create_task(empty).await,
        Err(BoardError::Empty("the title"))
    );
    // Only the three successful creations reached the chain.
    assert_eq!(op_names(&fx.audit), ["created", "created", "created"]);
    assert!(ops(&fx.audit).iter().all(|(_, a)| a == "operator"));
}

// ---- 2. role run, success -----------------------------------------------

#[tokio::test]
async fn a_role_run_succeeds_into_review() {
    let (dir, storage, audit) = open().await;
    let mut agent = ScriptedAgent::new(Reply::Done("done".into()));
    agent.cost_log = Some(Arc::clone(&audit));
    let agent = Arc::new(agent);
    let seen = Arc::clone(&agent.seen);
    let fx = fixture_on(
        dir,
        storage,
        audit,
        Setup {
            agent,
            team: None,
            notify: None,
        },
    )
    .await;
    let t = seed(&fx, writer()).await;

    let mid = fx.board.start(&t).await.unwrap();
    assert!(mid.starts_with("b-") && mid.len() == 10, "{mid}");
    assert!(matches!(
        fx.board.task(&t).await.unwrap().state,
        TaskState::Running | TaskState::Review
    ));

    let task = wait_not_running(&fx, &t).await;
    assert_eq!(task.state, TaskState::Review);
    assert!(task.active_run.is_none());
    let (run_mid, outcome, answer, tokens) = last_run(&task);
    assert_eq!(run_mid, mid);
    assert_eq!(outcome, RunOutcome::Succeeded);
    assert_eq!(answer, "done");
    assert_eq!(tokens, 120, "input + output of the turn's LlmCost");
    assert_eq!(
        mission_state(&fx, &mid).await,
        mission::MissionState::Completed
    );
    let record = mission::get_mission(&fx.missions, &mid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.role_name, "writer");

    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].origin, MessageOrigin::System);
    for title in ["Draft", "Grow sales", "Q4 report", "the numbers"] {
        assert!(seen[0].text.contains(title), "{title} in {}", seen[0].text);
    }
    let mut ceiling: Vec<String> = seen[0]
        .ceiling
        .as_ref()
        .expect("a ceiling")
        .iter()
        .map(|s| s.to_string())
        .collect();
    ceiling.sort();
    assert_eq!(ceiling, ["board.write", "fs.read", "memory.read"]);

    // 8. audit: three creations, started, finished; the chain verifies.
    assert_eq!(
        ops(&fx.audit),
        [
            ("created".into(), "operator".into()),
            ("created".into(), "operator".into()),
            ("created".into(), "operator".into()),
            ("started".into(), "operator".into()),
            ("finished".into(), "agent".into()),
        ]
    );
    fx.board.approve(&t).await.unwrap();
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Done);
    assert_eq!(op_names(&fx.audit).last().unwrap(), "approved");
    assert_chain_verifies(&fx).await;
}

// ---- 3. role run, failure -----------------------------------------------

#[tokio::test]
async fn a_failed_role_run_goes_back_to_todo() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Fail("boom".into())))).await;
    let t = seed(&fx, writer()).await;
    let mid = fx.board.start(&t).await.unwrap();
    let task = wait_not_running(&fx, &t).await;
    assert_eq!(task.state, TaskState::Todo);
    let (_, outcome, _, _) = last_run(&task);
    match outcome {
        RunOutcome::Failed { reason } => assert!(reason.contains("boom"), "{reason}"),
        other => panic!("expected Failed, got {other:?}"),
    }
    assert_eq!(
        mission_state(&fx, &mid).await,
        mission::MissionState::Cancelled
    );
    assert_eq!(
        op_names(&fx.audit)[3..],
        ["started".to_string(), "finished".to_string()]
    );
    assert_chain_verifies(&fx).await;
}

// ---- 4. send-back comments reach the brief -------------------------------

#[tokio::test]
async fn send_back_notes_reach_the_next_brief() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let t = seed(&fx, writer()).await;
    fx.board.start(&t).await.unwrap();
    assert_eq!(wait_not_running(&fx, &t).await.state, TaskState::Review);
    fx.board
        .send_back(&t, "use last month's figures")
        .await
        .unwrap();
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
    fx.board.start(&t).await.unwrap();
    wait_not_running(&fx, &t).await;
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert!(!seen[0].text.contains("last month"));
    assert!(seen[1].text.contains("use last month's figures"));
    assert_eq!(
        op_names(&fx.audit)[3..],
        ["started", "finished", "sent_back", "started", "finished"].map(String::from)
    );
}

// ---- 5. cancel while running --------------------------------------------

#[tokio::test]
async fn cancel_stops_the_run_and_stays_cancelled() {
    let mut agent = ScriptedAgent::new(Reply::Done("done".into()));
    agent.hold = true;
    let agent = Arc::new(agent);
    let started = Arc::clone(&agent.started);
    let fx = fixture(agent).await;
    let t = seed(&fx, writer()).await;
    let mid = fx.board.start(&t).await.unwrap();
    tokio::time::timeout(WAIT, started.notified())
        .await
        .expect("the turn started");

    fx.board.cancel(&t).await.unwrap();
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Cancelled);

    // The run ends (the token fired) and closes its mission record.
    let deadline = tokio::time::Instant::now() + WAIT;
    while mission_state(&fx, &mid).await != mission::MissionState::Cancelled {
        assert!(tokio::time::Instant::now() < deadline, "mission not closed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let task = fx.board.task(&t).await.unwrap();
    assert_eq!(task.state, TaskState::Cancelled);
    assert!(
        !task
            .thread
            .iter()
            .any(|e| matches!(e.entry, EntryKind::Run { .. })),
        "the cancelled run didn't finish the task"
    );
    assert_eq!(
        op_names(&fx.audit)[3..],
        ["started".to_string(), "cancelled".to_string()]
    );
    assert!(fx.board.inner.runs.lock().unwrap().is_empty());
    assert!(fx.board.inner.cancels.lock().unwrap().is_empty());
    assert_chain_verifies(&fx).await;
}

// ---- 6. agent tools -----------------------------------------------------

#[tokio::test]
async fn agent_tools_work_only_from_the_runs_session() {
    let mut agent = ScriptedAgent::new(Reply::Done("done".into()));
    agent.hold = true;
    let agent = Arc::new(agent);
    let (started, release, seen) = (
        Arc::clone(&agent.started),
        Arc::clone(&agent.release),
        Arc::clone(&agent.seen),
    );
    let fx = fixture(agent).await;
    let t = seed(&fx, writer()).await;
    let mid = fx.board.start(&t).await.unwrap();
    tokio::time::timeout(WAIT, started.notified())
        .await
        .expect("the turn started");
    let session = seen.lock().unwrap()[0].session;
    assert_eq!(
        fx.board.run_binding(&session),
        Some((t.clone(), mid.clone()))
    );

    fx.board.agent_comment(&session, "halfway").await.unwrap();
    assert_eq!(
        fx.board.agent_comment(&SessionId::new(), "sneaky").await,
        Err(BoardError::NotAllowed("not in a board run"))
    );
    let sub = fx
        .board
        .agent_subtask(&session, "Check sources", "the PDFs")
        .await
        .unwrap();
    assert_eq!(
        fx.board.agent_subtask(&SessionId::new(), "x", "").await,
        Err(BoardError::NotAllowed("not in a board run"))
    );

    let parent = fx.board.task(&t).await.unwrap();
    let comment = parent
        .thread
        .iter()
        .find(|e| matches!(&e.entry, EntryKind::Comment { text } if text == "halfway"))
        .expect("the comment");
    assert_eq!(
        comment.author,
        Author::Agent {
            mission_id: mid.clone()
        }
    );
    let sub = fx.board.task(&sub).await.unwrap();
    assert_eq!(sub.parent_task.as_deref(), Some(t.as_str()));
    assert_eq!(sub.project_id, parent.project_id);
    assert_eq!(sub.owner, None);
    assert_eq!(sub.description, "(written by an agent) the PDFs");
    assert!(sub.review_required);
    assert_eq!(sub.state, TaskState::Todo);

    release.notify_one();
    wait_not_running(&fx, &t).await;
    assert_eq!(fx.board.run_binding(&session), None, "unregistered");
    assert_eq!(
        fx.board.agent_comment(&session, "late").await,
        Err(BoardError::NotAllowed("not in a board run"))
    );
    assert_eq!(
        ops(&fx.audit)[3..],
        [
            ("started".into(), "operator".into()),
            ("commented".into(), "agent".into()),
            ("subtask_added".into(), "agent".into()),
            ("finished".into(), "agent".into()),
        ]
    );
    assert_chain_verifies(&fx).await;
}

#[tokio::test]
async fn a_panicking_run_still_unregisters_its_session() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Panic));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let t = seed(&fx, writer()).await;
    fx.board.start(&t).await.unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let ran = !seen.lock().unwrap().is_empty();
        if ran
            && fx.board.inner.runs.lock().unwrap().is_empty()
            && fx.board.inner.cancels.lock().unwrap().is_empty()
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "still registered");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let session = seen.lock().unwrap()[0].session;
    assert_eq!(fx.board.run_binding(&session), None);
}

#[tokio::test]
async fn a_panicking_run_returns_its_task_to_todo_with_a_note() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Panic))).await;
    let t = seed(&fx, writer()).await;
    fx.board.start(&t).await.unwrap();
    let deadline = tokio::time::Instant::now() + WAIT;
    let task = loop {
        let task = fx.board.task(&t).await.unwrap();
        if task.state != TaskState::Running {
            break task;
        }
        assert!(tokio::time::Instant::now() < deadline, "still Running");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(task.state, TaskState::Todo);
    assert!(
        format!("{:?}", task.thread).contains("the run crashed"),
        "{:?}",
        task.thread
    );
}

// ---- 7. restart sweep ---------------------------------------------------

#[tokio::test]
async fn the_restart_sweep_returns_running_tasks_to_todo() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await;
    let t = seed(&fx, writer()).await;
    let idle = seed(&fx, writer()).await;
    // A task left Running by a daemon that died, with its mission record.
    let mut task = fx.board.task(&t).await.unwrap();
    model::start(
        &mut task,
        RunRef {
            mission_id: "b-dead0001".into(),
            kind: RunKind::Role,
        },
        now_ms(),
    )
    .unwrap();
    store::put_task(&fx.board.inner.deps.store, &task)
        .await
        .unwrap();
    let mut record =
        mission::MissionRecord::new("b-dead0001".into(), "writer".into(), "Draft".into());
    mission::transition_to_running(&mut record).unwrap();
    mission::create_mission(&fx.missions, &record)
        .await
        .unwrap();
    let before = op_names(&fx.audit).len();

    assert_eq!(fx.board.reconcile_at_startup().await.unwrap(), 1);
    let task = fx.board.task(&t).await.unwrap();
    assert_eq!(task.state, TaskState::Todo);
    assert_eq!(last_run(&task).1, RunOutcome::Interrupted);
    assert_eq!(
        mission_state(&fx, "b-dead0001").await,
        mission::MissionState::Cancelled
    );
    assert_eq!(fx.board.task(&idle).await.unwrap().state, TaskState::Todo);
    assert_eq!(op_names(&fx.audit)[before..], ["interrupted".to_string()]);
    assert_eq!(fx.board.reconcile_at_startup().await.unwrap(), 0);
}

// ---- 8. audit for the remaining operator operations ---------------------

#[tokio::test]
async fn each_operator_operation_appends_one_board_changed() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await;
    let t = seed(&fx, None).await;
    fx.board.comment(&t, "note").await.unwrap();
    fx.board.assign(&t, writer()).await.unwrap();
    // Refused operations append nothing.
    assert!(fx.board.approve(&t).await.is_err());
    assert!(fx.board.send_back(&t, "why").await.is_err());
    assert!(fx.board.comment(&t, " ").await.is_err());
    fx.board.cancel(&t).await.unwrap();
    assert!(fx.board.cancel(&t).await.is_err());
    assert!(fx.board.start(&t).await.is_err());
    assert_eq!(
        op_names(&fx.audit),
        [
            "created",
            "created",
            "created",
            "commented",
            "assigned",
            "cancelled"
        ]
        .map(String::from)
    );
    // No titles or comment text on the chain.
    let json = serde_json::to_string(&fx.audit.entries().unwrap()).unwrap();
    for word in ["Grow sales", "Q4 report", "Draft", "note"] {
        assert!(!json.contains(word), "{word} leaked into the chain");
    }
    assert_chain_verifies(&fx).await;
}

#[tokio::test]
async fn start_needs_a_known_role_and_an_owner() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await;
    let t = seed(&fx, None).await;
    assert_eq!(
        fx.board.start(&t).await,
        Err(BoardError::NotAllowed(
            "assign an owner before starting the task"
        ))
    );
    fx.board
        .assign(
            &t,
            Some(Owner::Role {
                name: "ghost".into(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        fx.board.start(&t).await,
        Err(BoardError::NotAllowed("no such role in the config"))
    );
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
    assert_eq!(
        fx.board.start("t-nope").await,
        Err(BoardError::NotFound("task"))
    );
}

// ---- 9. review notice ---------------------------------------------------

#[tokio::test]
async fn a_successful_run_sends_the_review_notice() {
    use crate::team_mission_driver::tests::RecordingNotifyBackend;
    let backend = RecordingNotifyBackend::new();
    let mut dispatcher = NotifyDispatcher::new();
    dispatcher.register("ops", backend.clone());
    let fx = fixture_with(Setup {
        agent: Arc::new(ScriptedAgent::new(Reply::Done("done".into()))),
        team: None,
        notify: Some(Arc::new(dispatcher)),
    })
    .await;
    let t = seed(&fx, writer()).await;
    fx.board.start(&t).await.unwrap();
    wait_not_running(&fx, &t).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while backend.calls.lock().unwrap().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no notice");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        backend.calls.lock().unwrap().clone(),
        [(
            "Task 'Draft' is ready for review".to_string(),
            Some(format!("board: {t}"))
        )]
    );
}

#[tokio::test]
async fn a_failed_run_sends_no_notice() {
    use crate::team_mission_driver::tests::RecordingNotifyBackend;
    let backend = RecordingNotifyBackend::new();
    let mut dispatcher = NotifyDispatcher::new();
    dispatcher.register("ops", backend.clone());
    let fx = fixture_with(Setup {
        agent: Arc::new(ScriptedAgent::new(Reply::Fail("no".into()))),
        team: None,
        notify: Some(Arc::new(dispatcher)),
    })
    .await;
    let t = seed(&fx, writer()).await;
    fx.board.start(&t).await.unwrap();
    wait_not_running(&fx, &t).await;
    assert!(backend.calls.lock().unwrap().is_empty());
}

// ---- 10. team owner with no team ----------------------------------------

#[tokio::test]
async fn a_team_task_needs_a_team() {
    let fx = fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await;
    let t = seed(&fx, Some(Owner::Team)).await;
    assert_eq!(
        fx.board.start(&t).await,
        Err(BoardError::NotAllowed("no team is set up"))
    );
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
}

// ---- A21 agents -----------------------------------------------------------

fn new_agent(name: &str, works_as: WorksAs) -> NewAgent {
    NewAgent {
        name: Some(name.into()),
        works_as: Some(works_as),
        ..NewAgent::default()
    }
}

fn writer_agent(name: &str) -> NewAgent {
    new_agent(
        name,
        WorksAs::Role {
            name: "writer".into(),
        },
    )
}

async fn plain_fx() -> Fx {
    fixture(Arc::new(ScriptedAgent::new(Reply::Done("done".into())))).await
}

#[tokio::test]
async fn agent_operations_each_write_one_audit_op() {
    let fx = plain_fx().await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    assert!(id.starts_with("a-") && id.len() == 10, "{id}");
    assert_eq!(fx.board.agents().await.unwrap().len(), 1);
    assert_eq!(fx.board.agent_by_name("ann").await.unwrap().id, id);
    fx.board
        .edit_agent(
            "ann",
            NewAgent {
                name: Some("anne".into()),
                title: Some("Writer".into()),
                wake_on_assign: Some(true),
                ..NewAgent::default()
            },
        )
        .await
        .unwrap();
    let a = fx.board.agent_by_name("anne").await.unwrap();
    assert_eq!((a.title.as_str(), a.wake_on_assign), ("Writer", true));
    assert_eq!(
        fx.board.agent_by_name("ann").await,
        Err(BoardError::NotFound("agent"))
    );
    fx.board.set_agent_paused("anne", true).await.unwrap();
    assert!(fx.board.agent_by_name("anne").await.unwrap().paused);
    fx.board.set_agent_paused("anne", false).await.unwrap();
    assert!(!fx.board.agent_by_name("anne").await.unwrap().paused);
    assert_eq!(fx.board.snapshot().await.unwrap().agents.len(), 1);
    fx.board.remove_agent("anne").await.unwrap();
    assert!(fx.board.agents().await.unwrap().is_empty());
    let names = op_names(&fx.audit);
    assert_eq!(
        names,
        [
            "agent_created",
            "agent_edited",
            "agent_paused",
            "agent_resumed",
            "agent_removed"
        ]
    );
    assert_chain_verifies(&fx).await;
}

#[tokio::test]
async fn agent_validation_refuses_bad_input() {
    let fx = plain_fx().await;
    fx.board.create_agent(writer_agent("ann")).await.unwrap();
    assert!(matches!(
        fx.board.create_agent(writer_agent("ann")).await,
        Err(BoardError::NotAllowed(_))
    ));
    assert_eq!(
        fx.board
            .create_agent(new_agent(
                "bob",
                WorksAs::Role {
                    name: "ghost".into()
                }
            ))
            .await,
        Err(BoardError::NotAllowed("no such role in the config"))
    );
    assert_eq!(
        fx.board.create_agent(new_agent("bob", WorksAs::Team)).await,
        Err(BoardError::NotAllowed("no team is set up"))
    );
    let mut bad = writer_agent("bob");
    bad.heartbeat = Some("not cron".into());
    assert!(matches!(
        fx.board.create_agent(bad).await,
        Err(BoardError::NotAllowed(_))
    ));
    // A loop: ann -> bob -> ann.
    fx.board.create_agent(writer_agent("bob")).await.unwrap();
    let ann = fx.board.agent_by_name("ann").await.unwrap().id;
    let bob = fx.board.agent_by_name("bob").await.unwrap().id;
    let reports = |id: &str| NewAgent {
        reports_to: Some(id.into()),
        ..NewAgent::default()
    };
    fx.board.edit_agent("bob", reports(&ann)).await.unwrap();
    assert!(matches!(
        fx.board.edit_agent("ann", reports(&bob)).await,
        Err(BoardError::NotAllowed(_))
    ));
    // Renaming onto another agent's name.
    assert!(matches!(
        fx.board
            .edit_agent(
                "bob",
                NewAgent {
                    name: Some("ann".into()),
                    ..NewAgent::default()
                }
            )
            .await,
        Err(BoardError::NotAllowed(_))
    ));
    // Nothing above wrote an audit record beyond the two creations + edit.
    assert_eq!(
        op_names(&fx.audit),
        ["agent_created", "agent_created", "agent_edited"]
    );
}

#[tokio::test]
async fn a_clear_flag_wins_over_a_value_sent_with_it() {
    let fx = plain_fx().await;
    let ann = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let mut b = writer_agent("bob");
    b.heartbeat = Some("0 0 9 * * *".into());
    b.reports_to = Some(ann);
    fx.board.create_agent(b).await.unwrap();
    let bob = fx.board.agent_by_name("bob").await.unwrap();
    assert!(bob.heartbeat.is_some() && bob.reports_to.is_some());
    fx.board
        .edit_agent(
            "bob",
            NewAgent {
                heartbeat: Some("0 0 10 * * *".into()),
                clear_heartbeat: true,
                reports_to: Some(bob.id.clone()),
                clear_reports_to: true,
                ..NewAgent::default()
            },
        )
        .await
        .unwrap();
    let bob = fx.board.agent_by_name("bob").await.unwrap();
    assert_eq!((bob.heartbeat, bob.reports_to), (None, None));
}

#[tokio::test]
async fn removing_an_agent_with_open_tasks_is_refused() {
    let fx = plain_fx().await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let t = seed(&fx, Some(Owner::Agent { id })).await;
    assert_eq!(
        fx.board.remove_agent("ann").await,
        Err(BoardError::NotAllowed(
            "reassign the agent's open tasks first"
        ))
    );
    fx.board.assign(&t, None).await.unwrap();
    fx.board.remove_agent("ann").await.unwrap();
}

#[tokio::test]
async fn assigning_to_an_unknown_agent_is_not_found() {
    let fx = plain_fx().await;
    let t = seed(&fx, None).await;
    assert_eq!(
        fx.board
            .assign(
                &t,
                Some(Owner::Agent {
                    id: "a-nope".into()
                })
            )
            .await,
        Err(BoardError::NotFound("agent"))
    );
    assert_eq!(fx.board.task(&t).await.unwrap().owner, None);
}

#[tokio::test]
async fn an_agents_role_task_runs_as_its_role_and_keeps_its_owner() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let owner = Owner::Agent { id };
    let t = seed(&fx, Some(owner.clone())).await;
    let mid = fx.board.start(&t).await.unwrap();
    let task = wait_not_running(&fx, &t).await;
    assert_eq!(task.state, TaskState::Review);
    assert_eq!(task.owner, Some(owner));
    assert_eq!(last_run(&task).0, mid);
    let record = mission::get_mission(&fx.missions, &mid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.role_name, "writer");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let mut ceiling: Vec<String> = seen[0]
        .ceiling
        .as_ref()
        .expect("a ceiling")
        .iter()
        .map(|s| s.to_string())
        .collect();
    ceiling.sort();
    assert_eq!(ceiling, ["board.write", "fs.read", "memory.read"]);
}

#[tokio::test]
async fn an_agent_whose_works_as_vanished_cant_start() {
    let fx = plain_fx().await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let t = seed(&fx, Some(Owner::Agent { id: id.clone() })).await;
    // The agent is changed behind the service's back to a missing role.
    let mut a = store::get_agent(&fx.board.deps().store, &id)
        .await
        .unwrap()
        .unwrap();
    a.works_as = WorksAs::Role {
        name: "ghost".into(),
    };
    store::put_agent(&fx.board.deps().store, &a).await.unwrap();
    assert_eq!(
        fx.board.start(&t).await,
        Err(BoardError::NotAllowed("no such role in the config"))
    );
    assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
}

#[tokio::test]
async fn the_assign_hook_fires_only_for_wake_on_assign_agents() {
    let fx = plain_fx().await;
    let calls = Arc::new(StdMutex::new(Vec::<String>::new()));
    let c = Arc::clone(&calls);
    fx.board
        .set_assign_hook(Arc::new(move |id| c.lock().unwrap().push(id.to_string())));
    let quiet = fx.board.create_agent(writer_agent("quiet")).await.unwrap();
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let eager = fx.board.create_agent(w).await.unwrap();
    let t = seed(&fx, None).await;
    fx.board
        .assign(&t, Some(Owner::Agent { id: quiet }))
        .await
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    fx.board
        .assign(&t, Some(Owner::Agent { id: eager.clone() }))
        .await
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), [eager]);
}

// ---- model: finish never moves a task that isn't Running -----------------

#[test]
fn finish_on_a_settled_task_is_bad_state_and_changes_nothing() {
    for state in [TaskState::Cancelled, TaskState::Done, TaskState::Review] {
        let original = Task {
            id: "t-1".into(),
            project_id: "p-1".into(),
            parent_task: None,
            title: "Draft".into(),
            description: String::new(),
            owner: writer(),
            review_required: true,
            state,
            thread: vec![],
            active_run: None,
            created_at: 1,
            updated_at: 1,
        };
        let mut t = original.clone();
        assert_eq!(
            model::finish(&mut t, RunOutcome::Succeeded, "x".into(), 5, None, 9),
            Err(BoardError::BadState {
                from: state,
                op: "finish"
            })
        );
        assert_eq!(t, original);
    }
}

// ---- team runs ----------------------------------------------------------

mod team {
    use super::*;
    use crate::team_mission_driver::SharedMissionState;
    use crate::team_mission_driver::tests::{deps, team_domain};
    use aivyx_core::GatePolicy;
    use aivyx_llm::{
        LlmError, LlmProvider, LlmRequest, LlmStepEnd, LlmStream, LlmStreamEvent, LlmUsage,
    };

    fn service(
        d: crate::team_mission_driver::TeamRunDeps,
        domain: DomainHandle,
    ) -> TeamMissionService {
        TeamMissionService::new(
            SharedMissionState::new(domain),
            d,
            aivyx_team::default_nonagon(),
            GatePolicy::Interactive,
        )
    }

    async fn wait_phase(svc: &TeamMissionService, id: &str, want: TeamMissionPhase) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let phase = svc.snapshot(id).map(|r| r.phase);
            if phase == Some(want) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "mission {id} is {phase:?}, not {want:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_team_run_finishes_with_the_last_steps_output() {
        let p = provider(ONE_STEP, false);
        let planner_prompt = Arc::clone(&p.planner_prompt);
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let t = seed(&fx, Some(Owner::Team)).await;
        let mid = fx.board.start(&t).await.unwrap();
        let record = svc.snapshot(&mid).expect("registered");
        assert_eq!(record.triggered_by, Some(format!("board:{t}")));
        // Planned unattended: the planner was told to plan no gates.
        let prompt = planner_prompt.lock().unwrap().clone().expect("planned");
        assert!(prompt.contains("runs UNATTENDED"), "{prompt}");
        assert!(!prompt.contains("Use a \"human\" gate"));
        assert!(record.goal.contains("Draft") && record.goal.contains("Q4 report"));

        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Review);
        let (run_mid, outcome, answer, _) = last_run(&task);
        assert_eq!(run_mid, mid);
        assert_eq!(outcome, RunOutcome::Succeeded);
        let record = svc.snapshot(&mid).unwrap();
        assert_eq!(record.phase, TeamMissionPhase::Done);
        let last = record.plan.steps.last().unwrap().id.clone();
        assert_eq!(answer, record.outputs[&last]);
        assert_eq!(answer, "step output 1", "the scripted step output");
        assert_eq!(
            op_names(&fx.audit)[3..],
            ["started".to_string(), "finished".to_string()]
        );
        assert!(fx.board.inner.cancels.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_agents_team_task_runs_as_the_team_and_keeps_its_owner() {
        let p = provider(ONE_STEP, false);
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let id = fx
            .board
            .create_agent(new_agent("crew", WorksAs::Team))
            .await
            .unwrap();
        let owner = Owner::Agent { id };
        let t = seed(&fx, Some(owner.clone())).await;
        let mid = fx.board.start(&t).await.unwrap();
        assert_eq!(
            svc.snapshot(&mid).unwrap().triggered_by,
            Some(format!("board:{t}"))
        );
        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Review);
        assert_eq!(task.owner, Some(owner));
    }

    /// Call 0 returns `plan`; call `n` > 0 answers `step output <n>`, and
    /// with `hold` call 1 (the first step) waits until released.
    struct ScriptedProvider {
        plan: &'static str,
        hold: bool,
        calls: std::sync::atomic::AtomicUsize,
        started: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
        /// The planner call's system prompt.
        planner_prompt: Arc<StdMutex<Option<String>>>,
        /// Every call after the plan fails.
        fail_steps: bool,
    }

    fn provider(plan: &'static str, hold: bool) -> ScriptedProvider {
        ScriptedProvider {
            plan,
            hold,
            calls: std::sync::atomic::AtomicUsize::new(0),
            started: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Notify::new()),
            planner_prompt: Arc::new(StdMutex::new(None)),
            fail_steps: false,
        }
    }

    const ONE_STEP: &str =
        r#"{"goal":"g","steps":[{"id":"a","specialist":"writer","prompt":"draft"}]}"#;

    const TWO_STEPS: &str = r#"{"goal":"g","steps":[{"id":"a","specialist":"writer","prompt":"draft"},{"id":"b","specialist":"writer","prompt":"polish","deps":["a"]}]}"#;

    #[async_trait]
    impl LlmProvider for ScriptedProvider {
        async fn chat_stream(
            &self,
            req: LlmRequest<'_>,
            _cancel: &CancellationToken,
        ) -> Result<Box<dyn LlmStream>, LlmError> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                *self.planner_prompt.lock().unwrap() = req.system.map(str::to_string);
                return Ok(Box::new(OneShot(Some(self.plan.to_string()))));
            }
            if self.fail_steps {
                return Err(LlmError::Transport("scripted step failure".into()));
            }
            if n == 1 && self.hold {
                self.started.notify_one();
                self.release.notified().await;
            }
            let text = format!("step output {n}");
            Ok(Box::new(OneShot(Some(text))))
        }
    }

    struct OneShot(Option<String>);

    #[async_trait]
    impl LlmStream for OneShot {
        async fn next_event(&mut self) -> Result<Option<LlmStreamEvent>, LlmError> {
            Ok(None)
        }
        async fn finish(mut self: Box<Self>) -> Result<LlmStepEnd, LlmError> {
            Ok(LlmStepEnd::FinalMessage {
                text: self.0.take().unwrap_or_default(),
                usage: LlmUsage::default(),
            })
        }
    }

    #[tokio::test]
    async fn cancelling_a_team_task_aborts_its_mission() {
        let p = provider(TWO_STEPS, true);
        let (started, release) = (Arc::clone(&p.started), Arc::clone(&p.release));
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let t = seed(&fx, Some(Owner::Team)).await;
        let mid = fx.board.start(&t).await.unwrap();
        tokio::time::timeout(WAIT, started.notified())
            .await
            .expect("step a started");
        wait_phase(&svc, &mid, TeamMissionPhase::Executing).await;

        fx.board.cancel(&t).await.unwrap();
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Cancelled);
        assert!(fx.board.inner.cancels.lock().unwrap().is_empty());
        // The poller wakes on the fired token and requests the abort (a
        // synchronous call) once this single-threaded test yields; then let
        // `a` end.
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        release.notify_one();

        wait_phase(&svc, &mid, TeamMissionPhase::Halted).await;
        let record = svc.snapshot(&mid).unwrap();
        assert!(
            !record.outputs.contains_key("b"),
            "step b never ran: {:?}",
            record.outputs
        );
        let task = fx.board.task(&t).await.unwrap();
        assert_eq!(task.state, TaskState::Cancelled);
        assert_eq!(
            op_names(&fx.audit)[3..],
            ["started".to_string(), "cancelled".to_string()]
        );
    }

    /// Not only board runs: any team mission whose drive fails halts with
    /// the error, so it can't sit in Executing with nothing driving it.
    #[tokio::test]
    async fn any_team_mission_whose_drive_fails_halts() {
        let mut p = provider(ONE_STEP, false);
        p.fail_steps = true;
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let mid = svc.start_from_goal("write the note", None).await.unwrap();
        wait_phase(&svc, &mid, TeamMissionPhase::Halted).await;
        let record = svc.snapshot(&mid).unwrap();
        assert!(record.halt_reason.is_some_and(|r| !r.is_empty()));
    }

    /// A specialist that can't finish its turn stops the drive with an
    /// error. The mission must not stay Executing (nothing would ever end
    /// it), and the task must leave Running with the reason.
    #[tokio::test]
    async fn a_team_run_whose_drive_fails_goes_back_to_todo() {
        let mut p = provider(ONE_STEP, false);
        p.fail_steps = true;
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let t = seed(&fx, Some(Owner::Team)).await;
        let mid = fx.board.start(&t).await.unwrap();
        wait_phase(&svc, &mid, TeamMissionPhase::Halted).await;
        let record = svc.snapshot(&mid).unwrap();
        let reason = record.halt_reason.clone().unwrap_or_default();
        assert!(reason.contains("writer"), "{reason}");

        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Todo);
        let (run_mid, outcome, _, _) = last_run(&task);
        assert_eq!(run_mid, mid);
        match outcome {
            RunOutcome::Failed { reason: r } => assert_eq!(r, reason),
            other => panic!("{other:?}"),
        }
        assert!(fx.board.inner.cancels.lock().unwrap().is_empty());
    }

    /// A planner that ignores the instruction and plans a human gate anyway.
    const GATED: &str = r#"{"goal":"g","steps":[{"id":"a","specialist":"writer","prompt":"draft"},{"id":"ok","reviewer":"reviewer","criteria":"fine?","mode":"human","deps":["a"]},{"id":"b","specialist":"writer","prompt":"send","deps":["ok"]}]}"#;

    #[tokio::test]
    async fn cancelling_a_team_task_at_a_gate_rejects_the_gate() {
        let mut d = deps("unused");
        d.provider = Arc::new(provider(GATED, false));
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let t = seed(&fx, Some(Owner::Team)).await;
        let mid = fx.board.start(&t).await.unwrap();
        wait_phase(&svc, &mid, TeamMissionPhase::AwaitingApproval).await;
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Running);

        fx.board.cancel(&t).await.unwrap();
        let deadline = tokio::time::Instant::now() + WAIT;
        let phase = loop {
            let phase = svc.snapshot(&mid).unwrap().phase;
            if phase.is_terminal() {
                break phase;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "mission still {phase:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert!(
            matches!(phase, TeamMissionPhase::Rejected | TeamMissionPhase::Halted),
            "{phase:?}"
        );
        assert!(!svc.snapshot(&mid).unwrap().outputs.contains_key("b"));
        let task = fx.board.task(&t).await.unwrap();
        assert_eq!(task.state, TaskState::Cancelled);
        assert_eq!(
            op_names(&fx.audit)[3..],
            ["started".to_string(), "cancelled".to_string()]
        );
    }

    /// A board team run's mission parked in `phase`, with no drive, and its
    /// task Running: what a daemon that stopped leaves behind.
    async fn parked(
        fx: &Fx,
        svc: &TeamMissionService,
        phase: TeamMissionPhase,
    ) -> (String, String) {
        let t = seed(fx, Some(Owner::Team)).await;
        let mid = format!("m-{}", new_id('x'));
        let plan = aivyx_team::MissionPlan::new(
            "g",
            vec![aivyx_team::Step::delegate("a", "writer", "draft")],
        );
        let mut record = TeamMissionRecord::new(mid.clone(), "g", plan);
        record.phase = phase;
        if phase == TeamMissionPhase::AwaitingApproval {
            record.pending_gate = Some("ok".into());
        }
        svc.state().put(record).await.unwrap();
        let mut task = fx.board.task(&t).await.unwrap();
        model::start(
            &mut task,
            RunRef {
                mission_id: mid.clone(),
                kind: RunKind::Team,
            },
            now_ms(),
        )
        .unwrap();
        store::put_task(&fx.board.inner.deps.store, &task)
            .await
            .unwrap();
        (t, mid)
    }

    /// The team service's own restart sweep halts only an Executing
    /// mission; the board's ends a Paused or AwaitingApproval one whose task
    /// it moves back to Todo, and drops the gate.
    #[tokio::test]
    async fn the_restart_sweep_ends_a_parked_team_mission() {
        for phase in [TeamMissionPhase::Paused, TeamMissionPhase::AwaitingApproval] {
            let svc = service(deps("unused"), team_domain().await);
            let fx = fixture_with(Setup {
                agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
                team: Some(svc.clone()),
                notify: None,
            })
            .await;
            let (t, mid) = parked(&fx, &svc, phase).await;
            svc.state().reload().await.unwrap();
            assert_eq!(svc.snapshot(&mid).unwrap().phase, phase, "reload leaves it");

            assert_eq!(fx.board.reconcile_at_startup().await.unwrap(), 1);
            let task = fx.board.task(&t).await.unwrap();
            assert_eq!(task.state, TaskState::Todo);
            assert_eq!(last_run(&task).1, RunOutcome::Interrupted);
            let record = svc.snapshot(&mid).unwrap();
            assert_eq!(record.phase, TeamMissionPhase::Halted, "{phase:?}");
            assert_eq!(record.pending_gate, None);
            assert_eq!(
                record.halt_reason.as_deref(),
                Some("its board task was interrupted by a daemon restart")
            );
        }
    }

    #[tokio::test]
    async fn cancelling_a_task_whose_team_mission_is_paused_halts_it() {
        let p = provider(TWO_STEPS, true);
        let (started, release) = (Arc::clone(&p.started), Arc::clone(&p.release));
        let mut d = deps("unused");
        d.provider = Arc::new(p);
        let svc = service(d, team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let t = seed(&fx, Some(Owner::Team)).await;
        let mid = fx.board.start(&t).await.unwrap();
        tokio::time::timeout(WAIT, started.notified())
            .await
            .expect("step a started");
        wait_phase(&svc, &mid, TeamMissionPhase::Executing).await;
        svc.pause(&mid).unwrap();
        release.notify_one();
        wait_phase(&svc, &mid, TeamMissionPhase::Paused).await;
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Running);

        fx.board.cancel(&t).await.unwrap();
        wait_phase(&svc, &mid, TeamMissionPhase::Halted).await;
        let record = svc.snapshot(&mid).unwrap();
        assert_eq!(
            record.halt_reason.as_deref(),
            Some("its board task was cancelled")
        );
        assert!(!record.outputs.contains_key("b"), "step b never ran");
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Cancelled);
    }

    /// A cancel just after a start can find the mission Executing before its
    /// drive has armed the abort flag; the abort is retried, not dropped.
    #[tokio::test]
    async fn an_abort_before_the_drive_arms_its_flag_is_retried() {
        let svc = service(deps("unused"), team_domain().await);
        let fx = fixture_with(Setup {
            agent: Arc::new(ScriptedAgent::new(Reply::Done("unused".into()))),
            team: Some(svc.clone()),
            notify: None,
        })
        .await;
        let (_, mid) = parked(&fx, &svc, TeamMissionPhase::Executing).await;
        assert!(svc.abort(&mid).is_err(), "no flag armed yet");

        let aborting = {
            let (board, svc, mid) = (fx.board.clone(), svc.clone(), mid.clone());
            tokio::spawn(async move { board.abort_team(&svc, &mid).await })
        };
        // A few polls (20 ms apart) go by with nothing to abort.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!aborting.is_finished(), "gave up before the drive armed");

        let flag = svc.state().arm_abort(&mid);
        tokio::time::timeout(WAIT, aborting)
            .await
            .expect("the retry found the flag")
            .unwrap();
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    }
}

// ---- A21 the heartbeat ----------------------------------------------------

use crate::board::heartbeat::{BoardHeartbeat, Durations, MAX_PER_WAKE};

fn fast() -> Durations {
    Durations {
        tick: Duration::from_millis(20),
        assign_delay: Duration::from_millis(100),
        poll: Duration::from_millis(10),
        run_ceiling: WAIT,
    }
}

/// `n` tasks owned by agent `id`, titled `T0`, `T1`, … oldest first.
async fn seed_agent_tasks(fx: &Fx, id: &str, n: usize) -> Vec<String> {
    let g = fx.board.create_goal("Grow sales", "").await.unwrap();
    let p = fx.board.create_project(&g, "Q4 report", "").await.unwrap();
    let mut ids = Vec::new();
    for i in 0..n {
        ids.push(
            fx.board
                .create_task(NewTask {
                    project_id: p.clone(),
                    parent_task: None,
                    title: format!("T{i}"),
                    description: String::new(),
                    owner: Some(Owner::Agent { id: id.into() }),
                    review_required: true,
                })
                .await
                .unwrap(),
        );
        // Distinct `created_at`s, so "oldest first" is the creation order.
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    ids
}

/// The titles the scripted agent saw, in order.
fn titles_seen(seen: &StdMutex<Vec<Seen>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|s| {
            (0..10)
                .map(|i| format!("T{i}"))
                .find(|t| s.text.contains(t.as_str()))
                .expect("a task title in the brief")
        })
        .collect()
}

fn comments(t: &Task) -> Vec<String> {
    t.thread
        .iter()
        .filter_map(|e| match (&e.author, &e.entry) {
            (Author::Operator, EntryKind::Comment { text }) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_wake_runs_todo_tasks_oldest_first_one_at_a_time() {
    let mut a = ScriptedAgent::new(Reply::Done("done".into()));
    a.hold = true;
    let agent = Arc::new(a);
    let (seen, started, release) = (
        Arc::clone(&agent.seen),
        Arc::clone(&agent.started),
        Arc::clone(&agent.release),
    );
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 3).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let wake = {
        let (hb, id) = (hb.clone(), id.clone());
        tokio::spawn(async move { hb.wake_now(&id).await })
    };
    for i in 0..3 {
        tokio::time::timeout(WAIT, started.notified()).await.unwrap();
        // Only task i runs; the later ones haven't started.
        let states: Vec<_> = task_states(&fx, &ts).await;
        let mut want = vec![TaskState::Review; i];
        want.push(TaskState::Running);
        want.extend(vec![TaskState::Todo; 2 - i]);
        assert_eq!(states, want, "while task {i} runs");
        // A second wake while one is in progress is a no-op.
        assert_eq!(hb.wake_now(&id).await, Ok(0));
        release.notify_one();
        wait_not_running(&fx, &ts[i]).await;
    }
    assert_eq!(wake.await.unwrap(), Ok(3));
    assert_eq!(titles_seen(&seen), ["T0", "T1", "T2"]);
    let a = fx.board.agent_by_name("ann").await.unwrap();
    assert!(a.last_wake.is_some());
    // `woke` once, then `started`/`agent` and `finished` per task, in turn.
    let tail: Vec<_> = ops(&fx.audit)
        .into_iter()
        .skip_while(|(op, _)| op != "woke")
        .collect();
    let pair = |op: &str, actor: &str| (op.to_string(), actor.to_string());
    let mut want = vec![pair("woke", "operator")];
    for _ in 0..3 {
        want.push(pair("started", "agent"));
        want.push(pair("finished", "agent"));
    }
    assert_eq!(tail, want);
    // The thread says the agent started each task, not the operator.
    for t in &ts {
        let task = fx.board.task(t).await.unwrap();
        let start = task
            .thread
            .iter()
            .find(|e| {
                matches!(
                    e.entry,
                    EntryKind::StateChange {
                        to: TaskState::Running,
                        ..
                    }
                )
            })
            .expect("a todo → running entry");
        assert!(
            matches!(start.author, Author::Agent { .. }),
            "{:?}",
            start.author
        );
    }
    assert_chain_verifies(&fx).await;
}

async fn task_states(fx: &Fx, ids: &[String]) -> Vec<TaskState> {
    let mut out = Vec::new();
    for id in ids {
        out.push(fx.board.task(id).await.unwrap().state);
    }
    out
}

#[tokio::test]
async fn a_wake_starts_at_most_five_tasks() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 7).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    assert_eq!(hb.wake_now(&id).await, Ok(MAX_PER_WAKE));
    for t in &ts[..5] {
        assert_eq!(wait_not_running(&fx, t).await.state, TaskState::Review);
    }
    assert_eq!(
        task_states(&fx, &ts[5..]).await,
        [TaskState::Todo, TaskState::Todo]
    );
    assert_eq!(titles_seen(&seen), ["T0", "T1", "T2", "T3", "T4"]);
}

#[tokio::test]
async fn a_failed_task_goes_back_to_todo_and_isnt_retried_in_the_wake() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Fail("boom".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 2).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    assert_eq!(hb.wake_now(&id).await, Ok(2));
    for t in &ts {
        assert_eq!(wait_not_running(&fx, t).await.state, TaskState::Todo);
    }
    // Each ran once: the wake moved on and didn't come back.
    assert_eq!(titles_seen(&seen), ["T0", "T1"]);
    // The next wake tries them again.
    assert_eq!(hb.wake_now(&id).await, Ok(2));
    for t in &ts {
        wait_not_running(&fx, t).await;
    }
    assert_eq!(titles_seen(&seen), ["T0", "T1", "T0", "T1"]);
}

#[tokio::test]
async fn a_refused_start_comments_once_and_the_wake_moves_on() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 2).await;
    // The agent's role is gone from the config (changed behind the
    // service's back, as a config edit and restart would).
    let mut a = store::get_agent(&fx.board.deps().store, &id)
        .await
        .unwrap()
        .unwrap();
    a.works_as = WorksAs::Role {
        name: "ghost".into(),
    };
    store::put_agent(&fx.board.deps().store, &a).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    assert_eq!(hb.wake_now(&id).await, Ok(0));
    for t in &ts {
        let t = fx.board.task(t).await.unwrap();
        assert_eq!(t.state, TaskState::Todo);
        assert_eq!(
            comments(&t),
            ["the agent couldn't start this task: no such role in the config"]
        );
    }
    // A second wake with the same refusal doesn't repeat the comment.
    assert_eq!(hb.wake_now(&id).await, Ok(0));
    for t in &ts {
        assert_eq!(comments(&fx.board.task(t).await.unwrap()).len(), 1);
    }
    assert!(seen.lock().unwrap().is_empty());
    assert!(!ops(&fx.audit).iter().any(|(op, _)| op == "started"));
}

#[tokio::test]
async fn an_assignment_wakes_the_agent_after_the_delay() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let fx = fixture(agent).await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let id = fx.board.create_agent(w).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let shutdown = CancellationToken::new();
    let looping = tokio::spawn(hb.clone().run(shutdown.clone()));
    let t = seed(&fx, None).await;
    fx.board
        .assign(&t, Some(Owner::Agent { id: id.clone() }))
        .await
        .unwrap();
    let due = hb.pending_wake(&id).expect("a pending wake");
    assert!(due > now_ms(), "the wake waits for the delay");
    let task = {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let task = fx.board.task(&t).await.unwrap();
            if task.state == TaskState::Review {
                break task;
            }
            assert!(tokio::time::Instant::now() < deadline, "never woke");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    assert!(now_ms() >= due);
    assert_eq!(task.owner, Some(Owner::Agent { id: id.clone() }));
    assert_eq!(hb.pending_wake(&id), None);
    shutdown.cancel();
    tokio::time::timeout(WAIT, looping).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_paused_agent_never_wakes() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let seen = Arc::clone(&agent.seen);
    let fx = fixture(agent).await;
    let mut w = writer_agent("ann");
    w.wake_on_assign = Some(true);
    w.heartbeat = Some("* * * * * *".into());
    let id = fx.board.create_agent(w).await.unwrap();
    fx.board.set_agent_paused("ann", true).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let shutdown = CancellationToken::new();
    let looping = tokio::spawn(hb.clone().run(shutdown.clone()));
    let ts = seed_agent_tasks(&fx, &id, 1).await;
    hb.wake_after(&id, Duration::ZERO);
    assert_eq!(hb.wake_now(&id).await, Ok(0));
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    shutdown.cancel();
    looping.await.unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(fx.board.task(&ts[0]).await.unwrap().state, TaskState::Todo);
    assert!(fx.board.agent_by_name("ann").await.unwrap().last_wake.is_none());
    assert!(!ops(&fx.audit).iter().any(|(op, _)| op == "woke"));
}

#[tokio::test]
async fn a_heartbeat_wakes_the_agent_on_its_cron() {
    let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
    let fx = fixture(agent).await;
    let mut w = writer_agent("ann");
    // Every second.
    w.heartbeat = Some("* * * * * *".into());
    let id = fx.board.create_agent(w).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 1).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let shutdown = CancellationToken::new();
    let looping = tokio::spawn(hb.clone().run(shutdown.clone()));
    let deadline = tokio::time::Instant::now() + WAIT;
    while fx.board.task(&ts[0]).await.unwrap().state != TaskState::Review {
        assert!(tokio::time::Instant::now() < deadline, "never woke");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    shutdown.cancel();
    looping.await.unwrap();
    assert!(fx.board.agent_by_name("ann").await.unwrap().last_wake.is_some());
}

#[tokio::test]
async fn rewake_on_startup_wakes_only_wake_on_assign_agents_with_todo_tasks() {
    let fx = plain_fx().await;
    let mut eager = writer_agent("eager");
    eager.wake_on_assign = Some(true);
    let eager = fx.board.create_agent(eager).await.unwrap();
    let mut idle = writer_agent("idle");
    idle.wake_on_assign = Some(true);
    let idle = fx.board.create_agent(idle).await.unwrap();
    let quiet = fx.board.create_agent(writer_agent("quiet")).await.unwrap();
    seed_agent_tasks(&fx, &eager, 1).await;
    seed_agent_tasks(&fx, &quiet, 1).await;
    // `idle`'s only task is cancelled: not To do.
    let gone = seed_agent_tasks(&fx, &idle, 1).await;
    fx.board.cancel(&gone[0]).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    hb.rewake_on_startup().await;
    assert!(hb.pending_wake(&eager).is_some());
    assert_eq!(hb.pending_wake(&idle), None);
    assert_eq!(hb.pending_wake(&quiet), None);
}

#[tokio::test]
async fn a_later_assignment_pushes_the_pending_wake_back() {
    let fx = plain_fx().await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let id = fx.board.create_agent(w).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let t = seed(&fx, None).await;
    let owner = Some(Owner::Agent { id: id.clone() });
    fx.board.assign(&t, owner.clone()).await.unwrap();
    let first = hb.pending_wake(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    fx.board.assign(&t, owner).await.unwrap();
    assert!(hb.pending_wake(&id).unwrap() > first);
}

#[tokio::test]
async fn assigning_to_an_agent_without_wake_on_assign_sets_no_wake() {
    let fx = plain_fx().await;
    let id = fx.board.create_agent(writer_agent("quiet")).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let t = seed(&fx, None).await;
    fx.board
        .assign(&t, Some(Owner::Agent { id: id.clone() }))
        .await
        .unwrap();
    assert_eq!(hb.pending_wake(&id), None);
}

#[tokio::test]
async fn pausing_mid_wake_starts_nothing_more() {
    let mut a = ScriptedAgent::new(Reply::Done("done".into()));
    a.hold = true;
    let agent = Arc::new(a);
    let (seen, started, release) = (
        Arc::clone(&agent.seen),
        Arc::clone(&agent.started),
        Arc::clone(&agent.release),
    );
    let fx = fixture(agent).await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 3).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let wake = {
        let (hb, id) = (hb.clone(), id.clone());
        tokio::spawn(async move { hb.wake_now(&id).await })
    };
    tokio::time::timeout(WAIT, started.notified()).await.unwrap();
    // A pause doesn't stop the run in progress, only what comes after.
    fx.board.set_agent_paused("ann", true).await.unwrap();
    release.notify_one();
    assert_eq!(tokio::time::timeout(WAIT, wake).await.unwrap().unwrap(), Ok(1));
    assert_eq!(
        task_states(&fx, &ts).await,
        [TaskState::Review, TaskState::Todo, TaskState::Todo]
    );
    assert_eq!(titles_seen(&seen), ["T0"]);
}

#[tokio::test]
async fn a_pause_drops_the_pending_wake_and_a_resume_sets_a_fresh_one() {
    let fx = plain_fx().await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let eager = fx.board.create_agent(w).await.unwrap();
    let quiet = fx.board.create_agent(writer_agent("quiet")).await.unwrap();
    seed_agent_tasks(&fx, &eager, 1).await;
    seed_agent_tasks(&fx, &quiet, 1).await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    hb.wake_after(&eager, Duration::ZERO);
    hb.wake_after(&quiet, Duration::ZERO);
    fx.board.set_agent_paused("eager", true).await.unwrap();
    fx.board.set_agent_paused("quiet", true).await.unwrap();
    assert_eq!(hb.pending_wake(&eager), None);
    assert_eq!(hb.pending_wake(&quiet), None);
    let before = now_ms();
    fx.board.set_agent_paused("eager", false).await.unwrap();
    fx.board.set_agent_paused("quiet", false).await.unwrap();
    // A fresh wake, a full delay from the resume.
    let due = hb.pending_wake(&eager).expect("a fresh wake");
    assert!(due >= before + fast().assign_delay.as_millis() as u64);
    // Not `wake_on_assign`: a resume sets no wake.
    assert_eq!(hb.pending_wake(&quiet), None);
}

#[tokio::test]
async fn waking_a_paused_agent_over_ipc_says_it_is_paused() {
    use aivyx_ipc::protocol::{QueryPayload, QueryResponsePayload};
    let fx = plain_fx().await;
    fx.board.create_agent(writer_agent("ann")).await.unwrap();
    fx.board.set_agent_paused("ann", true).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    let q = QueryPayload::BoardWakeAgent { name: "ann".into() };
    let reply = crate::board::ipc::handle_board_query(&q, Some(&fx.board), Some(&hb))
        .await
        .unwrap();
    match reply {
        QueryResponsePayload::QueryError { code, message } => {
            assert_eq!(code, "board_not_allowed");
            assert!(message.contains("paused"), "{message}");
        }
        other => panic!("expected an error, got {other:?}"),
    }
}

#[tokio::test]
async fn a_failed_wake_is_audited() {
    let fx = plain_fx().await;
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    assert_eq!(
        hb.wake_now("a-gone").await,
        Err(BoardError::NotFound("agent"))
    );
    assert!(
        ops(&fx.audit).contains(&("wake_failed".into(), "agent".into())),
        "{:?}",
        ops(&fx.audit)
    );
}

#[tokio::test]
async fn turning_off_wake_on_assign_drops_the_pending_wake() {
    let fx = plain_fx().await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let id = fx.board.create_agent(w).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    hb.wake_after(&id, Duration::from_secs(60));
    let off = NewAgent {
        wake_on_assign: Some(false),
        ..Default::default()
    };
    fx.board.edit_agent("eager", off).await.unwrap();
    assert_eq!(hb.pending_wake(&id), None);
}

#[tokio::test]
async fn editing_other_fields_keeps_the_pending_wake() {
    let fx = plain_fx().await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let id = fx.board.create_agent(w).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    hb.wake_after(&id, Duration::from_secs(60));
    let retitle = NewAgent {
        title: Some("Writer".into()),
        ..Default::default()
    };
    fx.board.edit_agent("eager", retitle).await.unwrap();
    assert!(hb.pending_wake(&id).is_some());
}

#[tokio::test]
async fn removing_an_agent_clears_its_reports_reports_to() {
    let fx = plain_fx().await;
    let ann = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let mut b = writer_agent("bob");
    b.reports_to = Some(ann);
    fx.board.create_agent(b).await.unwrap();
    fx.board.remove_agent("ann").await.unwrap();
    assert_eq!(fx.board.agent_by_name("ann").await, Err(BoardError::NotFound("agent")));
    assert_eq!(fx.board.agent_by_name("bob").await.unwrap().reports_to, None);
}

#[tokio::test]
async fn creating_a_task_for_a_wake_on_assign_agent_sets_a_wake() {
    let fx = plain_fx().await;
    let mut w = writer_agent("eager");
    w.wake_on_assign = Some(true);
    let id = fx.board.create_agent(w).await.unwrap();
    let quiet = fx.board.create_agent(writer_agent("quiet")).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    seed_agent_tasks(&fx, &quiet, 1).await;
    assert_eq!(hb.pending_wake(&quiet), None);
    seed_agent_tasks(&fx, &id, 1).await;
    assert!(hb.pending_wake(&id).is_some());
}

#[tokio::test]
async fn creating_a_task_for_an_unknown_agent_is_refused() {
    let fx = plain_fx().await;
    let g = fx.board.create_goal("Grow sales", "").await.unwrap();
    let p = fx.board.create_project(&g, "Q4 report", "").await.unwrap();
    let r = fx
        .board
        .create_task(NewTask {
            project_id: p,
            parent_task: None,
            title: "Draft".into(),
            description: String::new(),
            owner: Some(Owner::Agent {
                id: "a-nope".into(),
            }),
            review_required: true,
        })
        .await;
    assert_eq!(r, Err(BoardError::NotFound("agent")));
    assert!(fx.board.snapshot().await.unwrap().tasks.is_empty());
}

#[tokio::test]
async fn a_start_refused_for_a_bad_state_leaves_no_comment() {
    let fx = plain_fx().await;
    let id = fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let ts = seed_agent_tasks(&fx, &id, 1).await;
    let task = fx.board.task(&ts[0]).await.unwrap();
    let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
    hb.note_refused(
        &id,
        &task,
        BoardError::BadState {
            from: TaskState::Running,
            op: "start",
        },
    )
    .await;
    assert!(comments(&fx.board.task(&ts[0]).await.unwrap()).is_empty());
    hb.note_refused(&id, &task, BoardError::NotAllowed("no such role in the config"))
        .await;
    assert_eq!(comments(&fx.board.task(&ts[0]).await.unwrap()).len(), 1);
}

// ---- A22 — coder workspaces ----

fn make_dir(fx: &Fx, name: &str) -> String {
    let p = fx._dir.path().join(name);
    std::fs::create_dir_all(&p).unwrap();
    p.to_string_lossy().into_owned()
}

#[tokio::test]
async fn workspace_operations_each_write_one_audit_op_and_no_path() {
    let fx = plain_fx().await;
    let path = make_dir(&fx, "proj");
    let id = fx.board.add_workspace("proj", &path).await.unwrap();
    assert!(id.starts_with("w-") && id.len() == 10, "{id}");
    let list = fx.board.workspaces().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(fx.board.workspace_by_name("proj").await.unwrap().id, id);
    assert_eq!(fx.board.snapshot().await.unwrap().workspaces, list);
    fx.board.remove_workspace("proj").await.unwrap();
    assert!(fx.board.workspaces().await.unwrap().is_empty());
    assert_eq!(
        fx.board.workspace_by_name("proj").await,
        Err(BoardError::NotFound("workspace"))
    );
    assert_eq!(
        ops(&fx.audit),
        [
            ("workspace_added".to_string(), "operator".to_string()),
            ("workspace_removed".to_string(), "operator".to_string())
        ]
    );
    for e in fx.audit.entries().unwrap() {
        let json = serde_json::to_string(&e.event).unwrap();
        assert!(!json.contains(&path), "{json}");
        assert!(!json.contains("proj"), "{json}");
    }
    assert_chain_verifies(&fx).await;
}

#[tokio::test]
async fn workspace_name_and_path_are_validated() {
    let fx = plain_fx().await;
    let path = make_dir(&fx, "proj");
    fx.board.add_workspace("proj", &path).await.unwrap();
    let other = make_dir(&fx, "other");
    assert_eq!(
        fx.board.add_workspace("proj", &other).await,
        Err(BoardError::NotAllowed("a workspace with that name exists"))
    );
    assert!(matches!(
        fx.board.add_workspace("bad name", &other).await,
        Err(BoardError::NotAllowed(_))
    ));
    let missing = fx._dir.path().join("nope").to_string_lossy().into_owned();
    assert_eq!(
        fx.board.add_workspace("x", &missing).await,
        Err(BoardError::NotAllowed("the workspace path doesn't exist"))
    );
    // home itself and pa's own folders
    let home = fx._dir.path().to_string_lossy().into_owned();
    assert!(fx.board.add_workspace("h", &home).await.is_err());
    let prot = make_dir(&fx, "pa-data/sub");
    assert!(fx.board.add_workspace("p", &prot).await.is_err());
    assert_eq!(fx.board.workspaces().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_workspace_in_use_cannot_be_removed() {
    let fx = plain_fx().await;
    let path = make_dir(&fx, "proj");
    let ws = fx.board.add_workspace("proj", &path).await.unwrap();
    let t = seed(
        &fx,
        Some(Owner::Coder {
            workspace: ws.clone(),
        }),
    )
    .await;
    let busy = Err(BoardError::NotAllowed("the workspace is in use"));
    // To do, then Review: both open.
    assert_eq!(fx.board.remove_workspace("proj").await, busy);
    let h = &fx.board.inner.deps.store;
    let mut task = store::get_task(h, &t).await.unwrap().unwrap();
    task.state = TaskState::Review;
    store::put_task(h, &task).await.unwrap();
    assert_eq!(fx.board.remove_workspace("proj").await, busy);
    // Done: no longer open.
    task.state = TaskState::Done;
    store::put_task(h, &task).await.unwrap();
    let a = fx
        .board
        .create_agent(new_agent(
            "cody",
            WorksAs::Coder {
                workspace: ws.clone(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(fx.board.remove_workspace("proj").await, busy);
    fx.board.remove_agent("cody").await.unwrap();
    let _ = a;
    fx.board.remove_workspace("proj").await.unwrap();
}

#[tokio::test]
async fn an_unknown_workspace_is_not_found_everywhere() {
    let fx = plain_fx().await;
    let nf = BoardError::NotFound("workspace");
    let ghost = || Owner::Coder {
        workspace: "w-nope".into(),
    };
    let t = seed(&fx, None).await;
    assert_eq!(fx.board.assign(&t, Some(ghost())).await, Err(nf.clone()));
    let g = fx.board.create_goal("g", "").await.unwrap();
    let p = fx.board.create_project(&g, "p", "").await.unwrap();
    let r = fx
        .board
        .create_task(NewTask {
            project_id: p,
            parent_task: None,
            title: "x".into(),
            description: String::new(),
            owner: Some(ghost()),
            review_required: true,
        })
        .await;
    assert_eq!(r, Err(nf.clone()));
    let coder = WorksAs::Coder {
        workspace: "w-nope".into(),
    };
    assert_eq!(
        fx.board.create_agent(new_agent("c", coder.clone())).await,
        Err(nf.clone())
    );
    fx.board.create_agent(writer_agent("ann")).await.unwrap();
    let edit = NewAgent {
        works_as: Some(coder),
        ..NewAgent::default()
    };
    assert_eq!(fx.board.edit_agent("ann", edit).await, Err(nf));
}

#[tokio::test]
async fn a_coder_agent_resolves_to_a_coder_owner() {
    let fx = plain_fx().await;
    let path = make_dir(&fx, "proj");
    let ws = fx.board.add_workspace("proj", &path).await.unwrap();
    let id = fx
        .board
        .create_agent(new_agent(
            "cody",
            WorksAs::Coder {
                workspace: ws.clone(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(
        fx.board
            .resolve_owner(&Owner::Agent { id })
            .await
            .unwrap(),
        Owner::Coder { workspace: ws }
    );
}

#[tokio::test]
async fn a_folder_already_registered_is_refused() {
    let fx = plain_fx().await;
    let path = make_dir(&fx, "proj");
    fx.board.add_workspace("proj", &path).await.unwrap();
    let same = BoardError::NotAllowed("another workspace already uses that folder");
    assert_eq!(fx.board.add_workspace("again", &path).await, Err(same.clone()));
    // Another spelling of the same folder canonicalizes to it.
    let dotted = format!("{path}/../proj/.");
    assert_eq!(fx.board.add_workspace("dots", &dotted).await, Err(same.clone()));
    #[cfg(unix)]
    {
        let link = fx._dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(
            fx.board
                .add_workspace("link", link.to_str().unwrap())
                .await,
            Err(same)
        );
    }
    assert_eq!(fx.board.workspaces().await.unwrap().len(), 1);
}

// ---- A22 — coder runs (unix: the fake coder is a shell script) ----

#[cfg(unix)]
mod coder {
    use super::*;
    use crate::board::coder_run::tests::{TRAPS_TERM, fake_coder, wait_trap_ready};

    const REPORT: &str = r#"{"outcome":"goal_achieved","notice":"Added parse() and its test.","prompt_tokens":100,"completion_tokens":20,"checkpoints":3,"changed_files":[{"path":"a.rs"},{"path":"b.rs"}]}"#;

    /// Write the fixture's fake coder (`BoardDeps.coder_bin`).
    fn write_coder(fx: &Fx, body: &str) {
        fake_coder(fx._dir.path(), "fake-coder", body);
    }

    /// A workspace `proj` and a task owned by it.
    async fn coder_task(fx: &Fx) -> (String, String) {
        let ws = fx
            .board
            .add_workspace("proj", &make_dir(fx, "proj"))
            .await
            .unwrap();
        let t = seed(
            fx,
            Some(Owner::Coder {
                workspace: ws.clone(),
            }),
        )
        .await;
        (ws, t)
    }

    async fn wait_idle(fx: &Fx, ws: &str) {
        let deadline = tokio::time::Instant::now() + WAIT;
        while fx.board.workspace_busy(ws) {
            assert!(tokio::time::Instant::now() < deadline, "workspace still busy");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn a_coder_run_reaches_review_with_the_notice() {
        use crate::team_mission_driver::tests::RecordingNotifyBackend;
        let backend = RecordingNotifyBackend::new();
        let mut dispatcher = NotifyDispatcher::new();
        dispatcher.register("ops", backend.clone());
        let agent = Arc::new(ScriptedAgent::new(Reply::Done("done".into())));
        let seen = Arc::clone(&agent.seen);
        let fx = fixture_with(Setup {
            agent,
            team: None,
            notify: Some(Arc::new(dispatcher)),
        })
        .await;
        write_coder(
            &fx,
            &format!(
                "printf '%s\\n' \"$@\" > args.txt\necho '{REPORT}' > \"$REPORT\"\nexit 0"
            ),
        );
        let (ws, t) = coder_task(&fx).await;
        fx.board.comment(&t, "keep it small").await.unwrap();
        // Coder runs don't take the turn lock: hold it throughout.
        let lock = fx.board.turn_lock();
        let _held = lock.lock().await;
        let mid = fx.board.start(&t).await.unwrap();
        assert!(mid.starts_with("b-"), "{mid}");
        assert!(fx.board.workspace_busy(&ws));
        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Review);
        let (run_mid, outcome, answer, tokens) = last_run(&task);
        assert_eq!(run_mid, mid);
        assert_eq!(outcome, RunOutcome::Succeeded);
        assert!(
            answer.starts_with(
                "2 changed files, 3 checkpoints — undo: run aivyx-coder --resume in the \
                 workspace, then /undo\n\n"
            ),
            "{answer}"
        );
        assert!(answer.ends_with("Added parse() and its test."), "{answer}");
        assert_eq!(tokens, 120);
        assert_eq!(task.active_run, None);
        // The mission record.
        let record = mission::get_mission(&fx.missions, &mid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record.role_name, "coder:proj");
        assert_eq!(record.state, mission::MissionState::Completed);
        // What coder was given: the board brief, without the board tools.
        let args = std::fs::read_to_string(fx._dir.path().join("proj/args.txt")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args[0], "--auto");
        assert!(args.contains(&"Task: Draft"), "{args:?}");
        assert!(args.contains(&"- keep it small"), "{args:?}");
        assert!(!args.iter().any(|a| a.contains("board.comment")), "{args:?}");
        assert!(args.contains(&"--headless") && args.contains(&"--report"));
        // No pa turn ran.
        assert!(seen.lock().unwrap().is_empty());
        wait_idle(&fx, &ws).await;
        let deadline = tokio::time::Instant::now() + WAIT;
        while backend.calls.lock().unwrap().is_empty() {
            assert!(tokio::time::Instant::now() < deadline, "no notice");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let tail: Vec<_> = ops(&fx.audit)
            .into_iter()
            .skip_while(|(op, _)| op != "started")
            .collect();
        assert_eq!(
            tail,
            [
                ("started".to_string(), "operator".to_string()),
                ("finished".to_string(), "agent".to_string())
            ]
        );
        assert_chain_verifies(&fx).await;
    }

    #[tokio::test]
    async fn exit_2_goes_back_to_todo_with_budget_ran_out() {
        let fx = plain_fx().await;
        write_coder(&fx, &format!("echo '{REPORT}' > \"$REPORT\"\nexit 2"));
        let (ws, t) = coder_task(&fx).await;
        let mid = fx.board.start(&t).await.unwrap();
        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Todo);
        let (_, outcome, answer, tokens) = last_run(&task);
        assert_eq!(
            outcome,
            RunOutcome::Failed {
                reason: "coder's budget ran out".into()
            }
        );
        assert!(
            answer.starts_with("2 changed files, 3 checkpoints — undo:"),
            "{answer}"
        );
        assert!(answer.ends_with("coder's budget ran out"), "{answer}");
        assert_eq!(tokens, 120);
        assert_eq!(
            mission_state(&fx, &mid).await,
            mission::MissionState::Cancelled
        );
        wait_idle(&fx, &ws).await;
    }

    #[tokio::test]
    async fn exit_130_without_a_pa_cancel_goes_back_to_todo() {
        // A daemon stop or restart reaching coder too: not terminal.
        let fx = plain_fx().await;
        write_coder(&fx, "exit 130");
        let (ws, t) = coder_task(&fx).await;
        fx.board.start(&t).await.unwrap();
        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Todo);
        assert_eq!(
            last_run(&task).1,
            RunOutcome::Failed {
                reason: "coder was stopped by a signal (130) (coder wrote no report)".into()
            }
        );
        wait_idle(&fx, &ws).await;
    }

    #[tokio::test]
    async fn a_missing_binary_goes_back_to_todo_with_the_error() {
        // The fixture's `coder_bin` is never written.
        let fx = plain_fx().await;
        let (ws, t) = coder_task(&fx).await;
        fx.board.start(&t).await.unwrap();
        let task = wait_not_running(&fx, &t).await;
        assert_eq!(task.state, TaskState::Todo);
        match last_run(&task).1 {
            RunOutcome::Failed { reason } => {
                assert!(reason.contains("couldn't start aivyx-coder"), "{reason}")
            }
            other => panic!("expected Failed, got {other:?}"),
        }
        wait_idle(&fx, &ws).await;
    }

    #[tokio::test]
    async fn a_busy_workspace_refuses_a_second_start_and_cancel_frees_it() {
        let fx = plain_fx().await;
        write_coder(&fx, TRAPS_TERM);
        let (ws, t1) = coder_task(&fx).await;
        let t2 = seed(
            &fx,
            Some(Owner::Coder {
                workspace: ws.clone(),
            }),
        )
        .await;
        let mid = fx.board.start(&t1).await.unwrap();
        assert_eq!(
            fx.board.start(&t2).await,
            Err(BoardError::NotAllowed("the workspace is busy"))
        );
        assert_eq!(fx.board.task(&t2).await.unwrap().state, TaskState::Todo);
        // Let the fake set its trap.
        let path = fx.board.workspaces().await.unwrap()[0].path.clone();
        wait_trap_ready(std::path::Path::new(&path)).await;
        fx.board.cancel(&t1).await.unwrap();
        assert_eq!(
            fx.board.task(&t1).await.unwrap().state,
            TaskState::Cancelled
        );
        wait_idle(&fx, &ws).await;
        let deadline = tokio::time::Instant::now() + WAIT;
        while !matches!(
            mission::get_mission(&fx.missions, &mid).await.unwrap().map(|r| r.state),
            Some(mission::MissionState::Cancelled)
        ) {
            assert!(tokio::time::Instant::now() < deadline, "mission not closed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // The cancelled task stays Cancelled; its run left no Run entry.
        let task = fx.board.task(&t1).await.unwrap();
        assert_eq!(task.state, TaskState::Cancelled);
        assert!(fx.board.inner.cancels.lock().unwrap().is_empty());
        // The workspace takes the next run.
        write_coder(&fx, "exit 0");
        fx.board.start(&t2).await.unwrap();
        assert_eq!(
            wait_not_running(&fx, &t2).await.state,
            TaskState::Review
        );
        wait_idle(&fx, &ws).await;
    }

    #[tokio::test]
    async fn a_workspace_with_a_coder_still_in_it_cannot_be_removed() {
        // A long grace, and a fake that keeps going after SIGTERM until the
        // test releases it: the cancelled task is terminal at once, but
        // coder is still in the workspace.
        let (dir, storage, audit) = open().await;
        let fx = fixture_timed(
            dir,
            storage,
            audit,
            Setup {
                agent: Arc::new(ScriptedAgent::new(Reply::Done("done".into()))),
                team: None,
                notify: None,
            },
            Duration::from_secs(20),
        )
        .await;
        write_coder(
            &fx,
            "trap 'touch got-term' TERM\ntouch trap-ready\ni=0\nwhile [ ! -f release ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done\nexit 130",
        );
        let (ws, t) = coder_task(&fx).await;
        fx.board.start(&t).await.unwrap();
        let path = std::path::PathBuf::from(fx.board.workspaces().await.unwrap()[0].path.clone());
        wait_trap_ready(&path).await;
        let in_use = Err(BoardError::NotAllowed("the workspace is in use"));
        // Running.
        assert_eq!(fx.board.remove_workspace("proj").await, in_use);
        fx.board.cancel(&t).await.unwrap();
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Cancelled);
        // Cancelled, but coder hasn't stopped: the busy set refuses it.
        assert!(fx.board.workspace_busy(&ws));
        assert_eq!(fx.board.remove_workspace("proj").await, in_use);
        std::fs::write(path.join("release"), "").unwrap();
        wait_idle(&fx, &ws).await;
        assert!(path.join("got-term").exists());
        fx.board.remove_workspace("proj").await.unwrap();
    }

    #[tokio::test]
    async fn start_checks_the_workspace_again() {
        let fx = plain_fx().await;
        write_coder(&fx, "exit 0");
        let (ws, t) = coder_task(&fx).await;
        // The folder swapped for a symlink to pa's own data.
        let proj = fx._dir.path().join("proj");
        std::fs::rename(&proj, fx._dir.path().join("moved")).unwrap();
        make_dir(&fx, "pa-data");
        std::os::unix::fs::symlink(fx._dir.path().join("pa-data"), &proj).unwrap();
        assert_eq!(
            fx.board.start(&t).await,
            Err(BoardError::NotAllowed(
                "a workspace can't contain or sit inside aivyx-pa's own folders"
            ))
        );
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
        assert!(!fx.board.workspace_busy(&ws));
        // The workspace record gone (an edit race).
        store::delete_workspace(&fx.board.inner.deps.store, &ws)
            .await
            .unwrap();
        assert_eq!(
            fx.board.start(&t).await,
            Err(BoardError::NotFound("workspace"))
        );
        assert_eq!(fx.board.task(&t).await.unwrap().state, TaskState::Todo);
    }

    #[tokio::test]
    async fn a_coder_agent_starts_its_task_on_a_wake() {
        let fx = plain_fx().await;
        write_coder(&fx, &format!("echo '{REPORT}' > \"$REPORT\"\nexit 0"));
        let ws = fx
            .board
            .add_workspace("proj", &make_dir(&fx, "proj"))
            .await
            .unwrap();
        let id = fx
            .board
            .create_agent(new_agent(
                "cody",
                WorksAs::Coder {
                    workspace: ws.clone(),
                },
            ))
            .await
            .unwrap();
        let ts = seed_agent_tasks(&fx, &id, 1).await;
        let hb = BoardHeartbeat::with_durations(fx.board.clone(), fast());
        assert_eq!(hb.wake_now(&id).await, Ok(1));
        let task = fx.board.task(&ts[0]).await.unwrap();
        assert_eq!(task.state, TaskState::Review);
        assert_eq!(task.owner, Some(Owner::Agent { id }));
        assert!(last_run(&task).2.contains("Added parse()"));
        let started = ops(&fx.audit)
            .into_iter()
            .find(|(op, _)| op == "started")
            .unwrap();
        assert_eq!(started.1, "agent");
        wait_idle(&fx, &ws).await;
    }

    #[tokio::test]
    async fn the_restart_sweep_covers_a_running_coder_task() {
        let fx = plain_fx().await;
        let (_, t) = coder_task(&fx).await;
        let mut task = fx.board.task(&t).await.unwrap();
        model::start(
            &mut task,
            RunRef {
                mission_id: "b-dead0002".into(),
                kind: RunKind::Coder,
            },
            now_ms(),
        )
        .unwrap();
        store::put_task(&fx.board.inner.deps.store, &task)
            .await
            .unwrap();
        let mut record =
            mission::MissionRecord::new("b-dead0002".into(), "coder:proj".into(), "Draft".into());
        mission::transition_to_running(&mut record).unwrap();
        mission::create_mission(&fx.missions, &record)
            .await
            .unwrap();
        assert_eq!(fx.board.reconcile_at_startup().await.unwrap(), 1);
        let task = fx.board.task(&t).await.unwrap();
        assert_eq!(task.state, TaskState::Todo);
        assert_eq!(last_run(&task).1, RunOutcome::Interrupted);
        assert_eq!(
            mission_state(&fx, "b-dead0002").await,
            mission::MissionState::Cancelled
        );
    }
}

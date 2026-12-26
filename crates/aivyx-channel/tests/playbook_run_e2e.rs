//! A Studio playbook run over the real daemon IPC server: the run doesn't
//! hold up the connection (other queries are answered while it runs), one
//! run at a time per connection, and closing the connection cancels it. The
//! checks for memories that contradict each other behave the same way.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use aivyx_capability::CapabilitySet;
use aivyx_channel::LocalChannel;
use aivyx_channel::daemon_ipc::{
    DaemonEnvelope, FrameError, FrontendMessage, QueryPayload, QueryResponsePayload, decode_frame,
    encode_frame,
};
use aivyx_channel::daemon_server::{ChannelFactory, DaemonConfig, SeedDraftLlm, run_daemon};
use aivyx_channel::playbooks::PlaybookLibrary;
use aivyx_core::{
    Agent, AgentId, CancellationToken, ChannelContext, Message, PlaybookReport, PlaybookRunBy,
    TurnOutcome,
};
use aivyx_llm::{LlmError, LlmProvider, LlmRequest, LlmStream};
use aivyx_memory::{InMemoryMemory, Memory};

/// A model that never answers. `asked` and `dropped` count its requests and
/// the ones that were given up.
#[derive(Default)]
struct SilentModel {
    asked: Arc<AtomicUsize>,
    dropped: Arc<AtomicUsize>,
}

struct CountsDrop(Arc<AtomicUsize>);

impl Drop for CountsDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl LlmProvider for SilentModel {
    async fn chat_stream(
        &self,
        _request: LlmRequest<'_>,
        _cancellation: &CancellationToken,
    ) -> Result<Box<dyn LlmStream>, LlmError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let _given_up = CountsDrop(Arc::clone(&self.dropped));
        std::future::pending().await
    }
}

/// Each run waits until `release` is cancelled (then succeeds) or its own
/// token is (then reports cancelled); it keeps every run's token.
struct WaitingAgent {
    id: AgentId,
    caps: CapabilitySet,
    release: CancellationToken,
    runs: Mutex<Vec<CancellationToken>>,
}

#[async_trait]
impl Agent for WaitingAgent {
    fn id(&self) -> AgentId {
        self.id
    }
    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }
    async fn turn(&self, _m: Message, _c: &dyn ChannelContext) -> TurnOutcome {
        panic!("no turn in this test");
    }
    async fn run_playbook(
        &self,
        name: &str,
        _params: std::collections::BTreeMap<String, String>,
        _by: PlaybookRunBy,
        _channel: &dyn ChannelContext,
        cancel: CancellationToken,
    ) -> Result<PlaybookReport, String> {
        self.runs.lock().unwrap().push(cancel.clone());
        let outcome = tokio::select! {
            _ = self.release.cancelled() => "succeeded",
            _ = cancel.cancelled() => "cancelled at step 1",
        };
        Ok(PlaybookReport {
            run_id: "run-1".into(),
            text: format!("Playbook {name} {outcome}."),
            outcome: outcome.into(),
        })
    }
}

async fn send(stream: &mut UnixStream, id: &str, payload: QueryPayload) {
    let msg = FrontendMessage::Query {
        id: id.into(),
        payload,
    };
    stream
        .write_all(&encode_frame(&msg).unwrap())
        .await
        .unwrap();
}

/// The next answer to `id`, skipping every other frame; panics after 5 s.
async fn answer(stream: &mut UnixStream, buf: &mut Vec<u8>, id: &str) -> QueryResponsePayload {
    let wait = async {
        loop {
            match decode_frame::<DaemonEnvelope>(buf) {
                Ok((env, n)) => {
                    buf.drain(..n);
                    if let DaemonEnvelope::QueryResponse { id: got, payload } = env
                        && got == id
                    {
                        return payload;
                    }
                }
                Err(FrameError::IncompleteBuf) => {
                    let mut tmp = [0u8; 4096];
                    let n = stream.read(&mut tmp).await.unwrap();
                    assert!(n > 0, "daemon closed the connection");
                    buf.extend_from_slice(&tmp[..n]);
                }
                Err(e) => panic!("decode: {e}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .unwrap_or_else(|_| panic!("no answer to {id} within 5 s"))
}

fn run(name: &str) -> QueryPayload {
    QueryPayload::PlaybookRun {
        name: name.into(),
        params: Default::default(),
    }
}

/// A daemon with playbooks on, serving `agent`; returns its socket.
async fn start(agent: Arc<WaitingAgent>, shutdown: CancellationToken) -> (PathBuf, PathBuf) {
    start_with(agent, shutdown, None, None).await
}

async fn start_with(
    agent: Arc<WaitingAgent>,
    shutdown: CancellationToken,
    memory: Option<Arc<dyn Memory>>,
    seed_draft_llm: Option<SeedDraftLlm>,
) -> (PathBuf, PathBuf) {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("aivyx-playbook-run-e2e-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("daemon.sock");
    let agent: Arc<dyn Agent> = agent;
    let channel: Arc<dyn ChannelContext + Send + Sync> =
        Arc::new(LocalChannel::new("playbook-run-e2e", Vec::<u8>::new()));
    let factory: ChannelFactory = Arc::new(move |_| Arc::clone(&channel));
    let config = DaemonConfig {
        socket_path: socket.clone(),
        agent,
        channel_factory: factory,
        shutdown,
        mission_store: None,
        notify_dispatcher: None,
        default_notify_target: None,
        notify_targets: Vec::new(),
        schedule_store: None,
        webhook_store: None,
        federation: None,
        file_watch_store: None,
        webhook_port: None,
        web_ui_port: None,
        web_ui_host: None,
        web_ui_allowed_origins: Vec::new(),
        web_ui_auth_token: None,
        comfyui_base_url: None,
        memory,
        memory_ttl_secs: None,
        audit_log: None,
        profile: Arc::new(aivyx_config::Profile::default()),
        persona_log: None,
        shared_persona: aivyx_channel::persona::shared_effective_persona(
            aivyx_channel::persona::EffectivePersona::default(),
        ),
        web_ui_broadcaster: None,
        persona_proposal_log: None,
        reflection_schedules: Vec::new(),
        target_policies: std::collections::HashMap::new(),
        embedding_provider: None,
        recall_log: None,
        helpfulness_ledger: None,
        cooccurrence_ledger: None,
        correction_ledger: None,
        persona_selection_stat: None,
        recall_cluster_stat: None,
        proactive_config: None,
        proactive_log: None,
        proactive_stat: None,
        persona_lifecycle_config: None,
        persona_lifecycle_stat: None,
        memory_retention: Vec::new(),
        conversation_windows: None,
        persona_consolidation_config: None,
        persona_consolidation_stat: None,
        persona_consolidation_phraser: None,
        correction_consolidation_config: None,
        correction_consolidation_stat: None,
        correction_consolidation_phraser: None,
        loop_backlog: None,
        loop_state: None,
        loop_config: None,
        team_missions: None,
        step_parker: None,
        role_agents: None,
        board: None,
        board_heartbeat: None,
        user_secrets: None,
        secret_catalog: Default::default(),
        field_notes_store: None,
        playbooks: Some(Arc::new(PlaybookLibrary::current())),
        playbook_calls: None,
        notes_catalog: Default::default(),
        gate_policy: aivyx_core::GatePolicy::default(),
        confine_options: None,
        workspace_journaling_interval: None,
        pricing: Default::default(),
        config_toml_path: None,
        role_override: None,
        team_config_write_path: None,
        seed_draft_llm,
        document_roots: Default::default(),
        reminder_store: None,
        activity_store: None,
        routing_guard: None,
        routed: None,
        escalation_arming: None,
        loop_escalate_on_failure: false,
        card_unlock: None,
        wiki_sweep: None,
        wiki_store: None,
        graph_sweep: None,
        graph_store: None,
        conflict_dismissals: None,
        recall_judgment_config: None,
        recall_judgment_stat: None,
        recall_judge: None,
        correction_judgment_config: None,
        correction_judge: None,
        correction_judgment_stat: None,
        correction_signal_config: None,
        recall_feedback_config: None,
        tool_descriptors: Vec::new(),
        skill_auto_proposer: None,
        tool_relevance_ledger: None,
        skill_effectiveness_ledger: None,
        skill_refinement_config: None,
        skill_refinement_drafter: None,
        skill_authoring_config: None,
        skill_authoring_drafter: None,
    };
    tokio::spawn(async move {
        let _ = run_daemon(config).await;
    });
    for _ in 0..100 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    (dir, socket)
}

fn waiting_agent() -> Arc<WaitingAgent> {
    Arc::new(WaitingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
        release: CancellationToken::new(),
        runs: Mutex::new(Vec::new()),
    })
}

/// While a run waits, the same connection still answers other queries, and
/// refuses a second run; the first run's report arrives when it ends.
#[tokio::test]
async fn a_run_does_not_hold_up_its_connection_and_runs_one_at_a_time() {
    let shutdown = CancellationToken::new();
    let agent = waiting_agent();
    let (dir, socket) = start(Arc::clone(&agent), shutdown.clone()).await;
    let mut stream = UnixStream::connect(&socket).await.unwrap();
    let mut buf = Vec::new();

    send(&mut stream, "p1", run("one")).await;
    send(&mut stream, "b1", QueryPayload::GetBriefing).await;
    let QueryResponsePayload::Briefing { .. } = answer(&mut stream, &mut buf, "b1").await else {
        panic!("expected a Briefing while the run waits");
    };
    assert!(
        !agent.release.is_cancelled(),
        "answered before the run ended"
    );

    send(&mut stream, "p2", run("two")).await;
    match answer(&mut stream, &mut buf, "p2").await {
        QueryResponsePayload::QueryError { code, .. } => assert_eq!(code, "playbook_run_busy"),
        other => panic!("expected a refusal, got {other:?}"),
    }

    agent.release.cancel();
    match answer(&mut stream, &mut buf, "p1").await {
        QueryResponsePayload::PlaybookReport { outcome, .. } => assert_eq!(outcome, "succeeded"),
        other => panic!("expected the report, got {other:?}"),
    }
    assert_eq!(agent.runs.lock().unwrap().len(), 1, "the second run never started");

    // Once it has ended, the next run starts.
    send(&mut stream, "p3", run("three")).await;
    match answer(&mut stream, &mut buf, "p3").await {
        QueryResponsePayload::PlaybookReport { outcome, .. } => assert_eq!(outcome, "succeeded"),
        other => panic!("expected the report, got {other:?}"),
    }

    shutdown.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Closing the connection mid-run cancels the run.
#[tokio::test]
async fn closing_the_connection_cancels_the_run() {
    let shutdown = CancellationToken::new();
    let agent = waiting_agent();
    let (dir, socket) = start(Arc::clone(&agent), shutdown.clone()).await;
    let mut stream = UnixStream::connect(&socket).await.unwrap();

    send(&mut stream, "p1", run("one")).await;
    let token = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(t) = agent.runs.lock().unwrap().first().cloned() {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the run started");
    assert!(!token.is_cancelled());

    drop(stream);
    tokio::time::timeout(Duration::from_secs(5), token.cancelled())
        .await
        .expect("closing the connection cancels the run");

    shutdown.cancel();
    let _ = std::fs::remove_dir_all(&dir);
}

async fn until(count: &AtomicUsize, n: usize) {
    for _ in 0..250 {
        if count.load(Ordering::SeqCst) >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("still {} after 5 s", count.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_conflict_check_does_not_hold_up_its_connection_and_ends_with_it() {
    let memory = InMemoryMemory::new();
    memory.put("family", "The birthday is 4 February.").await.unwrap();
    memory.put("family", "The birthday is 14 March.").await.unwrap();
    let model = SilentModel::default();
    let (asked, dropped) = (Arc::clone(&model.asked), Arc::clone(&model.dropped));
    let llm = SeedDraftLlm { provider: Arc::new(model), model: "m".into() };
    let shutdown = CancellationToken::new();
    let (dir, socket) =
        start_with(waiting_agent(), shutdown.clone(), Some(Arc::new(memory)), Some(llm)).await;
    let mut stream = UnixStream::connect(&socket).await.unwrap();
    let mut buf = Vec::new();

    send(&mut stream, "check", QueryPayload::GetMemoryConflicts).await;
    until(&asked, 1).await;
    send(&mut stream, "topics", QueryPayload::ListMemoryTopics).await;
    let topics = answer(&mut stream, &mut buf, "topics").await;
    assert!(matches!(topics, QueryResponsePayload::ListMemoryTopics { topics } if topics == ["family"]));
    assert_eq!(dropped.load(Ordering::SeqCst), 0, "the check goes on meanwhile");

    drop(stream);
    until(&dropped, 1).await;
    shutdown.cancel();
    let _ = std::fs::remove_dir_all(dir);
}

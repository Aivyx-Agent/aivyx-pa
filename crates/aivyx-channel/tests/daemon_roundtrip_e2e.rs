//! Daemon IPC round-trip end-to-end tests.
//!
//! Phase 16 Task 3 proved the IPC protocol carries one turn.
//! Phase 17 Task 2 extends to multi-turn sessions, graceful
//! shutdown, and frontend disconnect.
//!
//! | Seam              | Production                   | Test                  |
//! |-------------------|------------------------------|-----------------------|
//! | Agent             | `ConcreteAgent` + LLM        | `FakeStreamingAgent`  |
//! | Socket path       | `$XDG_RUNTIME_DIR/aivyx-pa/...` | `$TMPDIR/<unique>`    |
//! | ChannelContext     | `LocalChannel<Stdout>`       | `LocalChannel<Vec>`   |

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use aivyx_capability::CapabilitySet;
use aivyx_channel::daemon_client::{DaemonSession, daemon_is_running, run_poc_client};
use aivyx_channel::daemon_ipc::FrontendType;
use aivyx_channel::daemon_ipc::{
    DaemonEnvelope, FrameError, FrontendMessage, MissionDetail, QueryPayload, QueryResponsePayload,
    StreamEventPayload, decode_frame, encode_frame,
};
use aivyx_channel::daemon_server::{
    ChannelFactory, DaemonConfig, run_daemon, run_daemon_compat, run_poc_daemon,
};
use aivyx_channel::{DaemonSessionConfig, run_daemon_session, run_daemon_session_connected};
// Phase 58 — `DaemonConfig.profile` field for Profile inspection
// query support. Tests construct daemons with the synthesized
// default Profile, except the dedicated Phase 58 Profile-query test.
use aivyx_channel::LocalChannel;
use aivyx_config::Profile;
use aivyx_core::{
    Agent, AgentId, CancellationToken, ChannelContext, Message, StreamEvent, TurnOutcome,
};

// ---------------------------------------------------------------------------
// Fake agent that streams two text chunks and completes.
// ---------------------------------------------------------------------------

struct FakeStreamingAgent {
    id: AgentId,
    caps: CapabilitySet,
}

#[async_trait]
impl Agent for FakeStreamingAgent {
    fn id(&self) -> AgentId {
        self.id
    }

    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }

    async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
        // Stream two text chunks so the test can verify ordering.
        let _ = channel.stream_event(StreamEvent::Text("Hello ")).await;
        let _ = channel
            .stream_event(StreamEvent::Text("from daemon!"))
            .await;

        TurnOutcome::Completed {
            final_message: "Hello from daemon!".into(),
            tool_calls_made: 0,
            duration: Duration::from_millis(1),
        }
    }
}

// ---------------------------------------------------------------------------
// Scratch directory for the Unix socket.
// ---------------------------------------------------------------------------

struct ScratchDir {
    path: PathBuf,
}

impl ScratchDir {
    fn new() -> Self {
        let tmp = std::env::var("TMPDIR")
            .or_else(|_| std::env::var("TEMP"))
            .unwrap_or_else(|_| "/tmp".to_string());
        let path = PathBuf::from(tmp).join(format!("aivyx-daemon-e2e-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).expect("scratch dir must be creatable");
        ScratchDir { path }
    }

    fn socket_path(&self) -> PathBuf {
        self.path.join("daemon.sock")
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

// ---------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn one_turn_round_trips_over_ipc() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));

    // Spawn the daemon server on a background task.
    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_handle = tokio::spawn(async move {
        run_poc_daemon(&daemon_socket, daemon_agent, daemon_channel)
            .await
            .expect("daemon must complete successfully");
    });

    // Give the daemon a moment to bind the socket.
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Run the client.
    let result = run_poc_client(&socket_path, None, "hello".to_string())
        .await
        .expect("client must complete successfully");

    // Assert the daemon sent DaemonReady with version "0.1".
    assert_eq!(
        result.daemon_version.as_deref(),
        Some("0.1"),
        "daemon must send version 0.1"
    );

    // Assert session_id is non-empty.
    assert!(
        !result.session_id.is_empty(),
        "session_id must be non-empty"
    );

    // Assert we received exactly two Text stream events in order.
    assert_eq!(
        result.events.len(),
        2,
        "expected 2 stream events, got {}: {:?}",
        result.events.len(),
        result.events,
    );
    assert_eq!(
        result.events[0],
        StreamEventPayload::Text {
            text: "Hello ".into()
        },
    );
    assert_eq!(
        result.events[1],
        StreamEventPayload::Text {
            text: "from daemon!".into()
        },
    );

    // Assert the outcome message.
    assert!(
        result.outcome.contains("Hello from daemon!"),
        "outcome must contain the final message, got: {}",
        result.outcome,
    );

    // Wait for the daemon task to finish cleanly.
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 17 Task 2 — multi-turn session test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn multi_turn_session_streams_both_turns() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Connect and handshake manually for multi-turn control.
    let stream = UnixStream::connect(&socket_path)
        .await
        .expect("connect to daemon");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf = Vec::with_capacity(4096);

    // Read DaemonReady.
    read_more(&mut reader, &mut buf).await;
    let (envelope, consumed): (DaemonEnvelope, _) = decode_frame(&buf).expect("decode DaemonReady");
    buf.drain(..consumed);
    assert!(matches!(envelope, DaemonEnvelope::DaemonReady { .. }));

    // StartSession.
    let frame = encode_frame(&FrontendMessage::StartSession {
        role: None,
        frontend_type: None,
    })
    .unwrap();
    writer.write_all(&frame).await.unwrap();

    let sid: String = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { session_id }, consumed)) => {
                buf.drain(..consumed);
                break session_id;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    };

    // --- Turn 1 ---
    let frame = encode_frame(&FrontendMessage::SubmitInput {
        session_id: sid.clone(),
        text: "turn one".into(),
        mission_id: None,
        attachments: vec![],
        headless: false,
    })
    .unwrap();
    writer.write_all(&frame).await.unwrap();

    let (events_1, outcome_1) = collect_turn_events(&mut reader, &mut buf).await;
    assert_eq!(events_1.len(), 2, "turn 1 events: {events_1:?}");
    assert!(
        outcome_1.contains("Hello from daemon!"),
        "turn 1 outcome: {outcome_1}"
    );

    // --- Turn 2 ---
    let frame = encode_frame(&FrontendMessage::SubmitInput {
        session_id: sid.clone(),
        text: "turn two".into(),
        mission_id: None,
        attachments: vec![],
        headless: false,
    })
    .unwrap();
    writer.write_all(&frame).await.unwrap();

    let (events_2, outcome_2) = collect_turn_events(&mut reader, &mut buf).await;
    assert_eq!(events_2.len(), 2, "turn 2 events: {events_2:?}");
    assert!(
        outcome_2.contains("Hello from daemon!"),
        "turn 2 outcome: {outcome_2}"
    );

    // Disconnect cleanly.
    let frame = encode_frame(&FrontendMessage::Disconnect).unwrap();
    writer.write_all(&frame).await.unwrap();

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 17 Task 2 — graceful shutdown test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn graceful_shutdown_sends_shutting_down() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path)
        .await
        .expect("connect to daemon");
    let (mut reader, mut _writer) = stream.into_split();
    let mut buf = Vec::with_capacity(4096);

    // Read DaemonReady.
    read_more(&mut reader, &mut buf).await;
    let (_envelope, consumed): (DaemonEnvelope, _) =
        decode_frame(&buf).expect("decode DaemonReady");
    buf.drain(..consumed);

    // Trigger shutdown from outside.
    shutdown.cancel();

    // The daemon should send ShuttingDown before closing.
    let shutting_down = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match decode_frame::<DaemonEnvelope>(&buf) {
                Ok((DaemonEnvelope::ShuttingDown { reason }, _consumed)) => {
                    return reason;
                }
                Err(FrameError::IncompleteBuf) => {
                    let mut tmp = [0u8; 4096];
                    match reader.read(&mut tmp).await {
                        Ok(0) => return "connection closed without ShuttingDown".into(),
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        Err(e) => return format!("read error: {e}"),
                    }
                }
                Ok((other, consumed)) => {
                    buf.drain(..consumed);
                    panic!("unexpected message after shutdown: {other:?}");
                }
                Err(e) => panic!("decode error: {e}"),
            }
        }
    })
    .await
    .expect("must receive ShuttingDown within 5s");

    assert!(
        shutting_down.contains("shutdown"),
        "reason must mention shutdown, got: {shutting_down}"
    );

    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 17 Task 2 — frontend disconnect test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn frontend_disconnect_stops_daemon_cleanly() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Connect, read DaemonReady, then immediately drop the connection.
    {
        let stream = UnixStream::connect(&socket_path)
            .await
            .expect("connect to daemon");
        let (mut reader, _writer) = stream.into_split();
        let mut buf = Vec::with_capacity(4096);
        read_more(&mut reader, &mut buf).await;
        // Connection drops here when `stream` (via reader/_writer) goes out of scope.
    }

    // The handler task exits on disconnect; cancel the daemon's
    // accept loop so the daemon itself shuts down.
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s after shutdown")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 17 Task 4 — DaemonSession multi-turn test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn daemon_session_multi_turn_via_client_library() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut session = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("DaemonSession::connect must succeed");

    assert_eq!(session.daemon_version.as_deref(), Some("0.1"));
    assert!(!session.session_id.is_empty());

    // Turn 1.
    let (events_1, outcome_1) = session
        .submit_input("first turn".into())
        .await
        .expect("turn 1 must succeed");
    assert_eq!(events_1.len(), 2, "turn 1 events: {events_1:?}");
    assert!(outcome_1.contains("Hello from daemon!"));

    // Turn 2.
    let (events_2, outcome_2) = session
        .submit_input("second turn".into())
        .await
        .expect("turn 2 must succeed");
    assert_eq!(events_2.len(), 2, "turn 2 events: {events_2:?}");
    assert!(outcome_2.contains("Hello from daemon!"));

    session.disconnect().await.expect("disconnect must succeed");

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 17 Task 4 — daemon_is_running utility test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn daemon_is_running_returns_false_for_absent_socket() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    assert!(
        !daemon_is_running(&socket_path).await,
        "daemon_is_running must return false when no daemon is listening"
    );
}

// ---------------------------------------------------------------------------
// Phase 18 Task 2 — run_daemon_session REPL integration test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn run_daemon_session_renders_two_turns() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let config = DaemonSessionConfig {
        socket_path: socket_path.clone(),
        role: None,
        prompt: "> ".into(),
        banner: Some("test banner".into()),
        cancel_flag: None,
        frontend_type: None,
    };

    // Two input lines, then EOF.
    let input = std::io::Cursor::new(b"first turn\nsecond turn\n");
    let mut output = Vec::<u8>::new();

    let report = run_daemon_session(config, input, &mut output)
        .await
        .expect("run_daemon_session must succeed");

    assert_eq!(report.turns_run, 2, "must run exactly 2 turns");
    assert!(report.last_outcome.is_some(), "must have a last outcome");

    let output_str = String::from_utf8(output).expect("output must be valid UTF-8");
    assert!(
        output_str.contains("test banner"),
        "output must contain banner, got: {output_str}"
    );
    assert!(
        output_str.contains("Hello "),
        "output must contain streamed text, got: {output_str}"
    );
    assert!(
        output_str.contains("from daemon!"),
        "output must contain streamed text, got: {output_str}"
    );
    // Three prompts: before turn 1, before turn 2, before the EOF read.
    assert_eq!(
        output_str.matches("> ").count(),
        3,
        "must have exactly 3 prompts in output, got: {output_str}"
    );
    // Each prompt starts its own line — a reply that ended mid-line must
    // not run into it ("…daemon!> ").
    for (at, _) in output_str.match_indices("> ") {
        assert!(
            at == 0 || output_str[..at].ends_with('\n'),
            "a prompt continued the previous line at byte {at}: {output_str:?}"
        );
    }

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

/// Keeps every message it is given.
struct KeepingAgent {
    id: AgentId,
    caps: CapabilitySet,
    got: std::sync::Mutex<Vec<aivyx_core::MessageContent>>,
}

#[async_trait]
impl Agent for KeepingAgent {
    fn id(&self) -> AgentId {
        self.id
    }
    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }
    async fn turn(&self, message: Message, _channel: &dyn ChannelContext) -> TurnOutcome {
        self.got.lock().unwrap().push(message.content);
        TurnOutcome::Completed { final_message: "seen".into(), tool_calls_made: 0, duration: Duration::from_millis(1) }
    }
}

#[tokio::test]
async fn image_lines_reach_the_daemon_as_pictures() {
    use aivyx_core::{ContentPart, MessageContent};
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let picture = scratch.path.join("a.png");
    std::fs::write(&picture, b"png").unwrap();
    let picture = picture.display();
    let keeping = Arc::new(KeepingAgent { id: AgentId::new(), caps: CapabilitySet::empty(), got: Default::default() });
    let (agent, socket): (Arc<dyn Agent>, _) = (keeping.clone(), socket_path.clone());
    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    let daemon = tokio::spawn(async move {
        let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
        run_daemon_compat(&socket, agent, channel, stop).await.expect("daemon must complete successfully");
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    // The plain chat.
    let config = DaemonSessionConfig {
        socket_path: socket_path.clone(),
        role: None,
        prompt: String::new(),
        banner: None,
        cancel_flag: None,
        frontend_type: None,
    };
    let input = std::io::Cursor::new(format!("/image {picture} what is it?\n/image {picture}\n/image /gone.png\n"));
    let mut output = Vec::<u8>::new();
    let report = run_daemon_session(config, input, &mut output).await.unwrap();
    let output = String::from_utf8(output).unwrap();
    assert_eq!(report.turns_run, 2, "{output}");
    assert!(output.contains("cannot read '/gone.png'"), "{output}");

    // The terminal interface.
    let session = aivyx_channel::daemon_client::DaemonSession::connect(&socket_path, None, None).await.unwrap();
    let (live, mut messages) = session.live();
    live.submit(format!("/image {picture} and this?")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !matches!(messages.recv().await, Some(aivyx_channel::daemon_ipc::DaemonEnvelope::TurnComplete { .. })) {}
    })
    .await
    .unwrap();

    let image = || ("image/png".to_string(), b"png".to_vec());
    let got = std::mem::take(&mut *keeping.got.lock().unwrap());
    let with_text = |content: &MessageContent, said: &str| {
        let MessageContent::Mixed(parts) = content else { panic!("{content:?}") };
        assert!(parts.iter().any(|p| matches!(p, ContentPart::Text(t) if t == said)), "{parts:?}");
        assert!(parts.iter().any(|p| matches!(p, ContentPart::Image { media_type, data } if (media_type.clone(), data.clone()) == image())), "{parts:?}");
    };
    with_text(&got[0], "what is it?");
    assert!(matches!(&got[1], MessageContent::Image { media_type, data } if (media_type.clone(), data.clone()) == image()), "{:?}", got[1]);
    with_text(&got[2], "and this?");
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon).await.unwrap().unwrap();
}

// ---------------------------------------------------------------------------
// Phase 18 Task 2 — run_daemon_session banner-only test (empty input)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn run_daemon_session_with_no_input_prints_banner_only() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let config = DaemonSessionConfig {
        socket_path: socket_path.clone(),
        role: None,
        prompt: "> ".into(),
        banner: Some("daemon-mode banner".into()),
        cancel_flag: None,
        frontend_type: None,
    };

    // Empty input — immediate EOF.
    let input = std::io::Cursor::new(b"");
    let mut output = Vec::<u8>::new();

    let report = run_daemon_session(config, input, &mut output)
        .await
        .expect("run_daemon_session must succeed");

    assert_eq!(report.turns_run, 0, "no turns should run on empty input");
    assert!(report.last_outcome.is_none(), "no outcome on empty input");

    let output_str = String::from_utf8(output).expect("output must be valid UTF-8");
    assert!(
        output_str.contains("daemon-mode banner"),
        "output must contain banner, got: {output_str}"
    );

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 18 Task 3 — run_daemon_session_connected (pre-connected) test
// ---------------------------------------------------------------------------

#[tokio::test]
async fn run_daemon_session_connected_with_cancel_handle() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Pre-connect (as the binary does in daemon mode).
    let session = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connect must succeed");

    let cancel_handle = session.cancel_handle();
    assert!(!session.session_id.is_empty());

    // Verify the cancel handle is cloneable and has the right session ID.
    let _handle2 = cancel_handle.clone();

    let config = DaemonSessionConfig {
        socket_path: socket_path.clone(),
        role: None,
        prompt: "> ".into(),
        banner: Some("pre-connected test".into()),
        cancel_flag: None,
        frontend_type: None,
    };

    let input = std::io::Cursor::new(b"hello\n");
    let mut output = Vec::<u8>::new();

    let report = run_daemon_session_connected(session, config, input, &mut output)
        .await
        .expect("run_daemon_session_connected must succeed");

    assert_eq!(report.turns_run, 1);

    let output_str = String::from_utf8(output).expect("valid UTF-8");
    assert!(output_str.contains("pre-connected test"));
    assert!(output_str.contains("Hello "));
    assert!(output_str.contains("from daemon!"));

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

#[tokio::test]
async fn cancel_flag_resets_between_turns() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let session = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connect must succeed");

    // Simulate a prior cancel: flag starts true.
    let cancel_flag = Arc::new(AtomicBool::new(true));

    let config = DaemonSessionConfig {
        socket_path: socket_path.clone(),
        role: None,
        prompt: "> ".into(),
        banner: Some("flag-reset test".into()),
        cancel_flag: Some(Arc::clone(&cancel_flag)),
        frontend_type: None,
    };

    let input = std::io::Cursor::new(b"turn1\nturn2\n");
    let mut output = Vec::<u8>::new();

    let report = run_daemon_session_connected(session, config, input, &mut output)
        .await
        .expect("session must succeed");

    assert_eq!(report.turns_run, 2);
    // After the last turn completes, the flag should still be false
    // (the REPL resets it before each submit_input).
    assert!(!cancel_flag.load(Ordering::Relaxed));

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 19 Task 2 — two concurrent connections
// ---------------------------------------------------------------------------

#[tokio::test]
async fn two_concurrent_connections() {
    use aivyx_channel::daemon_server::{ChannelFactory, run_daemon};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let channel_for_factory: Arc<dyn aivyx_core::ChannelContext + Send + Sync> = channel;
    let factory: ChannelFactory = Arc::new(move |_| Arc::clone(&channel_for_factory));

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_factory = Arc::clone(&factory);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: daemon_factory,
            shutdown: daemon_shutdown,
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Connect two clients concurrently.
    let mut session_a = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connection A must succeed");
    let mut session_b = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connection B must succeed");

    // Both sessions should have different session IDs.
    assert_ne!(session_a.session_id, session_b.session_id);

    // Submit turns on both connections.
    let (events_a, outcome_a) = session_a
        .submit_input("from A".into())
        .await
        .expect("turn A must succeed");
    let (events_b, outcome_b) = session_b
        .submit_input("from B".into())
        .await
        .expect("turn B must succeed");

    assert_eq!(events_a.len(), 2);
    assert_eq!(events_b.len(), 2);
    assert!(outcome_a.contains("Hello from daemon!"));
    assert!(outcome_b.contains("Hello from daemon!"));

    let _ = session_a.disconnect().await;
    let _ = session_b.disconnect().await;

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Phase 19 Task 2 — connection after disconnect
// ---------------------------------------------------------------------------

#[tokio::test]
async fn connection_after_disconnect() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // First connection: one turn, then disconnect.
    let mut session_1 = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connection 1 must succeed");
    let (events_1, _) = session_1
        .submit_input("first".into())
        .await
        .expect("turn 1 must succeed");
    assert_eq!(events_1.len(), 2);
    let _ = session_1.disconnect().await;

    // Small delay to let the handler task finish.
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Second connection: the daemon should still be accepting.
    let mut session_2 = DaemonSession::connect(&socket_path, None, None)
        .await
        .expect("connection 2 must succeed after first disconnected");
    let (events_2, _) = session_2
        .submit_input("second".into())
        .await
        .expect("turn 2 must succeed");
    assert_eq!(events_2.len(), 2);
    let _ = session_2.disconnect().await;

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must finish within 5s")
        .expect("daemon task must not panic");
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn read_more(reader: &mut tokio::net::unix::OwnedReadHalf, buf: &mut Vec<u8>) {
    let mut tmp = [0u8; 4096];
    let n = reader.read(&mut tmp).await.expect("read_more");
    assert!(n > 0, "unexpected EOF in read_more");
    buf.extend_from_slice(&tmp[..n]);
}

async fn collect_turn_events(
    reader: &mut tokio::net::unix::OwnedReadHalf,
    buf: &mut Vec<u8>,
) -> (Vec<StreamEventPayload>, String) {
    let mut events = Vec::new();
    loop {
        match decode_frame::<DaemonEnvelope>(buf) {
            Ok((DaemonEnvelope::StreamEvent { event, .. }, consumed)) => {
                buf.drain(..consumed);
                events.push(event);
            }
            Ok((DaemonEnvelope::TurnComplete { outcome, .. }, consumed)) => {
                buf.drain(..consumed);
                return (events, outcome);
            }
            Ok((DaemonEnvelope::Error { code, message }, _)) => {
                panic!("daemon error ({code}): {message}");
            }
            Err(FrameError::IncompleteBuf) => {
                read_more(reader, buf).await;
            }
            Ok((other, consumed)) => {
                buf.drain(..consumed);
                panic!("unexpected message during turn: {other:?}");
            }
            Err(e) => panic!("decode error: {e}"),
        }
    }
}

// ---------------------------------------------------------------------------
// PlatformEchoAgent — echoes the channel's platform in the turn outcome.
// ---------------------------------------------------------------------------

struct PlatformEchoAgent {
    id: AgentId,
    caps: CapabilitySet,
}

#[async_trait]
impl Agent for PlatformEchoAgent {
    fn id(&self) -> AgentId {
        self.id
    }

    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }

    async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
        let platform = format!("{:?}", channel.platform());
        let tier = format!("{:?}", channel.trust_tier());
        let text = format!("platform={platform} tier={tier}");
        let _ = channel.stream_event(StreamEvent::Text(&text)).await;

        TurnOutcome::Completed {
            final_message: text,
            tool_calls_made: 0,
            duration: Duration::from_millis(1),
        }
    }
}

// ---------------------------------------------------------------------------
// TelegramDaemonChannel — identity stub for Telegram frontend type tests.
// ---------------------------------------------------------------------------

struct TestTelegramChannel {
    session: aivyx_core::SessionId,
    token: CancellationToken,
}

impl TestTelegramChannel {
    fn new() -> Self {
        TestTelegramChannel {
            session: aivyx_core::SessionId::new(),
            token: CancellationToken::new(),
        }
    }
}

#[async_trait]
impl ChannelContext for TestTelegramChannel {
    fn channel_name(&self) -> &str {
        "test-telegram-daemon"
    }

    fn platform(&self) -> aivyx_core::ChannelPlatform {
        aivyx_core::ChannelPlatform::Telegram
    }

    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        aivyx_capability::TrustTier::SemiTrusted
    }

    fn session_id(&self) -> aivyx_core::SessionId {
        self.session
    }

    async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), aivyx_core::ChannelError> {
        Ok(())
    }

    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), aivyx_core::ChannelError> {
        Ok(())
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }
}

// ---------------------------------------------------------------------------
// Phase 19 Task 3 — Telegram frontend type dispatches through ChannelFactory.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn telegram_frontend_type_gets_telegram_channel() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(PlatformEchoAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let factory: ChannelFactory = Arc::new(|ft| match ft {
        FrontendType::Telegram => Arc::new(TestTelegramChannel::new()),
        FrontendType::Local
        | FrontendType::Web
        | FrontendType::Discord
        | FrontendType::Slack
        | FrontendType::Matrix
        | FrontendType::Proton
        | FrontendType::Signal => {
            Arc::new(LocalChannel::new("test-local", Vec::<u8>::new()))
        }
    });

    let shutdown = CancellationToken::new();
    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut session = DaemonSession::connect(&socket_path, None, Some(FrontendType::Telegram))
        .await
        .expect("connect must succeed");

    let (events, outcome) = session
        .submit_input("hello".to_string())
        .await
        .expect("submit must succeed");

    assert!(
        outcome.contains("Telegram"),
        "outcome must report Telegram platform: {outcome}"
    );
    assert!(
        outcome.contains("SemiTrusted"),
        "outcome must report SemiTrusted tier: {outcome}"
    );
    assert!(!events.is_empty(), "must receive at least one stream event");

    let _ = session.disconnect().await;

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[tokio::test]
async fn mixed_local_and_telegram_frontends_on_same_daemon() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(PlatformEchoAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let factory: ChannelFactory = Arc::new(|ft| match ft {
        FrontendType::Telegram => Arc::new(TestTelegramChannel::new()),
        FrontendType::Local
        | FrontendType::Web
        | FrontendType::Discord
        | FrontendType::Slack
        | FrontendType::Matrix
        | FrontendType::Proton
        | FrontendType::Signal => {
            Arc::new(LocalChannel::new("test-local", Vec::<u8>::new()))
        }
    });

    let shutdown = CancellationToken::new();
    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Connect a Local frontend.
    let mut local_session = DaemonSession::connect(&socket_path, None, Some(FrontendType::Local))
        .await
        .expect("local connect must succeed");

    // Connect a Telegram frontend.
    let mut tg_session = DaemonSession::connect(&socket_path, None, Some(FrontendType::Telegram))
        .await
        .expect("telegram connect must succeed");

    // Submit turns on both.
    let (_local_events, local_outcome) = local_session
        .submit_input("hi".to_string())
        .await
        .expect("local submit must succeed");

    let (_tg_events, tg_outcome) = tg_session
        .submit_input("hi".to_string())
        .await
        .expect("telegram submit must succeed");

    // Local should report Local platform + Trusted tier.
    assert!(
        local_outcome.contains("Local"),
        "local outcome must report Local platform: {local_outcome}"
    );
    assert!(
        local_outcome.contains("Trusted"),
        "local outcome must report Trusted tier: {local_outcome}"
    );

    // Telegram should report Telegram platform + SemiTrusted tier.
    assert!(
        tg_outcome.contains("Telegram"),
        "telegram outcome must report Telegram platform: {tg_outcome}"
    );
    assert!(
        tg_outcome.contains("SemiTrusted"),
        "telegram outcome must report SemiTrusted tier: {tg_outcome}"
    );

    // Different session IDs.
    assert_ne!(
        local_session.session_id, tg_session.session_id,
        "different frontends must get different session IDs"
    );

    let _ = local_session.disconnect().await;
    let _ = tg_session.disconnect().await;

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Phase 20 Task 2 — daemon_stop triggers graceful shutdown
// ---------------------------------------------------------------------------

#[tokio::test]
async fn daemon_stop_triggers_graceful_shutdown() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-stop-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        daemon_is_running(&socket_path).await,
        "daemon must be running before stop"
    );

    let reason = aivyx_channel::daemon_client::daemon_stop(&socket_path)
        .await
        .expect("daemon_stop must succeed");
    assert!(
        reason.contains("operator requested"),
        "shutdown reason must mention operator: {reason}"
    );

    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must exit within 5s after stop")
        .expect("daemon task must not panic");
}

#[tokio::test]
async fn daemon_status_reports_running_daemon() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-status-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let info = aivyx_channel::daemon_client::daemon_status(&socket_path).await;
    assert!(info.running, "daemon must report as running");
    assert_eq!(
        info.version.as_deref(),
        Some("0.1"),
        "daemon must report protocol version 0.1"
    );

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[tokio::test]
async fn daemon_status_reports_not_running_for_absent_socket() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let info = aivyx_channel::daemon_client::daemon_status(&socket_path).await;
    assert!(!info.running, "daemon must report as not running");
    assert!(
        info.version.is_none(),
        "version must be None when not running"
    );
}

// ---------------------------------------------------------------------------
// Phase 20 Task 3 — PID file lifecycle
// ---------------------------------------------------------------------------

#[tokio::test]
async fn pid_file_appears_on_daemon_start_and_disappears_on_stop() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let pid_path = socket_path.with_extension("pid");

    assert!(
        !pid_path.exists(),
        "PID file must not exist before daemon start"
    );

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("pid-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    assert!(pid_path.exists(), "PID file must exist while daemon runs");
    let pid_content = std::fs::read_to_string(&pid_path).expect("PID file must be readable");
    let pid: u32 = pid_content
        .trim()
        .parse()
        .expect("PID file must contain a valid u32");
    assert!(pid > 0, "PID must be positive");

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon_handle)
        .await
        .expect("daemon must exit within 5s")
        .expect("daemon task must not panic");

    assert!(
        !pid_path.exists(),
        "PID file must be removed after daemon shutdown"
    );
}

#[tokio::test]
async fn daemon_status_includes_pid_from_pid_file() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("pid-status-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let info = aivyx_channel::daemon_client::daemon_status(&socket_path).await;
    assert!(info.running, "daemon must report as running");
    assert!(info.pid.is_some(), "daemon status must include PID");
    assert!(info.pid.unwrap() > 0, "PID must be positive");

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[test]
fn read_pid_file_returns_none_for_missing_file() {
    let result = aivyx_channel::daemon_client::read_pid_file(std::path::Path::new(
        "/nonexistent/daemon.pid",
    ));
    assert!(result.is_none());
}

#[test]
fn read_pid_file_returns_none_for_non_numeric_content() {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let path = std::path::PathBuf::from(dir).join(format!("aivyx-pid-test-{pid}-{nanos}.pid"));
    std::fs::write(&path, "not-a-number").expect("write test PID file");
    let result = aivyx_channel::daemon_client::read_pid_file(&path);
    let _ = std::fs::remove_file(&path);
    assert!(result.is_none());
}

// ---------------------------------------------------------------------------
// FakeEscalatingAgent — returns TurnOutcome::Escalated on the first turn,
// then Completed on subsequent turns (simulating the resume after gate
// approval).
// ---------------------------------------------------------------------------

struct FakeEscalatingAgent {
    id: AgentId,
    caps: CapabilitySet,
    turn_count: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl Agent for FakeEscalatingAgent {
    fn id(&self) -> AgentId {
        self.id
    }

    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }

    async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
        let n = self
            .turn_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if n == 0 {
            let _ = channel
                .stream_event(StreamEvent::Text("escalating..."))
                .await;
            TurnOutcome::Escalated {
                reason: "requires approval".into(),
                pending_tool: aivyx_core::ToolId::new(),
                scope: None,
                tool_calls_made: 1,
            }
        } else {
            let _ = channel
                .stream_event(StreamEvent::Text("resumed after approval"))
                .await;
            TurnOutcome::Completed {
                final_message: "mission continued".into(),
                tool_calls_made: 0,
                duration: Duration::from_millis(1),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Escalation→gate turn-loop wiring integration test (Phase 23 Task 2).
//
// Verifies: submit a turn with mission_id → agent escalates →
// daemon creates gate + emits ApprovalGate → resolve gate approved →
// daemon resumes turn → TurnComplete.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn escalation_gate_wiring_approve_resumes_turn() {
    use aivyx_channel::mission::{self, MissionRecord};
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let daemon_socket = socket_path.clone();

    let store_path = scratch.path.join("test.redb");
    let storage: Arc<dyn Storage> = RedbStorage::open(
        StorageConfig::new(store_path),
        MasterKey::from_raw([7u8; 32]),
    )
    .await
    .expect("storage must open");
    let mission_handle = storage.domain(KeyDomain::Missions);

    let mission_id = format!("m-{}", uuid::Uuid::new_v4());
    let record = MissionRecord::new(mission_id.clone(), "default".into(), "test mission".into());
    mission::create_mission(&mission_handle, &record)
        .await
        .expect("create mission must succeed");

    let mut record = mission::get_mission(&mission_handle, &mission_id)
        .await
        .expect("get mission")
        .expect("mission must exist");
    mission::transition_to_running(&mut record).expect("start mission");
    mission::update_mission(&mission_handle, &record)
        .await
        .expect("persist started mission");

    let verify_handle = storage.domain(KeyDomain::Missions);

    let agent: Arc<dyn Agent + Send + Sync> = Arc::new(FakeEscalatingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
        turn_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let daemon_agent = Arc::clone(&agent);
    let shutdown = CancellationToken::new();
    let daemon_shutdown = shutdown.clone();

    let factory: ChannelFactory = Arc::new(move |_ft| {
        let ch: Arc<dyn ChannelContext + Send + Sync> =
            Arc::new(LocalChannel::new("gate-test", Vec::<u8>::new()));
        ch
    });

    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
            notify_dispatcher: None,
            default_notify_target: None,
            notify_targets: Vec::new(),
            mission_store: Some(mission_handle),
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path)
        .await
        .expect("connect to daemon");
    let (mut reader, mut writer) = stream.into_split();

    let mut buf = Vec::new();

    // --- Handshake ---
    read_more(&mut reader, &mut buf).await;
    match decode_frame::<DaemonEnvelope>(&buf) {
        Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
            buf.drain(..consumed);
        }
        other => panic!("expected DaemonReady, got {other:?}"),
    }

    let start = FrontendMessage::StartSession {
        role: None,
        frontend_type: Some(FrontendType::Local),
    };
    let frame = encode_frame(&start).unwrap();
    writer.write_all(&frame).await.unwrap();

    loop {
        read_more(&mut reader, &mut buf).await;
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { session_id, .. }, consumed)) => {
                buf.drain(..consumed);
                let _ = session_id;
                break;
            }
            Err(FrameError::IncompleteBuf) => continue,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    }

    // --- Turn 1: submit with mission_id → expect escalation + gate ---
    let submit = FrontendMessage::SubmitInput {
        session_id: "s1".into(),
        text: "do something risky".into(),
        mission_id: Some(mission_id.clone()),
        attachments: vec![],
        headless: false,
    };
    let frame = encode_frame(&submit).unwrap();
    writer.write_all(&frame).await.unwrap();

    let mut gate_event: Option<(String, String)> = None;
    #[allow(unused_assignments)] // Initial false is the default; overwritten in loop body
    let mut saw_escalated_outcome = false;
    let mut events = Vec::new();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::StreamEvent { event, .. }, consumed)) => {
                buf.drain(..consumed);
                if let StreamEventPayload::ApprovalGate {
                    ref mission_id,
                    ref gate_id,
                    ..
                } = event
                {
                    gate_event = Some((mission_id.clone(), gate_id.clone()));
                }
                events.push(event);
            }
            Ok((DaemonEnvelope::TurnComplete { outcome, .. }, consumed)) => {
                buf.drain(..consumed);
                assert!(
                    outcome.contains("escalated"),
                    "expected escalated outcome, got: {outcome}"
                );
                saw_escalated_outcome = true;
                break;
            }
            Ok((DaemonEnvelope::Error { code, message }, _)) => {
                panic!("daemon error ({code}): {message}");
            }
            Err(FrameError::IncompleteBuf) => {
                read_more(&mut reader, &mut buf).await;
            }
            Ok((other, consumed)) => {
                buf.drain(..consumed);
                panic!("unexpected message: {other:?}");
            }
            Err(e) => panic!("decode error: {e}"),
        }
    }

    assert!(saw_escalated_outcome, "must see escalated TurnComplete");
    let (gate_mid, gate_gid) = gate_event.expect("must receive ApprovalGate stream event");
    assert_eq!(gate_mid, mission_id, "gate mission_id must match");

    // Verify mission is now GatePending in storage.
    let stored = mission::get_mission(&verify_handle, &mission_id)
        .await
        .expect("get mission")
        .expect("mission must exist");
    assert_eq!(
        stored.state,
        aivyx_channel::mission::MissionState::GatePending,
        "mission must be GatePending after escalation"
    );
    assert_eq!(stored.gates.len(), 1, "must have exactly one gate");

    // --- Resolve gate (approved) → expect resume turn ---
    let resolve = FrontendMessage::ResolveGate {
        mission_id: mission_id.clone(),
        gate_id: gate_gid.clone(),
        approved: true,
    };
    let frame = encode_frame(&resolve).unwrap();
    writer.write_all(&frame).await.unwrap();

    let mut saw_gate_resolved = false;
    #[allow(unused_assignments)]
    let mut saw_resume_complete = false;

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::GateResolved { approved, .. }, consumed)) => {
                buf.drain(..consumed);
                assert!(approved, "gate must be approved");
                saw_gate_resolved = true;
            }
            Ok((DaemonEnvelope::StreamEvent { event, .. }, consumed)) => {
                buf.drain(..consumed);
                events.push(event);
            }
            Ok((DaemonEnvelope::TurnComplete { outcome, .. }, consumed)) => {
                buf.drain(..consumed);
                assert!(
                    outcome.contains("mission continued"),
                    "resume outcome: {outcome}"
                );
                saw_resume_complete = true;
                break;
            }
            Ok((DaemonEnvelope::Error { code, message }, _)) => {
                panic!("daemon error during resume ({code}): {message}");
            }
            Err(FrameError::IncompleteBuf) => {
                read_more(&mut reader, &mut buf).await;
            }
            Ok((other, consumed)) => {
                buf.drain(..consumed);
                panic!("unexpected message during resume: {other:?}");
            }
            Err(e) => panic!("decode error during resume: {e}"),
        }
    }

    assert!(saw_gate_resolved, "must see GateResolved");
    assert!(saw_resume_complete, "must see resume TurnComplete");

    // Verify mission is back to Running after gate approval.
    let stored = mission::get_mission(&verify_handle, &mission_id)
        .await
        .expect("get mission")
        .expect("mission must exist");
    assert_eq!(
        stored.state,
        aivyx_channel::mission::MissionState::Running,
        "mission must be Running after approved gate"
    );

    // Clean up.
    let disconnect = FrontendMessage::Disconnect;
    let frame = encode_frame(&disconnect).unwrap();
    let _ = writer.write_all(&frame).await;

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[tokio::test]
async fn escalation_gate_wiring_reject_fails_mission() {
    use aivyx_channel::mission::{self, MissionRecord};
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let daemon_socket = socket_path.clone();

    let store_path = scratch.path.join("test.redb");
    let storage: Arc<dyn Storage> = RedbStorage::open(
        StorageConfig::new(store_path),
        MasterKey::from_raw([7u8; 32]),
    )
    .await
    .expect("storage must open");
    let mission_handle = storage.domain(KeyDomain::Missions);

    let mission_id = format!("m-{}", uuid::Uuid::new_v4());
    let record = MissionRecord::new(mission_id.clone(), "default".into(), "test mission".into());
    mission::create_mission(&mission_handle, &record)
        .await
        .expect("create mission");

    let mut record = mission::get_mission(&mission_handle, &mission_id)
        .await
        .expect("get")
        .expect("exists");
    mission::transition_to_running(&mut record).expect("start");
    mission::update_mission(&mission_handle, &record)
        .await
        .expect("persist");

    let verify_handle = storage.domain(KeyDomain::Missions);

    let agent: Arc<dyn Agent + Send + Sync> = Arc::new(FakeEscalatingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
        turn_count: std::sync::atomic::AtomicUsize::new(0),
    });
    let daemon_agent = Arc::clone(&agent);
    let shutdown = CancellationToken::new();
    let daemon_shutdown = shutdown.clone();

    let factory: ChannelFactory = Arc::new(move |_ft| {
        let ch: Arc<dyn ChannelContext + Send + Sync> =
            Arc::new(LocalChannel::new("gate-test", Vec::<u8>::new()));
        ch
    });

    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
            notify_dispatcher: None,
            default_notify_target: None,
            notify_targets: Vec::new(),
            mission_store: Some(mission_handle),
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf = Vec::new();

    // Handshake.
    read_more(&mut reader, &mut buf).await;
    match decode_frame::<DaemonEnvelope>(&buf) {
        Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => buf.drain(..consumed),
        other => panic!("expected DaemonReady: {other:?}"),
    };

    let start = FrontendMessage::StartSession {
        role: None,
        frontend_type: Some(FrontendType::Local),
    };
    writer
        .write_all(&encode_frame(&start).unwrap())
        .await
        .unwrap();
    loop {
        read_more(&mut reader, &mut buf).await;
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => continue,
            other => panic!("expected SessionStarted: {other:?}"),
        }
    }

    // Submit with mission → triggers escalation.
    let submit = FrontendMessage::SubmitInput {
        session_id: "s1".into(),
        text: "do something".into(),
        mission_id: Some(mission_id.clone()),
        attachments: vec![],
        headless: false,
    };
    writer
        .write_all(&encode_frame(&submit).unwrap())
        .await
        .unwrap();

    let mut gate_gid = String::new();
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::StreamEvent { event, .. }, consumed)) => {
                buf.drain(..consumed);
                if let StreamEventPayload::ApprovalGate { gate_id, .. } = &event {
                    gate_gid = gate_id.clone();
                }
            }
            Ok((DaemonEnvelope::TurnComplete { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            Ok((other, consumed)) => {
                buf.drain(..consumed);
                panic!("unexpected: {other:?}");
            }
            Err(e) => panic!("decode: {e}"),
        }
    }
    assert!(!gate_gid.is_empty(), "must have gate_id");

    // Reject the gate.
    let resolve = FrontendMessage::ResolveGate {
        mission_id: mission_id.clone(),
        gate_id: gate_gid,
        approved: false,
    };
    writer
        .write_all(&encode_frame(&resolve).unwrap())
        .await
        .unwrap();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::GateResolved { approved, .. }, consumed)) => {
                buf.drain(..consumed);
                assert!(!approved, "gate must be rejected");
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            Ok((other, consumed)) => {
                buf.drain(..consumed);
                panic!("unexpected during reject: {other:?}");
            }
            Err(e) => panic!("decode: {e}"),
        }
    }

    // Verify mission is Failed after rejection.
    let stored = mission::get_mission(&verify_handle, &mission_id)
        .await
        .expect("get mission")
        .expect("must exist");
    assert_eq!(
        stored.state,
        aivyx_channel::mission::MissionState::Failed,
        "mission must be Failed after gate rejection"
    );

    let disconnect = FrontendMessage::Disconnect;
    let _ = writer.write_all(&encode_frame(&disconnect).unwrap()).await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Protocol negotiation (Phase 41 Task 5)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn protocol_negotiation_accepted() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });

    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path)
        .await
        .expect("connect to daemon");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf = Vec::with_capacity(4096);

    // Read DaemonReady.
    read_more(&mut reader, &mut buf).await;
    let (envelope, consumed): (DaemonEnvelope, _) = decode_frame(&buf).expect("decode DaemonReady");
    buf.drain(..consumed);
    assert!(matches!(envelope, DaemonEnvelope::DaemonReady { .. }));

    // Send ProtocolNegotiation.
    let negotiate = FrontendMessage::ProtocolNegotiation {
        version: "0.1".into(),
    };
    let frame = encode_frame(&negotiate).unwrap();
    writer.write_all(&frame).await.unwrap();

    // Read ProtocolAccepted.
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::ProtocolAccepted { version }, consumed)) => {
                buf.drain(..consumed);
                assert_eq!(version, "0.1");
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected ProtocolAccepted, got {other:?}"),
        }
    }

    // After negotiation, normal session flow works.
    let frame = encode_frame(&FrontendMessage::StartSession {
        role: None,
        frontend_type: None,
    })
    .unwrap();
    writer.write_all(&frame).await.unwrap();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    }

    let disconnect = FrontendMessage::Disconnect;
    let _ = writer.write_all(&encode_frame(&disconnect).unwrap()).await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Phase 47 Task 2 — Query/QueryResponse round trip (ListSessions)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_sessions_query_round_trips_over_ipc() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    // Open a connection and start a session so the daemon has at least
    // one entry in DaemonState.sessions.
    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    // Consume DaemonReady.
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    // Start a session so DaemonState.sessions has one entry.
    let frame = encode_frame(&FrontendMessage::StartSession {
        role: None,
        frontend_type: None,
    })
    .unwrap();
    writer.write_all(&frame).await.unwrap();
    let started_session_id = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { session_id }, consumed)) => {
                buf.drain(..consumed);
                break session_id;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    };

    // Send a Query{ListSessions}.
    let query = FrontendMessage::Query {
        id: "q-test-001".into(),
        payload: QueryPayload::ListSessions,
    };
    writer
        .write_all(&encode_frame(&query).unwrap())
        .await
        .unwrap();

    // Expect QueryResponse with matching id and the started session listed.
    let (rid, sessions) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListSessions { sessions } => break (id, sessions),
                    QueryResponsePayload::QueryError { code, message } => {
                        panic!("unexpected QueryError ({code}): {message}");
                    }
                    other => panic!("expected ListSessions, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };

    assert_eq!(rid, "q-test-001", "correlation id must echo");
    assert_eq!(
        sessions.len(),
        1,
        "expected the started session to be listed, got {sessions:?}"
    );
    assert_eq!(
        sessions[0].session_id, started_session_id,
        "session_id in response must match the started session"
    );
    // `/classic` retirement final-review fix — StartSession must really
    // capture channel/trust_tier/timestamps, not just an id. This is a
    // `LocalChannel`, so the daemon's real channel/trust_tier lookup
    // must resolve to `Local`/`Trusted`; a `created_at_ms` of 0 would
    // mean the timestamp capture regressed to a default.
    assert_eq!(
        sessions[0].channel,
        aivyx_channel::daemon_ipc::WireChannelPlatform::Local,
        "StartSession must capture the real channel platform"
    );
    assert_eq!(
        sessions[0].trust_tier,
        aivyx_capability::TrustTier::Trusted,
        "StartSession must capture the real trust tier"
    );
    assert!(
        sessions[0].created_at_ms > 0,
        "StartSession must capture a real created_at_ms timestamp"
    );
    let created_at_ms = sessions[0].created_at_ms;
    let first_last_active_ms = sessions[0].last_active_at_ms;
    assert!(
        first_last_active_ms > 0,
        "StartSession must capture a real last_active_at_ms timestamp"
    );

    // `/classic` retirement final-review fix — drive a real SubmitInput
    // through the daemon and confirm last_active_at_ms actually bumps
    // (created_at_ms must not move), rather than only asserting the
    // struct has the field.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let submit = FrontendMessage::SubmitInput {
        session_id: started_session_id.clone(),
        text: "bump last_active".into(),
        mission_id: None,
        attachments: vec![],
        headless: false,
    };
    writer
        .write_all(&encode_frame(&submit).unwrap())
        .await
        .unwrap();
    let (_events, _outcome) = collect_turn_events(&mut reader, &mut buf).await;

    let query2 = FrontendMessage::Query {
        id: "q-test-002".into(),
        payload: QueryPayload::ListSessions,
    };
    writer
        .write_all(&encode_frame(&query2).unwrap())
        .await
        .unwrap();

    let (rid2, sessions2) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListSessions { sessions } => break (id, sessions),
                    QueryResponsePayload::QueryError { code, message } => {
                        panic!("unexpected QueryError ({code}): {message}");
                    }
                    other => panic!("expected ListSessions, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };

    assert_eq!(rid2, "q-test-002", "correlation id must echo");
    assert_eq!(sessions2.len(), 1);
    assert_eq!(sessions2[0].created_at_ms, created_at_ms, "created_at_ms must not move on SubmitInput");
    assert!(
        sessions2[0].last_active_at_ms > first_last_active_ms,
        "SubmitInput must bump last_active_at_ms (before: {first_last_active_ms}, after: {})",
        sessions2[0].last_active_at_ms
    );

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

/// Connects, reads `DaemonReady`, and returns the halves plus the buffer.
async fn connect_ready(
    socket_path: &std::path::Path,
) -> (tokio::net::unix::OwnedReadHalf, tokio::net::unix::OwnedWriteHalf, Vec<u8>) {
    let stream = UnixStream::connect(socket_path).await.expect("connect");
    let (mut reader, writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }
    (reader, writer, buf)
}

/// One `ListSessions` round trip on an open connection.
async fn list_sessions(
    reader: &mut tokio::net::unix::OwnedReadHalf,
    writer: &mut tokio::net::unix::OwnedWriteHalf,
    buf: &mut Vec<u8>,
) -> Vec<aivyx_channel::daemon_ipc::SessionSummary> {
    let query = FrontendMessage::Query { id: "q-list".into(), payload: QueryPayload::ListSessions };
    writer.write_all(&encode_frame(&query).unwrap()).await.unwrap();
    loop {
        match decode_frame::<DaemonEnvelope>(buf) {
            Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListSessions { sessions } => return sessions,
                    other => panic!("expected ListSessions, got {other:?}"),
                }
            }
            Ok((_, consumed)) => {
                buf.drain(..consumed);
            }
            Err(FrameError::IncompleteBuf) => read_more(reader, buf).await,
            Err(e) => panic!("decode error: {e:?}"),
        }
    }
}

struct WaitingAgent {
    caps: CapabilitySet,
    go: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl Agent for WaitingAgent {
    fn id(&self) -> AgentId {
        AgentId::new()
    }
    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }
    async fn turn(&self, _message: Message, _channel: &dyn ChannelContext) -> TurnOutcome {
        self.go.notified().await;
        TurnOutcome::Completed {
            final_message: "thought it over".into(),
            tool_calls_made: 0,
            duration: Duration::from_millis(1),
        }
    }
}

// The Studio has one connection for everything: its other pages must not wait
// for the reply being written. And what a crash would leave behind names the
// session and the turn that were going on.
#[tokio::test]
async fn queries_are_answered_and_the_turn_is_on_record_while_it_runs() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let go = Arc::new(tokio::sync::Notify::new());
    let agent: Arc<dyn Agent> =
        Arc::new(WaitingAgent { caps: CapabilitySet::empty(), go: Arc::clone(&go) });
    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();
    let (daemon_socket, daemon_shutdown) = (socket_path.clone(), shutdown.clone());
    let daemon = tokio::spawn(async move {
        run_daemon_compat(&daemon_socket, agent, channel, daemon_shutdown).await.unwrap();
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let (mut reader, mut writer, mut buf) = connect_ready(&socket_path).await;
    let start = FrontendMessage::StartSession { role: None, frontend_type: Some(FrontendType::Web) };
    writer.write_all(&encode_frame(&start).unwrap()).await.unwrap();
    let session_id = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::SessionStarted { session_id }, consumed)) => {
                buf.drain(..consumed);
                break session_id;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    };
    let submit = FrontendMessage::SubmitInput {
        session_id: session_id.clone(),
        text: "think".into(),
        mission_id: None,
        attachments: vec![],
        headless: false,
    };
    writer.write_all(&encode_frame(&submit).unwrap()).await.unwrap();

    let sessions = tokio::time::timeout(
        Duration::from_secs(5),
        list_sessions(&mut reader, &mut writer, &mut buf),
    )
    .await
    .expect("a query is answered while the turn runs");
    assert_eq!(sessions.len(), 1);

    let state_file = socket_path.with_extension("state");
    let left_behind = std::fs::read_to_string(&state_file).unwrap();
    assert!(left_behind.contains(&format!("{session_id}:turn")), "{left_behind}");

    go.notify_one();
    let (_, outcome) = collect_turn_events(&mut reader, &mut buf).await;
    assert_eq!(outcome, "completed: thought it over");
    let after = std::fs::read_to_string(&state_file).unwrap();
    assert!(after.contains(&session_id) && !after.contains(":turn"), "{after}");

    writer.write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap()).await.unwrap();
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), daemon).await.expect("stops").unwrap();
    assert!(!state_file.exists());
}

// UX audit S5 — a client that ends with `Disconnect` (the Studio's bridge
// always does) must leave the Sessions list; it used to return before the
// deregistration ran, so every closed Studio tab stayed "connected". The
// session also records which client opened it.
#[tokio::test]
async fn a_disconnected_session_leaves_the_sessions_list() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(&daemon_socket, agent, channel, daemon_shutdown)
            .await
            .expect("daemon must complete successfully");
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    // A "Studio tab": starts a web session.
    let (mut tab_reader, mut tab_writer, mut tab_buf) = connect_ready(&socket_path).await;
    let start = FrontendMessage::StartSession { role: None, frontend_type: Some(FrontendType::Web) };
    tab_writer.write_all(&encode_frame(&start).unwrap()).await.unwrap();
    let tab_session = loop {
        match decode_frame::<DaemonEnvelope>(&tab_buf) {
            Ok((DaemonEnvelope::SessionStarted { session_id }, consumed)) => {
                tab_buf.drain(..consumed);
                break session_id;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut tab_reader, &mut tab_buf).await,
            other => panic!("expected SessionStarted, got {other:?}"),
        }
    };

    // An observer connection (no session of its own) sees it, with its client.
    let (mut obs_reader, mut obs_writer, mut obs_buf) = connect_ready(&socket_path).await;
    let listed = list_sessions(&mut obs_reader, &mut obs_writer, &mut obs_buf).await;
    assert_eq!(listed.len(), 1, "the tab's session must be listed: {listed:?}");
    assert_eq!(listed[0].session_id, tab_session);
    assert_eq!(listed[0].frontend, Some(FrontendType::Web), "the session must record its client");

    // The tab closes the way the Studio's bridge does: `Disconnect`, while
    // the socket itself is still open.
    tab_writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await
        .unwrap();

    let mut remaining = listed;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        remaining = list_sessions(&mut obs_reader, &mut obs_writer, &mut obs_buf).await;
        if remaining.is_empty() {
            break;
        }
    }
    assert!(remaining.is_empty(), "a disconnected session must leave the list: {remaining:?}");
    drop(tab_writer);
    drop(tab_reader);

    let _ = obs_writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Phase 47 Task 3 — Mission queries (ListMissions, GetMission)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn mission_queries_round_trip_over_ipc() {
    use aivyx_channel::daemon_server::{ChannelFactory, DaemonConfig, run_daemon};
    use aivyx_channel::mission::{self, MissionRecord};
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let daemon_socket = socket_path.clone();

    // Seed a mission in a real RedbStorage.
    let store_path = scratch.path.join("missions.redb");
    let storage: Arc<dyn Storage> = RedbStorage::open(
        StorageConfig::new(store_path),
        MasterKey::from_raw([9u8; 32]),
    )
    .await
    .expect("storage must open");
    let mission_handle = storage.domain(KeyDomain::Missions);

    let mission_id = format!("m-{}", uuid::Uuid::new_v4());
    let record = MissionRecord::new(
        mission_id.clone(),
        "default".into(),
        "phase-47 query test".into(),
    );
    mission::create_mission(&mission_handle, &record)
        .await
        .expect("create mission");

    // Spin up the daemon with the seeded mission store.
    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let daemon_agent = Arc::clone(&agent);
    let shutdown = CancellationToken::new();
    let daemon_shutdown = shutdown.clone();

    let factory: ChannelFactory = Arc::new(move |_| {
        let ch: Arc<dyn ChannelContext + Send + Sync> =
            Arc::new(LocalChannel::new("mq-test", Vec::<u8>::new()));
        ch
    });

    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
            notify_dispatcher: None,
            default_notify_target: None,
            notify_targets: Vec::new(),
            mission_store: Some(mission_handle),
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: None,
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");

    // Task 7 final review — lock in the precondition the whole
    // stage-then-rename socket-bind fix depends on: `run_daemon` really
    // does call `create_dir_all_0700` on the socket's parent before
    // binding, not just in a unit test of that helper in isolation.
    // `ScratchDir::new()` creates this directory itself at the ambient
    // umask (see its own doc/history — that's the exact directory whose
    // pre-fix 0755 mode this crate's own concurrent test suite once
    // corrupted via a racy process-global umask bracket), so seeing
    // `0700` here after a real daemon has started proves the daemon's
    // own startup path tightens it, not merely that the helper can.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&scratch.path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o700,
            "daemon startup must tighten its socket's parent dir to 0700"
        );
    }

    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    // Consume DaemonReady.
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    // --- ListMissions ---
    let q = FrontendMessage::Query {
        id: "list-1".into(),
        payload: QueryPayload::ListMissions,
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let (rid, missions) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListMissions { missions } => break (id, missions),
                    QueryResponsePayload::QueryError { code, message } => {
                        panic!("unexpected QueryError ({code}): {message}");
                    }
                    other => panic!("expected ListMissions, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };

    assert_eq!(rid, "list-1");
    assert_eq!(missions.len(), 1, "expected exactly one mission");
    let summary = &missions[0];
    assert_eq!(summary.mission_id, mission_id);
    assert_eq!(summary.role_name, "default");
    assert_eq!(summary.description, "phase-47 query test");
    assert_eq!(summary.state, "Created");
    assert!(!summary.has_pending_gate);

    // --- GetMission (existing) ---
    let q = FrontendMessage::Query {
        id: "get-1".into(),
        payload: QueryPayload::GetMission {
            mission_id: mission_id.clone(),
        },
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let (rid, detail): (String, Option<MissionDetail>) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::GetMission { mission } => break (id, mission),
                    QueryResponsePayload::QueryError { code, message } => {
                        panic!("unexpected QueryError ({code}): {message}");
                    }
                    other => panic!("expected GetMission, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };

    assert_eq!(rid, "get-1");
    let detail = detail.expect("mission must be Some(_)");
    assert_eq!(detail.mission_id, mission_id);
    assert_eq!(detail.state, "Created");
    assert!(detail.gates.is_empty());

    // --- GetMission (missing) ---
    let q = FrontendMessage::Query {
        id: "get-2".into(),
        payload: QueryPayload::GetMission {
            mission_id: "does-not-exist".into(),
        },
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let (rid, detail): (String, Option<MissionDetail>) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::GetMission { mission } => break (id, mission),
                    other => panic!("expected GetMission, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert_eq!(rid, "get-2");
    assert!(detail.is_none(), "missing mission must be None, not error");

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[tokio::test]
async fn mission_queries_without_store_return_query_error() {
    // No mission_store configured — daemon must respond with QueryError,
    // not crash, not hang.
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let channel = Arc::new(LocalChannel::new("mq-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    let q = FrontendMessage::Query {
        id: "no-store".into(),
        payload: QueryPayload::ListMissions,
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let code = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::QueryError { code, .. } => break code,
                    other => panic!("expected QueryError, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert_eq!(code, "no_mission_store");

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

/// Chapter L (L.5) — a daemon with no team-mission service answers the team
/// queries with `QueryError { code: "no_team_missions" }` over the wire (the
/// new IPC variants encode/dispatch; no crash, no hang).
#[tokio::test]
async fn team_queries_without_service_return_query_error() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let channel = Arc::new(LocalChannel::new("tm-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    // Each of the four team queries must come back as the same QueryError.
    for (id, payload) in [
        ("tm-list", QueryPayload::TeamMissionList),
        (
            "tm-goal",
            QueryPayload::TeamRunGoal {
                goal: "close the kitchen".into(),
                config: None,
            },
        ),
        (
            "tm-status",
            QueryPayload::TeamMissionStatus {
                mission_id: "x".into(),
            },
        ),
        (
            "tm-resolve",
            QueryPayload::ResolveTeamGate {
                mission_id: "x".into(),
                step: "g".into(),
                approve: true,
            },
        ),
    ] {
        let q = FrontendMessage::Query {
            id: id.into(),
            payload,
        };
        writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

        let code = loop {
            match decode_frame::<DaemonEnvelope>(&buf) {
                Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                    buf.drain(..consumed);
                    match payload {
                        QueryResponsePayload::QueryError { code, .. } => break code,
                        other => panic!("expected QueryError, got {other:?}"),
                    }
                }
                Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                other => panic!("expected QueryResponse, got {other:?}"),
            }
        };
        assert_eq!(code, "no_team_missions", "query {id}");
    }

    // Supervised batching — with no area supervised, the parked-step queries
    // are answered by the connection loop with a clear error.
    for (id, payload) in [
        ("parked-list", QueryPayload::GetParkedSteps),
        ("parked-resolve", QueryPayload::ResolveParkedStep { id: "x".into(), approve: true }),
    ] {
        let q = FrontendMessage::Query { id: id.into(), payload };
        writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();
        let code = loop {
            match decode_frame::<DaemonEnvelope>(&buf) {
                Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                    buf.drain(..consumed);
                    match payload {
                        QueryResponsePayload::QueryError { code, .. } => break code,
                        other => panic!("expected QueryError, got {other:?}"),
                    }
                }
                Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                other => panic!("expected QueryResponse, got {other:?}"),
            }
        };
        assert_eq!(code, "parked_steps_unavailable", "query {id}");
    }

    // A20 — with no board service, the board queries say so.
    for (id, payload) in [
        ("board-snapshot", QueryPayload::BoardSnapshot),
        ("board-task", QueryPayload::BoardTask { task_id: "t-x".into() }),
        ("board-approve", QueryPayload::BoardApprove { task_id: "t-x".into() }),
        ("board-agents", QueryPayload::BoardAgents),
        ("board-workspaces", QueryPayload::BoardWorkspaces),
        (
            "board-add-workspace",
            QueryPayload::BoardAddWorkspace { name: "proj".into(), path: "/tmp".into() },
        ),
        ("board-remove-workspace", QueryPayload::BoardRemoveWorkspace { name: "proj".into() }),
        ("board-wake-agent", QueryPayload::BoardWakeAgent { name: "ana".into() }),
        ("board-remove-agent", QueryPayload::BoardRemoveAgent { name: "ana".into() }),
        (
            "board-create-agent",
            QueryPayload::BoardCreateAgent { agent: Default::default() },
        ),
        (
            "board-edit-agent",
            QueryPayload::BoardEditAgent { name: "ana".into(), agent: Default::default() },
        ),
        ("board-pause-agent", QueryPayload::BoardPauseAgent { name: "ana".into() }),
        ("board-resume-agent", QueryPayload::BoardResumeAgent { name: "ana".into() }),
    ] {
        let q = FrontendMessage::Query { id: id.into(), payload };
        writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();
        let code = loop {
            match decode_frame::<DaemonEnvelope>(&buf) {
                Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                    buf.drain(..consumed);
                    match payload {
                        QueryResponsePayload::QueryError { code, .. } => break code,
                        other => panic!("expected QueryError, got {other:?}"),
                    }
                }
                Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                other => panic!("expected QueryResponse, got {other:?}"),
            }
        };
        assert_eq!(code, "board_unavailable", "query {id}");
    }

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Phase 47 Task 4 — Audit queries (ListAuditEntries, VerifyAuditChain)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn audit_queries_round_trip_over_ipc() {
    use aivyx_audit::{AuditEvent, AuditWriter, PersistentAuditLog, TrustTierSummary};
    use aivyx_capability::TrustTier;
    use aivyx_channel::daemon_server::{ChannelFactory, DaemonConfig, run_daemon};
    use aivyx_core::{ChannelPlatform, SessionId, TurnId};
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{RedbStorage, Storage, StorageConfig};

    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let daemon_socket = socket_path.clone();

    // Open storage + persistent audit log; seed two events.
    let store_path = scratch.path.join("audit.redb");
    let storage: Arc<dyn Storage> = RedbStorage::open(
        StorageConfig::new(store_path),
        MasterKey::from_raw([5u8; 32]),
    )
    .await
    .expect("storage open");
    let audit_key: [u8; 32] = [42u8; 32];
    let audit_log = PersistentAuditLog::open(Arc::clone(&storage), audit_key)
        .await
        .expect("audit log open");
    let audit_log = Arc::new(audit_log);

    audit_log
        .append(AuditEvent::TurnStarted {
            turn_id: TurnId::new(),
            session_id: SessionId::new(),
            channel: ChannelPlatform::Local,
            trust_tier: TrustTierSummary::from(TrustTier::Trusted),
            effective_capabilities: CapabilitySet::empty(),
        })
        .expect("append TurnStarted");
    audit_log
        .append(AuditEvent::TurnEnded {
            turn_id: TurnId::new(),
            outcome: aivyx_core::TurnOutcomeSummary::Completed,
            tool_calls_made: 0,
            duration: Duration::from_millis(10),
            usage: aivyx_core::TokenUsage::default(),
        })
        .expect("append TurnEnded");

    // Spin up the daemon with audit_log threaded in.
    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let daemon_agent = Arc::clone(&agent);
    let shutdown = CancellationToken::new();
    let daemon_shutdown = shutdown.clone();

    let factory: ChannelFactory = Arc::new(move |_| {
        let ch: Arc<dyn ChannelContext + Send + Sync> =
            Arc::new(LocalChannel::new("audit-test", Vec::<u8>::new()));
        ch
    });

    let daemon_audit = Arc::clone(&audit_log);
    let daemon_handle = tokio::spawn(async move {
        run_daemon(DaemonConfig {
            socket_path: daemon_socket,
            agent: daemon_agent,
            channel_factory: factory,
            shutdown: daemon_shutdown,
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
            memory: None,
            memory_ttl_secs: None,
            audit_log: Some(daemon_audit),
            profile: Arc::new(Profile::default()),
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
            playbooks: None,
            playbook_calls: None,
            notes_catalog: Default::default(),
            gate_policy: aivyx_core::GatePolicy::default(),
            confine_options: None,
            workspace_journaling_interval: None,
            pricing: Default::default(),
            config_toml_path: None,
            role_override: None,
            team_config_write_path: None,
            seed_draft_llm: None,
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
        })
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    // Consume DaemonReady.
    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    // --- ListAuditEntries (from_seq=0, limit=100) ---
    let q = FrontendMessage::Query {
        id: "audit-list".into(),
        payload: QueryPayload::ListAuditEntries {
            from_seq: 0,
            limit: 100,
        },
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let (rid, entries, total_len) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { id, payload }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListAuditEntries { entries, total_len } => {
                        break (id, entries, total_len);
                    }
                    QueryResponsePayload::QueryError { code, message } => {
                        panic!("unexpected QueryError ({code}): {message}");
                    }
                    other => panic!("expected ListAuditEntries, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert_eq!(rid, "audit-list");
    assert_eq!(total_len, 2);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].seq, 0);
    assert_eq!(entries[0].event_type, "TurnStarted");
    assert_eq!(entries[1].seq, 1);
    assert_eq!(entries[1].event_type, "TurnEnded");
    assert_eq!(entries[0].mac_hex.len(), 64, "mac must be 32 bytes hex");

    // --- ListAuditEntries (from_seq=1, limit=10) — short read ---
    let q = FrontendMessage::Query {
        id: "audit-page2".into(),
        payload: QueryPayload::ListAuditEntries {
            from_seq: 1,
            limit: 10,
        },
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let entries = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::ListAuditEntries { entries, .. } => break entries,
                    other => panic!("expected ListAuditEntries, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].seq, 1);

    // --- VerifyAuditChain — must report ok=true, 2 entries ---
    let q = FrontendMessage::Query {
        id: "audit-verify".into(),
        payload: QueryPayload::VerifyAuditChain,
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let (ok, entries_verified, error) = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::VerifyAuditChain {
                        ok,
                        entries_verified,
                        error,
                    } => {
                        break (ok, entries_verified, error);
                    }
                    other => panic!("expected VerifyAuditChain, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert!(ok, "chain must verify");
    assert_eq!(entries_verified, 2);
    assert!(error.is_none());

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

#[tokio::test]
async fn audit_queries_without_log_return_query_error() {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();

    let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
    });
    let channel = Arc::new(LocalChannel::new("audit-test", Vec::<u8>::new()));
    let shutdown = CancellationToken::new();

    let daemon_socket = socket_path.clone();
    let daemon_agent = Arc::clone(&agent);
    let daemon_channel = Arc::clone(&channel);
    let daemon_shutdown = shutdown.clone();
    let daemon_handle = tokio::spawn(async move {
        run_daemon_compat(
            &daemon_socket,
            daemon_agent,
            daemon_channel,
            daemon_shutdown,
        )
        .await
        .expect("daemon must complete successfully");
    });

    tokio::time::sleep(Duration::from_millis(50)).await;

    let stream = UnixStream::connect(&socket_path).await.expect("connect");
    let (mut reader, mut writer) = stream.into_split();
    let mut buf: Vec<u8> = Vec::new();

    loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                buf.drain(..consumed);
                break;
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected DaemonReady, got {other:?}"),
        }
    }

    let q = FrontendMessage::Query {
        id: "no-audit".into(),
        payload: QueryPayload::ListAuditEntries {
            from_seq: 0,
            limit: 50,
        },
    };
    writer.write_all(&encode_frame(&q).unwrap()).await.unwrap();

    let code = loop {
        match decode_frame::<DaemonEnvelope>(&buf) {
            Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                buf.drain(..consumed);
                match payload {
                    QueryResponsePayload::QueryError { code, .. } => break code,
                    other => panic!("expected QueryError, got {other:?}"),
                }
            }
            Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
            other => panic!("expected QueryResponse, got {other:?}"),
        }
    };
    assert_eq!(code, "no_audit_log");

    let _ = writer
        .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
        .await;
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_handle).await;
}

// ---------------------------------------------------------------------------
// Model routing Part 3b (A15) — `/allow-shared` is a command, not a turn.
// ---------------------------------------------------------------------------

/// Counts its turns; answers like `FakeStreamingAgent` otherwise.
struct CountingAgent {
    id: AgentId,
    caps: CapabilitySet,
    turns: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Agent for CountingAgent {
    fn id(&self) -> AgentId {
        self.id
    }

    fn capabilities(&self) -> &CapabilitySet {
        &self.caps
    }

    async fn turn(&self, _message: Message, _channel: &dyn ChannelContext) -> TurnOutcome {
        self.turns.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        TurnOutcome::Completed {
            final_message: "a real turn".into(),
            tool_calls_made: 0,
            duration: Duration::from_millis(1),
        }
    }
}

/// Sends `command` (`/allow-shared` or its alias `/allow-cloud`) over a
/// real daemon socket whose session channel is `channel`; returns the
/// reply, how many agent turns ran, and whether consent was recorded for
/// the conversation.
async fn allow_shared_over<C: ChannelContext + Send + Sync + 'static>(
    channel: Arc<C>,
    command: &str,
) -> (String, usize, bool) {
    let scratch = ScratchDir::new();
    let socket_path = scratch.socket_path();
    let turns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let agent: Arc<dyn Agent> = Arc::new(CountingAgent {
        id: AgentId::new(),
        caps: CapabilitySet::empty(),
        turns: Arc::clone(&turns),
    });
    let storage = aivyx_storage::RedbStorage::open(
        aivyx_storage::StorageConfig::new(scratch.path.join("store.redb")),
        aivyx_crypto::MasterKey::from_raw([3; 32]),
    )
    .await
    .expect("storage opens");
    let guard = Arc::new(aivyx_channel::routing_guard::RoutingGuard::new(storage));

    let daemon_socket = socket_path.clone();
    let daemon_guard = Arc::clone(&guard);
    let daemon_handle = tokio::spawn(async move {
        aivyx_channel::daemon_server::run_poc_daemon_with_routing_guard(
            &daemon_socket,
            agent,
            channel,
            daemon_guard,
        )
        .await
        .expect("daemon must complete successfully");
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let result = run_poc_client(&socket_path, None, command.to_string())
        .await
        .expect("client must complete successfully");
    daemon_handle.await.expect("daemon task");

    assert!(result.events.is_empty(), "{:?}", result.events);
    let session = aivyx_core::SessionId(result.session_id.parse().expect("uuid")).to_string();
    (
        result.outcome,
        turns.load(std::sync::atomic::Ordering::SeqCst),
        guard.consented(&session),
    )
}

#[tokio::test]
async fn allow_shared_records_consent_without_running_a_turn() {
    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let (outcome, turns, consented) = allow_shared_over(channel, "/allow-shared").await;
    assert!(outcome.contains("Escalation to a less-trusted endpoint allowed"), "{outcome}");
    assert!(!outcome.contains("/allow-cloud"), "{outcome}");
    assert_eq!(turns, 0);
    assert!(consented);
}

/// 2.1 — the 2.0 spelling still grants consent, and its reply starts with
/// the rename note on its own line.
#[tokio::test]
async fn allow_cloud_alias_grants_consent_and_names_the_new_command() {
    let channel = Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()));
    let (outcome, turns, consented) = allow_shared_over(channel, "/allow-cloud").await;
    assert!(
        outcome.starts_with("completed: /allow-cloud is now /allow-shared.\nEscalation to a less-trusted endpoint allowed"),
        "{outcome}"
    );
    assert_eq!(turns, 0);
    assert!(consented);
}

/// A remote bot channel with no sender allowlist.
struct UntrustedChannel(aivyx_core::SessionId);

#[async_trait]
impl ChannelContext for UntrustedChannel {
    fn channel_name(&self) -> &str {
        "untrusted-test"
    }
    fn platform(&self) -> aivyx_core::ChannelPlatform {
        aivyx_core::ChannelPlatform::Telegram
    }
    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        aivyx_capability::TrustTier::Untrusted
    }
    fn session_id(&self) -> aivyx_core::SessionId {
        self.0
    }
    async fn stream_event(
        &self,
        _event: StreamEvent<'_>,
    ) -> Result<(), aivyx_core::ChannelError> {
        Ok(())
    }
    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), aivyx_core::ChannelError> {
        Ok(())
    }
    fn cancellation_token(&self) -> CancellationToken {
        CancellationToken::new()
    }
}

#[tokio::test]
async fn allow_shared_from_an_untrusted_channel_grants_nothing() {
    let channel = Arc::new(UntrustedChannel(aivyx_core::SessionId::new()));
    let (outcome, turns, consented) = allow_shared_over(channel, "/allow-shared").await;
    assert!(
        outcome.contains("Only the operator can allow a less-trusted endpoint — from a trusted frontend"),
        "{outcome}"
    );
    assert_eq!(turns, 0, "the command still never reaches the agent");
    assert!(!consented);
}

// ---------------------------------------------------------------------------
// Routing visibility B1 — `ModelRouted`, `SharedConsentRequested`, and the
// `GetRoutingStatus` / `SetRoutingPin` queries.
// ---------------------------------------------------------------------------

mod routing_visibility {
    use super::*;
    use aivyx_llm::{
        ConsentRequest, EscalationGuard, LlmError, LlmMessage, LlmProvider, LlmRequest,
        LlmStepEnd, LlmStream, LlmStreamEvent, LlmUsage, ProviderFactory, RouteHint,
        RoutedProvider,
    };
    use aivyx_route::{
        Capability, EndpointRef, Locality, ModelKey, ModelProfile, Router, TaskKind,
        TaskOverrides, Tier,
    };

    /// Answers every call with an empty successful stream.
    struct OkProvider;

    #[async_trait]
    impl LlmProvider for OkProvider {
        async fn chat_stream(
            &self,
            _request: LlmRequest<'_>,
            _cancellation: &CancellationToken,
        ) -> Result<Box<dyn LlmStream>, LlmError> {
            Ok(Box::new(EmptyStream))
        }
    }

    struct EmptyStream;

    #[async_trait]
    impl LlmStream for EmptyStream {
        async fn next_event(&mut self) -> Result<Option<LlmStreamEvent>, LlmError> {
            Ok(None)
        }
        async fn finish(self: Box<Self>) -> Result<LlmStepEnd, LlmError> {
            Ok(LlmStepEnd::FinalMessage {
                text: String::new(),
                usage: LlmUsage::default(),
            })
        }
    }

    /// `small@default` (the configured model), `big@gpu`, and — when
    /// `ambiguous` — a second `big` on `cpu`.
    fn profiles(ambiguous: bool) -> Vec<ModelProfile> {
        let mut small = ModelProfile::new("small", EndpointRef::new("default"));
        small.tier = Tier::Small;
        small.capabilities.insert(Capability::Completion);
        let mut big = ModelProfile::new("big", EndpointRef::new("gpu"));
        big.tier = Tier::Large;
        big.capabilities
            .extend([Capability::Completion, Capability::Tools]);
        let mut out = vec![small, big];
        if ambiguous {
            let mut big_cpu = ModelProfile::new("big", EndpointRef::new("cpu"));
            big_cpu.tier = Tier::Medium;
            big_cpu.capabilities.insert(Capability::Completion);
            out.push(big_cpu);
        }
        out
    }

    fn routed_provider(ambiguous: bool) -> RoutedProvider {
        let factory: ProviderFactory =
            Box::new(|_: &EndpointRef| Ok(Arc::new(OkProvider) as Arc<dyn LlmProvider>));
        RoutedProvider::new(
            ModelKey {
                endpoint: EndpointRef::new("default"),
                id: "small".into(),
            },
            Arc::new(OkProvider),
            Router::new(profiles(ambiguous), TaskOverrides::default()),
            factory,
        )
    }

    /// `ask`-mode escalation sending every `chat` call to `claude@cloud`
    /// (the `tiers` trigger), consulting `guard`.
    fn escalating(guard: Arc<aivyx_channel::routing_guard::RoutingGuard>) -> RoutedProvider {
        let mut claude = ModelProfile::new("claude", EndpointRef::new("cloud"));
        claude.tier = Tier::Large;
        claude.capabilities.insert(Capability::Completion);
        claude.locality = Locality::Shared;
        routed_provider(false).with_escalation(aivyx_llm::EscalationSetup {
            router: Router::new(vec![claude], TaskOverrides::default()).with_allow_shared(true),
            mode: aivyx_llm::EscalationMode::Ask,
            no_local_candidate: false,
            tiers: vec![TaskKind::Chat],
            on_failure: false,
            guard: guard as Arc<dyn EscalationGuard>,
            observer: Arc::new(|_: &aivyx_llm::EscalationRecord| {}),
        })
    }

    /// Makes one routed `chat` call the way the planner does — tagged with
    /// the turn's session — and answers with the planner's own error
    /// framing on failure.
    struct RoutingAgent {
        id: AgentId,
        caps: CapabilitySet,
        routed: Arc<RoutedProvider>,
    }

    #[async_trait]
    impl Agent for RoutingAgent {
        fn id(&self) -> AgentId {
            self.id
        }
        fn capabilities(&self) -> &CapabilitySet {
            &self.caps
        }
        async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
            let messages = [LlmMessage::user_text("hi")];
            let request = LlmRequest {
                model: "small",
                system: None,
                messages: &messages,
                tools: &[],
                max_tokens: 8,
                temperature: None,
                id_slot: None,
                slot_hint: None,
                no_thinking: false,
                route: Some(RouteHint {
                    task: TaskKind::Chat,
                    session: Some(channel.session_id().to_string()),
                    estimated_prompt_tokens: 12_578,
                }),
            };
            let final_message = match self
                .routed
                .chat_stream(request, &CancellationToken::new())
                .await
            {
                Ok(stream) => match stream.finish().await {
                    Ok(_) => "a routed answer".to_string(),
                    Err(e) => format!("LLM error: {e}"),
                },
                Err(e) => format!("LLM error: {e}"),
            };
            TurnOutcome::Completed {
                final_message,
                tool_calls_made: 0,
                duration: Duration::from_millis(1),
            }
        }
    }

    /// A channel at a chosen trust tier.
    struct TierChannel(aivyx_core::SessionId, aivyx_capability::TrustTier);

    #[async_trait]
    impl ChannelContext for TierChannel {
        fn channel_name(&self) -> &str {
            "tier-test"
        }
        fn platform(&self) -> aivyx_core::ChannelPlatform {
            aivyx_core::ChannelPlatform::Telegram
        }
        fn trust_tier(&self) -> aivyx_capability::TrustTier {
            self.1
        }
        fn session_id(&self) -> aivyx_core::SessionId {
            self.0
        }
        async fn stream_event(
            &self,
            _event: StreamEvent<'_>,
        ) -> Result<(), aivyx_core::ChannelError> {
            Ok(())
        }
        async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), aivyx_core::ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> CancellationToken {
            CancellationToken::new()
        }
    }

    async fn guard(scratch: &ScratchDir) -> Arc<aivyx_channel::routing_guard::RoutingGuard> {
        let storage = aivyx_storage::RedbStorage::open(
            aivyx_storage::StorageConfig::new(scratch.path.join("store.redb")),
            aivyx_crypto::MasterKey::from_raw([3; 32]),
        )
        .await
        .expect("storage opens");
        Arc::new(aivyx_channel::routing_guard::RoutingGuard::new(storage))
    }

    /// A raw connection with one started session.
    struct Conn {
        reader: tokio::net::unix::OwnedReadHalf,
        writer: tokio::net::unix::OwnedWriteHalf,
        buf: Vec<u8>,
        sid: String,
    }

    impl Conn {
        async fn open(socket_path: &std::path::Path) -> Conn {
            let stream = UnixStream::connect(socket_path).await.expect("connect");
            let (mut reader, mut writer) = stream.into_split();
            let mut buf = Vec::new();
            loop {
                match decode_frame::<DaemonEnvelope>(&buf) {
                    Ok((DaemonEnvelope::DaemonReady { .. }, consumed)) => {
                        buf.drain(..consumed);
                        break;
                    }
                    Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                    other => panic!("expected DaemonReady, got {other:?}"),
                }
            }
            let frame = encode_frame(&FrontendMessage::StartSession {
                role: None,
                frontend_type: None,
            })
            .unwrap();
            writer.write_all(&frame).await.unwrap();
            let sid = loop {
                match decode_frame::<DaemonEnvelope>(&buf) {
                    Ok((DaemonEnvelope::SessionStarted { session_id }, consumed)) => {
                        buf.drain(..consumed);
                        break session_id;
                    }
                    Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                    other => panic!("expected SessionStarted, got {other:?}"),
                }
            };
            Conn {
                reader,
                writer,
                buf,
                sid,
            }
        }

        async fn submit(&mut self, text: &str) -> (Vec<StreamEventPayload>, String) {
            let frame = encode_frame(&FrontendMessage::SubmitInput {
                session_id: self.sid.clone(),
                text: text.to_string(),
                mission_id: None,
                attachments: Vec::new(),
                headless: false,
            })
            .unwrap();
            self.writer.write_all(&frame).await.unwrap();
            collect_turn_events(&mut self.reader, &mut self.buf).await
        }

        async fn query(&mut self, payload: QueryPayload) -> QueryResponsePayload {
            let frame = encode_frame(&FrontendMessage::Query {
                id: "q".into(),
                payload,
            })
            .unwrap();
            self.writer.write_all(&frame).await.unwrap();
            loop {
                match decode_frame::<DaemonEnvelope>(&self.buf) {
                    Ok((DaemonEnvelope::QueryResponse { payload, .. }, consumed)) => {
                        self.buf.drain(..consumed);
                        return payload;
                    }
                    Err(FrameError::IncompleteBuf) => {
                        read_more(&mut self.reader, &mut self.buf).await
                    }
                    other => panic!("expected QueryResponse, got {other:?}"),
                }
            }
        }

        async fn close(mut self) {
            let frame = encode_frame(&FrontendMessage::Disconnect).unwrap();
            let _ = self.writer.write_all(&frame).await;
        }
    }

    /// Runs a single-connection daemon over `channel` with the given routing
    /// pieces; returns the scratch dir (keep it alive), the connection and
    /// the daemon task.
    async fn start<C: ChannelContext + Send + Sync + 'static>(
        scratch: &ScratchDir,
        agent: Arc<dyn Agent>,
        channel: Arc<C>,
        guard: Option<Arc<aivyx_channel::routing_guard::RoutingGuard>>,
        routed: Option<Arc<RoutedProvider>>,
    ) -> (Conn, tokio::task::JoinHandle<()>) {
        let socket_path = scratch.socket_path();
        let daemon_socket = socket_path.clone();
        let handle = tokio::spawn(async move {
            aivyx_channel::daemon_server::run_poc_daemon_with_routing(
                &daemon_socket,
                agent,
                channel,
                guard,
                routed,
            )
            .await
            .expect("daemon must complete successfully");
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        (Conn::open(&socket_path).await, handle)
    }

    fn routing_agent(routed: &Arc<RoutedProvider>) -> Arc<dyn Agent> {
        Arc::new(RoutingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
            routed: Arc::clone(routed),
        })
    }

    fn local_channel() -> Arc<LocalChannel<Vec<u8>>> {
        Arc::new(LocalChannel::new("daemon-test", Vec::<u8>::new()))
    }

    #[tokio::test]
    async fn a_routed_turn_sends_model_routed_just_before_turn_complete() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        let (events, outcome) = conn.submit("hi").await;
        assert_eq!(outcome, "completed: a routed answer");
        let record = routed.router().last_decision(&conn.sid).expect("routed");
        assert_eq!(
            events.last(),
            Some(&StreamEventPayload::ModelRouted {
                model: record.model.to_string(),
                task: "chat".into(),
                reason: record.reason.clone(),
            }),
            "{events:?}"
        );
        assert!(!record.reason.is_empty());
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn no_model_routed_when_routing_is_off_or_nothing_was_routed() {
        // Routing off.
        let scratch = ScratchDir::new();
        let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let (mut conn, handle) = start(&scratch, agent, local_channel(), None, None).await;
        let (events, _) = conn.submit("hi").await;
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, StreamEventPayload::ModelRouted { .. })),
            "{events:?}"
        );
        conn.close().await;
        handle.await.unwrap();

        // Routing on, but this conversation made no routed call.
        let scratch = ScratchDir::new();
        let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let routed = Arc::new(routed_provider(false));
        let (mut conn, handle) =
            start(&scratch, agent, local_channel(), None, Some(routed)).await;
        let (events, _) = conn.submit("hi").await;
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, StreamEventPayload::ModelRouted { .. })),
            "{events:?}"
        );
        conn.close().await;
        handle.await.unwrap();
    }

    /// Audit P11: a connection on an Untrusted channel can't resolve a
    /// mission gate (the refusal comes before the mission is even looked up).
    #[tokio::test]
    async fn an_untrusted_channel_cannot_resolve_a_gate() {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let routed = Arc::new(escalating(Arc::clone(&guard)));
        let channel = Arc::new(TierChannel(
            aivyx_core::SessionId::new(),
            aivyx_capability::TrustTier::Untrusted,
        ));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            channel,
            Some(Arc::clone(&guard)),
            Some(routed),
        )
        .await;
        let frame = encode_frame(&FrontendMessage::ResolveGate {
            mission_id: "m-1".into(),
            gate_id: "g-1".into(),
            approved: true,
        })
        .unwrap();
        conn.writer.write_all(&frame).await.unwrap();
        loop {
            match decode_frame::<DaemonEnvelope>(&conn.buf) {
                Ok((DaemonEnvelope::Error { code, .. }, _)) => {
                    assert_eq!(code, "gate_requires_trust");
                    break;
                }
                Err(FrameError::IncompleteBuf) => read_more(&mut conn.reader, &mut conn.buf).await,
                other => panic!("expected the refusal, got {other:?}"),
            }
        }
        conn.close().await;
        handle.await.unwrap();
    }

    /// Audit P11: a connection that never started a session (no channel) is
    /// refused too, not waved through.
    #[tokio::test]
    async fn resolving_a_gate_before_a_session_starts_is_refused() {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let routed = Arc::new(escalating(Arc::clone(&guard)));
        let channel = Arc::new(TierChannel(
            aivyx_core::SessionId::new(),
            aivyx_capability::TrustTier::Trusted,
        ));
        let socket = scratch.socket_path();
        let (agent, ch) = (routing_agent(&routed), channel);
        let daemon_socket = socket.clone();
        let handle = tokio::spawn(async move {
            aivyx_channel::daemon_server::run_poc_daemon_with_routing(
                &daemon_socket, agent, ch, None, None,
            )
            .await
            .expect("daemon completes");
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stream = UnixStream::connect(&socket).await.expect("connect");
        let (mut reader, mut writer) = stream.into_split();
        let mut buf = Vec::new();
        let frame = encode_frame(&FrontendMessage::ResolveGate {
            mission_id: "m-1".into(),
            gate_id: "g-1".into(),
            approved: true,
        })
        .unwrap();
        writer.write_all(&frame).await.unwrap();
        let mut refused = false;
        for _ in 0..10 {
            match decode_frame::<DaemonEnvelope>(&buf) {
                Ok((DaemonEnvelope::DaemonReady { .. }, n)) => {
                    buf.drain(..n);
                }
                Ok((DaemonEnvelope::Error { code, .. }, _)) => {
                    assert_eq!(code, "gate_requires_trust");
                    refused = true;
                    break;
                }
                Err(FrameError::IncompleteBuf) => read_more(&mut reader, &mut buf).await,
                other => panic!("expected the refusal, got {other:?}"),
            }
        }
        assert!(refused);
        let _ = writer
            .write_all(&encode_frame(&FrontendMessage::Disconnect).unwrap())
            .await;
        handle.await.unwrap();
    }

    /// One consent-stopping turn over a channel at `tier`; returns its
    /// events and outcome.
    async fn consent_turn(tier: aivyx_capability::TrustTier) -> (Vec<StreamEventPayload>, String) {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let routed = Arc::new(escalating(Arc::clone(&guard)));
        let channel = Arc::new(TierChannel(aivyx_core::SessionId::new(), tier));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            channel,
            Some(Arc::clone(&guard)),
            Some(routed),
        )
        .await;
        let out = conn.submit("hi").await;
        assert_eq!(
            guard.take_consent_request(&conn.sid),
            None,
            "the daemon took the request"
        );
        conn.close().await;
        handle.await.unwrap();
        out
    }

    fn request() -> ConsentRequest {
        ConsentRequest {
            model: "claude".into(),
            endpoint: "cloud".into(),
            trigger: "tier".into(),
            estimated_tokens: 12_578,
        }
    }

    #[tokio::test]
    async fn a_consent_stop_on_a_trusted_channel_offers_allow_shared() {
        let (events, outcome) = consent_turn(aivyx_capability::TrustTier::Trusted).await;
        assert!(
            events.contains(&StreamEventPayload::SharedConsentRequested {
                model: "claude".into(),
                endpoint: "cloud".into(),
                why: "this kind of request is set to use a less-trusted endpoint".into(),
                estimated_tokens: 12_578,
                can_allow_here: true,
            }),
            "{events:?}"
        );
        assert_eq!(
            outcome,
            format!("completed: {}", aivyx_llm::consent_text(&request(), true))
        );
        assert!(outcome.contains("Send /allow-shared"), "{outcome}");
        assert!(outcome.contains("12,578"), "{outcome}");
        assert!(!outcome.contains("LLM error"), "{outcome}");
    }

    #[tokio::test]
    async fn a_consent_stop_on_a_semi_trusted_channel_names_the_operator() {
        let (events, outcome) = consent_turn(aivyx_capability::TrustTier::SemiTrusted).await;
        assert!(
            events.contains(&StreamEventPayload::SharedConsentRequested {
                model: "claude".into(),
                endpoint: "cloud".into(),
                why: "this kind of request is set to use a less-trusted endpoint".into(),
                estimated_tokens: 12_578,
                can_allow_here: false,
            }),
            "{events:?}"
        );
        assert_eq!(
            outcome,
            format!("completed: {}", aivyx_llm::consent_text(&request(), false))
        );
        assert!(outcome.contains("Only the operator can allow"), "{outcome}");
        assert!(!outcome.contains("Send /allow-shared"), "{outcome}");
        assert!(!outcome.contains("LLM error"), "{outcome}");
    }

    /// Notes a consent request on the guard mid-turn (as a routed side
    /// call would) but answers normally.
    struct SideCallConsentAgent {
        id: AgentId,
        caps: CapabilitySet,
        guard: Arc<aivyx_channel::routing_guard::RoutingGuard>,
    }

    #[async_trait]
    impl Agent for SideCallConsentAgent {
        fn id(&self) -> AgentId {
            self.id
        }
        fn capabilities(&self) -> &CapabilitySet {
            &self.caps
        }
        async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
            self.guard
                .note_consent_requested(&channel.session_id().to_string(), &request());
            TurnOutcome::Completed {
                final_message: "a real answer".into(),
                tool_calls_made: 0,
                duration: Duration::from_millis(1),
            }
        }
    }

    #[tokio::test]
    async fn a_side_calls_consent_request_never_replaces_a_real_answer() {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let agent: Arc<dyn Agent> = Arc::new(SideCallConsentAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
            guard: Arc::clone(&guard),
        });
        let (mut conn, handle) =
            start(&scratch, agent, local_channel(), Some(Arc::clone(&guard)), None).await;
        let (events, outcome) = conn.submit("hi").await;
        assert_eq!(outcome, "completed: a real answer");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, StreamEventPayload::SharedConsentRequested { .. })),
            "{events:?}"
        );
        assert_eq!(guard.take_consent_request(&conn.sid), None, "still taken");
        conn.close().await;
        handle.await.unwrap();
    }

    /// Answers with the consent text for `request()` without noting it —
    /// so a request shown for this turn can only be a leftover.
    struct EchoesAStaleLeadAgent {
        id: AgentId,
        caps: CapabilitySet,
    }

    #[async_trait]
    impl Agent for EchoesAStaleLeadAgent {
        fn id(&self) -> AgentId {
            self.id
        }
        fn capabilities(&self) -> &CapabilitySet {
            &self.caps
        }
        async fn turn(&self, _message: Message, _channel: &dyn ChannelContext) -> TurnOutcome {
            TurnOutcome::Completed {
                final_message: format!("LLM error: {}", aivyx_llm::consent_lead(&request())),
                tool_calls_made: 0,
                duration: Duration::from_millis(1),
            }
        }
    }

    #[tokio::test]
    async fn a_consent_request_left_from_an_earlier_turn_is_never_shown_on_a_later_one() {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let agent: Arc<dyn Agent> = Arc::new(EchoesAStaleLeadAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let (mut conn, handle) =
            start(&scratch, agent, local_channel(), Some(Arc::clone(&guard)), None).await;
        // Left over between turns (e.g. by a background call on this
        // conversation after the previous turn's take).
        guard.note_consent_requested(&conn.sid, &request());
        let (events, outcome) = conn.submit("hi").await;
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, StreamEventPayload::SharedConsentRequested { .. })),
            "{events:?}"
        );
        assert!(outcome.starts_with("completed: LLM error:"), "{outcome}");
        conn.close().await;
        handle.await.unwrap();
    }

    // ---- queries ----

    #[tokio::test]
    async fn get_routing_status_with_routing_off_is_disabled_not_an_error() {
        let scratch = ScratchDir::new();
        let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let (mut conn, handle) = start(&scratch, agent, local_channel(), None, None).await;
        let sid = conn.sid.clone();
        // Routing off is never an error — not even for a malformed id.
        for session_id in [None, Some(sid), Some("not-a-session".to_string())] {
            assert_eq!(
                conn.query(QueryPayload::GetRoutingStatus { session_id }).await,
                QueryResponsePayload::RoutingStatus(
                    aivyx_channel::daemon_ipc::RoutingStatusView::disabled()
                )
            );
        }
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn get_routing_status_with_routing_on_reports_candidates_and_the_conversation() {
        let scratch = ScratchDir::new();
        let guard = guard(&scratch).await;
        let routed = Arc::new(escalating(Arc::clone(&guard)));
        let plain = Arc::new(routed_provider(false));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&plain),
            local_channel(),
            Some(Arc::clone(&guard)),
            Some(Arc::clone(&routed)),
        )
        .await;
        let sid = conn.sid.clone();
        routed.router().pin(
            &sid,
            ModelKey {
                endpoint: EndpointRef::new("gpu"),
                id: "big".into(),
            },
        );
        guard.allow(&sid);
        let QueryResponsePayload::RoutingStatus(view) = conn
            .query(QueryPayload::GetRoutingStatus {
                session_id: Some(sid.clone()),
            })
            .await
        else {
            panic!("expected RoutingStatus");
        };
        assert!(view.enabled);
        assert_eq!(view.default_model.as_deref(), Some("small@default"));
        let models: Vec<&str> = view.candidates.iter().map(|c| c.model.as_str()).collect();
        assert_eq!(models, ["small@default", "big@gpu"]);
        let big = &view.candidates[1];
        assert_eq!(big.tier, "large");
        assert_eq!(big.capabilities, ["completion", "tools"]);
        assert_eq!(big.availability, "available");
        assert_eq!(big.residency, None);
        assert_eq!(view.escalation_mode, "ask");
        assert!(!view.classifier_enabled);
        let session = view.session.expect("asked about a session");
        assert_eq!(session.session_id, sid);
        assert_eq!(session.pinned.as_deref(), Some("big@gpu"));
        assert_eq!(session.current_model.as_deref(), Some("big@gpu"));
        assert_eq!(session.last_model, None);
        assert_eq!(session.tainted, None);
        assert!(session.shared_allowed);

        // Without a session: no conversation block.
        let QueryResponsePayload::RoutingStatus(view) = conn
            .query(QueryPayload::GetRoutingStatus { session_id: None })
            .await
        else {
            panic!("expected RoutingStatus");
        };
        assert_eq!(view.session, None);
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn get_routing_status_reports_the_last_decision_after_a_routed_turn() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        conn.submit("hi").await;
        let sid = conn.sid.clone();
        let QueryResponsePayload::RoutingStatus(view) = conn
            .query(QueryPayload::GetRoutingStatus {
                session_id: Some(sid.clone()),
            })
            .await
        else {
            panic!("expected RoutingStatus");
        };
        let record = routed.router().last_decision(&sid).unwrap();
        let session = view.session.unwrap();
        assert_eq!(session.last_model, Some(record.model.to_string()));
        assert_eq!(session.last_reason, Some(record.reason));
        // Escalation isn't configured: its mode reads `off`.
        assert_eq!(view.escalation_mode, "off");
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn set_routing_pin_resolves_ids_like_aivyx_coder() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(true));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        let sid = conn.sid.clone();
        let pin = |model: Option<&str>| QueryPayload::SetRoutingPin {
            session_id: sid.clone(),
            model: model.map(str::to_string),
        };

        // A bare id served by exactly one endpoint.
        assert_eq!(
            conn.query(pin(Some("small"))).await,
            QueryResponsePayload::RoutingPinned {
                model: Some("small@default".into())
            }
        );
        assert_eq!(
            routed.router().pinned(&sid).map(|k| k.to_string()).as_deref(),
            Some("small@default")
        );

        // An ambiguous bare id: an error naming both, and the pin stays.
        match conn.query(pin(Some("big"))).await {
            QueryResponsePayload::QueryError { message, .. } => assert_eq!(
                message,
                "`big` is served by several endpoints (big@gpu, big@cpu) — use id@endpoint."
            ),
            other => panic!("expected QueryError, got {other:?}"),
        }
        // …which id@endpoint disambiguates.
        assert_eq!(
            conn.query(pin(Some("big@cpu"))).await,
            QueryResponsePayload::RoutingPinned {
                model: Some("big@cpu".into())
            }
        );

        // An unknown id.
        match conn.query(pin(Some("nope"))).await {
            QueryResponsePayload::QueryError { message, .. } => {
                assert_eq!(message, "No model `nope` — see /models.")
            }
            other => panic!("expected QueryError, got {other:?}"),
        }
        assert_eq!(
            routed.router().pinned(&sid).map(|k| k.to_string()).as_deref(),
            Some("big@cpu"),
            "a failed pin leaves the previous one"
        );

        // `None` unpins.
        assert_eq!(
            conn.query(pin(None)).await,
            QueryResponsePayload::RoutingPinned { model: None }
        );
        assert_eq!(routed.router().pinned(&sid), None);

        // A session id that isn't one.
        match conn
            .query(QueryPayload::SetRoutingPin {
                session_id: "not-a-session".into(),
                model: Some("small".into()),
            })
            .await
        {
            QueryResponsePayload::QueryError { code, .. } => assert_eq!(code, "invalid_session"),
            other => panic!("expected QueryError, got {other:?}"),
        }
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn set_routing_pin_with_routing_off_says_how_to_turn_it_on() {
        let scratch = ScratchDir::new();
        let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let (mut conn, handle) = start(&scratch, agent, local_channel(), None, None).await;
        let sid = conn.sid.clone();
        match conn
            .query(QueryPayload::SetRoutingPin {
                session_id: sid,
                model: Some("small".into()),
            })
            .await
        {
            QueryResponsePayload::QueryError { code, message } => {
                assert_eq!(code, "routing_disabled");
                assert_eq!(
                    message,
                    "Model routing commands are not available here — they need \
                     `[routing] enabled = true`."
                );
            }
            other => panic!("expected QueryError, got {other:?}"),
        }
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn set_routing_pin_rejects_an_unknown_session() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        // A well-formed session id the daemon never started (no
        // `StartSession` for it) — final review's flaw for Task 2's
        // `SetRoutingPin`: it must not create pin state for a session the
        // daemon doesn't know about.
        let unknown = aivyx_core::SessionId::new().to_string();
        match conn
            .query(QueryPayload::SetRoutingPin {
                session_id: unknown.clone(),
                model: Some("small".into()),
            })
            .await
        {
            QueryResponsePayload::QueryError { code, .. } => assert_eq!(code, "unknown_session"),
            other => panic!("expected QueryError, got {other:?}"),
        }
        assert_eq!(routed.router().pinned(&unknown), None, "no pin state created");
        conn.close().await;
        handle.await.unwrap();
    }

    // ---------------------------------------------------------------------
    // Routing visibility B2 — the `/models`/`/model` chat commands,
    // intercepted like `/allow-shared`: a whole message never reaches the
    // agent, the history, or the model, and never counts as a turn.
    // ---------------------------------------------------------------------

    #[tokio::test]
    async fn chat_models_lists_candidates_without_running_a_turn() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let turns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let agent: Arc<dyn Agent> = Arc::new(CountingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
            turns: Arc::clone(&turns),
        });
        let (mut conn, handle) = start(
            &scratch,
            agent,
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        let (events, outcome) = conn.submit("/models").await;
        assert!(events.is_empty(), "{events:?}");
        assert!(
            outcome.starts_with("completed: Routing candidates"),
            "{outcome}"
        );
        assert!(outcome.contains("small@default"), "{outcome}");
        assert!(outcome.contains("big@gpu"), "{outcome}");
        assert_eq!(
            turns.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the model must never be called for a routing command"
        );
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn chat_model_pin_and_auto_change_the_router() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let (mut conn, handle) = start(
            &scratch,
            routing_agent(&routed),
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        let sid = conn.sid.clone();

        let (_, outcome) = conn.submit("/model big").await;
        assert_eq!(outcome, "completed: Pinned this conversation to `big@gpu`.");
        assert_eq!(
            routed.router().pinned(&sid).map(|k| k.to_string()).as_deref(),
            Some("big@gpu")
        );

        let (_, outcome) = conn.submit("/model auto").await;
        assert_eq!(
            outcome,
            "completed: Pin cleared; routing chooses this conversation's model again on the \
             next call."
        );
        assert_eq!(routed.router().pinned(&sid), None);
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn chat_models_with_routing_off_says_how_to_turn_it_on() {
        let scratch = ScratchDir::new();
        let agent: Arc<dyn Agent> = Arc::new(FakeStreamingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
        });
        let (mut conn, handle) = start(&scratch, agent, local_channel(), None, None).await;
        let (_, outcome) = conn.submit("/model coder").await;
        assert_eq!(
            outcome,
            "completed: Model routing commands are not available here — they need \
             `[routing] enabled = true`."
        );
        conn.close().await;
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn models_please_is_a_normal_turn_not_a_command() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let turns = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let agent: Arc<dyn Agent> = Arc::new(CountingAgent {
            id: AgentId::new(),
            caps: CapabilitySet::empty(),
            turns: Arc::clone(&turns),
        });
        let (mut conn, handle) = start(
            &scratch,
            agent,
            local_channel(),
            None,
            Some(Arc::clone(&routed)),
        )
        .await;
        let (_, outcome) = conn.submit("/models please").await;
        assert_eq!(outcome, "completed: a real turn");
        assert_eq!(
            turns.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "an unrecognized /models argument is not a command"
        );
        conn.close().await;
        handle.await.unwrap();
    }

    // ---- Routing visibility B3 — the daemon-backed REPL's own line ----

    /// The daemon resends the conversation's latest routed decision on
    /// every routed turn (see `routing_turn_events`'s own doc comment),
    /// so a REPL that just piped `render_for_cli` through would repeat
    /// `routing → …` every turn. `run_daemon_session` must instead print
    /// it only when the model actually changes — including the first
    /// time. Two turns through `RoutingAgent` (which routes every call
    /// the same way, so the model never changes turn-to-turn) must
    /// therefore print the line exactly once.
    #[tokio::test]
    async fn daemon_repl_prints_routing_line_once_while_the_model_is_unchanged() {
        let scratch = ScratchDir::new();
        let routed = Arc::new(routed_provider(false));
        let socket_path = scratch.socket_path();
        let daemon_socket = socket_path.clone();
        let agent = routing_agent(&routed);
        let channel = local_channel();
        let daemon_routed = Arc::clone(&routed);
        let handle = tokio::spawn(async move {
            aivyx_channel::daemon_server::run_poc_daemon_with_routing(
                &daemon_socket,
                agent,
                channel,
                None,
                Some(daemon_routed),
            )
            .await
            .expect("daemon must complete successfully");
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        let config = DaemonSessionConfig {
            socket_path: socket_path.clone(),
            role: None,
            prompt: "".into(),
            banner: None,
            cancel_flag: None,
            frontend_type: None,
        };
        let input = std::io::Cursor::new(b"first\nsecond\n".to_vec());
        let mut output = Vec::<u8>::new();

        let report = run_daemon_session(config, input, &mut output)
            .await
            .expect("run_daemon_session must succeed");
        assert_eq!(report.turns_run, 2);

        let output_str = String::from_utf8(output).expect("output must be valid UTF-8");
        assert_eq!(
            output_str.matches("routing → ").count(),
            1,
            "prints once on the first turn, then stays silent while the \
             routed model doesn't change: {output_str:?}"
        );
        // `RoutingAgent` always estimates 12,578 prompt tokens (see its own
        // `route` hint above), which `small`'s unknown context window can't
        // be confirmed to fit — the router falls back to `big@gpu` both
        // turns, so the model never changes.
        assert!(output_str.contains("routing → big@gpu ("), "{output_str:?}");

        tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("daemon must finish within 5s")
            .expect("daemon task must not panic");
    }
}

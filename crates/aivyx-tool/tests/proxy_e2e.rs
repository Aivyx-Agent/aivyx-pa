//! `ToolProxy` against real tool processes, called as the turn loop does.

mod scripted;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use aivyx_capability::TrustTier;
use aivyx_core::{
    AgentId, AuditHook, AuditTag, CancellationToken, ChannelContext, ChannelError,
    ChannelPlatform, SessionId, StreamEvent, Tool, ToolContext, ToolOutcome, TurnId,
    TurnOutcome,
};
use aivyx_tool::{SandboxConfig, ToolProcessBridge, ToolProcessConfig, ToolProxy};
use scripted::{answer, answers, process, register};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Test channel fake (mirrors aivyx-core::tools::web_fetch::CapturingChannel)
// ---------------------------------------------------------------------------

struct FakeChannel {
    session: SessionId,
    token: CancellationToken,
    events: Mutex<Vec<String>>,
}

impl FakeChannel {
    fn new() -> Self {
        FakeChannel {
            session: SessionId::new(),
            token: CancellationToken::new(),
            events: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ChannelContext for FakeChannel {
    fn channel_name(&self) -> &str {
        "test"
    }
    fn platform(&self) -> ChannelPlatform {
        ChannelPlatform::Local
    }
    fn trust_tier(&self) -> TrustTier {
        TrustTier::Trusted
    }
    fn session_id(&self) -> SessionId {
        self.session
    }
    async fn stream_event(&self, event: StreamEvent<'_>) -> Result<(), ChannelError> {
        self.events.lock().unwrap().push(format!("{event:?}"));
        Ok(())
    }
    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
        Ok(())
    }
    fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }
}

// ---------------------------------------------------------------------------
// Null audit hook
// ---------------------------------------------------------------------------

struct NullAudit;
impl AuditHook for NullAudit {
    fn on_event(&self, _tag: AuditTag) {}
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn start(config: ToolProcessConfig) -> Arc<ToolProcessBridge> {
    Arc::new(ToolProcessBridge::spawn(config).await.expect("the tool process starts"))
}

/// The proxy of the process's only tool, needing `scope`.
fn proxy_with_scope(bridge: &Arc<ToolProcessBridge>, scope: &str) -> Option<ToolProxy> {
    let tool = bridge.descriptors()[0].clone();
    ToolProxy::new(Arc::clone(bridge), tool.name, tool.description, tool.input_schema, scope)
}

fn proxy(bridge: &Arc<ToolProcessBridge>) -> ToolProxy {
    proxy_with_scope(bridge, &bridge.descriptors()[0].required_scope).expect("the scope parses")
}

/// One call, which must end by itself.
async fn call(proxy: &ToolProxy, channel: &FakeChannel, input: Value) -> ToolOutcome {
    let token = channel.cancellation_token();
    let ctx = ToolContext {
        agent_id: AgentId::new(),
        session_id: channel.session,
        turn_id: TurnId::new(),
        channel,
        audit: &NullAudit,
        cancellation: &token,
        message_origin: aivyx_core::MessageOrigin::Operator,
    };
    let call = proxy.execute(input, &ctx);
    tokio::time::timeout(Duration::from_secs(10), call).await.expect("the call hung")
}

fn cancel_soon(channel: &FakeChannel) {
    let token = channel.cancellation_token();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        token.cancel();
    });
}

fn is_cancelled(outcome: &ToolOutcome) -> bool {
    matches!(outcome, ToolOutcome::Failed(aivyx_core::AivyxError::Cancelled))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_call_makes_the_round_trip() {
    let bridge = start(answers(json!({ "echoed": "$input" }))).await;
    let proxy = proxy(&bridge);
    assert_eq!(proxy.name(), "echo");
    assert_eq!(proxy.description(), "A tool for tests.");
    match call(&proxy, &FakeChannel::new(), json!({ "text": "hello" })).await {
        ToolOutcome::Completed { output, verified } => {
            assert_eq!(output["echoed"]["text"], "hello");
            assert!(matches!(verified, aivyx_core::Verification::NotApplicable));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn a_scope_that_does_not_exist_gives_no_proxy() {
    let bridge = start(answers(json!({}))).await;
    assert!(proxy_with_scope(&bridge, "not.a.real.scope.base").is_none());
}

/// Task 4 (HIGH, 2026-09-16 audit): only what reads is granted by default.
#[tokio::test]
async fn only_a_reading_tool_is_granted_by_default() {
    let bridge = start(answers(json!({}))).await;
    let granted = |scope| {
        proxy_with_scope(&bridge, scope).expect("the scope parses").auto_grantable_in_backcompat_floor()
    };
    assert!(granted("email.read"));
    assert!(!granted("email.send"));
}

#[tokio::test]
async fn a_turn_that_was_stopped_starts_no_call() {
    let bridge = start(answers(json!({}))).await;
    let channel = FakeChannel::new();
    channel.token.cancel();
    let outcome = call(&proxy(&bridge), &channel, json!({})).await;
    assert!(is_cancelled(&outcome), "{outcome:?}");
}

/// Phase 50: a tool's events reach the channel, in order.
#[tokio::test]
async fn a_tools_events_reach_the_channel() {
    let event = |event: Value| {
        json!({ "send": { "type": "ToolEvent", "call_id": "$call", "event": event } })
    };
    let bridge = start(process(json!([
        register("streamy"),
        { "read": "InvokeTool" },
        event(json!({ "kind": "Status", "status": "thinking..." })),
        event(json!({ "kind": "OutputChunk", "chunk": "part-1 " })),
        event(json!({ "kind": "OutputChunk", "chunk": "part-2" })),
        answer(json!({ "done": true })),
    ])))
    .await;
    let channel = FakeChannel::new();
    let outcome = call(&proxy(&bridge), &channel, json!({ "x": 1 })).await;
    assert!(matches!(outcome, ToolOutcome::Completed { .. }), "{outcome:?}");

    let events = channel.events.lock().unwrap().clone();
    assert!(events.iter().any(|e| e.contains("Status") && e.contains("thinking")), "{events:?}");
    let chunks: Vec<_> = events.iter().filter(|e| e.contains("ToolOutput")).collect();
    assert_eq!(chunks.len(), 2, "{events:?}");
    assert!(chunks[0].contains("part-1") && chunks[1].contains("part-2"), "{chunks:?}");
}

/// Phase 50: the process is told, so it can stop its work.
#[tokio::test]
async fn stop_is_passed_on_to_the_tool() {
    let bridge = start(process(json!([
        register("slow"),
        { "read": "InvokeTool" },
        { "read": "CancelInvocation" },
        { "log": { "line": "told to stop", "times": 1 } },
        "read_to_end",
    ])))
    .await;
    let channel = FakeChannel::new();
    cancel_soon(&channel);
    let outcome = call(&proxy(&bridge), &channel, json!({})).await;
    assert!(is_cancelled(&outcome), "{outcome:?}");
    for _ in 0..100 {
        if !bridge.stderr_tail().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(bridge.stderr_tail(), ["told to stop"]);
}

#[tokio::test]
async fn stop_works_on_a_tool_that_ignores_it() {
    let bridge = start(process(json!([register("deaf"), "read_to_end"]))).await;
    let channel = FakeChannel::new();
    cancel_soon(&channel);
    let outcome = call(&proxy(&bridge), &channel, json!({})).await;
    assert!(is_cancelled(&outcome), "{outcome:?}");
}

/// Phase 52: a sandbox wrapper passes stdin and stdout through. `env` does
/// nothing else, and is on every system.
#[tokio::test]
async fn a_wrapped_tool_works_the_same() {
    let mut config = answers(json!({ "echoed": "$input", "wrapped": "$env:AIVYX_PA_SANDBOX_PROBE" }));
    config.sandbox = Some(SandboxConfig {
        wrapper: "env".into(),
        args: vec!["AIVYX_PA_SANDBOX_PROBE=1".into()],
    });
    let bridge = start(config).await;
    match call(&proxy(&bridge), &FakeChannel::new(), json!({ "a": true })).await {
        ToolOutcome::Completed { output, .. } => {
            assert_eq!(output, json!({ "echoed": { "a": true }, "wrapped": "1" }));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

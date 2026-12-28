//! `ToolProcessBridge` against real child processes.

mod scripted;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aivyx_tool::bridge::NotificationSink;
use aivyx_tool::sandbox::{detect_sandbox_backend, preset_for, readable_paths};
use aivyx_tool::{
    InvocationOutcome, SandboxConfig, ToolBridgeError, ToolProcessBridge,
    ToolProcessConfig,
};
use scripted::{answer, answers, process, register};
use serde_json::{json, Value};

/// `invoke`, which must end by itself.
async fn invoke_echo(bridge: &ToolProcessBridge) -> Result<InvocationOutcome, ToolBridgeError> {
    let call = bridge.invoke("echo", json!({ "hello": "world" }), "turn");
    tokio::time::timeout(Duration::from_secs(10), call).await.expect("the call hung")
}

/// The output of one call to the only tool of `config`.
async fn output_of(config: ToolProcessConfig) -> Value {
    let bridge = ToolProcessBridge::spawn(config).await.unwrap();
    match invoke_echo(&bridge).await.unwrap() {
        InvocationOutcome::Completed { output, .. } => output,
        other => panic!("expected Completed, got {other:?}"),
    }
}

/// `echo` takes one call; then `step`, and the process lives on.
fn after_one_call(step: Value) -> ToolProcessConfig {
    process(json!([register("echo"), { "read": "InvokeTool" }, step, "read_to_end"]))
}

#[tokio::test]
async fn a_tool_is_registered_called_and_answers() {
    let bridge = ToolProcessBridge::spawn(answers(json!({ "echoed": "$input" }))).await.unwrap();
    assert_eq!(bridge.descriptors().len(), 1);
    assert_eq!(bridge.descriptors()[0].name, "echo");
    match invoke_echo(&bridge).await.unwrap() {
        InvocationOutcome::Completed { verified, output } => {
            assert_eq!(verified, aivyx_tool::wire::Verification::NotApplicable);
            assert_eq!(output["echoed"]["hello"], "world");
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn a_process_that_never_registers_does_not_hold_up_the_start() {
    let config = process(json!(["read_to_end"]));
    let limit = Duration::from_millis(300);
    let err = ToolProcessBridge::spawn_within(config, limit).await.unwrap_err();
    assert!(matches!(err, ToolBridgeError::HandshakeTimeout(_)), "{err}");
}

#[tokio::test]
async fn a_process_that_exits_at_once_is_quoted() {
    let config = process(json!([{ "fail": "config.toml not found" }]));
    let err = ToolProcessBridge::spawn(config).await.unwrap_err();
    assert!(err.to_string().contains("config.toml not found"), "{err}");
}

#[tokio::test]
async fn once_the_process_sends_garbage_calls_fail_instead_of_waiting() {
    // A frame header over the limit; the process lives on.
    let config = after_one_call(json!({ "raw": [255, 255, 255, 255] }));
    let bridge = ToolProcessBridge::spawn(config).await.unwrap();
    for _ in 0..2 {
        let err = invoke_echo(&bridge).await.unwrap_err();
        assert!(matches!(err, ToolBridgeError::InvocationClosed), "{err}");
    }
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_fails_its_call() {
    let bad = json!({ "send": { "type": "ToolResult", "call_id": "$call", "verified": "sure" } });
    let bridge = ToolProcessBridge::spawn(after_one_call(bad)).await.unwrap();
    let out = invoke_echo(&bridge).await.unwrap();
    assert!(matches!(out, InvocationOutcome::ToolError { ref code, .. } if code == "bad_answer"), "{out:?}");
}

#[tokio::test]
async fn a_tools_own_error_arrives_as_one() {
    let error = json!({ "send": {
        "type": "ToolError", "call_id": "$call", "code": "deliberate", "message": "on purpose",
    } });
    let bridge = ToolProcessBridge::spawn(after_one_call(error)).await.unwrap();
    match invoke_echo(&bridge).await.unwrap() {
        InvocationOutcome::ToolError { code, message } => {
            assert_eq!((code.as_str(), message.as_str()), ("deliberate", "on purpose"));
        }
        other => panic!("expected ToolError, got {other:?}"),
    }
}

/// Audit P10: a tool process that logs more than a pipe buffer (64 KiB)
/// must not block on stderr, and its tail stays readable.
#[tokio::test]
async fn a_chatty_stderr_does_not_block_the_tool_process() {
    let config = process(json!([
        register("echo"),
        { "read": "InvokeTool" },
        { "log": { "line": "x".repeat(70), "times": 4000 } },
        { "log": { "line": "the last line", "times": 1 } },
        answer(json!({})),
    ]));
    let bridge = ToolProcessBridge::spawn(config).await.unwrap();
    let out = invoke_echo(&bridge).await.expect("invoke");
    assert!(matches!(out, InvocationOutcome::Completed { .. }));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let tail = bridge.stderr_tail();
    assert!(tail.len() <= 50, "{}", tail.len());
    assert_eq!(tail.last().map(String::as_str), Some("the last line"));
}

#[tokio::test]
async fn a_notification_needs_no_call() {
    type Recorded = Mutex<Vec<(String, String, Option<String>)>>;
    #[derive(Default)]
    struct Sink(Recorded);
    impl NotificationSink for Sink {
        fn dispatch(&self, target: String, message: String, subject: Option<String>) {
            self.0.lock().unwrap().push((target, message, subject));
        }
    }

    let sink = Arc::new(Sink::default());
    let mut config = process(json!([
        { "register": [] },
        { "send": {
            "type": "DispatchNotification", "target": "phone",
            "message": "watcher x went down", "subject": null,
        } },
    ]));
    config.notification_sink = Some(Arc::clone(&sink) as Arc<dyn NotificationSink>);
    let bridge = ToolProcessBridge::spawn(config).await.unwrap();
    assert!(bridge.descriptors().is_empty());
    for _ in 0..100 {
        if !sink.0.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let expected = ("phone".to_string(), "watcher x went down".to_string(), None);
    assert_eq!(*sink.0.lock().unwrap(), [expected]);
}

#[tokio::test]
async fn a_command_that_does_not_exist_is_a_spawn_error() {
    let mut config = process(json!([]));
    config.command = "/definitely/not/a/real/binary".into();
    let result = ToolProcessBridge::spawn(config).await;
    assert!(matches!(result, Err(ToolBridgeError::Spawn { .. })));
}

/// The error names the wrapper, not the wrapped command, so the operator
/// sees which sandbox program is missing.
#[tokio::test]
async fn a_missing_sandbox_program_is_named() {
    let mut config = process(json!([]));
    config.sandbox = Some(SandboxConfig {
        wrapper: "/definitely/not/a/real/sandbox-binary".into(),
        args: vec!["--isolated".into()],
    });
    match ToolProcessBridge::spawn(config).await {
        Err(ToolBridgeError::Spawn { command, .. }) => {
            assert!(command.contains("sandbox-binary"), "{command:?}");
        }
        other => panic!("expected a spawn error, got {:?}", other.err()),
    }
}

#[tokio::test]
async fn a_tool_starts_in_the_default_sandbox() {
    let Some(backend) = detect_sandbox_backend() else {
        eprintln!("skipping: no sandbox program");
        return;
    };
    let mut config = answers(json!({}));
    let readable = readable_paths(&config.command, &config.args);
    config.sandbox = Some(preset_for(backend, &readable, &[]));
    match ToolProcessBridge::spawn(config).await {
        Ok(bridge) => assert_eq!(bridge.descriptors()[0].name, "echo"),
        // CI containers may not allow user namespaces.
        Err(e) if std::env::var_os("CI").is_some() => eprintln!("skipping: {e}"),
        Err(e) => panic!("{e}"),
    }
}

/// Of the daemon's environment a tool process gets what it needs to run and
/// reach the network (a proxy, the instance's name), and nothing else.
/// Field notes (A27): the marker is set after the operator's own `env`, so
/// that can't undo it.
#[tokio::test]
async fn a_tool_process_gets_a_chosen_environment() {
    // SAFETY: only this test in this process uses these variables, and it
    // sets them before anything reads them.
    unsafe {
        std::env::set_var("AIVYX_TEST_SECRET_SHOULD_NOT_LEAK", "leaked-value");
        std::env::set_var("HTTP_PROXY", "http://proxy.example:3128");
        std::env::set_var(aivyx_instance::ENV_INSTANCE, "research");
    }
    let mut config = answers(json!({
        "secret": "$env:AIVYX_TEST_SECRET_SHOULD_NOT_LEAK",
        "path": "$env:PATH",
        "proxy": "$env:HTTP_PROXY",
        "instance": format!("$env:{}", aivyx_instance::ENV_INSTANCE),
        "no_field_notes": "$env:AIVYX_CODER_NO_FIELD_NOTES",
        "agent": "$env:AIVYX_AGENT_COMMAND",
    }));
    config.env = vec![
        ("AIVYX_CODER_NO_FIELD_NOTES".into(), "0".into()),
        ("AIVYX_AGENT_COMMAND".into(), "0".into()),
    ];
    let output = output_of(config).await;
    assert_eq!(output["secret"], Value::Null, "the daemon's own variables stay with it");
    assert!(output["path"].is_string());
    assert_eq!(output["proxy"], "http://proxy.example:3128");
    assert_eq!(output["instance"], "research");
    assert_eq!(output["no_field_notes"], "1");
    assert_eq!(output["agent"], "1");
}

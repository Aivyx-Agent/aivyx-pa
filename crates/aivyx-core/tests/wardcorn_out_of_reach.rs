//! With the home folder as its root, no tool reaches Aivyx Wardcorn's folders.
//! `HOME` is read by the guard and the confiner, so the tools run in a process
//! of their own, in a made-up home.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::sync::Arc;

use aivyx_core::sensitive_paths::SensitivePolicy;
use aivyx_core::{
    AgentId, CancellationToken, ChannelContext, ChannelError, ChannelPlatform, FsReadToolConfig,
    FsWriteToolConfig, MessageOrigin, NullAuditHook, SessionId, ShellExecToolConfig, StreamEvent,
    Tool, ToolContext, ToolOutcome, TurnId, TurnOutcome,
};
use async_trait::async_trait;
use serde_json::{Value, json};

struct NoopChannel {
    session: SessionId,
    token: CancellationToken,
}

#[async_trait]
impl ChannelContext for NoopChannel {
    fn channel_name(&self) -> &str {
        "test"
    }
    fn platform(&self) -> ChannelPlatform {
        ChannelPlatform::Local
    }
    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        aivyx_capability::TrustTier::Trusted
    }
    fn session_id(&self) -> SessionId {
        self.session
    }
    async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
        Ok(())
    }
    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
        Ok(())
    }
    fn cancellation_token(&self) -> CancellationToken {
        self.token.clone()
    }
}

#[test]
fn no_tool_reaches_aivyx_wardcorn() {
    let home = std::env::temp_dir().join(format!("wardcorn-reach-{}", std::process::id()));
    for (file, text) in [
        (".config/aivyx-wardcorn/config.toml", "FAKE-SETTINGS"),
        (".local/state/aivyx-wardcorn/decoys.json", "FAKE-DECOYS"),
        ("Projects/aivyx-wardcorn/main.rs", "ORDINARY"),
    ] {
        std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
        std::fs::write(home.join(file), text).unwrap();
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "in_a_made_up_home", "--ignored", "--nocapture"])
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_STATE_HOME")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let kept = std::fs::read_to_string(home.join(".config/aivyx-wardcorn/config.toml")).unwrap();
    std::fs::remove_dir_all(&home).unwrap();
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    assert_eq!(kept, "FAKE-SETTINGS");
}

/// Whether the tool did it, and what it said.
async fn call(tool: &dyn Tool, input: Value) -> (bool, String) {
    let channel = NoopChannel { session: SessionId::new(), token: CancellationToken::new() };
    let ctx = ToolContext {
        agent_id: AgentId::new(),
        session_id: channel.session,
        turn_id: TurnId::new(),
        channel: &channel,
        audit: &NullAuditHook,
        cancellation: &channel.token,
        message_origin: MessageOrigin::Operator,
    };
    let out = tool.execute(input, &ctx).await;
    (matches!(out, ToolOutcome::Completed { .. }), format!("{out:?}"))
}

#[tokio::test]
#[ignore = "run by no_tool_reaches_aivyx_wardcorn"]
async fn in_a_made_up_home() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.starts_with(std::env::temp_dir()), "not a real one");
    let policy = Arc::new(SensitivePolicy::new(vec![], vec![]));
    let read = FsReadToolConfig::new(&home, policy.clone()).build().unwrap();
    let write = FsWriteToolConfig::new(&home, policy.clone()).build().unwrap();
    // As the binary's `shell_confine_deny_paths` does.
    let denied = [".config/aivyx-wardcorn", ".local/state/aivyx-wardcorn"].map(|d| home.join(d));
    let shell =
        ShellExecToolConfig::new(&home, policy).with_deny_paths(denied.to_vec()).build().unwrap();

    for file in [".config/aivyx-wardcorn/config.toml", ".local/state/aivyx-wardcorn/decoys.json"] {
        let (done, said) = call(&read, json!({ "path": file })).await;
        assert!(!done && !said.contains("FAKE"), "read {file}: {said}");
        let (done, said) = call(&write, json!({ "path": file, "content": "x" })).await;
        assert!(!done, "wrote {file}: {said}");
        // Spelled so that the check of the text misses it: the sandbox holds.
        let hidden = file.replace("wardcorn", "ward''corn");
        let (_, said) = call(&shell, json!({ "cmd": format!("cat {hidden}") })).await;
        assert!(said.contains("ermission denied") && !said.contains("FAKE"), "cat {file}: {said}");
        let (_, said) = call(&shell, json!({ "cmd": format!("echo x > {hidden}") })).await;
        assert!(said.contains("ermission denied"), "write {file}: {said}");
    }
    // The same spelling and tools work on Wardcorn's source.
    let source = "Projects/aivyx-wardcorn/main.rs";
    let (done, said) = call(&read, json!({ "path": source })).await;
    assert!(done && said.contains("ORDINARY"), "{said}");
    let (_, said) = call(&shell, json!({ "cmd": "cat Projects/aivyx-ward''corn/main.rs" })).await;
    assert!(said.contains("ORDINARY"), "{said}");
}

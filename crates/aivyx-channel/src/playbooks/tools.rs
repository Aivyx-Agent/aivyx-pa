//! The two playbook tools. `playbook.list` lists the operator's playbooks;
//! `playbook.run` is planned and run by the agent itself
//! (`aivyx_core::PlaybookHost`, A28): the operator approves the plan text
//! once, and every step goes through the normal per-call path. This tool's
//! own `execute` is reached only where no playbook runner is attached, and
//! refuses.

use std::sync::Arc;

use aivyx_capability::Scope;
use aivyx_core::{
    AivyxError, MessageOrigin, PLAYBOOK_PEER_REFUSAL as PEER_REFUSAL, Tool, ToolContext, ToolId,
    ToolOutcome, Verification,
};
use async_trait::async_trait;
use serde_json::{Value, json};

use super::PlaybookLibrary;

const LIST_DESCRIPTION: &str = "List the operator's playbooks: fixed, checked sequences of tool calls, with their params and anything that stops one from running.";
const RUN_DESCRIPTION: &str = "Run one of the operator's playbooks by name, with its params as strings. The operator approves the whole plan once; then every step runs exactly as written, its checks decide whether the run goes on, and you get the report. See playbook.list for names and params.";

const NO_RUNNER: &str = "playbooks can't run here";

fn failed(tool: ToolId, detail: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool {
        tool,
        detail: detail.into(),
    })
}

/// `playbook.list` — the operator's playbooks.
pub struct PlaybookListTool {
    id: ToolId,
    library: Arc<PlaybookLibrary>,
    schema: Value,
}

impl std::fmt::Debug for PlaybookListTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybookListTool")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl PlaybookListTool {
    pub fn new(library: Arc<PlaybookLibrary>) -> Self {
        Self {
            id: ToolId::new(),
            library,
            schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }
    }

    fn render(&self) -> String {
        let entries = self.library.list();
        if entries.is_empty() {
            return "The operator has no playbooks.".into();
        }
        let mut out = String::from(
            "Playbooks (run one with playbook.run; the operator approves its plan first):\n",
        );
        for e in entries {
            out.push_str(&format!("- {}", e.name));
            if !e.description.is_empty() {
                out.push_str(&format!(" — {}", e.description));
            }
            if e.problems.is_empty()
                && let Ok(pb) = self.library.load(&e.name)
                && !pb.params.is_empty()
            {
                let params: Vec<String> = pb
                    .params
                    .iter()
                    .map(|p| match &p.pattern {
                        Some(pat) => format!("{} (/{pat}/)", p.name),
                        None => p.name.clone(),
                    })
                    .collect();
                out.push_str(&format!("\n  params: {}", params.join(", ")));
            }
            if !e.problems.is_empty() {
                out.push_str(&format!("\n  can't run: {}", e.problems.join("; ")));
            }
            out.push('\n');
        }
        out
    }
}

#[async_trait]
impl Tool for PlaybookListTool {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "playbook.list"
    }

    fn description(&self) -> &str {
        LIST_DESCRIPTION
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("playbook.list").expect("playbook.list is a known scope base")
    }

    fn auto_grantable_in_backcompat_floor(&self) -> bool {
        // A read of the operator's own files, like `field_notes.read`.
        true
    }

    async fn execute(&self, _input: Value, ctx: &ToolContext<'_>) -> ToolOutcome {
        if ctx.message_origin == MessageOrigin::Peer {
            return failed(self.id, PEER_REFUSAL);
        }
        ToolOutcome::Completed {
            output: Value::String(self.render()),
            verified: Verification::NotApplicable,
        }
    }
}

/// `playbook.run` — the agent plans and runs it (see the module docs).
pub struct PlaybookRunTool {
    id: ToolId,
    schema: Value,
}

impl std::fmt::Debug for PlaybookRunTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaybookRunTool")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Default for PlaybookRunTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybookRunTool {
    pub fn new() -> Self {
        Self {
            id: ToolId::new(),
            schema: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The playbook's name."},
                    "params": {
                        "type": "object",
                        "description": "The playbook's params, each a string."
                    },
                    "confirmed": {
                        "type": "boolean",
                        "description": "Set to `true` ONLY after the operator has approved \
                                        this run's plan."
                    }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }
}

#[async_trait]
impl Tool for PlaybookRunTool {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        // A literal (= `aivyx_core::PLAYBOOK_RUN_TOOL`, pinned by a test) so
        // `scripts/gen-tools-reference.py` can read it.
        "playbook.run"
    }

    fn description(&self) -> &str {
        RUN_DESCRIPTION
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("playbook.run").expect("playbook.run is a known scope base")
    }

    /// Params are never resolved: a `{{secret:…}}` handle in one is refused
    /// by the plan (a param value may not contain `{{`), never substituted.
    fn keeps_secret_handles(&self) -> bool {
        true
    }

    /// The run is bounded by the playbook's own limits (50 steps, at most
    /// 600 s of retry waits per step, each tool's own timeout) and stops at
    /// the next step on cancel.
    fn pauses_turn_deadline(&self) -> bool {
        true
    }

    /// The report carries what the steps printed (failed steps' output,
    /// captures): it is scanned and fenced like any external content.
    fn output_is_untrusted(&self) -> bool {
        true
    }

    fn auto_grantable_in_backcompat_floor(&self) -> bool {
        // Every run waits on the operator's approval of its plan, and each
        // step needs its own scope, like `field_notes.propose`.
        true
    }

    async fn execute(&self, _input: Value, ctx: &ToolContext<'_>) -> ToolOutcome {
        if ctx.message_origin == MessageOrigin::Peer {
            return failed(self.id, PEER_REFUSAL);
        }
        failed(self.id, NO_RUNNER)
    }
}

#[cfg(test)]
mod tests {
    use super::super::PaPlaybookHost;
    use super::*;
    use aivyx_core::{
        AgentId, CancellationToken, ChannelContext, ChannelError, ChannelPlatform, PlaybookHost,
        SessionId, StreamEvent, TurnId, TurnOutcome,
    };
    use aivyx_fieldnotes::{MemoryStore, NotesStore as _, Op, TargetKind};
    use aivyx_instance::InstancePaths;
    use aivyx_secrets::SecretStore as _;

    struct TestChannel {
        session: SessionId,
        token: CancellationToken,
    }

    #[async_trait]
    impl ChannelContext for TestChannel {
        fn session_id(&self) -> SessionId {
            self.session
        }
        fn platform(&self) -> ChannelPlatform {
            ChannelPlatform::Local
        }
        fn channel_name(&self) -> &str {
            "test"
        }
        fn trust_tier(&self) -> aivyx_capability::TrustTier {
            aivyx_capability::TrustTier::Trusted
        }
        async fn stream_event(&self, _e: StreamEvent<'_>) -> Result<(), ChannelError> {
            Ok(())
        }
        async fn finalize(&self, _o: &TurnOutcome) -> Result<(), ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> CancellationToken {
            self.token.clone()
        }
    }

    fn ch() -> TestChannel {
        TestChannel {
            session: SessionId::new(),
            token: CancellationToken::new(),
        }
    }

    fn ctx<'a>(ch: &'a TestChannel, origin: MessageOrigin) -> ToolContext<'a> {
        ToolContext {
            agent_id: AgentId::new(),
            session_id: ch.session,
            turn_id: TurnId::new(),
            channel: ch,
            audit: &aivyx_core::NullAuditHook,
            cancellation: &ch.token,
            message_origin: origin,
        }
    }

    fn text(o: &ToolOutcome) -> String {
        match o {
            ToolOutcome::Completed { output, .. } => output.as_str().unwrap().to_string(),
            ToolOutcome::Failed(e) => e.to_string(),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn the_run_tool_is_named_as_the_agent_expects() {
        assert_eq!(PlaybookRunTool::new().name(), aivyx_core::PLAYBOOK_RUN_TOOL);
    }

    const GOOD: &str = r#"
name = "restart"
description = "Restart the web VM"
[[param]]
name = "host"
pattern = "[a-z]+"
[[step]]
tool = "shell.exec"
input = { command = "ssh {{note:host.address}} sudo reboot" }
check = { exit = 0 }
"#;

    fn library() -> (tempfile::TempDir, Arc<PlaybookLibrary>) {
        let tmp = tempfile::tempdir().unwrap();
        let lib = PlaybookLibrary::open(&InstancePaths::with_home_or_default(tmp.path()));
        std::fs::create_dir_all(&lib.dir).unwrap();
        std::fs::write(lib.dir.join("restart.toml"), GOOD).unwrap();
        std::fs::write(
            lib.dir.join("draft.toml"),
            GOOD.replace("restart", "draft")
                .replace("{ exit = 0 }", "\"TODO\""),
        )
        .unwrap();
        (tmp, Arc::new(lib))
    }

    #[tokio::test]
    async fn list_shows_params_and_problems_and_refuses_peers() {
        let (_t, lib) = library();
        let tool = PlaybookListTool::new(lib);
        let c = ch();
        let out = text(
            &tool
                .execute(json!({}), &ctx(&c, MessageOrigin::Operator))
                .await,
        );
        assert!(
            out.contains("- restart — Restart the web VM\n  params: host (/[a-z]+/)"),
            "{out}"
        );
        assert!(
            out.contains("- draft") && out.contains("can't run:") && out.contains("TODO"),
            "{out}"
        );
        let out = text(&tool.execute(json!({}), &ctx(&c, MessageOrigin::Peer)).await);
        assert!(out.contains(PEER_REFUSAL), "{out}");
    }

    #[tokio::test]
    async fn run_never_executes_on_its_own() {
        let tool = PlaybookRunTool::new();
        assert!(
            tool.keeps_secret_handles()
                && tool.pauses_turn_deadline()
                && tool.output_is_untrusted()
        );
        assert!(aivyx_core::confirm::declares_confirmed(tool.input_schema()));
        let c = ch();
        let input = json!({"name": "restart", "confirmed": true});
        let out = text(
            &tool
                .execute(input.clone(), &ctx(&c, MessageOrigin::Operator))
                .await,
        );
        assert!(out.contains(NO_RUNNER), "{out}");
        let out = text(&tool.execute(input, &ctx(&c, MessageOrigin::Peer)).await);
        assert!(out.contains(PEER_REFUSAL), "{out}");
    }

    #[tokio::test]
    async fn the_host_loads_notes_and_scrubs_every_secret() {
        let (_t, lib) = library();
        let notes = Arc::new(MemoryStore::default());
        let scrub = aivyx_secrets::Scrubber::default();
        for op in [
            Op::UpsertTarget {
                name: "web".into(),
                kind: TargetKind::Host,
                description: None,
                default_ttl_days: None,
            },
            Op::SetFact {
                target: "web".into(),
                key: "address".into(),
                value: "10.0.0.9".into(),
            },
        ] {
            notes.apply(op, &scrub, 1).await.unwrap().unwrap();
        }
        let secrets = aivyx_secrets::MemoryStore::default();
        secrets
            .set(
                "pw",
                aivyx_secrets::SecretValue::new("s3cret-value-x".into()).unwrap(),
                aivyx_secrets::Binding {
                    tools: vec!["shell.exec".into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let host = PaPlaybookHost::new(lib, notes, Arc::new(secrets));

        let (pb, problems) = host.load("restart", &|_| true).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        let (_, problems) = host.load("draft", &|_| true).unwrap();
        assert!(!problems.is_empty());
        assert!(host.load("absent", &|_| true).is_err());
        // Tool names are the caller's registry.
        let (_, problems) = host.load("restart", &|_| false).unwrap();
        assert!(problems.iter().any(|p| p.contains("unknown tool")), "{problems:?}");

        let facts = host.notes().await.unwrap();
        let fact = &facts[&("web".to_string(), "address".to_string())];
        assert_eq!(fact.value, "10.0.0.9");
        let params = [("host".to_string(), "web".to_string())]
            .into_iter()
            .collect();
        let plan = pb
            .plan(&[], &params, &|t: &str, k: &str| {
                facts.get(&(t.into(), k.into())).cloned()
            })
            .unwrap();
        assert_eq!(
            plan.steps[0].step.input["command"],
            "ssh 10.0.0.9 sudo reboot"
        );

        let s = host.scrubber().await.unwrap();
        assert_eq!(s.scrub_str("x s3cret-value-x y"), "x {{secret:pw}} y");
    }
}

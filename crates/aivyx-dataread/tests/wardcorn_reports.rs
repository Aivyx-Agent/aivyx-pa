//! What the tools refuse the agent is reported to Aivyx Wardcorn, each time
//! exactly once, and nothing else is.
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use aivyx_core::sensitive_paths::{Reporter, SensitivePolicy, report_to};
use aivyx_core::tools::git::{GitReadToolConfig, GitWriteToolConfig};
use aivyx_core::tools::workspace::{WorkspaceDeleteTool, WorkspaceWriteTool};
use aivyx_core::{
    AgentId, CancellationToken, ChannelContext, ChannelError, ChannelPlatform, FsDeleteToolConfig,
    FsMetadataToolConfig, FsReadToolConfig, FsWriteToolConfig, MessageOrigin, NullAuditHook,
    SessionId, ShellExecToolConfig, StreamEvent, Tool, ToolContext, ToolOutcome, TurnId,
    TurnOutcome,
};
use aivyx_dataread::{DataCsvTool, DataPdfWriteTool, DataXlsxWriteTool, ReaderSandbox};
use aivyx_report::{Kind, Listener};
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

/// The reports that arrived since the last call.
fn arrived(wardcorn: &Listener) -> Vec<(Kind, PathBuf, String)> {
    let mut all = Vec::new();
    while let Some(sender) = wardcorn.accept().unwrap() {
        let r = sender.read().unwrap().unwrap();
        all.push((r.kind, PathBuf::from(r.path), r.tool));
    }
    all
}

fn git(repo: &Path, args: &[&str]) {
    let done = Command::new("git").arg("-C").arg(repo).args(args).output().unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[tokio::test]
async fn every_refusal_is_reported_once_and_nothing_else_is() {
    let base = std::env::temp_dir().join(format!("wardcorn-reports-{}", std::process::id()));
    std::fs::create_dir_all(base.join("work/repo")).unwrap();
    let root = base.join("work").canonicalize().unwrap();
    let repo = root.join("repo");
    git(&repo, &["init", "-q"]);
    for file in ["a.csv", ".env", "b.txt", "repo/.env", "repo/a.txt"] {
        std::fs::write(root.join(file), "a,b\n1,2\n").unwrap();
    }
    std::os::unix::fs::symlink(root.join(".env"), root.join("link")).unwrap();
    std::os::unix::fs::symlink(repo.join(".git"), root.join("gitlink")).unwrap();
    let wardcorn = Listener::bind(&base.join("socket")).unwrap();

    let policy = Arc::new(SensitivePolicy::new(vec![], vec![]));
    let data = || ReaderSandbox::new(&root, policy.clone()).unwrap();
    let read = FsReadToolConfig::new(&root, policy.clone()).build().unwrap();
    let write = FsWriteToolConfig::new(&root, policy.clone()).build().unwrap();
    let delete = FsDeleteToolConfig::new(&root, policy.clone()).build().unwrap();
    let metadata = FsMetadataToolConfig::new(&root, policy.clone()).build().unwrap();
    let shell = ShellExecToolConfig::new(&root, policy.clone()).build().unwrap();
    let (_, diff) = GitReadToolConfig::new([repo.clone()], policy.clone()).build().unwrap();
    let commit = GitWriteToolConfig::new([repo.clone()], policy.clone()).build().unwrap();
    let workspace: Arc<Path> = root.clone().into();
    let note = WorkspaceWriteTool::new(workspace.clone(), None);
    let forget = WorkspaceDeleteTool::new(workspace, None);
    let (csv, xlsx, pdf) =
        (DataCsvTool::new(data()), DataXlsxWriteTool::new(data()), DataPdfWriteTool::new(data()));

    // Before `main` turned it on, and so in every other test.
    call(&read, json!({ "path": ".env" })).await;
    assert_eq!(arrived(&wardcorn), []);
    assert!(report_to(Reporter::to(base.join("socket"))));

    use Kind::{RefusedRead as Read, RefusedWrite as Write};
    let hook = "repo/.git/hooks/pre-commit";
    let rows = json!([["a"]]);
    let refused: Vec<(&dyn Tool, Value, Kind, &str)> = vec![
        (&read, json!({ "path": ".env" }), Read, ".env"),
        (&read, json!({ "path": "link" }), Read, ".env"),
        (&metadata, json!({ "path": ".env" }), Read, ".env"),
        (&write, json!({ "path": ".env", "content": "x" }), Write, ".env"),
        (&write, json!({ "path": ".bashrc", "content": "x" }), Write, ".bashrc"),
        (&write, json!({ "path": hook, "content": "x" }), Write, hook),
        (&write, json!({ "path": "gitlink/config", "content": "x" }), Write, "repo/.git/config"),
        (&delete, json!({ "path": ".env" }), Write, ".env"),
        (&delete, json!({ "path": hook }), Write, hook),
        (&note, json!({ "path": hook, "content": "x" }), Write, hook),
        (&forget, json!({ "path": "repo/.git/config" }), Write, "repo/.git/config"),
        (&csv, json!({ "path": ".env" }), Read, ".env"),
        (&xlsx, json!({ "path": ".env", "rows": rows, "overwrite": true }), Write, ".env"),
        (&pdf, json!({ "path": hook, "title": "t", "blocks": [], "text": "x" }), Write, hook),
        (&shell, json!({ "cmd": "cat .env" }), Read, ".env"),
        (&shell, json!({ "cmd": "cat ../.env", "args": { "cwd": "repo" } }), Read, ".env"),
        (&shell, json!({ "cmd": "echo x >> .bashrc; cat .env" }), Write, ".bashrc"),
        (
            &commit,
            json!({ "repo": repo, "message": "m", "paths": ["a.txt", ".env"] }),
            Read,
            "repo/.env",
        ),
    ];
    for (tool, input, kind, path) in refused {
        let (done, said) = call(tool, input.clone()).await;
        let expected = [(kind, root.join(path), tool.name().to_string())];
        assert_eq!(arrived(&wardcorn), expected, "{} {input}: {said}", tool.name());
        assert!(!done, "{said}");
    }

    let quiet: Vec<(&dyn Tool, Value)> = vec![
        (&read, json!({ "path": "b.txt" })),
        (&read, json!({ "path": "missing" })),
        // Outside of its folder: that is no secret.
        (&read, json!({ "path": "../socket" })),
        (&metadata, json!({ "path": "." })),
        // Leaves the secret out by itself.
        (&diff, json!({ "repo": repo })),
        (&shell, json!({ "cmd": "ls" })),
        // An address is no file, and can hold a password.
        (&shell, json!({ "cmd": "echo https://me:pw@localhost/.env" })),
    ];
    for (tool, input) in quiet {
        let (_, said) = call(tool, input.clone()).await;
        assert_eq!(arrived(&wardcorn), [], "{} {input}: {said}", tool.name());
    }
    std::fs::remove_dir_all(&base).unwrap();
}

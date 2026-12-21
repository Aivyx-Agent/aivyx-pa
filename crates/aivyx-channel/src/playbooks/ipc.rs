//! Playbooks (A28) — the operator's IPC queries over the library. Answered
//! by the connection loop before `handle_query`; a payload that isn't a
//! playbook query yields `None`. `PlaybookRun` is the operator asking for a
//! run, so it is its own approval: the agent plans it and runs every step
//! through the normal per-call path (`Agent::run_playbook`), and the run is
//! audited as `PlaybookRun { by: "operator" }`. `PlaybookFreeze` drafts a
//! playbook from a session's recorded tool calls (`CallLog`), every secret
//! value in them turned into its handle; the daemon writes nothing, the CLI
//! saves the draft.

use std::sync::Arc;

use aivyx_audit::PersistentAuditLog;
use aivyx_core::call_log::CallLog;
use aivyx_core::{Agent, CancellationToken, PlaybookRunBy};
use aivyx_ipc::protocol::{
    PlaybookEntryWire, PlaybookParamWire, QueryPayload, QueryResponsePayload,
};

use super::{PlaybookLibrary, freeze_draft, run_audited};
use crate::daemon_ipc::FrontendType;
use crate::daemon_server::ChannelFactory;

fn error(code: &str, message: impl Into<String>) -> QueryResponsePayload {
    QueryResponsePayload::QueryError {
        code: code.into(),
        message: message.into(),
    }
}

/// The library as listed, each entry with every problem that stops it from
/// running ([`PlaybookLibrary::check`] with `known_tool`, the daemon's tool
/// registry).
pub fn list_entries(
    library: &PlaybookLibrary,
    known_tool: &dyn Fn(&str) -> bool,
) -> Vec<PlaybookEntryWire> {
    library
        .list()
        .into_iter()
        .map(|e| {
            let Ok(pb) = library.load(&e.name) else {
                // Unreadable or unparsable: the listing already says why.
                return PlaybookEntryWire {
                    name: e.name,
                    description: e.description,
                    unattended: e.unattended,
                    params: Vec::new(),
                    problems: e.problems,
                };
            };
            let problems = library.check(&pb, known_tool);
            PlaybookEntryWire {
                name: e.name,
                description: pb.description,
                unattended: pb.unattended,
                params: pb
                    .params
                    .iter()
                    .map(|p| PlaybookParamWire {
                        name: p.name.clone(),
                        pattern: p.pattern.clone(),
                    })
                    .collect(),
                problems,
            }
        })
        .collect()
}

/// The daemon-side context a playbook query needs.
pub struct PlaybookQueryCtx<'a> {
    pub library: Option<&'a PlaybookLibrary>,
    pub known_tool: &'a (dyn Fn(&str) -> bool + Sync),
    pub agent: &'a Arc<dyn Agent>,
    pub channel_factory: &'a ChannelFactory,
    pub audit: Option<&'a PersistentAuditLog>,
    /// The tool calls each session made, for `PlaybookFreeze`. `None` ⇒
    /// nothing is recorded, so there is nothing to freeze.
    pub call_log: Option<&'a CallLog>,
    /// The operator's secret store: a freeze turns any value of it typed
    /// into a recorded call into its `{{secret:NAME}}` handle. `None` ⇒ a
    /// daemon not wired for secrets (nothing to scrub).
    pub secrets: Option<&'a Arc<dyn aivyx_secrets::SecretStore>>,
    /// Cancelled when the daemon shuts down or the asking client goes away
    /// (the connection's token): an IPC run stops between steps.
    pub cancel: CancellationToken,
}

/// `None` for a payload that isn't a playbook query.
pub async fn handle_playbook_query(
    payload: &QueryPayload,
    ctx: PlaybookQueryCtx<'_>,
) -> Option<QueryResponsePayload> {
    if !matches!(
        payload,
        QueryPayload::PlaybookList
            | QueryPayload::PlaybookShow { .. }
            | QueryPayload::PlaybookRun { .. }
            | QueryPayload::PlaybookFreeze { .. }
    ) {
        return None;
    }
    let PlaybookQueryCtx {
        library,
        known_tool,
        agent,
        channel_factory,
        audit,
        call_log,
        secrets,
        cancel,
    } = ctx;
    let Some(library) = library else {
        return Some(error(
            "playbooks_unavailable",
            "playbooks aren't available on this daemon",
        ));
    };
    Some(match payload {
        QueryPayload::PlaybookList => QueryResponsePayload::Playbooks {
            playbooks: list_entries(library, known_tool),
        },
        QueryPayload::PlaybookShow { name } => match library.text(name) {
            Ok(text) => QueryResponsePayload::PlaybookText { text },
            Err(e) => error("playbook_show_refused", e),
        },
        QueryPayload::PlaybookRun { name, params } => {
            let channel = channel_factory(FrontendType::Local);
            match run_audited(
                agent.as_ref(),
                name,
                params.clone(),
                PlaybookRunBy::Operator,
                channel.as_ref(),
                cancel,
                audit,
            )
            .await
            {
                Ok(report) => QueryResponsePayload::PlaybookReport {
                    text: report.text,
                    outcome: report.outcome,
                },
                Err(e) => error("playbook_refused", e),
            }
        }
        QueryPayload::PlaybookFreeze {
            session,
            range,
            name,
        } => {
            let Some(log) = call_log else {
                return Some(error(
                    "playbook_freeze_unavailable",
                    "this daemon doesn't record tool calls",
                ));
            };
            // Fail closed: a store that can't be read can't say which
            // values to scrub, so nothing is frozen. Its own error text
            // isn't passed on (see `NotesCatalog`).
            let scrubber = match secrets {
                Some(store) => match aivyx_fieldnotes::scrubber_from(store.as_ref()).await {
                    Ok(s) => s,
                    Err(_) => {
                        return Some(error(
                            "playbook_freeze_refused",
                            "the secret store can't be read, so the recorded calls can't be \
                             checked for secret values; nothing was frozen",
                        ));
                    }
                },
                None => aivyx_secrets::Scrubber::default(),
            };
            match freeze_draft(log, session, *range, name, &scrubber) {
                Ok(toml) => QueryResponsePayload::PlaybookDraft { toml },
                Err(e) => error("playbook_freeze_refused", e),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use aivyx_audit::AuditEvent;
    use aivyx_capability::CapabilitySet;
    use aivyx_core::{AgentId, ChannelContext, Message, PlaybookReport, TurnOutcome};
    use aivyx_crypto::MasterKey;
    use aivyx_instance::InstancePaths;
    use aivyx_storage::{RedbStorage, Storage, StorageConfig};

    /// Records each `run_playbook` call and answers with `answer`.
    pub(crate) struct RunRecorder {
        id: AgentId,
        caps: CapabilitySet,
        pub calls: Mutex<Vec<(String, BTreeMap<String, String>)>>,
        /// Who asked, and the token each run was given.
        pub runs: Mutex<Vec<(PlaybookRunBy, CancellationToken)>>,
        answer: Result<PlaybookReport, String>,
    }

    impl RunRecorder {
        pub(crate) fn new(answer: Result<PlaybookReport, String>) -> Arc<Self> {
            Arc::new(Self {
                id: AgentId::new(),
                caps: CapabilitySet::empty(),
                calls: Mutex::new(Vec::new()),
                runs: Mutex::new(Vec::new()),
                answer,
            })
        }
    }

    #[async_trait::async_trait]
    impl Agent for RunRecorder {
        fn id(&self) -> AgentId {
            self.id
        }
        fn capabilities(&self) -> &CapabilitySet {
            &self.caps
        }
        async fn turn(&self, _: Message, _: &dyn ChannelContext) -> TurnOutcome {
            panic!("a playbook run never starts a turn");
        }
        async fn run_playbook(
            &self,
            name: &str,
            params: BTreeMap<String, String>,
            by: PlaybookRunBy,
            _channel: &dyn ChannelContext,
            cancel: CancellationToken,
        ) -> Result<PlaybookReport, String> {
            self.calls.lock().unwrap().push((name.to_string(), params));
            self.runs.lock().unwrap().push((by, cancel));
            self.answer.clone()
        }
    }

    /// A query with no call log and a fresh token.
    async fn ask(
        payload: &QueryPayload,
        library: Option<&PlaybookLibrary>,
        known_tool: &(dyn Fn(&str) -> bool + Sync),
        agent: &Arc<dyn Agent>,
        audit: Option<&PersistentAuditLog>,
    ) -> Option<QueryResponsePayload> {
        handle_playbook_query(
            payload,
            PlaybookQueryCtx {
                library,
                known_tool,
                agent,
                channel_factory: &factory(),
                audit,
                call_log: None,
                secrets: None,
                cancel: CancellationToken::new(),
            },
        )
        .await
    }

    pub(crate) fn report(outcome: &str) -> PlaybookReport {
        PlaybookReport {
            run_id: "run-1".into(),
            text: format!("Playbook probe {outcome}."),
            outcome: outcome.into(),
        }
    }

    pub(crate) fn factory() -> ChannelFactory {
        Arc::new(|_| {
            Arc::new(crate::local::LocalChannel::new("t", Vec::<u8>::new()))
                as Arc<dyn ChannelContext + Send + Sync>
        })
    }

    pub(crate) fn library(files: &[(&str, &str)]) -> (tempfile::TempDir, PlaybookLibrary) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = InstancePaths::with_home_or_default(tmp.path());
        let lib = PlaybookLibrary::open(&paths);
        let dir = paths.playbooks_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(format!("{name}.toml")), text).unwrap();
        }
        (tmp, lib)
    }

    pub(crate) async fn audit_log() -> (PersistentAuditLog, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn Storage> = RedbStorage::open(
            StorageConfig::new(dir.path().join("a.redb")),
            MasterKey::from_raw([9u8; 32]),
        )
        .await
        .unwrap();
        (
            PersistentAuditLog::open(storage, [7u8; 32]).await.unwrap(),
            dir,
        )
    }

    pub(crate) fn runs(log: &PersistentAuditLog) -> Vec<(String, String, String, String)> {
        log.entries()
            .unwrap()
            .into_iter()
            .filter_map(|e| match e.event {
                AuditEvent::PlaybookRun {
                    name,
                    run_id,
                    outcome,
                    by,
                } => Some((name, run_id, outcome, by)),
                _ => None,
            })
            .collect()
    }

    pub(crate) const PROBE: &str = r#"
name = "probe"
description = "Probe the NAS"

[[param]]
name = "host"
pattern = "[a-z0-9]+"

[[step]]
tool = "shell.exec"
input = { command = "ping -c1 {{param:host}}" }
check = { exit = 0 }
"#;

    const NESTED: &str = r#"
name = "nested"
[[step]]
tool = "playbook.run"
input = { name = "probe" }
check = "none"
[[step]]
tool = "nope.tool"
input = {}
check = "none"
"#;

    #[tokio::test]
    async fn list_names_unknown_tools_nested_runs_and_params() {
        let (_t, lib) = library(&[("probe", PROBE), ("nested", NESTED)]);
        let agent: Arc<dyn Agent> = RunRecorder::new(Ok(report("succeeded")));
        let known = |t: &str| t == "shell.exec" || t == "playbook.run";
        let r = ask(&QueryPayload::PlaybookList, Some(&lib), &known, &agent, None).await;
        let Some(QueryResponsePayload::Playbooks { playbooks }) = r else {
            panic!("{r:?}")
        };
        let names: Vec<_> = playbooks.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["nested", "probe"]);
        let nested = &playbooks[0].problems;
        assert!(
            nested
                .iter()
                .any(|p| p.contains("can't start another playbook")),
            "{nested:?}"
        );
        assert!(nested.iter().any(|p| p.contains("nope.tool")), "{nested:?}");
        let probe = &playbooks[1];
        assert!(probe.problems.is_empty(), "{:?}", probe.problems);
        assert_eq!(probe.description, "Probe the NAS");
        assert_eq!(
            probe.params,
            vec![PlaybookParamWire {
                name: "host".into(),
                pattern: Some("[a-z0-9]+".into())
            }]
        );
    }

    #[tokio::test]
    async fn show_returns_the_file_text_and_refuses_bad_names() {
        let (_t, lib) = library(&[("probe", PROBE)]);
        let agent: Arc<dyn Agent> = RunRecorder::new(Ok(report("succeeded")));
        let show = |name: &str| QueryPayload::PlaybookShow { name: name.into() };
        let r = ask(&show("probe"), Some(&lib), &|_| true, &agent, None).await;
        assert_eq!(
            r,
            Some(QueryResponsePayload::PlaybookText { text: PROBE.into() })
        );
        for bad in ["absent", "../evil"] {
            let r = ask(&show(bad), Some(&lib), &|_| true, &agent, None).await;
            assert!(
                matches!(&r, Some(QueryResponsePayload::QueryError { code, .. })
                    if code == "playbook_show_refused"),
                "{bad}: {r:?}"
            );
        }
        let r = ask(&show("probe"), None, &|_| true, &agent, None).await;
        assert!(
            matches!(&r, Some(QueryResponsePayload::QueryError { code, .. }) if code == "playbooks_unavailable"),
            "{r:?}"
        );
    }

    #[tokio::test]
    async fn run_round_trips_through_the_agent_and_is_audited_as_the_operator() {
        let (_t, lib) = library(&[("probe", PROBE)]);
        let recorder = RunRecorder::new(Ok(report("succeeded")));
        let agent: Arc<dyn Agent> = recorder.clone();
        let (log, _d) = audit_log().await;
        let params: BTreeMap<String, String> = [("host".to_string(), "nas01".to_string())]
            .into_iter()
            .collect();
        // Over the wire and back, as a front end sends it.
        let wire = serde_json::to_string(&QueryPayload::PlaybookRun {
            name: "probe".into(),
            params: params.clone(),
        })
        .unwrap();
        let payload: QueryPayload = serde_json::from_str(&wire).unwrap();
        let r = ask(&payload, Some(&lib), &|_| true, &agent, Some(&log))
            .await
            .unwrap();
        let back: QueryResponsePayload =
            serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(
            back,
            QueryResponsePayload::PlaybookReport {
                text: "Playbook probe succeeded.".into(),
                outcome: "succeeded".into(),
            }
        );
        assert_eq!(
            recorder.calls.lock().unwrap().clone(),
            vec![("probe".to_string(), params)]
        );
        assert_eq!(
            runs(&log),
            vec![(
                "probe".to_string(),
                "run-1".to_string(),
                "succeeded".to_string(),
                "operator".to_string()
            )]
        );
    }

    #[tokio::test]
    async fn a_run_that_cannot_start_is_a_query_error_and_is_audited() {
        let (_t, lib) = library(&[("probe", PROBE)]);
        let agent: Arc<dyn Agent> = RunRecorder::new(Err(
            "playbook probe can't run: missing param \"host\"".into(),
        ));
        let (log, _d) = audit_log().await;
        let payload = QueryPayload::PlaybookRun {
            name: "probe".into(),
            params: BTreeMap::new(),
        };
        let r = ask(&payload, Some(&lib), &|_| true, &agent, Some(&log)).await;
        match r {
            Some(QueryResponsePayload::QueryError { code, message }) => {
                assert_eq!(code, "playbook_refused");
                assert!(message.contains("missing param"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        let audited = runs(&log);
        assert_eq!(audited.len(), 1);
        assert_eq!(audited[0].2, "refused: couldn't start", "{audited:?}");
        assert_eq!(audited[0].3, "operator");
    }

    #[tokio::test]
    async fn other_queries_pass_and_no_library_is_unavailable() {
        let agent: Arc<dyn Agent> = RunRecorder::new(Ok(report("succeeded")));
        assert!(
            ask(&QueryPayload::NotesList, None, &|_| true, &agent, None)
                .await
                .is_none()
        );
        let r = ask(&QueryPayload::PlaybookList, None, &|_| true, &agent, None).await;
        assert!(
            matches!(&r, Some(QueryResponsePayload::QueryError { code, .. }) if code == "playbooks_unavailable"),
            "{r:?}"
        );
    }

    #[tokio::test]
    async fn an_ipc_run_gets_the_connections_token_and_runs_as_the_operator() {
        let (_t, lib) = library(&[("probe", PROBE)]);
        let recorder = RunRecorder::new(Ok(report("succeeded")));
        let agent: Arc<dyn Agent> = recorder.clone();
        let conn = CancellationToken::new();
        let payload = QueryPayload::PlaybookRun {
            name: "probe".into(),
            params: BTreeMap::new(),
        };
        handle_playbook_query(
            &payload,
            PlaybookQueryCtx {
                library: Some(&lib),
                known_tool: &|_| true,
                agent: &agent,
                channel_factory: &factory(),
                audit: None,
                call_log: None,
                secrets: None,
                cancel: conn.clone(),
            },
        )
        .await
        .unwrap();
        let runs = recorder.runs.lock().unwrap();
        assert_eq!(runs[0].0, PlaybookRunBy::Operator);
        assert!(!runs[0].1.is_cancelled());
        // The connection ending (or the daemon stopping) cancels the run's
        // token, so its next step refuses.
        conn.cancel();
        assert!(runs[0].1.is_cancelled());
    }

    fn logged(log: &CallLog, session: &str) {
        log.record(session, "fs.read", &serde_json::json!({"path": "a.txt"}));
        log.record(
            session,
            "shell.exec",
            &serde_json::json!({"command": "curl -u admin:{{secret:nas-pw}} http://nas"}),
        );
        log.record(
            session,
            "fs.write",
            &serde_json::json!({"path": "b.txt", "content": "hi"}),
        );
    }

    async fn freeze(
        lib: &PlaybookLibrary,
        log: &CallLog,
        session: &str,
        range: aivyx_ipc::protocol::PlaybookFreezeRange,
        name: &str,
    ) -> QueryResponsePayload {
        freeze_with(lib, log, session, range, name, None).await
    }

    async fn freeze_with(
        lib: &PlaybookLibrary,
        log: &CallLog,
        session: &str,
        range: aivyx_ipc::protocol::PlaybookFreezeRange,
        name: &str,
        secrets: Option<&Arc<dyn aivyx_secrets::SecretStore>>,
    ) -> QueryResponsePayload {
        let agent: Arc<dyn Agent> = RunRecorder::new(Ok(report("succeeded")));
        // Over the wire and back, as the CLI sends it.
        let wire = serde_json::to_string(&QueryPayload::PlaybookFreeze {
            session: session.into(),
            range,
            name: name.into(),
        })
        .unwrap();
        let payload: QueryPayload = serde_json::from_str(&wire).unwrap();
        let r = handle_playbook_query(
            &payload,
            PlaybookQueryCtx {
                library: Some(lib),
                known_tool: &|_| true,
                agent: &agent,
                channel_factory: &factory(),
                audit: None,
                call_log: Some(log),
                secrets,
                cancel: CancellationToken::new(),
            },
        )
        .await
        .unwrap();
        serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap()
    }

    const NAS_PW: &str = "hunter2-correct-horse";

    async fn store_with_nas_pw() -> Arc<dyn aivyx_secrets::SecretStore> {
        use aivyx_secrets::SecretStore;
        let store = aivyx_secrets::MemoryStore::default();
        store
            .set(
                "nas-pw",
                aivyx_secrets::SecretValue::new(NAS_PW.into()).unwrap(),
                aivyx_secrets::Binding {
                    tools: vec!["shell.exec".into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        Arc::new(store)
    }

    #[tokio::test]
    async fn freeze_turns_a_typed_secret_value_into_its_handle() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        let (_t, lib) = library(&[]);
        let log = CallLog::default();
        // The model typed the value itself, in a value and in a key.
        log.record(
            "s-1",
            "shell.exec",
            &serde_json::json!({"command": format!("curl -u admin:{NAS_PW} http://nas"),
                                "env": {NAS_PW: "x"}}),
        );
        let secrets = store_with_nas_pw().await;
        let r = freeze_with(
            &lib,
            &log,
            "s-1",
            PlaybookFreezeRange::Last { n: 1 },
            "probe-nas",
            Some(&secrets),
        )
        .await;
        let QueryResponsePayload::PlaybookDraft { toml } = r else {
            panic!("{r:?}")
        };
        assert!(!toml.contains(NAS_PW), "{toml}");
        let pb = aivyx_playbooks::Playbook::from_toml(&toml, "probe-nas").unwrap();
        assert_eq!(
            pb.steps[0].input["command"],
            "curl -u admin:{{secret:nas-pw}} http://nas"
        );
    }

    /// Reads fail: the freeze can't be checked for secret values, so it is
    /// refused (fail closed) and no draft comes back.
    struct UnreadableStore;
    #[async_trait::async_trait]
    impl aivyx_secrets::SecretStore for UnreadableStore {
        async fn list(&self) -> Result<Vec<aivyx_secrets::SecretInfo>, aivyx_secrets::StoreError> {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
        async fn get(
            &self,
            _: &str,
        ) -> Result<
            Option<(aivyx_secrets::SecretInfo, aivyx_secrets::SecretValue)>,
            aivyx_secrets::StoreError,
        > {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
        async fn set(
            &self,
            _: &str,
            _: aivyx_secrets::SecretValue,
            _: aivyx_secrets::Binding,
        ) -> Result<(), aivyx_secrets::StoreError> {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
        async fn bind(
            &self,
            _: &str,
            _: aivyx_secrets::Binding,
        ) -> Result<(), aivyx_secrets::StoreError> {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
        async fn remove(&self, _: &str) -> Result<bool, aivyx_secrets::StoreError> {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
        async fn touch(&self, _: &str) -> Result<(), aivyx_secrets::StoreError> {
            Err(aivyx_secrets::StoreError::Backend("locked".into()))
        }
    }

    #[tokio::test]
    async fn freeze_refuses_when_the_secret_store_cant_be_read() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        let (_t, lib) = library(&[]);
        let log = CallLog::default();
        logged(&log, "s-1");
        let secrets: Arc<dyn aivyx_secrets::SecretStore> = Arc::new(UnreadableStore);
        let r = freeze_with(
            &lib,
            &log,
            "s-1",
            PlaybookFreezeRange::Last { n: 1 },
            "p",
            Some(&secrets),
        )
        .await;
        match r {
            QueryResponsePayload::QueryError { code, message } => {
                assert_eq!(code, "playbook_freeze_refused");
                assert!(message.contains("secret store"), "{message}");
                assert!(!message.contains("locked"), "the store's own text stays out");
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn freeze_round_trips_a_draft_with_handles_and_todo_checks() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        let (_t, lib) = library(&[]);
        let log = CallLog::default();
        logged(&log, "s-1");
        let r = freeze(&lib, &log, "s-1", PlaybookFreezeRange::Last { n: 2 }, "probe-nas").await;
        let QueryResponsePayload::PlaybookDraft { toml } = r else {
            panic!("{r:?}")
        };
        let pb = aivyx_playbooks::Playbook::from_toml(&toml, "probe-nas").unwrap();
        let tools: Vec<_> = pb.steps.iter().map(|s| s.tool.as_str()).collect();
        assert_eq!(tools, ["shell.exec", "fs.write"], "the last two calls");
        assert_eq!(
            pb.steps[0].input["command"],
            "curl -u admin:{{secret:nas-pw}} http://nas",
            "the handle stays a handle"
        );
        assert!(!pb.unattended, "a draft is never unattended");
        let problems = lib.check(&pb, &|_| true);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().all(|p| p.contains("TODO")), "{problems:?}");
        // `--from/--to` picks calls numbered from 1, oldest first.
        let r = freeze(
            &lib,
            &log,
            "s-1",
            PlaybookFreezeRange::Span { from: 1, to: 2 },
            "probe-nas",
        )
        .await;
        let QueryResponsePayload::PlaybookDraft { toml } = r else {
            panic!("{r:?}")
        };
        let pb = aivyx_playbooks::Playbook::from_toml(&toml, "probe-nas").unwrap();
        let tools: Vec<_> = pb.steps.iter().map(|s| s.tool.as_str()).collect();
        assert_eq!(tools, ["fs.read", "shell.exec"]);
    }

    #[tokio::test]
    async fn freeze_refuses_out_of_range_unknown_sessions_and_bad_names() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        let (_t, lib) = library(&[]);
        let log = CallLog::default();
        logged(&log, "s-1");
        for (session, range, name) in [
            ("s-1", PlaybookFreezeRange::Last { n: 4 }, "p"),
            ("s-1", PlaybookFreezeRange::Last { n: 0 }, "p"),
            ("s-1", PlaybookFreezeRange::Span { from: 0, to: 2 }, "p"),
            ("s-1", PlaybookFreezeRange::Span { from: 3, to: 2 }, "p"),
            ("s-1", PlaybookFreezeRange::Span { from: 2, to: 4 }, "p"),
            ("absent", PlaybookFreezeRange::Last { n: 1 }, "p"),
            ("s-1", PlaybookFreezeRange::Last { n: 1 }, "../evil"),
        ] {
            let r = freeze(&lib, &log, session, range, name).await;
            assert!(
                matches!(&r, QueryResponsePayload::QueryError { code, .. }
                    if code == "playbook_freeze_refused"),
                "{session} {range:?} {name}: {r:?}"
            );
        }
    }

    #[test]
    fn select_calls_numbers_from_one_oldest_first() {
        use aivyx_ipc::protocol::PlaybookFreezeRange;
        assert_eq!(super::super::select_calls(5, PlaybookFreezeRange::Last { n: 2 }), Ok(3..5));
        assert_eq!(super::super::select_calls(5, PlaybookFreezeRange::Last { n: 5 }), Ok(0..5));
        assert_eq!(
            super::super::select_calls(5, PlaybookFreezeRange::Span { from: 2, to: 2 }),
            Ok(1..2)
        );
        let err = super::super::select_calls(3, PlaybookFreezeRange::Last { n: 4 }).unwrap_err();
        assert!(err.contains("only 3 recorded calls"), "{err}");
        assert!(super::super::select_calls(0, PlaybookFreezeRange::Last { n: 1 }).is_err());
    }
}

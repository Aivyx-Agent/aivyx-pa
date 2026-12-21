//! Playbooks (A28) — the operator's IPC queries over the library. Answered
//! by the connection loop before `handle_query`; a payload that isn't a
//! playbook query yields `None`. `PlaybookRun` is the operator asking for a
//! run, so it is its own approval: the agent plans it and runs every step
//! through the normal per-call path (`Agent::run_playbook`), and the run is
//! audited as `PlaybookRun { by: "operator" }`.

use std::sync::Arc;

use aivyx_audit::PersistentAuditLog;
use aivyx_core::{Agent, PLAYBOOK_RUN_TOOL};
use aivyx_ipc::protocol::{
    PlaybookEntryWire, PlaybookParamWire, QueryPayload, QueryResponsePayload,
};

use super::{BY_OPERATOR, PlaybookLibrary, run_audited};
use crate::daemon_ipc::FrontendType;
use crate::daemon_server::ChannelFactory;

fn error(code: &str, message: impl Into<String>) -> QueryResponsePayload {
    QueryResponsePayload::QueryError {
        code: code.into(),
        message: message.into(),
    }
}

/// The library as listed, each entry with every problem that stops it from
/// running: the crate's validation with `known_tool` (the daemon's tool
/// registry) and a step that would start another playbook.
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
            let mut problems: Vec<String> = library
                .problems(&pb, known_tool, &|_| true)
                .iter()
                .map(|p| p.to_string())
                .collect();
            for (i, step) in pb.steps.iter().enumerate() {
                if step.tool == PLAYBOOK_RUN_TOOL {
                    problems.push(format!(
                        "step {}: a playbook can't start another playbook",
                        i + 1
                    ));
                }
            }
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

/// `None` for a payload that isn't a playbook query.
pub async fn handle_playbook_query(
    payload: &QueryPayload,
    library: Option<&PlaybookLibrary>,
    known_tool: &(dyn Fn(&str) -> bool + Sync),
    agent: &Arc<dyn Agent>,
    channel_factory: &ChannelFactory,
    audit: Option<&PersistentAuditLog>,
) -> Option<QueryResponsePayload> {
    if !matches!(
        payload,
        QueryPayload::PlaybookList | QueryPayload::PlaybookRun { .. }
    ) {
        return None;
    }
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
        QueryPayload::PlaybookRun { name, params } => {
            let channel = channel_factory(FrontendType::Local);
            match run_audited(
                agent.as_ref(),
                name,
                params.clone(),
                channel.as_ref(),
                BY_OPERATOR,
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
        answer: Result<PlaybookReport, String>,
    }

    impl RunRecorder {
        pub(crate) fn new(answer: Result<PlaybookReport, String>) -> Arc<Self> {
            Arc::new(Self {
                id: AgentId::new(),
                caps: CapabilitySet::empty(),
                calls: Mutex::new(Vec::new()),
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
            _channel: &dyn ChannelContext,
        ) -> Result<PlaybookReport, String> {
            self.calls.lock().unwrap().push((name.to_string(), params));
            self.answer.clone()
        }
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
        let r = handle_playbook_query(
            &QueryPayload::PlaybookList,
            Some(&lib),
            &known,
            &agent,
            &factory(),
            None,
        )
        .await;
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
        let r = handle_playbook_query(
            &payload,
            Some(&lib),
            &|_| true,
            &agent,
            &factory(),
            Some(&log),
        )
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
        let r = handle_playbook_query(
            &QueryPayload::PlaybookRun {
                name: "probe".into(),
                params: BTreeMap::new(),
            },
            Some(&lib),
            &|_| true,
            &agent,
            &factory(),
            Some(&log),
        )
        .await;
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
            handle_playbook_query(
                &QueryPayload::NotesList,
                None,
                &|_| true,
                &agent,
                &factory(),
                None
            )
            .await
            .is_none()
        );
        let r = handle_playbook_query(
            &QueryPayload::PlaybookList,
            None,
            &|_| true,
            &agent,
            &factory(),
            None,
        )
        .await;
        assert!(
            matches!(&r, Some(QueryResponsePayload::QueryError { code, .. }) if code == "playbooks_unavailable"),
            "{r:?}"
        );
    }
}

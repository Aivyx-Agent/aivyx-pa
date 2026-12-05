//! Field notes — the operator's IPC queries over the notebook. Answered by
//! the connection loop before `handle_query`; a payload that isn't a notes
//! query yields `None`. Everything but `Propose` is operator-only, and the
//! operator channel never proposes: proposals come from the model's tool.
//!
//! Values may appear in responses (the operator owns them) but never in an
//! audit record or log line.

use std::sync::Arc;

use aivyx_audit::{AuditEvent, AuditWriter, PersistentAuditLog};
use aivyx_fieldnotes::{
    NotesStore, Op, OpResult, Refusal, StoreError, Visibility, now_secs, parse_import,
    scrubber_from,
};
use aivyx_ipc::protocol::{NewTargetWire, QueryPayload, QueryResponsePayload};
use aivyx_secrets::{Scrubber, SecretStore};

use super::NotesCatalog;

fn error(code: &str, message: &str) -> QueryResponsePayload {
    QueryResponsePayload::QueryError {
        code: code.into(),
        message: message.into(),
    }
}

/// A store failure goes back generic: the detail stays out of the wire.
fn store_error(_: &StoreError) -> QueryResponsePayload {
    error("notes_unavailable", "the field-notes store couldn't be read or written")
}

/// What the operator hears for a proposal id that is gone: replaced by a
/// newer proposal for the same fact, or already approved or rejected.
pub fn replaced_text(id: u64) -> String {
    format!("proposal {id} was replaced or already reviewed")
}

/// The operator-facing refusal text. A conflict carries the current value
/// (the operator owns it); every other refusal's text holds no value.
fn refusal_text(r: &Refusal) -> String {
    match r {
        Refusal::Conflict { current: Some(c) } => format!("changed: current value is {c}"),
        Refusal::Conflict { current: None } => "changed: the fact no longer exists".into(),
        // A re-proposal replaces a pending one under a new id (crate 0.1.4),
        // so an approve or reject of the old id lands here.
        Refusal::UnknownProposal(id) => replaced_text(*id),
        other => other.to_string(),
    }
}

async fn scrubber(secrets: Option<&Arc<dyn SecretStore>>) -> Result<Scrubber, StoreError> {
    match secrets {
        Some(s) => scrubber_from(s.as_ref()).await,
        // Sessions not wired for secrets stay unwired here.
        None => Ok(Scrubber::default()),
    }
}

/// An import's label ends up in the audit chain, so another IPC client
/// can't choose it freely: the file's basename, at most 200 characters.
fn import_label(file: &str) -> String {
    let base = std::path::Path::new(file)
        .file_name()
        .map_or_else(|| "import".to_string(), |n| n.to_string_lossy().into_owned());
    base.chars().take(200).collect()
}

/// What to audit once `op` succeeded with `result`. Names only, never values.
fn audit_event(op: &Op, result: &OpResult) -> Option<AuditEvent> {
    let changed = |op: &str, target: &str, key: Option<&str>| AuditEvent::FieldNoteChanged {
        op: op.into(),
        target: target.into(),
        key: key.map(String::from),
    };
    Some(match (op, result) {
        (Op::Approve { value, .. }, OpResult::Approved { target, key }) => {
            AuditEvent::FieldNoteApproved {
                target: target.clone(),
                key: key.clone(),
                edited: value.is_some(),
            }
        }
        (Op::Reject { .. }, OpResult::Rejected { target, key }) => AuditEvent::FieldNoteRejected {
            target: target.clone(),
            key: key.clone(),
        },
        (Op::SetFact { target, key, .. }, _) => changed("set", target, Some(key)),
        (Op::RemoveFact { target, key }, _) => changed("remove", target, Some(key)),
        (Op::SetExpiry { target, key, .. }, _) => changed("expiry", target, Some(key)),
        (Op::UpsertTarget { name, .. }, _) => changed("target", name, None),
        (Op::RemoveTarget { name }, _) => changed("remove_target", name, None),
        (Op::Import { file, .. }, _) => changed("import", file, None),
        _ => return None,
    })
}

/// `None` for a payload that isn't a notes query.
pub async fn handle_notes_query(
    payload: &QueryPayload,
    store: Option<&Arc<dyn NotesStore>>,
    secrets: Option<&Arc<dyn SecretStore>>,
    catalog: &NotesCatalog,
    audit: Option<&PersistentAuditLog>,
) -> Option<QueryResponsePayload> {
    if !matches!(
        payload,
        QueryPayload::NotesList
            | QueryPayload::NotesOp { .. }
            | QueryPayload::NotesImportPreview { .. }
            | QueryPayload::NotesExport
    ) {
        return None;
    }
    let Some(store) = store else {
        return Some(error(
            "notes_unavailable",
            "field notes aren't available on this daemon",
        ));
    };
    Some(match payload {
        QueryPayload::NotesList => match store.load().await {
            Ok(notebook) => QueryResponsePayload::Notes { notebook },
            Err(e) => store_error(&e),
        },
        QueryPayload::NotesExport => match store.load().await {
            Ok(nb) => QueryResponsePayload::NotesExported {
                toml: aivyx_fieldnotes::export(&nb, &Visibility::All),
            },
            Err(e) => store_error(&e),
        },
        QueryPayload::NotesImportPreview { toml } => {
            let nb = match store.load().await {
                Ok(nb) => nb,
                Err(e) => return Some(store_error(&e)),
            };
            let scrub = match scrubber(secrets).await {
                Ok(s) => s,
                Err(e) => return Some(store_error(&e)),
            };
            match parse_import(toml, &nb, &scrub) {
                Ok(d) => QueryResponsePayload::NotesImportDiff {
                    added: d.added,
                    changed: d.changed,
                    unchanged: d.unchanged,
                    new_targets: d
                        .new_targets
                        .into_iter()
                        .map(|t| NewTargetWire {
                            name: t.name,
                            kind: t.kind,
                            description: t.description,
                            default_ttl_days: t.default_ttl_days,
                        })
                        .collect(),
                },
                // A refusal here is a normal answer (the file is bad), and its
                // text never holds a value.
                Err(r) => error("notes_refused", &refusal_text(&r)),
            }
        }
        QueryPayload::NotesOp { op } => {
            if !op.is_operator_only() {
                return Some(QueryResponsePayload::NotesOpResult {
                    result: Err("the operator channel doesn't propose".into()),
                });
            }
            let scrub = match scrubber(secrets).await {
                Ok(s) => s,
                Err(e) => return Some(store_error(&e)),
            };
            let mut op = op.clone();
            if let Op::Import { file, .. } = &mut op {
                *file = import_label(file);
            }
            let op = &op;
            match store.apply(op.clone(), &scrub, now_secs()).await {
                Err(e) => store_error(&e),
                Ok(Err(r)) => QueryResponsePayload::NotesOpResult {
                    result: Err(refusal_text(&r)),
                },
                Ok(Ok(result)) => {
                    catalog.refresh(store.as_ref()).await;
                    if let Some(log) = audit
                        && let Some(event) = audit_event(op, &result)
                        && let Err(e) = log.append(event)
                    {
                        eprintln!("aivyx-pa field notes: couldn't audit: {e}");
                    }
                    QueryResponsePayload::NotesOpResult { result: Ok(result) }
                }
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_crypto::MasterKey;
    use aivyx_fieldnotes::{MemoryStore, ProposalRequest, TargetKind};
    use aivyx_storage::{RedbStorage, Storage, StorageConfig};

    fn store() -> Arc<dyn NotesStore> {
        Arc::new(MemoryStore::default())
    }

    fn op(op: Op) -> QueryPayload {
        QueryPayload::NotesOp { op }
    }

    fn done(r: Option<QueryResponsePayload>) -> Result<OpResult, String> {
        match r {
            Some(QueryResponsePayload::NotesOpResult { result }) => result,
            other => panic!("unexpected {other:?}"),
        }
    }

    fn upsert(name: &str) -> Op {
        Op::UpsertTarget {
            name: name.into(),
            kind: TargetKind::Host,
            description: Some("a box".into()),
            default_ttl_days: None,
        }
    }

    fn proposal(key: &str, value: &str) -> Op {
        Op::Propose {
            request: ProposalRequest {
                target: "web01".into(),
                kind: None,
                key: key.into(),
                value: value.into(),
                reason: "seen".into(),
                evidence: None,
                session: "s1".into(),
            },
            citation: None,
        }
    }

    async fn audit_log() -> (PersistentAuditLog, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn Storage> = RedbStorage::open(
            StorageConfig::new(dir.path().join("a.redb")),
            MasterKey::from_raw([9u8; 32]),
        )
        .await
        .unwrap();
        (PersistentAuditLog::open(storage, [7u8; 32]).await.unwrap(), dir)
    }

    #[tokio::test]
    async fn propose_over_the_operator_channel_is_refused() {
        let s = store();
        let r = done(
            handle_notes_query(&op(proposal("os", "debian")), Some(&s), None, &NotesCatalog::default(), None)
                .await,
        );
        assert_eq!(r.unwrap_err(), "the operator channel doesn't propose");
        assert!(s.load().await.unwrap().queue.is_empty());
    }

    #[tokio::test]
    async fn approve_emits_the_audit_event_and_refreshes_the_catalog() {
        let s = store();
        let cat = NotesCatalog::default();
        let (log, _d) = audit_log().await;
        let scrub = Scrubber::default();
        s.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        s.apply(proposal("os", "debian"), &scrub, 2).await.unwrap().unwrap();
        let r = done(
            handle_notes_query(
                &op(Op::Approve { id: 1, value: Some("debian 12".into()), force: false }),
                Some(&s),
                None,
                &cat,
                Some(&log),
            )
            .await,
        );
        assert_eq!(
            r.unwrap(),
            OpResult::Approved { target: "web01".into(), key: "os".into() }
        );
        let events: Vec<AuditEvent> = log.entries().unwrap().into_iter().map(|e| e.event).collect();
        assert!(
            events.iter().any(|e| matches!(e, AuditEvent::FieldNoteApproved { target, key, edited }
                if target == "web01" && key == "os" && *edited)),
            "{events:?}"
        );
        let block = cat.prompt_block().expect("the catalog was refreshed");
        assert!(block.contains("1 fact"), "{block}");
        // Reject emits its own event.
        s.apply(proposal("kernel", "6.1"), &Scrubber::default(), 3).await.unwrap().unwrap();
        done(handle_notes_query(&op(Op::Reject { id: 2 }), Some(&s), None, &cat, Some(&log)).await).unwrap();
        let events: Vec<AuditEvent> = log.entries().unwrap().into_iter().map(|e| e.event).collect();
        assert!(events.iter().any(|e| matches!(e, AuditEvent::FieldNoteRejected { key, .. } if key == "kernel")));
        // A refusal audits nothing.
        let n = events.len();
        assert!(done(handle_notes_query(&op(Op::Reject { id: 99 }), Some(&s), None, &cat, Some(&log)).await).is_err());
        assert_eq!(log.entries().unwrap().len(), n);
    }

    #[tokio::test]
    async fn operator_changes_are_audited_without_values() {
        let s = store();
        let cat = NotesCatalog::default();
        let (log, _d) = audit_log().await;
        let ops = [
            upsert("web01"),
            Op::SetFact { target: "web01".into(), key: "os".into(), value: "debian-private-value".into() },
            Op::SetExpiry { target: "web01".into(), key: "os".into(), expires_at: None },
            Op::RemoveFact { target: "web01".into(), key: "os".into() },
            Op::RemoveTarget { name: "web01".into() },
        ];
        for o in ops {
            done(handle_notes_query(&op(o), Some(&s), None, &cat, Some(&log)).await).unwrap();
        }
        let got: Vec<(String, String, Option<String>)> = log
            .entries()
            .unwrap()
            .into_iter()
            .filter_map(|e| match e.event {
                AuditEvent::FieldNoteChanged { op, target, key } => Some((op, target, key)),
                _ => None,
            })
            .collect();
        let ops: Vec<&str> = got.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(ops, ["target", "set", "expiry", "remove", "remove_target"]);
        let all = format!("{:?}", log.entries().unwrap());
        assert!(!all.contains("debian-private-value"), "values never reach the audit log");
    }

    #[tokio::test]
    async fn a_replaced_proposals_old_id_says_so() {
        let s = store();
        let cat = NotesCatalog::default();
        let scrub = Scrubber::default();
        s.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        s.apply(proposal("os", "debian"), &scrub, 2).await.unwrap().unwrap();
        // A re-proposal for the same fact replaces #1 with a new id.
        s.apply(proposal("os", "ubuntu"), &scrub, 3).await.unwrap().unwrap();
        assert_eq!(s.load().await.unwrap().queue[0].id, 2);
        for o in [Op::Approve { id: 1, value: None, force: false }, Op::Reject { id: 1 }] {
            let r = done(handle_notes_query(&op(o), Some(&s), None, &cat, None).await);
            assert_eq!(r.unwrap_err(), "proposal 1 was replaced or already reviewed");
        }
        assert_eq!(s.load().await.unwrap().queue.len(), 1);
    }

    #[tokio::test]
    async fn a_conflict_is_the_changed_string() {
        let s = store();
        let cat = NotesCatalog::default();
        let scrub = Scrubber::default();
        s.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        s.apply(
            Op::SetFact { target: "web01".into(), key: "os".into(), value: "debian".into() },
            &scrub,
            1,
        )
        .await
        .unwrap()
        .unwrap();
        s.apply(proposal("os", "ubuntu"), &scrub, 2).await.unwrap().unwrap();
        // The fact moves after the proposal was queued.
        s.apply(
            Op::SetFact { target: "web01".into(), key: "os".into(), value: "alpine".into() },
            &scrub,
            3,
        )
        .await
        .unwrap()
        .unwrap();
        let r = done(
            handle_notes_query(&op(Op::Approve { id: 1, value: None, force: false }), Some(&s), None, &cat, None).await,
        );
        assert_eq!(r.unwrap_err(), "changed: current value is alpine");
    }

    #[tokio::test]
    async fn approving_over_a_changed_fact_needs_force() {
        let s = store();
        let cat = NotesCatalog::default();
        let scrub = Scrubber::default();
        let (log, _d) = audit_log().await;
        let set = |v: &str| Op::SetFact { target: "web01".into(), key: "os".into(), value: v.into() };
        s.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        s.apply(set("debian"), &scrub, 1).await.unwrap().unwrap();
        s.apply(proposal("os", "ubuntu"), &scrub, 2).await.unwrap().unwrap();
        s.apply(set("alpine"), &scrub, 3).await.unwrap().unwrap();
        for _ in 0..2 {
            let r = done(
                handle_notes_query(
                    &op(Op::Approve { id: 1, value: None, force: false }),
                    Some(&s),
                    None,
                    &cat,
                    Some(&log),
                )
                .await,
            );
            assert_eq!(r.unwrap_err(), "changed: current value is alpine");
        }
        assert!(!log.entries().unwrap().iter().any(|e| matches!(e.event, AuditEvent::FieldNoteApproved { .. })));
        let r = done(
            handle_notes_query(
                &op(Op::Approve { id: 1, value: None, force: true }),
                Some(&s),
                None,
                &cat,
                Some(&log),
            )
            .await,
        );
        assert_eq!(r.unwrap(), OpResult::Approved { target: "web01".into(), key: "os".into() });
        assert!(log.entries().unwrap().iter().any(|e| matches!(&e.event,
            AuditEvent::FieldNoteApproved { target, key, edited } if target == "web01" && key == "os" && !*edited)));
        assert_eq!(s.load().await.unwrap().targets["web01"].facts["os"].value, "ubuntu");
    }

    #[tokio::test]
    async fn the_import_label_is_a_capped_basename() {
        let cat = NotesCatalog::default();
        let (log, _d) = audit_log().await;
        let src = store();
        let scrub = Scrubber::default();
        src.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        let toml = aivyx_fieldnotes::export(&src.load().await.unwrap(), &Visibility::All);
        let long = format!("/etc/../{}", "a".repeat(500));
        for file in [long.as_str(), "/home/me/secrets/notes.toml"] {
            // A fresh store each time, so the second import isn't a no-op.
            let s = store();
            done(
                handle_notes_query(
                    &op(Op::Import { toml: toml.clone(), file: file.into() }),
                    Some(&s),
                    None,
                    &cat,
                    Some(&log),
                )
                .await,
            )
            .unwrap();
        }
        let labels: Vec<String> = log
            .entries()
            .unwrap()
            .into_iter()
            .filter_map(|e| match e.event {
                AuditEvent::FieldNoteChanged { op, target, .. } if op == "import" => Some(target),
                _ => None,
            })
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert_eq!(labels[0].len(), 200);
        assert_eq!(labels[1], "notes.toml");
    }

    #[tokio::test]
    async fn list_export_and_import_preview_then_apply() {
        let s = store();
        let cat = NotesCatalog::default();
        let scrub = Scrubber::default();
        s.apply(upsert("web01"), &scrub, 1).await.unwrap().unwrap();
        s.apply(
            Op::SetFact { target: "web01".into(), key: "os".into(), value: "debian".into() },
            &scrub,
            1,
        )
        .await
        .unwrap()
        .unwrap();
        let Some(QueryResponsePayload::Notes { notebook }) =
            handle_notes_query(&QueryPayload::NotesList, Some(&s), None, &cat, None).await
        else {
            panic!("expected Notes");
        };
        assert!(notebook.targets["web01"].facts.contains_key("os"));
        let Some(QueryResponsePayload::NotesExported { toml }) =
            handle_notes_query(&QueryPayload::NotesExport, Some(&s), None, &cat, None).await
        else {
            panic!("expected NotesExported");
        };
        assert!(toml.contains("debian"));

        // A second daemon's store imports that export, after a preview.
        let t = store();
        let preview = QueryPayload::NotesImportPreview { toml: toml.clone() };
        let Some(QueryResponsePayload::NotesImportDiff { added, new_targets, unchanged, .. }) =
            handle_notes_query(&preview, Some(&t), None, &cat, None).await
        else {
            panic!("expected NotesImportDiff");
        };
        assert_eq!(added, vec![("web01".to_string(), "os".to_string(), "debian".to_string())]);
        assert_eq!(unchanged, 0);
        assert_eq!(new_targets.len(), 1);
        assert_eq!(new_targets[0].kind, TargetKind::Host);
        assert_eq!(new_targets[0].description.as_deref(), Some("a box"));
        // The preview changed nothing.
        assert!(t.load().await.unwrap().targets.is_empty());
        let (log, _d) = audit_log().await;
        let r = done(
            handle_notes_query(
                &op(Op::Import { toml, file: "notes.toml".into() }),
                Some(&t),
                None,
                &cat,
                Some(&log),
            )
            .await,
        );
        assert!(matches!(r.unwrap(), OpResult::Imported { summary } if summary.added == 1));
        assert!(t.load().await.unwrap().targets["web01"].facts.contains_key("os"));
        assert!(log.entries().unwrap().iter().any(|e| matches!(&e.event,
            AuditEvent::FieldNoteChanged { op, target, key } if op == "import" && target == "notes.toml" && key.is_none())));
        // The catalog follows the import.
        assert!(cat.prompt_block().is_some());
        // A bad file is refused without a value in the message.
        let bad = QueryPayload::NotesImportPreview { toml: "nonsense".into() };
        assert!(matches!(
            handle_notes_query(&bad, Some(&t), None, &cat, None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "notes_refused"
        ));
    }

    #[tokio::test]
    async fn other_payloads_pass_and_a_missing_store_is_unavailable() {
        let cat = NotesCatalog::default();
        assert!(handle_notes_query(&QueryPayload::SecretList, None, None, &cat, None).await.is_none());
        assert!(matches!(
            handle_notes_query(&QueryPayload::NotesList, None, None, &cat, None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "notes_unavailable"
        ));
    }

    #[tokio::test]
    async fn a_secret_shaped_value_is_refused_without_echo() {
        let s = store();
        let secrets: Arc<dyn SecretStore> = Arc::new(aivyx_secrets::MemoryStore::default());
        aivyx_secrets::SecretStore::set(
            secrets.as_ref(),
            "pw",
            aivyx_secrets::SecretValue::new("hunter2-secret".into()).unwrap(),
            aivyx_secrets::Binding { tools: vec!["shell.exec".into()], ..Default::default() },
        )
        .await
        .unwrap();
        let cat = NotesCatalog::default();
        done(handle_notes_query(&op(upsert("web01")), Some(&s), Some(&secrets), &cat, None).await).unwrap();
        let r = done(
            handle_notes_query(
                &op(Op::SetFact { target: "web01".into(), key: "pw".into(), value: "hunter2-secret".into() }),
                Some(&s),
                Some(&secrets),
                &cat,
                None,
            )
            .await,
        );
        let msg = r.unwrap_err();
        assert!(!msg.contains("hunter2"), "{msg}");
    }
}

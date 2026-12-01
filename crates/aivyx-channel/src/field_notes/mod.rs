//! pa's storage for field notes (`KeyDomain::FieldNotes`): the whole notebook
//! as one record, so every change is one atomic put.

pub mod ipc;
mod tools;
pub use tools::{FieldNotesProposeTool, FieldNotesReadTool};

use std::sync::{Arc, RwLock};

use aivyx_fieldnotes::{
    Notebook, NotesStore, Op, OpResult, Refusal, StoreError, Visibility, decode, encode,
};
use aivyx_secrets::Scrubber;
use aivyx_storage::DomainHandle;

const RECORD: &[u8] = b"notebook";

/// The rendered prompt index (target names, kinds, fact counts — never
/// values), read by the synchronous planner factories and refreshed at
/// start-up, after an operator op, and after a proposal refreshes a fact.
/// Clones share one block.
#[derive(Clone, Default)]
pub struct NotesCatalog(Arc<RwLock<Option<String>>>);

impl NotesCatalog {
    pub async fn refresh(&self, store: &dyn NotesStore) {
        let block = match store.load().await {
            Ok(nb) => aivyx_fieldnotes::prompt_index(
                &nb,
                &Visibility::All,
                ("field_notes.read", "field_notes.propose"),
                aivyx_fieldnotes::now_secs(),
            ),
            // The error text is not logged: a store error can carry detail
            // we don't want in a log, and the block is simply absent.
            Err(_) => {
                eprintln!("aivyx-pa field notes: couldn't load the notebook for the prompt index");
                None
            }
        };
        *self.0.write().unwrap() = block;
    }

    pub fn prompt_block(&self) -> Option<String> {
        self.0.read().unwrap().clone()
    }
}

pub struct PaNotesStore {
    handle: DomainHandle,
    /// Held across get, apply and put so concurrent writers never lose an
    /// update.
    lock: tokio::sync::Mutex<()>,
}

fn backend(e: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(e.to_string())
}

impl PaNotesStore {
    pub fn new(handle: DomainHandle) -> Self {
        Self {
            handle,
            lock: tokio::sync::Mutex::new(()),
        }
    }

    async fn read(&self) -> Result<Notebook, StoreError> {
        match self.handle.get(RECORD).await.map_err(backend)? {
            None => Ok(Notebook::default()),
            Some(bytes) => decode(&bytes),
        }
    }
}

#[async_trait::async_trait]
impl NotesStore for PaNotesStore {
    async fn load(&self) -> Result<Notebook, StoreError> {
        self.read().await
    }

    async fn apply(
        &self,
        op: Op,
        scrubber: &Scrubber,
        now: u64,
    ) -> Result<Result<OpResult, Refusal>, StoreError> {
        let _guard = self.lock.lock().await;
        let mut nb = self.read().await?;
        match nb.apply(op, scrubber, now) {
            Ok(r) => {
                self.handle
                    .put(RECORD, &encode(&nb))
                    .await
                    .map_err(backend)?;
                Ok(Ok(r))
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_crypto::MasterKey;
    use aivyx_fieldnotes::ProposalRequest;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};
    use std::sync::Arc;

    async fn test_store() -> (Arc<PaNotesStore>, DomainHandle, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn Storage> = RedbStorage::open(
            StorageConfig::new(dir.path().join("s.redb")),
            MasterKey::from_raw([4u8; 32]),
        )
        .await
        .unwrap();
        (
            Arc::new(PaNotesStore::new(storage.domain(KeyDomain::FieldNotes))),
            storage.domain(KeyDomain::FieldNotes),
            dir,
        )
    }

    fn propose(key: &str, value: &str) -> Op {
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

    #[tokio::test]
    async fn the_catalog_follows_the_store_and_clones_share_one_block() {
        let store = aivyx_fieldnotes::MemoryStore::default();
        let scrub = Scrubber::default();
        let catalog = NotesCatalog::default();
        let clone = catalog.clone();
        catalog.refresh(&store).await;
        assert!(clone.prompt_block().is_none());
        store
            .apply(
                Op::UpsertTarget {
                    name: "vm".into(),
                    kind: aivyx_fieldnotes::TargetKind::Host,
                    description: None,
                    default_ttl_days: None,
                },
                &scrub,
                1,
            )
            .await
            .unwrap()
            .unwrap();
        catalog.refresh(&store).await;
        let before = clone.prompt_block().expect("a target is indexed");
        assert!(before.contains("vm") && before.contains("0 facts"), "{before}");
        store
            .apply(
                Op::SetFact {
                    target: "vm".into(),
                    key: "address".into(),
                    value: "10.0.0.5".into(),
                },
                &scrub,
                2,
            )
            .await
            .unwrap()
            .unwrap();
        clone.refresh(&store).await;
        let after = catalog.prompt_block().unwrap();
        assert_ne!(before, after);
        assert!(after.contains("1 fact"), "{after}");
        assert!(!after.contains("10.0.0.5"), "values never enter the index");
    }

    #[tokio::test]
    async fn round_trip() {
        let (store, _h, _d) = test_store().await;
        assert_eq!(store.load().await.unwrap(), Notebook::default());
        let r = store
            .apply(propose("os", "debian"), &Scrubber::default(), 1000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r, OpResult::Queued { id: 1 });
        let nb = store.load().await.unwrap();
        assert_ne!(nb, Notebook::default());
    }

    #[tokio::test]
    async fn refusal_leaves_storage_untouched() {
        let (store, h, _d) = test_store().await;
        let r = store
            .apply(propose("Bad Key!", "x"), &Scrubber::default(), 1000)
            .await
            .unwrap();
        assert!(r.is_err());
        assert!(h.get(RECORD).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn corrupt_record_is_an_error_not_an_empty_notebook() {
        let (store, h, _d) = test_store().await;
        h.put(RECORD, b"{x").await.unwrap();
        assert!(matches!(store.load().await, Err(StoreError::Corrupt(_))));
        assert!(
            store
                .apply(propose("os", "debian"), &Scrubber::default(), 1000)
                .await
                .is_err()
        );
        assert_eq!(h.get(RECORD).await.unwrap().unwrap(), b"{x");
    }

    #[tokio::test]
    async fn concurrent_proposals_both_land() {
        let (store, _h, _d) = test_store().await;
        let mut tasks = Vec::new();
        for k in ["os", "kernel"] {
            let s = store.clone();
            tasks.push(tokio::spawn(async move {
                s.apply(propose(k, "v"), &Scrubber::default(), 1000)
                    .await
                    .unwrap()
                    .unwrap()
            }));
        }
        let mut ids = Vec::new();
        for t in tasks {
            match t.await.unwrap() {
                OpResult::Queued { id } => ids.push(id),
                other => panic!("unexpected {other:?}"),
            }
        }
        ids.sort();
        assert_eq!(ids, vec![1, 2]);
    }
}

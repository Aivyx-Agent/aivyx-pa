//! pa's storage for field notes (`KeyDomain::FieldNotes`): the whole notebook
//! as one record, so every change is one atomic put.

mod tools;
pub use tools::{FieldNotesProposeTool, FieldNotesReadTool};

use aivyx_fieldnotes::{Notebook, NotesStore, Op, OpResult, Refusal, StoreError, decode, encode};
use aivyx_secrets::Scrubber;
use aivyx_storage::DomainHandle;

const RECORD: &[u8] = b"notebook";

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

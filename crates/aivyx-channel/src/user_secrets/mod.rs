//! The operator's named secrets (`KeyDomain::UserSecrets`), for secret
//! handles (Operator chapter, A26). Separate from `KeyDomain::Secrets`, which
//! holds pa's own config secrets and is never reachable through a handle.

use std::sync::{Arc, RwLock};

use aivyx_secrets::store::{check_new, now_ms};
use aivyx_secrets::{Binding, SecretInfo, SecretStore, SecretValue, StoreError};
use aivyx_storage::DomainHandle;

pub mod ipc;

pub struct UserSecretStore {
    h: DomainHandle,
}

fn key(kind: &str, name: &str) -> Vec<u8> {
    format!("{kind}\0{name}").into_bytes()
}

fn backend(e: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(e.to_string())
}

impl UserSecretStore {
    pub fn new(h: DomainHandle) -> Self {
        Self { h }
    }
    async fn info(&self, name: &str) -> Result<Option<SecretInfo>, StoreError> {
        match self.h.get(&key("info", name)).await.map_err(backend)? {
            Some(b) => Ok(Some(serde_json::from_slice(&b).map_err(backend)?)),
            None => Ok(None),
        }
    }
    async fn put_info(&self, info: &SecretInfo) -> Result<(), StoreError> {
        let b = serde_json::to_vec(info).map_err(backend)?;
        self.h
            .put(&key("info", &info.name), &b)
            .await
            .map_err(backend)
    }
}

#[async_trait::async_trait]
impl SecretStore for UserSecretStore {
    async fn list(&self) -> Result<Vec<SecretInfo>, StoreError> {
        let rows = self.h.scan_prefix(b"info\0").await.map_err(backend)?;
        rows.into_iter()
            .map(|(_, v)| serde_json::from_slice(&v).map_err(backend))
            .collect()
    }
    async fn get(&self, name: &str) -> Result<Option<(SecretInfo, SecretValue)>, StoreError> {
        let Some(info) = self.info(name).await? else {
            return Ok(None);
        };
        let Some(raw) = self.h.get(&key("value", name)).await.map_err(backend)? else {
            return Ok(None);
        };
        let value = String::from_utf8(raw).map_err(backend)?;
        Ok(Some((info, SecretValue::new(value)?)))
    }
    async fn set(
        &self,
        name: &str,
        value: SecretValue,
        binding: Binding,
    ) -> Result<(), StoreError> {
        check_new(name, &binding)?;
        let created_at = self
            .info(name)
            .await?
            .map(|i| i.created_at)
            .unwrap_or_else(now_ms);
        self.h
            .put(&key("value", name), value.expose().as_bytes())
            .await
            .map_err(backend)?;
        self.put_info(&SecretInfo {
            name: name.into(),
            binding,
            created_at,
            last_used: None,
        })
        .await
    }
    async fn bind(&self, name: &str, binding: Binding) -> Result<(), StoreError> {
        binding.validate()?;
        let mut info = self
            .info(name)
            .await?
            .ok_or_else(|| StoreError::NotFound(name.into()))?;
        info.binding = binding;
        self.put_info(&info).await
    }
    async fn remove(&self, name: &str) -> Result<bool, StoreError> {
        let had = self.info(name).await?.is_some();
        self.h.delete(&key("value", name)).await.map_err(backend)?;
        self.h.delete(&key("info", name)).await.map_err(backend)?;
        Ok(had)
    }
    async fn touch(&self, name: &str) -> Result<(), StoreError> {
        if let Some(mut info) = self.info(name).await? {
            info.last_used = Some(now_ms());
            self.put_info(&info).await?;
        }
        Ok(())
    }
}

/// Names and bindings (never values) for the system-prompt block. Read by
/// the planner factory, which is synchronous; refreshed after every change.
#[derive(Clone, Default)]
pub struct SecretCatalog(Arc<RwLock<Vec<SecretInfo>>>);

impl SecretCatalog {
    pub async fn refresh(&self, store: &dyn SecretStore) {
        match store.list().await {
            Ok(list) => *self.0.write().unwrap() = list,
            Err(e) => eprintln!("aivyx-pa secrets: couldn't list secrets: {e}"),
        }
    }
    pub fn snapshot(&self) -> Vec<SecretInfo> {
        self.0.read().unwrap().clone()
    }
    pub fn prompt_block(&self) -> Option<String> {
        aivyx_secrets::prompt_block(&self.snapshot())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};

    async fn test_store() -> (UserSecretStore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage: Arc<dyn Storage> = RedbStorage::open(
            StorageConfig::new(dir.path().join("s.redb")),
            MasterKey::from_raw([3u8; 32]),
        )
        .await
        .unwrap();
        (
            UserSecretStore::new(storage.domain(KeyDomain::UserSecrets)),
            dir,
        )
    }

    #[tokio::test]
    async fn values_and_info_round_trip_encrypted() {
        let (store, _dir) = test_store().await;
        let b = Binding {
            tools: vec!["ssh.exec".into()],
            ..Default::default()
        };
        store
            .set(
                "kvm-admin",
                SecretValue::new("p4ssw0rd!".into()).unwrap(),
                b.clone(),
            )
            .await
            .unwrap();
        let (info, v) = store.get("kvm-admin").await.unwrap().unwrap();
        assert_eq!((info.binding, v.expose()), (b, "p4ssw0rd!"));
        assert_eq!(store.list().await.unwrap().len(), 1);
        assert!(store.remove("kvm-admin").await.unwrap());
        assert!(store.get("kvm-admin").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn the_catalog_holds_names_never_values() {
        let (store, _dir) = test_store().await;
        let b = Binding {
            tools: vec!["t".into()],
            ..Default::default()
        };
        store
            .set("tok", SecretValue::new("value-123".into()).unwrap(), b)
            .await
            .unwrap();
        let cat = SecretCatalog::default();
        cat.refresh(&store).await;
        let block = cat.prompt_block().unwrap();
        assert!(block.contains("{{secret:tok}}") && !block.contains("value-123"));
    }
}

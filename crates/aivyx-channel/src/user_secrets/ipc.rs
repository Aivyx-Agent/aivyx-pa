//! Secret handles — the operator's IPC queries over the secret store.
//! Answered by the connection loop before `handle_query`; a payload that
//! isn't a secret query yields `None`. Values are write-only: they arrive
//! in `SecretSet`, go straight into the store, and appear in no response,
//! error, audit record or log line.

use std::sync::Arc;

use aivyx_audit::{AuditEvent, AuditWriter, PersistentAuditLog};
use aivyx_ipc::protocol::{
    QueryPayload, QueryResponsePayload, SecretBindingWire, SecretInfoWire,
};
use aivyx_secrets::{Binding, SecretInfo, SecretStore, SecretValue, StoreError};

use super::SecretCatalog;

fn error(code: &str, message: String) -> QueryResponsePayload {
    QueryResponsePayload::QueryError {
        code: code.into(),
        message,
    }
}

fn store_error(e: &StoreError) -> QueryResponsePayload {
    let code = match e {
        StoreError::InvalidName(_) | StoreError::TooShort | StoreError::Binding(_) => {
            "secret_invalid"
        }
        StoreError::NotFound(_) => "secret_not_found",
        StoreError::Backend(_) => "secret_unavailable",
    };
    error(code, e.to_string())
}

/// pa has no command-bound tools, so the wire has no `commands` list and a
/// binding made over IPC never carries one (`commands` is for aivyx-coder).
fn to_binding(w: &SecretBindingWire) -> Binding {
    Binding {
        tools: w.tools.clone(),
        hosts: w.hosts.clone(),
        url_prefixes: w.url_prefixes.clone(),
        paths: w.paths.clone(),
        commands: vec![],
    }
}

/// `commands` is deliberately not sent: see [`to_binding`].
fn to_wire(i: SecretInfo) -> SecretInfoWire {
    SecretInfoWire {
        name: i.name,
        binding: SecretBindingWire {
            tools: i.binding.tools,
            hosts: i.binding.hosts,
            url_prefixes: i.binding.url_prefixes,
            paths: i.binding.paths,
        },
        created_at: i.created_at,
        last_used: i.last_used,
    }
}

/// `None` for a payload that isn't a secret query.
pub async fn handle_secret_query(
    payload: &QueryPayload,
    store: Option<&Arc<dyn SecretStore>>,
    catalog: &SecretCatalog,
    audit: Option<&PersistentAuditLog>,
) -> Option<QueryResponsePayload> {
    let (op, name) = match payload {
        QueryPayload::SecretList => ("list", ""),
        QueryPayload::SecretSet { name, .. } => ("set", name.as_str()),
        QueryPayload::SecretBind { name, .. } => ("bind", name.as_str()),
        QueryPayload::SecretRemove { name } => ("remove", name.as_str()),
        _ => return None,
    };
    let Some(store) = store else {
        return Some(error(
            "secret_unavailable",
            "secrets aren't available on this daemon".into(),
        ));
    };
    let result: Result<(), StoreError> = match payload {
        QueryPayload::SecretList => {
            return Some(match store.list().await {
                Ok(list) => QueryResponsePayload::Secrets {
                    secrets: list.into_iter().map(to_wire).collect(),
                },
                Err(e) => store_error(&e),
            });
        }
        QueryPayload::SecretSet {
            name,
            value,
            binding,
        } => match SecretValue::new(value.0.clone()) {
            Ok(v) => store.set(name, v, to_binding(binding)).await,
            Err(e) => Err(e),
        },
        QueryPayload::SecretBind { name, binding } => store.bind(name, to_binding(binding)).await,
        QueryPayload::SecretRemove { name } => match store.remove(name).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::NotFound(name.clone())),
            Err(e) => Err(e),
        },
        _ => return None,
    };
    if let Err(e) = result {
        return Some(store_error(&e));
    }
    catalog.refresh(store.as_ref()).await;
    if let Some(log) = audit
        && let Err(e) = log.append(AuditEvent::SecretChanged {
            op: op.into(),
            name: name.into(),
        })
    {
        eprintln!("aivyx-pa secrets: couldn't audit: {e}");
    }
    Some(QueryResponsePayload::SecretAck)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn binding_a_missing_secret_is_secret_not_found() {
        let store: Arc<dyn SecretStore> = Arc::new(aivyx_secrets::MemoryStore::default());
        let bind = QueryPayload::SecretBind {
            name: "nope".into(),
            binding: SecretBindingWire { tools: vec!["a".into()], ..Default::default() },
        };
        assert!(matches!(
            handle_secret_query(&bind, Some(&store), &SecretCatalog::default(), None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "secret_not_found"
        ));
    }

    #[tokio::test]
    async fn set_list_bind_remove_over_ipc_never_returns_values() {
        let store: Arc<dyn SecretStore> = Arc::new(aivyx_secrets::MemoryStore::default());
        let cat = SecretCatalog::default();
        let b = SecretBindingWire {
            tools: vec!["ssh.exec".into()],
            ..Default::default()
        };
        let set = QueryPayload::SecretSet {
            name: "kvm".into(),
            value: "p4ssw0rd!".into(),
            binding: b.clone(),
        };
        assert_eq!(
            handle_secret_query(&set, Some(&store), &cat, None).await,
            Some(QueryResponsePayload::SecretAck)
        );
        let list = handle_secret_query(&QueryPayload::SecretList, Some(&store), &cat, None)
            .await
            .unwrap();
        assert!(!format!("{list:?}").contains("p4ssw0rd!"));
        assert!(!format!("{set:?}").contains("p4ssw0rd!"));
        assert!(cat.prompt_block().unwrap().contains("{{secret:kvm}}"));

        let short = QueryPayload::SecretSet {
            name: "x".into(),
            value: "abc".into(),
            binding: b.clone(),
        };
        assert!(matches!(
            handle_secret_query(&short, Some(&store), &cat, None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "secret_invalid"
        ));

        let bind = QueryPayload::SecretBind {
            name: "kvm".into(),
            binding: SecretBindingWire {
                tools: vec!["http.*".into()],
                ..Default::default()
            },
        };
        assert_eq!(
            handle_secret_query(&bind, Some(&store), &cat, None).await,
            Some(QueryResponsePayload::SecretAck)
        );
        let rm = QueryPayload::SecretRemove { name: "kvm".into() };
        assert_eq!(
            handle_secret_query(&rm, Some(&store), &cat, None).await,
            Some(QueryResponsePayload::SecretAck)
        );
        assert!(cat.prompt_block().is_none());
        assert!(matches!(
            handle_secret_query(&rm, Some(&store), &cat, None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "secret_not_found"
        ));
        assert!(matches!(
            handle_secret_query(&QueryPayload::SecretList, None, &cat, None).await,
            Some(QueryResponsePayload::QueryError { code, .. }) if code == "secret_unavailable"
        ));
        assert!(
            handle_secret_query(&QueryPayload::BoardSnapshot, Some(&store), &cat, None)
                .await
                .is_none()
        );
    }
}

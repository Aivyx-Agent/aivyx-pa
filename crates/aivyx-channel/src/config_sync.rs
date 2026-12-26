//! Bringing the `[[schedule]]`, `[[webhook]]` and `[[file_watch]]` entries of
//! `aivyx-pa.toml` into the store at daemon start.

use aivyx_storage::DomainHandle;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use crate::webhook::WebhookRecord;

/// Convert `[[webhook]]` entries into storage-layer records.
pub fn webhook_records(configs: &[aivyx_config::WebhookConfig]) -> Vec<WebhookRecord> {
    configs
        .iter()
        .map(|c| {
            let mut r =
                WebhookRecord::new(format!("cfg-{}", c.name), c.role.clone(), c.prompt.clone());
            r.enabled = c.enabled;
            r.wrap_mission = c.wrap_mission;
            r.notify_target = c.notify_target.clone();
            r.notify_targets = c.notify_targets.clone();
            r.notify_when = c.notify_when;
            r
        })
        .collect()
}

/// What a sync did, by entry name.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    /// Stored by an older version and different from the file: left alone.
    pub kept: Vec<String>,
}

impl SyncReport {
    /// Lines for the daemon log; `kind` is e.g. `schedule`.
    pub fn lines(&self, kind: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (did, names) in
            [("added", &self.added), ("changed", &self.changed), ("removed", &self.removed)]
        {
            if !names.is_empty() {
                out.push(format!("{did} from aivyx-pa.toml: {kind} {}", names.join(", ")));
            }
        }
        for name in &self.kept {
            out.push(format!(
                "{kind} {name} runs with other settings than its [[{kind}]] entry in \
                 aivyx-pa.toml; what you next change in that entry is taken over"
            ));
        }
        out
    }
}

/// A stored trigger that can come from the config file.
pub(crate) trait ConfigEntry: Serialize + DeserializeOwned {
    fn id(&self) -> &str;
    /// What the file said when this record was last synced.
    fn seen(&mut self) -> &mut Option<Value>;
}

/// Fields that belong to the stored record, not to the file's entry.
const OWN_FIELDS: [&str; 4] = ["created_at", "last_fired_at", "secret", "config_entry"];

/// Bring `entries`, all of one kind in the file, into `store`: new ones are
/// added, ones no longer there are removed, and of a changed one exactly the
/// changed fields are taken over, so a pause in the Studio survives an edit of
/// the prompt.
pub(crate) async fn sync<T: ConfigEntry>(
    store: &DomainHandle,
    entries: &[T],
) -> Result<SyncReport, String> {
    let mut report = SyncReport::default();
    let mut in_file = std::collections::BTreeSet::new();
    for entry in entries {
        let id = entry.id();
        let name = short(id);
        if !in_file.insert(id.as_bytes().to_vec()) {
            eprintln!("aivyx-pa: aivyx-pa.toml has more than one entry named {name}: the first is used");
            continue;
        }
        let mut said = fields(entry)?;
        for own in OWN_FIELDS {
            said.remove(own);
        }
        let Some(row) = store.get(id.as_bytes()).await.map_err(|e| e.to_string())? else {
            let mut record = fields(entry)?;
            record.insert("config_entry".into(), Value::Object(said));
            put(store, id, record).await?;
            report.added.push(name);
            continue;
        };
        let mut stored: T = serde_json::from_slice(&row).map_err(|e| format!("{name}: {e}"))?;
        let seen = stored.seen().take();
        let mut record = fields(&stored)?;
        match seen {
            Some(seen) if seen == Value::Object(said.clone()) => continue,
            Some(seen) => {
                for (key, value) in &said {
                    if seen.get(key) != Some(value) {
                        record.insert(key.clone(), value.clone());
                    }
                }
                report.changed.push(name);
            }
            None if said.iter().any(|(key, value)| record.get(key) != Some(value)) => {
                report.kept.push(name);
            }
            None => {}
        }
        record.insert("config_entry".into(), Value::Object(said));
        put(store, id, record).await?;
    }
    // `cfg-` is kept for the file's entries, so whatever else has it was one.
    for (key, _) in store.scan_prefix(PREFIX.as_bytes()).await.map_err(|e| e.to_string())? {
        if !in_file.contains(&key) {
            store.delete(&key).await.map_err(|e| e.to_string())?;
            report.removed.push(short(&String::from_utf8_lossy(&key)));
        }
    }
    Ok(report)
}

const PREFIX: &str = "cfg-";

fn short(id: &str) -> String {
    id.strip_prefix(PREFIX).unwrap_or(id).to_string()
}

fn fields<T: Serialize>(record: &T) -> Result<Map<String, Value>, String> {
    match serde_json::to_value(record) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("not a record".into()),
        Err(e) => Err(e.to_string()),
    }
}

async fn put(store: &DomainHandle, id: &str, record: Map<String, Value>) -> Result<(), String> {
    let json = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
    store.put(id.as_bytes(), &json).await.map_err(|e| e.to_string())
}

pub async fn sync_webhooks(
    store: &DomainHandle,
    records: &[WebhookRecord],
) -> Result<SyncReport, String> {
    sync(store, records).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon_scheduler::sync_config_schedules;
    use crate::file_watch::{self, FileWatchRecord};
    use crate::file_watcher::sync_config_file_watches;
    use crate::schedule::{self, ScheduleRecord};
    use crate::webhook;
    use aivyx_storage::KeyDomain;

    async fn domain(domain: KeyDomain) -> DomainHandle {
        let path = std::env::temp_dir()
            .join(format!("aivyx-config-sync-{}.redb", uuid::Uuid::new_v4().as_simple()));
        let storage = aivyx_storage::RedbStorage::open(
            aivyx_storage::StorageConfig::new(path),
            aivyx_crypto::MasterKey::from_raw([7; 32]),
        )
        .await
        .expect("store");
        storage.domain(domain)
    }

    fn routine(name: &str, cron: &str, prompt: &str) -> ScheduleRecord {
        ScheduleRecord::new(format!("cfg-{name}"), cron.into(), "default".into(), prompt.into())
            .expect("cron")
    }

    async fn stored(store: &DomainHandle, id: &str) -> Option<ScheduleRecord> {
        schedule::get_schedule(store, id).await.expect("read")
    }

    const SEVEN: &str = "0 0 7 * * *";
    const NINE: &str = "0 0 9 * * *";

    #[tokio::test]
    async fn an_edited_routine_takes_effect_at_the_next_start() {
        let store = domain(KeyDomain::Schedules).await;
        sync_config_schedules(&store, &[routine("review", SEVEN, "look")]).await.unwrap();
        let mut ran = stored(&store, "cfg-review").await.unwrap();
        ran.last_fired_at = Some(5);
        ran.created_at = 3;
        schedule::update_schedule(&store, &ran).await.unwrap();

        let mut edited = routine("review", NINE, "look closely");
        edited.enabled = false;
        sync_config_schedules(&store, &[edited]).await.unwrap();

        let now = stored(&store, "cfg-review").await.unwrap();
        assert_eq!((now.cron_expr.as_str(), now.prompt.as_str()), (NINE, "look closely"));
        assert!(!now.enabled);
        assert_eq!((now.last_fired_at, now.created_at), (Some(5), 3), "its history stays");
    }

    #[tokio::test]
    async fn a_routine_taken_out_of_the_file_is_removed() {
        let store = domain(KeyDomain::Schedules).await;
        let own = ScheduleRecord::new("mine".into(), SEVEN.into(), "default".into(), "x".into())
            .unwrap()
            .with_provenance(schedule::ScheduleProvenance::Operator);
        schedule::create_schedule(&store, &own).await.unwrap();
        sync_config_schedules(&store, &[routine("review", SEVEN, "look")]).await.unwrap();

        sync_config_schedules(&store, &[]).await.unwrap();

        assert!(stored(&store, "cfg-review").await.is_none());
        assert!(stored(&store, "mine").await.is_some(), "one made in the Studio stays");
    }

    #[tokio::test]
    async fn a_pause_in_the_studio_outlives_restarts_and_unrelated_edits() {
        let store = domain(KeyDomain::Schedules).await;
        sync_config_schedules(&store, &[routine("review", SEVEN, "look")]).await.unwrap();
        schedule::operator_update_schedule(&store, "cfg-review", Some(false), None, None)
            .await
            .unwrap();

        sync_config_schedules(&store, &[routine("review", SEVEN, "look")]).await.unwrap();
        assert!(!stored(&store, "cfg-review").await.unwrap().enabled);

        sync_config_schedules(&store, &[routine("review", NINE, "look")]).await.unwrap();
        let now = stored(&store, "cfg-review").await.unwrap();
        assert_eq!(now.cron_expr, NINE);
        assert!(!now.enabled, "only what changed in the file is taken over");
    }

    /// A record from a version that didn't note what the file said: nobody can
    /// tell whether it was changed in the file or in the Studio, so it stays.
    #[tokio::test]
    async fn an_older_record_stays_until_its_entry_changes() {
        let store = domain(KeyDomain::Schedules).await;
        let mut old = routine("review", SEVEN, "look");
        old.enabled = false;
        schedule::create_schedule(&store, &old).await.unwrap();

        sync_config_schedules(&store, &[routine("review", SEVEN, "look")]).await.unwrap();
        assert!(!stored(&store, "cfg-review").await.unwrap().enabled);

        sync_config_schedules(&store, &[routine("review", NINE, "look")]).await.unwrap();
        assert_eq!(stored(&store, "cfg-review").await.unwrap().cron_expr, NINE);
    }

    #[tokio::test]
    async fn an_edited_file_watch_takes_effect_and_a_removed_one_goes() {
        let store = domain(KeyDomain::FileWatches).await;
        let watch = |path: &str| {
            FileWatchRecord::new("cfg-inbox".into(), path.into(), "default".into(), "sort".into())
        };
        sync_config_file_watches(&store, &[watch("/a")]).await.unwrap();
        sync_config_file_watches(&store, &[watch("/b")]).await.unwrap();
        let now = file_watch::get_file_watch(&store, "cfg-inbox").await.unwrap().unwrap();
        assert_eq!(now.path, "/b");
        sync_config_file_watches(&store, &[]).await.unwrap();
        assert!(file_watch::get_file_watch(&store, "cfg-inbox").await.unwrap().is_none());
    }

    fn hook(prompt: &str, enabled: bool) -> aivyx_config::WebhookConfig {
        aivyx_config::WebhookConfig {
            name: "ci".into(),
            role: "default".into(),
            prompt: prompt.into(),
            enabled,
            wrap_mission: false,
            notify_target: None,
            notify_targets: Vec::new(),
            notify_when: aivyx_config::NotifyWhen::Always,
        }
    }

    #[tokio::test]
    async fn an_edited_webhook_keeps_its_secret_and_a_removed_one_stops() {
        let store = domain(KeyDomain::Webhooks).await;
        sync_webhooks(&store, &webhook_records(&[hook("a", true)])).await.unwrap();
        let first = webhook::get_webhook(&store, "cfg-ci").await.unwrap().unwrap();

        sync_webhooks(&store, &webhook_records(&[hook("b", false)])).await.unwrap();
        let now = webhook::get_webhook(&store, "cfg-ci").await.unwrap().unwrap();
        assert_eq!(now.prompt, "b");
        assert!(!now.enabled);
        assert_eq!(now.secret, first.secret);

        sync_webhooks(&store, &[]).await.unwrap();
        assert!(webhook::get_webhook(&store, "cfg-ci").await.unwrap().is_none());
    }

    #[test]
    fn a_webhook_switched_off_in_the_file_starts_off() {
        assert!(!webhook_records(&[hook("a", false)])[0].enabled);
    }
}

//! File-watch daemon loop — Phase 27 Task 4.
//!
//! A background task that watches filesystem paths using the `notify`
//! crate and fires agent turns through `TriggerDispatch` when changes
//! are detected, once they have settled.
//!
//! The watcher reloads the watch list from storage every 60 seconds to
//! pick up dynamically created watches (via `file_watch.create`).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::time::Instant;

use aivyx_core::CancellationToken;
use aivyx_storage::DomainHandle;

use crate::file_watch::{self, FileWatchRecord};
use crate::trigger::{TriggerDispatch, TriggerSource};

const RELOAD_INTERVAL: Duration = Duration::from_secs(60);
/// A file that never stops changing (a log) still fires this often.
const MAX_WAIT: Duration = Duration::from_secs(60);
const SETTLE: Duration = Duration::from_millis(500);

/// Merge TOML `[[file_watch]]` entries into the file-watch store.
/// Entries whose `watch_id` already exists in storage are skipped
/// (storage is authoritative after first sync). Called once at daemon
/// startup.
pub async fn sync_config_file_watches(
    store: &DomainHandle,
    config_watches: &[FileWatchRecord],
) -> Result<usize, String> {
    let mut synced = 0;
    for record in config_watches {
        let existing = file_watch::get_file_watch(store, &record.watch_id)
            .await
            .map_err(|e| format!("sync_config_file_watches get: {e}"))?;
        if existing.is_none() {
            file_watch::create_file_watch(store, record)
                .await
                .map_err(|e| format!("sync_config_file_watches create: {e}"))?;
            synced += 1;
        }
    }
    Ok(synced)
}

/// Convert config-layer `FileWatchConfig` entries into storage-layer
/// `FileWatchRecord` values.
pub fn config_to_records(
    configs: &[aivyx_config::FileWatchConfig],
) -> Vec<FileWatchRecord> {
    configs
        .iter()
        .map(|c| {
            let mut r = FileWatchRecord::new(
                format!("cfg-{}", c.name),
                c.path.clone(),
                c.role.clone(),
                c.prompt.clone(),
            );
            r.enabled = c.enabled;
            r.wrap_mission = c.wrap_mission;
            if let Some(ms) = c.debounce_ms {
                r.debounce_ms = ms;
            }
            r.notify_target = c.notify_target.clone();
            r.notify_targets = c.notify_targets.clone();
            r.notify_when = c.notify_when;
            r
        })
        .collect()
}

/// Run the file-watcher loop until `shutdown` is cancelled. A watch fires
/// once its files have been left alone for the watch's debounce time, so a
/// run never starts on a half-written file.
pub async fn run_file_watcher(
    dispatch: TriggerDispatch,
    store: DomainHandle,
    shutdown: CancellationToken,
) {
    let fire_store = store.clone();
    let fire = move |record: FileWatchRecord| {
        let (dispatch, store) = (dispatch.clone(), fire_store.clone());
        async move {
            dispatch
                .fire_as(
                    &record.role_name,
                    TriggerSource::FileWatch,
                    &record.watch_id,
                    &record.prompt,
                    record.wrap_mission,
                    &record.notify_targets,
                    record.notify_when,
                )
                .await;
            update_last_fired(&store, &record.watch_id).await;
        }
    };
    watch_loop(store, shutdown, fire).await;
}

async fn watch_loop<F, Fut>(store: DomainHandle, shutdown: CancellationToken, fire: F)
where
    F: Fn(FileWatchRecord) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let changes = Arc::new(Changes::default());
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<String>();
    let mut active: HashMap<String, Watched> = HashMap::new();
    let mut watcher = Watching::default();
    let mut reload = Instant::now();

    loop {
        let now = Instant::now();
        if now >= reload {
            match file_watch::list_file_watches(&store).await {
                Ok(records) => {
                    let mut kept = HashMap::new();
                    for record in records.into_iter().filter(|r| r.enabled) {
                        let state = active.remove(&record.watch_id).map(|w| w.state);
                        let state = state.unwrap_or_default();
                        kept.insert(record.watch_id.clone(), Watched { record, state });
                    }
                    active = kept;
                    watcher.follow(active.values().map(|w| &w.record), &changes);
                }
                Err(e) => eprintln!("aivyx-pa file-watcher: failed to load watches: {e}"),
            }
            reload = now + RELOAD_INTERVAL;
        }
        let mut wake = reload;
        for watch in active.values_mut() {
            let Some(due) = watch.state.due(watch.record.debounce_ms) else { continue };
            if due > now {
                wake = wake.min(due);
                continue;
            }
            watch.state.started();
            let run = tokio::spawn(fire(watch.record.clone()));
            let (done, id) = (done_tx.clone(), watch.record.watch_id.clone());
            tokio::spawn(async move {
                let _ = run.await;
                // The run's own last changes are still being reported.
                tokio::time::sleep(SETTLE).await;
                let _ = done.send(id);
            });
        }

        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep_until(wake) => {}
            _ = changes.added.notified() => {
                for id in changes.take() {
                    if let Some(watch) = active.get_mut(&id) {
                        watch.state.changed(Instant::now());
                    }
                }
            }
            Some(id) = done_rx.recv() => {
                if let Some(watch) = active.get_mut(&id) {
                    watch.state.finished(Instant::now());
                }
            }
        }
    }
}

struct Watched {
    record: FileWatchRecord,
    state: RunState,
}

/// When a watch runs next. One run at a time. What changes during a run gets
/// one more run, since it may be new work; what changes during that one
/// doesn't, or a run that writes into the folder it watches would never stop.
#[derive(Default)]
struct RunState {
    /// The first and the latest change not yet acted on.
    pending: Option<(Instant, Instant)>,
    running: bool,
    changed_during_run: bool,
    is_extra: bool,
}

impl RunState {
    fn due(&self, debounce_ms: u64) -> Option<Instant> {
        let debounce = Duration::from_millis(debounce_ms);
        let (first, last) = self.pending.filter(|_| !self.running)?;
        Some((last + debounce).min(first + MAX_WAIT.max(debounce)))
    }

    fn changed(&mut self, now: Instant) {
        if self.running {
            self.changed_during_run = true;
        } else {
            self.is_extra &= self.pending.is_some();
            self.pending = Some((self.pending.map_or(now, |(first, _)| first), now));
        }
    }

    fn started(&mut self) {
        self.pending = None;
        self.running = true;
    }

    fn finished(&mut self, now: Instant) {
        self.running = false;
        let again = std::mem::take(&mut self.changed_during_run) && !self.is_extra;
        self.is_extra = again;
        self.pending = again.then_some((now, now));
    }
}

/// The watches something changed for, filled by `notify`'s own thread.
#[derive(Default)]
struct Changes {
    ids: std::sync::Mutex<HashSet<String>>,
    added: tokio::sync::Notify,
}

impl Changes {
    fn take(&self) -> HashSet<String> {
        std::mem::take(&mut *self.ids.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn add(&self, id: &str) {
        self.ids.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string());
        self.added.notify_one();
    }
}

/// The real path of a watch, and whether it is a folder. A path that doesn't
/// exist yet counts as a file in its (existing) folder.
fn resolve(path: &str) -> (PathBuf, bool) {
    let path = Path::new(path);
    if let Ok(real) = std::fs::canonicalize(path) {
        let is_dir = real.is_dir();
        return (real, is_dir);
    }
    let real = match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => std::fs::canonicalize(dir).map(|d| d.join(name)).ok(),
        _ => None,
    };
    (real.unwrap_or_else(|| path.to_path_buf()), false)
}

/// What `notify` is watching.
#[derive(Default)]
struct Watching {
    watcher: Option<RecommendedWatcher>,
    targets: HashMap<String, (PathBuf, bool)>,
    failed: HashMap<PathBuf, RecursiveMode>,
}

impl Watching {
    fn follow<'a>(
        &mut self,
        records: impl Iterator<Item = &'a FileWatchRecord>,
        changes: &Arc<Changes>,
    ) {
        let targets: HashMap<_, _> =
            records.map(|r| (r.watch_id.clone(), resolve(&r.path))).collect();
        if targets == self.targets && self.watcher.is_some() {
            // A folder that couldn't be watched may have appeared since.
            if let Some(watcher) = &mut self.watcher {
                self.failed.retain(|path, mode| watcher.watch(path, *mode).is_err());
            }
            return;
        }
        let (lookup, changes) = (targets.clone(), Arc::clone(changes));
        let watcher = notify::recommended_watcher(move |event: Result<Event, notify::Error>| {
            let event = match event {
                Ok(event) => event,
                Err(e) => return eprintln!("aivyx-pa file-watcher: notify error: {e}"),
            };
            // Reading a file isn't a change: a run reads what it watches.
            if event.kind.is_access() {
                return;
            }
            for (id, (target, is_dir)) in &lookup {
                if event.paths.iter().any(|p| p == target || (*is_dir && p.starts_with(target))) {
                    changes.add(id);
                }
            }
        });
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(e) => return eprintln!("aivyx-pa file-watcher: failed to create watcher: {e}"),
        };
        // A file is watched through its folder: most editors save by putting
        // a new file in its place, which ends a watch on the file itself.
        let mut folders: HashMap<&Path, RecursiveMode> = HashMap::new();
        for (target, is_dir) in targets.values() {
            if *is_dir {
                folders.insert(target, RecursiveMode::Recursive);
            } else {
                let folder = target.parent().unwrap_or(target);
                folders.entry(folder).or_insert(RecursiveMode::NonRecursive);
            }
        }
        self.failed.clear();
        for (folder, mode) in folders {
            if let Err(e) = watcher.watch(folder, mode) {
                eprintln!("aivyx-pa file-watcher: failed to watch {folder:?}: {e}");
                self.failed.insert(folder.to_path_buf(), mode);
            }
        }
        self.watcher = Some(watcher);
        self.targets = targets;
    }
}

async fn update_last_fired(store: &DomainHandle, watch_id: &str) {
    match file_watch::get_file_watch(store, watch_id).await {
        Ok(Some(mut record)) => {
            record.last_fired_at = Some(now_millis());
            if let Err(e) = file_watch::update_file_watch(store, &record).await {
                eprintln!(
                    "aivyx-pa file-watcher: failed to update last_fired_at for {watch_id}: {e}"
                );
            }
        }
        Ok(None) => {} // Watch was deleted between fire and update.
        Err(e) => {
            eprintln!("aivyx-pa file-watcher: storage read error for {watch_id}: {e}");
        }
    }
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the loop over one watch, with `run` as what a fire does.
    async fn watching(
        path: &Path,
        debounce_ms: u64,
        run: impl Fn(usize) + Clone + Send + Sync + 'static,
    ) -> (tempfile::TempDir, Arc<std::sync::atomic::AtomicUsize>, CancellationToken) {
        let dir = tempfile::tempdir().unwrap();
        let storage = aivyx_storage::RedbStorage::open(
            aivyx_storage::StorageConfig::new(dir.path().join("s.redb")),
            aivyx_crypto::MasterKey::from_raw([1u8; 32]),
        )
        .await
        .unwrap();
        let store = storage.domain(aivyx_storage::KeyDomain::FileWatches);
        let path = path.to_string_lossy().into_owned();
        let mut record = FileWatchRecord::new("w".into(), path, "default".into(), "p".into());
        record.debounce_ms = debounce_ms;
        file_watch::create_file_watch(&store, &record).await.unwrap();
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (count, stop) = (Arc::clone(&runs), CancellationToken::new());
        tokio::spawn(watch_loop(store, stop.clone(), move |_| {
            let (count, run) = (Arc::clone(&count), run.clone());
            async move { run(count.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) }
        }));
        tokio::time::sleep(Duration::from_millis(300)).await;
        (dir, runs, stop)
    }

    fn count(runs: &std::sync::atomic::AtomicUsize) -> usize {
        runs.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[tokio::test]
    async fn a_run_that_reads_what_it_watches_runs_once() {
        let files = tempfile::tempdir().unwrap();
        let file = files.path().join("in.txt");
        let read = file.clone();
        let (_dir, runs, stop) = watching(files.path(), 100, move |_| {
            std::fs::read(&read).unwrap();
        })
        .await;
        std::fs::write(&file, "x").unwrap();
        tokio::time::sleep(Duration::from_millis(1800)).await;
        assert_eq!(count(&runs), 1);
        stop.cancel();
    }

    #[tokio::test]
    async fn a_run_that_writes_where_it_watches_stops() {
        let files = tempfile::tempdir().unwrap();
        let out = files.path().join("summary.txt");
        let (_dir, runs, stop) = watching(files.path(), 100, move |n| {
            std::fs::write(&out, n.to_string()).unwrap();
        })
        .await;
        std::fs::write(files.path().join("in.txt"), "x").unwrap();
        tokio::time::sleep(Duration::from_millis(3000)).await;
        assert_eq!(count(&runs), 2);
        stop.cancel();
    }

    #[tokio::test]
    async fn a_file_replaced_on_every_save_keeps_firing_when_it_has_settled() {
        let files = tempfile::tempdir().unwrap();
        let (file, new) = (files.path().join("notes.md"), files.path().join("notes.md~"));
        std::fs::write(&file, "0").unwrap();
        let (_dir, runs, stop) = watching(&file, 300, |_| {}).await;
        for save in 1..=2 {
            for part in 0..4 {
                std::fs::write(&new, format!("{save}{part}")).unwrap();
                std::fs::rename(&new, &file).unwrap();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(count(&runs), save - 1, "not while it is being saved");
            tokio::time::sleep(Duration::from_millis(1200)).await;
            assert_eq!(count(&runs), save);
        }
        stop.cancel();
    }

    #[test]
    fn config_to_records_converts_correctly() {
        let configs = vec![aivyx_config::FileWatchConfig {
            name: "data-dir".into(),
            path: "/tmp/data".into(),
            role: "ops".into(),
            prompt: "new data arrived".into(),
            enabled: true,
            debounce_ms: Some(5000),
            wrap_mission: false,
            notify_target: None,
            notify_targets: Vec::new(),
            notify_when: aivyx_config::NotifyWhen::Always,
        }];
        let records = config_to_records(&configs);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].watch_id, "cfg-data-dir");
        assert_eq!(records[0].path, "/tmp/data");
        assert_eq!(records[0].debounce_ms, 5000);
    }

    #[test]
    fn config_to_records_uses_default_debounce() {
        let configs = vec![aivyx_config::FileWatchConfig {
            name: "logs".into(),
            path: "/var/log".into(),
            role: "default".into(),
            prompt: "check logs".into(),
            enabled: true,
            debounce_ms: None,
            wrap_mission: false,
            notify_target: None,
            notify_targets: Vec::new(),
            notify_when: aivyx_config::NotifyWhen::Always,
        }];
        let records = config_to_records(&configs);
        assert_eq!(records[0].debounce_ms, file_watch::DEFAULT_DEBOUNCE_MS);
    }

    #[test]
    fn disabled_config_produces_disabled_record() {
        let configs = vec![aivyx_config::FileWatchConfig {
            name: "off".into(),
            path: "/tmp".into(),
            role: "default".into(),
            prompt: "test".into(),
            enabled: false,
            debounce_ms: None,
            wrap_mission: false,
            notify_target: None,
            notify_targets: Vec::new(),
            notify_when: aivyx_config::NotifyWhen::Always,
        }];
        let records = config_to_records(&configs);
        assert!(!records[0].enabled);
    }

    #[test]
    fn config_to_records_propagates_wrap_mission() {
        let configs = vec![aivyx_config::FileWatchConfig {
            name: "wrapped".into(),
            path: "/tmp/data".into(),
            role: "default".into(),
            prompt: "process".into(),
            enabled: true,
            debounce_ms: None,
            wrap_mission: true,
            notify_target: None,
            notify_targets: Vec::new(),
            notify_when: aivyx_config::NotifyWhen::Always,
        }];
        let records = config_to_records(&configs);
        assert!(records[0].wrap_mission);
    }
}

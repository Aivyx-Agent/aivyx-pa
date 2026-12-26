//! Supervised batching — tool calls that unattended runs park for the
//! operator's review.
//!
//! An unattended run (a routine, webhook, file watch, the autonomous loop, a
//! team mission) can't ask anyone, so a call that needs approval used to be
//! refused. In an area at the `supervised` autonomy level it is parked
//! instead: [`ParkingChannel`] answers the turn loop's approval request with
//! [`Approval::Parked`] after [`StepParker::park`] stores the exact call in
//! [`aivyx_storage::KeyDomain::ParkedSteps`]. The operator reviews parked
//! steps in the Studio or with `aivyx-pa review`; an approved step runs once,
//! exactly as parked, through [`aivyx_core::Agent::run_approved_call`].
//!
//! Key layout: the step's short id is the key; the value is the
//! [`ParkedStep`] as JSON (without its `preview`, which is computed when
//! listed).
//!
//! A19 (FED.3) adds *waiting* steps: a live turn (a peer instance's task)
//! parks its approval with [`StepParker::park_waiting`] and blocks in
//! [`StepParker::await_decision`] until the operator decides in the same
//! review queue, or a timeout passes. Resolving a waiting step only records
//! the decision — it never runs the call; the waiting turn does.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use aivyx_audit::{AuditEvent, AuditWriter, PersistentAuditLog};
use aivyx_capability::TrustTier;
use aivyx_core::{
    Agent, Approval, ApprovalRequest, AreaFlags, CancellationToken, ChannelContext, ChannelError,
    ChannelPlatform, SessionId, StreamEvent, TurnOutcome,
};
pub use aivyx_ipc::parked::{ParkedState, ParkedStep};
use aivyx_ipc::protocol::{QueryPayload, QueryResponsePayload};
use aivyx_storage::DomainHandle;
use async_trait::async_trait;

use crate::daemon_ipc::FrontendType;
use crate::daemon_server::ChannelFactory;
use crate::notify_dispatcher::NotifyDispatcher;

/// How many resolved steps are kept for the record.
pub const KEEP_RESOLVED: usize = 200;
/// How many steps may wait for review at once. Past this, a new step is
/// refused as before (and audited) — a flood of unattended runs can't grow
/// the queue without bound.
pub const MAX_PENDING: usize = 100;
/// How much of a file a preview shows.
const PREVIEW_CHARS: usize = 1500;
/// Bytes read to build a preview (UTF-8 can take 4 bytes a character).
const PREVIEW_BYTES: u64 = 4 * PREVIEW_CHARS as u64;
const DAY_SECS: i64 = 24 * 3600;
/// A waiting step's result when its timeout passed undecided.
pub const TIMED_OUT_RESULT: &str = "timed out waiting for approval";
/// A waiting step's result when its run was cancelled undecided.
pub const CANCELLED_RESULT: &str = "the waiting run was cancelled";
/// A waiting step's result once approved: the waiting turn runs the call.
pub const WAITING_APPROVED_RESULT: &str = "approved; the waiting run carries it out";
/// A waiting step's result when the daemon restarted under it.
pub const ORPHANED_RESULT: &str = "lapsed: the daemon restarted while this request waited";
/// What a step says while its approved call runs.
pub const RUNNING_RESULT: &str = "running now";
/// Stored before an approved call runs, and replaced by its result.
pub const CUT_OFF_RESULT: &str =
    "Aivyx PA stopped while this ran, so it may be half done. It won't run again by itself.";
/// How often a waiting turn re-reads its step. The in-process wake-up
/// ([`StepParker::resolve`] signals it) is the fast path; this poll catches
/// a decision written to the store by another `StepParker`.
const WAIT_POLL: Duration = Duration::from_millis(250);

#[derive(Debug, thiserror::Error)]
pub enum ParkError {
    #[error("parked-step storage error: {0}")]
    Storage(String),
    #[error("no parked step with id `{0}`")]
    NotFound(String),
    #[error("parked step `{id}` is already {state}")]
    NotPending { id: String, state: &'static str },
    #[error("{MAX_PENDING} steps are already waiting for review")]
    Full,
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The fixed summary a waiting step gets in the audit chain and in
/// notifications: the tool and who is waiting (`federation.task from peer
/// laptop`), never the request's own text (A19 final review m1).
pub(crate) fn waiting_summary(tool: &str, origin: &str) -> String {
    format!("{tool} from {origin}")
}

/// Whether `c` is hidden or reorders text on screen: a control character,
/// or a Unicode format character (category Cf: the bidi controls such as
/// U+202E, zero-width characters, the BOM, tag characters). A19 final
/// review m2: such characters can make a review summary read as something
/// else, so they never reach it.
pub(crate) fn is_hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x00AD
                | 0x0600..=0x0605
                | 0x061C
                | 0x06DD
                | 0x070F
                | 0x0890..=0x0891
                | 0x08E2
                | 0x180E
                | 0x200B..=0x200F
                | 0x202A..=0x202E
                | 0x2060..=0x2064
                | 0x2066..=0x206F
                | 0xFEFF
                | 0xFFF9..=0xFFFB
                | 0x110BD
                | 0x110CD
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0001
                | 0xE0020..=0xE007F
        )
}

/// `text` with every [`is_hidden_char`] replaced by a space, for a summary
/// the operator reads in review.
pub(crate) fn review_text(text: &str) -> String {
    text.chars().map(|c| if is_hidden_char(c) { ' ' } else { c }).collect()
}

/// Parks needs-approval calls for supervised areas and resolves them.
pub struct StepParker {
    storage: DomainHandle,
    supervised: AreaFlags,
    expiry_secs: i64,
    audit_log: Option<Arc<PersistentAuditLog>>,
    /// The default notify target, told once per newly parked step.
    notify: Option<(Arc<NotifyDispatcher>, String)>,
    /// Where relative paths in a preview resolve (the agent's `fs_root`).
    preview_root: Option<PathBuf>,
    /// Held while the queue is read and changed, never while a step runs:
    /// the call may park steps of its own.
    lock: tokio::sync::Mutex<()>,
    /// The approved steps whose call is running.
    running: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Signalled whenever a step is resolved or lapses, waking any turn in
    /// [`StepParker::await_decision`].
    changed: tokio::sync::Notify,
}

/// Marks a step as running until dropped, however its run ends.
struct Running<'a> {
    parker: &'a StepParker,
    id: String,
}

impl<'a> Running<'a> {
    fn new(parker: &'a StepParker, id: &str) -> Self {
        parker.running_ids().insert(id.to_string());
        Running { parker, id: id.to_string() }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.parker.running_ids().remove(&self.id);
    }
}

/// What a waiting turn is told for a step in `state`; `None` while pending.
fn answer_for(state: ParkedState) -> Option<Approval> {
    match state {
        ParkedState::Pending => None,
        ParkedState::Approved => Some(Approval::Approved),
        ParkedState::Denied | ParkedState::Failed => Some(Approval::Denied),
        ParkedState::Lapsed => Some(Approval::TimedOut),
    }
}

impl StepParker {
    /// A parker over `storage` that parks calls in the `supervised` areas;
    /// pending steps lapse after `expiry_days`.
    pub fn new(storage: DomainHandle, supervised: AreaFlags, expiry_days: u32) -> Self {
        StepParker {
            storage,
            supervised,
            expiry_secs: i64::from(expiry_days) * DAY_SECS,
            audit_log: None,
            notify: None,
            preview_root: None,
            lock: tokio::sync::Mutex::new(()),
            running: Default::default(),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub fn with_audit_log(mut self, log: Arc<PersistentAuditLog>) -> Self {
        self.audit_log = Some(log);
        self
    }

    pub fn with_notify(mut self, dispatcher: Arc<NotifyDispatcher>, target: String) -> Self {
        self.notify = Some((dispatcher, target));
        self
    }

    pub fn with_preview_root(mut self, root: PathBuf) -> Self {
        self.preview_root = Some(root);
        self
    }

    /// Whether a call needing capability `scope_base` parks (its area is
    /// `supervised`).
    pub fn parks(&self, scope_base: &str) -> bool {
        self.supervised.for_base(scope_base)
    }

    fn audit(&self, event: AuditEvent) {
        if let Some(log) = &self.audit_log
            && let Err(e) = log.append(event)
        {
            eprintln!("aivyx-pa: failed to audit a parked step: {e}");
        }
    }

    fn running_ids(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<String>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn read_all(&self) -> Result<Vec<ParkedStep>, ParkError> {
        let rows = self
            .storage
            .scan_prefix(b"")
            .await
            .map_err(|e| ParkError::Storage(e.to_string()))?;
        let mut steps = Vec::with_capacity(rows.len());
        for (_, value) in rows {
            match serde_json::from_slice::<ParkedStep>(&value) {
                Ok(step) => steps.push(step),
                Err(e) => eprintln!("aivyx-pa: skipping an unreadable parked step: {e}"),
            }
        }
        Ok(steps)
    }

    async fn read_one(&self, id: &str) -> Result<Option<ParkedStep>, ParkError> {
        let Some(value) = self
            .storage
            .get(id.as_bytes())
            .await
            .map_err(|e| ParkError::Storage(e.to_string()))?
        else {
            return Ok(None);
        };
        serde_json::from_slice(&value).map(Some).map_err(|e| ParkError::Storage(e.to_string()))
    }

    async fn write(&self, step: &ParkedStep) -> Result<(), ParkError> {
        let mut stored = step.clone();
        stored.preview = None;
        let bytes = serde_json::to_vec(&stored).map_err(|e| ParkError::Storage(e.to_string()))?;
        self.storage
            .put(step.id.as_bytes(), &bytes)
            .await
            .map_err(|e| ParkError::Storage(e.to_string()))
    }

    /// Park `req` from the run named `origin`, or return the id of an
    /// identical step already pending. If the step can't be stored, the
    /// failure is audited and the call is refused as before
    /// ([`Approval::Unavailable`]).
    pub async fn park(&self, req: &ApprovalRequest, origin: &str) -> Approval {
        match self.try_park(req, origin, false).await {
            Ok((id, newly)) => {
                if newly && let Some((dispatcher, target)) = &self.notify {
                    let message = format!(
                        "The {origin} parked a step for your review: {} (aivyx-pa review).",
                        req.summary
                    );
                    if let Err(e) = dispatcher.dispatch(target, &message, None).await {
                        eprintln!("aivyx-pa: couldn't notify `{target}` about a parked step: {e}");
                    }
                }
                Approval::Parked { id }
            }
            Err(e) => {
                eprintln!("aivyx-pa: couldn't park {} from the {origin}: {e}", req.summary);
                self.audit(AuditEvent::StepParkFailed {
                    tool: req.tool.clone(),
                    origin: origin.to_string(),
                    reason: e.to_string(),
                });
                Approval::Unavailable
            }
        }
    }

    /// A19: park `req` as a *waiting* step for the live turn named `origin`
    /// (`peer laptop`), which then calls [`Self::await_decision`] with the
    /// id. Never dedups — each waiting turn gets its own step — and counts
    /// toward [`MAX_PENDING`]. A failure is audited and returned.
    pub async fn park_waiting(&self, req: &ApprovalRequest, origin: &str) -> Result<String, ParkError> {
        match self.try_park(req, origin, true).await {
            Ok((id, _)) => {
                if let Some((dispatcher, target)) = &self.notify {
                    let message = format!(
                        "The {origin} is waiting for your approval: {} (aivyx-pa review).",
                        waiting_summary(&req.tool, origin)
                    );
                    if let Err(e) = dispatcher.dispatch(target, &message, None).await {
                        eprintln!("aivyx-pa: couldn't notify `{target}` about a waiting step: {e}");
                    }
                }
                Ok(id)
            }
            Err(e) => {
                eprintln!("aivyx-pa: couldn't park {}: {e}", waiting_summary(&req.tool, origin));
                self.audit(AuditEvent::StepParkFailed {
                    tool: req.tool.clone(),
                    origin: origin.to_string(),
                    reason: e.to_string(),
                });
                Err(e)
            }
        }
    }

    /// A19: wait for the operator's decision on the waiting step `id`.
    /// Returns [`Approval::Approved`] / [`Approval::Denied`] as decided.
    /// When `timeout` passes first the step lapses with
    /// [`TIMED_OUT_RESULT`] and this returns [`Approval::TimedOut`]; when
    /// `cancel` fires first it lapses with [`CANCELLED_RESULT`] and this
    /// returns [`Approval::Denied`]. A decision stored in the same instant
    /// wins over either. Woken by [`Self::resolve`]; also re-reads the store
    /// every 250 ms, so a decision written by another parker is seen too.
    pub async fn await_decision(&self, id: &str, timeout: Duration, cancel: &CancellationToken) -> Approval {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut warned = false;
        loop {
            // Registered before the read, so a resolve between the read and
            // the select still wakes this turn.
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            match self.read_one(id).await {
                Ok(Some(step)) => {
                    if let Some(answer) = answer_for(step.state) {
                        return answer;
                    }
                }
                Ok(None) => {
                    eprintln!("aivyx-pa: the waiting step `{id}` is gone; treating it as denied");
                    return Approval::Denied;
                }
                Err(e) => {
                    if !warned {
                        eprintln!("aivyx-pa: couldn't read the waiting step `{id}` (still waiting): {e}");
                        warned = true;
                    }
                }
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    return self.lapse_waiting(id, CANCELLED_RESULT, Approval::Denied).await;
                }
                _ = tokio::time::sleep_until(deadline) => {
                    return self.lapse_waiting(id, TIMED_OUT_RESULT, Approval::TimedOut).await;
                }
                _ = &mut changed => {}
                _ = tokio::time::sleep(WAIT_POLL) => {}
            }
        }
    }

    /// Lapse the waiting step `id` with `result` and return `answer` — unless
    /// the store (re-read under the lock) already holds a decision, which
    /// then wins and is returned instead.
    async fn lapse_waiting(&self, id: &str, result: &str, answer: Approval) -> Approval {
        let _guard = self.lock.lock().await;
        let mut step = match self.read_one(id).await {
            Ok(Some(step)) => step,
            Ok(None) => return answer,
            Err(e) => {
                eprintln!("aivyx-pa: couldn't lapse the waiting step `{id}`: {e}");
                return answer;
            }
        };
        if let Some(decided) = answer_for(step.state) {
            return decided;
        }
        step.state = ParkedState::Lapsed;
        step.resolved_at = Some(now_unix());
        step.result = Some(result.to_string());
        if let Err(e) = self.write(&step).await {
            // Not lapsed in the store, so no `lapsed` audit entry: return
            // what the store says, or TimedOut when it can't be read.
            eprintln!("aivyx-pa: couldn't lapse the waiting step `{id}`: {e}");
            return match self.read_one(id).await {
                Ok(Some(now)) => answer_for(now.state).unwrap_or(Approval::TimedOut),
                _ => Approval::TimedOut,
            };
        }
        self.audit(AuditEvent::ParkedStepResolved {
            id: step.id.clone(),
            tool: step.tool.clone(),
            outcome: ParkedState::Lapsed.as_str().into(),
        });
        self.changed.notify_waiters();
        answer
    }

    /// A19: lapse every pending *waiting* step. Call once when the daemon
    /// builds its parker: after a restart no turn can be waiting on one, so
    /// an approval would record a decision nothing carries out. Ordinary
    /// pending steps are untouched. Returns how many lapsed.
    pub async fn lapse_orphaned_waiting(&self) -> Result<usize, ParkError> {
        let _guard = self.lock.lock().await;
        let mut lapsed = 0;
        for mut step in self.read_all().await? {
            if !(step.waiting && step.state == ParkedState::Pending) {
                continue;
            }
            step.state = ParkedState::Lapsed;
            step.resolved_at = Some(now_unix());
            step.result = Some(ORPHANED_RESULT.to_string());
            self.write(&step).await?;
            self.audit(AuditEvent::ParkedStepResolved {
                id: step.id.clone(),
                tool: step.tool.clone(),
                outcome: ParkedState::Lapsed.as_str().into(),
            });
            lapsed += 1;
        }
        if lapsed > 0 {
            self.changed.notify_waiters();
        }
        Ok(lapsed)
    }

    /// `(id, newly parked?)`. A `waiting` step never dedups, and an
    /// ordinary one never dedups into a waiting one.
    async fn try_park(
        &self,
        req: &ApprovalRequest,
        origin: &str,
        waiting: bool,
    ) -> Result<(String, bool), ParkError> {
        let _guard = self.lock.lock().await;
        let existing = self.read_all().await?;
        if !waiting
            && let Some(same) = existing.iter().find(|s| {
                s.state == ParkedState::Pending && !s.waiting && s.tool == req.tool && s.input == req.input
            })
        {
            return Ok((same.id.clone(), false));
        }
        if existing.iter().filter(|s| s.state == ParkedState::Pending).count() >= MAX_PENDING {
            return Err(ParkError::Full);
        }
        let id = loop {
            let candidate = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
            if !existing.iter().any(|s| s.id == candidate) {
                break candidate;
            }
        };
        let area = req.scope_base.split('.').next().unwrap_or(&req.scope_base).to_string();
        let step = ParkedStep {
            id: id.clone(),
            tool: req.tool.clone(),
            input: req.input.clone(),
            summary: review_text(&req.summary),
            reason: req.reason.clone(),
            area: area.clone(),
            origin: origin.to_string(),
            trust_tier: req.trust_tier,
            parked_at: now_unix(),
            state: ParkedState::Pending,
            resolved_at: None,
            result: None,
            preview: None,
            waiting,
        };
        self.write(&step).await?;
        // A19 final review m1 — a waiting step's summary can hold a peer's
        // text (the task goal, a tool input). The audit chain gets a fixed
        // form; the full text stays in the encrypted step for review.
        let audit_summary = if waiting { waiting_summary(&step.tool, origin) } else { step.summary.clone() };
        self.audit(AuditEvent::StepParked {
            id: id.clone(),
            tool: step.tool.clone(),
            summary: audit_summary,
            area,
            origin: origin.to_string(),
        });
        Ok((id, true))
    }

    /// Lapse pending steps older than the expiry and keep at most
    /// [`KEEP_RESOLVED`] resolved ones. Call with `lock` held. Returns the
    /// steps as they now are.
    async fn tidy(&self, now: i64) -> Result<Vec<ParkedStep>, ParkError> {
        let mut steps = self.read_all().await?;
        let days = self.expiry_secs / DAY_SECS;
        let mut lapsed = false;
        for step in steps.iter_mut() {
            if step.state == ParkedState::Pending && now - step.parked_at > self.expiry_secs {
                step.state = ParkedState::Lapsed;
                step.resolved_at = Some(now);
                step.result = Some(format!(
                    "Not reviewed within {days} {}.",
                    if days == 1 { "day" } else { "days" }
                ));
                self.write(step).await?;
                self.audit(AuditEvent::ParkedStepResolved {
                    id: step.id.clone(),
                    tool: step.tool.clone(),
                    outcome: "lapsed".into(),
                });
                lapsed = true;
            }
        }
        if lapsed {
            self.changed.notify_waiters();
        }
        let mut resolved: Vec<&ParkedStep> =
            steps.iter().filter(|s| s.state != ParkedState::Pending).collect();
        if resolved.len() > KEEP_RESOLVED {
            resolved.sort_by_key(|s| std::cmp::Reverse(s.resolved_at.unwrap_or(s.parked_at)));
            let old: Vec<String> = resolved[KEEP_RESOLVED..].iter().map(|s| s.id.clone()).collect();
            for id in &old {
                self.storage
                    .delete(id.as_bytes())
                    .await
                    .map_err(|e| ParkError::Storage(e.to_string()))?;
            }
            steps.retain(|s| !old.contains(&s.id));
        }
        let running = self.running_ids();
        for step in steps.iter_mut().filter(|s| running.contains(&s.id)) {
            step.state = ParkedState::Approved;
            step.result = Some(RUNNING_RESULT.to_string());
        }
        drop(running);
        Ok(steps)
    }

    /// Lapse expired pending steps; returns how many lapsed.
    pub async fn lapse_expired(&self) -> Result<usize, ParkError> {
        let _guard = self.lock.lock().await;
        let before = self.read_all().await?;
        let pending = before.iter().filter(|s| s.state == ParkedState::Pending).count();
        let after = self.tidy(now_unix()).await?;
        let still = after.iter().filter(|s| s.state == ParkedState::Pending).count();
        Ok(pending - still)
    }

    /// Every step, newest first, after lapsing expired ones. Pending steps
    /// carry a fresh preview of what they touch.
    pub async fn list(&self) -> Result<Vec<ParkedStep>, ParkError> {
        let mut steps = {
            let _guard = self.lock.lock().await;
            self.tidy(now_unix()).await?
        };
        steps.sort_by_key(|s| std::cmp::Reverse(s.parked_at));
        for step in steps.iter_mut().filter(|s| s.state == ParkedState::Pending) {
            step.preview = preview_for(step, self.preview_root.as_deref());
        }
        Ok(steps)
    }

    /// Resolve one pending step. On approve, `run` executes it — once — and
    /// its `Ok` / `Err` becomes `approved` / `failed` with the text as the
    /// result. Resolving a step that isn't pending (or doesn't exist) is an
    /// error and runs nothing. A19: a *waiting* step never runs here —
    /// whatever `run` is — the decision is recorded and the waiting turn
    /// (woken now) carries the call out.
    pub async fn resolve<F, Fut>(&self, id: &str, approve: bool, run: F) -> Result<ParkedStep, ParkError>
    where
        F: FnOnce(ParkedStep) -> Fut,
        Fut: Future<Output = Result<String, String>>,
    {
        let mut guard = self.lock.lock().await;
        let steps = self.tidy(now_unix()).await?;
        let mut step = steps
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| ParkError::NotFound(id.to_string()))?;
        if step.state != ParkedState::Pending {
            return Err(ParkError::NotPending { id: id.to_string(), state: step.state.as_str() });
        }
        let (state, result) = if step.waiting {
            if approve {
                (ParkedState::Approved, Some(WAITING_APPROVED_RESULT.to_string()))
            } else {
                (ParkedState::Denied, None)
            }
        } else if approve {
            // Stored first: whatever happens to the run, or to PA during it,
            // the step can't run a second time.
            let mut started = step.clone();
            started.state = ParkedState::Failed;
            started.resolved_at = Some(now_unix());
            started.result = Some(CUT_OFF_RESULT.to_string());
            self.write(&started).await?;
            let running = Running::new(self, id);
            drop(guard);
            let ran = run(step.clone()).await;
            guard = self.lock.lock().await;
            drop(running);
            match ran {
                Ok(out) => (ParkedState::Approved, Some(out)),
                Err(why) => (ParkedState::Failed, Some(why)),
            }
        } else {
            (ParkedState::Denied, None)
        };
        step.state = state;
        step.resolved_at = Some(now_unix());
        step.result = result;
        self.write(&step).await?;
        self.audit(AuditEvent::ParkedStepResolved {
            id: step.id.clone(),
            tool: step.tool.clone(),
            outcome: state.as_str().into(),
        });
        self.changed.notify_waiters();
        self.tidy(now_unix()).await?;
        drop(guard);
        Ok(step)
    }
}

/// What a step touches, as it is now: for an `fs.*` call with a `path`, the
/// file's current state; otherwise the arguments. Hidden characters are
/// dropped (newlines and tabs kept): a waiting step's input carries a
/// peer's text, and JSON doesn't escape U+202E (A19 final review).
pub fn preview_for(step: &ParkedStep, root: Option<&Path>) -> Option<String> {
    preview_unfiltered(step, root).map(|text| {
        text.chars()
            .map(|c| if c != '\n' && c != '\t' && is_hidden_char(c) { ' ' } else { c })
            .collect()
    })
}

fn preview_unfiltered(step: &ParkedStep, root: Option<&Path>) -> Option<String> {
    let path = step
        .input
        .get("path")
        .and_then(|p| p.as_str())
        .filter(|_| step.tool.starts_with("fs."));
    let Some(path) = path else {
        return serde_json::to_string_pretty(&step.input).ok();
    };
    let full = match root {
        Some(root) if Path::new(path).is_relative() => root.join(path),
        _ => PathBuf::from(path),
    };
    Some(match std::fs::metadata(&full) {
        Ok(m) if m.is_dir() => format!("Now: {path} is a folder."),
        Ok(_) => {
            // Audit P5: a FIFO the agent made would block this open forever,
            // and an endless file would grow the buffer without bound. Only a
            // regular file is read, opened without blocking, and only the
            // first PREVIEW_BYTES of it.
            use std::io::Read;
            match aivyx_core::tools::fs::open_regular_file(&full) {
                Ok(file) => {
                    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                    let mut bytes = Vec::new();
                    let _ = file.take(PREVIEW_BYTES).read_to_end(&mut bytes);
                    let text = String::from_utf8_lossy(&bytes);
                    let head: String = text.chars().take(PREVIEW_CHARS).collect();
                    let more = if len > bytes.len() as u64 || text.chars().count() > PREVIEW_CHARS {
                        "\n…"
                    } else {
                        ""
                    };
                    format!("Now: {path} ({len} bytes)\n{head}{more}")
                }
                Err(_) => format!("Now: {path} is not a regular file."),
            }
        }
        Err(_) => format!("Now: {path} doesn't exist."),
    })
}

/// Wraps an unattended run's channel: a needs-approval call in a
/// `supervised` area is parked for review; anything else goes to the inner
/// channel (which, for an unattended run, can't ask — so it's refused as
/// before). Every other method delegates unchanged.
pub struct ParkingChannel {
    inner: Arc<dyn ChannelContext + Send + Sync>,
    parker: Arc<StepParker>,
    origin: String,
}

impl ParkingChannel {
    /// `origin` names the run in the review list (`routine digest`).
    pub fn new(
        inner: Arc<dyn ChannelContext + Send + Sync>,
        parker: Arc<StepParker>,
        origin: impl Into<String>,
    ) -> Self {
        ParkingChannel { inner, parker, origin: origin.into() }
    }
}

#[async_trait]
impl ChannelContext for ParkingChannel {
    fn channel_name(&self) -> &str {
        self.inner.channel_name()
    }

    fn platform(&self) -> ChannelPlatform {
        self.inner.platform()
    }

    fn trust_tier(&self) -> TrustTier {
        self.inner.trust_tier()
    }

    fn session_id(&self) -> SessionId {
        self.inner.session_id()
    }

    async fn stream_event(&self, event: StreamEvent<'_>) -> Result<(), ChannelError> {
        self.inner.stream_event(event).await
    }

    async fn finalize(&self, outcome: &TurnOutcome) -> Result<(), ChannelError> {
        self.inner.finalize(outcome).await
    }

    fn cancellation_token(&self) -> CancellationToken {
        self.inner.cancellation_token()
    }

    // A `no_park` request (a playbook step's own approval, A28) is never
    // parked: it goes to the inner channel, which asks in-line or can't.
    fn asks_for_approval(&self, request: &ApprovalRequest) -> bool {
        (!request.no_park && self.parker.parks(&request.scope_base))
            || self.inner.asks_for_approval(request)
    }

    async fn request_approval(&self, request: &ApprovalRequest) -> Approval {
        if !request.no_park && self.parker.parks(&request.scope_base) {
            self.parker.park(request, &self.origin).await
        } else {
            self.inner.request_approval(request).await
        }
    }

    fn session_partition(&self) -> Option<String> {
        self.inner.session_partition()
    }

    fn capability_ceiling(&self) -> Option<aivyx_capability::CapabilitySet> {
        self.inner.capability_ceiling()
    }

    fn confirm_every_action(&self) -> bool {
        self.inner.confirm_every_action()
    }

    fn reset_cancellation(&self) {
        self.inner.reset_cancellation();
    }

    fn cancel_inflight(&self) {
        self.inner.cancel_inflight();
    }
}

/// The daemon's answer to `GetParkedSteps` / `ResolveParkedStep`; `None` for
/// any other query. An approved step runs through `agent` on a local channel
/// at the trust tier it was parked at.
pub async fn handle_parked_query(
    payload: &QueryPayload,
    parker: Option<&StepParker>,
    agent: &Arc<dyn Agent>,
    channel_factory: &ChannelFactory,
) -> Option<QueryResponsePayload> {
    let unavailable = || QueryResponsePayload::QueryError {
        code: "parked_steps_unavailable".into(),
        message: "No area is supervised, so nothing is parked.".into(),
    };
    Some(match payload {
        QueryPayload::GetParkedSteps => match parker {
            None => unavailable(),
            Some(p) => match p.list().await {
                Ok(steps) => QueryResponsePayload::ParkedSteps { steps },
                Err(e) => QueryResponsePayload::QueryError {
                    code: "parked_steps_failed".into(),
                    message: e.to_string(),
                },
            },
        },
        QueryPayload::ResolveParkedStep { id, approve } => match parker {
            None => unavailable(),
            Some(p) => {
                let run = |step: ParkedStep| async move {
                    let channel = crate::local::TierOverride::new(
                        channel_factory(FrontendType::Local),
                        step.trust_tier,
                    );
                    agent.run_approved_call(&step.tool, step.input.clone(), &channel).await
                };
                match p.resolve(id, *approve, run).await {
                    Ok(step) => QueryResponsePayload::ParkedStepResolved { step },
                    Err(e) => QueryResponsePayload::QueryError {
                        code: "resolve_parked_step_failed".into(),
                        message: e.to_string(),
                    },
                }
            }
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_crypto::MasterKey;
    use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch {
        dir: PathBuf,
    }
    impl Scratch {
        fn new() -> Self {
            let tmp = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
            let dir = PathBuf::from(tmp).join(format!("aivyx-parked-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch { dir }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    async fn open_store(scratch: &Scratch, key: u8) -> Arc<dyn Storage> {
        RedbStorage::open(
            StorageConfig::new(scratch.dir.join("s.redb")),
            MasterKey::from_raw([key; 32]),
        )
        .await
        .unwrap()
    }

    fn supervised_fs() -> AreaFlags {
        let mut f = AreaFlags::everywhere(false);
        f.areas.insert("fs".into(), true);
        f
    }

    async fn parker(scratch: &Scratch) -> (StepParker, Arc<dyn Storage>) {
        let store = open_store(scratch, 3).await;
        (StepParker::new(store.domain(KeyDomain::ParkedSteps), supervised_fs(), 7), store)
    }

    fn req(tool: &str, base: &str, path: &str) -> ApprovalRequest {
        ApprovalRequest {
            tool: tool.into(),
            summary: format!("{tool} {path}"),
            input: serde_json::json!({ "path": path }),
            reason: "deleting can't be undone".into(),
            scope_base: base.into(),
            trust_tier: TrustTier::Trusted,
            no_park: false,
        }
    }

    async fn park_id(p: &StepParker, r: &ApprovalRequest) -> String {
        match p.park(r, "routine tidy").await {
            Approval::Parked { id } => id,
            other => panic!("expected Parked, got {other:?}"),
        }
    }

    /// Audit P5: the review list builds a preview from a path in the parked
    /// call; a FIFO the confined agent made must be refused, not opened.
    #[test]
    fn audit_a_preview_of_a_fifo_does_not_hang() {
        let s = Scratch::new();
        let fifo = s.dir.join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let step = ParkedStep {
            id: "abcd1234".into(),
            tool: "fs.write".into(),
            input: serde_json::json!({ "path": fifo.display().to_string(), "content": "x" }),
            summary: "fs.write pipe".into(),
            reason: "overwriting can't be undone".into(),
            area: "fs".into(),
            origin: "routine tidy".into(),
            trust_tier: TrustTier::Trusted,
            parked_at: 0,
            state: ParkedState::Pending,
            resolved_at: None,
            result: None,
            preview: None,
            waiting: false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(preview_for(&step, None));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("preview_for blocked on a FIFO: the Studio's review list would hang a worker thread");
        assert!(got.unwrap().contains("not a regular file"));
    }

    #[tokio::test]
    async fn park_round_trips_and_lists_pending() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        assert_eq!(id.len(), 8);
        let steps = p.list().await.unwrap();
        assert_eq!(steps.len(), 1);
        let step = &steps[0];
        assert_eq!(step.id, id);
        assert_eq!(step.state, ParkedState::Pending);
        assert_eq!(step.area, "fs");
        assert_eq!(step.origin, "routine tidy");
        assert_eq!(step.input, serde_json::json!({"path": "a.txt"}));
        assert!(step.preview.is_some(), "pending steps carry a preview");
    }

    #[tokio::test]
    async fn an_identical_pending_step_is_not_parked_twice() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let a = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let b = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let c = park_id(&p, &req("fs.delete", "fs.delete", "b.txt")).await;
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(p.list().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn approve_runs_once_and_records_the_result() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let runs = AtomicUsize::new(0);
        let run = |step: ParkedStep| {
            runs.fetch_add(1, Ordering::SeqCst);
            assert_eq!(step.input, serde_json::json!({"path": "a.txt"}));
            async { Ok("deleted".to_string()) }
        };
        let done = p.resolve(&id, true, run).await.unwrap();
        assert_eq!(done.state, ParkedState::Approved);
        assert_eq!(done.result.as_deref(), Some("deleted"));
        assert!(done.resolved_at.is_some());
        let again = p
            .resolve(&id, true, |_| async { Ok::<_, String>("again".to_string()) })
            .await
            .unwrap_err();
        assert!(matches!(again, ParkError::NotPending { state: "approved", .. }), "{again:?}");
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_queue_stays_open_while_an_approved_step_runs() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        // What an approved call can do itself: park another, list the queue,
        // and meet a second "approve" for the same step.
        let run = |_| async {
            let other = park_id(&p, &req("fs.delete", "fs.delete", "b.txt")).await;
            let steps = p.list().await.unwrap();
            assert_eq!(steps.len(), 2);
            let this = steps.iter().find(|s| s.id == id).unwrap();
            assert_eq!(this.result.as_deref(), Some(RUNNING_RESULT));
            let again = p.resolve(&id, true, |_| async { panic!("must not run twice") }).await;
            assert!(matches!(again, Err(ParkError::NotPending { state: "approved", .. })));
            Ok(other)
        };
        let done = tokio::time::timeout(Duration::from_secs(5), p.resolve(&id, true, run))
            .await
            .expect("the queue isn't locked by the run")
            .unwrap();
        assert_eq!(done.state, ParkedState::Approved);
        assert_eq!(stored(&p, &id).await.result, done.result);
    }

    #[tokio::test]
    async fn a_step_cut_off_while_running_cannot_run_again() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let cut = p.resolve(&id, true, |_| std::future::pending());
        assert!(tokio::time::timeout(Duration::from_millis(200), cut).await.is_err());
        let after = p.list().await.unwrap().remove(0);
        assert_eq!(after.state, ParkedState::Failed);
        assert_eq!(after.result.as_deref(), Some(CUT_OFF_RESULT));
        let again = p.resolve(&id, true, |_| async { panic!("must not run twice") }).await;
        assert!(again.is_err());
    }

    #[tokio::test]
    async fn deny_never_runs() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let done = p
            .resolve(&id, false, |_| async { panic!("a denied step must not run") })
            .await
            .unwrap();
        assert_eq!(done.state, ParkedState::Denied);
        assert_eq!(done.result, None);
    }

    #[tokio::test]
    async fn a_failed_run_is_recorded_as_failed() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let done = p
            .resolve(&id, true, |_| async { Err::<String, _>("the capability `fs.delete` is not granted any more".to_string()) })
            .await
            .unwrap();
        assert_eq!(done.state, ParkedState::Failed);
        assert!(done.result.unwrap().contains("not granted"));
    }

    #[tokio::test]
    async fn an_unknown_id_is_an_error() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let err = p
            .resolve("nope", true, |_| async { Ok::<_, String>(String::new()) })
            .await
            .unwrap_err();
        assert!(matches!(err, ParkError::NotFound(_)), "{err:?}");
    }

    async fn backdate(p: &StepParker, id: &str, secs: i64) {
        let mut step = p.read_all().await.unwrap().into_iter().find(|s| s.id == id).unwrap();
        step.parked_at -= secs;
        p.write(&step).await.unwrap();
    }

    #[tokio::test]
    async fn an_expired_step_lapses_and_cannot_be_approved() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let fresh = park_id(&p, &req("fs.delete", "fs.delete", "b.txt")).await;
        backdate(&p, &id, 8 * DAY_SECS).await;
        assert_eq!(p.lapse_expired().await.unwrap(), 1);
        let steps = p.list().await.unwrap();
        let lapsed = steps.iter().find(|s| s.id == id).unwrap();
        assert_eq!(lapsed.state, ParkedState::Lapsed);
        assert_eq!(lapsed.result.as_deref(), Some("Not reviewed within 7 days."));
        assert_eq!(steps.iter().find(|s| s.id == fresh).unwrap().state, ParkedState::Pending);
        let err = p
            .resolve(&id, true, |_| async { panic!("a lapsed step must not run") })
            .await
            .unwrap_err();
        assert!(matches!(err, ParkError::NotPending { state: "lapsed", .. }), "{err:?}");
    }

    #[tokio::test]
    async fn retention_keeps_the_newest_resolved_steps() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let base = now_unix() - 10_000;
        for i in 0..(KEEP_RESOLVED + 5) {
            let step = ParkedStep {
                id: format!("old{i:05}"),
                tool: "fs.delete".into(),
                input: serde_json::json!({"path": format!("{i}.txt")}),
                summary: String::new(),
                reason: String::new(),
                area: "fs".into(),
                origin: "routine tidy".into(),
                trust_tier: TrustTier::Trusted,
                parked_at: base,
                state: ParkedState::Denied,
                resolved_at: Some(base + i as i64),
                result: None,
                preview: None,
                waiting: false,
            };
            p.write(&step).await.unwrap();
        }
        let id = park_id(&p, &req("fs.delete", "fs.delete", "new.txt")).await;
        p.resolve(&id, false, |_| async { Ok::<_, String>(String::new()) }).await.unwrap();
        let steps = p.list().await.unwrap();
        assert_eq!(steps.len(), KEEP_RESOLVED);
        assert!(steps.iter().any(|s| s.id == id), "the newest is kept");
        assert!(!steps.iter().any(|s| s.id == "old00000"), "the oldest went");
    }

    #[tokio::test]
    async fn a_full_queue_refuses_new_steps() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        for i in 0..MAX_PENDING {
            park_id(&p, &req("fs.delete", "fs.delete", &format!("{i}.txt"))).await;
        }
        let answer = p.park(&req("fs.delete", "fs.delete", "one-more.txt"), "routine tidy").await;
        assert_eq!(answer, Approval::Unavailable);
        // An identical pending step still dedupes to its id.
        assert!(matches!(
            p.park(&req("fs.delete", "fs.delete", "0.txt"), "routine tidy").await,
            Approval::Parked { .. }
        ));
    }

    /// An inner channel that can't ask (as an unattended run's).
    struct CantAsk;
    #[async_trait]
    impl ChannelContext for CantAsk {
        fn channel_name(&self) -> &str {
            "cant-ask"
        }
        fn platform(&self) -> ChannelPlatform {
            ChannelPlatform::Local
        }
        fn trust_tier(&self) -> TrustTier {
            TrustTier::Untrusted
        }
        fn session_id(&self) -> SessionId {
            SessionId::new()
        }
        async fn stream_event(&self, _: StreamEvent<'_>) -> Result<(), ChannelError> {
            Ok(())
        }
        async fn finalize(&self, _: &TurnOutcome) -> Result<(), ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> CancellationToken {
            CancellationToken::new()
        }
    }

    #[tokio::test]
    async fn the_parking_channel_parks_only_supervised_areas() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let ch = ParkingChannel::new(Arc::new(CantAsk), Arc::clone(&p), "webhook deploy");
        assert_eq!(ch.trust_tier(), TrustTier::Untrusted, "delegates the tier");
        let parked = ch.request_approval(&req("fs.delete", "fs.delete", "a.txt")).await;
        assert!(matches!(parked, Approval::Parked { .. }), "{parked:?}");
        let refused = ch.request_approval(&req("gmail.send", "email.send", "x")).await;
        assert_eq!(refused, Approval::Unavailable);
        let steps = p.list().await.unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].origin, "webhook deploy");
    }

    /// A28: a playbook step's own approval (`no_park`) is never parked: it
    /// goes straight to the inner channel, which here can't ask.
    #[tokio::test]
    async fn a_no_park_request_is_never_parked() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let ch = ParkingChannel::new(Arc::new(CantAsk), Arc::clone(&p), "playbook");
        let mut r = req("fs.delete", "fs.delete", "a.txt");
        r.no_park = true;
        assert!(!ch.asks_for_approval(&r), "the inner channel can't ask");
        assert_eq!(ch.request_approval(&r).await, Approval::Unavailable);
        assert!(p.list().await.unwrap().is_empty(), "nothing parked");
    }

    /// A19: the daemon builds a parker whenever `[federation]` is configured,
    /// even with no supervised area. Such a parker parks no ordinary step:
    /// the parking channel hands every request to its inner channel.
    #[tokio::test]
    async fn a_parker_with_no_supervised_area_parks_nothing() {
        let s = Scratch::new();
        let store = open_store(&s, 3).await;
        let p = Arc::new(StepParker::new(store.domain(KeyDomain::ParkedSteps), AreaFlags::everywhere(false), 7));
        let ch = ParkingChannel::new(Arc::new(CantAsk), Arc::clone(&p), "routine tidy");
        for (tool, base) in [("fs.delete", "fs.delete"), ("shell.exec", "shell.exec"), ("gmail.send", "email.send")] {
            assert!(!p.parks(base));
            let answer = ch.request_approval(&req(tool, base, "a.txt")).await;
            assert_eq!(answer, Approval::Unavailable, "{tool}: the inner channel's answer");
        }
        assert!(p.list().await.unwrap().is_empty());
    }

    /// A `CantAsk` with the two A19 hooks set.
    struct PeerLike;
    #[async_trait]
    impl ChannelContext for PeerLike {
        fn channel_name(&self) -> &str {
            CantAsk.channel_name()
        }
        fn platform(&self) -> ChannelPlatform {
            CantAsk.platform()
        }
        fn trust_tier(&self) -> TrustTier {
            CantAsk.trust_tier()
        }
        fn session_id(&self) -> SessionId {
            CantAsk.session_id()
        }
        async fn stream_event(&self, _: StreamEvent<'_>) -> Result<(), ChannelError> {
            Ok(())
        }
        async fn finalize(&self, _: &TurnOutcome) -> Result<(), ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> CancellationToken {
            CancellationToken::new()
        }
        fn capability_ceiling(&self) -> Option<aivyx_capability::CapabilitySet> {
            Some(aivyx_capability::CapabilitySet::from_scopes([
                aivyx_capability::Scope::parse("fs.read").unwrap(),
            ]))
        }
        fn confirm_every_action(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn the_parking_channel_forwards_the_a19_hooks() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let plain = ParkingChannel::new(Arc::new(CantAsk), Arc::clone(&p), "x");
        assert_eq!(plain.capability_ceiling(), None);
        assert!(!plain.confirm_every_action());
        let peer = ParkingChannel::new(Arc::new(PeerLike), Arc::clone(&p), "x");
        assert!(peer.capability_ceiling().is_some());
        assert_eq!(peer.capability_ceiling(), PeerLike.capability_ceiling());
        assert!(peer.confirm_every_action());
    }

    #[tokio::test]
    async fn a_storage_failure_falls_back_to_refusal() {
        let s = Scratch::new();
        {
            let (p, _store) = parker(&s).await;
            park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        }
        // The same file under another key: every row fails to decrypt.
        let store = open_store(&s, 4).await;
        let p = StepParker::new(store.domain(KeyDomain::ParkedSteps), supervised_fs(), 7);
        let answer = p.park(&req("fs.delete", "fs.delete", "b.txt"), "routine tidy").await;
        assert_eq!(answer, Approval::Unavailable);
    }

    fn step_for(tool: &str, input: serde_json::Value) -> ParkedStep {
        ParkedStep {
            id: "ab12cd34".into(),
            tool: tool.into(),
            input,
            summary: String::new(),
            reason: String::new(),
            area: "fs".into(),
            origin: String::new(),
            trust_tier: TrustTier::Trusted,
            parked_at: 0,
            state: ParkedState::Pending,
            resolved_at: None,
            result: None,
            preview: None,
            waiting: false,
        }
    }

    #[test]
    fn the_preview_shows_the_file_as_it_is_now() {
        let s = Scratch::new();
        std::fs::write(s.dir.join("notes.txt"), "hello").unwrap();
        std::fs::create_dir(s.dir.join("sub")).unwrap();
        let root = Some(s.dir.as_path());
        let file = preview_for(&step_for("fs.delete", serde_json::json!({"path": "notes.txt"})), root);
        assert_eq!(file.as_deref(), Some("Now: notes.txt (5 bytes)\nhello"));
        let dir = preview_for(&step_for("fs.delete", serde_json::json!({"path": "sub"})), root);
        assert_eq!(dir.as_deref(), Some("Now: sub is a folder."));
        let gone = preview_for(&step_for("fs.write", serde_json::json!({"path": "nope.txt"})), root);
        assert_eq!(gone.as_deref(), Some("Now: nope.txt doesn't exist."));
        let other = preview_for(&step_for("gmail.send", serde_json::json!({"to": "a@b.c"})), root);
        assert!(other.unwrap().contains("\"to\": \"a@b.c\""));
    }

    /// A19 final review — the review preview drops hidden characters from
    /// the arguments (JSON leaves U+202E as is) and from file content, and
    /// keeps newlines and tabs.
    #[test]
    fn the_preview_drops_hidden_characters_but_keeps_layout() {
        let step = step_for(
            "federation.task",
            serde_json::json!({"peer": "laptop", "goal": "read \u{202E}txt.exe\u{2066}x\u{FEFF}"}),
        );
        let shown = preview_for(&step, None).unwrap();
        assert!(!shown.chars().any(|c| matches!(c, '\u{202E}' | '\u{2066}' | '\u{FEFF}')), "{shown:?}");
        assert!(shown.contains('\n') && shown.contains("txt.exe"), "{shown:?}");
        let s = Scratch::new();
        std::fs::write(s.dir.join("n.txt"), "a\tb\nc\u{202E}d").unwrap();
        let file = preview_for(&step_for("fs.write", serde_json::json!({"path": "n.txt"})), Some(s.dir.as_path()));
        assert_eq!(file.as_deref(), Some("Now: n.txt (9 bytes)\na\tb\nc d"));
    }

    // ---- A19 — waiting steps (a live turn waits on the decision) ----

    async fn waiting_id(p: &StepParker, r: &ApprovalRequest) -> String {
        p.park_waiting(r, "peer laptop").await.expect("park_waiting")
    }

    async fn stored(p: &StepParker, id: &str) -> ParkedStep {
        p.read_all().await.unwrap().into_iter().find(|s| s.id == id).unwrap()
    }

    /// A19 final review m2 — control and format characters (bidi controls,
    /// zero-width, BOM, tags) never reach a stored review summary.
    #[tokio::test]
    async fn a_parked_summary_drops_hidden_characters() {
        assert_eq!(review_text("a\u{202E}b\u{200B}c\u{2067}d\u{FEFF}e\u{E0041}f\ng"), "a b c d e f g");
        assert_eq!(review_text("plain café ✓"), "plain café ✓");
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let mut r = req("fs.delete", "fs.delete", "a.txt");
        r.summary = "fs.delete \u{202E}txt.exe".into();
        let id = waiting_id(&p, &r).await;
        assert_eq!(stored(&p, &id).await.summary, "fs.delete  txt.exe");
    }

    #[tokio::test]
    async fn a_waiting_step_returns_the_operators_approval() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        assert!(stored(&p, &id).await.waiting);
        let waiter = {
            let (p, id) = (p.clone(), id.clone());
            tokio::spawn(async move {
                p.await_decision(&id, std::time::Duration::from_secs(5), &CancellationToken::new()).await
            })
        };
        tokio::task::yield_now().await;
        let done = p
            .resolve(&id, true, |_| async { panic!("a waiting step must not run on resolve") })
            .await
            .unwrap();
        assert_eq!(done.state, ParkedState::Approved);
        assert_eq!(waiter.await.unwrap(), Approval::Approved);
        let step = stored(&p, &id).await;
        assert_eq!(step.state, ParkedState::Approved);
        assert_eq!(step.result.as_deref(), Some("approved; the waiting run carries it out"));
    }

    #[tokio::test]
    async fn a_waiting_step_returns_denied_on_deny() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let waiter = {
            let (p, id) = (p.clone(), id.clone());
            tokio::spawn(async move {
                p.await_decision(&id, std::time::Duration::from_secs(5), &CancellationToken::new()).await
            })
        };
        let done = p
            .resolve(&id, false, |_| async { panic!("a denied step must not run") })
            .await
            .unwrap();
        assert_eq!(done.state, ParkedState::Denied);
        assert_eq!(done.result, None);
        assert_eq!(waiter.await.unwrap(), Approval::Denied);
    }

    #[tokio::test]
    async fn a_waiting_step_lapses_after_its_timeout() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        tokio::time::pause();
        let waiter = {
            let (p, id) = (p.clone(), id.clone());
            tokio::spawn(async move {
                p.await_decision(&id, std::time::Duration::from_secs(900), &CancellationToken::new()).await
            })
        };
        tokio::time::advance(std::time::Duration::from_secs(901)).await;
        assert_eq!(waiter.await.unwrap(), Approval::TimedOut);
        let step = stored(&p, &id).await;
        assert_eq!(step.state, ParkedState::Lapsed);
        assert_eq!(step.result.as_deref(), Some("timed out waiting for approval"));
        let err = p
            .resolve(&id, true, |_| async { panic!("a lapsed step must not run") })
            .await
            .unwrap_err();
        assert!(matches!(err, ParkError::NotPending { state: "lapsed", .. }), "{err:?}");
    }

    #[tokio::test]
    async fn a_cancelled_wait_lapses_the_step_and_denies() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let cancel = CancellationToken::new();
        let waiter = {
            let (p, id, cancel) = (p.clone(), id.clone(), cancel.clone());
            tokio::spawn(async move { p.await_decision(&id, std::time::Duration::from_secs(60), &cancel).await })
        };
        cancel.cancel();
        assert_eq!(waiter.await.unwrap(), Approval::Denied);
        let step = stored(&p, &id).await;
        assert_eq!(step.state, ParkedState::Lapsed);
        assert_eq!(step.result.as_deref(), Some("the waiting run was cancelled"));
    }

    #[tokio::test]
    async fn resolve_wakes_the_waiting_turn_without_the_poll() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        tokio::time::pause();
        let start = tokio::time::Instant::now();
        let waiter = {
            let (p, id) = (p.clone(), id.clone());
            tokio::spawn(async move {
                p.await_decision(&id, std::time::Duration::from_secs(900), &CancellationToken::new()).await
            })
        };
        tokio::task::yield_now().await;
        p.resolve(&id, true, |_| async { panic!("must not run") }).await.unwrap();
        assert_eq!(waiter.await.unwrap(), Approval::Approved);
        assert!(start.elapsed() < WAIT_POLL, "woken by resolve, not by the poll: {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn a_decision_already_stored_wins_over_a_timeout() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        p.resolve(&id, true, |_| async { panic!("must not run") }).await.unwrap();
        // The timeout fires in the same instant the operator approved:
        // the lapse re-reads under the lock and returns the stored answer.
        assert_eq!(p.lapse_waiting(&id, TIMED_OUT_RESULT, Approval::TimedOut).await, Approval::Approved);
        assert_eq!(stored(&p, &id).await.state, ParkedState::Approved);
    }

    #[tokio::test]
    async fn a_waiting_step_resolved_by_another_parker_is_seen_by_polling() {
        // As when another process writes the same store: no in-process
        // wake-up, only the storage poll.
        let s = Scratch::new();
        let (p, store) = parker(&s).await;
        let other = StepParker::new(store.domain(KeyDomain::ParkedSteps), supervised_fs(), 7);
        let p = Arc::new(p);
        let id = waiting_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let waiter = {
            let (p, id) = (p.clone(), id.clone());
            tokio::spawn(async move {
                p.await_decision(&id, std::time::Duration::from_secs(10), &CancellationToken::new()).await
            })
        };
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        other.resolve(&id, false, |_| async { panic!("must not run") }).await.unwrap();
        let got = tokio::time::timeout(std::time::Duration::from_secs(3), waiter).await;
        assert_eq!(got.expect("the poll saw the decision").unwrap(), Approval::Denied);
    }

    #[tokio::test]
    async fn a_restart_lapses_orphaned_waiting_steps_only() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let ordinary = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        let waiting = waiting_id(&p, &req("fs.delete", "fs.delete", "b.txt")).await;
        // A waiting step already decided stays as it is.
        let decided = waiting_id(&p, &req("fs.delete", "fs.delete", "c.txt")).await;
        p.resolve(&decided, false, |_| async { panic!("must not run") }).await.unwrap();
        assert_eq!(p.lapse_orphaned_waiting().await.unwrap(), 1);
        let w = stored(&p, &waiting).await;
        assert_eq!(w.state, ParkedState::Lapsed);
        assert_eq!(w.result.as_deref(), Some(ORPHANED_RESULT));
        assert_eq!(stored(&p, &ordinary).await.state, ParkedState::Pending);
        assert_eq!(stored(&p, &decided).await.state, ParkedState::Denied);
        assert_eq!(p.lapse_orphaned_waiting().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn an_ordinary_parked_step_still_runs_on_approve() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let id = park_id(&p, &req("fs.delete", "fs.delete", "a.txt")).await;
        assert!(!stored(&p, &id).await.waiting);
        let runs = AtomicUsize::new(0);
        let done = p
            .resolve(&id, true, |_| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok("deleted".to_string()) }
            })
            .await
            .unwrap();
        assert_eq!(done.state, ParkedState::Approved);
        assert_eq!(done.result.as_deref(), Some("deleted"));
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn waiting_and_ordinary_steps_never_dedup_into_each_other() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        let r = req("fs.delete", "fs.delete", "a.txt");
        let ordinary = park_id(&p, &r).await;
        let waiting = waiting_id(&p, &r).await;
        let waiting_again = waiting_id(&p, &r).await;
        assert_ne!(ordinary, waiting);
        assert_ne!(waiting, waiting_again, "each waiting turn has its own step");
        assert_eq!(park_id(&p, &r).await, ordinary);
    }

    #[tokio::test]
    async fn waiting_steps_count_toward_max_pending() {
        let s = Scratch::new();
        let (p, _store) = parker(&s).await;
        for i in 0..MAX_PENDING / 2 {
            park_id(&p, &req("fs.delete", "fs.delete", &format!("{i}.txt"))).await;
        }
        for i in MAX_PENDING / 2..MAX_PENDING {
            waiting_id(&p, &req("fs.delete", "fs.delete", &format!("{i}.txt"))).await;
        }
        let err = p
            .park_waiting(&req("fs.delete", "fs.delete", "one-more.txt"), "peer laptop")
            .await
            .unwrap_err();
        assert!(matches!(err, ParkError::Full), "{err:?}");
        assert_eq!(
            p.park(&req("fs.delete", "fs.delete", "one-more.txt"), "routine tidy").await,
            Approval::Unavailable
        );
    }
}

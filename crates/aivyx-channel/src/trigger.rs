//! Unified trigger dispatch — Phase 27 Task 2.
//!
//! All daemon trigger types (cron schedules, webhooks, file watchers)
//! converge on the same turn-dispatch path: construct a `Message`,
//! acquire the turn lock, run `agent.turn()`, and log the outcome.
//! This module owns the shared dispatch logic so that each trigger
//! source only needs to decide *when* to fire and *what* prompt to
//! send.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use aivyx_audit::{
    AuditEvent, AuditWriter, AutoNotifyOutcomeSummary, HeadlessSurfaceSummary, PersistentAuditLog,
    TriggerKindSummary,
};
use aivyx_core::{Agent, GatePolicy, Message, SessionId, TurnOutcome};

use aivyx_storage::DomainHandle;

use crate::daemon_ipc::FrontendType;
use crate::daemon_server::ChannelFactory;
use crate::mission;
use crate::notify_dispatcher::{NotifyDispatcher, NotifyError};

// ---------------------------------------------------------------------------
// Trigger source tag — carried through dispatch for logging / audit.
// ---------------------------------------------------------------------------

/// Identifies the origin of a triggered turn. Carried through the
/// dispatch path for logging; will also inform audit attribution in
/// future phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerSource {
    Cron,
    Webhook,
    FileWatch,
    /// Phase 71 — reflection-scheduler fire. Distinct from `Cron`
    /// so audit forensics + log lines can tell self-learning
    /// reflection turns apart from operator-declared cron jobs.
    Reflection,
    /// Phase 173 — autonomous-loop fire (the Aivyx Ralph loop).
    /// Distinct from `Cron` / `Reflection` so audit forensics +
    /// log lines can isolate the autonomous loop's per-iteration
    /// turns.
    Loop,
    /// Chapter Herald — a team mission reached a terminal phase
    /// (Done/Rejected/Halted). Distinct from the LLM-turn trigger
    /// sources above: a mission notification fires once per
    /// mission, not per turn, and never wraps a fresh turn itself
    /// (the mission already ran).
    Mission,
}

impl std::fmt::Display for TriggerSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TriggerSource::Cron => write!(f, "cron"),
            TriggerSource::Webhook => write!(f, "webhook"),
            TriggerSource::FileWatch => write!(f, "file-watch"),
            TriggerSource::Reflection => write!(f, "reflection"),
            TriggerSource::Loop => write!(f, "loop"),
            TriggerSource::Mission => write!(f, "mission"),
        }
    }
}

/// How a parked step names the run that parked it: `routine digest`,
/// `webhook deploy`, `file watch inbox`, `autonomous loop`.
pub fn origin_label(source: TriggerSource, trigger_id: &str) -> String {
    let id = trigger_id.strip_prefix("cfg-").unwrap_or(trigger_id);
    match source {
        TriggerSource::Cron => format!("routine {id}"),
        TriggerSource::Webhook => format!("webhook {id}"),
        TriggerSource::FileWatch => format!("file watch {id}"),
        TriggerSource::Reflection => "reflection".to_string(),
        TriggerSource::Loop => "autonomous loop".to_string(),
        TriggerSource::Mission => format!("mission {id}"),
    }
}

impl From<TriggerSource> for TriggerKindSummary {
    /// Phase 67 — runtime trigger kind → audit summary kind.
    /// One-way conversion used by the audit-emission path in
    /// [`TriggerDispatch::fire`].
    fn from(src: TriggerSource) -> Self {
        match src {
            TriggerSource::Cron => TriggerKindSummary::Cron,
            TriggerSource::Webhook => TriggerKindSummary::Webhook,
            TriggerSource::FileWatch => TriggerKindSummary::FileWatch,
            TriggerSource::Reflection => TriggerKindSummary::Reflection,
            TriggerSource::Loop => TriggerKindSummary::Loop,
            TriggerSource::Mission => TriggerKindSummary::Mission,
        }
    }
}

/// Phase 67 — runtime [`NotifyError`] → audit [`AutoNotifyOutcomeSummary::Failed`].
/// Same `error_kind` labels the `notify.send` tool uses (Phase
/// 62 Q4(a)), so forensic searches can grep across both
/// agent-initiated and daemon-initiated notify failures
/// uniformly.
pub fn outcome_from_notify_error(e: &NotifyError) -> AutoNotifyOutcomeSummary {
    let (error_kind, error_message) = match e {
        NotifyError::Transport(s) => ("transport", s.clone()),
        NotifyError::Auth(s) => ("auth", s.clone()),
        NotifyError::Rejected(status) => ("rejected", format!("HTTP {status}")),
        NotifyError::Timeout => ("timeout", "operation timed out".to_string()),
        NotifyError::UnknownTarget(name) => {
            ("unknown_target", format!("no notify_target named `{name}`"))
        }
    };
    AutoNotifyOutcomeSummary::Failed {
        error_kind: error_kind.to_string(),
        error_message,
    }
}

// ---------------------------------------------------------------------------
// Shared turn-dispatch context.
// ---------------------------------------------------------------------------

/// The agents for triggers that name a role other than the active one.
#[derive(Clone)]
pub struct RoleAgents {
    active: String,
    known: std::collections::BTreeSet<String>,
    build: Arc<RoleAgentBuilder>,
}

pub type RoleAgentBuilder = dyn Fn(&str) -> Result<Arc<dyn Agent>, String> + Send + Sync;

impl RoleAgents {
    /// `known` are the roles in the config; `build` makes the agent for one.
    pub fn new(
        active: String,
        known: impl IntoIterator<Item = String>,
        build: Arc<RoleAgentBuilder>,
    ) -> Self {
        RoleAgents { active, known: known.into_iter().collect(), build }
    }

    /// The agent for a trigger's `role`; `None` for the daemon's own agent.
    ///
    /// Only the operator writes `cfg-` triggers. The others may come from the
    /// agent, which must not reach a role this way that it couldn't enter with
    /// `role.switch`. Those also say `default` when no role was picked.
    fn agent_for(
        &self,
        trigger_id: &str,
        role: &str,
        own: &aivyx_capability::CapabilitySet,
    ) -> Result<Option<Arc<dyn Agent>>, String> {
        let from_config = trigger_id.starts_with("cfg-");
        if role.is_empty() || role == self.active || (!from_config && role == "default") {
            return Ok(None);
        }
        if !self.known.contains(role) {
            if from_config {
                return Err(format!("the role `{role}` isn't in the config"));
            }
            eprintln!(
                "aivyx-pa trigger: {trigger_id:?} names the unknown role {role:?}; \
                 running it as `{}`",
                self.active
            );
            return Ok(None);
        }
        let may_enter = aivyx_capability::Scope::parse(&format!("role.switch:{role}"))
            .is_some_and(|scope| own.grants(&scope));
        if !from_config && !may_enter {
            return Err(format!(
                "it was set up by the agent, which may not switch to the role `{role}`"
            ));
        }
        (self.build)(role).map(Some)
    }
}

/// Shared state for trigger dispatch. Created once at daemon startup
/// and cloned into each trigger subsystem (scheduler, webhook listener,
/// file watcher).
#[derive(Clone)]
pub struct TriggerDispatch {
    agent: Arc<dyn Agent>,
    channel_factory: ChannelFactory,
    /// Serializes triggered turns so concurrent fires don't interleave.
    turn_lock: Arc<Mutex<()>>,
    /// Optional mission store for automatic mission wrapping.
    mission_store: Option<DomainHandle>,
    /// Optional notify dispatcher for Phase 63 auto-notify sugar.
    /// When set, a trigger with `notify_target = Some(name)` fires
    /// the named target's backend after the turn completes.
    notify_dispatcher: Option<Arc<NotifyDispatcher>>,
    /// Phase 67 — optional audit log handle. When set, every
    /// auto-notify fire (delivered, skipped-empty, or failed)
    /// emits an `AuditEvent::AutoNotifyDispatched` entry. When
    /// `None`, the auto-notify path runs as before (eprintln
    /// only) — same shape as the existing audit hook
    /// integration in tool calls.
    audit_log: Option<Arc<PersistentAuditLog>>,
    /// Phase 73 — per-target policy map (retry + rate-limit).
    /// Populated at daemon startup from the loaded
    /// `[[notify_target]]` blocks. Empty map → every dispatch
    /// uses the zero-retry / no-rate-limit defaults (today's
    /// behavior).
    target_policies: Arc<std::collections::HashMap<String, TargetPolicy>>,
    /// Chapter Herald — the operator's `[[notify_target]] default =
    /// true` name, resolved ONCE at daemon startup from the same
    /// target list `build_notify_dispatcher` used (which may include
    /// an in-memory-only synthesized `webui` target — see
    /// `aivyx.rs`'s daemon startup). A trigger whose caller passed an
    /// EMPTY `notify_targets` falls back to this live default instead
    /// of staying silent — covers Studio-created and agent-created
    /// schedules, which (unlike `[[schedule]]` TOML entries) never go
    /// through the config-load-time default-baking step.
    default_notify_target: Option<String>,
    /// Phase 73 — in-memory rate-limit registry per Q3(a).
    /// `Arc<...>` because the dispatcher is `Clone` and the
    /// registry state needs to be shared across clones (the
    /// scheduler / webhook listener / file watcher all hold
    /// their own clone of the dispatcher).
    rate_limit_registry: Arc<RateLimitRegistry>,
    /// Chapter H — the gate posture for triggered turns. Every `TriggerSource`
    /// (Cron / Webhook / FileWatch / Reflection / Loop) is **operator-absent**,
    /// so this defaults to `RejectAndAbort` (headless): an escalation can't park
    /// behind a gate no one will answer — it's recorded as a refusal and the
    /// mission ends.
    gate_policy: GatePolicy,
    /// Model routing Part 3b (A16) — the `on_failure` arming, attached only
    /// when `on_failure` is on. [`Self::fire_armed`] arms the fired turn's
    /// conversation through it before the turn runs; `None` (the default)
    /// ⇒ nothing is ever armed.
    arming: Option<Arc<dyn aivyx_core::EscalationArming>>,
    /// Supervised batching — when set, a headless fire parks a
    /// needs-approval call in a `supervised` area for the operator's review
    /// instead of refusing it. `None` (no area is supervised) ⇒ refused as
    /// before.
    step_parker: Option<Arc<crate::parked_steps::StepParker>>,
    /// Playbooks (A28) — the library a playbook schedule's `unattended` is
    /// read from. `None` ⇒ every playbook schedule is refused.
    playbooks: Option<Arc<crate::playbooks::PlaybookLibrary>>,
    /// `None` ⇒ every trigger runs as the daemon's own agent.
    role_agents: Option<RoleAgents>,
    /// Cancelled when the daemon shuts down: a playbook schedule's run
    /// stops between steps. A fresh token (never cancelled) by default.
    shutdown: aivyx_core::CancellationToken,
}

/// Phase 73 — per-target retry + rate-limit policy snapshot.
/// One entry per `[[notify_target]]` block.
#[derive(Debug, Clone, Default)]
pub struct TargetPolicy {
    pub retry_count: u32,
    pub retry_backoff_ms_start: u64,
    pub rate_limit_max: Option<u32>,
    pub rate_limit_window_secs: Option<u64>,
}

impl TargetPolicy {
    /// Build the dispatcher's `target_policies` map from the
    /// loaded `[[notify_target]]` config.
    pub fn map_from_targets(
        targets: &[aivyx_config::NotifyTargetConfig],
    ) -> std::collections::HashMap<String, TargetPolicy> {
        targets
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    TargetPolicy {
                        retry_count: t.retry_count,
                        retry_backoff_ms_start: t.retry_backoff_ms_start,
                        rate_limit_max: t.rate_limit_max,
                        rate_limit_window_secs: t.rate_limit_window_secs,
                    },
                )
            })
            .collect()
    }
}

/// Phase 73 — per-target sliding-window rate-limit registry.
/// Each target gets its own `VecDeque<u64>` of recent dispatch
/// timestamps (epoch ms); `check_and_record` evicts timestamps
/// outside the window before deciding admit / reject.
///
/// State lives in memory for the daemon's lifetime per Q3(a).
/// Daemon restart resets the bucket — acceptable for v1 since
/// the audit chain remains the canonical record of what
/// actually dispatched.
/// The bucket for a target is already at its configured `max` for the
/// current window — `check_and_record` left the bucket unchanged.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("rate limit exceeded for this target's configured window")]
pub struct RateLimitExceeded;

#[derive(Debug, Default)]
pub struct RateLimitRegistry {
    state: tokio::sync::Mutex<
        std::collections::HashMap<String, std::collections::VecDeque<u64>>,
    >,
}

impl RateLimitRegistry {
    pub fn new() -> Self {
        Self {
            state: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// Test whether a dispatch at `now_ms` fits within the budget
    /// for `target`. On Ok the timestamp is recorded; on Err the
    /// bucket is unchanged. Caller passes the policy values
    /// directly so the registry stays config-agnostic.
    pub async fn check_and_record(
        &self,
        target: &str,
        max: u32,
        window_secs: u64,
        now_ms: u64,
    ) -> Result<(), RateLimitExceeded> {
        let window_ms = window_secs.saturating_mul(1000);
        let cutoff = now_ms.saturating_sub(window_ms);
        let mut state = self.state.lock().await;
        let bucket = state.entry(target.to_string()).or_default();
        // Evict entries older than the window.
        while bucket.front().is_some_and(|&t| t < cutoff) {
            bucket.pop_front();
        }
        if (bucket.len() as u32) >= max {
            return Err(RateLimitExceeded);
        }
        bucket.push_back(now_ms);
        Ok(())
    }

    /// Test-only: read the bucket length for inspection.
    #[cfg(test)]
    pub async fn len_for(&self, target: &str) -> usize {
        self.state
            .lock()
            .await
            .get(target)
            .map(|b| b.len())
            .unwrap_or(0)
    }
}

impl TriggerDispatch {
    pub fn new(agent: Arc<dyn Agent>, channel_factory: ChannelFactory) -> Self {
        Self {
            agent,
            channel_factory,
            turn_lock: Arc::new(Mutex::new(())),
            mission_store: None,
            notify_dispatcher: None,
            audit_log: None,
            target_policies: Arc::new(std::collections::HashMap::new()),
            default_notify_target: None,
            rate_limit_registry: Arc::new(RateLimitRegistry::new()),
            // Trigger fires are operator-absent → headless by default.
            gate_policy: GatePolicy::RejectAndAbort,
            arming: None,
            step_parker: None,
            playbooks: None,
            role_agents: None,
            shutdown: aivyx_core::CancellationToken::new(),
        }
    }

    /// The daemon's shutdown token: a playbook schedule's run is given a
    /// child of it, so shutting down stops the run between steps.
    pub fn with_shutdown(mut self, shutdown: aivyx_core::CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    pub fn with_role_agents(mut self, agents: RoleAgents) -> Self {
        self.role_agents = Some(agents);
        self
    }

    /// Playbooks (A28) — the library [`Self::fire_playbook`] checks.
    pub fn with_playbooks(mut self, library: Arc<crate::playbooks::PlaybookLibrary>) -> Self {
        self.playbooks = Some(library);
        self
    }

    /// Playbooks (A28) — a `[[schedule]] playbook = ...` fire. Nobody is
    /// there to approve, so the playbook must say `unattended = true`;
    /// otherwise nothing runs and `PlaybookRun { outcome: "refused: not
    /// unattended", by: "schedule" }` is audited. The check here is an
    /// early answer only: the agent refuses again on the very copy it plans
    /// from (`PlaybookRunBy::Schedule`), so an edit while this fire waits
    /// for the turn lock can't run an attended playbook. An unattended one
    /// runs through `Agent::run_playbook` (every step through the normal
    /// per-call path, no model), under the turn lock, with a child of the
    /// daemon's shutdown token, and is audited as `by: "schedule"`. The
    /// report goes to the notify targets as a turn's reply would
    /// (`notify_when`: a failed or cancelled run is a failure). A refusal's
    /// reason is a fixed notice ([`crate::playbooks::not_started_notice`]):
    /// the agent's own can quote a line of the file.
    pub async fn fire_playbook(
        &self,
        trigger_id: &str,
        name: &str,
        params: &std::collections::BTreeMap<String, String>,
        notify_targets: &[String],
        notify_when: aivyx_config::NotifyWhen,
    ) -> Result<aivyx_core::PlaybookReport, String> {
        use crate::playbooks::{
            BY_SCHEDULE, NOT_STARTED, NOT_UNATTENDED, audit_run, not_started_notice,
            not_unattended_notice,
        };
        eprintln!("aivyx-pa trigger: firing cron {trigger_id:?} (playbook={name:?})");
        let session_id = SessionId::new();
        let refuse = |outcome: &str| {
            audit_run(
                self.audit_log.as_deref(),
                name,
                &uuid::Uuid::new_v4().to_string(),
                outcome,
                BY_SCHEDULE,
            );
            if outcome == NOT_UNATTENDED {
                not_unattended_notice(name)
            } else {
                not_started_notice(name)
            }
        };
        let Some(library) = &self.playbooks else {
            return Err(refuse(NOT_STARTED));
        };
        let result = match library.load(name) {
            Err(_) => Err(refuse(NOT_STARTED)),
            Ok(pb) if !pb.unattended => Err(refuse(NOT_UNATTENDED)),
            Ok(_) => {
                let channel = (self.channel_factory)(FrontendType::Local);
                let _guard = self.turn_lock.lock().await;
                crate::playbooks::run_audited(
                    self.agent.as_ref(),
                    name,
                    params.clone(),
                    aivyx_core::PlaybookRunBy::Schedule,
                    channel.as_ref(),
                    self.shutdown.child_token(),
                    self.audit_log.as_deref(),
                )
                .await
                // The agent's reason stays here: only a fixed notice
                // leaves (notify targets, the scheduler's log).
                .map_err(|e| {
                    if e.ends_with(aivyx_core::PLAYBOOK_NOT_UNATTENDED) {
                        not_unattended_notice(name)
                    } else {
                        not_started_notice(name)
                    }
                })
            }
        };
        let (body, failed) = match &result {
            Ok(r) => (r.text.clone(), r.outcome != "succeeded"),
            Err(notice) => (notice.clone(), true),
        };
        eprintln!(
            "aivyx-pa trigger: cron {trigger_id:?} playbook {name:?}: {}",
            match &result {
                Ok(r) => r.outcome.as_str(),
                Err(_) => "refused",
            }
        );
        use aivyx_config::NotifyWhen;
        let gate = match notify_when {
            NotifyWhen::Always => true,
            NotifyWhen::OnFailed => failed,
            NotifyWhen::OnCompletedNonEmpty | NotifyWhen::OnCompletedGrounded => {
                !failed && !body.trim().is_empty()
            }
        };
        self.notify_body(
            session_id,
            TriggerSource::Cron,
            trigger_id,
            body,
            gate,
            notify_targets,
            notify_when,
        )
        .await;
        result
    }

    /// A20 — the lock that serializes fired turns, so the board's role runs
    /// take turns with triggers instead of interleaving.
    pub fn turn_lock(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.turn_lock)
    }

    /// A20 — share a lock made elsewhere (the board's), so its role runs and
    /// these fires take turns.
    pub fn with_turn_lock(mut self, lock: Arc<Mutex<()>>) -> Self {
        self.turn_lock = lock;
        self
    }

    /// Supervised batching — park needs-approval calls in `supervised` areas
    /// (headless fires only).
    pub fn with_step_parker(mut self, parker: Arc<crate::parked_steps::StepParker>) -> Self {
        self.step_parker = Some(parker);
        self
    }

    /// Model routing Part 3b (A16) — attach the `on_failure` arming so
    /// [`Self::fire_armed`] can arm a fired turn for shared escalation. The
    /// daemon attaches it only when `on_failure` is on.
    pub fn with_escalation_arming(
        mut self,
        arming: Arc<dyn aivyx_core::EscalationArming>,
    ) -> Self {
        self.arming = Some(arming);
        self
    }

    /// Chapter H — override the gate posture (e.g. an operator-watched webhook
    /// could be `Interactive`). Defaults to `RejectAndAbort`, since every
    /// trigger source is operator-absent.
    pub fn with_gate_policy(mut self, policy: GatePolicy) -> Self {
        self.gate_policy = policy;
        self
    }

    /// Phase 73 — attach the per-target retry + rate-limit
    /// policy map built from the loaded `[[notify_target]]`
    /// config. Replaces any previously-set map. Without this
    /// call, every target dispatches with the default
    /// (zero retries, no rate limit) — today's behavior.
    pub fn with_target_policies(
        mut self,
        policies: std::collections::HashMap<String, TargetPolicy>,
    ) -> Self {
        self.target_policies = Arc::new(policies);
        self
    }

    /// Attach a mission store so that triggers with `wrap_mission = true`
    /// can create missions automatically.
    pub fn with_mission_store(mut self, store: DomainHandle) -> Self {
        self.mission_store = Some(store);
        self
    }

    /// Phase 63 Task 3 — attach a `NotifyDispatcher` so triggers
    /// with `notify_target = Some(name)` can auto-dispatch their
    /// turn's final response after completion.
    /// Chapter Herald — set the live default-target fallback name.
    pub fn with_default_notify_target(mut self, name: Option<String>) -> Self {
        self.default_notify_target = name;
        self
    }

    pub fn with_notify_dispatcher(mut self, dispatcher: Arc<NotifyDispatcher>) -> Self {
        self.notify_dispatcher = Some(dispatcher);
        self
    }

    /// Phase 67 — attach a persistent audit log so trigger-fired
    /// auto-notify events land in the chain alongside
    /// `TurnStarted` / `TurnEnded`. Optional: when the daemon's
    /// startup didn't open an audit log (e.g. PoC harness path),
    /// auto-notify falls back to eprintln-only behavior.
    pub fn with_audit_log(mut self, audit_log: Arc<PersistentAuditLog>) -> Self {
        self.audit_log = Some(audit_log);
        self
    }

    /// Fire a single triggered turn through the agent.
    ///
    /// Acquires the turn lock, constructs a `Message` from the prompt,
    /// dispatches through `agent.turn()`, and returns the wall-clock
    /// duration of the turn (for logging / metrics).
    ///
    /// When `wrap_mission` is true and a mission store is configured,
    /// a `MissionRecord` is created before the turn (state Created →
    /// Running) and completed or failed after the turn finishes.
    ///
    /// Phase 63 Task 3: when `notify_target` is `Some` and a notify
    /// dispatcher is configured, after the turn completes the
    /// agent's final response is auto-pushed to the named target.
    /// Q2(a): empty agent response skips the dispatch.
    /// Q3(a): failed turns dispatch a synthesized body.
    /// Q4(a): subject is `<kind>: <trigger-id>`.
    pub async fn fire(
        &self,
        source: TriggerSource,
        trigger_id: &str,
        prompt: &str,
        wrap_mission: bool,
        notify_targets: &[String],
        notify_when: aivyx_config::NotifyWhen,
    ) -> Duration {
        self.fire_armed(
            source,
            trigger_id,
            prompt,
            wrap_mission,
            notify_targets,
            notify_when,
            None,
        )
        .await
    }

    /// [`Self::fire`] as `role`. A trigger whose role can't be used doesn't
    /// run at all, and its notify targets are told why.
    #[allow(clippy::too_many_arguments)]
    pub async fn fire_as(
        &self,
        role: &str,
        source: TriggerSource,
        trigger_id: &str,
        prompt: &str,
        wrap_mission: bool,
        notify_targets: &[String],
        notify_when: aivyx_config::NotifyWhen,
    ) {
        let agent = match &self.role_agents {
            Some(roles) => roles.agent_for(trigger_id, role, self.agent.capabilities()),
            None => Ok(None),
        };
        match agent {
            Ok(agent) => {
                let mut dispatch = self.clone();
                if let Some(agent) = agent {
                    dispatch.agent = agent;
                }
                dispatch
                    .fire(source, trigger_id, prompt, wrap_mission, notify_targets, notify_when)
                    .await;
            }
            Err(why) => {
                let body = format!("The {} didn't run: {why}.", origin_label(source, trigger_id));
                eprintln!("aivyx-pa trigger: {body}");
                use aivyx_config::NotifyWhen::{Always, OnFailed};
                let gate = matches!(notify_when, Always | OnFailed);
                let session = SessionId::new();
                self.notify_body(
                    session,
                    source,
                    trigger_id,
                    body,
                    gate,
                    notify_targets,
                    notify_when,
                )
                .await;
            }
        }
    }

    /// [`Self::fire`], optionally arming the turn for `on_failure` cloud
    /// escalation (model routing Part 3b, A16). With `arm_signal = Some(..)`
    /// and an arming attached ([`Self::with_escalation_arming`]), the fired
    /// turn's conversation — the channel's session, the key the agent
    /// brackets its turn with — is armed immediately before `agent.turn`,
    /// so exactly this turn may escalate (under the routing guard's usual
    /// taint / mode gate). `None`, or no arming attached, is exactly `fire`.
    #[allow(clippy::too_many_arguments)]
    pub async fn fire_armed(
        &self,
        source: TriggerSource,
        trigger_id: &str,
        prompt: &str,
        wrap_mission: bool,
        notify_targets: &[String],
        notify_when: aivyx_config::NotifyWhen,
        arm_signal: Option<&'static str>,
    ) -> Duration {
        eprintln!(
            "aivyx-pa trigger: firing {source} {trigger_id:?} (prompt={prompt:?}, mission={wrap_mission})",
        );

        // Chapter H (Task 2) — THREAT_MODEL.md is explicit that webhook
        // requests run `Untrusted` by default. Every trigger source
        // shares the same `channel_factory` (there's no per-source
        // frontend distinction below `FrontendType::Local`), so without
        // this branch a webhook fire got `LocalChannel`'s hardcoded
        // `Trusted` tier — the highest capability ceiling — for a
        // request that, even post-auth (Task 1), originates outside the
        // operator's own shell. Scoped to `Webhook` only: every other
        // trigger source keeps going through the unmodified
        // `channel_factory` path unchanged.
        let channel: Arc<dyn aivyx_core::ChannelContext + Send + Sync> =
            if source == TriggerSource::Webhook {
                Arc::new(crate::local::TierOverride::new(
                    (self.channel_factory)(FrontendType::Local),
                    aivyx_capability::TrustTier::Untrusted,
                ))
            } else {
                (self.channel_factory)(FrontendType::Local)
            };
        // Supervised batching — nobody is here to answer, so a
        // needs-approval call in a `supervised` area is parked for the
        // operator's review instead of refused.
        let channel: Arc<dyn aivyx_core::ChannelContext + Send + Sync> = match &self.step_parker {
            Some(parker) if self.gate_policy.is_headless() => {
                Arc::new(crate::parked_steps::ParkingChannel::new(
                    channel,
                    Arc::clone(parker),
                    origin_label(source, trigger_id),
                ))
            }
            _ => channel,
        };
        // Phase 67 — keep the session_id around so the audit
        // event can carry it; the same id is recorded on the
        // `TurnStarted` audit entry emitted from agent.turn().
        let session_id = SessionId::new();
        // System-originated: routine/reflection prompts are already fully
        // engineered — instruction-bearing context injection (skill
        // procedures) must not compete with them.
        let msg = Message::text(session_id, prompt.to_owned()).system_originated();

        // Create mission if requested.
        let mission_id = if wrap_mission {
            if let Some(store) = &self.mission_store {
                let mid = format!("trg-{}", uuid::Uuid::new_v4().as_simple());
                let description = format!(
                    "{source} trigger {trigger_id}: {prompt}",
                );
                let mut record = mission::MissionRecord::new(
                    mid.clone(),
                    "default".into(),
                    description,
                );
                if let Err(e) = mission::create_mission(store, &record).await {
                    eprintln!("aivyx-pa trigger: failed to create mission for {trigger_id}: {e}");
                    None
                } else {
                    // Transition to Running immediately.
                    let _ = mission::transition_to_running(&mut record);
                    if let Err(e) = mission::update_mission(store, &record).await {
                        eprintln!("aivyx-pa trigger: failed to start mission {mid}: {e}");
                    }
                    Some(mid)
                }
            } else {
                eprintln!(
                    "aivyx-pa trigger: wrap_mission requested for {trigger_id} but no mission store configured"
                );
                None
            }
        } else {
            None
        };

        let start = std::time::Instant::now();
        let _guard = self.turn_lock.lock().await;
        if let (Some(signal), Some(arming)) = (arm_signal, &self.arming) {
            let session = channel.session_id().to_string();
            // This path discards the hint, so whether the channel could
            // allow cloud use doesn't matter: say it can't.
            let (newly, _hint) = arming.arm(&session, signal, false).await;
            eprintln!(
                "aivyx-pa trigger: {source} {trigger_id:?} armed for on_failure \
                 escalation ({signal}{})",
                if newly { "" } else { ", already armed" },
            );
        }
        let outcome = self.agent.turn(msg, channel.as_ref()).await;
        drop(_guard);
        let elapsed = start.elapsed();

        eprintln!(
            "aivyx-pa trigger: {source} {trigger_id:?} turn outcome: {outcome:?} ({elapsed:.1?})",
        );

        // Complete or fail the mission based on turn outcome.
        if let (Some(mid), Some(store)) = (&mission_id, &self.mission_store) {
            let result = async {
                let mut record = mission::get_mission(store, mid)
                    .await
                    .map_err(|e| format!("get mission: {e}"))?
                    .ok_or_else(|| format!("mission {mid} not found"))?;

                match &outcome {
                    TurnOutcome::Completed { .. } => {
                        mission::complete_mission(&mut record)
                            .map_err(|e| format!("complete mission: {e}"))?;
                    }
                    TurnOutcome::Failed(_)
                    | TurnOutcome::Cancelled { .. }
                    | TurnOutcome::TimedOut { .. }
                    | TurnOutcome::MaxStepsExceeded { .. }
                    | TurnOutcome::Looping { .. } => {
                        // Cancel rather than fail — the mission itself didn't
                        // hit a gate rejection, the turn just didn't succeed.
                        // `MaxStepsExceeded` joins the other non-success
                        // terminations here per L1/R3 audit fix; Chapter
                        // Bridle's `Looping` joins them for the same reason.
                        mission::cancel_mission(&mut record)
                            .map_err(|e| format!("cancel mission: {e}"))?;
                    }
                    TurnOutcome::Escalated { reason, .. } if self.gate_policy.is_headless() => {
                        // Chapter H — a triggered (operator-absent) run can't
                        // park behind a gate no one will answer. Record the
                        // refusal and end the mission, like the non-success arm.
                        eprintln!(
                            "aivyx-pa trigger: escalation refused (headless) on mission {mid}: {reason}",
                        );
                        // H.6 — land the refusal on the audit chain (best-
                        // effort; a failed append must not derail the mission
                        // lifecycle) so the unattended trigger path is as
                        // legible as an operator-resolved gate would be.
                        if let Some(al) = &self.audit_log {
                            let event = AuditEvent::HeadlessRefusal {
                                run_id: session_id.to_string(),
                                surface: HeadlessSurfaceSummary::Trigger {
                                    trigger_kind: TriggerKindSummary::from(source),
                                },
                                reason: reason.clone(),
                            };
                            if let Err(e) = al.append(event) {
                                eprintln!(
                                    "aivyx-pa trigger: failed to audit headless refusal for {mid}: {e}",
                                );
                            }
                        }
                        mission::cancel_mission(&mut record)
                            .map_err(|e| format!("cancel mission: {e}"))?;
                    }
                    TurnOutcome::Escalated { reason, .. } => {
                        // Phase 35: create a gate on the mission so the
                        // operator can approve/reject and resume the turn.
                        // (Interactive override — a watched trigger.)
                        let gate_id = format!(
                            "gate-{}",
                            uuid::Uuid::new_v4().as_hyphenated()
                        );
                        mission::add_gate(
                            &mut record,
                            gate_id.clone(),
                            reason.clone(),
                            None,
                        )
                        .map_err(|e| format!("add gate: {e}"))?;
                        eprintln!(
                            "aivyx-pa trigger: escalation gate {gate_id} created on mission {mid}",
                        );
                        // Mission stays in GatePending (set by add_gate).
                    }
                }

                mission::update_mission(store, &record)
                    .await
                    .map_err(|e| format!("update mission: {e}"))?;
                Ok::<(), String>(())
            }
            .await;

            if let Err(e) = result {
                eprintln!("aivyx-pa trigger: mission lifecycle error for {mid}: {e}");
            }
        }

        // ---- Phase 63 Task 3: auto-notify ------------------------
        // If the trigger declared a notify_target AND a dispatcher
        // is configured, push the turn's outcome to the named
        // target. Failure surfaces as eprintln; one attempt, no
        // retry (Phase 63 sign-off).
        //
        // Phase 67 closes the deferral: every fire (delivered,
        // skipped-empty, or failed) emits an
        // `AuditEvent::AutoNotifyDispatched` entry when an
        // audit log is configured. eprintln remains for live
        // debug visibility.
        //
        // Chapter Herald — an empty caller-supplied list falls back to
        // the live default target (covers Studio/agent-created
        // schedules and any trigger source that never had a chance to
        // bake a default in at config-load time).
        let body = render_notify_body(&outcome);
        let gate_passes = condition_gate_passes(notify_when, &outcome, &body);
        self.notify_body(
            session_id,
            source,
            trigger_id,
            body,
            gate_passes,
            notify_targets,
            notify_when,
        )
        .await;

        elapsed
    }

    /// The auto-notify half of a fire (Phase 63/67/72/73): send `body` to
    /// the trigger's targets (or the live default) when `gate_passes`,
    /// with per-target rate limits, retries and audit.
    #[allow(clippy::too_many_arguments)]
    async fn notify_body(
        &self,
        session_id: SessionId,
        source: TriggerSource,
        trigger_id: &str,
        body: String,
        gate_passes: bool,
        notify_targets: &[String],
        notify_when: aivyx_config::NotifyWhen,
    ) {
        let notify_targets: Vec<String> =
            resolve_notify_targets(notify_targets, self.default_notify_target.as_deref());
        if !notify_targets.is_empty() {
            if let Some(dispatcher) = self.notify_dispatcher.clone() {
                let subject = format!("{source}: {trigger_id}");
                // Phase 72 — the conditional gate (Q3(a)), evaluated by
                // the caller. A gate that returns false skips the
                // dispatch for every target and records
                // SkippedByCondition per-target so forensic searches
                // can grep across targets uniformly.
                if !gate_passes {
                    let condition = notify_when.condition_label().to_string();
                    eprintln!(
                        "aivyx-pa trigger: auto-notify skipped (notify_when = \
                         {condition}) for {source} {trigger_id:?} → targets \
                         {notify_targets:?}",
                    );
                    for target in &notify_targets {
                        self.emit_auto_notify_audit(
                            session_id,
                            source,
                            trigger_id,
                            target,
                            AutoNotifyOutcomeSummary::SkippedByCondition {
                                condition: condition.clone(),
                            },
                        )
                        .await;
                    }
                } else if body.is_empty() {
                    // Q2(a) at Phase 63 — empty response skips
                    // every target. Audit per target.
                    eprintln!(
                        "aivyx-pa trigger: auto-notify skipped (empty response) \
                         for {source} {trigger_id:?} → targets {notify_targets:?}",
                    );
                    for target in &notify_targets {
                        self.emit_auto_notify_audit(
                            session_id,
                            source,
                            trigger_id,
                            target,
                            AutoNotifyOutcomeSummary::SkippedEmptyResponse,
                        )
                        .await;
                    }
                } else {
                    // Phase 72 Q4(a) — concurrent fan-out via
                    // join_all. Each per-target outcome is audited
                    // independently; one target's transport
                    // failure doesn't block the others. Latency-
                    // bounded by the slowest backend.
                    //
                    // Phase 73 — each per-target task additionally:
                    //   1. Checks the rate-limit bucket (Q3(a))
                    //      before any dispatch attempt; exhausted
                    //      bucket → audit SkippedByRateLimit + skip.
                    //   2. Wraps the dispatch in a retry loop
                    //      (Q1(b) + Q2(b)) that retries on
                    //      Transport, Timeout, or Rejected with
                    //      HTTP status ≥ 500. Auth, UnknownTarget,
                    //      and Rejected 4xx never retry.
                    let policies = Arc::clone(&self.target_policies);
                    let rate_limit_registry =
                        Arc::clone(&self.rate_limit_registry);
                    let futures = notify_targets.iter().map(|target| {
                        let dispatcher = Arc::clone(&dispatcher);
                        let body = body.clone();
                        let subject = subject.clone();
                        let target = target.clone();
                        let policy = policies
                            .get(&target)
                            .cloned()
                            .unwrap_or_default();
                        let rl_registry = Arc::clone(&rate_limit_registry);
                        async move {
                            // Rate-limit gate. Exhausted bucket
                            // records SkippedByRateLimit and
                            // returns the per-target outcome
                            // distinct from any backend Err.
                            if let (Some(max), Some(window_secs)) =
                                (policy.rate_limit_max, policy.rate_limit_window_secs)
                            {
                                let now_ms = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis() as u64)
                                    .unwrap_or(0);
                                if rl_registry
                                    .check_and_record(&target, max, window_secs, now_ms)
                                    .await
                                    .is_err()
                                {
                                    return (
                                        target,
                                        DispatchOutcome::SkippedByRateLimit {
                                            max,
                                            window_secs,
                                        },
                                    );
                                }
                            }
                            // Retry-aware dispatch.
                            let result = dispatch_with_retry(
                                &dispatcher,
                                &target,
                                &body,
                                &subject,
                                policy.retry_count,
                                policy.retry_backoff_ms_start,
                            )
                            .await;
                            (target, DispatchOutcome::Backend(result))
                        }
                    });
                    let results = futures_util::future::join_all(futures).await;
                    for (target, outcome) in results {
                        let audit_outcome = match outcome {
                            DispatchOutcome::SkippedByRateLimit {
                                max,
                                window_secs,
                            } => {
                                eprintln!(
                                    "aivyx-pa trigger: auto-notify skipped \
                                     (rate-limit exhausted: {max}/{window_secs}s) \
                                     for {source} {trigger_id:?} → target \
                                     `{target}`",
                                );
                                AutoNotifyOutcomeSummary::SkippedByRateLimit {
                                    limit: max,
                                    window_secs,
                                }
                            }
                            DispatchOutcome::Backend(Ok(())) => {
                                eprintln!(
                                    "aivyx-pa trigger: auto-notify dispatched for \
                                     {source} {trigger_id:?} → target `{target}`",
                                );
                                AutoNotifyOutcomeSummary::Delivered
                            }
                            DispatchOutcome::Backend(Err(e)) => {
                                eprintln!(
                                    "aivyx-pa trigger: auto-notify FAILED for \
                                     {source} {trigger_id:?} → target \
                                     `{target}`: {e}",
                                );
                                outcome_from_notify_error(&e)
                            }
                        };
                        self.emit_auto_notify_audit(
                            session_id,
                            source,
                            trigger_id,
                            &target,
                            audit_outcome,
                        )
                        .await;
                    }
                }
            }
        }
    }

    /// Phase 67 — emit an `AuditEvent::AutoNotifyDispatched`
    /// entry for the fire. When `audit_log` is `None` this is a
    /// no-op (matching the PoC harness path). Append failures
    /// are eprintln-logged and silently swallowed per Q3(a) —
    /// the notification's already happened or didn't; failing
    /// the trigger because the audit chain couldn't record it
    /// would conflate two concerns.
    async fn emit_auto_notify_audit(
        &self,
        session_id: SessionId,
        trigger_source: TriggerSource,
        trigger_id: &str,
        target_name: &str,
        outcome: AutoNotifyOutcomeSummary,
    ) {
        emit_auto_notify_audit(
            self.audit_log.as_deref(),
            session_id,
            trigger_source,
            trigger_id,
            target_name,
            outcome,
        );
    }
}

/// Chapter Herald — free-function core of the `AutoNotifyDispatched`
/// audit emission, extracted so a caller without a full
/// `TriggerDispatch` (the team-mission driver) can still land the
/// SAME audit event schedules do — the Notifications screen's
/// history table has one source, not two.
pub fn emit_auto_notify_audit(
    audit_log: Option<&PersistentAuditLog>,
    session_id: SessionId,
    trigger_source: TriggerSource,
    trigger_id: &str,
    target_name: &str,
    outcome: AutoNotifyOutcomeSummary,
) {
    let Some(log) = audit_log else {
        return;
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let event = AuditEvent::AutoNotifyDispatched {
        session_id,
        trigger_kind: TriggerKindSummary::from(trigger_source),
        trigger_id: trigger_id.to_string(),
        target_name: target_name.to_string(),
        outcome,
        dispatched_at_unix_ms: now_ms,
    };
    // PersistentAuditLog's AuditWriter::append is sync — the
    // on-disk write is fire-and-forget via the persistent log's
    // internal drain task.
    if let Err(e) = log.append(event) {
        eprintln!(
            "aivyx-pa trigger: audit log append failed for AutoNotifyDispatched \
             ({trigger_source} {trigger_id:?} → {target_name}): {e}"
        );
    }
}

/// Phase 73 — internal per-target outcome shape distinguishing
/// "the backend ran (and succeeded or failed)" from "the
/// rate-limit gate refused the call." Folded into
/// `AutoNotifyOutcomeSummary` at audit-emission time.
enum DispatchOutcome {
    Backend(Result<(), NotifyError>),
    SkippedByRateLimit { max: u32, window_secs: u64 },
}

/// Phase 73 — retry-aware dispatch wrapper. Calls the backend
/// once, then retries on transient failures up to
/// `retry_count` additional times with exponential backoff
/// (`backoff_ms_start * 2^attempt`). Auth, UnknownTarget, and
/// Rejected with HTTP status < 500 are NOT retried per Q2(b).
///
/// Returns the final `Result` after the last attempt — every
/// retry that bounces is silently swallowed; only the final
/// outcome is exposed to the caller / audit chain. eprintln
/// logs each retry for live debug visibility.
async fn dispatch_with_retry(
    dispatcher: &NotifyDispatcher,
    target: &str,
    body: &str,
    subject: &str,
    retry_count: u32,
    backoff_ms_start: u64,
) -> Result<(), NotifyError> {
    let total_attempts = retry_count.saturating_add(1);
    for attempt in 0..total_attempts {
        let result = dispatcher.dispatch(target, body, Some(subject)).await;
        match result {
            Ok(()) => return Ok(()),
            Err(e) if attempt + 1 < total_attempts && is_transient_failure(&e) => {
                let backoff_ms = backoff_ms_start.saturating_mul(1u64 << attempt);
                eprintln!(
                    "aivyx-pa trigger: auto-notify attempt {} of {} for target \
                     `{target}` failed ({e}); retrying in {backoff_ms}ms",
                    attempt + 1,
                    total_attempts,
                );
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms))
                    .await;
            }
            Err(e) => return Err(e),
        }
    }
    // Unreachable: the loop body always returns Ok or Err on the
    // last attempt. Defensive fallback for the type checker.
    Err(NotifyError::Transport(
        "dispatch_with_retry exhausted attempts without producing a result".into(),
    ))
}

/// Phase 73 — Q2(b): does this `NotifyError` warrant a retry?
/// Retries on Transport, Timeout, and Rejected with HTTP status
/// ≥ 500. Auth, UnknownTarget, and Rejected 4xx return false.
pub fn is_transient_failure(e: &NotifyError) -> bool {
    match e {
        NotifyError::Transport(_) | NotifyError::Timeout => true,
        NotifyError::Rejected(status) => *status >= 500,
        NotifyError::Auth(_) | NotifyError::UnknownTarget(_) => false,
    }
}

/// Phase 72 — evaluate the conditional dispatch gate against a
/// turn outcome. Public for testing.
///
/// - `Always` → always passes.
/// - `OnFailed` → passes for every run that ended without completing,
///   unless it was cancelled.
/// - `OnCompletedNonEmpty` → passes only when the turn
///   completed AND the rendered body is non-whitespace.
pub fn condition_gate_passes(
    notify_when: aivyx_config::NotifyWhen,
    outcome: &TurnOutcome,
    rendered_body: &str,
) -> bool {
    use aivyx_config::NotifyWhen;
    match notify_when {
        NotifyWhen::Always => true,
        NotifyWhen::OnFailed => {
            !matches!(outcome, TurnOutcome::Completed { .. } | TurnOutcome::Cancelled { .. })
        }
        NotifyWhen::OnCompletedNonEmpty => {
            matches!(outcome, TurnOutcome::Completed { .. })
                && !rendered_body.trim().is_empty()
        }
        // Chapter Ledger — grounding gate: completed + non-empty + did real
        // work (≥1 tool call). A generative aggregation routine that produced
        // prose with no tool calls invented it; suppress the broadcast.
        NotifyWhen::OnCompletedGrounded => {
            !rendered_body.trim().is_empty()
                && matches!(
                    outcome,
                    TurnOutcome::Completed { tool_calls_made, .. }
                        if *tool_calls_made >= 1
                )
        }
    }
}

/// Render the body of an auto-notify message from a `TurnOutcome`.
/// Public for testing.
///
/// - `Completed` → the agent's `final_message` text.
/// - `Escalated` → "Turn escalated: <reason>" so the operator
///   sees the agent needed approval.
/// - `Failed` → "Turn failed: <error>" per Q3(a) at sign-off.
/// - `TimedOut` → "Turn timed out after <duration>".
/// - `Cancelled` → "Turn cancelled".
///
/// Empty string → caller should skip the dispatch (Q2(a)).
/// Chapter Herald — resolve the effective notify-target list: the
/// caller's explicit list if non-empty, else the live default (if
/// any). Pure + independently testable; both `TriggerDispatch::fire`
/// and the scheduler's deterministic-digest path share it so a
/// schedule/mission with no explicit `notify_targets` still notifies
/// something instead of staying silent — covers Studio-created and
/// agent-created schedules, which never go through the config-load-
/// time default-baking step `[[schedule]]` TOML entries get.
pub fn resolve_notify_targets(explicit: &[String], default: Option<&str>) -> Vec<String> {
    if !explicit.is_empty() {
        return explicit.to_vec();
    }
    default.map(|d| vec![d.to_string()]).unwrap_or_default()
}

pub fn render_notify_body(outcome: &TurnOutcome) -> String {
    match outcome {
        TurnOutcome::Completed { final_message, .. } => final_message.clone(),
        TurnOutcome::Escalated { reason, .. } => {
            format!("Turn escalated: {reason}")
        }
        TurnOutcome::Failed(e) => format!("Turn failed: {e}"),
        TurnOutcome::TimedOut { elapsed, .. } => {
            format!("Turn timed out after {elapsed:.1?}")
        }
        TurnOutcome::Cancelled { .. } => "Turn cancelled".to_string(),
        TurnOutcome::MaxStepsExceeded { max_steps, .. } => {
            format!("Turn aborted: planner exceeded {max_steps} steps")
        }
        TurnOutcome::Looping {
            final_message,
            repeat_limit,
            ..
        } => {
            // Surface the synthesized message; note the cause.
            if final_message.is_empty() {
                format!("Turn stopped after {repeat_limit} repeated identical tool calls")
            } else {
                final_message.clone()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_core::{AivyxError, ToolId};
    use std::time::Duration;

    // ---- Task 2 — webhook-triggered turns run at Untrusted --------
    //
    // `fire()` always requested `FrontendType::Local` regardless of
    // `source`, and `LocalChannel::trust_tier()` is hardcoded `Trusted`
    // — so a webhook-fired turn ran at the highest capability ceiling.
    // These tests prove the fix is scoped to `TriggerSource::Webhook`
    // only: webhook now observes `Untrusted`, while another
    // operator-configured source (`Cron`) is unaffected and still
    // observes `Trusted`.

    mod playbook_schedule_tests {
        use super::*;
        use crate::playbooks::ipc::tests::{
            PROBE, RunRecorder, audit_log, factory, library, report, runs,
        };
        use aivyx_config::NotifyWhen;
        use std::collections::BTreeMap;

        fn dispatch(
            agent: Arc<RunRecorder>,
            lib: crate::playbooks::PlaybookLibrary,
            log: PersistentAuditLog,
        ) -> TriggerDispatch {
            TriggerDispatch::new(agent, factory())
                .with_playbooks(Arc::new(lib))
                .with_audit_log(Arc::new(log))
        }

        fn host() -> BTreeMap<String, String> {
            [("host".to_string(), "nas01".to_string())].into_iter().collect()
        }

        #[tokio::test]
        async fn a_schedule_naming_an_attended_playbook_is_refused_and_audited() {
            let (_t, lib) = library(&[("probe", PROBE)]);
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Ok(report("succeeded")));
            let d = dispatch(agent.clone(), lib, log);
            let err = d
                .fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap_err();
            assert!(err.contains("unattended = true"), "{err}");
            assert!(agent.calls.lock().unwrap().is_empty(), "nothing ran");
            let audited = runs(d.audit_log.as_deref().unwrap());
            assert_eq!(audited.len(), 1, "{audited:?}");
            assert_eq!(audited[0].0, "probe");
            assert_eq!(audited[0].2, "refused: not unattended");
            assert_eq!(audited[0].3, "schedule");
        }

        #[tokio::test]
        async fn a_schedule_runs_an_unattended_playbook_through_the_agent() {
            let unattended = PROBE.replace(
                "description = \"Probe the NAS\"",
                "description = \"Probe the NAS\"\nunattended = true",
            );
            let (_t, lib) = library(&[("probe", &unattended)]);
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Ok(report("failed at step 1")));
            let d = dispatch(agent.clone(), lib, log);
            let r = d
                .fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap();
            assert_eq!(r.outcome, "failed at step 1");
            assert_eq!(
                agent.calls.lock().unwrap().clone(),
                vec![("probe".to_string(), host())]
            );
            assert_eq!(
                runs(d.audit_log.as_deref().unwrap()),
                vec![(
                    "probe".to_string(),
                    "run-1".to_string(),
                    "failed at step 1".to_string(),
                    "schedule".to_string()
                )]
            );
        }

        #[tokio::test]
        async fn a_schedule_without_a_library_or_file_runs_nothing() {
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Ok(report("succeeded")));
            let d = TriggerDispatch::new(agent.clone(), factory()).with_audit_log(Arc::new(log));
            assert!(
                d.fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                    .await
                    .is_err()
            );
            let (_t, lib) = library(&[]);
            let (log, _d2) = audit_log().await;
            let d = dispatch(agent.clone(), lib, log);
            assert!(
                d.fire_playbook("cfg-probe", "absent", &host(), &[], NotifyWhen::Always)
                    .await
                    .is_err()
            );
            assert!(agent.calls.lock().unwrap().is_empty());
        }

        fn unattended_probe() -> String {
            PROBE.replace(
                "description = \"Probe the NAS\"",
                "description = \"Probe the NAS\"\nunattended = true",
            )
        }

        /// The file said `unattended = true` when the trigger looked and was
        /// flipped before the agent planned: the agent's refusal (on the copy
        /// it plans from) is audited as `refused: not unattended`.
        #[tokio::test]
        async fn a_playbook_flipped_to_attended_after_the_check_is_refused_by_the_agent() {
            let (_t, lib) = library(&[("probe", &unattended_probe())]);
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Err(format!(
                "playbook probe {}",
                aivyx_core::PLAYBOOK_NOT_UNATTENDED
            )));
            let d = dispatch(agent.clone(), lib, log);
            let err = d
                .fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap_err();
            assert!(err.contains("unattended = true"), "{err}");
            let asked = agent.runs.lock().unwrap();
            assert_eq!(asked[0].0, aivyx_core::PlaybookRunBy::Schedule);
            let audited = runs(d.audit_log.as_deref().unwrap());
            assert_eq!(audited.len(), 1, "{audited:?}");
            assert_eq!(audited[0].2, "refused: not unattended");
            assert_eq!(audited[0].3, "schedule");
        }

        /// The agent's reason can quote a line of the file; a notify target
        /// and the scheduler's log get a fixed notice instead.
        #[tokio::test]
        async fn a_run_that_cannot_start_never_sends_the_agents_reason() {
            let (_t, lib) = library(&[("probe", &unattended_probe())]);
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Err(
                "playbook probe can't run: line 3: password = \"hunter2\"".into(),
            ));
            let d = dispatch(agent.clone(), lib, log);
            let err = d
                .fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap_err();
            assert!(!err.contains("hunter2"), "{err}");
            assert_eq!(err, crate::playbooks::not_started_notice("probe"));
            let audited = runs(d.audit_log.as_deref().unwrap());
            assert_eq!(audited[0].2, "refused: couldn't start");
            // A playbook that won't load says the same fixed thing.
            let (_t2, lib) = library(&[("probe", "password = \"hunter2\" [")]);
            let (log, _d2) = audit_log().await;
            let d = dispatch(agent, lib, log);
            let err = d
                .fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap_err();
            assert!(!err.contains("hunter2"), "{err}");
        }

        #[tokio::test]
        async fn a_schedule_run_stops_when_the_daemon_shuts_down() {
            let (_t, lib) = library(&[("probe", &unattended_probe())]);
            let (log, _d) = audit_log().await;
            let agent = RunRecorder::new(Ok(report("succeeded")));
            let shutdown = aivyx_core::CancellationToken::new();
            let d = dispatch(agent.clone(), lib, log).with_shutdown(shutdown.clone());
            d.fire_playbook("cfg-probe", "probe", &host(), &[], NotifyWhen::Always)
                .await
                .unwrap();
            let asked = agent.runs.lock().unwrap();
            assert!(!asked[0].1.is_cancelled());
            shutdown.cancel();
            assert!(asked[0].1.is_cancelled(), "the run's token follows shutdown");
        }
    }

    mod parking_tests {
        use super::*;
        use aivyx_capability::{CapabilitySet, TrustTier};
        use aivyx_core::{
            AgentId, Approval, ApprovalRequest, AreaFlags, CancellationToken as CoreCancellationToken,
            ChannelContext, ChannelError, ChannelPlatform, StreamEvent,
        };
        use aivyx_storage::{KeyDomain, RedbStorage, Storage, StorageConfig};
        use std::sync::Mutex as StdMutex;

        /// Asks for approval of an `fs.delete` and records the answer.
        struct AskingAgent {
            id: AgentId,
            caps: CapabilitySet,
            answer: Arc<StdMutex<Option<Approval>>>,
        }

        #[async_trait::async_trait]
        impl Agent for AskingAgent {
            fn id(&self) -> AgentId {
                self.id
            }
            fn capabilities(&self) -> &CapabilitySet {
                &self.caps
            }
            async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
                let answer = channel
                    .request_approval(&ApprovalRequest {
                        tool: "fs.delete".into(),
                        summary: "fs.delete old.txt".into(),
                        input: serde_json::json!({"path": "old.txt"}),
                        reason: "deleting can't be undone".into(),
                        scope_base: "fs.delete".into(),
                        trust_tier: channel.trust_tier(),
                        no_park: false,
                    })
                    .await;
                *self.answer.lock().unwrap() = Some(answer);
                TurnOutcome::Completed {
                    final_message: "ok".to_string(),
                    tool_calls_made: 0,
                    duration: Duration::from_millis(0),
                }
            }
        }

        struct LocalCantAsk;

        #[async_trait::async_trait]
        impl ChannelContext for LocalCantAsk {
            fn channel_name(&self) -> &str {
                "test-local"
            }
            fn platform(&self) -> ChannelPlatform {
                ChannelPlatform::Local
            }
            fn trust_tier(&self) -> TrustTier {
                TrustTier::Trusted
            }
            fn session_id(&self) -> SessionId {
                SessionId::new()
            }
            async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
                Ok(())
            }
            async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
                Ok(())
            }
            fn cancellation_token(&self) -> CoreCancellationToken {
                CoreCancellationToken::new()
            }
        }

        async fn answer_for(parker: Option<Arc<crate::parked_steps::StepParker>>, policy: GatePolicy) -> Approval {
            let answer = Arc::new(StdMutex::new(None));
            let channel_factory: ChannelFactory = Arc::new(|_ft: FrontendType| {
                Arc::new(LocalCantAsk) as Arc<dyn ChannelContext + Send + Sync>
            });
            let mut dispatch = TriggerDispatch::new(
                Arc::new(AskingAgent { id: AgentId::new(), caps: CapabilitySet::empty(), answer: Arc::clone(&answer) }),
                channel_factory,
            )
            .with_gate_policy(policy);
            if let Some(p) = parker {
                dispatch = dispatch.with_step_parker(p);
            }
            dispatch
                .fire(TriggerSource::Cron, "cfg-tidy", "tidy up", false, &[], aivyx_config::NotifyWhen::Always)
                .await;
            answer.lock().unwrap().clone().expect("the agent asked")
        }

        #[tokio::test]
        async fn a_headless_fire_parks_a_supervised_call() {
            let dir = std::env::temp_dir().join(format!("aivyx-trigger-park-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let storage: Arc<dyn Storage> = RedbStorage::open(
                StorageConfig::new(dir.join("s.redb")),
                aivyx_crypto::MasterKey::from_raw([5u8; 32]),
            )
            .await
            .unwrap();
            let mut fs = AreaFlags::everywhere(false);
            fs.areas.insert("fs".into(), true);
            let parker = Arc::new(crate::parked_steps::StepParker::new(storage.domain(KeyDomain::ParkedSteps), fs, 7));

            let parked = answer_for(Some(Arc::clone(&parker)), GatePolicy::RejectAndAbort).await;
            assert!(matches!(parked, Approval::Parked { .. }), "{parked:?}");
            let steps = parker.list().await.unwrap();
            assert_eq!(steps.len(), 1);
            assert_eq!(steps[0].origin, "routine tidy");

            // An attended (interactive) fire isn't parked.
            let attended = answer_for(Some(Arc::clone(&parker)), GatePolicy::Interactive).await;
            assert_eq!(attended, Approval::Unavailable);
            // No parker: refused as before.
            assert_eq!(answer_for(None, GatePolicy::RejectAndAbort).await, Approval::Unavailable);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn origin_labels_name_the_run() {
            assert_eq!(origin_label(TriggerSource::Cron, "cfg-digest"), "routine digest");
            assert_eq!(origin_label(TriggerSource::Webhook, "deploy"), "webhook deploy");
            assert_eq!(origin_label(TriggerSource::FileWatch, "inbox"), "file watch inbox");
            assert_eq!(origin_label(TriggerSource::Loop, "x"), "autonomous loop");
        }
    }

    mod tier_override_tests {
        use super::*;
        use aivyx_capability::{CapabilitySet, TrustTier};
        use aivyx_core::{
            AgentId, CancellationToken as CoreCancellationToken, ChannelContext, ChannelError,
            ChannelPlatform, StreamEvent,
        };
        use std::sync::Mutex as StdMutex;

        /// Fake `Agent` that records the trust tier of whatever channel
        /// `fire()` actually constructed and passed to `turn()` — the
        /// only reliable way to observe what tier a triggered turn ran
        /// at, since `TriggerDispatch::fire` doesn't return the channel
        /// itself.
        struct TierCapturingAgent {
            id: AgentId,
            caps: CapabilitySet,
            captured_tier: Arc<StdMutex<Option<TrustTier>>>,
        }

        #[async_trait::async_trait]
        impl Agent for TierCapturingAgent {
            fn id(&self) -> AgentId {
                self.id
            }

            fn capabilities(&self) -> &CapabilitySet {
                &self.caps
            }

            async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
                *self.captured_tier.lock().unwrap() = Some(channel.trust_tier());
                TurnOutcome::Completed {
                    final_message: "ok".to_string(),
                    tool_calls_made: 0,
                    duration: Duration::from_millis(0),
                }
            }
        }

        /// Minimal `ChannelContext` used as the `channel_factory`'s
        /// `FrontendType::Local` return value. Always reports `Trusted`
        /// — mirrors `LocalChannel::trust_tier()`'s real hardcoded
        /// value, so a passing `cron_trigger_still_runs_at_trusted_tier`
        /// proves the untouched path rather than an artifact of the fake.
        struct AlwaysTrustedChannel;

        #[async_trait::async_trait]
        impl ChannelContext for AlwaysTrustedChannel {
            fn channel_name(&self) -> &str {
                "test-local"
            }
            fn platform(&self) -> ChannelPlatform {
                ChannelPlatform::Local
            }
            fn trust_tier(&self) -> TrustTier {
                TrustTier::Trusted
            }
            fn session_id(&self) -> SessionId {
                SessionId::new()
            }
            async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
                Ok(())
            }
            async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
                Ok(())
            }
            fn cancellation_token(&self) -> CoreCancellationToken {
                CoreCancellationToken::new()
            }
        }

        fn tier_test_dispatch(captured_tier: Arc<StdMutex<Option<TrustTier>>>) -> TriggerDispatch {
            let channel_factory: ChannelFactory = Arc::new(|_ft: FrontendType| {
                Arc::new(AlwaysTrustedChannel) as Arc<dyn ChannelContext + Send + Sync>
            });
            TriggerDispatch::new(
                Arc::new(TierCapturingAgent {
                    id: AgentId::new(),
                    caps: CapabilitySet::empty(),
                    captured_tier,
                }),
                channel_factory,
            )
        }

        #[test]
        fn a_shared_turn_lock_is_the_one_fires_take() {
            let lock = Arc::new(Mutex::new(()));
            let dispatch = tier_test_dispatch(Arc::new(StdMutex::new(None)))
                .with_turn_lock(Arc::clone(&lock));
            assert!(Arc::ptr_eq(&dispatch.turn_lock(), &lock));
        }

        #[tokio::test]
        async fn a_trigger_runs_as_the_role_it_names() {
            // What ran: the daemon's agent, or the one built for the role.
            async fn ran(id: &str, role: &str, may_switch: bool) -> (bool, bool) {
                let (own, other) = (Arc::default(), Arc::<StdMutex<Option<TrustTier>>>::default());
                let mut dispatch = tier_test_dispatch(Arc::clone(&own));
                let scope = aivyx_capability::Scope::parse("role.switch:ops").unwrap();
                dispatch.agent = Arc::new(TierCapturingAgent {
                    id: AgentId::new(),
                    caps: CapabilitySet::from_scopes(may_switch.then_some(scope)),
                    captured_tier: Arc::clone(&own),
                });
                let captured = Arc::clone(&other);
                let roles = ["main", "ops", "default"].map(String::from);
                let build: Arc<RoleAgentBuilder> = Arc::new(move |_| {
                    Ok(Arc::new(TierCapturingAgent {
                        id: AgentId::new(),
                        caps: CapabilitySet::empty(),
                        captured_tier: Arc::clone(&captured),
                    }) as Arc<dyn Agent>)
                });
                let when = aivyx_config::NotifyWhen::Always;
                dispatch
                    .with_role_agents(RoleAgents::new("main".into(), roles, build))
                    .fire_as(role, TriggerSource::Cron, id, "do it", false, &[], when)
                    .await;
                let ran = |by: &StdMutex<Option<TrustTier>>| by.lock().unwrap().is_some();
                (ran(&own), ran(&other))
            }
            let (own, role, neither) = ((true, false), (false, true), (false, false));
            assert_eq!(ran("cfg-a", "ops", false).await, role);
            assert_eq!(ran("cfg-a", "default", false).await, role);
            assert_eq!(ran("cfg-a", "main", false).await, own);
            assert_eq!(ran("cfg-a", "gone", false).await, neither);
            // Not from the config, so perhaps the agent's own.
            assert_eq!(ran("wh-a", "ops", false).await, neither);
            assert_eq!(ran("wh-a", "ops", true).await, role);
            assert_eq!(ran("wh-a", "default", false).await, own);
            assert_eq!(ran("wh-a", "made-up", false).await, own);
        }

        #[tokio::test]
        async fn webhook_trigger_runs_at_untrusted_tier() {
            let captured_tier = Arc::new(StdMutex::new(None));
            let dispatch = tier_test_dispatch(Arc::clone(&captured_tier));

            dispatch
                .fire(
                    TriggerSource::Webhook,
                    "wh1",
                    "do it",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                )
                .await;

            assert_eq!(
                *captured_tier.lock().unwrap(),
                Some(TrustTier::Untrusted),
                "a webhook-fired turn must run at Untrusted, per THREAT_MODEL.md"
            );
        }

        #[tokio::test]
        async fn cron_trigger_still_runs_at_trusted_tier() {
            let captured_tier = Arc::new(StdMutex::new(None));
            let dispatch = tier_test_dispatch(Arc::clone(&captured_tier));

            dispatch
                .fire(
                    TriggerSource::Cron,
                    "cron1",
                    "do it",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                )
                .await;

            assert_eq!(
                *captured_tier.lock().unwrap(),
                Some(TrustTier::Trusted),
                "non-webhook trigger sources must be unaffected by the webhook downgrade"
            );
        }
    }

    // ---- Model routing Part 3b (A16) — `fire_armed` --------------------
    //
    // The loop arms its next iteration for `on_failure` escalation. The
    // conversation key the agent brackets is the CHANNEL's session, so the
    // arm must name `channel.session_id()` and land before `agent.turn`.

    mod arming_tests {
        use super::*;
        use aivyx_capability::{CapabilitySet, TrustTier};
        use aivyx_core::{
            AgentId, CancellationToken as CoreCancellationToken, ChannelContext, ChannelError,
            ChannelPlatform, EscalationArming, StreamEvent,
        };
        use std::sync::Mutex as StdMutex;

        type Log = Arc<StdMutex<Vec<String>>>;

        /// Records `turn:<channel session>` when a turn runs.
        struct RecordingAgent {
            id: AgentId,
            caps: CapabilitySet,
            log: Log,
        }

        #[async_trait::async_trait]
        impl Agent for RecordingAgent {
            fn id(&self) -> AgentId {
                self.id
            }
            fn capabilities(&self) -> &CapabilitySet {
                &self.caps
            }
            async fn turn(&self, _message: Message, channel: &dyn ChannelContext) -> TurnOutcome {
                self.log.lock().unwrap().push(format!("turn:{}", channel.session_id()));
                TurnOutcome::Completed {
                    final_message: "ok".to_string(),
                    tool_calls_made: 0,
                    duration: Duration::from_millis(0),
                }
            }
        }

        /// Records `arm:<session>:<signal>`; brackets are no-ops here.
        struct RecordingArming {
            log: Log,
        }

        #[async_trait::async_trait]
        impl EscalationArming for RecordingArming {
            async fn arm(
                &self,
                session: &str,
                signal: &str,
                _can_allow_here: bool,
            ) -> (bool, Option<String>) {
                self.log.lock().unwrap().push(format!("arm:{session}:{signal}"));
                (true, None)
            }
            fn begin_armed_turn(&self, _session: &str) {}
            fn end_armed_turn(&self, _session: &str) {}
        }

        /// A channel with a stable session id, like `LocalChannel`.
        struct FixedSessionChannel(SessionId);

        #[async_trait::async_trait]
        impl ChannelContext for FixedSessionChannel {
            fn channel_name(&self) -> &str {
                "test-local"
            }
            fn platform(&self) -> ChannelPlatform {
                ChannelPlatform::Local
            }
            fn trust_tier(&self) -> TrustTier {
                TrustTier::Trusted
            }
            fn session_id(&self) -> SessionId {
                self.0
            }
            async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
                Ok(())
            }
            async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
                Ok(())
            }
            fn cancellation_token(&self) -> CoreCancellationToken {
                CoreCancellationToken::new()
            }
        }

        fn armed_dispatch(log: Log, session: SessionId) -> TriggerDispatch {
            let channel_factory: ChannelFactory = Arc::new(move |_ft: FrontendType| {
                Arc::new(FixedSessionChannel(session)) as Arc<dyn ChannelContext + Send + Sync>
            });
            TriggerDispatch::new(
                Arc::new(RecordingAgent {
                    id: AgentId::new(),
                    caps: CapabilitySet::empty(),
                    log: Arc::clone(&log),
                }),
                channel_factory,
            )
            .with_escalation_arming(Arc::new(RecordingArming { log }))
        }

        #[tokio::test]
        async fn fire_armed_arms_the_channel_session_before_the_turn() {
            let log: Log = Arc::new(StdMutex::new(Vec::new()));
            let session = SessionId::new();
            let dispatch = armed_dispatch(Arc::clone(&log), session);

            dispatch
                .fire_armed(
                    TriggerSource::Loop,
                    "loop-iter-2",
                    "work",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                    Some("loop_verdict_fail"),
                )
                .await;

            assert_eq!(
                *log.lock().unwrap(),
                vec![
                    format!("arm:{session}:loop_verdict_fail"),
                    format!("turn:{session}"),
                ],
                "the arm must name the channel's session and precede the turn"
            );
        }

        #[tokio::test]
        async fn fire_armed_without_a_signal_never_arms() {
            let log: Log = Arc::new(StdMutex::new(Vec::new()));
            let session = SessionId::new();
            let dispatch = armed_dispatch(Arc::clone(&log), session);

            dispatch
                .fire_armed(
                    TriggerSource::Loop,
                    "loop-iter-1",
                    "work",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                    None,
                )
                .await;
            // `fire` is `fire_armed(.., None)`.
            dispatch
                .fire(
                    TriggerSource::Cron,
                    "cron1",
                    "work",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                )
                .await;

            assert_eq!(
                *log.lock().unwrap(),
                vec![format!("turn:{session}"), format!("turn:{session}")],
                "no signal ⇒ no arm"
            );
        }

        #[tokio::test]
        async fn fire_armed_without_an_arming_attached_just_runs_the_turn() {
            let log: Log = Arc::new(StdMutex::new(Vec::new()));
            let session = SessionId::new();
            let channel_factory: ChannelFactory = Arc::new(move |_ft: FrontendType| {
                Arc::new(FixedSessionChannel(session)) as Arc<dyn ChannelContext + Send + Sync>
            });
            let dispatch = TriggerDispatch::new(
                Arc::new(RecordingAgent {
                    id: AgentId::new(),
                    caps: CapabilitySet::empty(),
                    log: Arc::clone(&log),
                }),
                channel_factory,
            );

            dispatch
                .fire_armed(
                    TriggerSource::Loop,
                    "loop-iter-2",
                    "work",
                    false,
                    &[],
                    aivyx_config::NotifyWhen::Always,
                    Some("loop_stall_rescue"),
                )
                .await;

            assert_eq!(*log.lock().unwrap(), vec![format!("turn:{session}")]);
        }
    }

    #[test]
    fn resolve_notify_targets_prefers_explicit_list() {
        let explicit = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            resolve_notify_targets(&explicit, Some("studio")),
            explicit,
            "an explicit list is never overridden by the default"
        );
    }

    #[test]
    fn resolve_notify_targets_falls_back_to_default_when_empty() {
        assert_eq!(
            resolve_notify_targets(&[], Some("studio")),
            vec!["studio".to_string()]
        );
    }

    #[test]
    fn resolve_notify_targets_empty_with_no_default_stays_silent() {
        assert!(resolve_notify_targets(&[], None).is_empty());
    }

    #[test]
    fn render_completed_returns_final_message_verbatim() {
        let outcome = TurnOutcome::Completed {
            final_message: "Daily summary: 3 commits, 2 PRs reviewed.".into(),
            tool_calls_made: 0,
            duration: Duration::from_secs(2),
        };
        assert_eq!(
            render_notify_body(&outcome),
            "Daily summary: 3 commits, 2 PRs reviewed."
        );
    }

    #[test]
    fn render_completed_empty_message_returns_empty_string() {
        // Caller (TriggerDispatch::fire) checks for empty body
        // and skips the dispatch per Q2(a).
        let outcome = TurnOutcome::Completed {
            final_message: String::new(),
            tool_calls_made: 0,
            duration: Duration::from_secs(1),
        };
        assert!(render_notify_body(&outcome).is_empty());
    }

    #[test]
    fn grounding_gate_suppresses_a_no_tool_aggregation_turn() {
        use aivyx_config::NotifyWhen::OnCompletedGrounded as Grounded;
        let nonempty = |tools: usize| TurnOutcome::Completed {
            final_message: "Trend: retirees diversifying income.".into(),
            tool_calls_made: tools,
            duration: Duration::from_secs(2),
        };
        let body = "Trend: retirees diversifying income.";
        // 0 tool calls → fabricated (no real search) → gate fails (suppress).
        assert!(!condition_gate_passes(Grounded, &nonempty(0), body));
        // ≥1 tool call → grounded → gate passes (deliver).
        assert!(condition_gate_passes(Grounded, &nonempty(1), body));
        assert!(condition_gate_passes(Grounded, &nonempty(3), body));
        // Empty body never passes, even with tools.
        assert!(!condition_gate_passes(Grounded, &nonempty(2), "  "));
        // A failed turn never passes the grounded gate.
        assert!(!condition_gate_passes(
            Grounded,
            &TurnOutcome::Failed(AivyxError::Channel("x".into())),
            "irrelevant",
        ));
    }

    #[test]
    fn render_failed_returns_turn_failed_prefix() {
        let outcome = TurnOutcome::Failed(AivyxError::Channel(
            "provider unreachable".into(),
        ));
        let body = render_notify_body(&outcome);
        assert!(body.starts_with("Turn failed:"), "body: {body}");
        assert!(body.contains("provider unreachable"), "body: {body}");
    }

    #[test]
    fn render_escalated_returns_escalation_summary() {
        let outcome = TurnOutcome::Escalated {
            reason: "destructive shell command refused".into(),
            pending_tool: ToolId::new(),
            scope: None,
            tool_calls_made: 1,
        };
        let body = render_notify_body(&outcome);
        assert!(body.starts_with("Turn escalated:"), "body: {body}");
        assert!(body.contains("destructive"), "body: {body}");
    }

    #[test]
    fn render_timed_out_includes_elapsed() {
        let outcome = TurnOutcome::TimedOut {
            tool_calls_made: 5,
            elapsed: Duration::from_secs(120),
        };
        let body = render_notify_body(&outcome);
        assert!(body.starts_with("Turn timed out"), "body: {body}");
    }

    #[test]
    fn render_cancelled_returns_cancelled_marker() {
        let outcome = TurnOutcome::Cancelled { tool_calls_made: 2 };
        assert_eq!(render_notify_body(&outcome), "Turn cancelled");
    }

    #[test]
    fn trigger_source_display() {
        assert_eq!(TriggerSource::Cron.to_string(), "cron");
        assert_eq!(TriggerSource::Webhook.to_string(), "webhook");
        assert_eq!(TriggerSource::FileWatch.to_string(), "file-watch");
    }

    #[test]
    fn trigger_source_eq() {
        assert_eq!(TriggerSource::Cron, TriggerSource::Cron);
        assert_ne!(TriggerSource::Cron, TriggerSource::Webhook);
        assert_ne!(TriggerSource::Webhook, TriggerSource::FileWatch);
    }

    // ---- Phase 67 — TriggerSource → TriggerKindSummary conversion ----

    #[test]
    fn trigger_source_converts_to_audit_kind() {
        assert_eq!(
            TriggerKindSummary::from(TriggerSource::Cron),
            TriggerKindSummary::Cron,
        );
        assert_eq!(
            TriggerKindSummary::from(TriggerSource::Webhook),
            TriggerKindSummary::Webhook,
        );
        assert_eq!(
            TriggerKindSummary::from(TriggerSource::FileWatch),
            TriggerKindSummary::FileWatch,
        );
    }

    // ---- Phase 67 — NotifyError → AutoNotifyOutcomeSummary mapping ----

    #[test]
    fn notify_error_transport_maps_to_failed_transport() {
        let err = NotifyError::Transport("dns failure".into());
        match outcome_from_notify_error(&err) {
            AutoNotifyOutcomeSummary::Failed {
                error_kind,
                error_message,
            } => {
                assert_eq!(error_kind, "transport");
                assert_eq!(error_message, "dns failure");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn notify_error_auth_maps_to_failed_auth() {
        let err = NotifyError::Auth("HTTP 401".into());
        match outcome_from_notify_error(&err) {
            AutoNotifyOutcomeSummary::Failed {
                error_kind,
                error_message,
            } => {
                assert_eq!(error_kind, "auth");
                assert_eq!(error_message, "HTTP 401");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn notify_error_rejected_maps_to_failed_with_status_in_message() {
        let err = NotifyError::Rejected(429);
        match outcome_from_notify_error(&err) {
            AutoNotifyOutcomeSummary::Failed {
                error_kind,
                error_message,
            } => {
                assert_eq!(error_kind, "rejected");
                assert!(error_message.contains("429"), "msg: {error_message}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn notify_error_timeout_maps_to_failed_timeout() {
        let err = NotifyError::Timeout;
        match outcome_from_notify_error(&err) {
            AutoNotifyOutcomeSummary::Failed {
                error_kind,
                error_message,
            } => {
                assert_eq!(error_kind, "timeout");
                assert!(error_message.contains("timed out"), "msg: {error_message}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn notify_error_unknown_target_maps_to_failed_unknown_target() {
        let err = NotifyError::UnknownTarget("phone".into());
        match outcome_from_notify_error(&err) {
            AutoNotifyOutcomeSummary::Failed {
                error_kind,
                error_message,
            } => {
                assert_eq!(error_kind, "unknown_target");
                assert!(error_message.contains("phone"), "msg: {error_message}");
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    // ---- Phase 72 — conditional dispatch gate ----------------

    use aivyx_config::NotifyWhen;

    fn completed_with_body(body: &str) -> TurnOutcome {
        TurnOutcome::Completed {
            final_message: body.to_string(),
            tool_calls_made: 0,
            duration: Duration::from_secs(1),
        }
    }

    fn failed_outcome() -> TurnOutcome {
        TurnOutcome::Failed(AivyxError::Tool {
            tool: ToolId::new(),
            detail: "boom".into(),
        })
    }

    #[test]
    fn condition_always_always_passes() {
        let body = "anything";
        assert!(condition_gate_passes(
            NotifyWhen::Always,
            &completed_with_body(body),
            body,
        ));
        assert!(condition_gate_passes(
            NotifyWhen::Always,
            &failed_outcome(),
            "Turn failed: boom",
        ));
    }

    #[test]
    fn condition_on_failed_passes_for_every_run_that_did_not_finish() {
        assert!(condition_gate_passes(
            NotifyWhen::OnFailed,
            &TurnOutcome::MaxStepsExceeded {
                max_steps: 32,
                tool_calls_made: 32,
                duration: Duration::from_secs(1),
            },
            "Turn aborted",
        ));
        assert!(!condition_gate_passes(
            NotifyWhen::OnFailed,
            &TurnOutcome::Cancelled { tool_calls_made: 0 },
            "Turn cancelled",
        ));
        assert!(condition_gate_passes(
            NotifyWhen::OnFailed,
            &failed_outcome(),
            "Turn failed: boom",
        ));
        assert!(condition_gate_passes(
            NotifyWhen::OnFailed,
            &TurnOutcome::TimedOut {
                elapsed: Duration::from_secs(30),
                tool_calls_made: 0,
            },
            "Turn timed out after 30s",
        ));
        assert!(!condition_gate_passes(
            NotifyWhen::OnFailed,
            &completed_with_body("daily summary"),
            "daily summary",
        ));
    }

    #[test]
    fn condition_on_completed_non_empty_passes_only_for_completed_with_body() {
        assert!(condition_gate_passes(
            NotifyWhen::OnCompletedNonEmpty,
            &completed_with_body("daily summary"),
            "daily summary",
        ));
        // Empty body → false.
        assert!(!condition_gate_passes(
            NotifyWhen::OnCompletedNonEmpty,
            &completed_with_body(""),
            "",
        ));
        // Whitespace-only body → false.
        assert!(!condition_gate_passes(
            NotifyWhen::OnCompletedNonEmpty,
            &completed_with_body("   \n"),
            "   \n",
        ));
        // Failed turn → false even if body is non-empty.
        assert!(!condition_gate_passes(
            NotifyWhen::OnCompletedNonEmpty,
            &failed_outcome(),
            "Turn failed: boom",
        ));
    }

    #[test]
    fn condition_label_returns_stable_strings() {
        assert_eq!(NotifyWhen::Always.condition_label(), "always");
        assert_eq!(NotifyWhen::OnFailed.condition_label(), "on_failed");
        assert_eq!(
            NotifyWhen::OnCompletedNonEmpty.condition_label(),
            "on_completed_non_empty"
        );
    }

    // ---- Phase 73 — retry classifier ------------------------

    #[test]
    fn transient_failure_includes_transport_timeout_5xx() {
        assert!(is_transient_failure(&NotifyError::Transport(
            "dns".into()
        )));
        assert!(is_transient_failure(&NotifyError::Timeout));
        assert!(is_transient_failure(&NotifyError::Rejected(500)));
        assert!(is_transient_failure(&NotifyError::Rejected(502)));
        assert!(is_transient_failure(&NotifyError::Rejected(599)));
    }

    #[test]
    fn transient_failure_excludes_auth_4xx_unknown() {
        assert!(!is_transient_failure(&NotifyError::Auth("401".into())));
        assert!(!is_transient_failure(&NotifyError::Rejected(400)));
        assert!(!is_transient_failure(&NotifyError::Rejected(401)));
        assert!(!is_transient_failure(&NotifyError::Rejected(403)));
        assert!(!is_transient_failure(&NotifyError::Rejected(404)));
        assert!(!is_transient_failure(&NotifyError::Rejected(499)));
        assert!(!is_transient_failure(&NotifyError::UnknownTarget(
            "phone".into()
        )));
    }

    // ---- Phase 73 — rate-limit registry ---------------------

    #[tokio::test]
    async fn rate_bucket_admits_up_to_limit_then_rejects() {
        let reg = RateLimitRegistry::new();
        let now = 1_000_000u64;
        // 3 within 60s window — all admit.
        for _ in 0..3 {
            reg.check_and_record("phone", 3, 60, now).await.unwrap();
        }
        assert_eq!(reg.len_for("phone").await, 3);
        // 4th within same window — rejected, bucket unchanged.
        let err = reg.check_and_record("phone", 3, 60, now).await;
        assert!(err.is_err());
        assert_eq!(reg.len_for("phone").await, 3);
    }

    #[tokio::test]
    async fn rate_bucket_evicts_expired_timestamps() {
        let reg = RateLimitRegistry::new();
        let t0 = 1_000_000u64;
        // Saturate the bucket at t0.
        for _ in 0..3 {
            reg.check_and_record("phone", 3, 60, t0).await.unwrap();
        }
        // Try again 61 seconds later — window has slid past all
        // three entries; bucket evicts them and admits the new
        // dispatch.
        let later = t0 + 61_000;
        reg.check_and_record("phone", 3, 60, later).await.unwrap();
        assert_eq!(reg.len_for("phone").await, 1);
    }

    #[tokio::test]
    async fn rate_bucket_isolates_per_target() {
        let reg = RateLimitRegistry::new();
        let now = 1_000_000u64;
        // Saturate `phone` but not `desktop`.
        for _ in 0..2 {
            reg.check_and_record("phone", 2, 60, now).await.unwrap();
        }
        // phone is full; desktop is fresh.
        assert!(reg.check_and_record("phone", 2, 60, now).await.is_err());
        reg.check_and_record("desktop", 2, 60, now).await.unwrap();
        assert_eq!(reg.len_for("phone").await, 2);
        assert_eq!(reg.len_for("desktop").await, 1);
    }

    #[tokio::test]
    async fn target_policy_map_from_targets_round_trips() {
        let targets = vec![aivyx_config::NotifyTargetConfig {
            name: "phone".into(),
            kind: aivyx_config::NotifyTargetKind::Webhook {
                url: "https://example.com/x".into(),
            },
            enabled: true,
            is_default: false,
            retry_count: 3,
            retry_backoff_ms_start: 200,
            rate_limit_max: Some(5),
            rate_limit_window_secs: Some(60),
        }];
        let map = TargetPolicy::map_from_targets(&targets);
        let p = map.get("phone").expect("present");
        assert_eq!(p.retry_count, 3);
        assert_eq!(p.retry_backoff_ms_start, 200);
        assert_eq!(p.rate_limit_max, Some(5));
        assert_eq!(p.rate_limit_window_secs, Some(60));
    }
}

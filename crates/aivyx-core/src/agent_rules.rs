//! The rules every agent runs under, in one struct: how each call asks,
//! what is limited, checkpointed, scanned and kept from the model.
//!
//! A production agent is built with [`ConcreteAgent::governed`], which takes
//! an [`AgentRules`]. The struct has no default and no builder, so a place
//! that builds an agent can't leave a rule out by forgetting it: a new rule
//! is a new field, and every place that doesn't fill it stops compiling. A
//! deliberate exception has a method here ([`AgentRules::for_role_child`],
//! [`AgentRules::for_team`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use aivyx_llm::LlmProvider;

use crate::{
    AgentId, AreaFlags, AuditHook, BudgetGate, CapabilitySet, ConcreteAgent, LlmPlanner, LlmPlannerConfig,
    OperatorStores, RateGate, TaintSink, ToolRegistry, TurnPlanner, TurnSafety,
};

/// See the module documentation.
#[derive(Clone)]
pub struct AgentRules {
    /// The deadline, the loop breaker, the injection scan and the areas at
    /// the `manual` autonomy level.
    pub safety: TurnSafety,
    /// Whether what leaves PA (email, Drive, `web.post`, an MCP server's
    /// tool) or drives the desktop asks first.
    pub confirm_integration_writes: bool,
    /// The areas where deletions and model downloads ask first.
    pub confirm_lasting: AreaFlags,
    pub budget_gate: Option<Arc<dyn BudgetGate>>,
    pub rate_gate: Option<Arc<dyn RateGate>>,
    /// Snapshots the file tools' folder before a call that changes it.
    pub checkpointer: Option<Arc<aivyx_checkpoint::GitCheckpointer>>,
    /// The operator's secrets, field notes and playbooks.
    pub stores: OperatorStores,
    /// What keeps a conversation off a shared model. `None` where no shared
    /// model can be used.
    pub taint: Option<TaintRules>,
}

/// `[routing.sensitive]`: what marks a conversation as sensitive.
#[derive(Clone)]
pub struct TaintRules {
    pub sink: Arc<dyn TaintSink>,
    pub tool_prefixes: Vec<String>,
    pub channels: Vec<String>,
}

/// What the active role narrows, beside its capabilities.
#[derive(Clone)]
pub struct RoleScope {
    /// The tools the role may call. `None`: all it holds a capability for.
    pub tool_allowlist: Option<BTreeSet<String>>,
    pub memory_topic_prefix: Option<String>,
}

impl AgentRules {
    /// For an agent that runs inside another agent's turn (`role.switch`):
    /// the outer turn has passed the budget already.
    pub fn for_role_child(&self) -> Self {
        AgentRules { budget_gate: None, ..self.clone() }
    }

    /// For a team's agents. Nobody watches their turns, so the loop breaker
    /// is always on. They get no secrets, field notes or playbooks
    /// (docs/SECRETS.md), and always use the team's own model, never a
    /// shared one.
    pub fn for_team(&self) -> Self {
        AgentRules {
            safety: self.safety.clone().unattended(),
            stores: OperatorStores::default(),
            taint: None,
            ..self.clone()
        }
    }

    /// No rule at all, for tests that are about something else.
    #[cfg(any(test, feature = "test-support"))]
    pub fn none() -> Self {
        AgentRules {
            safety: TurnSafety::default(),
            confirm_integration_writes: false,
            confirm_lasting: AreaFlags::everywhere(false),
            budget_gate: None,
            rate_gate: None,
            checkpointer: None,
            stores: OperatorStores::default(),
            taint: None,
        }
    }
}

/// What a chat without a planner of its own runs its agent with: every chat
/// app, when it answers without the daemon.
#[derive(Clone)]
pub struct ChatConfig {
    pub model: String,
    pub system_prompt: String,
    pub max_tokens: u32,
    pub capabilities: CapabilitySet,
    pub tools: Arc<ToolRegistry>,
    pub role: RoleScope,
    pub rules: AgentRules,
}

impl ChatConfig {
    /// An agent that plans each turn afresh.
    pub fn agent(self, audit: Arc<dyn AuditHook>, provider: Arc<dyn LlmProvider>) -> ConcreteAgent {
        let ChatConfig { model, system_prompt, max_tokens, capabilities, tools, role, rules } = self;
        let config = LlmPlannerConfig::new(model)
            .with_system_prompt(system_prompt)
            .with_max_tokens(max_tokens)
            .with_tool_allowlist(role.tool_allowlist.clone());
        let (stores, registry) = (rules.stores.clone(), Arc::clone(&tools));
        let sink = rules.taint.as_ref().map(|t| Arc::clone(&t.sink));
        ConcreteAgent::governed(rules, role, capabilities, tools, audit, move || {
            let config = stores.planner_config(config.clone());
            let planner = LlmPlanner::new(Arc::clone(&provider), Arc::clone(&registry), config);
            Box::new(match &sink {
                Some(sink) => planner.with_taint(Arc::clone(sink)),
                None => planner,
            })
        })
    }
}

impl RoleScope {
    /// A role that narrows nothing.
    pub fn open() -> Self {
        RoleScope { tool_allowlist: None, memory_topic_prefix: None }
    }
}

impl ConcreteAgent {
    /// An agent under `rules`: how every agent outside a test is built.
    pub fn governed(
        rules: AgentRules,
        role: RoleScope,
        capabilities: CapabilitySet,
        tools: Arc<ToolRegistry>,
        audit: Arc<dyn AuditHook>,
        planner_factory: impl Fn() -> Box<dyn TurnPlanner> + Send + Sync + 'static,
    ) -> Self {
        // Taken apart by name, so a new rule can't be left unapplied.
        let AgentRules {
            safety,
            confirm_integration_writes,
            confirm_lasting,
            budget_gate,
            rate_gate,
            checkpointer,
            stores,
            taint,
        } = rules;
        let agent = Self::bare(AgentId::new(), capabilities, tools, audit, planner_factory)
            .with_tool_allowlist(role.tool_allowlist)
            .with_memory_topic_prefix(role.memory_topic_prefix)
            .with_confirm_integration_writes(confirm_integration_writes)
            .with_confirm_lasting(confirm_lasting)
            .with_budget_gate(budget_gate)
            .with_rate_gate(rate_gate)
            .with_checkpointer(checkpointer);
        let agent = match taint {
            Some(t) => agent.with_taint(t.sink, t.tool_prefixes).with_sensitive_channels(t.channels),
            None => agent,
        };
        safety.apply(stores.attach(agent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules_probe::RulesProbe;
    use crate::{
        Agent, CancellationToken, ChannelContext, ChannelError, ChannelPlatform, Message,
        NullAuditHook, SessionId, StreamEvent, TurnOutcome,
    };
    use aivyx_capability::TrustTier;

    struct Quiet(SessionId);

    #[async_trait::async_trait]
    impl ChannelContext for Quiet {
        fn channel_name(&self) -> &str {
            "test"
        }
        fn platform(&self) -> ChannelPlatform {
            ChannelPlatform::Local
        }
        fn session_id(&self) -> SessionId {
            self.0
        }
        fn trust_tier(&self) -> TrustTier {
            TrustTier::Trusted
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

    async fn one_turn(probe: &RulesProbe, role: RoleScope, rules: AgentRules) -> TurnOutcome {
        let agent = probe.chat(role, rules).agent(Arc::new(NullAuditHook), probe.provider());
        let session = SessionId::new();
        agent.turn(Message::text(session, "go"), &Quiet(session)).await
    }

    /// The probe itself tells the two apart.
    #[tokio::test]
    async fn without_rules_the_change_just_runs() {
        let probe = RulesProbe::default();
        one_turn(&probe, RoleScope::open(), AgentRules::none()).await;
        assert_eq!((probe.runs(), probe.turns()), (1, 0));
    }

    #[tokio::test]
    async fn an_agent_runs_under_its_rules() {
        let probe = RulesProbe::default();
        let outcome = one_turn(&probe, RoleScope::open(), probe.rules()).await;
        probe.assert_ruled();
        assert!(matches!(outcome, TurnOutcome::Escalated { .. }), "{outcome:?}");
    }

    #[tokio::test]
    async fn a_team_keeps_every_rule_that_limits_it() {
        let probe = RulesProbe::default();
        one_turn(&probe, RoleScope::open(), probe.rules().for_team()).await;
        probe.assert_ruled();
    }

    #[tokio::test]
    async fn a_role_child_is_ruled_but_for_the_budget_its_parent_passed() {
        let probe = RulesProbe::default();
        one_turn(&probe, RoleScope::open(), probe.rules().for_role_child()).await;
        probe.assert_ruled_but_for_the_budget();
        assert_eq!(probe.turns(), 0);
    }

    #[tokio::test]
    async fn a_role_only_calls_the_tools_on_its_list() {
        let probe = RulesProbe::default();
        let role = RoleScope { tool_allowlist: Some(BTreeSet::new()), ..RoleScope::open() };
        one_turn(&probe, role, AgentRules::none()).await;
        assert_eq!(probe.runs(), 0);
    }
}

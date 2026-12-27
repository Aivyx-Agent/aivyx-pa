//! For tests: shows whether an agent runs under the [`AgentRules`] it was
//! meant to get. Every place that builds an agent has a test that hands it
//! [`RulesProbe::rules`], [`RulesProbe::tool`] and [`RulesProbe::provider`],
//! runs one turn and calls [`RulesProbe::assert_ruled`].

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aivyx_capability::Scope;
use aivyx_llm::{
    LlmError, LlmProvider, LlmRequest, LlmStepEnd, LlmStream, LlmStreamEvent, LlmUsage,
    NameResolution, ToolCallEnd,
};
use serde_json::{Value, json};

use crate::{
    AgentRules, BudgetGate, CancellationToken, CapabilitySet, ChatConfig, ConfirmAllAreas, RateGate,
    RoleScope, Tool, ToolContext, ToolId, ToolOutcome, ToolRegistry, TurnBudgetGuard, TurnId, TurnSafety, Verification,
};

/// The tool the probe's model calls, and the capability it needs. It changes
/// something, so the `manual` level has to ask first.
pub const PROBE_TOOL: &str = "memory.write";

#[derive(Default)]
struct Seen {
    turns: AtomicUsize,
    admitted: Mutex<Vec<String>>,
    ran: AtomicUsize,
}

#[derive(Clone, Default)]
pub struct RulesProbe(Arc<Seen>);

impl RulesProbe {
    /// `manual` everywhere, with a budget and a rate gate that count.
    pub fn rules(&self) -> AgentRules {
        AgentRules {
            safety: TurnSafety::interactive(
                None,
                None,
                true,
                Default::default(),
                ConfirmAllAreas::everywhere(true),
            ),
            confirm_integration_writes: true,
            budget_gate: Some(Arc::new(self.clone())),
            rate_gate: Some(Arc::new(self.clone())),
            ..AgentRules::none()
        }
    }

    pub fn tool(&self) -> Arc<dyn Tool> {
        Arc::new(Change(ToolId::new(), json!({"type": "object"}), self.clone()))
    }

    /// The settings of a chat that may call [`PROBE_TOOL`].
    pub fn chat(&self, role: RoleScope, rules: AgentRules) -> ChatConfig {
        ChatConfig {
            model: "m".into(),
            system_prompt: String::new(),
            max_tokens: 128,
            capabilities: CapabilitySet::from_scopes([
                Scope::parse(PROBE_TOOL).expect("a known capability")
            ]),
            tools: Arc::new(ToolRegistry::new(vec![self.tool()])),
            role,
            rules,
        }
    }

    /// A model that calls [`PROBE_TOOL`] once and then answers.
    pub fn provider(&self) -> Arc<dyn LlmProvider> {
        Arc::new(Model::default())
    }

    /// The call went past the rate gate and was stopped to ask, in a turn
    /// the budget gate opened.
    pub fn assert_ruled(&self) {
        assert!(self.turns() > 0, "the budget gate was never asked");
        self.assert_ruled_but_for_the_budget();
    }

    /// As [`Self::assert_ruled`], for an agent whose turns run inside
    /// another's ([`AgentRules::for_role_child`]).
    pub fn assert_ruled_but_for_the_budget(&self) {
        let admitted = self.0.admitted.lock().unwrap().clone();
        assert_eq!(admitted, [PROBE_TOOL], "what the rate gate was asked");
        assert_eq!(self.runs(), 0, "a change ran at the manual level without asking");
    }

    /// The turns the budget gate opened.
    pub fn turns(&self) -> usize {
        self.0.turns.load(Ordering::SeqCst)
    }

    /// The times [`PROBE_TOOL`] ran.
    pub fn runs(&self) -> usize {
        self.0.ran.load(Ordering::SeqCst)
    }
}

struct Open;
impl TurnBudgetGuard for Open {}

impl BudgetGate for RulesProbe {
    fn open_turn(&self, _model: &str) -> Result<Box<dyn TurnBudgetGuard>, String> {
        self.0.turns.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Open))
    }
}

impl RateGate for RulesProbe {
    fn admit_tool_call(&self, _turn: TurnId, tool: &str) -> Result<(), String> {
        self.0.admitted.lock().unwrap().push(tool.to_string());
        Ok(())
    }
}

struct Change(ToolId, Value, RulesProbe);

#[async_trait::async_trait]
impl Tool for Change {
    fn id(&self) -> ToolId {
        self.0
    }
    fn name(&self) -> &str {
        PROBE_TOOL
    }
    fn description(&self) -> &str {
        "changes something"
    }
    fn input_schema(&self) -> &Value {
        &self.1
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse(PROBE_TOOL).expect("a known capability")
    }
    async fn execute(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        self.2.0.ran.fetch_add(1, Ordering::SeqCst);
        ToolOutcome::Completed { output: json!({}), verified: Verification::NotApplicable }
    }
}

#[derive(Default)]
struct Model(AtomicUsize);

struct End(LlmStepEnd);

#[async_trait::async_trait]
impl LlmStream for End {
    async fn next_event(&mut self) -> Result<Option<LlmStreamEvent>, LlmError> {
        Ok(None)
    }
    async fn finish(self: Box<Self>) -> Result<LlmStepEnd, LlmError> {
        Ok(self.0)
    }
}

#[async_trait::async_trait]
impl LlmProvider for Model {
    async fn chat_stream(
        &self,
        _request: LlmRequest<'_>,
        _cancel: &CancellationToken,
    ) -> Result<Box<dyn LlmStream>, LlmError> {
        let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(Box::new(End(if first {
            LlmStepEnd::ToolCalls {
                calls: vec![ToolCallEnd {
                    call_id: "c1".into(),
                    tool_name: PROBE_TOOL.into(),
                    input: json!({}),
                    name_resolution: NameResolution::Known,
                }],
                text_so_far: String::new(),
                usage: LlmUsage::default(),
            }
        } else {
            LlmStepEnd::FinalMessage { text: "done".into(), usage: LlmUsage::default() }
        })))
    }
}

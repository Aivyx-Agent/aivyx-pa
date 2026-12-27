//! What the operator keeps for the agent: secrets, field notes and
//! playbooks. Every chat that builds its own agent takes one of these, so
//! none of them can be left with only a part of it.

use std::sync::Arc;

use aivyx_llm::LlmProvider;

use crate::{
    AgentId, AuditHook, CapabilitySet, ConcreteAgent, LlmPlanner, LlmPlannerConfig, ToolRegistry,
};

/// The part of the system prompt that names what a store holds, asked for at
/// the start of each turn. `None`: there is nothing to name.
pub type PromptBlock = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// The default has none of it: handles stay unresolved, nothing is cited and
/// `playbook.run` refuses.
#[derive(Clone, Default)]
pub struct OperatorStores {
    pub secrets: Option<Arc<dyn aivyx_secrets::SecretStore>>,
    /// Names the secrets; set it where `secrets` is set.
    pub secret_block: Option<PromptBlock>,
    pub citations: Option<Arc<aivyx_fieldnotes::CitationLog>>,
    /// The index of the field notes.
    pub notes_block: Option<PromptBlock>,
    pub playbooks: Option<Arc<dyn crate::PlaybookHost>>,
}

impl OperatorStores {
    /// The planner's settings for one turn.
    pub fn planner_config(&self, config: LlmPlannerConfig) -> LlmPlannerConfig {
        let config = match &self.secret_block {
            Some(block) => config.with_secret_block(block()),
            None => config,
        };
        match &self.notes_block {
            Some(block) => config.with_notes_block(block()),
            None => config,
        }
    }

    /// Lets `agent` use the stores. Its planner needs [`Self::planner_config`]
    /// too; [`Self::agent`] does both.
    pub fn attach(self, agent: ConcreteAgent) -> ConcreteAgent {
        agent
            .with_secrets(self.secrets)
            .with_citations(self.citations)
            .with_playbooks(self.playbooks)
    }

    /// An agent that plans each turn afresh with `config`.
    pub fn agent(
        self,
        capabilities: CapabilitySet,
        tools: Arc<ToolRegistry>,
        audit: Arc<dyn AuditHook>,
        provider: Arc<dyn LlmProvider>,
        config: LlmPlannerConfig,
    ) -> ConcreteAgent {
        let (stores, registry) = (self.clone(), Arc::clone(&tools));
        let agent = ConcreteAgent::new(AgentId::new(), capabilities, tools, audit, move || {
            let config = stores.planner_config(config.clone());
            Box::new(LlmPlanner::new(Arc::clone(&provider), Arc::clone(&registry), config))
        });
        self.attach(agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CancellationToken, ChannelContext, Message, NullAuditHook, SessionId, StreamEvent, Tool,
        ToolContext, ToolId, ToolOutcome, Verification,
    };
    use aivyx_capability::{Scope, TrustTier};
    use aivyx_llm::{
        LlmError, LlmRequest, LlmStepEnd, LlmStream, LlmStreamEvent, LlmUsage, NameResolution, ToolCallEnd,
    };
    use aivyx_secrets::{Binding, MemoryStore, SecretStore, SecretValue};
    use serde_json::{Value, json};
    use std::sync::Mutex;

    /// Says back what it was given.
    struct Echo(ToolId, Value, Arc<Mutex<Vec<Value>>>);

    #[async_trait::async_trait]
    impl Tool for Echo {
        fn id(&self) -> ToolId {
            self.0
        }
        fn name(&self) -> &str {
            "net.probe"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn input_schema(&self) -> &Value {
            &self.1
        }
        fn required_scope(&self, _input: &Value) -> Scope {
            Scope::parse("memory.read").unwrap()
        }
        async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
            self.2.lock().unwrap().push(input.clone());
            ToolOutcome::Completed { output: input, verified: Verification::NotApplicable }
        }
    }

    /// One call of the tool with a handle, then an answer. Keeps what it is sent.
    #[derive(Default)]
    struct Model(Mutex<Vec<String>>);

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
        async fn chat_stream(&self, request: LlmRequest<'_>, _: &CancellationToken) -> Result<Box<dyn LlmStream>, LlmError> {
            let mut sent = self.0.lock().unwrap();
            sent.push(format!("{:?} {:?}", request.system, request.messages));
            Ok(Box::new(End(if sent.len() == 1 {
                LlmStepEnd::ToolCalls {
                    calls: vec![ToolCallEnd {
                        call_id: "c1".into(),
                        tool_name: "net.probe".into(),
                        input: json!({"key": "{{secret:door}}"}),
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

    struct Quiet(CancellationToken, SessionId);

    #[async_trait::async_trait]
    impl ChannelContext for Quiet {
        fn channel_name(&self) -> &str {
            "test"
        }
        fn platform(&self) -> crate::ChannelPlatform {
            crate::ChannelPlatform::Local
        }
        fn session_id(&self) -> SessionId {
            self.1
        }
        fn trust_tier(&self) -> TrustTier {
            TrustTier::Trusted
        }
        async fn stream_event(&self, _: StreamEvent<'_>) -> Result<(), crate::ChannelError> {
            Ok(())
        }
        async fn finalize(&self, _: &crate::TurnOutcome) -> Result<(), crate::ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> CancellationToken {
            self.0.clone()
        }
    }

    #[tokio::test]
    async fn an_agent_with_the_stores_fills_in_a_secret_and_never_shows_it() {
        use crate::Agent;
        let store = MemoryStore::default();
        let binding = Binding { tools: vec!["net.probe".into()], ..Default::default() };
        store.set("door", SecretValue::new("open-sesame-42".into()).unwrap(), binding).await.unwrap();
        let stores = OperatorStores {
            secrets: Some(Arc::new(store)),
            secret_block: Some(Arc::new(|| Some("There is a secret DOOR.".into()))),
            notes_block: Some(Arc::new(|| Some("There is a note on web-1.".into()))),
            ..Default::default()
        };
        let (model, got) = (Arc::new(Model::default()), Arc::new(Mutex::new(Vec::new())));
        let tool = Echo(ToolId::new(), json!({"type": "object"}), Arc::clone(&got));
        let agent = stores.agent(
            CapabilitySet::from_scopes([Scope::parse("memory.read").unwrap()]),
            Arc::new(ToolRegistry::new(vec![Arc::new(tool)])),
            Arc::new(NullAuditHook),
            model.clone(),
            LlmPlannerConfig::new("m").with_system_prompt("base"),
        );
        let session = SessionId::new();
        agent.turn(Message::text(session, "go"), &Quiet(CancellationToken::new(), session)).await;

        assert_eq!(*got.lock().unwrap(), [json!({"key": "open-sesame-42"})]);
        let sent = model.0.lock().unwrap();
        assert!(sent[0].contains("There is a secret DOOR.") && sent[0].contains("There is a note on web-1."), "{}", sent[0]);
        assert_eq!(sent.len(), 2);
        assert!(!sent[1].contains("open-sesame-42"), "{}", sent[1]);
    }
}

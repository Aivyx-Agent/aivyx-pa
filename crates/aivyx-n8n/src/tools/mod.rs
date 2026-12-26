//! `aivyx_core::Tool` implementations for the n8n tool
//! process.
//!
//! Phase 131 Q1c operator-picked surface (10 tools).
//! Per-tool modules ship in Tasks 3-12.

pub mod activate_workflow;
pub mod create_workflow;
pub mod deactivate_workflow;
pub mod delete_workflow;
pub mod execute_workflow;
pub mod get_execution;
pub mod get_workflow;
pub mod list_executions;
pub mod list_workflows;
pub mod update_workflow;

pub use activate_workflow::N8nActivateWorkflow;
pub use create_workflow::N8nCreateWorkflow;
pub use deactivate_workflow::N8nDeactivateWorkflow;
pub use delete_workflow::N8nDeleteWorkflow;
pub use execute_workflow::N8nExecuteWorkflow;
pub use get_execution::N8nGetExecution;
pub use get_workflow::N8nGetWorkflow;
pub use list_executions::N8nListExecutions;
pub use list_workflows::N8nListWorkflows;
pub use update_workflow::N8nUpdateWorkflow;

/// The id in `input[key]`. n8n's ids are letters and digits, or numbers in
/// older versions. The id becomes part of the address of the request, so
/// nothing else is let through: `../tags/5` would reach another route.
pub(crate) fn id_field(input: &serde_json::Value, key: &str) -> Result<String, String> {
    if !input.is_object() {
        return Err("input must be a JSON object".to_string());
    }
    let id = match input.get(key) {
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        Some(serde_json::Value::Number(n)) if n.is_u64() => n.to_string(),
        _ => return Err(format!("input must include an `{key}` string field")),
    };
    if id.is_empty() {
        return Err(format!("`{key}` must not be empty"));
    }
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(format!("`{key}` is not an id of n8n: {id:?}"));
    }
    Ok(id)
}

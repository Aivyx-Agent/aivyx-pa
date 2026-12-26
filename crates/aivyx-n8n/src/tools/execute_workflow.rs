//! `n8n.execute_workflow` — start a workflow through its webhook.
//!
//! ## API call
//!
//! n8n's public API has no route that starts a workflow with some input
//! (`/workflows/{id}/run` exists on licensed instances, is hidden, and only
//! reruns nodes on data of an earlier run). What every n8n offers is the
//! workflow's own Webhook node. So this reads the workflow, finds that node
//! and calls its production address, `{base}/webhook/{path}`.
//!
//! ## Why Trusted
//!
//! Executing a workflow runs the operator-authored
//! node graph — which may call arbitrary external APIs,
//! mutate downstream services, or send notifications.
//! Same trust-boundary rationale as `notify.send` /
//! `email.send` / `calendar.write`: SemiTrusted
//! channels (e.g., a remote Telegram operator) must not
//! be able to coerce the agent into firing operator
//! automation.
//!
//! ## Verification
//!
//! `Verified` — n8n accepted the call of the webhook, which starts the
//! workflow. Whether the run ends well is for `n8n.list_executions`, unless
//! the webhook is set to answer when the workflow is done.

use async_trait::async_trait;
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::n8n_client::{N8nClientError, SharedN8nClient};

pub struct N8nExecuteWorkflow {
    id: ToolId,
    schema: Value,
    client: SharedN8nClient,
}

impl N8nExecuteWorkflow {
    pub fn new(client: SharedN8nClient) -> Self {
        Self {
            id: ToolId::new(),
            schema: input_schema(),
            client,
        }
    }
}

#[async_trait]
impl Tool for N8nExecuteWorkflow {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "n8n.execute_workflow"
    }

    // The webhook's answer is whatever the workflow fetched.
    fn output_is_untrusted(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Start an n8n workflow through its Webhook node. Input \
         is a JSON object with a required `id` (workflow id \
         from `n8n.list_workflows`) and optional `input_data` \
         (JSON object: the query of a GET webhook, the body \
         of the others). The workflow must be active and have \
         a Webhook node without authentication; n8n offers no \
         other way to start one, and the error says what is \
         missing. Returns `{id, webhook, response}`: the \
         node's name and what the webhook answered — often \
         only that the workflow was started. To see how the \
         run went, call `n8n.list_executions` with \
         `workflow_id`. Requires Trusted-tier capability \
         grant for `n8n.write` (workflow runs invoke \
         operator-authored node graphs that may call external \
         APIs or mutate downstream services)."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("n8n.write").expect(
            "n8n.write must parse — it is in KNOWN_BASES from Phase 131",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let (workflow_id, data) = match parse_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("n8n.execute_workflow: {reason}"),
                });
            }
        };
        let failed = |detail: String| {
            ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("n8n.execute_workflow: {detail}"),
            })
        };
        let workflow: Value =
            match self.client.get_json(&format!("/workflows/{workflow_id}"), &[]).await {
                Ok(v) => v,
                Err(N8nClientError::NotFound) => {
                    return failed(format!("no workflow with id `{workflow_id}` on this instance"));
                }
                Err(e) => return failed(format!("reading the workflow failed: {e}")),
            };
        let hook = match find_webhook(&workflow_id, &workflow) {
            Ok(hook) => hook,
            Err(reason) => return failed(reason),
        };
        let mut answer = self.client.webhook(hook.method.clone(), &hook.path, &data).await;
        // n8n calls a workflow active a moment before it answers the webhook.
        // This error means that nothing was started, so asking again is safe.
        for _ in 0..4 {
            match &answer {
                Err(N8nClientError::Api { status: 404, message })
                    if message.contains("is not registered") => {}
                _ => break,
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            answer = self.client.webhook(hook.method.clone(), &hook.path, &data).await;
        }
        match answer {
            Ok(response) => ToolOutcome::Completed {
                output: json!({
                    "id": workflow_id,
                    "webhook": hook.node,
                    "response": response,
                }),
                verified: Verification::Verified,
            },
            Err(e) => failed(format!("calling the webhook failed: {e}")),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Webhook {
    node: String,
    method: reqwest::Method,
    path: String,
}

/// The production webhook that starts the workflow, or what is in the way.
fn find_webhook(workflow_id: &str, workflow: &Value) -> Result<Webhook, String> {
    let nodes = workflow["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let node = nodes
        .iter()
        .find(|n| {
            n["type"] == "n8n-nodes-base.webhook" && !n["disabled"].as_bool().unwrap_or(false)
        })
        .ok_or(
            "the workflow has no enabled Webhook node, and n8n can't start it from outside \
             without one. The operator can add a Webhook node, or run it in n8n",
        )?;
    let name = node["name"].as_str().unwrap_or("Webhook").to_string();
    // n8n leaves out parameters that have their default value.
    let parameters = &node["parameters"];
    let text = |key: &str| parameters[key].as_str().unwrap_or("").trim();
    let auth = text("authentication");
    if !matches!(auth, "" | "none") {
        return Err(format!(
            "the webhook `{name}` asks for authentication ({auth}), and this tool has no \
             credentials for it. The operator can run the workflow in n8n"
        ));
    }
    let mut path = text("path").trim_matches('/').to_string();
    if path.split('/').any(|part| part.starts_with(':')) {
        return Err(format!(
            "the webhook `{name}` has values in its address (`{path}`), which this tool can't fill in"
        ));
    }
    match node["webhookId"].as_str() {
        Some(id) if path.is_empty() => path = id.to_string(),
        Some(_) => {}
        // As n8n does for nodes from before webhook ids.
        None => path = format!("{workflow_id}/{}/{path}", name.to_lowercase()),
    }
    let method = match &parameters["httpMethod"] {
        Value::Array(all) if all.iter().any(|m| m == "POST") => "POST",
        Value::Array(all) => all.first().and_then(Value::as_str).unwrap_or("GET"),
        one => one.as_str().unwrap_or("GET"),
    };
    let method = reqwest::Method::from_bytes(method.as_bytes())
        .map_err(|_| format!("the webhook `{name}` has an unknown method: {method}"))?;
    if !workflow["active"].as_bool().unwrap_or(false) {
        return Err(
            "the workflow is not active, and n8n answers webhooks of active workflows only. \
             `n8n.activate_workflow` turns it on, with all its triggers"
                .to_string(),
        );
    }
    Ok(Webhook { node: name, method, path })
}

fn parse_input(input: &Value) -> Result<(String, serde_json::Map<String, Value>), String> {
    let id = super::id_field(input, "id")?;
    let data = match input.get("input_data") {
        None | Some(Value::Null) => serde_json::Map::new(),
        Some(Value::Object(data)) => data.clone(),
        Some(_) => {
            return Err("`input_data` must be a JSON object (it is given to the webhook)".to_string());
        }
    };
    Ok((id, data))
}

fn input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {
                "type": "string",
                "description": "Workflow id from `n8n.list_workflows`."
            },
            "input_data": {
                "type": ["object", "null"],
                "description": "Optional JSON object given to the workflow's webhook."
            }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_input_accepts_id_only() {
        let (id, body) = parse_input(&json!({"id": "wf-1"})).expect("parse");
        assert_eq!(id, "wf-1");
        assert!(body.is_empty());
    }

    #[test]
    fn parse_input_accepts_input_data() {
        let (_, body) =
            parse_input(&json!({"id": "wf-1", "input_data": {"x": 1}})).expect("parse");
        assert_eq!(Value::Object(body), json!({"x": 1}));
    }

    #[test]
    fn parse_input_rejects_non_object_input_data() {
        let e = parse_input(&json!({"id": "wf-1", "input_data": [1, 2]}))
            .expect_err("must error");
        assert!(e.contains("input_data"), "{e}");
    }

    #[test]
    fn parse_input_rejects_missing_id() {
        let e = parse_input(&json!({})).expect_err("must error");
        assert!(e.contains("id"), "{e}");
    }

    #[test]
    fn parse_input_rejects_empty_id() {
        let e = parse_input(&json!({"id": "   "})).expect_err("must error");
        assert!(e.contains("id"), "{e}");
    }

    #[test]
    fn a_webhook_is_addressed_as_n8n_does() {
        let find = |node: Value| {
            find_webhook("wf1", &json!({"active": true, "nodes": [node]})).map(|h| (h.method.to_string(), h.path))
        };
        let kind = "n8n-nodes-base.webhook";
        assert_eq!(
            find(json!({"type": kind, "name": "W", "webhookId": "abc", "parameters": {}})),
            Ok(("GET".into(), "abc".into()))
        );
        assert_eq!(
            find(json!({"type": kind, "name": "My Hook", "parameters": {"path": "p"}})),
            Ok(("GET".into(), "wf1/my hook/p".into()))
        );
        let several = json!({"multipleMethods": true, "httpMethod": ["GET", "POST"], "path": "p"});
        assert_eq!(
            find(json!({"type": kind, "name": "W", "webhookId": "abc", "parameters": several})),
            Ok(("POST".into(), "p".into()))
        );
    }

    #[test]
    fn input_schema_marks_id_required() {
        let schema = input_schema();
        let req = schema["required"].as_array().expect("required");
        assert_eq!(req.len(), 1);
        assert_eq!(req[0], "id");
    }

    fn make_tool() -> N8nExecuteWorkflow {
        use crate::{N8nClient, N8nConfig};
        use std::sync::Arc;
        let client = Arc::new(N8nClient::new(
            reqwest::Client::new(),
            N8nConfig::new("https://n8n.example.com", "ntn_x"),
        ));
        N8nExecuteWorkflow::new(client)
    }

    #[test]
    fn required_scope_is_n8n_write() {
        assert_eq!(
            make_tool().required_scope(&json!({})).to_string(),
            "n8n.write"
        );
    }

    #[test]
    fn tool_name_is_canonical() {
        assert_eq!(make_tool().name(), "n8n.execute_workflow");
    }
}

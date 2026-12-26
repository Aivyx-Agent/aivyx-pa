//! The n8n tools against a canned server.

use std::sync::Arc;

use aivyx_core::{ToolOutcome, Verification};
use aivyx_n8n::tools::*;
use aivyx_n8n::{N8nClient, N8nConfig};
use aivyx_tool::test_support::{call, call_err, call_ok, MockApi};
use serde_json::{json, Value};

fn client(url: &str) -> Arc<N8nClient> {
    Arc::new(N8nClient::new(aivyx_n8n::http_client(url), N8nConfig::new(url, "the-key")))
}

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<N8nClient>) {
    let api = MockApi::start(answers).await;
    let client = client(&api.url);
    (api, client)
}

fn workflow(active: bool, nodes: Value) -> Value {
    json!({"id": "wf1", "name": "Report", "active": active, "nodes": nodes, "connections": {}})
}

fn webhook(parameters: Value) -> Value {
    json!({"name": "Webhook", "type": "n8n-nodes-base.webhook", "webhookId": "hook-id", "parameters": parameters})
}

#[tokio::test]
async fn a_workflow_is_run_through_its_webhook() {
    let nodes = json!([
        {"name": "Every day", "type": "n8n-nodes-base.scheduleTrigger", "parameters": {}},
        webhook(json!({"httpMethod": "POST", "path": "make report"}))
    ]);
    let (api, client) = api(vec![(200, workflow(true, nodes)), (200, json!({"message": "Workflow was started"}))]).await;
    let input = json!({"id": "wf1", "input_data": {"month": "May"}});
    let out = call_ok(&N8nExecuteWorkflow::new(client), input).await;
    let seen = api.requests();
    assert_eq!((seen[0].method.as_str(), seen[0].target.as_str()), ("GET", "/api/v1/workflows/wf1"));
    assert_eq!((seen[1].method.as_str(), seen[1].target.as_str()), ("POST", "/webhook/make%20report"));
    assert_eq!(seen[1].json(), json!({"month": "May"}));
    assert_eq!(out["response"], json!({"message": "Workflow was started"}));
}

#[tokio::test]
async fn a_webhook_without_a_method_is_a_get_and_takes_the_input_as_query() {
    // n8n leaves parameters at their default out: the method is GET then.
    let nodes = json!([webhook(json!({"path": "go"}))]);
    let (api, client) = api(vec![(200, workflow(true, nodes)), (200, json!("done"))]).await;
    let input = json!({"id": "wf1", "input_data": {"q": "a b", "n": 3}});
    call_ok(&N8nExecuteWorkflow::new(client), input).await;
    let run = &api.requests()[1];
    assert_eq!(run.method, "GET");
    assert!(run.target.starts_with("/webhook/go?"), "{}", run.target);
    assert!(run.target.contains("n=3") && run.target.contains("q=a+b"), "{}", run.target);
}

#[tokio::test]
async fn a_workflow_that_cannot_be_started_says_why() {
    let schedule = json!([{"name": "S", "type": "n8n-nodes-base.scheduleTrigger", "parameters": {}}]);
    let off = json!([{"name": "W", "type": "n8n-nodes-base.webhook", "disabled": true, "parameters": {"path": "x"}}]);
    let locked = json!([webhook(json!({"path": "x", "authentication": "basicAuth"}))]);
    let dynamic = json!([webhook(json!({"path": "user/:id"}))]);
    for (active, nodes, word) in [
        (true, schedule, "Webhook"),
        (true, off, "Webhook"),
        (false, json!([webhook(json!({"path": "x"}))]), "activate"),
        (true, locked, "authentication"),
        (true, dynamic, ":id"),
    ] {
        let (api, client) = api(vec![(200, workflow(active, nodes))]).await;
        let e = call_err(&N8nExecuteWorkflow::new(client), json!({"id": "wf1"})).await;
        assert!(e.contains(word), "{word}: {e}");
        assert_eq!(api.requests().len(), 1, "{word}");
    }
}

#[tokio::test]
async fn a_webhook_just_switched_on_gets_a_moment() {
    // n8n says "active" shortly before it answers the webhook.
    let nodes = json!([webhook(json!({"path": "go"}))]);
    let not_yet = json!({"code": 404, "message": "The requested webhook \"GET go\" is not registered."});
    let answers = vec![(200, workflow(true, nodes)), (404, not_yet), (200, json!("done"))];
    let (_api, client) = api(answers).await;
    let out = call_ok(&N8nExecuteWorkflow::new(client), json!({"id": "wf1"})).await;
    assert_eq!(out["response"], "done");
}

#[tokio::test]
async fn a_failed_run_is_an_error() {
    let nodes = json!([webhook(json!({"path": "go"}))]);
    let (_api, client) =
        api(vec![(200, workflow(true, nodes)), (500, json!({"message": "Error in workflow"}))]).await;
    let e = call_err(&N8nExecuteWorkflow::new(client), json!({"id": "wf1"})).await;
    assert!(e.contains("500") && e.contains("Error in workflow"), "{e}");
}

#[tokio::test]
async fn an_id_cannot_lead_to_another_route() {
    let (api, client) = api(vec![(200, json!({})), (200, json!({})), (200, json!({}))]).await;
    for id in ["../tags/5", "wf1/deactivate", "wf1?x=1", "..", "a b"] {
        call_err(&N8nDeleteWorkflow::new(client.clone()), json!({"id": id})).await;
        call_err(&N8nActivateWorkflow::new(client.clone()), json!({"id": id})).await;
        call_err(&N8nDeactivateWorkflow::new(client.clone()), json!({"id": id})).await;
        call_err(&N8nExecuteWorkflow::new(client.clone()), json!({"id": id})).await;
        call_err(&N8nGetWorkflow::new(client.clone()), json!({"id": id})).await;
        call_err(&N8nGetExecution::new(client.clone()), json!({"id": id})).await;
        let whole = json!({"id": id, "name": "n", "nodes": [], "connections": {}, "settings": {}});
        call_err(&N8nUpdateWorkflow::new(client.clone()), whole).await;
    }
    assert!(api.requests().is_empty(), "{:?}", api.requests());
}

#[tokio::test]
async fn execution_ids_may_be_numbers() {
    let (api, client) = api(vec![(200, json!({"id": 1042})), (200, json!({"data": []}))]).await;
    call_ok(&N8nGetExecution::new(client.clone()), json!({"id": 1042})).await;
    call_ok(&N8nListExecutions::new(client), json!({"workflow_id": 7, "status": "running"})).await;
    assert_eq!(api.requests()[0].target, "/api/v1/executions/1042");
    assert_eq!(api.requests()[1].target, "/api/v1/executions?workflowId=7&status=running&limit=25");
}

#[tokio::test]
async fn a_missing_workflow_is_not_called_deleted() {
    let (_api, client) = api(vec![(404, json!({"message": "Not Found"})), (200, json!({"id": "wf1"}))]).await;
    let tool = N8nDeleteWorkflow::new(client);
    match call(&tool, json!({"id": "wf1"})).await {
        ToolOutcome::Completed { output, verified } => {
            assert_eq!(output["was_already_missing"], true);
            assert_eq!(verified, Verification::Unverified);
            assert!(output["note"].as_str().unwrap().contains("key"), "{output}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(call_ok(&tool, json!({"id": "wf1"})).await["was_already_missing"], false);
}

#[tokio::test]
async fn a_workflow_still_switching_off_is_deleted_a_moment_later() {
    let busy = json!({"message": "Workflow is still being unpublished. Please try again in a few moments."});
    let (api, client) = api(vec![(409, busy), (200, json!({"id": "wf1"}))]).await;
    let out = call_ok(&N8nDeleteWorkflow::new(client), json!({"id": "wf1"})).await;
    assert_eq!(out["was_already_missing"], false);
    assert_eq!(api.requests().len(), 2);
}

#[tokio::test]
async fn activation_reports_what_n8n_says() {
    let (_api, client) =
        api(vec![(200, workflow(false, json!([]))), (200, workflow(false, json!([])))]).await;
    let out = call_ok(&N8nActivateWorkflow::new(client), json!({"id": "wf1"})).await;
    assert_eq!(out["active"], false);
}

#[tokio::test]
async fn archived_workflows_are_marked() {
    let found = json!({"data": [{"id": "a", "name": "x", "isArchived": true}, {"id": "b", "name": "y"}]});
    let (_api, client) = api(vec![(200, found)]).await;
    let out = call_ok(&N8nListWorkflows::new(client), json!({})).await;
    assert_eq!(out["results"][0]["archived"], true);
    assert_eq!(out["results"][1]["archived"], false);
}

/// A server that answers every request with a redirect, and counts them.
async fn redirecting(to: String) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.read(&mut [0; 4096]).await;
            let head = format!("HTTP/1.1 301 Moved\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = s.write_all(head.as_bytes()).await;
        }
    });
    url
}

#[tokio::test]
async fn the_key_does_not_follow_a_redirect() {
    let other = MockApi::start(vec![(200, json!({"data": []}))]).await;
    let from = redirecting(format!("{}/elsewhere", other.url)).await;
    let e = call_err(&N8nListWorkflows::new(client(&from)), json!({})).await;
    assert!(e.contains("n8n_base_url") && e.contains("/elsewhere"), "{e}");
    assert!(other.requests().is_empty());
}

#[tokio::test]
async fn a_page_of_html_does_not_fill_the_answer() {
    let page = format!("<html>{}</html>", "x".repeat(200_000));
    let api = MockApi::start_raw(vec![(502, page.into_bytes())]).await;
    let e = call_err(&N8nListWorkflows::new(client(&api.url)), json!({})).await;
    assert!(e.contains("502") && e.len() < 3000, "{} characters", e.len());
}

#[tokio::test]
async fn pasted_settings_are_tidied() {
    let api = MockApi::start(vec![(200, json!({"data": []}))]).await;
    let config = N8nConfig::new(format!(" {}/api/v1/ ", api.url), " the-key\n");
    let client = Arc::new(N8nClient::new(aivyx_n8n::http_client(&api.url), config));
    call_ok(&N8nListWorkflows::new(client), json!({})).await;
    assert_eq!(api.requests()[0].target, "/api/v1/workflows?limit=25");
}

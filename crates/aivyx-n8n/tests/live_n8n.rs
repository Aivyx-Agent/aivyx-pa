//! Live test against a real n8n. Run by hand:
//!
//!   podman run -d --rm --name aivyx-n8n -p 127.0.0.1:5679:5678 docker.io/n8nio/n8n:stable
//!   (create the owner and an API key in the browser)
//!   N8N_URL=http://127.0.0.1:5679 N8N_KEY=… \
//!     cargo test -p aivyx-n8n --test live_n8n -- --ignored --nocapture
//!
//! It creates a workflow, starts it, reads its run and deletes it again.

use std::sync::Arc;

use aivyx_n8n::tools::*;
use aivyx_n8n::{N8nClient, N8nConfig};
use aivyx_tool::test_support::{call_err, call_ok};
use serde_json::{json, Value};

#[tokio::test]
#[ignore = "needs a real n8n — see the module doc"]
async fn a_workflow_from_creation_to_deletion() {
    let url = std::env::var("N8N_URL").expect("N8N_URL");
    let key = std::env::var("N8N_KEY").expect("N8N_KEY");
    let client = Arc::new(N8nClient::new(aivyx_n8n::http_client(&url), N8nConfig::new(url, key)));
    let path = format!("aivyx live {}", std::process::id());
    let nodes = json!([
        {
            "id": "a", "name": "Webhook", "type": "n8n-nodes-base.webhook", "typeVersion": 2,
            "position": [0, 0], "webhookId": format!("live-{}", std::process::id()),
            "parameters": {"httpMethod": "POST", "path": path, "responseMode": "lastNode"}
        },
        {
            "id": "b", "name": "Echo", "type": "n8n-nodes-base.set", "typeVersion": 3.4,
            "position": [200, 0],
            "parameters": {"assignments": {"assignments": [
                {"id": "x", "name": "said", "type": "string", "value": "={{ $json.body.word }}"}
            ]}}
        }
    ]);
    let connections = json!({"Webhook": {"main": [[{"node": "Echo", "type": "main", "index": 0}]]}});
    let whole = json!({"name": path, "nodes": nodes, "connections": connections, "settings": {}});

    let created = call_ok(&N8nCreateWorkflow::new(client.clone()), whole.clone()).await;
    println!("created: {created}");
    let id = created["id"].clone();
    let run = json!({"id": id, "input_data": {"word": "hello"}});

    let e = call_err(&N8nExecuteWorkflow::new(client.clone()), run.clone()).await;
    assert!(e.contains("not active"), "{e}");

    let on = call_ok(&N8nActivateWorkflow::new(client.clone()), json!({"id": id})).await;
    println!("activated: {on}");
    assert_eq!((&on["active"], &on["was_already_active"]), (&json!(true), &json!(false)));

    let ran = call_ok(&N8nExecuteWorkflow::new(client.clone()), run).await;
    println!("ran: {ran}");
    assert_eq!(ran["response"]["said"], "hello");

    let runs = call_ok(&N8nListExecutions::new(client.clone()), json!({"workflow_id": id})).await;
    println!("runs: {runs}");
    assert_eq!(runs["results"][0]["status"], "success");
    let input = json!({"id": runs["results"][0]["id"], "include_data": true});
    let one = call_ok(&N8nGetExecution::new(client.clone()), input).await;
    assert!(one.to_string().contains("hello"));
    let running = json!({"workflow_id": id, "status": "running"});
    assert_eq!(call_ok(&N8nListExecutions::new(client.clone()), running).await["results"], json!([]));

    let got = call_ok(&N8nGetWorkflow::new(client.clone()), json!({"id": id})).await;
    let mut changed = whole;
    changed["id"] = id.clone();
    changed["name"] = json!(format!("{path} 2"));
    changed["settings"] = got["settings"].clone();
    let updated = call_ok(&N8nUpdateWorkflow::new(client.clone()), changed).await;
    println!("updated: {updated}");
    assert_eq!((&updated["name"], &updated["active"]), (&json!(format!("{path} 2")), &json!(true)));
    let found = call_ok(&N8nListWorkflows::new(client.clone()), json!({"name": format!("{path} 2")})).await;
    assert_eq!(found["results"][0]["id"], id);

    let off = call_ok(&N8nDeactivateWorkflow::new(client.clone()), json!({"id": id})).await;
    println!("deactivated: {off}");
    assert_eq!((&off["active"], &off["was_already_inactive"]), (&json!(false), &json!(false)));
    let delete = N8nDeleteWorkflow::new(client);
    let gone = |out: Value| out["was_already_missing"].clone();
    assert_eq!(gone(call_ok(&delete, json!({"id": id})).await), false);
    assert_eq!(gone(call_ok(&delete, json!({"id": id})).await), true);
}

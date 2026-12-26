//! The gmail tools against a canned API server.

use std::sync::Arc;

use serde_json::{json, Value};

use aivyx_gmail::tools::*;
use aivyx_gmail::*;
use aivyx_tool::test_support::{call_err, call_ok, MockApi};

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<GmailClient>) {
    let api = MockApi::start(answers).await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    (api, client)
}

fn client() -> GmailClient {
    GmailClient::new(
        reqwest::Client::new(),
        OAuthConfig::new("id", "secret", "http://127.0.0.1:0/cb"),
        TokenSet {
            access_token: "x".into(),
            refresh_token: None,
            expires_at_unix_secs: i64::MAX,
            granted_scope: "scope".into(),
            token_type: "Bearer".into(),
        },
        "/tmp/unused".into(),
    )
}

#[tokio::test]
async fn the_next_page_of_messages_can_be_read() {
    let (api, client) = api(vec![(200, json!({}))]).await;
    let tool = GmailSearch::new(client);
    call_ok(&tool, json!({"q": "in:inbox", "page_token": "p2"})).await;
    assert!(api.requests()[0].target.contains("pageToken=p2"));
    let e = call_err(&tool, json!({"q": "in:inbox", "page_token": 2})).await;
    assert!(e.contains("page_token"), "{e}");
}

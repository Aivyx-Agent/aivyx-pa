//! The contacts tools against a canned API server.

use std::sync::Arc;

use serde_json::{json, Value};

use aivyx_contacts::tools::*;
use aivyx_contacts::*;
use aivyx_tool::test_support::{call_err, call_ok, MockApi};

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<ContactsClient>) {
    let api = MockApi::start(answers).await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    (api, client)
}

fn client() -> ContactsClient {
    ContactsClient::new(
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

fn dana() -> Value {
    json!({
        "resourceName": "people/c1",
        "etag": "v1",
        "metadata": {"sources": [
            {"type": "PROFILE", "id": "9"},
            {"type": "CONTACT", "id": "1", "etag": "#s1"}
        ]},
        "names": [{
            "metadata": {"primary": true, "source": {"type": "CONTACT", "id": "1"}},
            "displayName": "Dana Scully", "givenName": "Dana", "familyName": "Scully",
            "middleName": "K."
        }],
        "emailAddresses": [
            {"value": "dana@work.example", "type": "work"},
            {"value": "dana@home.example", "type": "home"}
        ],
        "organizations": [{"name": "FBI", "title": "Agent", "department": "X"}]
    })
}

#[tokio::test]
async fn a_new_first_name_keeps_the_last_name() {
    let (api, client) = api(vec![(200, dana()), (200, dana())]).await;
    call_ok(
        &ContactsUpdate::new(client),
        json!({"resource_name": "people/c1", "etag": "v1", "given_name": "Dee"}),
    )
    .await;
    let requests = api.requests();
    assert_eq!(requests[0].method, "GET");
    let sent = requests[1].json();
    assert_eq!(sent["names"][0]["givenName"], "Dee");
    assert_eq!(sent["names"][0]["familyName"], "Scully");
    assert_eq!(sent["names"][0]["middleName"], "K.");
    // Built from the parts again, not the old text.
    assert!(sent["names"][0].get("displayName").is_none());
    assert!(requests[1].target.contains("updatePersonFields=names&"), "{}", requests[1].target);
}

#[tokio::test]
async fn an_update_names_the_contact_source() {
    // Google answers 400 without `metadata.sources`.
    let (api, client) = api(vec![(200, dana()), (200, dana())]).await;
    call_ok(
        &ContactsUpdate::new(client),
        json!({"resource_name": "people/c1", "etag": "v1", "given_name": "Dee"}),
    )
    .await;
    assert_eq!(
        api.requests()[1].json()["metadata"]["sources"],
        json!([{"type": "CONTACT", "id": "1", "etag": "#s1"}])
    );
}

#[tokio::test]
async fn an_update_keeps_the_job_title_and_the_labels() {
    let (api, client) = api(vec![(200, dana()), (200, dana())]).await;
    call_ok(
        &ContactsUpdate::new(client),
        json!({
            "resource_name": "people/c1", "etag": "v1",
            "organization": "Bureau",
            "emails": ["dana@home.example", "new@x.example"]
        }),
    )
    .await;
    let sent = api.requests()[1].json();
    assert_eq!(
        sent["organizations"],
        json!([{"name": "Bureau", "title": "Agent", "department": "X"}])
    );
    assert_eq!(
        sent["emailAddresses"],
        json!([{"value": "dana@home.example", "type": "home"}, {"value": "new@x.example"}])
    );
}

#[tokio::test]
async fn a_contact_that_changed_since_it_was_read_is_not_overwritten() {
    let (api, client) = api(vec![(200, dana())]).await;
    let e = call_err(
        &ContactsUpdate::new(client),
        json!({"resource_name": "people/c1", "etag": "v0", "given_name": "Dee"}),
    )
    .await;
    assert!(e.contains("contacts.get"), "{e}");
    assert_eq!(api.requests().len(), 1);
}

#[tokio::test]
async fn deleting_an_unknown_contact_does_not_claim_a_deletion() {
    let (_api, client) = api(vec![(404, json!({}))]).await;
    let out = call_ok(
        &ContactsDelete::new(client),
        json!({"resource_name": "people/c1", "confirm": true}),
    )
    .await;
    assert_eq!(out["deleted"], false);
    assert_eq!(out["not_found"], true);
}

#[tokio::test]
async fn the_first_search_warms_googles_cache() {
    let hit = json!({"results": [{"person": dana()}]});
    let (api, client) = api(vec![(200, json!({})), (200, hit.clone()), (200, hit)]).await;
    let tool = ContactsSearch::new(client);
    assert_eq!(call_ok(&tool, json!({"query": "dana"})).await["result_count"], 1);
    assert_eq!(call_ok(&tool, json!({"query": "dana"})).await["result_count"], 1);
    let targets: Vec<String> = api.requests().into_iter().map(|r| r.target).collect();
    assert_eq!(targets.len(), 3, "{targets:?}");
    assert!(targets[0].contains("query=&"), "{targets:?}");
    assert!(targets[1].contains("query=dana"), "{targets:?}");
}

#[tokio::test]
async fn an_empty_first_search_is_tried_again() {
    let hit = json!({"results": [{"person": dana()}]});
    let (_api, client) = api(vec![(200, json!({})), (200, json!({})), (200, hit)]).await;
    let out = call_ok(&ContactsSearch::new(client), json!({"query": "dana"})).await;
    assert_eq!(out["result_count"], 1);
}

#[tokio::test]
async fn a_resource_name_is_only_an_id() {
    let (api, client) = api(vec![]).await;
    for name in ["people/c1?x=1", "people/c1#a", "people/c1/x", "people/c1%2Fx", "people/"] {
        let e = call_err(&ContactsGet::new(client.clone()), json!({"resource_name": name})).await;
        assert!(e.contains("people/<id>"), "{e}");
    }
    assert!(api.requests().is_empty());
}

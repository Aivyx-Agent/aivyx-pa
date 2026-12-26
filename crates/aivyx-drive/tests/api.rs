//! The drive tools against a canned API server.

use std::sync::Arc;

use serde_json::{json, Value};

use aivyx_drive::tools::*;
use aivyx_drive::*;
use aivyx_tool::test_support::{call_err, call_ok, MockApi};

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<DriveClient>) {
    let api = MockApi::start(answers).await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    (api, client)
}

fn client() -> DriveClient {
    DriveClient::new(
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
async fn files_on_shared_drives_can_be_reached() {
    let ok = || (200, json!({"id": "f", "name": "n", "mimeType": "text/plain"}));
    let (api, client) = api(vec![ok(), ok(), ok(), ok(), ok(), ok(), ok(), ok()]).await;
    call_ok(&DriveSearch::new(client.clone()), json!({})).await;
    call_ok(&DriveListFolder::new(client.clone()), json!({"folder_id": "d"})).await;
    call_ok(&DriveGetMetadata::new(client.clone()), json!({"file_id": "f"})).await;
    call_ok(&DriveDownloadFile::new(client.clone()), json!({"file_id": "f"})).await;
    call_ok(&DriveCreateFolder::new(client.clone()), json!({"name": "n"})).await;
    call_ok(&DriveDeleteFile::new(client.clone()), json!({"file_id": "f"})).await;
    call_ok(
        &DriveUploadFile::new(client),
        json!({"name": "n", "mime_type": "text/plain", "content_base64": "eA=="}),
    )
    .await;
    let requests = api.requests();
    assert_eq!(requests.len(), 8);
    for r in &requests {
        assert_eq!(r.target.matches("supportsAllDrives=true").count(), 1, "{}", r.target);
    }
    for r in &requests[..2] {
        assert!(r.target.contains("includeItemsFromAllDrives=true"), "{}", r.target);
    }
    assert_eq!(requests[7].target.matches("uploadType").count(), 1);
}

#[tokio::test]
async fn all_shared_drives_are_listed() {
    // Google gives 10 unless asked.
    let (api, client) = api(vec![
        (200, json!({"drives": [{"id": "a"}], "nextPageToken": "p2"})),
        (200, json!({"drives": [{"id": "b"}]})),
    ])
    .await;
    let out = call_ok(&DriveListDrives::new(client), json!({})).await;
    assert_eq!(out["drives"].as_array().unwrap().len(), 2);
    let requests = api.requests();
    assert!(requests[0].target.contains("pageSize=100"), "{}", requests[0].target);
    assert!(requests[1].target.contains("pageToken=p2"), "{}", requests[1].target);
}

#[tokio::test]
async fn the_next_page_of_files_can_be_read() {
    let (api, client) = api(vec![(200, json!({})), (200, json!({}))]).await;
    call_ok(&DriveSearch::new(client.clone()), json!({"page_token": "p2"})).await;
    call_ok(&DriveListFolder::new(client), json!({"page_token": "p2"})).await;
    for r in api.requests() {
        assert!(r.target.contains("pageToken=p2"), "{}", r.target);
    }
}

#[tokio::test]
async fn recent_lists_say_when_there_are_more_files() {
    // Their time window moves, so a page token could not be used again.
    let page = || (200, json!({"files": [], "nextPageToken": "p"}));
    let (_api, client) = api(vec![page(), page()]).await;
    for out in [
        call_ok(&DriveRecentFiles::new(client.clone()), json!({})).await,
        call_ok(&DriveRecentChanges::new(client), json!({})).await,
    ] {
        assert_eq!(out["more_files"], true);
        assert!(out.get("next_page_token").is_none(), "{out}");
    }
}

#[tokio::test]
async fn recent_files_of_a_shared_drive_do_not_ask_for_an_owner() {
    // A file on a shared drive has no owner, so nothing was ever found.
    let (api, client) = api(vec![(200, json!({}))]).await;
    call_ok(&DriveRecentFiles::new(client), json!({"drive_id": "d"})).await;
    let target = &api.requests()[0].target;
    assert!(!target.contains("owners+and") && !target.contains("in+owners"), "{target}");
}

#[tokio::test]
async fn a_folder_walk_reads_all_pages_and_says_when_it_stopped() {
    let (api, client) = api(vec![
        (200, json!({"files": [{"id": "a"}], "nextPageToken": "p2"})),
        (200, json!({"files": [{"id": "b"}]})),
        (200, json!({})),
        (200, json!({})),
        (200, json!({"files": []})),
        (200, json!({"files": [{"id": "a"}, {"id": "b"}]})),
        (200, json!({"files": []})),
    ])
    .await;
    let tool = DriveRecentChanges::new(client);
    let mut input = json!({"parent_folder_id": "r", "recursive": true});
    let out = call_ok(&tool, input.clone()).await;
    assert_eq!(out["folders_left_out"], false, "{out}");
    let requests = api.requests();
    assert!(requests[1].target.contains("pageToken=p2"), "{}", requests[1].target);
    assert!(requests[4].target.contains("%27b%27+in+parents"), "{}", requests[4].target);
    input["recursive_max_folders"] = json!(2);
    let out = call_ok(&tool, input).await;
    assert_eq!(out["folders_left_out"], true, "{out}");
}

#[tokio::test]
async fn several_kinds_of_activity_are_any_of_them() {
    let (api, client) = api(vec![(200, json!({"nextPageToken": "p"}))]).await;
    let out = call_ok(
        &DriveRecentActivity::new(client),
        json!({"action_type_filter": ["edit", "create"]}),
    )
    .await;
    let filter = api.requests()[0].json()["filter"].as_str().unwrap().to_string();
    assert!(filter.ends_with("detail.action_detail_case:(EDIT CREATE)"), "{filter}");
    assert_eq!(out["more_activities"], true);
}

#[tokio::test]
async fn activity_by_e_mail_is_refused_not_empty() {
    // Google gives `people/<number>`, never an address.
    let (api, client) = api(vec![]).await;
    let e = call_err(
        &DriveRecentActivity::new(client),
        json!({"actor_email_filter": "ann@x.example"}),
    )
    .await;
    assert!(e.contains("people/"), "{e}");
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn your_own_activity_is_marked() {
    let act = |me: bool| {
        json!({
            "timestamp": "2026-06-04T10:00:00Z", "primaryActionDetail": {"edit": {}},
            "actors": [{"user": {"knownUser": {"personName": "people/1", "isCurrentUser": me}}}]
        })
    };
    let (_api, client) = api(vec![(200, json!({"activities": [act(true), act(false)]}))]).await;
    let out = call_ok(&DriveRecentActivity::new(client), json!({})).await;
    assert_eq!(out["activities"][0]["actor_is_you"], true);
    assert_eq!(out["activities"][1]["actor_is_you"], false);
}

#[tokio::test]
async fn a_text_file_comes_as_text() {
    let meta = json!({"id": "f", "name": "n", "mimeType": "text/plain"});
    let api = MockApi::start_raw(vec![
        (200, meta.to_string().into_bytes()),
        (200, "hello Zoë".into()),
    ])
    .await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    let out = call_ok(&DriveDownloadFile::new(client), json!({"file_id": "f"})).await;
    assert_eq!(out["content_text"], "hello Zoë");
    assert_eq!(out["content_base64"], Value::Null);
}

#[tokio::test]
async fn a_google_document_comes_as_text() {
    let meta = json!({"id": "f", "mimeType": "application/vnd.google-apps.document"});
    let api = MockApi::start_raw(vec![
        (200, meta.to_string().into_bytes()),
        (200, "# Plan".into()),
    ])
    .await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    let out = call_ok(&DriveDownloadFile::new(client), json!({"file_id": "f"})).await;
    assert_eq!(out["content_text"], "# Plan");
    assert_eq!(out["exported_as"], "text/markdown");
}

#[tokio::test]
async fn text_can_be_uploaded_as_text() {
    let (api, client) = api(vec![(200, json!({"id": "f"}))]).await;
    let tool = DriveUploadFile::new(client);
    let mut input = json!({"name": "n", "mime_type": "text/plain", "content_text": "hello Zoë"});
    call_ok(&tool, input.clone()).await;
    assert!(api.requests()[0].body.contains("hello Zoë"));
    input["content_base64"] = json!("eA==");
    let e = call_err(&tool, input).await;
    assert!(e.contains("content_text") && e.contains("content_base64"), "{e}");
}

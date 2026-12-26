//! The Notion tools against a canned server.

use std::sync::Arc;

use aivyx_notion::tools::*;
use aivyx_notion::{NotionClient, NotionConfig};
use aivyx_tool::test_support::{call_err, call_ok, MockApi};
use serde_json::{json, Value};

const ID: &str = "0123456789abcdef0123456789abcdef";
const DASHED: &str = "01234567-89ab-cdef-0123-456789abcdef";

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<NotionClient>) {
    let api = MockApi::start(answers).await;
    let client = NotionClient::new(aivyx_notion::http_client(), NotionConfig::new(" ntn_x\n"))
        .with_api_base_url(&api.url);
    (api, Arc::new(client))
}

fn text(content: &str) -> Value {
    json!([{"plain_text": content}])
}

fn paragraph(id: &str, content: &str, children: bool) -> Value {
    json!({"id": id, "type": "paragraph", "has_children": children, "paragraph": {"rich_text": text(content)}})
}

fn list(results: Vec<Value>, next: Option<&str>) -> Value {
    json!({"results": results, "has_more": next.is_some(), "next_cursor": next})
}

fn page() -> Value {
    json!({"object": "page", "id": DASHED, "properties": {}, "archived": false})
}

fn targets(api: &MockApi) -> Vec<String> {
    api.requests().iter().map(|r| format!("{} {}", r.method, r.target)).collect()
}

#[tokio::test]
async fn a_long_page_is_read_to_the_end() {
    let (api, client) = api(vec![
        (200, page()),
        (200, list(vec![paragraph("a", "one", false)], Some("next page"))),
        (200, list(vec![paragraph("b", "two", false)], None)),
    ])
    .await;
    let out = call_ok(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    assert_eq!(out["blocks"].as_array().unwrap().len(), 2);
    assert_eq!(out["next_cursor"], Value::Null);
    assert!(targets(&api)[2].contains("start_cursor=next+page"), "{:?}", targets(&api));
}

#[tokio::test]
async fn a_very_long_page_says_where_it_goes_on() {
    let full = |n: usize| {
        let blocks = (0..100).map(|i| paragraph(&format!("{n}-{i}"), "x", false)).collect();
        (200, list(blocks, Some("more")))
    };
    let mut answers = vec![(200, page())];
    answers.extend((0..5).map(full));
    answers.extend([(200, page()), (200, list(vec![paragraph("z", "end", false)], None))]);
    let (api, client) = api(answers).await;
    let tool = NotionGetPage::new(client);
    let out = call_ok(&tool, json!({"page_id": ID})).await;
    assert_eq!(out["blocks"].as_array().unwrap().len(), 500);
    assert_eq!(out["next_cursor"], "more");
    let rest = call_ok(&tool, json!({"page_id": ID, "start_cursor": "more"})).await;
    assert_eq!(rest["blocks"][0]["plain_text"], "end");
    assert!(targets(&api).last().unwrap().contains("start_cursor=more"));
}

#[tokio::test]
async fn blocks_inside_blocks_are_read_too() {
    let sub = json!({"id": "s", "type": "child_page", "has_children": true, "child_page": {"title": "Sub"}});
    let (api, client) = api(vec![
        (200, page()),
        (200, list(vec![paragraph("a", "outer", true), sub], None)),
        (200, list(vec![paragraph("b", "inner", false)], None)),
    ])
    .await;
    let out = call_ok(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    assert_eq!(out["blocks"][0]["children"][0]["plain_text"], "inner");
    assert_eq!(out["blocks"][1]["plain_text"], "Sub", "a page inside has its own id to read");
    assert_eq!(api.requests().len(), 3);
}

#[tokio::test]
async fn the_id_of_a_block_reads_the_block() {
    let not_a_page = json!({"object": "error", "status": 404, "code": "object_not_found", "message": "x"});
    let (api, client) = api(vec![
        (404, not_a_page),
        (200, paragraph(DASHED, "outer", true)),
        (200, list(vec![paragraph("b", "inner", false)], None)),
    ])
    .await;
    let out = call_ok(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    assert_eq!(out["blocks"][0]["plain_text"], "inner");
    assert_eq!(targets(&api)[1], format!("GET /blocks/{DASHED}"));
}

#[tokio::test]
async fn a_page_nobody_shared_still_says_so() {
    let missing = || (404, json!({"code": "object_not_found", "message": "Could not find page"}));
    let (_api, client) = api(vec![missing(), missing()]).await;
    let e = call_err(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    assert!(e.contains("Share"), "{e}");
}

#[tokio::test]
async fn block_content_of_every_kind_is_shown() {
    let block = |kind: &str, content: Value| json!({"id": "x", "type": kind, "has_children": false, kind: content});
    let (_api, client) = api(vec![
        (200, page()),
        (200, list(vec![
            block("to_do", json!({"rich_text": text("milk"), "checked": true})),
            block("to_do", json!({"rich_text": text("eggs"), "checked": false})),
            block("table_row", json!({"cells": [text("a"), [], text("c")]})),
            block("bookmark", json!({"url": "https://a.example", "caption": []})),
            block("image", json!({"type": "external", "external": {"url": "https://i.example"}, "caption": text("cat")})),
            block("equation", json!({"expression": "e=mc^2"})),
            block("child_database", json!({"title": "Tasks"})),
            block("heading_4", json!({"rich_text": text("small")})),
        ], None)),
    ])
    .await;
    let out = call_ok(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    let b = &out["blocks"];
    assert_eq!((&b[0]["checked"], &b[1]["checked"]), (&json!(true), &json!(false)));
    assert_eq!(b[2]["cells"], json!(["a", "", "c"]));
    assert_eq!(b[3]["url"], "https://a.example");
    assert_eq!((&b[4]["url"], &b[4]["plain_text"]), (&json!("https://i.example"), &json!("cat")));
    assert_eq!(b[5]["plain_text"], "e=mc^2");
    assert_eq!(b[6]["plain_text"], "Tasks");
    assert_eq!(b[7]["plain_text"], "small");
}

#[tokio::test]
async fn property_values_of_every_kind_are_shown() {
    let p = |kind: &str, value: Value| json!({"type": kind, kind: value});
    let mut related = p("relation", json!([{"id": "r1"}]));
    related["has_more"] = json!(true);
    let mut with = page();
    with["properties"] = json!({
        "Sum": p("formula", json!({"type": "number", "number": 16})),
        "Text": p("formula", json!({"type": "string", "string": "ok"})),
        "When": p("formula", json!({"type": "date", "date": {"start": "2026-01-02", "end": null}})),
        "Total": p("rollup", json!({"type": "number", "number": 3, "function": "sum"})),
        "All": p("rollup", json!({"type": "array", "array": [p("title", text("A")), p("number", json!(2))]})),
        "Related": related,
        "Files": p("files", json!([{"name": "a.pdf", "type": "external", "external": {"url": "https://f"}}])),
        "Made": p("created_time", json!("2026-01-01T00:00:00Z")),
        "By": p("created_by", json!({"id": "u1", "name": "Ann"})),
        "Nr": p("unique_id", json!({"prefix": "T", "number": 7})),
        "Bare": p("unique_id", json!({"prefix": null, "number": 8})),
        "Trip": p("date", json!({"start": "2026-05-01", "end": "2026-05-09"})),
        "Who": p("people", json!([{"id": "u2", "name": null}])),
        "New": p("something_new", json!({"a": 1})),
    });
    let (_api, client) = api(vec![(200, with), (200, list(vec![], None))]).await;
    let out = call_ok(&NotionGetPage::new(client), json!({"page_id": ID})).await;
    let p = &out["properties"];
    assert_eq!((&p["Sum"], &p["Text"], &p["When"]), (&json!(16), &json!("ok"), &json!("2026-01-02")));
    assert_eq!((&p["Total"], &p["All"]), (&json!(3), &json!(["A", 2])));
    assert_eq!(p["Related"], json!({"ids": ["r1"], "has_more": true}));
    assert_eq!(p["Files"], json!([{"name": "a.pdf", "url": "https://f"}]));
    assert_eq!((&p["Made"], &p["By"]), (&json!("2026-01-01T00:00:00Z"), &json!("Ann")));
    assert_eq!((&p["Nr"], &p["Bare"]), (&json!("T-7"), &json!("8")));
    assert_eq!(p["Trip"], json!({"start": "2026-05-01", "end": "2026-05-09"}));
    assert_eq!(p["Who"], json!(["u2"]));
    assert_eq!(p["New"], json!({"a": 1}), "an unknown kind must not look empty");
}

#[tokio::test]
async fn many_blocks_are_added_in_parts() {
    let added = |n: usize| (200, list((0..n).map(|i| json!({"id": i})).collect(), None));
    let (api, client) = api(vec![added(100), added(50)]).await;
    let blocks: Vec<Value> = (0..150).map(|i| json!({"type": "divider", "divider": {}, "n": i})).collect();
    let out = call_ok(&NotionAppendBlocks::new(client), json!({"page_id": ID, "blocks": blocks})).await;
    assert_eq!(out["count"], 150);
    let seen = api.requests();
    assert_eq!(seen[0].json()["children"].as_array().unwrap().len(), 100);
    assert_eq!(seen[1].json()["children"][0]["n"], 100);
}

#[tokio::test]
async fn a_half_finished_append_says_how_far_it_came() {
    let first = list((0..100).map(|i| json!({"id": i})).collect(), None);
    let (_api, client) = api(vec![(200, first), (400, json!({"message": "bad block"}))]).await;
    let blocks: Vec<Value> = (0..150).map(|_| json!({"type": "divider"})).collect();
    let e = call_err(&NotionAppendBlocks::new(client), json!({"page_id": ID, "blocks": blocks})).await;
    assert!(e.contains("first 100 of 150") && e.contains("bad block"), "{e}");
}

#[tokio::test]
async fn a_long_new_page_is_created_whole() {
    let blocks: Vec<Value> = (0..130).map(|i| json!({"type": "divider", "n": i})).collect();
    let input = json!({"parent": {"page_id": ID}, "properties": {}, "children": blocks});
    let (seen, client) = api(vec![(200, page()), (200, list(vec![json!({"id": 1})], None))]).await;
    call_ok(&NotionCreatePage::new(client), input.clone()).await;
    let seen = seen.requests();
    assert_eq!(seen[0].json()["children"].as_array().unwrap().len(), 100);
    assert_eq!(seen[1].target, format!("/blocks/{DASHED}/children"));
    assert_eq!(seen[1].json()["children"][0]["n"], 100);

    let (_api, client) = api(vec![(200, page()), (400, json!({"message": "bad block"}))]).await;
    let e = call_err(&NotionCreatePage::new(client), input).await;
    assert!(e.contains(DASHED) && e.contains("was created"), "{e}");
}

#[tokio::test]
async fn an_archived_page_is_left_alone() {
    for field in ["archived", "in_trash"] {
        let mut gone = page();
        gone[field] = json!(true);
        let (api, client) = api(vec![(200, gone)]).await;
        let out = call_ok(&NotionArchivePage::new(client), json!({"page_id": ID})).await;
        assert_eq!(out["was_already_archived"], true);
        // Notion refuses to change a page in the trash, even like this.
        assert_eq!(api.requests().len(), 1);
    }
}

#[tokio::test]
async fn links_and_ids_are_understood_and_nothing_else() {
    let link = format!("https://www.notion.so/team/My-Page-{ID}?pvs=4#abc");
    let (api, client) = api(vec![(200, page()), (200, page())]).await;
    let update = NotionUpdatePageProperties::new(client.clone());
    let change = |id: &str| json!({"page_id": id, "properties": {"A": {}}});
    call_ok(&update, change(&link)).await;
    call_ok(&update, change(DASHED)).await;
    assert_eq!(targets(&api), [format!("PATCH /pages/{DASHED}"), format!("PATCH /pages/{DASHED}")]);

    for id in ["../users/me", "My Page", "abc", &format!("{ID}/children")] {
        call_err(&update, change(id)).await;
        call_err(&NotionGetPage::new(client.clone()), json!({"page_id": id})).await;
        call_err(&NotionArchivePage::new(client.clone()), json!({"page_id": id})).await;
        call_err(&NotionListDatabase::new(client.clone()), json!({"database_id": id})).await;
        call_err(&NotionAppendBlocks::new(client.clone()), json!({"page_id": id, "blocks": [{}]})).await;
        let new = json!({"parent": {"page_id": id}, "properties": {}});
        call_err(&NotionCreatePage::new(client.clone()), new).await;
    }
    assert_eq!(api.requests().len(), 2);
}

#[tokio::test]
async fn a_database_shows_what_its_columns_take() {
    let schema = json!({"object": "database", "properties": {
        "Name": {"type": "title", "title": {}},
        "State": {"type": "status", "status": {"options": [{"name": "Open"}, {"name": "Done"}]}},
    }});
    let (api, client) = api(vec![(200, list(vec![], Some("c"))), (200, schema), (200, list(vec![], None))]).await;
    let tool = NotionListDatabase::new(client);
    let out = call_ok(&tool, json!({"database_id": ID})).await;
    assert_eq!(out["schema"]["Name"], json!({"type": "title"}));
    assert_eq!(out["schema"]["State"], json!({"type": "status", "options": ["Open", "Done"]}));
    // Once is enough: not again for the next page.
    let more = call_ok(&tool, json!({"database_id": ID, "start_cursor": "c"})).await;
    assert!(more.get("schema").is_none());
    assert_eq!(api.requests().len(), 3);
}

/// Answers the first request with `status` and `Retry-After: 1`.
async fn busy_once(status: u16) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut first = true;
        while let Ok((mut s, _)) = listener.accept().await {
            let _ = s.read(&mut [0; 4096]).await;
            let status = if std::mem::take(&mut first) { status } else { 200 };
            let body = r#"{"results":[]}"#;
            let head = format!("HTTP/1.1 {status} X\r\nRetry-After: 1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = s.write_all(head.as_bytes()).await;
        }
    });
    url
}

#[tokio::test]
async fn a_busy_notion_is_asked_again() {
    for status in [429, 529] {
        let url = busy_once(status).await;
        let client = NotionClient::new(aivyx_notion::http_client(), NotionConfig::new("x")).with_api_base_url(&url);
        let start = std::time::Instant::now();
        call_ok(&NotionSearch::new(Arc::new(client)), json!({"q": "a"})).await;
        assert!(start.elapsed().as_millis() >= 1000, "not before the time Notion gave");
    }
    // Other failures of a write may have happened: not repeated.
    let url = busy_once(500).await;
    let client = NotionClient::new(aivyx_notion::http_client(), NotionConfig::new("x")).with_api_base_url(&url);
    call_err(&NotionSearch::new(Arc::new(client)), json!({"q": "a"})).await;
}

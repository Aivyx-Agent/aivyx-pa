//! The calendar tools against a canned API server.

use std::sync::Arc;

use serde_json::{json, Value};

use aivyx_calendar::tools::*;
use aivyx_calendar::*;
use aivyx_tool::test_support::{call_err, call_ok, MockApi};

async fn api(answers: Vec<(u16, Value)>) -> (MockApi, Arc<CalendarClient>) {
    let api = MockApi::start(answers).await;
    let client = Arc::new(client().with_api_base_url(&api.url));
    (api, client)
}

fn client() -> CalendarClient {
    CalendarClient::new(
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
async fn an_all_day_event_is_sent_as_dates() {
    let (api, client) = api(vec![(200, json!({"id": "e"}))]).await;
    call_ok(
        &CalendarCreateEvent::new(client),
        json!({"summary": "Holiday", "start": "2026-06-10", "end": "2026-06-11"}),
    )
    .await;
    let sent = api.requests()[0].json();
    assert_eq!(sent["start"], json!({"date": "2026-06-10"}));
    assert_eq!(sent["end"], json!({"date": "2026-06-11"}));
}

#[tokio::test]
async fn a_time_google_would_refuse_is_explained_first() {
    let (api, client) = api(vec![]).await;
    let tool = CalendarCreateEvent::new(client.clone());
    for (start, want) in [
        ("June 10", "RFC 3339"),
        ("2026-06-10T09:00:00", "time_zone"),
        ("2026-06-10", "both"),
    ] {
        let e = call_err(
            &tool,
            json!({"summary": "x", "start": start, "end": "2026-06-10T10:00:00Z"}),
        )
        .await;
        assert!(e.contains(want), "{start}: {e}");
    }
    let e = call_err(&CalendarListEvents::new(client), json!({"time_min": "2026-06-10"})).await;
    assert!(e.contains("RFC 3339"), "{e}");
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn moving_an_all_day_event_to_a_time_clears_the_date() {
    let (api, client) = api(vec![(200, json!({"id": "e"})), (200, json!({"id": "e"}))]).await;
    let tool = CalendarUpdateEvent::new(client);
    call_ok(
        &tool,
        json!({"event_id": "e", "start": "2026-06-10T09:00:00Z", "end": "2026-06-10T10:00:00Z"}),
    )
    .await;
    call_ok(&tool, json!({"event_id": "e", "start": "2026-06-10", "end": "2026-06-11"})).await;
    let requests = api.requests();
    assert_eq!(
        requests[0].json()["start"],
        json!({"dateTime": "2026-06-10T09:00:00Z", "date": null})
    );
    assert_eq!(
        requests[1].json()["start"],
        json!({"date": "2026-06-10", "dateTime": null, "timeZone": null})
    );
}

#[tokio::test]
async fn a_time_zone_alone_changes_nothing_and_says_so() {
    let (api, client) = api(vec![(200, json!({"id": "e"}))]).await;
    let e = call_err(
        &CalendarUpdateEvent::new(client),
        json!({"event_id": "e", "time_zone": "Europe/Oslo"}),
    )
    .await;
    assert!(e.contains("start"), "{e}");
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn adding_a_guest_keeps_the_answers_of_the_others() {
    let event = json!({"id": "e", "attendees": [
        {"email": "Ann@x.example", "responseStatus": "accepted", "optional": true},
        {"email": "bob@x.example", "responseStatus": "declined"}
    ]});
    let (api, client) = api(vec![(200, event.clone()), (200, event)]).await;
    call_ok(
        &CalendarUpdateEvent::new(client),
        json!({"event_id": "e", "attendees": ["ann@x.example", "cy@x.example"]}),
    )
    .await;
    let requests = api.requests();
    assert_eq!(requests[0].method, "GET");
    assert_eq!(
        requests[1].json()["attendees"],
        json!([
            {"email": "Ann@x.example", "responseStatus": "accepted", "optional": true},
            {"email": "cy@x.example"}
        ])
    );
}

#[tokio::test]
async fn the_next_page_of_events_can_be_read() {
    let (api, client) = api(vec![(200, json!({"items": []}))]).await;
    call_ok(&CalendarListEvents::new(client), json!({"page_token": "p2"})).await;
    assert!(api.requests()[0].target.contains("pageToken=p2"));
}

#[tokio::test]
async fn all_calendars_are_asked_for() {
    let (api, client) = api(vec![(200, json!({"items": []})), (200, json!({"items": []}))]).await;
    call_ok(&CalendarListCalendars::new(client.clone()), json!({})).await;
    client.writable_calendar_ids().await.unwrap();
    for r in api.requests() {
        assert!(r.target.contains("maxResults=250"), "{}", r.target);
    }
}

#[tokio::test]
async fn upcoming_says_when_there_are_more_events() {
    let event = |id: &str| json!({"id": id, "summary": id, "start": {"date": "2026-06-10"}});
    let (_api, client) = api(vec![
        (200, json!({"items": [event("a")], "nextPageToken": "p"})),
        (200, json!({"items": [event("a"), event("b")]})),
        (200, json!({"items": [event("a")]})),
    ])
    .await;
    let tool = CalendarUpcoming::new(client);
    assert_eq!(call_ok(&tool, json!({})).await["more_events"], true);
    assert_eq!(call_ok(&tool, json!({"max_results": 1})).await["more_events"], true);
    assert_eq!(call_ok(&tool, json!({})).await["more_events"], false);
}

#[tokio::test]
async fn two_events_of_one_calendar_are_never_merged() {
    let event = |id: &str| {
        json!({"id": id, "summary": "Interview", "start": {"dateTime": "2026-06-10T09:00:00Z"}})
    };
    let page = || (200, json!({"items": [event("a"), event("b")]}));
    let (_api, client) = api(vec![page(), page()]).await;
    let tool = CalendarUpcoming::new(client);
    for fuzzy in [true, false] {
        let out = call_ok(&tool, json!({"fuzzy_dedup": fuzzy})).await;
        assert_eq!(out["events"].as_array().unwrap().len(), 2, "fuzzy {fuzzy}: {out}");
    }
}

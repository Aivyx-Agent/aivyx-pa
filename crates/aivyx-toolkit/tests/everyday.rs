//! The toolkit the way an agent uses it: through the tools, with the inputs
//! models really send.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use aivyx_core::egress::EgressPolicy;
use aivyx_tool::test_support::{call_err, call_ok, MockApi};
use aivyx_toolkit::budget_store::BudgetStore;
use aivyx_toolkit::health_polling::{run_polling_tick, Prober};
use aivyx_toolkit::health_store::HealthStore;
use aivyx_toolkit::task_store::TaskStore;
use aivyx_toolkit::tools::*;
use chrono::{Local, NaiveDate, Utc};
use serde_json::{json, Value};

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aivyx-toolkit-everyday-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn budget(path: PathBuf) -> Arc<BudgetStore> {
    Arc::new(BudgetStore::open(path).await.unwrap())
}

/// Makes saving to `path` fail: a folder stands where the new file is prepared.
fn block_saving(path: &Path) {
    std::fs::create_dir_all(format!("{}.tmp", path.display())).unwrap();
}

// ---- starting -----------------------------------------------------------

#[test]
fn the_toolkit_starts_without_a_settings_file() {
    let f = Folder::new();
    let config = aivyx_toolkit::config::load_config(&f.at("config.toml")).unwrap();
    assert!(config.brave_search.is_none());
}

// ---- calc, convert, date ------------------------------------------------

#[tokio::test]
async fn calc_survives_deep_nesting_and_gives_clean_decimals() {
    let calc = CalcEval::new();
    for expr in ["(".repeat(200_000), "-".repeat(200_000) + "1", "2^".repeat(200_000) + "1"] {
        let err = call_err(&calc, json!({ "expr": expr })).await;
        assert!(err.contains("nested") && err.len() < 500, "{}", &err[..200.min(err.len())]);
    }
    for (expr, result) in [("0.1+0.2", 0.3), ("19.99*3", 59.97), ("1/3", 0.333333333333333)] {
        assert_eq!(call_ok(&calc, json!({ "expr": expr })).await["result"], result, "{expr}");
    }
    assert_eq!(call_ok(&calc, json!({"expr": "2^53"})).await["result"], 9007199254740992.0);
}

#[tokio::test]
async fn convert_gives_clean_decimals() {
    let out = call_ok(&ConvertUnits::new(), json!({"value": 3, "from": "ft", "to": "m"})).await;
    assert_eq!(out["result"], 0.9144);
}

#[tokio::test]
async fn a_date_far_out_of_range_is_an_error_not_a_crash() {
    let err = call_err(&DateAdd::new(), json!({"days": 1e300})).await;
    assert!(err.contains("out of range"), "{err}");
}

// ---- budget -------------------------------------------------------------

#[tokio::test]
async fn a_budget_entry_can_be_found_again_and_corrected() {
    let f = Folder::new();
    let store = budget(f.at("budget.json")).await;
    let record = BudgetRecord::new(Arc::clone(&store));
    call_ok(&record, json!({"amount": 12, "category": "Food", "note": "lunch"})).await;
    call_ok(&record, json!({"amount": 5, "category": "fuel", "date": "2026-01-15"})).await;
    let list = BudgetListTool::new(Arc::clone(&store));

    let out = call_ok(&list, json!({"period": "all_time", "category": "FOOD "})).await;
    assert_eq!(out["entry_count"], 1);
    let entry = &out["entries"][0];
    assert_eq!((&entry["note"], &entry["amount"]), (&json!("lunch"), &json!(12.0)));
    let id = entry["id"].as_str().unwrap();
    call_ok(&BudgetUpdate::new(Arc::clone(&store)), json!({"id": id, "amount": 15})).await;

    // Newest first, and only as many as asked for.
    let out = call_ok(&list, json!({"period": "all_time", "limit": 1.0})).await;
    assert_eq!(out["entry_count"], 2);
    assert_eq!(out["entries"].as_array().unwrap().len(), 1);
    assert_eq!(out["entries"][0]["amount"], 15.0);
}

#[tokio::test]
async fn an_expense_can_be_recorded_for_the_day_it_was() {
    let f = Folder::new();
    let store = budget(f.at("budget.json")).await;
    let record = BudgetRecord::new(Arc::clone(&store));
    let out = call_ok(&record, json!({"amount": 5, "category": "fuel", "date": "2026-01-15"})).await;
    let at = chrono::DateTime::parse_from_rfc3339(out["recorded_at"].as_str().unwrap()).unwrap();
    let day = at.with_timezone(&Local).date_naive();
    assert_eq!(day, NaiveDate::from_ymd_opt(2026, 1, 15).unwrap());
    // It can be moved to another day too.
    let update = BudgetUpdate::new(Arc::clone(&store));
    let out = call_ok(&update, json!({"id": out["id"], "date": "2026-01-16"})).await;
    assert!(out["recorded_at"].as_str().unwrap().contains("2026-01-1"), "{out}");
    let err = call_err(&record, json!({"amount": 5, "category": "x", "date": "soon"})).await;
    assert!(err.contains("`date`"), "{err}");
}

#[tokio::test]
async fn budget_totals_have_no_stray_decimals_and_trends_match_any_case() {
    let f = Folder::new();
    let store = budget(f.at("budget.json")).await;
    let record = BudgetRecord::new(Arc::clone(&store));
    for amount in [0.1, 0.2] {
        call_ok(&record, json!({"amount": amount, "category": "food"})).await;
    }
    let out = call_ok(&BudgetSummaryTool::new(Arc::clone(&store)), json!({})).await;
    assert_eq!(out["total"], 0.3);
    assert_eq!(out["by_category"][0]["total"], 0.3);
    let trend = BudgetTrendTool::new(store);
    let out = call_ok(&trend, json!({"months_back": 1.0, "category": "Food"})).await;
    assert_eq!(out["months"][0]["entry_count"], 2, "{out}");
    assert_eq!(out["months"][0]["total"], 0.3);
}

#[tokio::test]
async fn a_change_that_could_not_be_saved_did_not_happen() {
    let f = Folder::new();
    let path = f.at("budget.json");
    let store = budget(path.clone()).await;
    let kept = store.record(1.0, "food".into(), None).await.unwrap();
    block_saving(&path);
    assert!(store.record(2.0, "fuel".into(), None).await.is_err());
    assert!(store.update(&kept.id, Some(9.0), None, None, None).await.is_err());
    assert!(store.delete(&kept.id).await.is_err());
    let out = call_ok(&BudgetListTool::new(store), json!({"period": "all_time"})).await;
    assert_eq!(out["entry_count"], 1);
    assert_eq!(out["entries"][0]["amount"], 1.0);

    let path = f.at("tasks.json");
    let tasks = TaskStore::open(path.clone()).await.unwrap();
    let task = tasks.create("one".into(), None, None).await.unwrap();
    block_saving(&path);
    assert!(tasks.create("two".into(), None, None).await.is_err());
    assert!(tasks.complete(&task.id, None).await.is_err());
    assert!(tasks.delete(&task.id).await.is_err());
    let (open, total) = tasks.list(None, 10).await;
    assert_eq!((total, open[0].completed_at), (1, None));

    let path = f.at("health.json");
    let health = HealthStore::open(path.clone()).await.unwrap();
    block_saving(&path);
    assert!(health.add_watcher("a".into(), "https://a.example/".into(), 60, 200).await.is_err());
    assert!(health.list_watchers().await.is_empty());
}

// ---- tasks --------------------------------------------------------------

#[tokio::test]
async fn tasks_take_plain_dates_and_the_next_due_comes_first() {
    let f = Folder::new();
    let store = Arc::new(TaskStore::open(f.at("tasks.json")).await.unwrap());
    let create = TaskCreate::new(Arc::clone(&store));
    call_ok(&create, json!({"title": "whenever"})).await;
    call_ok(&create, json!({"title": "later", "due_date": "2027-03-01T09:30"})).await;
    let out = call_ok(&create, json!({"title": "soon", "due_date": "2027-02-01"})).await;
    let due = chrono::DateTime::parse_from_rfc3339(out["due_date"].as_str().unwrap()).unwrap();
    assert_eq!(due.with_timezone(&Local).date_naive(), NaiveDate::from_ymd_opt(2027, 2, 1).unwrap());

    let list = TaskList::new(Arc::clone(&store));
    let titles = |out: &Value| -> Vec<String> {
        let tasks = out["tasks"].as_array().unwrap().iter();
        tasks.map(|t| t["title"].as_str().unwrap().to_string()).collect()
    };
    let out = call_ok(&list, json!({})).await;
    assert_eq!(titles(&out), ["soon", "later", "whenever"]);
    let out = call_ok(&list, json!({"limit": 1.0})).await;
    assert_eq!((titles(&out), &out["total_count"]), (vec!["soon".to_string()], &json!(3)));
}

#[tokio::test]
async fn completing_a_task_twice_keeps_when_it_was_done() {
    let f = Folder::new();
    let store = TaskStore::open(f.at("tasks.json")).await.unwrap();
    let id = store.create("x".into(), None, None).await.unwrap().id;
    let first = store.complete(&id, Some("done".into())).await.unwrap();
    let again = store.complete(&id, None).await.unwrap();
    assert_eq!(first, again);
}

// ---- health checks ------------------------------------------------------

/// A server that answers each request with the next of `answers`, whole.
async fn server(answers: Vec<String>) -> (String, Arc<AtomicU64>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let n = count.fetch_add(1, Ordering::SeqCst) as usize;
            let answer = answers[n.min(answers.len() - 1)].clone();
            tokio::spawn(async move {
                let _ = socket.read(&mut [0u8; 4096]).await;
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    (address, hits)
}

fn answer(status: &str, more: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{more}Content-Length: 0\r\nConnection: close\r\n\r\n")
}

#[tokio::test]
async fn a_watched_page_cannot_lead_to_a_private_address() {
    let f = Folder::new();
    let (inside, inside_hits) = server(vec![answer("200 OK", "")]).await;
    let (outside, _) = server(vec![answer("302 Found", &format!("Location: {inside}\r\n"))]).await;
    let store = HealthStore::open(f.at("health.json")).await.unwrap();
    // Added while it was allowed; the address itself is refused now as well.
    store.add_watcher("a".into(), inside.clone(), 60, 200).await.unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let guarded = Prober::new(EgressPolicy::default()).unwrap();
    run_polling_tick(&store, &guarded, Utc::now(), &tx, &None).await;
    assert_eq!(inside_hits.load(Ordering::SeqCst), 0);
    assert!(!store.list_watchers().await[0].1.last_ok);

    // Only this host is allowed: its redirect elsewhere isn't followed.
    let elsewhere = outside.replace("127.0.0.1", "localhost");
    let one_host = Prober::new(EgressPolicy::new(false, vec!["localhost".into()])).unwrap();
    let mut watcher = store.list_watchers().await[0].0.clone();
    watcher.url = elsewhere;
    assert!(!one_host.probe(&watcher).await.ok);
    assert_eq!(inside_hits.load(Ordering::SeqCst), 0);
    // With no such limit it is, and the page it leads to counts.
    let open = Prober::new(EgressPolicy::permissive()).unwrap();
    assert!(open.probe(&watcher).await.ok);
    // Someone who expects the redirect itself gets that.
    watcher.expect_status = 302;
    assert!(open.probe(&watcher).await.ok);
}

#[tokio::test]
async fn a_server_at_home_can_be_watched_when_private_addresses_are_allowed() {
    let f = Folder::new();
    let store = Arc::new(HealthStore::open(f.at("health.json")).await.unwrap());
    let input = json!({"name": "nas", "url": "http://192.168.1.10/", "interval_secs": 300.0});
    let guarded = HealthCheckAdd::new(Arc::clone(&store), EgressPolicy::default());
    let err = call_err(&guarded, input.clone()).await;
    assert!(err.contains("allow_private_egress"), "{err}");
    let allowed = HealthCheckAdd::new(Arc::clone(&store), EgressPolicy::permissive());
    assert_eq!(call_ok(&allowed, input).await["interval_secs"], 300);
    // Not looked at yet isn't down.
    let out = call_ok(&HealthCheckList::new(store), json!({})).await;
    assert_eq!(out["watchers"][0]["last_ok"], Value::Null, "{out}");
}

#[tokio::test]
async fn slow_pages_are_checked_side_by_side_and_a_removed_one_stays_removed() {
    let f = Folder::new();
    let store = Arc::new(HealthStore::open(f.at("health.json")).await.unwrap());
    for i in 0..3 {
        // Accepts and never answers.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        store.add_watcher(format!("w{i}"), url, 60, 200).await.unwrap();
        tokio::spawn(async move {
            let mut open = Vec::new();
            loop {
                open.push(listener.accept().await);
            }
        });
    }
    let started = std::time::Instant::now();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let prober = Prober::new(EgressPolicy::permissive()).unwrap();
    let polling = {
        let store = Arc::clone(&store);
        async move { run_polling_tick(&store, &prober, Utc::now(), &tx, &None).await }
    };
    let removing = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        store.remove_watcher("w0").await.unwrap();
    };
    tokio::join!(polling, removing);
    assert!(started.elapsed().as_secs() < 15, "{:?}", started.elapsed());
    let saved = std::fs::read_to_string(f.at("health.json")).unwrap();
    assert!(!saved.contains("w0"), "{saved}");
}

// ---- web search ---------------------------------------------------------

#[tokio::test]
async fn web_search_without_a_key_says_where_to_put_one() {
    let err = call_err(&WebSearch::new(reqwest::Client::new(), " ".into()), json!({"q": "x"})).await;
    assert!(err.contains("[brave_search]") && err.contains("config.toml"), "{err}");
}

#[tokio::test]
async fn web_search_gives_plain_text_and_short_errors() {
    let found = json!({"web": {"results": [{
        "title": "Tom &amp; Jerry", "url": "https://e.example/",
        "description": "A <strong>cat</strong> &amp; a mouse&#x27;s &quot;day&quot; if a < b"}]}});
    let api = MockApi::start(vec![(200, found), (500, json!("x".repeat(100_000)))]).await;
    let tool = WebSearch::new(reqwest::Client::new(), "key\n".into()).with_endpoint(&api.url);
    let out = call_ok(&tool, json!({"q": "x", "count": 5.0})).await;
    assert_eq!(out["results"][0]["title"], "Tom & Jerry");
    assert_eq!(out["results"][0]["description"], "A cat & a mouse's \"day\" if a < b");
    let err = call_err(&tool, json!({"q": "x"})).await;
    assert!(err.contains("500") && err.len() < 1000, "{} characters", err.len());
}

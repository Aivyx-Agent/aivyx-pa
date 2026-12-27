//! Test helpers for tool crates that talk to a web API: a canned server
//! and a way to call a tool. Only built with the `test-support` feature.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use aivyx_core::{
    AgentId, CancellationToken, MessageOrigin, NullAuditHook, SessionId, Tool, ToolContext,
    ToolOutcome, TurnId,
};

/// One request a [`MockApi`] got.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path and query, as sent.
    pub target: String,
    pub body: String,
}

impl Request {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// A local HTTP server that gives the canned answers in order, and
/// 500 when they have run out.
pub struct MockApi {
    pub url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl MockApi {
    pub async fn start(answers: Vec<(u16, Value)>) -> Self {
        let raw = answers
            .into_iter()
            .map(|(status, body)| (status, body.to_string().into_bytes()))
            .collect();
        Self::start_raw(raw).await
    }

    pub async fn start_raw(answers: Vec<(u16, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            let mut answers = answers.into_iter();
            while let Ok((socket, _)) = listener.accept().await {
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await.expect("request line");
                let mut words = line.split_whitespace().map(str::to_string);
                let (method, target) =
                    (words.next().unwrap_or_default(), words.next().unwrap_or_default());
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    stream.read_line(&mut header).await.expect("header");
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().expect("length");
                    }
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.expect("body");
                log.lock().unwrap().push(Request {
                    method,
                    target,
                    body: String::from_utf8_lossy(&body).into_owned(),
                });
                let (status, answer) = answers
                    .next()
                    .unwrap_or((500, b"{\"error\":\"no canned answer left\"}".to_vec()));
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n",
                    answer.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&answer).await;
                let _ = stream.shutdown().await;
            }
        });
        Self { url, seen }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

/// Call a tool once, as the harness does.
pub async fn call(tool: &dyn Tool, input: Value) -> ToolOutcome {
    call_with(tool, input, CancellationToken::new()).await
}

/// [`call`] in a turn that `cancellation` stops.
pub async fn call_with(
    tool: &dyn Tool,
    input: Value,
    cancellation: CancellationToken,
) -> ToolOutcome {
    let channel = crate::harness::test_channel(cancellation.clone());
    let context = ToolContext {
        agent_id: AgentId::new(),
        session_id: SessionId::new(),
        turn_id: TurnId::new(),
        channel: &channel,
        audit: &NullAuditHook,
        cancellation: &cancellation,
        message_origin: MessageOrigin::Operator,
    };
    tokio::time::timeout(Duration::from_secs(20), tool.execute(input, &context))
        .await
        .expect("the tool hung")
}

/// The output of a call that must succeed.
pub async fn call_ok(tool: &dyn Tool, input: Value) -> Value {
    match call(tool, input).await {
        ToolOutcome::Completed { output, .. } => output,
        other => panic!("expected Completed; got {other:?}"),
    }
}

/// The error text of a call that must fail.
pub async fn call_err(tool: &dyn Tool, input: Value) -> String {
    match call(tool, input).await {
        ToolOutcome::Failed(e) => e.to_string(),
        other => panic!("expected Failed; got {other:?}"),
    }
}

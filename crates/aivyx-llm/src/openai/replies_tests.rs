//! What local model servers really send, reply by reply: the cases that
//! differ between servers, or go wrong half way.

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

use super::provider::{OpenAiConfig, OpenAiProvider};
use crate::transport::{ByteStream, HttpTransport};
use crate::{
    LlmError, LlmMessage, LlmProvider, LlmRequest, LlmStepEnd, LlmStreamEvent, LlmToolCallRecord,
    ToolCallEnd,
};

/// Answers with `reply` and keeps what it was asked.
struct Server {
    reply: String,
    asked: Arc<Mutex<Value>>,
}

#[async_trait]
impl HttpTransport for Server {
    async fn post_sse(
        &self,
        _url: &str,
        _headers: &[(&str, &str)],
        body: Vec<u8>,
        _cancellation: &CancellationToken,
    ) -> Result<ByteStream, LlmError> {
        *self.asked.lock().unwrap() = serde_json::from_slice(&body).unwrap();
        let reply = Bytes::from(self.reply.clone());
        Ok(Box::pin(stream::once(async move { Ok(reply) })))
    }
}

type Reply = (Vec<LlmStreamEvent>, LlmStepEnd);

async fn ask(messages: &[LlmMessage], reply: String) -> (Result<Reply, LlmError>, Value) {
    let asked = Arc::new(Mutex::new(Value::Null));
    let server = Server { reply, asked: Arc::clone(&asked) };
    let config = OpenAiConfig::without_api_key().with_base_url("http://localhost:8080");
    let provider = OpenAiProvider::with_transport(config, Box::new(server));
    let request = LlmRequest {
        model: "m",
        system: None,
        messages,
        tools: &[],
        max_tokens: 100,
        temperature: None,
        id_slot: None,
        slot_hint: None,
        route: None,
        no_thinking: false,
    };
    let read = async {
        let mut stream = provider.chat_stream(request, &CancellationToken::new()).await?;
        let mut events = Vec::new();
        while let Some(event) = stream.next_event().await? {
            events.push(event);
        }
        Ok((events, stream.finish().await?))
    };
    let result = read.await;
    let asked = asked.lock().unwrap().clone();
    (result, asked)
}

/// The reply made of these chunks, without `[DONE]`.
async fn reply(chunks: &[Value]) -> Result<Reply, LlmError> {
    let text = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    ask(&[LlmMessage::user_text("hi")], text).await.0
}

fn delta(delta: Value) -> Value {
    json!({ "choices": [{ "delta": delta }] })
}

fn end(reason: &str) -> Value {
    json!({ "choices": [{ "delta": {}, "finish_reason": reason }] })
}

fn call(index: Value, id: Value, name: &str, arguments: &str) -> Value {
    json!({ "index": index, "id": id, "function": { "name": name, "arguments": arguments } })
}

fn calls(reply: Result<Reply, LlmError>) -> Vec<ToolCallEnd> {
    match reply.expect("a reply").1 {
        LlmStepEnd::ToolCalls { calls, .. } => calls,
        other => panic!("expected tool calls, got {other:?}"),
    }
}

#[tokio::test]
async fn an_error_in_the_middle_of_a_reply_is_an_error() {
    let error = json!({ "error": { "message": "out of memory", "code": 500 } });
    let err = reply(&[delta(json!({ "content": "The answ" })), error]).await.unwrap_err();
    assert!(err.to_string().contains("out of memory"), "{err}");
}

#[tokio::test]
async fn a_connection_that_ends_early_is_not_a_finished_reply() {
    let err = reply(&[delta(json!({ "content": "The answ" }))]).await.unwrap_err();
    assert!(matches!(err, LlmError::StreamEnded(_)), "{err:?}");
}

/// Only the goodbye is missing.
#[tokio::test]
async fn a_finished_reply_does_not_need_the_end_marker() {
    let (_, end) = reply(&[delta(json!({ "content": "Yes." })), end("stop")]).await.unwrap();
    assert!(matches!(end, LlmStepEnd::FinalMessage { text, .. } if text == "Yes."));
}

#[tokio::test]
async fn a_call_in_the_same_chunk_as_text_is_kept() {
    let chunk = delta(json!({ "content": "", "tool_calls": [call(json!(0), json!("a"), "fs.read", "{}")] }));
    assert_eq!(calls(reply(&[chunk, end("tool_calls")]).await)[0].tool_name, "fs.read");
}

/// Older Ollama numbers every call 0; only the ids differ.
#[tokio::test]
async fn calls_that_share_a_number_stay_apart() {
    let first = delta(json!({ "tool_calls": [call(json!(0), json!("a"), "fs.read", "{\"path\":\"x\"}")] }));
    let second = delta(json!({ "tool_calls": [call(json!(0), json!("b"), "fs.list", "{\"path\":\"y\"}")] }));
    let calls = calls(reply(&[first, second, end("tool_calls")]).await);
    let names: Vec<_> = calls.iter().map(|c| (c.tool_name.as_str(), c.input["path"].as_str())).collect();
    assert_eq!(names, [("fs.read", Some("x")), ("fs.list", Some("y"))]);
}

/// A result is matched to its call by id.
#[tokio::test]
async fn calls_without_an_id_get_one_each() {
    let chunk = delta(json!({ "tool_calls": [
        call(json!(0), Value::Null, "fs.read", "{}"),
        call(json!(1), Value::Null, "fs.read", "{}"),
    ] }));
    let calls = calls(reply(&[chunk, end("tool_calls")]).await);
    assert!(!calls[0].call_id.is_empty());
    assert_ne!(calls[0].call_id, calls[1].call_id);
}

/// The model reads the tool's own error about them and tries again; an
/// error here would end the turn.
#[tokio::test]
async fn bad_arguments_do_not_end_the_turn() {
    let chunk = delta(json!({ "tool_calls": [call(json!(0), json!("a"), "fs.read", "{\"path\": ")] }));
    let calls = calls(reply(&[chunk, end("tool_calls")]).await);
    assert_eq!(calls[0].input, json!("{\"path\": "));
}

/// Growing a list up to the number a server names can use all memory.
#[tokio::test]
async fn a_huge_call_number_is_just_a_number() {
    let chunk = delta(json!({ "tool_calls": [call(json!(3_000_000), json!("a"), "fs.read", "{}")] }));
    assert_eq!(calls(reply(&[chunk, end("tool_calls")]).await).len(), 1);
}

#[tokio::test]
async fn a_chunk_without_a_delta_is_read() {
    let last = json!({ "choices": [{ "finish_reason": "stop" }] });
    assert!(reply(&[delta(json!({ "content": "Yes." })), last]).await.is_ok());
}

/// Strict chat templates (Gemma, Mistral) refuse two user messages in a row.
#[tokio::test]
async fn user_messages_in_a_row_are_sent_as_one() {
    let messages = [LlmMessage::user_text("one"), LlmMessage::user_text("two")];
    let (_, asked) = ask(&messages, String::new()).await;
    assert_eq!(asked["messages"], json!([{ "role": "user", "content": "one\n\ntwo" }]));
}

/// Chat templates walk the arguments as an object: one bad call in the
/// history would fail every later request.
#[tokio::test]
async fn a_past_call_is_sent_with_an_object() {
    let bad = LlmToolCallRecord {
        call_id: "a".into(),
        tool_name: "fs.read".into(),
        input: json!("{\"path\": "),
    };
    let messages = [LlmMessage::Assistant { text: String::new(), tool_calls: vec![bad] }];
    let (_, asked) = ask(&messages, String::new()).await;
    assert_eq!(asked["messages"][0]["tool_calls"][0]["function"]["arguments"], "{}");
}

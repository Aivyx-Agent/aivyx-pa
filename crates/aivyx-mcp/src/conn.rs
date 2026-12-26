//! `McpConn` — the shared per-server connection state.
//!
//! One `McpConn` is held via `Arc` by the bridge **and** every proxy it
//! produces, so all callers on a given MCP server share:
//! - the transport,
//! - the JSON-RPC id counter,
//! - the demuxed `*/list_changed` pending set, and
//! - a **round-trip lock** that serializes each whole request→response
//!   exchange.
//!
//! The lock is what makes the live refresh safe: the agent's tool calls
//! and the refresh coordinator's `rediscover()` both read the same
//! transport, and without serializing the send→receive pair they could
//! mis-correlate responses (read each other's replies). Holding the lock
//! across the round-trip — and demuxing notifications inside it — keeps
//! every caller's response its own.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::jsonrpc::{Request, Response};
use crate::notifications::{classify_incoming, Incoming, ListKind};
use crate::protocol::ListPage;
use crate::transport_trait::McpTransport;

pub struct McpConn {
    transport: Arc<dyn McpTransport>,
    next_id: AtomicU64,
    pending: Mutex<BTreeSet<ListKind>>,
    call_lock: tokio::sync::Mutex<()>,
}

impl McpConn {
    pub(crate) fn new(transport: Arc<dyn McpTransport>) -> Arc<Self> {
        Arc::new(McpConn {
            transport,
            next_id: AtomicU64::new(1),
            pending: Mutex::new(BTreeSet::new()),
            call_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// The underlying transport (used for transport-specific shutdown).
    pub(crate) fn transport(&self) -> &Arc<dyn McpTransport> {
        &self.transport
    }

    /// Peek at the primitives whose `*/list_changed` fired since the
    /// last drain.
    pub(crate) fn pending(&self) -> Vec<ListKind> {
        self.pending.lock().unwrap().iter().copied().collect()
    }

    /// Drain the pending-refresh set.
    pub(crate) fn take_pending(&self) -> Vec<ListKind> {
        std::mem::take(&mut *self.pending.lock().unwrap())
            .into_iter()
            .collect()
    }

    /// A locked, notification-demuxing JSON-RPC round-trip. Any
    /// `*/list_changed` that interleaves is recorded into `pending`;
    /// other server-initiated notifications are skipped; the matching
    /// response is returned.
    pub(crate) async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<T, String> {
        self.exchange(self.next_id.fetch_add(1, Ordering::SeqCst), method, params).await
    }

    /// [`Self::call`] for a tool: gives up when the turn is cancelled (its
    /// deadline, or Stop) and tells the server to stop too.
    pub(crate) async fn call_until_cancelled<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Value>,
        cancellation: &aivyx_core::CancellationToken,
    ) -> Result<T, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        tokio::select! {
            result = self.exchange(id, method, params) => return result,
            _ = cancellation.cancelled() => {}
        }
        let notice = self.send_notification(
            "notifications/cancelled",
            Some(serde_json::json!({ "requestId": id, "reason": "cancelled by the user" })),
        );
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), notice).await;
        Err("cancelled".to_string())
    }

    /// Every item of a `*/list` method, across its pages.
    pub(crate) async fn list_all<P: ListPage>(
        &self,
        method: &str,
        cancellation: &aivyx_core::CancellationToken,
    ) -> Result<Vec<P::Item>, String> {
        /// A server that always names a next page must not keep us here.
        const MAX_PAGES: usize = 100;
        let mut items = Vec::new();
        let mut params = None;
        for _ in 0..MAX_PAGES {
            let page: P = self.call_until_cancelled(method, params, cancellation).await?;
            let (more, next) = page.into_parts();
            items.extend(more);
            match next {
                Some(cursor) => params = Some(serde_json::json!({ "cursor": cursor })),
                None => break,
            }
        }
        Ok(items)
    }

    async fn exchange<T: DeserializeOwned>(
        &self,
        id: u64,
        method: &str,
        params: Option<Value>,
    ) -> Result<T, String> {
        let req = Request::new(id, method, params);
        let mut line =
            serde_json::to_string(&req).map_err(|e| format!("serialize request: {e}"))?;
        line.push('\n');

        let resp = {
            let _guard = self.call_lock.lock().await;
            self.transport.send(&line).await?;
            loop {
                let inbound = self.transport.receive().await?;
                match classify_incoming(&inbound) {
                    Incoming::ListChanged(kind) => {
                        self.pending.lock().unwrap().insert(kind);
                    }
                    Incoming::OtherNotification => {
                        if let Some(reply) = reply_to_server_request(&inbound) {
                            self.transport.send(&reply).await?;
                        }
                    }
                    Incoming::Response | Incoming::Unknown => {
                        let resp: Response = serde_json::from_str(&inbound)
                            .map_err(|e| format!("parse MCP response: {e}"))?;
                        // The late answer to a call that was given up on.
                        // Taking it for ours would put every later call one
                        // answer behind.
                        if resp.id < id {
                            continue;
                        }
                        break resp;
                    }
                }
            }
        };

        if resp.id != id {
            return Err(format!(
                "MCP response id mismatch: expected {id}, got {}",
                resp.id
            ));
        }
        if let Some(err) = resp.error {
            return Err(format!("MCP server error: {err}"));
        }
        let result = resp
            .result
            .ok_or_else(|| "MCP response has no result".to_string())?;
        serde_json::from_value(result).map_err(|e| format!("deserialize MCP result: {e}"))
    }

    /// Send a fire-and-forget notification (no response expected),
    /// serialized against in-flight round-trips.
    pub(crate) async fn send_notification(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), String> {
        #[derive(serde::Serialize)]
        struct Notification<'a> {
            jsonrpc: &'static str,
            method: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            params: Option<Value>,
        }
        let notif = Notification {
            jsonrpc: "2.0",
            method,
            params,
        };
        let mut line =
            serde_json::to_string(&notif).map_err(|e| format!("serialize notification: {e}"))?;
        line.push('\n');
        let _guard = self.call_lock.lock().await;
        self.transport.send(&line).await
    }
}

/// The answer to a request from the server (it has both a `method` and an
/// `id`), so it doesn't wait for one: a `ping` gets its empty result, anything
/// else is something this client doesn't offer. `None` for a notification.
fn reply_to_server_request(line: &str) -> Option<String> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v.get("id").filter(|id| !id.is_null())?;
    let reply = if v["method"] == "ping" {
        serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": {} })
    } else {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": "not supported by this client" },
        })
    };
    Some(format!("{reply}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::MockTransport;

    #[tokio::test]
    async fn the_late_answer_to_an_abandoned_call_is_skipped() {
        let conn = McpConn::new(Arc::new(MockTransport::new(vec![
            r#"{"jsonrpc":"2.0","id":1,"result":{"of":"first"}}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":2,"result":{"of":"second"}}"#.to_string(),
        ])));
        conn.next_id.store(2, Ordering::SeqCst); // call 1 was cancelled
        let v: Value = conn.call("m", None).await.unwrap();
        assert_eq!(v["of"], "second");
    }

    #[tokio::test]
    async fn a_server_that_never_answers_does_not_outlast_a_cancelled_turn() {
        struct Silent;
        #[async_trait::async_trait]
        impl McpTransport for Silent {
            async fn send(&self, _: &str) -> Result<(), String> {
                Ok(())
            }
            async fn receive(&self) -> Result<String, String> {
                std::future::pending().await
            }
        }
        let conn = McpConn::new(Arc::new(Silent));
        let token = aivyx_core::CancellationToken::new();
        token.cancel();
        let call = conn.call_until_cancelled::<Value>("tools/call", None, &token);
        let out = tokio::time::timeout(std::time::Duration::from_secs(5), call).await;
        assert!(out.expect("gave up").unwrap_err().contains("cancelled"));
    }

    #[tokio::test]
    async fn a_list_is_read_across_its_pages() {
        let conn = McpConn::new(Arc::new(MockTransport::new(vec![
            r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"a","inputSchema":{}}],"nextCursor":"p2"}}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"b","inputSchema":{}}]}}"#.to_string(),
        ])));
        let never = aivyx_core::CancellationToken::new();
        let tools = conn.list_all::<crate::protocol::ToolsListResult>("tools/list", &never).await.unwrap();
        assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn a_request_from_the_server_gets_an_answer_and_a_notification_none() {
        let reply = |line| reply_to_server_request(line);
        assert!(reply(r#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#).unwrap().contains(r#""result":{}"#));
        assert!(reply(r#"{"jsonrpc":"2.0","id":7,"method":"roots/list"}"#).unwrap().contains("-32601"));
        assert!(reply(r#"{"jsonrpc":"2.0","method":"notifications/message"}"#).is_none());
    }

    #[tokio::test]
    async fn call_demuxes_list_changed_and_records_pending() {
        let conn = McpConn::new(Arc::new(MockTransport::new(vec![
            r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#.to_string(),
            r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#.to_string(),
        ])));
        let v: Value = conn.call("anything", None).await.unwrap();
        assert_eq!(v["ok"], serde_json::json!(true));
        assert_eq!(conn.take_pending(), vec![ListKind::Tools]);
        assert!(conn.take_pending().is_empty(), "drained");
    }

    #[tokio::test]
    async fn call_surfaces_id_mismatch() {
        let conn = McpConn::new(Arc::new(MockTransport::new(vec![
            r#"{"jsonrpc":"2.0","id":99,"result":{}}"#.to_string(),
        ])));
        let out: Result<Value, String> = conn.call("m", None).await;
        assert!(out.unwrap_err().contains("id mismatch"));
    }
}

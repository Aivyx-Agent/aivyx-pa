//! Playbooks (A28) — the tool calls each session made, as the model wrote
//! them, so `aivyx-pa playbook freeze` can turn a stretch of them into a
//! draft playbook. Modelled on the field notes' citation log (A27): in
//! memory only (lost on restart), per session, the last
//! [`CALL_LOG_ENTRIES`] calls.
//!
//! An input is kept as the model wrote it, before the turn loop adds its
//! own keys (`session`, `role_prefix`, `confirmed`) and before secret
//! handles are resolved, so a `{{secret:NAME}}` handle stays a handle and
//! no secret value is ever held here.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use serde_json::Value;

/// Calls kept per session (oldest dropped first).
pub const CALL_LOG_ENTRIES: usize = 50;
/// Sessions kept (the least recently written dropped first).
pub const CALL_LOG_SESSIONS: usize = 32;
/// An input larger than this (as JSON) is not kept: a playbook file is at
/// most 64 KB, so it could never be frozen into one.
pub const CALL_LOG_INPUT_BYTES: usize = 65_536;

/// One recorded call: the tool's name and its input as the model wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedCall {
    pub tool: String,
    pub input: Value,
}

#[derive(Default)]
struct Session {
    last_write: u64,
    calls: VecDeque<LoggedCall>,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    sessions: HashMap<String, Session>,
}

/// Worst case: 32 sessions x 50 calls x 64 KiB (about 100 MiB), the same
/// bound as the citation log.
#[derive(Default)]
pub struct CallLog(Mutex<Inner>);

impl std::fmt::Debug for CallLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CallLog")
    }
}

impl CallLog {
    /// Record one call of `session`. Callers record only calls that
    /// completed, from the operator's own conversation (never a peer's,
    /// never a playbook's steps).
    pub fn record(&self, session: &str, tool: &str, input: &Value) {
        match serde_json::to_vec(input) {
            Ok(bytes) if bytes.len() <= CALL_LOG_INPUT_BYTES => {}
            _ => return,
        }
        let mut inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.seq += 1;
        let seq = inner.seq;
        if !inner.sessions.contains_key(session) && inner.sessions.len() >= CALL_LOG_SESSIONS {
            let oldest = inner
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.last_write)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                inner.sessions.remove(&k);
            }
        }
        let s = inner.sessions.entry(session.to_string()).or_default();
        s.last_write = seq;
        s.calls.push_back(LoggedCall {
            tool: tool.to_string(),
            input: input.clone(),
        });
        while s.calls.len() > CALL_LOG_ENTRIES {
            s.calls.pop_front();
        }
    }

    /// `session`'s kept calls, oldest first (empty for an unknown session).
    pub fn calls(&self, session: &str) -> Vec<LoggedCall> {
        let inner = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner
            .sessions
            .get(session)
            .map(|s| s.calls.iter().cloned().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_the_last_fifty_per_session_in_order() {
        let log = CallLog::default();
        for i in 0..60 {
            log.record("a", "fs.read", &json!({ "i": i }));
        }
        log.record("b", "shell.exec", &json!({}));
        let a = log.calls("a");
        assert_eq!(a.len(), CALL_LOG_ENTRIES);
        assert_eq!(a[0].input, json!({ "i": 10 }));
        assert_eq!(a[49].input, json!({ "i": 59 }));
        assert_eq!(log.calls("b").len(), 1);
        assert!(log.calls("absent").is_empty());
    }

    #[test]
    fn drops_the_least_recent_session_and_oversized_inputs() {
        let log = CallLog::default();
        for i in 0..=CALL_LOG_SESSIONS {
            log.record(&format!("s{i}"), "t", &json!({}));
        }
        assert!(log.calls("s0").is_empty(), "the oldest session is dropped");
        assert_eq!(log.calls(&format!("s{CALL_LOG_SESSIONS}")).len(), 1);
        let big = "x".repeat(CALL_LOG_INPUT_BYTES + 1);
        log.record("s1", "t", &json!({ "content": big }));
        assert_eq!(log.calls("s1").len(), 1, "an oversized input is not kept");
    }
}

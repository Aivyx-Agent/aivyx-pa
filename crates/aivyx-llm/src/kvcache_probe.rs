//! Asks a llama-server, or another OpenAI-compatible server, about itself:
//! its slots (to size the `KvSlotPool`, and to notice an upgrade through
//! `build_info`) and the context it really serves. What the answers mean is
//! `aivyx-modelserver`'s business.

use std::time::Duration;

#[cfg(feature = "provider-openai")]
use aivyx_modelserver::{Answer, ContextProbe, Question, Served, SlotsInfo};

/// Bounds each question: a server that accepts the connection but doesn't
/// answer until a large model finishes loading would block startup forever.
pub const KVCACHE_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The slots of the llama-server at `base_url`; `None` on any failure.
/// Requires the `provider-openai` feature (which gates reqwest availability).
#[cfg(feature = "provider-openai")]
pub async fn fetch_llama_slots_info(base_url: &str) -> Option<SlotsInfo> {
    let url = format!("{}/props", base_url.trim_end_matches('/'));
    match ask(Question { url, body: None, elsewhere: false }).await {
        Answer::Json(props) => SlotsInfo::from_props(&props),
        Answer::Refused | Answer::Nothing => None,
    }
}

/// Ask the model server at `base_url` how large a context it really serves
/// for `model`. `None` when it doesn't say or isn't up. Only local servers
/// are contacted.
#[cfg(feature = "provider-openai")]
pub async fn fetch_served_context(base_url: &str, model: &str) -> Option<usize> {
    let mut probe = ContextProbe::new(base_url, model);
    while let Some(question) = probe.next_question() {
        probe.answer(ask(question).await);
    }
    match probe.result() {
        Served::Tokens(n) => usize::try_from(n).ok(),
        Served::OllamaDefault | Served::Unknown | Served::Unreachable => None,
    }
}

/// 2.0 (local-only): a non-local URL is never contacted.
#[cfg(feature = "provider-openai")]
async fn ask(question: Question) -> Answer {
    if crate::local_only::require_local_async(&question.url).await.is_err() {
        return Answer::Nothing;
    }
    let client = crate::local_only::model_client_builder().timeout(KVCACHE_PROBE_TIMEOUT).build();
    let Ok(client) = client else {
        return Answer::Nothing;
    };
    let request = match question.body {
        Some(body) => client
            .post(&question.url)
            .header("content-type", "application/json")
            .body(body.to_string()),
        None => client.get(&question.url),
    };
    match request.send().await {
        Ok(response) if response.status().is_success() => {
            let text = response.text().await.unwrap_or_default();
            serde_json::from_str(&text).map_or(Answer::Refused, Answer::Json)
        }
        Ok(_) => Answer::Refused,
        Err(_) => Answer::Nothing,
    }
}

#[cfg(all(test, feature = "provider-openai"))]
mod tests {
    use super::*;

    /// No server at all on this port: `None`, without a panic or a wait.
    #[tokio::test]
    async fn nothing_listening_is_no_answer() {
        assert_eq!(fetch_llama_slots_info("http://127.0.0.1:1").await, None);
        assert_eq!(fetch_served_context("http://127.0.0.1:1", "m").await, None);
    }
}

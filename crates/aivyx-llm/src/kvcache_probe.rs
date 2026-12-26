//! Fetches `total_slots` + `build_info` from a real llama-server `/props`
//! response -- the one piece of server metadata `LlmPlanner`'s kvcache
//! wiring needs at startup to size the `KvSlotPool` and detect a server
//! upgrade (via `build_info`, folded into `CacheKey.build_hash`).
//!
//! `aivyx-pa` has no other `/props`-consuming code today (unlike
//! `aivyx-coder`, which already probes `/props` for context-window
//! detection) -- this is a standalone fetch, not an extension of an
//! existing one.

use std::time::Duration;

/// Bounds the `/props` fetch below -- an unbounded client here was a
/// real (not hypothetical) startup-hang risk found the hard way during
/// `aivyx-coder`'s own kvcache adoption: a server that accepts the TCP
/// connection but doesn't answer until a large model finishes loading
/// blocks forever without one.
pub const KVCACHE_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaSlotsInfo {
    pub total_slots: u32,
    pub build_info: String,
}

/// Pure parser over an already-fetched `/props` JSON body -- no I/O,
/// independently testable without a real server.
pub fn parse_llama_slots_info(json: &serde_json::Value) -> Option<LlamaSlotsInfo> {
    let total_slots = json.get("total_slots")?.as_u64()? as u32;
    let build_info = json.get("build_info")?.as_str()?.to_string();
    Some(LlamaSlotsInfo { total_slots, build_info })
}

/// Fetches and parses `{base_url}/props` in one call. `base_url` must
/// already be the bare origin (no `/v1` suffix) -- `/props`, like
/// `/slots`, is a native llama-server endpoint, not an OpenAI-compat one.
/// Fully fail-open: any failure (build, network, timeout, non-2xx,
/// malformed body) returns `None`, never propagates an error.
///
/// Requires the `provider-openai` feature (which gates reqwest availability).
#[cfg(feature = "provider-openai")]
pub async fn fetch_llama_slots_info(base_url: &str) -> Option<LlamaSlotsInfo> {
    let url = format!("{}/props", base_url.trim_end_matches('/'));
    // 2.0 (local-only): a non-local URL is never contacted.
    crate::local_only::require_local_async(&url).await.ok()?;
    let client = crate::local_only::model_client_builder()
        .timeout(KVCACHE_PROBE_TIMEOUT)
        .build()
        .ok()?;
    let resp = client.get(&url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    parse_llama_slots_info(&json)
}

/// The context window one conversation gets from a llama-server, out of its
/// `/props` body: `n_ctx` there is per slot.
pub fn parse_props_context(props: &serde_json::Value) -> Option<usize> {
    positive(&props["default_generation_settings"]["n_ctx"])
}

/// The context window an OpenAI-compatible `/v1/models` body states for
/// `model` (`max_model_len` from vLLM and SGLang, `meta.n_ctx` from
/// llama-server). A server with one model is asked about by any name.
pub fn parse_models_context(models: &serde_json::Value, model: &str) -> Option<usize> {
    let list = models["data"].as_array()?;
    let entry = list
        .iter()
        .find(|m| m["id"] == model)
        .or_else(|| (list.len() == 1).then(|| &list[0]))?;
    positive(&entry["max_model_len"]).or_else(|| positive(&entry["meta"]["n_ctx"]))
}

fn positive(v: &serde_json::Value) -> Option<usize> {
    v.as_u64().filter(|n| *n > 0).and_then(|n| usize::try_from(n).ok())
}

/// Ask the model server at `base_url` how large a context it really serves
/// for `model`: llama-server's `/props` (through `aivyx-broker`'s `/status`
/// when that is what answers), else `/v1/models`. `None` when it doesn't
/// say or isn't up. Only local servers are contacted.
#[cfg(feature = "provider-openai")]
pub async fn fetch_served_context(base_url: &str, model: &str) -> Option<usize> {
    let base = base_url.trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    let props = get_json(&format!("{base}/props")).await;
    if let Some(n) = props.as_ref().and_then(parse_props_context) {
        return Some(n);
    }
    if let Some(status) = get_json(&format!("{base}/status")).await
        && let Some(upstream) = status["llama_server_url"].as_str()
        && let Some(props) = get_json(&format!("{}/props", upstream.trim_end_matches('/'))).await
        && let Some(n) = parse_props_context(&props)
    {
        return Some(n);
    }
    parse_models_context(&get_json(&format!("{base}/v1/models")).await?, model)
}

#[cfg(feature = "provider-openai")]
async fn get_json(url: &str) -> Option<serde_json::Value> {
    crate::local_only::require_local_async(url).await.ok()?;
    let client = crate::local_only::model_client_builder()
        .timeout(KVCACHE_PROBE_TIMEOUT)
        .build()
        .ok()?;
    let resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json().await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_served_context_from_props_and_models() {
        let props = serde_json::json!({"default_generation_settings": {"n_ctx": 65536}});
        assert_eq!(parse_props_context(&props), Some(65536));
        assert_eq!(parse_props_context(&serde_json::json!({})), None);

        let vllm = serde_json::json!({"data": [
            {"id": "a", "max_model_len": 4096}, {"id": "b", "max_model_len": 32768}
        ]});
        assert_eq!(parse_models_context(&vllm, "b"), Some(32768));
        assert_eq!(parse_models_context(&vllm, "missing"), None);
        // n_ctx_train is what the model could do, not what is served.
        let llama = serde_json::json!({"data": [
            {"id": "x", "meta": {"n_ctx": 65536, "n_ctx_train": 262144}}
        ]});
        assert_eq!(parse_models_context(&llama, "other-name"), Some(65536));
        let silent = serde_json::json!({"data": [{"id": "x", "meta": {"n_ctx_train": 262144}}]});
        assert_eq!(parse_models_context(&silent, "x"), None);
    }

    #[test]
    fn parses_llama_slots_info_from_real_props_shape() {
        // Real /props response shape, confirmed against a live
        // llama-server during aivyx-coder's own adoption (2026-08-21).
        let json = serde_json::json!({
            "default_generation_settings": {"params": {}},
            "total_slots": 4,
            "model_path": "/home/me/models/model.gguf",
            "build_info": "b10107-3121043"
        });
        let info = parse_llama_slots_info(&json).expect("must parse a real llama-server /props body");
        assert_eq!(info.total_slots, 4);
        assert_eq!(info.build_info, "b10107-3121043");
    }

    #[test]
    fn parse_llama_slots_info_returns_none_when_fields_are_absent() {
        let json = serde_json::json!({"some_other_server": true});
        assert!(parse_llama_slots_info(&json).is_none());
    }

    #[cfg(feature = "provider-openai")]
    #[tokio::test]
    async fn fetch_llama_slots_info_returns_none_when_nothing_is_listening() {
        // No server at all on this port -- confirms the fail-open path
        // returns None rather than panicking or hanging past the timeout.
        let result = fetch_llama_slots_info("http://127.0.0.1:1").await;
        assert!(result.is_none());
    }
}

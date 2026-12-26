//! How large a context the planner may fill: the setting, else what the model
//! server reports, else a cautious guess until it does.

use std::time::Duration;

use aivyx_config::{ProviderKind, UNKNOWN_CONTEXT_WINDOW};
use aivyx_core::llm_planner::ContextWindow;
use aivyx_llm::ollama::{OllamaConfig, OllamaProvider};

/// How often a server that hasn't said yet is asked again.
const RETRY: Duration = Duration::from_secs(20);

/// The window for this run. When the server isn't up yet (it often starts
/// with the daemon), the guess is used and replaced once it answers.
pub(crate) async fn resolve(
    configured: Option<usize>,
    kind: ProviderKind,
    url: Option<String>,
    model: &str,
) -> ContextWindow {
    if let Some(n) = configured {
        return n.into();
    }
    let Some(url) = url else {
        return UNKNOWN_CONTEXT_WINDOW.into();
    };
    if let Some(n) = ask(kind, &url, model).await {
        return n.into();
    }
    eprintln!(
        "aivyx-pa: the model server at {url} did not say how large its context window is; \
         using {UNKNOWN_CONTEXT_WINDOW} tokens for now. Set `[agent] context_window` if it \
         never does."
    );
    let window = ContextWindow::from(UNKNOWN_CONTEXT_WINDOW);
    let shared = window.clone();
    let model = model.to_owned();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(RETRY).await;
            if let Some(n) = ask(kind, &url, &model).await {
                eprintln!("aivyx-pa: the model server's context window is {n} tokens");
                shared.set(n);
                return;
            }
        }
    });
    window
}

async fn ask(kind: ProviderKind, url: &str, model: &str) -> Option<usize> {
    if kind != ProviderKind::Ollama {
        return aivyx_llm::fetch_served_context(url, model).await;
    }
    let provider = OllamaProvider::new(OllamaConfig::default_local().with_base_url(url)).ok()?;
    tokio::time::timeout(Duration::from_secs(5), provider.served_context(model))
        .await
        .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A model server that answers every GET with `body`.
    async fn server(body: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_setting_wins_then_the_server_then_the_guess() {
        let url = server(r#"{"default_generation_settings":{"n_ctx":65536}}"#).await;
        let kind = ProviderKind::LlamaCpp;
        assert_eq!(resolve(Some(9000), kind, Some(url.clone()), "m").await.get(), 9000);
        assert_eq!(resolve(None, kind, Some(url.clone()), "m").await.get(), 65536);
        // `[openai] base_url` may end in /v1.
        let v1 = format!("{url}/v1");
        assert_eq!(resolve(None, ProviderKind::OpenAi, Some(v1), "m").await.get(), 65536);
        let down = "http://127.0.0.1:1".to_string();
        assert_eq!(
            resolve(None, kind, Some(down), "m").await.get(),
            UNKNOWN_CONTEXT_WINDOW
        );
    }
}

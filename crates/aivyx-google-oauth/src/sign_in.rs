//! `aivyx-<service> auth init` — run the OAuth authorization-code
//! flow. Shared by the Gmail, Calendar, Drive and Contacts tools.
//!
//! ## Flow
//!
//! 1. Load OAuth config from
//!    `~/.aivyx-pa/tool-processes/<service>/config.toml`.
//! 2. Parse the redirect_uri to extract the loopback port +
//!    callback path.
//! 3. Bind a `TcpListener` on `127.0.0.1:<port>`. If the port
//!    is taken, surface a clear error (operator can edit
//!    `redirect_uri` to pick a free port).
//! 4. Generate a CSRF `state` token (UUID v4).
//! 5. Build the Google consent URL and print it. Operator
//!    pastes it in their browser; Google redirects to the
//!    loopback URI with `?code=X&state=Y`.
//! 6. Read requests until one is the callback; extract the
//!    `code` and `state` query params.
//! 7. Verify `state` matches what we generated.
//! 8. Respond to the browser with a tiny "you can close this"
//!    HTML page so the operator gets visible confirmation.
//! 9. Exchange the code for tokens
//!    ([`crate::exchange_code`]).
//! 10. Save tokens
//!     ([`crate::storage::save_tokens`]).
//!
//! ## What this module deliberately doesn't do
//!
//! - **No browser-launching.** The CLI prints the URL and lets
//!   the operator click. Avoids a cross-platform browser-open
//!   dep + the failure modes of "your default browser is
//!   misconfigured." The URL is the substrate; the click is
//!   the operator's.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;

use crate::{
    exchange_code, save_tokens, ExchangeError, OAuthConfig, StorageError,
    GOOGLE_AUTH_ENDPOINT, GOOGLE_TOKEN_ENDPOINT,
};

#[derive(Debug, Error)]
pub enum InitError {
    #[error("redirect_uri {0:?} could not be parsed: must look like `http://127.0.0.1:<port>/<path>`")]
    BadRedirectUri(String),
    #[error("redirect_uri host must be 127.0.0.1 or localhost; got {0:?}")]
    NonLoopbackRedirect(String),
    #[error("failed to bind loopback listener on port {port}: {source}")]
    BindFailed { port: u16, source: io::Error },
    #[error("loopback listener I/O failed: {0}")]
    ListenerIo(io::Error),
    #[error("OAuth callback timed out after {0:?} — operator never completed the consent flow")]
    CallbackTimeout(Duration),
    #[error("OAuth callback missing required query param: {0}")]
    CallbackMissingParam(&'static str),
    #[error("OAuth callback state mismatch — possible CSRF; expected {expected:?}, got {got:?}")]
    StateMismatch { expected: String, got: String },
    #[error("Google returned an error in the callback: {error}{}", description.as_ref().map(|d| format!(" — {d}")).unwrap_or_default())]
    GoogleCallbackError {
        error: String,
        description: Option<String>,
    },
    #[error("token exchange failed: {0}")]
    Exchange(#[from] ExchangeError),
    #[error("token storage failed: {0}")]
    Storage(#[from] StorageError),
}

/// The service a sign-in is for, as shown to the user.
#[derive(Debug, Clone, Copy)]
pub struct Service {
    /// E.g. `Gmail`.
    pub title: &'static str,
    /// E.g. `aivyx-gmail`.
    pub command: &'static str,
}

/// Build the Google OAuth 2.0 authorization URL.
///
/// Pure function so the test suite can pin the constructed URL
/// exactly without spinning up an HTTP listener.
///
/// Includes `access_type=offline` + `prompt=consent` so Google
/// always returns a refresh_token — without these, a re-init
/// after a previous init might not get a fresh refresh token.
pub fn build_consent_url(config: &OAuthConfig, state: &str) -> String {
    let scope = config.scopes_space_delimited();
    let mut url = String::with_capacity(512);
    url.push_str(GOOGLE_AUTH_ENDPOINT);
    url.push('?');
    append_query_param(&mut url, "client_id", &config.client_id);
    url.push('&');
    append_query_param(&mut url, "redirect_uri", &config.redirect_uri);
    url.push('&');
    append_query_param(&mut url, "response_type", "code");
    url.push('&');
    append_query_param(&mut url, "scope", &scope);
    url.push('&');
    append_query_param(&mut url, "access_type", "offline");
    url.push('&');
    append_query_param(&mut url, "prompt", "consent");
    url.push('&');
    append_query_param(&mut url, "state", state);
    url
}

/// Percent-encode `value` and append `key=value` to `dest`.
/// Single-purpose minimal implementation — avoids pulling
/// `url` / `percent-encoding` as a new dep just for this.
fn append_query_param(dest: &mut String, key: &str, value: &str) {
    dest.push_str(key);
    dest.push('=');
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                dest.push(b as char);
            }
            _ => {
                dest.push_str(&format!("%{b:02X}"));
            }
        }
    }
}

/// Parse the redirect_uri to extract the loopback port. Only
/// accepts `http://127.0.0.1:<port>/<path>` (and `localhost`
/// equivalent) — Google's OAuth requires loopback redirect URIs
/// to use these hosts.
pub fn parse_loopback_port(redirect_uri: &str) -> Result<u16, InitError> {
    let after_scheme = redirect_uri
        .strip_prefix("http://")
        .ok_or_else(|| InitError::BadRedirectUri(redirect_uri.to_string()))?;
    // Split on first `/` to separate authority from path.
    let authority = after_scheme.split('/').next().unwrap_or(after_scheme);
    let (host, port_str) = authority
        .rsplit_once(':')
        .ok_or_else(|| InitError::BadRedirectUri(redirect_uri.to_string()))?;
    if host != "127.0.0.1" && host != "localhost" {
        return Err(InitError::NonLoopbackRedirect(host.to_string()));
    }
    port_str
        .parse::<u16>()
        .map_err(|_| InitError::BadRedirectUri(redirect_uri.to_string()))
}

/// Result of receiving one OAuth callback on the loopback
/// listener. Either a successful `code` + `state` capture or
/// the Google-side error (e.g. `access_denied` if the user
/// denied consent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackCapture {
    pub code: String,
    pub state: String,
}

/// Wait on `listener` for the browser to come back from Google, answer it
/// with a small page, and return the captured values.
///
/// A browser may open connections it never uses and ask for an icon too, so
/// every connection is read on its own and only a request with `code`,
/// `state` or `error` counts.
///
/// `total_timeout` bounds the wait — surfaces as
/// [`InitError::CallbackTimeout`] if the operator never
/// completes the consent flow.
pub async fn await_callback(
    service: Service,
    listener: TcpListener,
    total_timeout: Duration,
) -> Result<CallbackCapture, InitError> {
    let mut connections = JoinSet::new();
    let answer = async {
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (socket, _) = accepted.map_err(InitError::ListenerIo)?;
                    connections.spawn(read_callback(service, socket));
                }
                Some(done) = connections.join_next() => {
                    if let Ok(Some(result)) = done {
                        return result;
                    }
                }
            }
        }
    };
    timeout(total_timeout, answer)
        .await
        .map_err(|_| InitError::CallbackTimeout(total_timeout))?
}

/// The most that is read of one request.
const MAX_REQUEST_BYTES: u64 = 64 * 1024;

/// Read one request and answer it. `None` when it is not the callback.
async fn read_callback(
    service: Service,
    mut socket: TcpStream,
) -> Option<Result<CallbackCapture, InitError>> {
    let (read_half, mut sink) = socket.split();
    let mut reader = BufReader::new(read_half.take(MAX_REQUEST_BYTES));
    let mut request_line = String::new();
    reader.read_line(&mut request_line).await.ok()?;
    // Read the headers too, or the browser may not see the answer.
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.ok()? == 0 || line.trim().is_empty() {
            break;
        }
    }

    let params = extract_query_string(&request_line).map(parse_query_params).unwrap_or_default();
    let param = |name: &str| params.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let (title, text, result) = match (param("error"), param("code"), param("state")) {
        (Some(error), _, _) => (
            "OAuth flow failed".to_string(),
            format!("Google returned error: {error}"),
            Err(InitError::GoogleCallbackError {
                error,
                description: param("error_description"),
            }),
        ),
        (None, Some(code), Some(state)) => (
            format!("Aivyx PA {} — authorization received", service.title),
            "You can close this tab and return to your terminal.".to_string(),
            Ok(CallbackCapture { code, state }),
        ),
        (None, None, None) => {
            let _ = sink
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            return None;
        }
        (None, code, _) => {
            let missing = if code.is_none() { "code" } else { "state" };
            (
                "OAuth flow failed".to_string(),
                format!("The answer has no `{missing}`."),
                Err(InitError::CallbackMissingParam(missing)),
            )
        }
    };
    // The answer counts even if the page can't be shown.
    let _ = write_browser_response(&mut sink, &title, &text).await;
    Some(result)
}

fn extract_query_string(request_line: &str) -> Option<&str> {
    // Request line: `GET /path?key=val HTTP/1.1\r\n`
    let path_and_query = request_line.split_whitespace().nth(1)?;
    let q_idx = path_and_query.find('?')?;
    Some(&path_and_query[q_idx + 1..])
}

fn parse_query_params(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((percent_decode(k), percent_decode(v)))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        match (first, tail) {
            (b'%', [hi, lo, after @ ..]) => match (hex_value(*hi), hex_value(*lo)) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    rest = after;
                }
                _ => out.push(b'%'),
            },
            (b'+', _) => out.push(b' '),
            _ => out.push(*first),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn write_browser_response<W: AsyncWriteExt + Unpin>(
    sink: &mut W,
    title: &str,
    body_text: &str,
) -> io::Result<()> {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (title, body_text) = (escape(title), escape(body_text));
    let html = format!(
        "<!doctype html><html><head><meta charset=utf-8><title>{title}</title></head>\
         <body style=\"font-family:system-ui,sans-serif;max-width:40rem;margin:2rem auto;padding:2rem;\">\
         <h1>{title}</h1><p>{body_text}</p></body></html>",
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {}",
        html.len(),
        html,
    );
    sink.write_all(response.as_bytes()).await?;
    sink.flush().await
}

/// End-to-end `auth init` runner, called by the tools' CLIs. Returns `Ok(())` on a successful token save;
/// any error in the chain surfaces unchanged with operator-
/// actionable context.
///
/// `callback_timeout` defaults to 5 minutes when called from
/// the CLI; the longer window accommodates a slow consent flow
/// (operator typing 2FA codes, re-authing, etc).
pub async fn run_auth_init(
    service: Service,
    config: &OAuthConfig,
    token_path: &std::path::Path,
    callback_timeout: Duration,
    state_token: &str,
) -> Result<(), InitError> {
    let port = parse_loopback_port(&config.redirect_uri)?;
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|source| InitError::BindFailed { port, source })?;

    let consent_url = build_consent_url(config, state_token);
    println!(
        "\n\
         Aivyx PA {} — OAuth consent required\n\
         ------------------------------------\n\
         Open this URL in your browser:\n\n  {consent_url}\n\n\
         After granting consent, Google will redirect you to\n\
         {} — the loopback listener is waiting.\n",
        service.title,
        config.redirect_uri,
    );

    let capture = await_callback(service, listener, callback_timeout).await?;
    if capture.state != state_token {
        return Err(InitError::StateMismatch {
            expected: state_token.to_string(),
            got: capture.state,
        });
    }

    let client = crate::http_client();
    let tokens =
        exchange_code(&client, GOOGLE_TOKEN_ENDPOINT, config, &capture.code).await?;
    save_tokens(token_path, &tokens).await?;
    println!(
        "Tokens saved to {token_path:?}.\n\
         Granted scope: {}\n\
         Run `{} auth status` to inspect.",
        tokens.granted_scope,
        service.command,
    );
    Ok(())
}

/// Generate a fresh CSRF state token. UUID v4 — random enough
/// for loopback-bound OAuth flows; not cryptographically perfect
/// but the loopback redirect URI binding already provides the
/// load-bearing constraint (an attacker can't redirect Google
/// to a non-loopback URI without the operator's OAuth app
/// configuration cooperating).
pub fn generate_state_token() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const TEST: Service = Service { title: "Test", command: "aivyx-test" };

    fn sample_config() -> OAuthConfig {
        OAuthConfig::new(
            "id.apps.googleusercontent.com",
            "GOCSPX-secret",
            "http://127.0.0.1:8088/cb",
        )
        .with_scopes(["https://www.googleapis.com/auth/gmail.readonly"])
    }

    #[test]
    fn build_consent_url_includes_all_required_params() {
        let url = build_consent_url(&sample_config(), "STATE-X");
        assert!(url.starts_with(GOOGLE_AUTH_ENDPOINT));
        assert!(url.contains("client_id=id.apps.googleusercontent.com"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("prompt=consent"));
        assert!(url.contains("state=STATE-X"));
        // redirect_uri is percent-encoded.
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8088%2Fcb"));
        // Scopes are space-delimited inside the encoded scope param.
        assert!(url.contains("scope=https%3A%2F%2Fwww.googleapis.com"));
    }

    #[test]
    fn parse_loopback_port_accepts_127_0_0_1() {
        let p =
            parse_loopback_port("http://127.0.0.1:8088/cb").expect("parse");
        assert_eq!(p, 8088);
    }

    #[test]
    fn parse_loopback_port_accepts_localhost() {
        let p = parse_loopback_port("http://localhost:54321/oauth").expect("parse");
        assert_eq!(p, 54321);
    }

    #[test]
    fn parse_loopback_port_rejects_non_loopback() {
        match parse_loopback_port("http://example.com:80/cb") {
            Err(InitError::NonLoopbackRedirect(host)) => {
                assert_eq!(host, "example.com");
            }
            other => panic!("expected NonLoopbackRedirect; got {other:?}"),
        }
    }

    #[test]
    fn parse_loopback_port_rejects_https() {
        match parse_loopback_port("https://127.0.0.1:443/cb") {
            Err(InitError::BadRedirectUri(_)) => {}
            other => panic!("expected BadRedirectUri; got {other:?}"),
        }
    }

    #[test]
    fn parse_loopback_port_rejects_missing_port() {
        match parse_loopback_port("http://127.0.0.1/cb") {
            Err(InitError::BadRedirectUri(_)) => {}
            other => panic!("expected BadRedirectUri; got {other:?}"),
        }
    }

    #[test]
    fn percent_decode_handles_typical_escapes() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("a%2Fb"), "a/b");
        assert_eq!(percent_decode("plain"), "plain");
        assert_eq!(percent_decode("a+b"), "a b");
    }

    #[test]
    fn parse_query_params_extracts_all_pairs() {
        let p = parse_query_params("code=ABC&state=XYZ&scope=read%20write");
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], ("code".to_string(), "ABC".to_string()));
        assert_eq!(p[1], ("state".to_string(), "XYZ".to_string()));
        assert_eq!(p[2], ("scope".to_string(), "read write".to_string()));
    }

    #[test]
    fn extract_query_string_from_get_request() {
        let line = "GET /cb?code=X&state=Y HTTP/1.1\r\n";
        assert_eq!(extract_query_string(line), Some("code=X&state=Y"));
    }

    #[test]
    fn extract_query_string_returns_none_without_question_mark() {
        let line = "GET /cb HTTP/1.1\r\n";
        assert!(extract_query_string(line).is_none());
    }

    #[test]
    fn generate_state_token_returns_unique_values() {
        let a = generate_state_token();
        let b = generate_state_token();
        assert_ne!(a, b);
        assert!(a.len() >= 16); // UUID v4 is 36 chars w/ hyphens.
    }

    #[tokio::test]
    async fn await_callback_captures_code_and_state() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        // Send a fake browser GET to the listener.
        tokio::spawn(async move {
            // Give the listener a tick to await.accept.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut stream =
                tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
            let req = "GET /cb?code=AUTH-X&state=STATE-X HTTP/1.1\r\n\
                       Host: 127.0.0.1\r\n\
                       \r\n";
            stream.write_all(req.as_bytes()).await.unwrap();
            // Read the response so the listener's write completes.
            let mut buf = vec![0u8; 4096];
            let _ = stream.read(&mut buf).await;
        });

        let capture = await_callback(TEST, listener, Duration::from_secs(2))
            .await
            .expect("capture");
        assert_eq!(capture.code, "AUTH-X");
        assert_eq!(capture.state, "STATE-X");
    }

    #[tokio::test]
    async fn await_callback_surfaces_google_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut stream =
                tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
            let req = "GET /cb?error=access_denied&error_description=user%20said%20no HTTP/1.1\r\n\
                       Host: 127.0.0.1\r\n\
                       \r\n";
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = vec![0u8; 4096];
            let _ = stream.read(&mut buf).await;
        });

        match await_callback(TEST, listener, Duration::from_secs(2)).await {
            Err(InitError::GoogleCallbackError { error, description }) => {
                assert_eq!(error, "access_denied");
                assert_eq!(description.as_deref(), Some("user said no"));
            }
            other => panic!("expected GoogleCallbackError; got {other:?}"),
        }
    }

    #[tokio::test]
    async fn await_callback_times_out_when_nothing_arrives() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        match await_callback(TEST, listener, Duration::from_millis(100)).await {
            Err(InitError::CallbackTimeout(d)) => {
                assert_eq!(d, Duration::from_millis(100));
            }
            other => panic!("expected CallbackTimeout; got {other:?}"),
        }
    }

    #[tokio::test]
    async fn await_callback_rejects_missing_code() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut stream =
                tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap();
            // state present, code missing
            let req = "GET /cb?state=XYZ HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = vec![0u8; 1024];
            let _ = stream.read(&mut buf).await;
        });

        match await_callback(TEST, listener, Duration::from_secs(2)).await {
            Err(InitError::CallbackMissingParam(field)) => assert_eq!(field, "code"),
            other => panic!("expected CallbackMissingParam; got {other:?}"),
        }
    }

    /// Send `request` to the listener; returns the page.
    async fn browse(port: u16, request: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut page = String::new();
        let _ = stream.read_to_string(&mut page).await;
        page
    }

    #[tokio::test]
    async fn other_connections_of_the_browser_do_not_end_the_sign_in() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let wait = tokio::spawn(await_callback(TEST, listener, Duration::from_secs(5)));
        // Opened ahead of time and never used, as browsers do.
        let _idle = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        drop(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        browse(port, "GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n").await;
        let page = browse(port, "GET /cb?code=C&state=S HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(page.contains("Aivyx PA Test"), "{page}");
        let got = wait.await.unwrap().expect("captured");
        assert_eq!((got.code.as_str(), got.state.as_str()), ("C", "S"));
    }

    #[tokio::test]
    async fn an_error_from_the_address_is_shown_as_text() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let wait = tokio::spawn(await_callback(TEST, listener, Duration::from_secs(5)));
        let page =
            browse(port, "GET /cb?error=%3Cscript%3Ex HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(page.contains("&lt;script&gt;x") && !page.contains("<script>"), "{page}");
        assert!(wait.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn a_huge_claimed_body_is_not_waited_for() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let wait = tokio::spawn(await_callback(TEST, listener, Duration::from_secs(2)));
        let request =
            "GET /cb?code=C&state=S HTTP/1.1\r\nContent-Length: 999999999\r\n\r\n";
        browse(port, request).await;
        assert!(wait.await.unwrap().is_ok());
    }

    #[test]
    fn percent_decode_reads_utf8() {
        assert_eq!(percent_decode("Zo%C3%AB"), "Zo\u{eb}");
        assert_eq!(percent_decode("100%"), "100%");
    }
}

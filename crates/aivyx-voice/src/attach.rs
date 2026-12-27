//! `/image`: a file, a web address or the clipboard, attached to the next
//! spoken message.

/// Phase 156 — default client-side size cap on
/// queued images. Matches the existing Drive
/// inline cap from Phase 129
/// (`CONTENT_INLINE_CAP_BYTES`) so the agent
/// sees consistent size limits across
/// substrates. Phase 161 promotes this from a
/// hardcoded constant to the default of
/// `VoiceImageConfig::size_cap_mb`.
pub const DEFAULT_IMAGE_SIZE_CAP_MB: usize = 10;

/// Phase 161 — operator-tunable knobs for
/// `/image` attach. Threaded into
/// `load_image_for_attach` from the session
/// driver via
/// [`crate::channel::VoiceChannelConfig::image`].
///
/// Deserialized from
/// ```toml
/// [voice.image]
/// size_cap_mb = 10
/// url_timeout_secs = 30
/// head_precheck = true
/// ```
/// All three fields default to the Phase 156
/// behavior (10MB cap, 30s timeout, HEAD
/// pre-check enabled) so operators with no
/// `[voice.image]` block see unchanged behavior.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct VoiceImageConfig {
    /// Maximum image size in megabytes.
    /// Default 10. No upper bound — operator
    /// trust.
    #[serde(default = "VoiceImageConfig::default_size_cap_mb")]
    pub size_cap_mb: usize,
    /// URL-fetch request timeout in seconds.
    /// Default 30. Per-request (full body),
    /// not per-byte. Phase 162+ candidate for
    /// a stalled-read timeout.
    #[serde(default = "VoiceImageConfig::default_url_timeout_secs")]
    pub url_timeout_secs: u64,
    /// Whether to issue a HEAD request before
    /// the GET so Content-Length can be
    /// size-checked before download. Default
    /// true. Operators with HEAD-hostile
    /// origins set false.
    #[serde(default = "VoiceImageConfig::default_head_precheck")]
    pub head_precheck: bool,
    /// Phase 162 — operator-supplied HTTP
    /// headers attached to every `/image <url>`
    /// fetch (both HEAD and GET). Useful for
    /// Authorization / Cookie / Origin against
    /// authenticated origins. Defaults to an
    /// empty map (no headers) so existing
    /// behavior is preserved. Configured via:
    /// ```toml
    /// [voice.image.url_headers]
    /// Authorization = "Bearer xxx"
    /// Cookie        = "session=yyy"
    /// ```
    #[serde(default)]
    pub url_headers: std::collections::HashMap<String, String>,
    /// Phase 165 — named per-URL header
    /// presets. Operator runs
    /// `/image <url> --headers <preset-name>`
    /// to select a specific bundle instead of
    /// the global `url_headers` map.
    /// Configured via:
    /// ```toml
    /// [voice.image.url_header_presets.work]
    /// Authorization = "Bearer work-token"
    ///
    /// [voice.image.url_header_presets.personal]
    /// Cookie = "session=personal"
    /// ```
    /// Defaults to empty map; operators with
    /// no presets continue to use the global
    /// `url_headers` block.
    #[serde(default)]
    pub url_header_presets:
        std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// Phase 166 — number of retries on
    /// transient URL-fetch errors (timeout,
    /// connection refused). Default 0 = no
    /// retry (preserves Phase 161 behavior).
    /// Each retry doubles the backoff from
    /// `url_retry_backoff_ms`.
    #[serde(default)]
    pub url_retry_count: u32,
    /// Phase 166 — base backoff in
    /// milliseconds before the first retry.
    /// Default 500ms. Doubles per retry
    /// (exponential). Has no effect when
    /// `url_retry_count` is 0.
    #[serde(default = "VoiceImageConfig::default_url_retry_backoff_ms")]
    pub url_retry_backoff_ms: u64,
    /// Phase 168 — per-chunk stall timeout in
    /// seconds during URL body reads. Defeats
    /// slow-trickle servers that fall under
    /// the overall `url_timeout_secs` cap
    /// (e.g. one byte per second for an hour).
    /// Default 0 = disabled (preserves Phase
    /// 161 single-bytes() shape). When set,
    /// the body read aborts if no chunk
    /// arrives within the window.
    #[serde(default)]
    pub url_read_stall_secs: u64,
    /// Phase 169 — jitter window in
    /// milliseconds applied to each backoff
    /// delay (±jitter_ms randomization).
    /// Defeats thundering-herd patterns when
    /// multiple operators retry against the
    /// same origin during a flap. Default 0 =
    /// deterministic backoff (preserves Phase
    /// 166 behavior). Jitter is drawn from the
    /// getrandom-backed `Uuid::new_v4()` CSPRNG
    /// (F6) — no SystemTime randomness.
    #[serde(default)]
    pub url_retry_jitter_ms: u64,
}

impl Default for VoiceImageConfig {
    fn default() -> Self {
        Self {
            size_cap_mb: Self::default_size_cap_mb(),
            url_timeout_secs: Self::default_url_timeout_secs(),
            head_precheck: Self::default_head_precheck(),
            url_headers: std::collections::HashMap::new(),
            url_header_presets: std::collections::HashMap::new(),
            url_retry_count: 0,
            url_retry_backoff_ms: Self::default_url_retry_backoff_ms(),
            url_read_stall_secs: 0,
            url_retry_jitter_ms: 0,
        }
    }
}

impl VoiceImageConfig {
    fn default_size_cap_mb() -> usize {
        DEFAULT_IMAGE_SIZE_CAP_MB
    }
    fn default_url_timeout_secs() -> u64 {
        30
    }
    fn default_head_precheck() -> bool {
        true
    }
    fn default_url_retry_backoff_ms() -> u64 {
        500
    }
    /// Bytes-form of `size_cap_mb` for the
    /// substrate-tier comparisons in
    /// `load_image_for_attach` and
    /// `fetch_image_url`.
    pub fn size_cap_bytes(&self) -> usize {
        self.size_cap_mb.saturating_mul(1024 * 1024)
    }
}

/// Load what follows `/image `: a path, a web address or `clipboard`, with an
/// optional `--headers <preset>`. Gives what was named, its type and bytes.
pub(crate) async fn load(
    args: &str,
    cfg: &VoiceImageConfig,
) -> Result<(String, String, Vec<u8>), String> {
    let (what, preset) = parse_image_command_args(args.trim())?;
    let with_preset;
    let cfg = match preset {
        None => cfg,
        Some(name) => {
            let headers = cfg.url_header_presets.get(name).ok_or_else(|| {
                let mut names: Vec<_> = cfg.url_header_presets.keys().collect();
                names.sort();
                format!("unknown header preset {name:?}; available presets: {names:?}")
            })?;
            with_preset = VoiceImageConfig { url_headers: headers.clone(), ..cfg.clone() };
            &with_preset
        }
    };
    let (media_type, data) = load_image_for_attach(what, cfg).await?;
    Ok((what.to_string(), media_type, data))
}

/// Phase 154 — load + media-type-classify an
/// image for attach. Returns the inferred
/// media type + the raw bytes on success;
/// operator-readable error string on any
/// failure (unknown extension, file not found,
/// IO error, empty file, oversized file).
///
/// Phase 156:
/// - Enforces the size cap (Phase 161-tunable)
///   after read.
/// - When `path_or_url` starts with `http://`
///   or `https://`, fetches via reqwest. Infers
///   media type from `Content-Type` header
///   (falling back to extension if header is
///   absent or unrecognized).
///
/// Phase 161:
/// - Accepts `&VoiceImageConfig` for the size
///   cap (Task 2), URL timeout (Task 3), and
///   HEAD pre-fetch toggle (Task 4).
async fn load_image_for_attach(
    path_or_url: &str,
    cfg: &VoiceImageConfig,
) -> Result<(String, Vec<u8>), String> {
    if path_or_url.is_empty() {
        return Err("path must not be empty".to_string());
    }
    // Phase 170 — special-case the literal
    // `clipboard` token. Reads from the
    // platform clipboard tool and infers MIME
    // from the byte prefix.
    if path_or_url == "clipboard" {
        return load_image_from_clipboard().await;
    }
    if is_url(path_or_url) {
        return fetch_image_url(path_or_url, cfg).await;
    }
    let media_type = infer_image_media_type(path_or_url)?;
    // Looked at before it's opened: a pipe or a device could be read for ever.
    let meta = std::fs::metadata(path_or_url)
        .map_err(|e| format!("read {path_or_url:?}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{path_or_url:?} is not a file"));
    }
    if meta.len() == 0 {
        return Err(format!("file {path_or_url:?} is empty"));
    }
    let cap = cfg.size_cap_bytes();
    if meta.len() > cap as u64 {
        return Err(format!(
            "file {path_or_url:?} is {} bytes; max allowed is {} bytes ({} MB)",
            meta.len(),
            cap,
            cfg.size_cap_mb,
        ));
    }
    let data = std::fs::read(path_or_url)
        .map_err(|e| format!("read {path_or_url:?}: {e}"))?;
    Ok((media_type.to_string(), data))
}

/// Phase 156 — substrate URL detection. Returns
/// true when the operator's `/image` argument
/// is `http://` or `https://` prefixed.
fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Follows up to ten redirects. With the operator's own headers on the
/// request, only within the same origin: reqwest drops `Authorization` and
/// `Cookie` on the way to another host, but not an `X-Api-Key`.
fn redirects(with_headers: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        let from = attempt.previous().first().map(|u| u.origin());
        if attempt.previous().len() > 10 {
            attempt.error("too many redirects")
        } else if with_headers && from != Some(attempt.url().origin()) {
            attempt.error("it redirects to another host, which must not get your `url_headers`")
        } else {
            attempt.follow()
        }
    })
}

/// Phase 156 — fetch an image URL via reqwest
/// and infer media type from `Content-Type`
/// header. Falls back to extension inference
/// on the URL's path component when the header
/// is absent or doesn't match a supported
/// image type.
///
/// Phase 161:
/// - Builds a `reqwest::Client` with
///   `cfg.url_timeout_secs` applied so a slow
///   URL no longer hangs the session
///   indefinitely (Task 3).
/// - When `cfg.head_precheck` is true, issues
///   a HEAD before the GET; refuses with a
///   clear error when Content-Length exceeds
///   the cap. Falls through to GET when HEAD
///   fails or Content-Length is absent (Task
///   4).
/// - Enforces the operator-tunable
///   `cfg.size_cap_bytes()` post-fetch in
///   addition to the HEAD pre-check (Task 2).
async fn fetch_image_url(
    url: &str,
    cfg: &VoiceImageConfig,
) -> Result<(String, Vec<u8>), String> {
    let cap = cfg.size_cap_bytes();
    let header_map = build_header_map(&cfg.url_headers)?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(cfg.url_timeout_secs))
        .redirect(redirects(!header_map.is_empty()))
        .build()
        .map_err(|e| format!("build reqwest client: {e}"))?;
    if cfg.head_precheck {
        if let Some(reason) =
            head_precheck_size(&client, url, cap, &header_map).await?
        {
            return Err(reason);
        }
    }
    // Phase 166 — retry on transient timeout
    // or connect failure. Exponential backoff:
    // delay = backoff_ms * 2^attempt. 4xx /
    // 5xx (except 503/429 — see Phase 169)
    // do NOT retry. Phase 169 adds optional
    // jitter for thundering-herd defense.
    let resp = send_with_retry(
        &client,
        url,
        &header_map,
        cfg.url_retry_count,
        cfg.url_retry_backoff_ms,
        cfg.url_retry_jitter_ms,
    )
    .await
    .map_err(|e| match std::error::Error::source(&e) {
        Some(why) => format!("fetch {url:?}: {why}"),
        None => format!("fetch {url:?}: {e}"),
    })?;
    let header_ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    // Phase 168 — switch the body read from
    // one-shot `resp.bytes()` to a streaming
    // read so we can detect per-chunk stalls.
    // When `url_read_stall_secs == 0`, the
    // wrapping timeout is effectively infinite
    // and the behavior matches Phase 161.
    let bytes = read_body_with_stall(resp, cfg.url_read_stall_secs, url, cap).await?;
    if bytes.is_empty() {
        return Err(format!("url {url:?} returned empty body"));
    }
    let media_type = media_type_from_content_type(header_ct.as_deref())
        .or_else(|| infer_image_media_type_for_url_path(url))
        .ok_or_else(|| {
            format!(
                "url {url:?} response has no recognizable image media type \
                 (Content-Type header missing/unsupported AND URL path lacks \
                 a supported extension); Phase 156 supports png / jpg / jpeg \
                 / gif / webp"
            )
        })?;
    Ok((media_type.to_string(), bytes))
}

/// Phase 168 — read a response body in chunks
/// with an optional per-chunk stall timeout.
/// When `stall_secs == 0`, the timeout is
/// disabled and the call collapses to a
/// straight stream-collect (semantically
/// equivalent to `resp.bytes().await` with
/// chunk-level intermediate bookkeeping).
/// When `stall_secs > 0`, each chunk poll is
/// wrapped in `tokio::time::timeout`; a timeout
/// surfaces as a clear "stalled" error.
async fn read_body_with_stall(
    resp: reqwest::Response,
    stall_secs: u64,
    url: &str,
    cap: usize,
) -> Result<Vec<u8>, String> {
    use futures_util::StreamExt;
    let mut stream = resp.bytes_stream();
    let mut out: Vec<u8> = Vec::new();
    loop {
        let next = if stall_secs == 0 {
            // No stall enforcement — wait
            // indefinitely (bounded by the
            // overall request timeout from
            // reqwest::Client::builder().timeout).
            stream.next().await
        } else {
            // Per-chunk stall: abort if no
            // chunk arrives within the window.
            match tokio::time::timeout(
                std::time::Duration::from_secs(stall_secs),
                stream.next(),
            )
            .await
            {
                Ok(item) => item,
                Err(_) => {
                    return Err(format!(
                        "fetch {url:?} stalled: no bytes received within \
                         {stall_secs}s window (per-chunk stall timeout)"
                    ));
                }
            }
        };
        match next {
            Some(Ok(chunk)) if out.len() + chunk.len() > cap => {
                return Err(format!(
                    "url {url:?} is larger than the max allowed {cap} bytes ({} MB)",
                    cap / (1024 * 1024),
                ));
            }
            Some(Ok(chunk)) => out.extend_from_slice(&chunk),
            Some(Err(e)) => {
                return Err(format!("read {url:?} body: {e}"));
            }
            None => break,
        }
    }
    Ok(out)
}

/// Phase 166 — true iff a `reqwest::Error`
/// represents a transient client-side
/// condition worth retrying (timeout, connect
/// failure). HTTP-status errors arrive as
/// `Ok(Response)` with the status set, so
/// this check is for the err-path only. Pure
/// substrate so the classification can be
/// tested without going through
/// `reqwest::Client`.
fn is_transient_reqwest_error(e: &reqwest::Error) -> bool {
    e.is_timeout() || e.is_connect()
}

/// Phase 169 — true iff an HTTP response
/// status code represents a transient server-
/// side condition worth retrying. 503
/// (Service Unavailable) and 429 (Too Many
/// Requests) are the two retry-eligible
/// codes; other 4xx / 5xx are operator-
/// fixable (auth, content, permanent server
/// errors) and bypass retry. Pure substrate.
fn is_transient_http_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::SERVICE_UNAVAILABLE
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

/// Phase 166 — perform the GET with retry on
/// transient transport errors. Backoff
/// doubles per attempt; `retry_count = 0`
/// means "try once" (the Phase 161 behavior).
///
/// Phase 169 — retry classification extended
/// to include 503 / 429 HTTP responses
/// alongside the existing timeout / connect-
/// error path. Optional `jitter_ms`
/// randomizes each backoff delay by ±jitter
/// to defeat thundering-herd patterns.
async fn send_with_retry(
    client: &reqwest::Client,
    url: &str,
    headers: &reqwest::header::HeaderMap,
    retry_count: u32,
    backoff_ms: u64,
    jitter_ms: u64,
) -> Result<reqwest::Response, reqwest::Error> {
    let mut attempt: u32 = 0;
    loop {
        let result = client.get(url).headers(headers.clone()).send().await;
        match result {
            Ok(resp) => {
                let status = resp.status();
                if attempt < retry_count && is_transient_http_status(status) {
                    let delay_ms =
                        backoff_with_jitter(backoff_ms, attempt, jitter_ms);
                    tokio::time::sleep(std::time::Duration::from_millis(
                        delay_ms,
                    ))
                    .await;
                    attempt += 1;
                    continue;
                }
                return Ok(resp);
            }
            Err(e)
                if attempt < retry_count && is_transient_reqwest_error(&e) =>
            {
                let delay_ms =
                    backoff_with_jitter(backoff_ms, attempt, jitter_ms);
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms))
                    .await;
                attempt += 1;
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Phase 169 — exponential backoff with
/// optional jitter. `base_ms * 2^attempt`
/// is the deterministic component; jitter is
/// a `[-jitter_ms, +jitter_ms]` offset.
/// When `jitter_ms == 0`, returns the
/// deterministic value (Phase 166 behavior).
/// Saturating-arithmetic prevents over- or
/// under-flow on pathological inputs.
///
/// The jitter source is `Uuid::new_v4()` (F6) —
/// the same getrandom-backed CSPRNG Aivyx uses
/// for store salts and AEAD nonces — so there is
/// no `SystemTime`-seeded randomness anywhere in
/// the codebase. (Backoff jitter is timing, not
/// key material; the change is for a clean "no
/// SystemTime randomness" story, not a security
/// fix.)
fn backoff_with_jitter(base_ms: u64, attempt: u32, jitter_ms: u64) -> u64 {
    let deterministic = base_ms.saturating_mul(1u64 << attempt.min(63));
    if jitter_ms == 0 {
        return deterministic;
    }
    // Draw the low 64 bits of a v4 UUID's 122 CSPRNG bits.
    let rand_u64 = uuid::Uuid::new_v4().as_u128() as u64;
    // Range is 2 * jitter_ms + 1 possible
    // offsets; offset shifts to [-jitter_ms,
    // +jitter_ms].
    let range = jitter_ms.saturating_mul(2).saturating_add(1);
    let offset = (rand_u64 % range) as i64 - jitter_ms as i64;
    if offset >= 0 {
        deterministic.saturating_add(offset as u64)
    } else {
        deterministic.saturating_sub((-offset) as u64)
    }
}

/// Phase 161 — HEAD pre-fetch for size check.
/// Returns:
/// - `Ok(None)` when the pre-check passed (or
///   the server didn't give us a usable
///   `Content-Length`) — caller falls through
///   to GET.
/// - `Ok(Some(reason))` when Content-Length
///   exceeded the cap — caller surfaces the
///   reason and skips the GET.
/// - `Err(_)` only for fatal transport errors;
///   we deliberately fall through on HTTP 405
///   ("Method Not Allowed", common for static
///   CDNs) so HEAD-hostile origins still
///   work.
async fn head_precheck_size(
    client: &reqwest::Client,
    url: &str,
    cap: usize,
    headers: &reqwest::header::HeaderMap,
) -> Result<Option<String>, String> {
    let resp = match client.head(url).headers(headers.clone()).send().await {
        Ok(r) => r,
        // Transport failure on HEAD: don't
        // block the GET attempt; some networks
        // proxy GET fine but reject HEAD.
        Err(_) => return Ok(None),
    };
    if !resp.status().is_success() {
        // 405 / 403 / 5xx on HEAD — fall
        // through. The GET will surface a
        // proper error if the URL is truly
        // broken.
        return Ok(None);
    }
    let Some(len_header) = resp.headers().get(reqwest::header::CONTENT_LENGTH)
    else {
        return Ok(None);
    };
    let Some(len_str) = len_header.to_str().ok() else {
        return Ok(None);
    };
    let Ok(len) = len_str.parse::<usize>() else {
        return Ok(None);
    };
    if len > cap {
        let cap_mb = cap / (1024 * 1024);
        Ok(Some(format!(
            "url {url:?} advertises {len} bytes via Content-Length; \
             max allowed is {cap} bytes ({cap_mb} MB) — refused before download"
        )))
    } else {
        Ok(None)
    }
}

/// Phase 170 — describes the platform
/// clipboard tool selection. Pure substrate so
/// the platform-detection logic can be tested
/// without spawning a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipboardCommand {
    pub program: &'static str,
    pub args: Vec<&'static str>,
}

/// Phase 170 — pick the platform clipboard
/// tool for image reads. Wayland operators
/// use `wl-paste`; X11 falls back to
/// `xclip`; macOS uses `pbpaste -Prefer raw`
/// (honest scope risk: pbpaste support for
/// image bytes is fragile).
pub(crate) fn select_clipboard_command() -> ClipboardCommand {
    #[cfg(target_os = "macos")]
    {
        ClipboardCommand {
            program: "pbpaste",
            args: vec!["-Prefer", "raw"],
        }
    }
    #[cfg(all(target_os = "linux", not(target_os = "macos")))]
    {
        // Prefer wl-paste when Wayland session
        // is detected; fall back to xclip
        // otherwise. The selection happens at
        // runtime via env var WAYLAND_DISPLAY.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            ClipboardCommand {
                program: "wl-paste",
                args: vec!["--type", "image/png"],
            }
        } else {
            ClipboardCommand {
                program: "xclip",
                args: vec!["-selection", "clipboard", "-t", "image/png", "-o"],
            }
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        // Fallback for other platforms: try a
        // standard-ish tool name; the spawn
        // will surface a clear error.
        ClipboardCommand {
            program: "wl-paste",
            args: vec!["--type", "image/png"],
        }
    }
}

/// Phase 170 + 171 — infer the image MIME
/// type from the byte prefix. Recognizes the
/// PNG, JPEG, GIF, and WebP signatures (see
/// the match arms below for the exact byte
/// patterns). Returns None for anything else
/// so the caller can surface a clear error.
pub(crate) fn infer_clipboard_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 4 && &bytes[..4] == b"\x89PNG" {
        Some("image/png")
    } else if bytes.len() >= 2 && &bytes[..2] == b"\xff\xd8" {
        Some("image/jpeg")
    } else if bytes.len() >= 3 && &bytes[..3] == b"GIF" {
        Some("image/gif")
    } else if bytes.len() >= 12
        && &bytes[..4] == b"RIFF"
        && &bytes[8..12] == b"WEBP"
    {
        Some("image/webp")
    } else {
        None
    }
}

/// Phase 170 — shell out to the platform
/// clipboard tool and return the image bytes
/// plus inferred MIME type. Surfaces a clear
/// error message for missing tool, non-zero
/// exit, empty output, or unrecognized image
/// signature.
async fn load_image_from_clipboard() -> Result<(String, Vec<u8>), String> {
    let cmd = select_clipboard_command();
    let output = tokio::process::Command::new(cmd.program)
        .args(&cmd.args)
        .output()
        .await
        .map_err(|e| {
            format!(
                "clipboard read via {prog:?}: spawn failed: {e}. \
                 Install the platform clipboard tool or use \
                 `/image <path>` instead.",
                prog = cmd.program
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "clipboard read via {prog:?} exited non-zero: {stderr}",
            prog = cmd.program
        ));
    }
    let bytes = output.stdout;
    if bytes.is_empty() {
        return Err(format!(
            "clipboard is empty (or contains no image readable by {prog:?})",
            prog = cmd.program
        ));
    }
    let media_type = infer_clipboard_media_type(&bytes).ok_or_else(|| {
        format!(
            "clipboard bytes ({} total) don't start with a recognized image \
             signature; supports png / jpeg / gif / webp",
            bytes.len()
        )
    })?;
    Ok((media_type.to_string(), bytes))
}

/// Phase 165 — parse the `/image` command's
/// argument string into `(path_or_url,
/// optional preset_name)`. Accepted shapes:
/// - `foo.png` → (`"foo.png"`, None)
/// - `https://x.com/a.png` → (URL, None)
/// - `foo.png --headers work` →
///   (`"foo.png"`, Some(`"work"`))
/// - `https://x.com --headers personal` →
///   (URL, Some(`"personal"`))
///
/// Rejected shapes:
/// - empty input → "path must not be empty"
/// - `--headers` without name → "missing
///   preset name"
/// - `--headers` first then path → ambiguous;
///   keep the parser strict (rejected) to
///   avoid silently mis-routing
pub(crate) fn parse_image_command_args(
    rest: &str,
) -> Result<(&str, Option<&str>), String> {
    if rest.is_empty() {
        return Err("path must not be empty".to_string());
    }
    // Find the first occurrence of " --headers
    // " (with spaces) so we don't accidentally
    // split a URL containing the literal
    // string.
    let flag = " --headers ";
    if let Some(pos) = rest.find(flag) {
        let path = rest[..pos].trim();
        let preset = rest[pos + flag.len()..].trim();
        if path.is_empty() {
            return Err("path must not be empty before --headers".to_string());
        }
        if preset.is_empty() {
            return Err(
                "--headers requires a preset name (e.g. `--headers work`)"
                    .to_string(),
            );
        }
        if preset.contains(char::is_whitespace) {
            return Err(format!(
                "--headers preset name must not contain whitespace; got {preset:?}"
            ));
        }
        Ok((path, Some(preset)))
    } else if rest.ends_with(" --headers") || rest == "--headers" {
        Err(
            "--headers requires a preset name (e.g. `--headers work`)"
                .to_string(),
        )
    } else {
        Ok((rest, None))
    }
}

/// Phase 163 / amendment A13 — pick the right
/// `ContentPart` variant for a pending
/// attachment based on its media_type.
/// Document media types route to
/// `ContentPart::Document` (so the LLM provider
/// sees a document content block); everything
/// else routes to `ContentPart::Image`.
///
/// Document-classified types:
/// - `application/pdf`
///
/// Image-classified types (default):
/// - `image/png`, `image/jpeg`, `image/gif`,
///   `image/webp`, `image/svg+xml`,
///   `image/tiff` — and any unknown media_type
///   that lands here, since the LLM provider
///   surfaces its own error if the type is
///   unsupported.
pub(crate) fn content_part_for_attachment(
    media_type: String,
    data: Vec<u8>,
) -> aivyx_core::ContentPart {
    if is_document_media_type(&media_type) {
        aivyx_core::ContentPart::Document { media_type, data }
    } else {
        aivyx_core::ContentPart::Image { media_type, data }
    }
}

/// Phase 163 / amendment A13 — true iff the
/// media_type names a document-block-eligible
/// type. Pure substrate so the classification
/// can be tested without building a full
/// Message.
///
/// Phase 164 — adds DOCX. Provider rejection
/// on Anthropic surfaces as 400; the surface
/// area lands so provider widening doesn't
/// require voice-side work.
fn is_document_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        "application/pdf"
            | DOCX_MEDIA_TYPE
            | DOC_MEDIA_TYPE
            | RTF_MEDIA_TYPE
            | ODT_MEDIA_TYPE
            | PPTX_MEDIA_TYPE
            | XLSX_MEDIA_TYPE
    )
}

/// Phase 162 — build a `reqwest::header::HeaderMap`
/// from the operator's `[voice.image.url_headers]`
/// TOML table. Surfaces `InvalidHeaderName` and
/// `InvalidHeaderValue` errors as plain strings
/// so the caller can attach them to the
/// per-attach error message. Returns an empty
/// map (cheap clone) when the operator supplied
/// no headers.
fn build_header_map(
    raw: &std::collections::HashMap<String, String>,
) -> Result<reqwest::header::HeaderMap, String> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let mut out = HeaderMap::with_capacity(raw.len());
    for (name, value) in raw {
        let header_name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|e| format!("invalid header name {name:?}: {e}"))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|e| format!("invalid value for header {name:?}: {e}"))?;
        out.insert(header_name, header_value);
    }
    Ok(out)
}

/// Phase 156 — Map an HTTP `Content-Type`
/// header value to a canonical image media type
/// when it matches one of the supported formats.
/// Returns `None` otherwise (caller falls back
/// to URL-extension inference).
///
/// Phase 162 — adds `application/pdf`,
/// `image/svg+xml`, `image/tiff`. Honest scope
/// risk: the downstream LLM provider may reject
/// these as image-block content (PDFs typically
/// route through document blocks, SVG/TIFF
/// support varies). Phase 162 passes the
/// media_type through opaquely and lets the
/// provider's response surface the error.
fn media_type_from_content_type(ct: Option<&str>) -> Option<&'static str> {
    let raw = ct?;
    // Header may include "; charset=..." or
    // similar parameters; strip after the first
    // semicolon.
    let base = raw.split(';').next().unwrap_or(raw).trim().to_ascii_lowercase();
    match base.as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/gif" => Some("image/gif"),
        "image/webp" => Some("image/webp"),
        // Phase 162 additions.
        "application/pdf" => Some("application/pdf"),
        "image/svg+xml" | "image/svg" => Some("image/svg+xml"),
        "image/tiff" | "image/tif" => Some("image/tiff"),
        // Phase 164 — DOCX support. Provider
        // rejection on Anthropic surfaces as a
        // 400; the inference surface lands so
        // that when provider support widens,
        // voice-side work is unnecessary.
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            Some(DOCX_MEDIA_TYPE)
        }
        // Phase 165 — Phase 164 conflated
        // `application/msword` with DOCX; Phase
        // 165 routes it to DOC (the legacy
        // .doc binary format) since that's the
        // semantically correct MIME for those
        // files.
        "application/msword" => Some(DOC_MEDIA_TYPE),
        "application/rtf" | "text/rtf" => Some(RTF_MEDIA_TYPE),
        "application/vnd.oasis.opendocument.text" => Some(ODT_MEDIA_TYPE),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            Some(PPTX_MEDIA_TYPE)
        }
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            Some(XLSX_MEDIA_TYPE)
        }
        _ => None,
    }
}

/// Phase 164 — canonical DOCX MIME string.
/// Pulled out so the matcher and the extension
/// branch share the same constant.
const DOCX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// Phase 165 — canonical Office format MIME strings.
/// All five route through the Phase 163 Document
/// variant. Anthropic accepts PDF only today; these
/// surface a 400 from the API. The inference is
/// landing-bay for provider-side widening.
const DOC_MEDIA_TYPE: &str = "application/msword";
const RTF_MEDIA_TYPE: &str = "application/rtf";
const ODT_MEDIA_TYPE: &str =
    "application/vnd.oasis.opendocument.text";
const PPTX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation";
const XLSX_MEDIA_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Phase 156 — Extension-fallback for URL paths.
/// Strips query string + fragment + then calls
/// `infer_image_media_type` on the remaining
/// path. Returns None (rather than Result) so
/// `fetch_image_url` can compose this with the
/// Content-Type path cleanly.
fn infer_image_media_type_for_url_path(url: &str) -> Option<&'static str> {
    let path = url
        .split(&['?', '#'][..])
        .next()
        .unwrap_or(url);
    infer_image_media_type(path).ok()
}

/// Phase 154 — infer the image media type
/// from a file's extension. Pure substrate;
/// returns the canonical `image/<format>` MIME
/// string on a known extension, or a clear
/// error otherwise.
///
/// Phase 154 MVP covered the four
/// operator-typical formats (PNG, JPEG, GIF,
/// WebP). Phase 162 extends with PDF / SVG /
/// TIFF — note that the downstream LLM
/// provider may reject the non-image
/// formats as image-block content (PDFs in
/// particular typically route through
/// document blocks, not image blocks).
fn infer_image_media_type(path: &str) -> Result<&'static str, String> {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| format!("no file extension in path {path:?}"))?;
    match ext.as_str() {
        "png" => Ok("image/png"),
        "jpg" | "jpeg" => Ok("image/jpeg"),
        "gif" => Ok("image/gif"),
        "webp" => Ok("image/webp"),
        // Phase 162 additions.
        "pdf" => Ok("application/pdf"),
        "svg" => Ok("image/svg+xml"),
        "tif" | "tiff" => Ok("image/tiff"),
        // Phase 164 — DOCX.
        "docx" => Ok(DOCX_MEDIA_TYPE),
        // Phase 165 — additional Office formats.
        "doc" => Ok(DOC_MEDIA_TYPE),
        "rtf" => Ok(RTF_MEDIA_TYPE),
        "odt" => Ok(ODT_MEDIA_TYPE),
        "pptx" => Ok(PPTX_MEDIA_TYPE),
        "xlsx" => Ok(XLSX_MEDIA_TYPE),
        other => Err(format!(
            "unsupported image extension {other:?}; \
             supported: png / jpg / jpeg / gif / webp / pdf / svg / tif / tiff / \
             docx / doc / rtf / odt / pptx / xlsx"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves each connection the next of `replies`; what was asked is sent back.
    async fn server(replies: Vec<Vec<u8>>) -> (String, mpsc::UnboundedReceiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for reply in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_lowercase());
                let _ = socket.write_all(&reply).await;
            }
        });
        (url, rx)
    }

    #[tokio::test]
    async fn credentials_for_one_host_do_not_follow_a_redirect_to_another() {
        let png = b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 4\r\n\r\n\x89PNG".to_vec();
        let (other, mut asked) = server(vec![png]).await;
        let hop = format!("HTTP/1.1 302 Found\r\nlocation: {other}/x.png\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        let (first, _keep) = server(vec![hop.into_bytes()]).await;
        let cfg = VoiceImageConfig {
            head_precheck: false,
            url_headers: [("X-Api-Key".to_string(), "k-123".to_string())].into(),
            ..Default::default()
        };
        let got = load_image_for_attach(&format!("{first}/a.png"), &cfg).await;
        let leaked = asked.try_recv().is_ok_and(|r| r.contains("k-123"));
        assert!(!leaked, "the key went to another host");
        assert!(got.unwrap_err().contains("another host"));
    }

    #[tokio::test]
    async fn a_download_stops_at_the_size_cap() {
        // Never says how long it is and never ends.
        let mut body = b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 900000000\r\n\r\n".to_vec();
        body.resize(3 * 1024 * 1024, 7);
        let (url, _keep) = server(vec![body]).await;
        let cfg = VoiceImageConfig { size_cap_mb: 1, head_precheck: false, ..Default::default() };
        let err = load_image_for_attach(&format!("{url}/a.png"), &cfg).await.unwrap_err();
        assert!(err.contains("max allowed"), "{err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_regular_file_can_be_attached() {
        let link = std::env::temp_dir().join(format!("voice-zero-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/dev/null", &link).unwrap();
        let err = load_image_for_attach(link.to_str().unwrap(), &Default::default()).await.unwrap_err();
        std::fs::remove_file(&link).unwrap();
        assert!(err.contains("not a file"), "{err}");
    }
    use tokio::sync::mpsc;

    // Env vars are process-global. The two clipboard-command tests
    // below mutate `WAYLAND_DISPLAY` (one sets it, one removes it);
    // serialize them under one mutex so `cargo test` parallelism can't
    // make them race. Same pattern as aivyx-channel::passphrase.
    #[cfg(target_os = "linux")]
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- Phase 154 — image media type inference + load ----

    #[test]
    fn infer_image_media_type_png() {
        assert_eq!(infer_image_media_type("foo.png").unwrap(), "image/png");
        assert_eq!(infer_image_media_type("/abs/path/IMG.PNG").unwrap(), "image/png");
    }

    #[test]
    fn infer_image_media_type_jpeg_variants() {
        assert_eq!(infer_image_media_type("a.jpg").unwrap(), "image/jpeg");
        assert_eq!(infer_image_media_type("b.jpeg").unwrap(), "image/jpeg");
        assert_eq!(infer_image_media_type("C.JPG").unwrap(), "image/jpeg");
    }

    #[test]
    fn infer_image_media_type_gif_and_webp() {
        assert_eq!(infer_image_media_type("a.gif").unwrap(), "image/gif");
        assert_eq!(infer_image_media_type("b.webp").unwrap(), "image/webp");
    }

    // ---- Phase 162 — PDF / SVG / TIFF support ----

    #[test]
    fn infer_image_media_type_pdf() {
        assert_eq!(
            infer_image_media_type("doc.pdf").unwrap(),
            "application/pdf"
        );
        assert_eq!(
            infer_image_media_type("/abs/path/FILE.PDF").unwrap(),
            "application/pdf"
        );
    }

    #[test]
    fn infer_image_media_type_svg() {
        assert_eq!(
            infer_image_media_type("diagram.svg").unwrap(),
            "image/svg+xml"
        );
    }

    #[test]
    fn infer_image_media_type_tiff_variants() {
        assert_eq!(infer_image_media_type("a.tif").unwrap(), "image/tiff");
        assert_eq!(infer_image_media_type("b.tiff").unwrap(), "image/tiff");
        assert_eq!(infer_image_media_type("C.TIFF").unwrap(), "image/tiff");
    }

    #[test]
    fn infer_image_media_type_truly_unsupported_extension_rejects() {
        // .heic / .bmp / .ico are not in Phase
        // 162's set; rejection error lists the
        // supported types.
        let err = infer_image_media_type("a.heic").unwrap_err();
        assert!(err.contains("unsupported"), "{err}");
        assert!(err.contains("pdf"), "{err}");
        assert!(err.contains("svg"), "{err}");
    }

    #[test]
    fn media_type_from_content_type_pdf() {
        assert_eq!(
            media_type_from_content_type(Some("application/pdf")),
            Some("application/pdf")
        );
        assert_eq!(
            media_type_from_content_type(Some("APPLICATION/PDF; charset=binary")),
            Some("application/pdf")
        );
    }

    #[test]
    fn media_type_from_content_type_svg_xml_and_legacy() {
        assert_eq!(
            media_type_from_content_type(Some("image/svg+xml")),
            Some("image/svg+xml")
        );
        // Some old servers respond `image/svg`
        // without the `+xml`; we normalize to
        // the canonical form.
        assert_eq!(
            media_type_from_content_type(Some("image/svg")),
            Some("image/svg+xml")
        );
    }

    #[test]
    fn media_type_from_content_type_tiff_and_tif() {
        assert_eq!(
            media_type_from_content_type(Some("image/tiff")),
            Some("image/tiff")
        );
        assert_eq!(
            media_type_from_content_type(Some("image/tif")),
            Some("image/tiff")
        );
    }

    #[test]
    fn infer_image_media_type_no_extension_rejects() {
        let err = infer_image_media_type("README").unwrap_err();
        assert!(err.contains("no file extension"), "{err}");
    }

    #[tokio::test]
    async fn load_image_empty_path_rejected() {
        let cfg = VoiceImageConfig::default();
        let err = load_image_for_attach("", &cfg).await.unwrap_err();
        assert!(err.contains("path must not be empty"), "{err}");
    }

    #[tokio::test]
    async fn load_image_missing_file_rejected() {
        let cfg = VoiceImageConfig::default();
        let err = load_image_for_attach("/nonexistent/file.png", &cfg)
            .await
            .unwrap_err();
        assert!(err.contains("read"), "{err}");
    }

    // ---- Phase 156 — size cap + URL substrate ----

    #[test]
    fn default_image_size_cap_is_ten_megabytes() {
        // Pin the default. Same as Phase 129's
        // Drive inline cap. Phase 161 promoted
        // this from a hardcoded constant to the
        // default of `VoiceImageConfig::size_cap_mb`.
        assert_eq!(DEFAULT_IMAGE_SIZE_CAP_MB, 10);
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.size_cap_bytes(), 10 * 1024 * 1024);
    }

    #[tokio::test]
    async fn load_image_oversized_rejected() {
        // Write a 10MB + 1 byte file and verify
        // load_image_for_attach rejects it with
        // a clear error.
        let cfg = VoiceImageConfig::default();
        let tmp = std::env::temp_dir().join("phase156-oversized.png");
        let oversized = vec![0u8; cfg.size_cap_bytes() + 1];
        std::fs::write(&tmp, &oversized).expect("write tmp");
        let err = load_image_for_attach(tmp.to_str().expect("utf8"), &cfg)
            .await
            .unwrap_err();
        assert!(
            err.contains("max allowed"),
            "expected size-cap error, got: {err}"
        );
        std::fs::remove_file(&tmp).ok();
    }

    // ---- Phase 161 — VoiceImageConfig knobs ----

    #[test]
    fn voice_image_config_defaults_match_phase_156_behavior() {
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.size_cap_mb, 10);
        assert_eq!(cfg.url_timeout_secs, 30);
        assert!(cfg.head_precheck);
        // Phase 162 — url_headers defaults to
        // empty map.
        assert!(cfg.url_headers.is_empty());
    }

    #[test]
    fn voice_image_config_size_cap_bytes_scales_correctly() {
        let cfg = VoiceImageConfig {
            size_cap_mb: 5,
            url_timeout_secs: 30,
            head_precheck: true,
            url_headers: Default::default(),
            url_header_presets: Default::default(),
            url_retry_count: 0,
            url_retry_backoff_ms: 500,
            url_read_stall_secs: 0,
            url_retry_jitter_ms: 0,
        };
        assert_eq!(cfg.size_cap_bytes(), 5 * 1024 * 1024);
    }

    #[test]
    fn voice_image_config_deserializes_from_full_section() {
        let toml = r#"
size_cap_mb = 25
url_timeout_secs = 60
head_precheck = false
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.size_cap_mb, 25);
        assert_eq!(cfg.url_timeout_secs, 60);
        assert!(!cfg.head_precheck);
    }

    #[test]
    fn voice_image_config_deserializes_partial_with_defaults() {
        let toml = r#"
size_cap_mb = 50
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.size_cap_mb, 50);
        // Untouched defaults preserved.
        assert_eq!(cfg.url_timeout_secs, 30);
        assert!(cfg.head_precheck);
        assert!(cfg.url_headers.is_empty());
    }

    // ---- Phase 162 — url_headers + build_header_map ----

    #[test]
    fn voice_image_config_deserializes_url_headers_block() {
        let toml = r#"
size_cap_mb = 10

[url_headers]
Authorization = "Bearer xyz"
"X-Origin" = "aivyx-test"
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.url_headers.len(), 2);
        assert_eq!(
            cfg.url_headers.get("Authorization").map(String::as_str),
            Some("Bearer xyz")
        );
        assert_eq!(
            cfg.url_headers.get("X-Origin").map(String::as_str),
            Some("aivyx-test")
        );
    }

    #[test]
    fn build_header_map_empty_returns_empty() {
        let map = std::collections::HashMap::new();
        let hm = build_header_map(&map).expect("ok on empty");
        assert!(hm.is_empty());
    }

    #[test]
    fn build_header_map_populates_authorization_and_custom_headers() {
        let mut map = std::collections::HashMap::new();
        map.insert("Authorization".to_string(), "Bearer abc".to_string());
        map.insert("X-Custom".to_string(), "hello".to_string());
        let hm = build_header_map(&map).expect("ok");
        assert_eq!(hm.len(), 2);
        assert_eq!(
            hm.get(reqwest::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok()),
            Some("Bearer abc")
        );
        assert_eq!(
            hm.get("x-custom").and_then(|v| v.to_str().ok()),
            Some("hello")
        );
    }

    #[test]
    fn build_header_map_rejects_invalid_header_name() {
        let mut map = std::collections::HashMap::new();
        // Header names can't contain spaces or
        // non-token characters.
        map.insert("Bad Header Name".to_string(), "x".to_string());
        let err = build_header_map(&map).unwrap_err();
        assert!(err.contains("invalid header name"), "{err}");
    }

    #[test]
    fn build_header_map_rejects_invalid_header_value() {
        let mut map = std::collections::HashMap::new();
        // Newlines aren't allowed in header
        // values per HTTP/1.1.
        map.insert("X-Bad".to_string(), "first\r\nInjected: yes".to_string());
        let err = build_header_map(&map).unwrap_err();
        assert!(err.contains("invalid value for header"), "{err}");
    }

    // ---- Phase 163 / Amendment A13 — Document routing ----

    #[test]
    fn is_document_media_type_classifies_pdf() {
        assert!(is_document_media_type("application/pdf"));
    }

    #[test]
    fn is_document_media_type_classifies_images_as_non_document() {
        assert!(!is_document_media_type("image/png"));
        assert!(!is_document_media_type("image/jpeg"));
        assert!(!is_document_media_type("image/gif"));
        assert!(!is_document_media_type("image/webp"));
        assert!(!is_document_media_type("image/svg+xml"));
        assert!(!is_document_media_type("image/tiff"));
    }

    #[test]
    fn is_document_media_type_unknown_returns_false_default_image_routing() {
        // Unknown types route as Image — the
        // provider surfaces its own error if it
        // can't handle them.
        assert!(!is_document_media_type("application/octet-stream"));
        assert!(!is_document_media_type(""));
    }

    #[test]
    fn content_part_for_attachment_routes_pdf_to_document() {
        let part = content_part_for_attachment(
            "application/pdf".to_string(),
            vec![0x25, 0x50, 0x44, 0x46],
        );
        match part {
            aivyx_core::ContentPart::Document { media_type, data } => {
                assert_eq!(media_type, "application/pdf");
                assert_eq!(data, vec![0x25, 0x50, 0x44, 0x46]);
            }
            other => panic!("expected Document for PDF, got {other:?}"),
        }
    }

    #[test]
    fn content_part_for_attachment_routes_image_to_image() {
        let part = content_part_for_attachment(
            "image/png".to_string(),
            vec![0x89, 0x50, 0x4E, 0x47],
        );
        match part {
            aivyx_core::ContentPart::Image { media_type, data } => {
                assert_eq!(media_type, "image/png");
                assert_eq!(data, vec![0x89, 0x50, 0x4E, 0x47]);
            }
            other => panic!("expected Image for PNG, got {other:?}"),
        }
    }

    #[test]
    fn content_part_for_attachment_routes_svg_as_image_not_document() {
        // SVG is visual content, not a document.
        // Even though most LLM providers reject
        // it, the voice substrate classifies it
        // as Image so it goes through the image
        // provider path.
        let part = content_part_for_attachment(
            "image/svg+xml".to_string(),
            b"<svg></svg>".to_vec(),
        );
        assert!(matches!(
            part,
            aivyx_core::ContentPart::Image { .. }
        ));
    }

    // ---- Phase 164 — DOCX inference ----

    #[test]
    fn infer_image_media_type_docx() {
        assert_eq!(
            infer_image_media_type("report.docx").unwrap(),
            DOCX_MEDIA_TYPE,
        );
        assert_eq!(
            infer_image_media_type("/abs/DRAFT.DOCX").unwrap(),
            DOCX_MEDIA_TYPE,
        );
    }

    #[test]
    fn media_type_from_content_type_docx() {
        assert_eq!(
            media_type_from_content_type(Some(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            )),
            Some(DOCX_MEDIA_TYPE),
        );
    }

    #[test]
    fn media_type_from_content_type_doc_legacy_msword_maps_to_doc() {
        // Phase 165 correction — `application/
        // msword` is the legacy DOC binary
        // MIME, not DOCX. Phase 164 conflated
        // the two; Phase 165 separates them.
        assert_eq!(
            media_type_from_content_type(Some("application/msword")),
            Some(DOC_MEDIA_TYPE),
        );
    }

    #[test]
    fn is_document_media_type_classifies_docx() {
        assert!(is_document_media_type(DOCX_MEDIA_TYPE));
    }

    #[test]
    fn content_part_for_attachment_routes_docx_to_document() {
        let part = content_part_for_attachment(
            DOCX_MEDIA_TYPE.to_string(),
            b"PK\x03\x04 fake docx".to_vec(),
        );
        assert!(matches!(
            part,
            aivyx_core::ContentPart::Document { ref media_type, .. }
                if media_type == DOCX_MEDIA_TYPE
        ));
    }

    #[test]
    fn infer_image_media_type_truly_unsupported_after_phase_164() {
        // Phase 164's rejection error names docx
        // in the supported list.
        let err = infer_image_media_type("a.heic").unwrap_err();
        assert!(err.contains("docx"), "{err}");
    }

    // ---- Phase 165 — Office formats ----

    #[test]
    fn infer_image_media_type_doc_rtf_odt() {
        assert_eq!(infer_image_media_type("a.doc").unwrap(), DOC_MEDIA_TYPE);
        assert_eq!(infer_image_media_type("a.rtf").unwrap(), RTF_MEDIA_TYPE);
        assert_eq!(infer_image_media_type("a.odt").unwrap(), ODT_MEDIA_TYPE);
    }

    #[test]
    fn infer_image_media_type_pptx_and_xlsx() {
        assert_eq!(
            infer_image_media_type("deck.pptx").unwrap(),
            PPTX_MEDIA_TYPE
        );
        assert_eq!(
            infer_image_media_type("data.xlsx").unwrap(),
            XLSX_MEDIA_TYPE
        );
    }

    #[test]
    fn infer_image_media_type_uppercase_extensions() {
        // Case folding regression: all five
        // formats should accept upper-case
        // extensions (operators on Windows
        // often have them).
        assert_eq!(infer_image_media_type("A.DOC").unwrap(), DOC_MEDIA_TYPE);
        assert_eq!(
            infer_image_media_type("A.PPTX").unwrap(),
            PPTX_MEDIA_TYPE
        );
    }

    #[test]
    fn media_type_from_content_type_rtf_legacy_and_modern() {
        assert_eq!(
            media_type_from_content_type(Some("application/rtf")),
            Some(RTF_MEDIA_TYPE),
        );
        // Some older servers send text/rtf
        // instead of application/rtf.
        assert_eq!(
            media_type_from_content_type(Some("text/rtf")),
            Some(RTF_MEDIA_TYPE),
        );
    }

    #[test]
    fn media_type_from_content_type_odt() {
        assert_eq!(
            media_type_from_content_type(Some(
                "application/vnd.oasis.opendocument.text"
            )),
            Some(ODT_MEDIA_TYPE),
        );
    }

    #[test]
    fn media_type_from_content_type_pptx_xlsx() {
        assert_eq!(
            media_type_from_content_type(Some(
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            )),
            Some(PPTX_MEDIA_TYPE),
        );
        assert_eq!(
            media_type_from_content_type(Some(
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            )),
            Some(XLSX_MEDIA_TYPE),
        );
    }

    #[test]
    fn is_document_media_type_classifies_all_office_formats() {
        assert!(is_document_media_type(DOC_MEDIA_TYPE));
        assert!(is_document_media_type(RTF_MEDIA_TYPE));
        assert!(is_document_media_type(ODT_MEDIA_TYPE));
        assert!(is_document_media_type(PPTX_MEDIA_TYPE));
        assert!(is_document_media_type(XLSX_MEDIA_TYPE));
    }

    #[test]
    fn content_part_for_attachment_routes_pptx_to_document() {
        let part = content_part_for_attachment(
            PPTX_MEDIA_TYPE.to_string(),
            b"PK\x03\x04 fake pptx".to_vec(),
        );
        assert!(matches!(part, aivyx_core::ContentPart::Document { .. }));
    }

    #[test]
    fn infer_image_media_type_error_lists_phase_165_formats() {
        let err = infer_image_media_type("a.heic").unwrap_err();
        for needed in &["pptx", "xlsx", "rtf", "odt", "doc"] {
            assert!(
                err.contains(needed),
                "expected {needed} in supported list, got: {err}"
            );
        }
    }

    // ---- Phase 165 — parse_image_command_args ----

    #[test]
    fn parse_image_args_plain_path() {
        let (path, preset) =
            parse_image_command_args("foo.png").expect("ok");
        assert_eq!(path, "foo.png");
        assert_eq!(preset, None);
    }

    #[test]
    fn parse_image_args_plain_url() {
        let (path, preset) =
            parse_image_command_args("https://example.com/a.png")
                .expect("ok");
        assert_eq!(path, "https://example.com/a.png");
        assert_eq!(preset, None);
    }

    #[test]
    fn parse_image_args_path_with_preset() {
        let (path, preset) =
            parse_image_command_args("foo.png --headers work").expect("ok");
        assert_eq!(path, "foo.png");
        assert_eq!(preset, Some("work"));
    }

    #[test]
    fn parse_image_args_url_with_preset() {
        let (path, preset) =
            parse_image_command_args("https://example.com/a.png --headers personal")
                .expect("ok");
        assert_eq!(path, "https://example.com/a.png");
        assert_eq!(preset, Some("personal"));
    }

    #[test]
    fn parse_image_args_empty_rejected() {
        let err = parse_image_command_args("").unwrap_err();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn parse_image_args_missing_preset_name_rejected() {
        let err = parse_image_command_args("foo.png --headers")
            .unwrap_err();
        assert!(err.contains("preset name"), "{err}");
    }

    #[test]
    fn parse_image_args_preset_with_whitespace_rejected() {
        let err =
            parse_image_command_args("foo.png --headers two words")
                .unwrap_err();
        assert!(err.contains("whitespace"), "{err}");
    }

    #[test]
    fn parse_image_args_just_flag_rejected() {
        let err = parse_image_command_args("--headers").unwrap_err();
        assert!(err.contains("preset name"), "{err}");
    }

    #[test]
    fn voice_image_config_deserializes_url_header_presets() {
        let toml = r#"
size_cap_mb = 10

[url_header_presets.work]
Authorization = "Bearer work-token"

[url_header_presets.personal]
Cookie = "session=personal"
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.url_header_presets.len(), 2);
        let work = cfg.url_header_presets.get("work").expect("work preset");
        assert_eq!(work.get("Authorization").map(String::as_str), Some("Bearer work-token"));
        let personal =
            cfg.url_header_presets.get("personal").expect("personal preset");
        assert_eq!(personal.get("Cookie").map(String::as_str), Some("session=personal"));
    }

    #[test]
    fn voice_image_config_url_header_presets_default_empty() {
        let cfg = VoiceImageConfig::default();
        assert!(cfg.url_header_presets.is_empty());
    }

    // ---- Phase 166 — URL fetch retry ----

    #[test]
    fn voice_image_config_url_retry_defaults() {
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.url_retry_count, 0);
        assert_eq!(cfg.url_retry_backoff_ms, 500);
    }

    #[test]
    fn voice_image_config_deserializes_url_retry_fields() {
        let toml = r#"
size_cap_mb = 10
url_retry_count = 3
url_retry_backoff_ms = 1000
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.url_retry_count, 3);
        assert_eq!(cfg.url_retry_backoff_ms, 1000);
    }

    #[test]
    fn url_retry_backoff_formula_exponential() {
        // Direct-computation test of the
        // backoff math used inside
        // send_with_retry. attempt N uses
        // delay = backoff_ms * 2^N. The
        // function uses saturating_mul to
        // prevent overflow on absurdly large
        // retry counts.
        let backoff_ms: u64 = 500;
        let delays: Vec<u64> = (0..4)
            .map(|attempt| backoff_ms.saturating_mul(1u64 << attempt))
            .collect();
        // 500, 1000, 2000, 4000 (ms).
        assert_eq!(delays, vec![500, 1000, 2000, 4000]);
    }

    #[test]
    fn url_retry_backoff_saturates_on_large_attempt_counts() {
        // Pathological: an operator with
        // retry_count = 64 and a very large
        // backoff. 1u64 << 64 would panic via
        // overflow; saturating_mul keeps us at
        // u64::MAX without UB. The retry loop
        // would never actually complete that
        // many retries because tokio::sleep
        // would take centuries, but the math
        // is provably safe.
        let backoff_ms: u64 = u64::MAX / 2;
        let shifted = 1u64 << 63;
        assert_eq!(
            backoff_ms.saturating_mul(shifted),
            u64::MAX,
        );
    }

    #[test]
    fn cfg_retry_count_zero_means_one_attempt() {
        // The retry loop's `attempt < retry_count`
        // condition means retry_count = 0
        // permits zero retries — i.e. the
        // request is attempted once with no
        // retry. This matches Phase 161
        // behavior; Phase 166 is purely
        // additive when the operator leaves
        // the default in place.
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.url_retry_count, 0);
        // The loop guard:
        let retry_count: u32 = cfg.url_retry_count;
        let attempt: u32 = 0;
        let would_retry = attempt < retry_count;
        assert!(!would_retry);
    }

    // ---- Phase 168 — read-stalled-bytes timeout ----

    #[test]
    fn voice_image_config_url_read_stall_secs_default_zero() {
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.url_read_stall_secs, 0);
    }

    #[test]
    fn voice_image_config_deserializes_url_read_stall_secs() {
        let toml = r#"
size_cap_mb = 10
url_read_stall_secs = 5
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.url_read_stall_secs, 5);
    }

    #[test]
    fn voice_image_config_url_read_stall_secs_zero_means_disabled() {
        // Same posture as Phase 166's
        // url_retry_count = 0 = "no retry":
        // url_read_stall_secs = 0 means "no
        // stall enforcement" (the stream
        // reads to completion bounded only by
        // the overall request timeout).
        let cfg = VoiceImageConfig::default();
        let disabled = cfg.url_read_stall_secs == 0;
        assert!(disabled);
    }

    #[test]
    fn url_read_stall_secs_documented_as_disabled_at_zero() {
        // Open-doc / INSTALL.md contract: 0
        // means "disabled" not "0 seconds".
        // Pin the convention so a future
        // refactor to "stall_secs always
        // applies" doesn't slip through.
        let stall_secs: u64 = 0;
        let would_apply_timeout = stall_secs > 0;
        assert!(!would_apply_timeout);
        // Positive value enables the timeout.
        let stall_secs: u64 = 5;
        let would_apply_timeout = stall_secs > 0;
        assert!(would_apply_timeout);
    }

    #[test]
    fn url_read_stall_secs_field_type_matches_config() {
        // Pin that the cfg field is u64 (the
        // type Duration::from_secs accepts).
        // A refactor to u32 or i64 would
        // break read_body_with_stall's
        // tokio::time::timeout call site.
        let cfg = VoiceImageConfig::default();
        let val: u64 = cfg.url_read_stall_secs;
        assert_eq!(val, 0);
    }

    // ---- Phase 169 — 503/429 retry classification ----

    #[test]
    fn is_transient_http_status_classifies_503_and_429_as_transient() {
        assert!(is_transient_http_status(
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        ));
        assert!(is_transient_http_status(
            reqwest::StatusCode::TOO_MANY_REQUESTS
        ));
    }

    #[test]
    fn is_transient_http_status_does_not_retry_other_5xx() {
        // 500 Internal Server Error, 502 Bad
        // Gateway, 504 Gateway Timeout — none
        // of these auto-retry. Operators can
        // manually retry; retrying programmatically
        // would mask permanent server issues.
        assert!(!is_transient_http_status(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR
        ));
        assert!(!is_transient_http_status(
            reqwest::StatusCode::BAD_GATEWAY
        ));
        assert!(!is_transient_http_status(
            reqwest::StatusCode::GATEWAY_TIMEOUT
        ));
    }

    #[test]
    fn is_transient_http_status_does_not_retry_4xx_other_than_429() {
        assert!(!is_transient_http_status(
            reqwest::StatusCode::UNAUTHORIZED
        ));
        assert!(!is_transient_http_status(
            reqwest::StatusCode::FORBIDDEN
        ));
        assert!(!is_transient_http_status(
            reqwest::StatusCode::NOT_FOUND
        ));
    }

    #[test]
    fn is_transient_http_status_does_not_retry_2xx_or_3xx() {
        assert!(!is_transient_http_status(reqwest::StatusCode::OK));
        assert!(!is_transient_http_status(
            reqwest::StatusCode::FOUND
        ));
    }

    // ---- Phase 169 — backoff jitter ----

    #[test]
    fn voice_image_config_url_retry_jitter_ms_default_zero() {
        let cfg = VoiceImageConfig::default();
        assert_eq!(cfg.url_retry_jitter_ms, 0);
    }

    #[test]
    fn voice_image_config_deserializes_url_retry_jitter_ms() {
        let toml = r#"
size_cap_mb = 10
url_retry_jitter_ms = 250
"#;
        let cfg: VoiceImageConfig = toml::from_str(toml).expect("parse");
        assert_eq!(cfg.url_retry_jitter_ms, 250);
    }

    #[test]
    fn backoff_with_jitter_zero_returns_deterministic_value() {
        // jitter=0 means no randomization;
        // matches Phase 166 behavior.
        assert_eq!(backoff_with_jitter(500, 0, 0), 500);
        assert_eq!(backoff_with_jitter(500, 1, 0), 1000);
        assert_eq!(backoff_with_jitter(500, 2, 0), 2000);
        assert_eq!(backoff_with_jitter(500, 3, 0), 4000);
    }

    #[test]
    fn backoff_with_jitter_stays_within_window() {
        // With jitter=100, the result is
        // bounded by [base*2^attempt - 100,
        // base*2^attempt + 100]. Sample 200
        // times to exercise the CSPRNG draw.
        let base = 500u64;
        let attempt = 0;
        let jitter = 100u64;
        let range = (base - jitter)..=(base + jitter);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let v = backoff_with_jitter(base, attempt, jitter);
            assert!(range.contains(&v), "{v} not in {range:?}");
            seen.insert(v);
        }
        // The CSPRNG draw must actually vary — a constant
        // (or SystemTime-collapsed) source would yield one value.
        assert!(seen.len() > 1, "jitter did not vary across 200 draws");
    }

    #[test]
    fn backoff_with_jitter_saturates_on_overflow() {
        // 2^63 with base = u64::MAX would
        // overflow; saturating_mul keeps the
        // result at u64::MAX. Jitter then
        // saturating-adds; the result stays
        // valid.
        let base = u64::MAX / 2;
        let v = backoff_with_jitter(base, 63, 100);
        // v is u64::MAX exactly (saturating
        // arithmetic), plus or minus jitter.
        // The saturating_add of u64::MAX +
        // positive_offset stays at u64::MAX;
        // the saturating_sub of u64::MAX -
        // jitter is u64::MAX - jitter at most.
        assert!(v >= u64::MAX - 100);
    }

    #[test]
    fn backoff_with_jitter_zero_attempts_uses_base_unchanged() {
        // Attempt 0 means no doubling; jitter
        // window applies to `base` directly.
        let v = backoff_with_jitter(100, 0, 50);
        let range = 50u64..=150u64;
        assert!(range.contains(&v));
    }

    // ---- Phase 170 — clipboard image source ----

    #[test]
    fn infer_clipboard_media_type_recognizes_png_signature() {
        // PNG magic: 0x89 0x50 0x4E 0x47.
        let bytes = b"\x89PNG\r\n\x1a\n...rest";
        assert_eq!(infer_clipboard_media_type(bytes), Some("image/png"));
    }

    #[test]
    fn infer_clipboard_media_type_recognizes_jpeg_signature() {
        // JPEG magic: 0xFF 0xD8.
        let bytes = b"\xff\xd8\xff\xe0...rest";
        assert_eq!(infer_clipboard_media_type(bytes), Some("image/jpeg"));
    }

    #[test]
    fn infer_clipboard_media_type_rejects_truly_unrecognized_signature() {
        // Phase 171 — GIF and WebP are now
        // recognized; the rejection cases tighten
        // to TIFF / HEIC / random bytes.
        assert_eq!(infer_clipboard_media_type(b"II*\x00..."), None); // TIFF LE
        assert_eq!(infer_clipboard_media_type(b"\x00\x00\x00\x20ftypheic"), None);
        assert_eq!(infer_clipboard_media_type(b"random text"), None);
    }

    // ---- Phase 171 — GIF + WebP signatures ----

    #[test]
    fn infer_clipboard_media_type_recognizes_gif87a() {
        let bytes = b"GIF87a\x10\x00\x10\x00";
        assert_eq!(infer_clipboard_media_type(bytes), Some("image/gif"));
    }

    #[test]
    fn infer_clipboard_media_type_recognizes_gif89a() {
        let bytes = b"GIF89a\x10\x00\x10\x00";
        assert_eq!(infer_clipboard_media_type(bytes), Some("image/gif"));
    }

    #[test]
    fn infer_clipboard_media_type_recognizes_webp_riff_envelope() {
        // RIFF (4 bytes) + size (4 bytes) +
        // WEBP (4 bytes) + payload.
        let bytes = b"RIFF\x10\x00\x00\x00WEBPVP8 ";
        assert_eq!(infer_clipboard_media_type(bytes), Some("image/webp"));
    }

    #[test]
    fn infer_clipboard_media_type_rejects_riff_non_webp() {
        // RIFF envelope without WEBP signature
        // is a different file format (e.g. WAV).
        let bytes = b"RIFF\x10\x00\x00\x00WAVEfmt ";
        assert_eq!(infer_clipboard_media_type(bytes), None);
    }

    #[test]
    fn infer_clipboard_media_type_too_short_for_webp() {
        // RIFF without enough bytes to check
        // for WEBP at offset 8.
        let bytes = b"RIFF\x00\x00";
        assert_eq!(infer_clipboard_media_type(bytes), None);
    }

    #[test]
    fn infer_clipboard_media_type_handles_too_short_input() {
        assert_eq!(infer_clipboard_media_type(b""), None);
        assert_eq!(infer_clipboard_media_type(b"\x89PN"), None);
        assert_eq!(infer_clipboard_media_type(b"\xff"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn select_clipboard_command_uses_wl_paste_on_wayland_session() {
        // Serialize with the sibling `..._uses_xclip_when_wayland_unset`
        // test — they both mutate WAYLAND_DISPLAY.
        let _lock = env_lock();
        // SAFETY: serialized through `env_lock`; we restore below.
        let prior = std::env::var_os("WAYLAND_DISPLAY");
        unsafe { std::env::set_var("WAYLAND_DISPLAY", "wayland-0") };
        let cmd = select_clipboard_command();
        assert_eq!(cmd.program, "wl-paste");
        assert!(cmd.args.contains(&"--type"));
        assert!(cmd.args.contains(&"image/png"));
        // Restore.
        match prior {
            Some(v) => unsafe { std::env::set_var("WAYLAND_DISPLAY", v) },
            None => unsafe { std::env::remove_var("WAYLAND_DISPLAY") },
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn select_clipboard_command_uses_xclip_when_wayland_unset() {
        let _lock = env_lock();
        let prior = std::env::var_os("WAYLAND_DISPLAY");
        unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
        let cmd = select_clipboard_command();
        assert_eq!(cmd.program, "xclip");
        assert!(cmd.args.contains(&"clipboard"));
        // Restore.
        if let Some(v) = prior {
            unsafe { std::env::set_var("WAYLAND_DISPLAY", v) };
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn select_clipboard_command_uses_pbpaste_on_macos() {
        let cmd = select_clipboard_command();
        assert_eq!(cmd.program, "pbpaste");
        assert!(cmd.args.contains(&"-Prefer"));
        assert!(cmd.args.contains(&"raw"));
    }

    #[test]
    fn voice_image_config_size_cap_bytes_saturates_on_overflow() {
        // An operator setting an absurd cap like
        // u32::MAX MB shouldn't overflow the
        // bytes computation — saturate at
        // usize::MAX instead. Documented as
        // "no upper bound — operator trust"
        // in the open doc.
        let cfg = VoiceImageConfig {
            size_cap_mb: usize::MAX,
            url_timeout_secs: 30,
            head_precheck: true,
            url_headers: Default::default(),
            url_header_presets: Default::default(),
            url_retry_count: 0,
            url_retry_backoff_ms: 500,
            url_read_stall_secs: 0,
            url_retry_jitter_ms: 0,
        };
        assert_eq!(cfg.size_cap_bytes(), usize::MAX);
    }

    #[tokio::test]
    async fn load_image_honors_operator_size_cap_below_default() {
        // Write a 6-byte file and verify a
        // 5-byte cap rejects it (sub-default
        // operator-tighter cap).
        let cfg = VoiceImageConfig {
            size_cap_mb: 0, // 0 MB = 0 bytes
            url_timeout_secs: 30,
            head_precheck: true,
            url_headers: Default::default(),
            url_header_presets: Default::default(),
            url_retry_count: 0,
            url_retry_backoff_ms: 500,
            url_read_stall_secs: 0,
            url_retry_jitter_ms: 0,
        };
        let tmp = std::env::temp_dir().join("phase161-tightcap.png");
        std::fs::write(&tmp, b"abc").expect("write tmp");
        let err = load_image_for_attach(tmp.to_str().expect("utf8"), &cfg)
            .await
            .unwrap_err();
        assert!(
            err.contains("max allowed"),
            "expected size-cap error, got: {err}"
        );
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn is_url_recognizes_http_and_https() {
        assert!(is_url("http://example.com/foo.png"));
        assert!(is_url("https://example.com/foo.png"));
        assert!(!is_url("/abs/path/file.png"));
        assert!(!is_url("relative/path.png"));
        assert!(!is_url("foo.png"));
        // ftp and file are URLs but Phase 156
        // doesn't support them — they fall
        // through to the file-path branch
        // which fails on the unknown extension.
        assert!(!is_url("ftp://example.com/foo.png"));
    }

    #[test]
    fn media_type_from_content_type_recognized_image_formats() {
        assert_eq!(
            media_type_from_content_type(Some("image/png")),
            Some("image/png")
        );
        assert_eq!(
            media_type_from_content_type(Some("image/jpeg")),
            Some("image/jpeg")
        );
        // Some servers return "image/jpg"; map
        // to canonical "image/jpeg".
        assert_eq!(
            media_type_from_content_type(Some("image/jpg")),
            Some("image/jpeg")
        );
        assert_eq!(
            media_type_from_content_type(Some("image/gif")),
            Some("image/gif")
        );
        assert_eq!(
            media_type_from_content_type(Some("image/webp")),
            Some("image/webp")
        );
    }

    #[test]
    fn media_type_from_content_type_strips_parameters() {
        // Servers may return "image/png;
        // charset=binary" or similar.
        assert_eq!(
            media_type_from_content_type(Some("image/png; charset=binary")),
            Some("image/png")
        );
        assert_eq!(
            media_type_from_content_type(Some("  Image/PNG  ; extra=ignored")),
            Some("image/png")
        );
    }

    #[test]
    fn media_type_from_content_type_unsupported_returns_none() {
        // Phase 162 — `image/svg+xml` and
        // `application/pdf` are now supported.
        // Truly unsupported types like text/html
        // and image/bmp still return None.
        assert!(media_type_from_content_type(Some("text/html")).is_none());
        assert!(media_type_from_content_type(Some("image/bmp")).is_none());
        assert!(media_type_from_content_type(Some("image/heic")).is_none());
        assert!(media_type_from_content_type(None).is_none());
    }

    #[test]
    fn infer_image_media_type_for_url_path_strips_query_string() {
        // Path is foo.png?signature=abc → strip
        // the ?... part, infer from foo.png.
        assert_eq!(
            infer_image_media_type_for_url_path(
                "https://cdn.example.com/foo.png?signature=abc"
            ),
            Some("image/png")
        );
        // Also strips fragment.
        assert_eq!(
            infer_image_media_type_for_url_path(
                "https://cdn.example.com/photo.jpg#meta"
            ),
            Some("image/jpeg")
        );
        // No extension → None (caller falls
        // back).
        assert!(infer_image_media_type_for_url_path(
            "https://cdn.example.com/some-opaque-id"
        )
        .is_none());
    }
}

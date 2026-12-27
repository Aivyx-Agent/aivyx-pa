//! Background approval-gate watcher.
//!
//! A small WebSocket client of the daemon. It asks for the same team missions
//! the Studio asks for and fires an OS notification when one waits for an
//! approval, so you hear of it even when no window is open. It has its own
//! thread and never blocks the UI.

use std::collections::HashSet;
use std::time::Duration;

use aivyx_ipc::TeamMissionPhase;
use aivyx_ipc::protocol::{DaemonEnvelope, FrontendMessage, QueryPayload, QueryResponsePayload};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::studio::Studio;

const POLL_INTERVAL: Duration = Duration::from_secs(3);
/// Between attempts when the daemon is down or drops us.
const RECONNECT_DELAY: Duration = Duration::from_secs(3);
/// Between attempts with a token the Studio refuses.
const REFUSED_DELAY: Duration = Duration::from_secs(60);
/// A connection that says nothing for this long is dead: every poll is
/// answered, but a suspended laptop's socket never reports an error.
const SILENCE_LIMIT: Duration = Duration::from_secs(20);

/// One gate that waits for the operator.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Gate {
    mission: String,
    goal: String,
    gate: String,
    /// How often the work behind it was sent back: the same gate after
    /// another attempt is a new question.
    attempt: u32,
}

/// Which gates have been announced. It outlives a connection, so a daemon
/// that restarts doesn't announce them all again.
#[derive(Default)]
struct Announced(HashSet<(String, String, u32)>);

impl Announced {
    /// The gates in `waiting` not announced yet. One that is no longer
    /// waiting is forgotten: should it come back, that is news.
    fn news(&mut self, waiting: Vec<Gate>) -> Vec<Gate> {
        let key = |g: &Gate| (g.mission.clone(), g.gate.clone(), g.attempt);
        let news = waiting.iter().filter(|g| !self.0.contains(&key(g))).cloned().collect();
        self.0 = waiting.iter().map(key).collect();
        news
    }
}

/// Run for ever. `token` finds the sign-in token; it is asked again when the
/// Studio refuses the one in use, since a new store or setting changes it.
pub async fn run(studio: Studio, token: impl Fn() -> Option<String>, notify: impl Fn(Gate)) {
    let mut announced = Announced::default();
    let mut current = token();
    let mut told = false;
    loop {
        let Err(e) = watch_once(&studio.ws_url(), current.as_deref(), &mut announced, &notify).await;
        let refused = matches!(&e, WsError::Http(response) if response.status() == 401);
        if !refused {
            tokio::time::sleep(RECONNECT_DELAY).await;
            continue;
        }
        let fresh = token();
        if fresh != current {
            current = fresh;
            continue;
        }
        if !told {
            told = true;
            eprintln!(
                "aivyx-desktop: the Studio refused the sign-in token, so there are no approval \
                 notifications. Check AIVYX_PA_STUDIO_TOKEN or `aivyx-pa studio --token`."
            );
        }
        tokio::time::sleep(REFUSED_DELAY).await;
    }
}

/// One connection's lifetime; ends only with an error.
async fn watch_once(
    url: &str,
    token: Option<&str>,
    announced: &mut Announced,
    notify: &impl Fn(Gate),
) -> Result<std::convert::Infallible, WsError> {
    // Fails when one is set already, which is as good.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let silent = || WsError::Io(std::io::ErrorKind::TimedOut.into());
    let mut request = url.into_client_request()?;
    if let Some(token) = token {
        let value = format!("Bearer {token}").parse().map_err(|_| WsError::Utf8("token".into()))?;
        request.headers_mut().insert("Authorization", value);
    }
    let connecting = tokio_tungstenite::connect_async(request);
    let (ws, _) = tokio::time::timeout(SILENCE_LIMIT, connecting).await.map_err(|_| silent())??;
    let (mut write, mut read) = ws.split();
    let json = |m: &FrontendMessage| Message::text(serde_json::to_string(m).expect("plain data"));
    write.send(json(&FrontendMessage::StartSession { role: None, frontend_type: None })).await?;

    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    let mut last_heard = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if last_heard.elapsed() > SILENCE_LIMIT {
                    return Err(silent());
                }
                let query = FrontendMessage::Query {
                    id: "dt-missions".to_string(),
                    payload: QueryPayload::TeamMissionList,
                };
                write.send(json(&query)).await?;
            }
            message = read.next() => {
                let message = message.ok_or(WsError::ConnectionClosed)??;
                last_heard = tokio::time::Instant::now();
                let Message::Text(text) = message else { continue };
                if let Ok(DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::TeamMissionList { missions },
                    ..
                }) = serde_json::from_str(text.as_str())
                {
                    let waiting = missions
                        .into_iter()
                        .filter(|m| m.phase == TeamMissionPhase::AwaitingApproval)
                        .filter_map(|m| Some(Gate { gate: m.pending_gate?, mission: m.id, goal: m.goal, attempt: m.verify_attempts }))
                        .collect();
                    announced.news(waiting).into_iter().for_each(notify);
                }
            }
        }
    }
}

/// Fire one OS notification; `open` runs when it (or its button) is clicked.
/// Waiting for that blocks, so each has a thread (gates are few).
pub fn notify(gate: Gate, open: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let body = body(&gate, takes_markup());
        let shown = notify_rust::Notification::new()
            .appname("Aivyx PA")
            .summary("Aivyx PA — approval needed")
            .body(&body)
            // `default` is a click on the notification itself.
            .action("default", "Open Studio")
            .action("open", "Open Studio")
            .show();
        match shown {
            Ok(handle) => handle.wait_for_action(|action| {
                if matches!(action, "default" | "open") {
                    open();
                }
            }),
            Err(e) => eprintln!("aivyx-desktop: notification failed: {e}"),
        }
    });
}

#[cfg(target_os = "linux")]
fn takes_markup() -> bool {
    notify_rust::get_capabilities().is_ok_and(|c| c.iter().any(|c| c == "body-markup"))
}

#[cfg(not(target_os = "linux"))]
fn takes_markup() -> bool {
    false
}

/// The goal and the gate, in part a model's words: where the desktop reads
/// the body as markup, `<b>` or a link in them must not become one.
fn body(gate: &Gate, markup: bool) -> String {
    let text = format!("{}\n⚑ {}", gate.goal, gate.gate);
    if markup {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn gate(mission: &str, gate: &str) -> Gate {
        Gate { mission: mission.into(), goal: "g".into(), gate: gate.into(), attempt: 0 }
    }

    #[test]
    fn a_gate_is_announced_once_until_it_is_gone() {
        let mut announced = Announced::default();
        let (a, b) = (gate("1", "plan"), gate("2", "plan"));
        assert_eq!(announced.news(vec![a.clone()]), vec![a.clone()]);
        assert_eq!(announced.news(vec![a.clone(), b.clone()]), vec![b.clone()]);
        assert!(announced.news(vec![a.clone(), b.clone()]).is_empty());
        assert!(announced.news(vec![b]).is_empty());
        assert_eq!(announced.news(vec![a.clone()]), vec![a.clone()], "it waits again");
        let again = Gate { attempt: 1, ..a };
        assert_eq!(announced.news(vec![again.clone()]), vec![again], "after another attempt");
    }

    #[test]
    fn words_in_a_notification_are_not_markup() {
        let gate = Gate { mission: "1".into(), goal: "<a href=\"x\">R&D</a>".into(), gate: "ok?".into(), attempt: 0 };
        assert_eq!(body(&gate, true), "&lt;a href=\"x\"&gt;R&amp;D&lt;/a&gt;\n⚑ ok?");
        assert_eq!(body(&gate, false), "<a href=\"x\">R&D</a>\n⚑ ok?");
    }

    /// Refuses `old`, then serves: a token that changed while the app runs
    /// is found again, and a reconnect doesn't announce a gate twice.
    #[tokio::test]
    async fn a_new_token_is_picked_up_and_a_reconnect_is_quiet() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let studio = Studio::choose(Some(&listener.local_addr().unwrap().to_string()), None).unwrap();
        let served = std::rc::Rc::new(RefCell::new(0));
        let server = {
            let served = served.clone();
            async move {
                let (mut refused, _) = listener.accept().await.unwrap();
                let mut buf = vec![0; 2048];
                let n = refused.read(&mut buf).await.unwrap();
                assert!(String::from_utf8_lossy(&buf[..n]).contains("Bearer old"));
                refused.write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n").await.unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                    while let Some(Ok(message)) = ws.next().await {
                        if message.to_text().unwrap_or_default().contains("dt-missions") {
                            ws.send(Message::text(reply_with_one_gate())).await.unwrap();
                            break;
                        }
                    }
                    *served.borrow_mut() += 1; // and hang up
                }
            }
        };
        let tokens = RefCell::new(vec!["new", "old"]);
        let token = || Some(tokens.borrow_mut().pop().unwrap_or("new").to_string());
        let got = RefCell::new(Vec::new());
        let watch = run(studio, token, |g| got.borrow_mut().push(g));
        let enough = async {
            while *served.borrow() < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! { () = watch => {}, () = server => {}, () = enough => {} }
        assert_eq!(got.borrow().len(), 1, "{:?}", got.borrow());
    }

    /// Encrypted Studios are reached too: a TLS set-up that can't work panics
    /// or refuses before anything is sent.
    #[tokio::test]
    async fn an_encrypted_studio_is_greeted_with_tls() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("wss://{}/ws", listener.local_addr().unwrap());
        let greeting = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut first = [0; 3];
            stream.read_exact(&mut first).await.unwrap();
            first
        };
        let mut announced = Announced::default();
        let (_, first) = tokio::join!(watch_once(&url, None, &mut announced, &|_| {}), greeting);
        assert_eq!(first[..2], [0x16, 0x03], "a TLS handshake");
    }

    fn reply_with_one_gate() -> String {
        let mission = serde_json::json!({
            "id": "m1", "goal": "water the plants", "plan": { "goal": "", "steps": [] },
            "phase": TeamMissionPhase::AwaitingApproval, "pending_gate": "the plan",
            "started_at_unix_ms": 0, "updated_at_unix_ms": 0,
        });
        let missions = vec![serde_json::from_value(mission).unwrap()];
        serde_json::to_string(&DaemonEnvelope::QueryResponse {
            id: "dt-missions".into(),
            payload: QueryResponsePayload::TeamMissionList { missions },
        })
        .unwrap()
    }
}

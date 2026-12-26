//! Daemon-mode Matrix frontend: this process holds the Matrix client and
//! applies `aivyx_matrix::policy`; only policy-approved turns are
//! submitted to the daemon over IPC. Mirrors `discord_daemon_frontend`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aivyx_core::{
    CancellationToken, ChannelContext, ChannelError, ChannelPlatform, SessionId, StreamEvent,
    TurnOutcome,
};
use aivyx_matrix::policy::{
    ASK_TO_VERIFY, Action, CANT_DECRYPT, MatrixPolicy, OncePerRoom, decide,
};
use aivyx_matrix::transport::{MatrixTransport, OutgoingMessage, TransportError};

use crate::chat_session::{ChatSession, answer_text};
use crate::daemon_ipc::FrontendType;
use crate::daemon_server::DaemonError;
use crate::gate_command;
use crate::team_trigger_state::PendingTrigger;

pub struct MatrixDaemonChannel {
    session: SessionId,
    token: Mutex<CancellationToken>,
}

impl MatrixDaemonChannel {
    pub fn new() -> Self {
        MatrixDaemonChannel {
            session: SessionId::new(),
            token: Mutex::new(CancellationToken::new()),
        }
    }
}

impl Default for MatrixDaemonChannel {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl ChannelContext for MatrixDaemonChannel {
    fn channel_name(&self) -> &str {
        "aivyx-matrix-daemon"
    }
    fn platform(&self) -> ChannelPlatform {
        ChannelPlatform::Matrix
    }
    fn trust_tier(&self) -> aivyx_capability::TrustTier {
        // The frontend submits only `Action::Turn` messages: the operator,
        // in the home room, from a verified device.
        aivyx_capability::TrustTier::SemiTrusted
    }
    fn session_id(&self) -> SessionId {
        self.session
    }
    async fn stream_event(&self, _event: StreamEvent<'_>) -> Result<(), ChannelError> {
        Ok(())
    }
    async fn finalize(&self, _outcome: &TurnOutcome) -> Result<(), ChannelError> {
        Ok(())
    }
    fn cancellation_token(&self) -> CancellationToken {
        self.token.lock().expect("token mutex poisoned").clone()
    }
    fn reset_cancellation(&self) {
        *self.token.lock().expect("token mutex poisoned") = CancellationToken::new();
    }
    fn cancel_inflight(&self) {
        self.token.lock().expect("token mutex poisoned").cancel();
    }
}

/// A Matrix call's error: Unauthorized ends the channel, anything else is
/// logged and the turn's outcome stands.
fn settle(what: &str, result: Result<(), TransportError>) -> Result<(), DaemonError> {
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.is_fatal() => Err(DaemonError::ChannelFatal(e.to_string())),
        Err(e) => {
            eprintln!("aivyx-matrix(daemon): {what} failed: {e}");
            Ok(())
        }
    }
}

/// Runs the Matrix channel against a running daemon. Only something that
/// can't be retried ends it; a daemon that is gone for a while is told to
/// the room, and the next message tries again.
#[allow(clippy::too_many_arguments)]
pub async fn run_matrix_daemon_session<T: MatrixTransport + 'static>(
    transport: Arc<T>,
    policy: MatrixPolicy,
    socket_path: PathBuf,
    role: Option<String>,
    shutdown: CancellationToken,
    team_run_channel: bool,
    team_trigger_rate_limit: Option<u32>,
    team_command_allowed_senders: Vec<String>,
) -> Result<(), DaemonError> {
    if !transport
        .room_is_encrypted(&policy.room_filter)
        .await
        .map_err(|e| DaemonError::Internal(e.to_string()))?
    {
        return Err(DaemonError::ChannelFatal(format!(
            "the Matrix room {} isn't encrypted — the assistant only talks in end-to-end-encrypted rooms",
            policy.room_filter
        )));
    }
    let mut session = ChatSession::new(socket_path.clone(), role, FrontendType::Matrix);
    let result = pump(
        transport,
        policy,
        &socket_path,
        &mut session,
        shutdown,
        team_run_channel,
        team_trigger_rate_limit,
        &team_command_allowed_senders,
    )
    .await;
    session.close().await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn pump<T: MatrixTransport + 'static>(
    transport: Arc<T>,
    policy: MatrixPolicy,
    socket_path: &Path,
    session: &mut ChatSession,
    shutdown: CancellationToken,
    team_run_channel: bool,
    team_trigger_rate_limit: Option<u32>,
    team_command_allowed_senders: &[String],
) -> Result<(), DaemonError> {
    let (mut asked, mut told) = (OncePerRoom::new(), OncePerRoom::new());
    let mut pending: Option<PendingTrigger<String>> = None;
    let mut history = Vec::new();
    let mut backoff = std::time::Duration::from_secs(1);
    let send = |room_id: String, text: String| {
        let t = Arc::clone(&transport);
        async move { t.send_message(OutgoingMessage { room_id, text }).await }
    };

    loop {
        let inbound = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return Ok(()),
            res = transport.next_inbound() => match res {
                Ok(i) => {
                    backoff = std::time::Duration::from_secs(1);
                    i
                }
                // Logged out, or the sync died: no retry can help.
                Err(e) if e.is_fatal() => return Err(DaemonError::ChannelFatal(e.to_string())),
                Err(e) => {
                    eprintln!("aivyx-matrix(daemon): {e}; retrying in {}s", backoff.as_secs());
                    tokio::select! {
                        _ = shutdown.cancelled() => return Ok(()),
                        _ = tokio::time::sleep(backoff) => {}
                    }
                    backoff = (backoff * 2).min(std::time::Duration::from_secs(60));
                    continue;
                }
            }
        };
        let m = match decide(&policy, inbound) {
            Action::Turn(m) => m,
            Action::AskToVerify { room_id } => {
                if asked.first(&room_id) {
                    let r = send(room_id, ASK_TO_VERIFY.into()).await;
                    settle("send", r)?;
                }
                continue;
            }
            Action::CantDecrypt { room_id } => {
                if told.first(&room_id) {
                    let r = send(room_id, CANT_DECRYPT.into()).await;
                    settle("send", r)?;
                }
                continue;
            }
            Action::Join { room_id } => {
                let r = transport.join_room(&room_id).await;
                settle("join", r)?;
                continue;
            }
            Action::Decline { room_id } => {
                let r = transport.decline_invite(&room_id).await;
                settle("decline", r)?;
                continue;
            }
            Action::Ignore => continue,
        };
        let text = m.text.trim().to_string();
        // Read between turns, so it can't stop one already running.
        if text == "/cancel" {
            continue;
        }
        if let Some(reply) = crate::channel_team_chain::handle_team_command(
            FrontendType::Matrix,
            &text,
            socket_path,
            &mut pending,
            &mut history,
            team_run_channel,
            team_trigger_rate_limit,
            m.sender.clone(),
            team_command_allowed_senders,
        )
        .await
        {
            let r = send(m.room_id.clone(), reply).await;
            settle("send", r)?;
            continue;
        }
        if let Some(gate) = gate_command::parse(&text) {
            let reply = session.resolve_gate(gate).await;
            let r = send(m.room_id.clone(), reply).await;
            settle("send", r)?;
            if let Some(answer) = session.resumed_turn().await {
                let r = send(m.room_id.clone(), answer_text(answer)).await;
                settle("send", r)?;
            }
            continue;
        }
        let answer = session.turn(m.text, Vec::new()).await;
        let r = send(m.room_id, answer_text(answer)).await;
        settle("send", r)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_channel_is_matrix_semitrusted() {
        let c = MatrixDaemonChannel::new();
        assert_eq!(c.platform(), ChannelPlatform::Matrix);
        assert_eq!(c.trust_tier(), aivyx_capability::TrustTier::SemiTrusted);
        assert_eq!(c.channel_name(), "aivyx-matrix-daemon");
    }

    use aivyx_matrix::transport::{Inbound, ScriptedTransport};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    /// Fake daemon: does the handshake, then swallows whatever follows.
    async fn fake_daemon() -> (PathBuf, tokio::task::JoinHandle<()>) {
        use crate::daemon_ipc::{DaemonEnvelope, encode_frame};
        let sock =
            std::env::temp_dir().join(format!("aivyx-matrix-daemon-{}.sock", uuid::Uuid::new_v4()));
        let listener = UnixListener::bind(&sock).expect("bind");
        let h = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.expect("accept");
            let ready = encode_frame(&DaemonEnvelope::DaemonReady {
                version: "0.1".into(),
            })
            .unwrap();
            s.write_all(&ready).await.unwrap();
            let mut tmp = [0u8; 2048];
            let _ = s.read(&mut tmp).await;
            let started = encode_frame(&DaemonEnvelope::SessionStarted {
                session_id: "s".into(),
            })
            .unwrap();
            s.write_all(&started).await.unwrap();
            while matches!(s.read(&mut tmp).await, Ok(n) if n > 0) {}
        });
        (sock, h)
    }

    fn policy() -> MatrixPolicy {
        MatrixPolicy {
            room_filter: "!home:x".into(),
            allowed_senders: vec!["@me:x".into()],
        }
    }

    #[tokio::test]
    async fn platform_error_then_shutdown_returns_promptly() {
        let (sock, _srv) = fake_daemon().await;
        let t = Arc::new(
            ScriptedTransport::with_queue(vec![])
                .encrypted_rooms(vec!["!home:x"])
                .then_fail(|| TransportError::Platform("boom".into())),
        );
        let shutdown = CancellationToken::new();
        let s2 = shutdown.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            s2.cancel();
        });
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_matrix_daemon_session(t, policy(), sock, None, shutdown, false, None, vec![]),
        )
        .await
        .expect("must not sleep out the backoff");
        assert!(r.is_ok());
    }

    #[tokio::test]
    async fn unauthorized_from_next_inbound_ends_the_session() {
        let (sock, _srv) = fake_daemon().await;
        let t = Arc::new(
            ScriptedTransport::with_queue(vec![])
                .encrypted_rooms(vec!["!home:x"])
                .then_fail(|| TransportError::Unauthorized("M_UNKNOWN_TOKEN".into())),
        );
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_matrix_daemon_session(
                t,
                policy(),
                sock,
                None,
                CancellationToken::new(),
                false,
                None,
                vec![],
            ),
        )
        .await
        .expect("returns");
        let e = r.expect_err("must be Err");
        assert!(matches!(e, DaemonError::ChannelFatal(_)), "{e:?}");
        assert!(e.to_string().contains("connect matrix"), "{e}");
    }

    #[tokio::test]
    async fn a_closed_inbound_stream_ends_the_session() {
        let (sock, _srv) = fake_daemon().await;
        let t = Arc::new(
            ScriptedTransport::with_queue(vec![])
                .encrypted_rooms(vec!["!home:x"])
                .then_fail(|| TransportError::Closed),
        );
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            run_matrix_daemon_session(
                t,
                policy(),
                sock,
                None,
                CancellationToken::new(),
                false,
                None,
                vec![],
            ),
        )
        .await
        .expect("must end, not back off forever");
        let e = r.expect_err("must be Err");
        assert!(matches!(e, DaemonError::ChannelFatal(_)), "{e:?}");
        assert!(e.to_string().contains("sync stopped"), "{e}");
    }

    #[tokio::test]
    async fn an_invite_is_joined_through_the_session() {
        let (sock, _srv) = fake_daemon().await;
        let t = Arc::new(
            ScriptedTransport::with_queue(vec![Inbound::Invite {
                room_id: "!home:x".into(),
                inviter: "@me:x".into(),
            }])
            .encrypted_rooms(vec!["!home:x"]),
        );
        let shutdown = CancellationToken::new();
        let (t2, s2) = (Arc::clone(&t), shutdown.clone());
        let run = tokio::spawn(run_matrix_daemon_session(
            t2,
            policy(),
            sock,
            None,
            s2,
            false,
            None,
            vec![],
        ));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        shutdown.cancel();
        run.await.unwrap().unwrap();
        assert_eq!(t.joined().await, vec!["!home:x".to_string()]);
    }
}

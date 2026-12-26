//! What the chat apps' daemon front ends share: a daemon session that opens
//! again after a restart ([`ChatSession`]), and for Telegram, Discord and
//! Slack the task that answers one chat ([`run_chat_task`]) and the routes
//! to those tasks ([`Routes`]).
//!
//! A front end has no other way to answer: the daemon holds the store. So a
//! failure is told to the chat (the details go to stderr), and the next
//! message tries again.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::path::PathBuf;

use aivyx_core::CancellationToken;
use tokio::sync::mpsc::error::SendError;
use tokio::sync::mpsc::{Receiver, Sender};

use crate::daemon_client::{DaemonCancelHandle, DaemonSession};
use crate::daemon_ipc::{FrontendType, IpcAttachment, StreamEventPayload};
use crate::daemon_server::DaemonError;
use crate::gate_command::{self, GateCommand};

/// The daemon couldn't be reached; the message wasn't handed over.
const UNREACHABLE: &str =
    "✗ I can't reach the Aivyx PA daemon right now. Please send that again in a moment.";
/// The connection ended while the daemon was answering.
const LOST: &str = "✗ The connection to the Aivyx PA daemon ended before it answered. It may \
                    have done part of the work; send that again if you still need it.";
const LOCKED: &str = "✗ Aivyx PA is locked. Unlock it on its own machine first (`aivyx-pa unlock`).";
const TOO_MANY: &str = "✗ Too many messages are waiting, so I didn't keep that one.";
const NOTHING_RUNNING: &str = "Nothing is running.";

/// Messages kept for after the running turn, per chat.
const MAX_WAITING: usize = 32;

/// One turn's events and its outcome text.
pub(crate) type TurnAnswer = (Vec<StreamEventPayload>, String);

/// A turn's answer, or what to say instead, as Matrix, Signal and Proton
/// show it.
pub(crate) fn answer_text(answer: Result<TurnAnswer, String>) -> String {
    match answer {
        Ok((events, outcome)) => crate::daemon_ipc::chat_reply(
            crate::discord_daemon_frontend::render_events_for_discord(&events),
            &events,
            &outcome,
        ),
        Err(text) => text,
    }
}

/// One chat's daemon session. Every error is a text for the chat.
pub(crate) struct ChatSession {
    socket_path: PathBuf,
    role: Option<String>,
    frontend: FrontendType,
    session: Option<DaemonSession>,
}

impl ChatSession {
    pub(crate) fn new(socket_path: PathBuf, role: Option<String>, frontend: FrontendType) -> Self {
        ChatSession { socket_path, role, frontend, session: None }
    }

    /// Connects if there is no session, or if the daemon closed it since the
    /// last message (it was restarted).
    pub(crate) async fn connect(&mut self) -> Result<&mut DaemonSession, String> {
        let still_open = self.session.take().and_then(|mut s| s.is_open().then_some(s));
        let open = match still_open {
            Some(s) => s,
            None => DaemonSession::connect(&self.socket_path, self.role.clone(), Some(self.frontend))
                .await
                .map_err(|e| {
                    eprintln!("aivyx-pa: connecting this chat to the daemon failed: {e}");
                    match e {
                        DaemonError::Locked(_) => LOCKED.to_string(),
                        _ => UNREACHABLE.to_string(),
                    }
                })?,
        };
        Ok(self.session.insert(open))
    }

    /// Runs a turn.
    pub(crate) async fn turn(
        &mut self,
        text: String,
        attachments: Vec<IpcAttachment>,
    ) -> Result<TurnAnswer, String> {
        let result = self.connect().await?.submit_input_with_attachments(text, attachments).await;
        result.map_err(|e| self.failed(&e))
    }

    /// Resolves a mission gate; the text says how it went.
    pub(crate) async fn resolve_gate(&mut self, gate: GateCommand) -> String {
        let session = match self.connect().await {
            Ok(s) => s,
            Err(text) => return text,
        };
        let done = if gate.approved { "approved" } else { "rejected" };
        match session.resolve_gate(gate.mission_id, gate.gate_id, gate.approved).await {
            Ok(()) => format!("✓ Gate {done}."),
            Err(e) => format!("✗ Gate resolve failed: {e}"),
        }
    }

    /// What an approved gate's mission went on to do, if one was approved.
    pub(crate) async fn resumed_turn(&mut self) -> Option<Result<TurnAnswer, String>> {
        let result = self.session.as_mut()?.resumed_turn().await;
        result.map_err(|e| self.failed(&e)).transpose()
    }

    pub(crate) fn cancel_handle(&self) -> Option<DaemonCancelHandle> {
        self.session.as_ref().map(DaemonSession::cancel_handle)
    }

    pub(crate) async fn close(self) {
        if let Some(s) = self.session {
            let _ = s.disconnect().await;
        }
    }

    /// A turn failed. What is left of its answer would be taken for the
    /// next one's, so the session is dropped either way.
    fn failed(&mut self, e: &DaemonError) -> String {
        eprintln!("aivyx-pa: a chat turn failed: {e}");
        let still_open = self.session.take().is_some_and(|mut s| s.is_open());
        if still_open { format!("✗ That didn't work: {e}") } else { LOST.to_string() }
    }
}

/// One chat in one app.
#[async_trait::async_trait]
pub(crate) trait Chat: Send + Sync {
    type Message: Send + Sync + 'static;

    /// What to call it in a log line.
    fn name(&self) -> String;
    fn text<'a>(&self, message: &'a Self::Message) -> &'a str;
    fn attachments(&self, _message: &Self::Message) -> Vec<IpcAttachment> {
        Vec::new()
    }
    /// The answer to a `/team` command, a yes/no to one, or a command the
    /// sender may not give; `None` for everything else.
    async fn command(&mut self, message: &Self::Message) -> Option<String>;
    fn render(&self, events: &[StreamEventPayload], outcome: &str) -> String;
    async fn send(&self, text: String) -> Result<(), String>;
}

/// A reply that can't be sent is logged; the chat goes on.
async fn say<C: Chat>(chat: &C, text: String) {
    if let Err(e) = chat.send(text).await {
        eprintln!("aivyx-pa: sending to {} failed: {e}", chat.name());
    }
}

/// Answers one chat until its mailbox closes or `shutdown`. While a turn
/// runs, `/cancel` stops it and everything else waits its turn.
pub(crate) async fn run_chat_task<C: Chat>(
    mut chat: C,
    mut session: ChatSession,
    mut mailbox: Receiver<C::Message>,
    shutdown: CancellationToken,
) {
    let mut waiting = VecDeque::new();
    while !shutdown.is_cancelled() {
        let message = match waiting.pop_front() {
            Some(m) => m,
            None => tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                m = mailbox.recv() => match m {
                    Some(m) => m,
                    None => break,
                }
            },
        };
        let text = chat.text(&message).trim().to_string();
        if text == "/cancel" {
            say(&chat, NOTHING_RUNNING.into()).await;
            continue;
        }
        if let Some(reply) = chat.command(&message).await {
            say(&chat, reply).await;
            continue;
        }
        let gate = gate_command::parse(&text);
        let is_gate = gate.is_some();
        if let Some(gate) = gate {
            let reply = session.resolve_gate(gate).await;
            say(&chat, reply).await;
        } else if let Err(reply) = session.connect().await {
            say(&chat, reply).await;
            continue;
        }
        let cancel = session.cancel_handle();
        let turn = async {
            if is_gate {
                session.resumed_turn().await
            } else {
                let attachments = chat.attachments(&message);
                Some(session.turn(chat.text(&message).to_string(), attachments).await)
            }
        };
        let answer = while_it_runs(&chat, turn, cancel, &mut mailbox, &mut waiting).await;
        match answer {
            Some(Ok((events, outcome))) => say(&chat, chat.render(&events, &outcome)).await,
            Some(Err(reply)) => say(&chat, reply).await,
            None => {}
        }
    }
    session.close().await;
}

/// Runs `turn` to its end while reading the chat.
async fn while_it_runs<C: Chat, T>(
    chat: &C,
    turn: impl Future<Output = T>,
    cancel: Option<DaemonCancelHandle>,
    mailbox: &mut Receiver<C::Message>,
    waiting: &mut VecDeque<C::Message>,
) -> T {
    tokio::pin!(turn);
    let mut open = true;
    loop {
        tokio::select! {
            // First, so the turn is submitted before a cancel for it is sent.
            biased;
            answer = &mut turn => return answer,
            message = mailbox.recv(), if open => match message {
                None => open = false,
                Some(m) if chat.text(&m).trim() == "/cancel" => {
                    if let Some(c) = &cancel {
                        c.cancel().await;
                    }
                }
                Some(m) if waiting.len() < MAX_WAITING => waiting.push_back(m),
                Some(_) => say(chat, TOO_MANY.into()).await,
            }
        }
    }
}

struct Route<M> {
    mailbox: Sender<M>,
    task: tokio::task::JoinHandle<()>,
}

/// The running chat tasks, by chat.
pub(crate) struct Routes<K, M>(HashMap<K, Route<M>>);

impl<K: Eq + Hash + Clone, M> Routes<K, M> {
    pub(crate) fn new() -> Self {
        Routes(HashMap::new())
    }

    /// Hands `message` to `chat`'s task, starting one when there is none or
    /// it has ended (it panicked): the message isn't lost with it.
    pub(crate) async fn deliver(
        &mut self,
        chat: K,
        mut message: M,
        start: impl Fn(Receiver<M>) -> tokio::task::JoinHandle<()>,
    ) {
        if let Some(route) = self.0.get(&chat) {
            match route.mailbox.send(message).await {
                Ok(()) => return,
                Err(SendError(m)) => message = m,
            }
        }
        let (mailbox, rx) = tokio::sync::mpsc::channel(MAX_WAITING);
        let task = start(rx);
        // The receiver is alive and empty: this can't fail or wait.
        let _ = mailbox.try_send(message);
        self.0.insert(chat, Route { mailbox, task });
    }

    /// Waits for every chat to finish what it is doing.
    pub(crate) async fn finish(self) {
        for Route { mailbox, task } in self.0.into_values() {
            drop(mailbox);
            if let Err(e) = task.await {
                eprintln!("aivyx-pa: a chat's task ended badly: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon_ipc::{
        DaemonEnvelope, FrameError, FrontendMessage, decode_frame, encode_frame,
    };
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{UnixListener, UnixStream};

    /// A daemon that answers "echo: <text>", keeps "slow" running until it is
    /// cancelled, and dies during "die".
    struct FakeDaemon(tokio::task::JoinHandle<()>);

    impl FakeDaemon {
        fn start(socket: &Path) -> Self {
            let _ = std::fs::remove_file(socket);
            let listener = UnixListener::bind(socket).expect("bind");
            FakeDaemon(tokio::spawn(async move {
                let mut clients = tokio::task::JoinSet::new();
                loop {
                    let (stream, _) = listener.accept().await.expect("accept");
                    clients.spawn(Self::serve(stream));
                }
            }))
        }

        /// Ends it, its connections included.
        async fn stop(self) {
            self.0.abort();
            let _ = self.0.await;
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        async fn serve(mut s: UnixStream) {
            let mut buf = Vec::new();
            let mut slow = false;
            let ready = DaemonEnvelope::DaemonReady { version: "0".into() };
            s.write_all(&encode_frame(&ready).unwrap()).await.unwrap();
            loop {
                let message = loop {
                    match decode_frame::<FrontendMessage>(&buf) {
                        Ok((m, n)) => {
                            buf.drain(..n);
                            break m;
                        }
                        Err(FrameError::IncompleteBuf) => {
                            if s.read_buf(&mut buf).await.unwrap_or(0) == 0 {
                                return;
                            }
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                let done = |outcome: String| DaemonEnvelope::TurnComplete {
                    session_id: "s".into(),
                    outcome,
                };
                let reply = match message {
                    FrontendMessage::StartSession { .. } => {
                        DaemonEnvelope::SessionStarted { session_id: "s".into() }
                    }
                    FrontendMessage::SubmitInput { text, .. } if text == "die" => return,
                    FrontendMessage::SubmitInput { text, .. } if text == "slow" => {
                        slow = true;
                        continue;
                    }
                    FrontendMessage::SubmitInput { text, .. } => done(format!("echo: {text}")),
                    FrontendMessage::CancelTurn { .. } if slow => {
                        slow = false;
                        done("cancelled".into())
                    }
                    _ => continue,
                };
                s.write_all(&encode_frame(&reply).unwrap()).await.unwrap();
            }
        }
    }

    struct FakeChat {
        sent: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Chat for FakeChat {
        type Message = String;
        fn name(&self) -> String {
            "the test chat".into()
        }
        fn text<'a>(&self, message: &'a String) -> &'a str {
            message
        }
        async fn command(&mut self, message: &String) -> Option<String> {
            (message == "/team status").then(|| "no missions".into())
        }
        fn render(&self, _events: &[StreamEventPayload], outcome: &str) -> String {
            outcome.into()
        }
        async fn send(&self, text: String) -> Result<(), String> {
            if text.contains("unsendable") {
                return Err("the app refused it".into());
            }
            self.sent.lock().unwrap().push(text);
            Ok(())
        }
    }

    struct Running {
        _dir: tempfile::TempDir,
        socket: PathBuf,
        mailbox: Sender<String>,
        sent: Arc<Mutex<Vec<String>>>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Running {
        fn start() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("d.sock");
            let sent = Arc::new(Mutex::new(Vec::new()));
            let (mailbox, rx) = tokio::sync::mpsc::channel(MAX_WAITING);
            let session = ChatSession::new(socket.clone(), None, FrontendType::Telegram);
            let chat = FakeChat { sent: Arc::clone(&sent) };
            let task = tokio::spawn(run_chat_task(chat, session, rx, CancellationToken::new()));
            Running { _dir: dir, socket, mailbox, sent, task }
        }

        async fn say(&self, text: &str) {
            self.mailbox.send(text.into()).await.expect("the task is alive");
        }

        /// Waits until `n` replies were sent, and returns them all.
        async fn replies(&self, n: usize) -> Vec<String> {
            for _ in 0..500 {
                let sent = self.sent.lock().unwrap().clone();
                if sent.len() >= n {
                    return sent;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("only got {:?}", self.sent.lock().unwrap());
        }
    }

    #[tokio::test]
    async fn a_reply_that_cant_be_sent_does_not_end_the_chat() {
        let r = Running::start();
        let _d = FakeDaemon::start(&r.socket);
        r.say("unsendable").await;
        r.say("/team status").await;
        r.say("hello").await;
        assert_eq!(r.replies(2).await, ["no missions", "echo: hello"]);
    }

    #[tokio::test]
    async fn a_restarted_daemon_answers_the_next_message() {
        let r = Running::start();
        let d = FakeDaemon::start(&r.socket);
        r.say("one").await;
        r.replies(1).await;
        d.stop().await;
        let _d = FakeDaemon::start(&r.socket);
        r.say("two").await;
        assert_eq!(r.replies(2).await, ["echo: one", "echo: two"]);
    }

    #[tokio::test]
    async fn a_daemon_that_is_gone_is_told_and_the_chat_goes_on() {
        let r = Running::start();
        r.say("one").await;
        assert_eq!(r.replies(1).await, [UNREACHABLE]);
        let _d = FakeDaemon::start(&r.socket);
        r.say("die").await;
        assert_eq!(r.replies(2).await[1], LOST);
        r.say("two").await;
        assert_eq!(r.replies(3).await[2], "echo: two");
    }

    #[tokio::test]
    async fn cancel_stops_the_running_turn_and_the_rest_waits_in_order() {
        let r = Running::start();
        let _d = FakeDaemon::start(&r.socket);
        r.say("slow").await;
        r.say("a").await;
        r.say("b").await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(r.sent.lock().unwrap().is_empty(), "the turn is still running");
        r.say(" /cancel ").await;
        assert_eq!(r.replies(3).await, ["cancelled", "echo: a", "echo: b"]);
        r.say("/cancel").await;
        assert_eq!(r.replies(4).await[3], NOTHING_RUNNING);
    }

    #[tokio::test]
    async fn too_many_waiting_messages_are_refused_out_loud() {
        let r = Running::start();
        let _d = FakeDaemon::start(&r.socket);
        r.say("slow").await;
        for i in 0..=MAX_WAITING {
            r.say(&i.to_string()).await;
        }
        assert_eq!(r.replies(1).await, [TOO_MANY]);
        r.say("/cancel").await;
        let sent = r.replies(2 + MAX_WAITING).await;
        assert_eq!(sent[1], "cancelled");
        assert_eq!(sent[1 + MAX_WAITING], format!("echo: {}", MAX_WAITING - 1));
        drop(r.mailbox);
        r.task.await.unwrap();
    }

    #[tokio::test]
    async fn a_chat_whose_task_ended_gets_a_new_one_with_the_same_message() {
        let mut routes: Routes<i64, &str> = Routes::new();
        let (tx, mut got) = tokio::sync::mpsc::unbounded_channel();
        // Each task takes one message and ends, as if it had panicked.
        let start = |mut rx: Receiver<&'static str>| {
            let tx = tx.clone();
            tokio::spawn(async move { tx.send(rx.recv().await.unwrap()).unwrap() })
        };
        for message in ["one", "two", "three"] {
            routes.deliver(7, message, start).await;
            let taken = tokio::time::timeout(Duration::from_secs(5), got.recv()).await;
            assert_eq!(taken, Ok(Some(message)));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        routes.finish().await;
    }
}

//! One conversation and everything around it: what arrives goes in, and what
//! to [`Do`] comes out. It talks to nothing itself, so both interfaces drive
//! it their own way and the tests need no daemon.

use std::collections::VecDeque;

use aivyx_ipc::protocol::{DaemonEnvelope, StreamEventPayload, turn_outcome_correction};
use aivyx_line::{Id, PageLine, State};
use chrono::Local;
use web_time::{Duration, Instant};

use crate::board::{Ask, Board, Part, Words};
use crate::news::{Answer, News, Told};
use crate::strips::{first_line, written_out};

/// Something for the interface to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Submit(String),
    Cancel,
    Resolve { request_id: String, signed: bool, note: Option<String> },
    Gate { mission_id: String, gate_id: String, signed: bool },
    Give { strip: Id, answer: Answer, signed: bool, note: Option<String> },
    Mission(String),
    /// The page before this entry, or the newest.
    Record(Option<u64>),
    Tools,
    Reminder { strip: Id, id: String, done: bool },
    Quit,
}

/// What the daemon owes an answer to, in the order it was asked.
#[derive(Debug, PartialEq)]
pub enum Owed {
    Turn,
    Gate { strip: Id, ask: Ask },
}

pub struct Desk {
    pub board: Board,
    pub queued: VecDeque<String>,
    pub owed: VecDeque<Owed>,
    pub connected: bool,
    pub cancelled: bool,
    /// The model the last reply went to.
    pub model: Option<String>,
    /// Goes up when something is answered or starts waiting, so a look at
    /// the daemon from before that is not taken for how things are now.
    pub changes: u64,
    words: Words,
}

pub const LOST: &str = "The daemon can't be reached. Trying again every few seconds.";

impl Desk {
    pub fn new(words: Words) -> Self {
        Self {
            board: Board::new(words),
            queued: VecDeque::new(),
            owed: VecDeque::new(),
            connected: true,
            cancelled: false,
            model: None,
            changes: 0,
            words,
        }
    }

    // ---- what arrives --------------------------------------------------

    pub fn message(&mut self, message: DaemonEnvelope, now: Instant) -> Vec<Do> {
        match message {
            DaemonEnvelope::StreamEvent { event, .. } => self.stream(event, now),
            DaemonEnvelope::TurnComplete { outcome, .. } => {
                if self.owed.front() == Some(&Owed::Turn) {
                    self.owed.pop_front();
                }
                self.turn_ended(&outcome);
                return self.next_queued();
            }
            DaemonEnvelope::GateResolved { approved, .. } => {
                if let Some(Owed::Gate { strip, .. }) = self.owed.front() {
                    let strip = *strip;
                    self.owed.pop_front();
                    self.board.accepted(strip, None, true);
                    if approved {
                        // The mission goes on, as a reply of its own.
                        let title = self.board.line.get(strip).map(|s| s.title.clone()).unwrap_or_default();
                        self.board.send(&format!("Go on: {title}"));
                        self.owed.push_front(Owed::Turn);
                    }
                }
                return self.next_queued();
            }
            DaemonEnvelope::Error { message, .. } => {
                match self.owed.pop_front() {
                    Some(Owed::Gate { strip, ask }) => self.board.refused(strip, ask, &message),
                    Some(Owed::Turn) => {
                        self.board.warn(&message);
                        self.board.finish(State::Failed, "");
                    }
                    None => self.board.warn(&message),
                }
                return self.next_queued();
            }
            DaemonEnvelope::Locked { message } => self.board.warn(&message),
            _ => {}
        }
        Vec::new()
    }

    fn stream(&mut self, event: StreamEventPayload, now: Instant) {
        match event {
            StreamEventPayload::Text { text } => self.board.add(Part::Said(text)),
            StreamEventPayload::ToolCallStarted { tool_name, input, .. } => self.board.call(&tool_name, &input),
            StreamEventPayload::ToolOutput { tool_name, chunk, .. } => self.board.output(&tool_name, &chunk),
            StreamEventPayload::ToolCallFinished { tool_name, outcome_summary, .. } => {
                self.board.result(&tool_name, &outcome_summary);
            }
            StreamEventPayload::ApprovalRequest { request_id, tool, input, reason, expires_in_secs, .. } => {
                let until = now + Duration::from_secs(expires_in_secs);
                self.board.hold_call(request_id, &tool, &input, &reason, until);
            }
            StreamEventPayload::ApprovalGate { mission_id, gate_id, reason, scope } => {
                let mut page: Vec<PageLine> = reason.lines().map(|l| PageLine::Text(written_out(l))).collect();
                page.extend(scope.map(|s| PageLine::Text(format!("It asks for {}.", written_out(&s)))));
                self.board.hold_gate(&mission_id, &gate_id, page);
                self.changes += 1;
            }
            StreamEventPayload::ModelRouted { model, .. } => self.model = Some(model),
            StreamEventPayload::SharedConsentRequested { model, endpoint, why, estimated_tokens, can_allow_here } => {
                let how = if can_allow_here { self.words.shared } else { "" };
                self.board.warn(&format!(
                    "{why} It could go to {model} on {endpoint}, about {estimated_tokens} tokens, which leaves this machine.{how}"
                ));
            }
            StreamEventPayload::Status { .. } => {}
        }
    }

    fn turn_ended(&mut self, outcome: &str) {
        let cancelled = std::mem::take(&mut self.cancelled);
        if outcome == "cancelled" || (cancelled && !outcome.starts_with("completed: ")) {
            return self.board.finish(State::Done, "stopped");
        }
        let completed = outcome.starts_with("completed: ");
        if let Some(more) = turn_outcome_correction(self.board.said(), outcome) {
            let (part, notice) = match completed {
                // The reply itself, or what the daemon added to it.
                true => (Part::Note(more), None),
                false => {
                    // The strip says that it failed.
                    let why = more.strip_prefix("failed: ").unwrap_or(&more).to_string();
                    (Part::Warning(why.clone()), Some(why))
                }
            };
            self.board.add(part);
            if let Some(notice) = notice {
                self.board.notice = Some(first_line(&notice));
            }
        }
        match outcome {
            _ if completed => self.board.finish(State::Done, ""),
            // It stopped to ask; what it asks waits on its own strip.
            o if o.starts_with("escalated: ") => self.board.finish(State::Done, "needs approval"),
            _ => self.board.finish(State::Failed, ""),
        }
    }

    pub fn next_queued(&mut self) -> Vec<Do> {
        if !self.owed.is_empty() {
            return Vec::new();
        }
        let Some(text) = self.queued.pop_front() else { return Vec::new() };
        self.board.queue(&self.queued);
        self.submit(text)
    }

    pub fn submit(&mut self, text: String) -> Vec<Do> {
        self.board.send(&text);
        self.owed.push_back(Owed::Turn);
        vec![Do::Submit(text)]
    }

    /// A message from the operator: now, or after what is running.
    pub fn say(&mut self, text: &str) -> Vec<Do> {
        self.board.notice = None;
        if self.owed.is_empty() {
            return self.submit(text.to_string());
        }
        self.queued.push_back(text.to_string());
        self.board.queue(&self.queued);
        Vec::new()
    }

    pub fn stop(&mut self) -> Vec<Do> {
        self.cancelled = true;
        vec![Do::Cancel]
    }

    /// The last queued message, taken back.
    pub fn take_back(&mut self) -> Option<String> {
        let text = self.queued.pop_back()?;
        self.board.queue(&self.queued);
        Some(text)
    }

    /// Every queued message, taken back.
    pub fn take_back_all(&mut self) -> Vec<String> {
        let all = self.queued.drain(..).collect();
        self.board.queue(&self.queued);
        all
    }

    /// The connection closed. Returns the messages that were not sent.
    pub fn lost(&mut self) -> Vec<String> {
        if !std::mem::take(&mut self.connected) {
            return Vec::new();
        }
        self.board.add(Part::Warning("The connection to the daemon was lost here.".into()));
        self.board.finish(State::Failed, "cut off");
        for owed in std::mem::take(&mut self.owed) {
            if let Owed::Gate { strip, ask } = owed {
                self.board.refused(strip, ask, "the connection was lost");
            }
        }
        let unsent = self.take_back_all();
        self.board.notice = Some(LOST.into());
        unsent
    }

    /// It is there again.
    pub fn back(&mut self) {
        self.connected = true;
        self.model = None;
        self.cancelled = false;
        self.changes += 1;
        self.board.notice =
            Some("Connected again, as a new conversation: it doesn't know what was said above.".into());
    }

    /// Shows a look at the daemon. `false` when it is out of date.
    pub fn news(&mut self, news: &News, asked_at: u64) -> bool {
        if asked_at != self.changes {
            return false;
        }
        self.board.news(news, Local::now());
        true
    }

    // ---- answers -------------------------------------------------------

    /// The operator's answer to a strip that waits.
    pub fn answer(&mut self, strip: Id, signed: bool, note: Option<String>) -> Vec<Do> {
        if !self.connected {
            self.board.notice = Some(LOST.into());
            return Vec::new();
        }
        self.changes += 1;
        let Some(ask) = self.board.answered(strip, signed, note.as_deref()) else {
            return Vec::new();
        };
        vec![match ask {
            Ask::Call { request_id, .. } => Do::Resolve { request_id, signed, note },
            Ask::Gate { mission_id, gate_id } => {
                let ask = Ask::Gate { mission_id: mission_id.clone(), gate_id: gate_id.clone() };
                self.owed.push_back(Owed::Gate { strip, ask });
                Do::Gate { mission_id, gate_id, signed }
            }
            Ask::Other(answer) => Do::Give { strip, answer, signed, note },
        }]
    }

    /// What became of a [`Do::Give`].
    pub fn gave(&mut self, strip: Id, answer: Answer, told: Told) {
        self.changes += 1;
        let ends = !matches!(answer, Answer::Team { .. });
        match told {
            Told::Done(said) => self.board.accepted(strip, said, ends),
            Told::Failed(why) => self.board.failed(strip, &why),
            Told::NotTaken(why) => self.board.refused(strip, Ask::Other(answer), &why),
        }
    }

    /// What became of a [`Do::Mission`].
    pub fn mission_told(&mut self, told: Result<(), String>) {
        self.changes += 1;
        self.board.mission_starting(None);
        if let Err(why) = told {
            // Not `warn`: the reply that happens to run has no part in it.
            self.board.notice = Some(format!("The mission didn't start: {}", first_line(&why)));
        }
    }

    /// What became of a [`Do::Reminder`]. `Ok(false)`: it had gone off.
    pub fn reminder_told(&mut self, strip: Id, done: bool, told: Result<bool, String>) {
        self.changes += 1;
        match told {
            Ok(true) => {
                self.board.reminder_changed(strip, done);
                self.board.notice = (!done).then(|| "Put off for an hour.".into());
            }
            Ok(false) => self.board.notice = Some("That reminder has already gone off.".into()),
            Err(why) => self.board.warn(&format!("The reminder didn't change: {why}")),
        }
    }

    /// What the now line says when nothing waits.
    pub fn status(&self) -> &'static str {
        if !self.connected {
            "not connected"
        } else if !self.owed.is_empty() {
            "working"
        } else {
            "nothing needs you"
        }
    }
}

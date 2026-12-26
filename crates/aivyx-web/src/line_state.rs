//! What the Line shows and what it asks of the daemon. No browser calls, so
//! it is tested natively; `line_view` draws it.
//!
//! The strips and the rules for answering them are `aivyx-desk`'s, the same
//! as in the terminal. Here is only how the Studio's one connection carries
//! them: every question gets an id, and the answer is matched by it.

use std::collections::{HashMap, HashSet};

use aivyx_desk::strips::first_line;
use aivyx_desk::{Answer, Desk, Do, News, Words};
use aivyx_ipc::briefing::NeedsYouAction;
use aivyx_ipc::parked::ParkedState;
use aivyx_ipc::protocol::{
    DaemonEnvelope, FrontendMessage, PersonaProposalResolution, QueryPayload, QueryResponsePayload,
    StreamEventPayload,
};
use aivyx_line::Id;
use web_time::{Duration, Instant};

const SNOOZE_SECS: u64 = 3600;
/// A look that got no answer by then is given up.
const LOOK_GIVEN_UP: Duration = Duration::from_secs(20);

/// Something was asked for; its answer comes back under an id.
#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Give { strip: Id, answer: Answer, signed: bool },
    Mission { goal: String },
    Reminder { strip: Id, done: bool },
    /// Pausing, going on with or stopping a mission.
    Control(Control),
}

/// One look at everything beside the conversation, while its parts arrive.
struct Look {
    number: u64,
    /// `Desk::changes` when it was asked.
    asked_at: u64,
    since: Instant,
    news: News,
    waiting: HashSet<&'static str>,
}

/// What a mission's buttons do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    GoOn,
    Stop,
}

pub struct LineUi {
    pub desk: Desk,
    /// The text in the box.
    pub draft: String,
    /// The last message that was sent, to send it again.
    pub last_sent: String,
    /// The strip just signed, which slides across the line once.
    pub crossed: Option<Id>,
    /// Show every planned strip, not only the next few.
    pub all_planned: bool,
    session: Option<String>,
    /// The reply stopped to ask for another model; `ConsentCard` shows that.
    pub consent_asked: bool,
    /// A first look has arrived.
    pub loaded: bool,
    look: Option<Look>,
    asked: HashMap<String, Asked>,
    number: u64,
}

impl Default for LineUi {
    fn default() -> Self {
        Self {
            // Buttons say what the terminal's words say.
            desk: Desk::new(Words::default()),
            draft: String::new(),
            last_sent: String::new(),
            crossed: None,
            all_planned: false,
            session: None,
            consent_asked: false,
            loaded: false,
            look: None,
            asked: HashMap::new(),
            number: 0,
        }
    }
}

fn query(id: String, payload: QueryPayload) -> FrontendMessage {
    FrontendMessage::Query { id, payload }
}

fn look_id(number: u64, part: &str) -> String {
    format!("line-look:{number}:{part}")
}

impl LineUi {
    pub fn ready(&self) -> bool {
        self.session.is_some()
    }

    /// Moves the clock and everything that depends on it.
    pub fn tick(&mut self, clock: &str, now: Instant) {
        self.desk.board.clock = clock.to_string();
        self.desk.board.refresh(now);
    }

    // ---- the connection ------------------------------------------------

    pub fn session_started(&mut self, id: String) {
        self.session = Some(id);
        if !self.desk.connected {
            self.desk.back();
        }
    }

    /// The connection closed: what was asked on it gets no answer.
    pub fn lost(&mut self) {
        self.session = None;
        self.look = None;
        let unsent = self.desk.lost();
        if !unsent.is_empty() {
            let mut parts = vec![std::mem::take(&mut self.draft)];
            parts.retain(|p| !p.trim().is_empty());
            parts.extend(unsent);
            self.draft = parts.join("\n\n");
        }
        for (_, asked) in std::mem::take(&mut self.asked) {
            let why = "the connection was lost".to_string();
            match asked {
                Asked::Give { strip, answer, .. } => self.desk.gave(strip, answer, Err(why)),
                Asked::Mission { goal } => self.no_mission(goal, why),
                Asked::Reminder { .. } | Asked::Control(_) => {}
            }
        }
        self.desk.board.notice = Some(aivyx_desk::LOST.into());
    }

    /// Whether a message is for the Line.
    pub fn takes(&self, message: &DaemonEnvelope) -> bool {
        match message {
            // `ConsentCard` asks that one.
            DaemonEnvelope::StreamEvent { event: StreamEventPayload::SharedConsentRequested { .. }, .. } => false,
            DaemonEnvelope::StreamEvent { session_id, .. } | DaemonEnvelope::TurnComplete { session_id, .. } => {
                self.session.as_deref() == Some(session_id)
            }
            DaemonEnvelope::GateResolved { .. }
            | DaemonEnvelope::Error { .. } => true,
            DaemonEnvelope::QueryResponse { id, .. } => id.starts_with("line-"),
            DaemonEnvelope::PersonaProposalResolved { id, .. } => self.asked.contains_key(id),
            _ => false,
        }
    }

    /// Takes in a message and returns what to send.
    pub fn message(&mut self, message: DaemonEnvelope, now: Instant) -> Vec<FrontendMessage> {
        match message {
            DaemonEnvelope::QueryResponse { id, payload } => match self.asked.remove(&id) {
                Some(asked) => {
                    self.told(asked, payload);
                    self.look(now)
                }
                None => self.looked(&id, payload, now),
            },
            DaemonEnvelope::PersonaProposalResolved { id, ok, error, .. } => {
                if let Some(Asked::Give { strip, answer, .. }) = self.asked.remove(&id) {
                    let why = || error.unwrap_or_else(|| "it was not accepted".into());
                    self.desk.gave(strip, answer, if ok { Ok(None) } else { Err(why()) });
                }
                self.look(now)
            }
            mut other => {
                // The outcome asks the same in the words of a chat channel.
                if let DaemonEnvelope::TurnComplete { outcome, .. } = &mut other
                    && std::mem::take(&mut self.consent_asked)
                {
                    *outcome = "completed: It needs your answer before it can go on.".into();
                }
                let todo = self.desk.message(other, now);
                self.perform(todo)
            }
        }
    }

    /// The daemon's answer to something asked here.
    fn told(&mut self, asked: Asked, payload: QueryResponsePayload) {
        let payload = match payload {
            QueryResponsePayload::QueryError { message, .. } => Err(message),
            other => Ok(other),
        };
        match asked {
            Asked::Give { strip, answer, signed } => {
                let told = payload.and_then(|p| match p {
                    QueryResponsePayload::ParkedStepResolved { step } if step.state == ParkedState::Failed => {
                        Err(step.result.unwrap_or_else(|| "the step failed".into()))
                    }
                    QueryResponsePayload::ParkedStepResolved { step } => Ok(step.result.filter(|_| signed)),
                    _ => Ok(None),
                });
                self.desk.gave(strip, answer, told);
            }
            Asked::Mission { goal } => match payload {
                Ok(_) => self.desk.mission_told(Ok(())),
                Err(why) => self.no_mission(goal, why),
            },
            Asked::Reminder { strip, done } => {
                let told = payload.map(|p| matches!(p, QueryResponsePayload::ReminderUpdated { ok: true, .. }));
                self.desk.reminder_told(strip, done, told);
            }
            Asked::Control(what) => {
                self.desk.changes += 1;
                self.desk.board.notice = match (payload, what) {
                    (Err(why), _) => Some(format!("That didn't work: {}", first_line(&why))),
                    // The step that runs is let finish, which can take minutes.
                    (Ok(_), Control::Stop) => Some("The mission stops when the step it is on ends.".into()),
                    (Ok(_), Control::Pause) => Some("The mission pauses when the step it is on ends.".into()),
                    (Ok(_), Control::GoOn) => None,
                };
            }
        }
    }

    /// A mission didn't start: what it was to do goes back in the box, unless
    /// something else is being written there.
    fn no_mission(&mut self, goal: String, why: String) {
        if self.draft.trim().is_empty() {
            self.draft = goal;
        }
        self.desk.mission_told(Err(why));
    }

    // ---- what is new beside the conversation ---------------------------

    /// Asks for everything beside the conversation, unless that is under way.
    pub fn look(&mut self, now: Instant) -> Vec<FrontendMessage> {
        if self.session.is_none() || self.look.as_ref().is_some_and(|l| now - l.since < LOOK_GIVEN_UP) {
            return Vec::new();
        }
        self.number += 1;
        self.look = Some(Look {
            number: self.number,
            asked_at: self.desk.changes,
            since: now,
            news: News::default(),
            waiting: HashSet::from(["briefing", "missions", "loop"]),
        });
        vec![
            query(look_id(self.number, "briefing"), QueryPayload::GetBriefing),
            query(look_id(self.number, "missions"), QueryPayload::TeamMissionList),
            query(look_id(self.number, "loop"), QueryPayload::LoopStatus),
        ]
    }

    /// One part of a look arrived. A part that failed stays unread, and what
    /// the line already shows of it stays.
    fn looked(&mut self, id: &str, payload: QueryResponsePayload, now: Instant) -> Vec<FrontendMessage> {
        let Some(look) = &mut self.look else { return Vec::new() };
        let number = look.number;
        let part = id.strip_prefix(&look_id(number, "")).unwrap_or_default();
        if !look.waiting.remove(part) {
            return Vec::new();
        }
        let mut more = Vec::new();
        match payload {
            QueryResponsePayload::Briefing { briefing } => {
                // The briefing gives one sentence; what is signed is the
                // whole of it.
                let asks = |f: fn(&NeedsYouAction) -> bool| briefing.needs_you.iter().any(|n| f(&n.action));
                if asks(|a| matches!(a, NeedsYouAction::ParkedStep { .. })) {
                    more.push(("parked", QueryPayload::GetParkedSteps));
                }
                if asks(|a| matches!(a, NeedsYouAction::Review)) {
                    let filter = QueryPayload::ListPersonaProposals { status_filter: "Pending".into(), limit: 50 };
                    more.push(("proposals", filter));
                }
                look.news.briefing = Some(briefing);
            }
            QueryResponsePayload::TeamMissionList { missions } => look.news.missions = Some(missions),
            QueryResponsePayload::LoopStatus { state, remaining, .. } => {
                look.news.backlog = state.active.then_some(remaining);
            }
            QueryResponsePayload::ParkedSteps { steps } => look.news.parked = steps,
            QueryResponsePayload::ListPersonaProposals { proposals, .. } => look.news.proposals = proposals,
            _ => {}
        }
        look.waiting.extend(more.iter().map(|(part, _)| *part));
        if look.waiting.is_empty()
            && let Some(look) = self.look.take()
        {
            self.loaded = true;
            if !self.desk.news(&look.news, look.asked_at) {
                return self.look(now);
            }
        }
        more.into_iter().map(|(part, payload)| query(look_id(number, part), payload)).collect()
    }

    // ---- what the operator does ----------------------------------------

    pub fn send(&mut self) -> Vec<FrontendMessage> {
        let text = self.draft.trim().to_string();
        if text.is_empty() || !self.ready() {
            return Vec::new();
        }
        self.draft.clear();
        self.say(text)
    }

    pub fn send_again(&mut self) -> Vec<FrontendMessage> {
        if !self.ready() {
            if self.draft.trim().is_empty() {
                self.draft = self.last_sent.clone();
            }
            return Vec::new();
        }
        self.say(self.last_sent.clone())
    }

    fn say(&mut self, text: String) -> Vec<FrontendMessage> {
        let todo = self.desk.say(&text);
        self.last_sent = text;
        self.perform(todo)
    }

    /// Gives what is in the box to the team, as a mission.
    pub fn send_to_team(&mut self) -> Vec<FrontendMessage> {
        let goal = self.draft.trim().to_string();
        if goal.is_empty() || !self.ready() {
            return Vec::new();
        }
        self.draft.clear();
        self.desk.board.notice = None;
        self.desk.board.mission_starting(Some(&goal));
        self.perform(vec![Do::Mission(goal)])
    }

    /// Stops the reply. A call it waits for is turned down first.
    pub fn stop(&mut self) -> Vec<FrontendMessage> {
        let mut todo = Vec::new();
        if let Some(strip) = self.desk.board.waiting_call() {
            todo = self.desk.answer(strip, false, None);
        }
        let unsent = self.desk.take_back_all();
        if !unsent.is_empty() && self.draft.trim().is_empty() {
            self.draft = unsent.join("\n\n");
        }
        todo.extend(self.desk.stop());
        self.perform(todo)
    }

    pub fn answer(&mut self, strip: Id, signed: bool, note: Option<String>) -> Vec<FrontendMessage> {
        let note = note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let todo = self.desk.answer(strip, signed, note);
        self.crossed = (signed && !todo.is_empty()).then_some(strip);
        self.perform(todo)
    }

    pub fn reminder(&mut self, strip: Id, done: bool) -> Vec<FrontendMessage> {
        let Some(id) = self.desk.board.reminder_of(strip).map(str::to_string) else { return Vec::new() };
        self.perform(vec![Do::Reminder { strip, id, done }])
    }

    pub fn control(&mut self, strip: Id, what: Control) -> Vec<FrontendMessage> {
        let Some(mission_id) = self.desk.board.mission_of(strip).map(str::to_string) else { return Vec::new() };
        let payload = match what {
            Control::Pause => QueryPayload::PauseTeamMission { mission_id },
            Control::GoOn => QueryPayload::ResumeTeamMission { mission_id },
            Control::Stop => QueryPayload::AbortTeamMission { mission_id },
        };
        vec![self.ask(Asked::Control(what), payload)]
    }

    /// Opens a strip, or closes the one that is open.
    pub fn press(&mut self, id: Id) {
        if self.desk.board.open_id() == Some(id) && self.desk.board.is_picked() {
            self.desk.board.back();
        } else {
            self.desk.board.pick(id);
        }
    }

    fn ask(&mut self, asked: Asked, payload: QueryPayload) -> FrontendMessage {
        self.number += 1;
        let id = format!("line-ask:{}", self.number);
        self.asked.insert(id.clone(), asked);
        query(id, payload)
    }

    fn perform(&mut self, todo: Vec<Do>) -> Vec<FrontendMessage> {
        let Some(session_id) = self.session.clone() else { return Vec::new() };
        todo.into_iter().filter_map(|what| {
            Some(match what {
                Do::Submit(text) => FrontendMessage::SubmitInput {
                    session_id: session_id.clone(),
                    text,
                    mission_id: None,
                    attachments: Vec::new(),
                    headless: false,
                },
                Do::Cancel => FrontendMessage::CancelTurn { session_id: session_id.clone() },
                Do::Resolve { request_id, signed, note } => {
                    FrontendMessage::ResolveApproval { request_id, approved: signed, note }
                }
                Do::Gate { mission_id, gate_id, signed } => {
                    FrontendMessage::ResolveGate { mission_id, gate_id, approved: signed }
                }
                Do::Give { strip, answer: Answer::Proposal { id: proposal_id }, signed, note } => {
                    self.number += 1;
                    let id = format!("line-ask:{}", self.number);
                    let answer = Answer::Proposal { id: proposal_id.clone() };
                    self.asked.insert(id.clone(), Asked::Give { strip, answer, signed });
                    let resolution = match signed {
                        true => PersonaProposalResolution::Approve,
                        false => PersonaProposalResolution::Reject { reason: note },
                    };
                    FrontendMessage::ResolvePersonaProposal { id, proposal_id, resolution }
                }
                Do::Give { strip, answer, signed, .. } => {
                    let payload = match answer.clone() {
                        Answer::Team { mission, step } => {
                            QueryPayload::ResolveTeamGate { mission_id: mission, step, approve: signed }
                        }
                        Answer::Parked { id } => QueryPayload::ResolveParkedStep { id, approve: signed },
                        Answer::Proposal { .. } => return None,
                    };
                    self.ask(Asked::Give { strip, answer, signed }, payload)
                }
                Do::Mission(goal) => {
                    let asked = Asked::Mission { goal: goal.clone() };
                    self.ask(asked, QueryPayload::TeamRunGoal { goal, config: None })
                }
                Do::Reminder { strip, id, done } => {
                    let payload = match done {
                        true => QueryPayload::CompleteReminder { id },
                        false => QueryPayload::SnoozeReminder { id, secs: SNOOZE_SECS },
                    };
                    self.ask(Asked::Reminder { strip, done }, payload)
                }
                // The Studio has pages for these.
                Do::Record(_) | Do::Tools | Do::Quit => return None,
            })
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_ipc::briefing::{Briefing, NeedsYouItem};
    use aivyx_ipc::parked::ParkedStep;
    use aivyx_line::State;
    use serde_json::json;

    fn line() -> LineUi {
        let mut l = LineUi::default();
        l.session_started("s-1".into());
        l
    }

    fn event(l: &mut LineUi, event: StreamEventPayload) -> Vec<FrontendMessage> {
        l.message(DaemonEnvelope::StreamEvent { session_id: "s-1".into(), event }, Instant::now())
    }

    fn type_and_send(l: &mut LineUi, text: &str) -> Vec<FrontendMessage> {
        l.draft = text.into();
        l.send()
    }

    fn ids(messages: &[FrontendMessage]) -> Vec<String> {
        let id = |m: &FrontendMessage| match m {
            FrontendMessage::Query { id, .. } => Some(id.clone()),
            _ => None,
        };
        messages.iter().filter_map(id).collect()
    }

    fn reply(l: &mut LineUi, id: &str, payload: QueryResponsePayload) -> Vec<FrontendMessage> {
        l.message(DaemonEnvelope::QueryResponse { id: id.into(), payload }, Instant::now())
    }

    fn parked() -> (Briefing, ParkedStep) {
        let step: ParkedStep = serde_json::from_value(json!({
            "id": "p-1", "origin": "loop", "tool": "fs.delete", "input": {"path": "old.md"},
            "summary": "fs.delete old.md", "area": "fs", "reason": "It can't be undone.",
            "trust_tier": "Trusted", "parked_at": 1, "state": "pending"
        }))
        .unwrap();
        let item = NeedsYouItem {
            key: "parked:p-1".into(),
            sentence: "The loop wants to delete old.md.".into(),
            detail: None,
            action: NeedsYouAction::ParkedStep { id: "p-1".into(), preview: None },
            link: "loop".into(),
        };
        (Briefing { needs_you: vec![item], ..Default::default() }, step)
    }

    /// The line after a look that found a parked step.
    fn with_a_parked_step() -> (LineUi, Id) {
        let mut l = line();
        let (briefing, step) = parked();
        let asked = ids(&l.look(Instant::now()));
        reply(&mut l, &asked[1], QueryResponsePayload::TeamMissionList { missions: vec![] });
        let failed = QueryResponsePayload::QueryError { code: "x".into(), message: "no loop".into() };
        reply(&mut l, &asked[2], failed);
        let more = reply(&mut l, &asked[0], QueryResponsePayload::Briefing { briefing });
        assert!(!l.loaded, "it waits for the whole step");
        reply(&mut l, &ids(&more)[0], QueryResponsePayload::ParkedSteps { steps: vec![step] });
        assert!(l.loaded);
        let id = l.desk.board.line.held()[0].id;
        (l, id)
    }

    #[test]
    fn a_message_goes_out_and_the_next_one_waits_its_turn() {
        let mut l = line();
        let sent = type_and_send(&mut l, " hello ");
        assert!(matches!(&sent[..], [FrontendMessage::SubmitInput { text, session_id, .. }]
            if text == "hello" && session_id == "s-1"));
        assert!(type_and_send(&mut l, "and then?").is_empty());
        let done = DaemonEnvelope::TurnComplete { session_id: "s-1".into(), outcome: "completed: hi".into() };
        let next = l.message(done, Instant::now());
        assert!(matches!(&next[..], [FrontendMessage::SubmitInput { text, .. }] if text == "and then?"));
    }

    #[test]
    fn a_call_is_answered_with_its_note() {
        let mut l = line();
        type_and_send(&mut l, "tidy up");
        event(&mut l, StreamEventPayload::ApprovalRequest {
            request_id: "r-1".into(),
            tool: "fs.delete".into(),
            summary: "delete".into(),
            input: json!({"path": "todo.md"}),
            reason: "It can't be undone.".into(),
            expires_in_secs: 600,
        });
        let strip = l.desk.board.waiting_call().unwrap();
        let sent = l.answer(strip, false, Some(" move it instead ".into()));
        assert_eq!(serde_json::to_value(&sent).unwrap()[0]["note"], "move it instead");
        assert!(l.answer(strip, true, None).is_empty(), "it was answered already");
    }

    #[test]
    fn stopping_says_no_to_what_the_reply_waits_for() {
        let mut l = line();
        type_and_send(&mut l, "tidy up");
        event(&mut l, StreamEventPayload::ApprovalRequest {
            request_id: "r-1".into(),
            tool: "fs.delete".into(),
            summary: "delete".into(),
            input: json!({"path": "todo.md"}),
            reason: String::new(),
            expires_in_secs: 600,
        });
        let sent = l.stop();
        assert!(matches!(&sent[..], [
            FrontendMessage::ResolveApproval { approved: false, .. },
            FrontendMessage::CancelTurn { .. }
        ]));
    }

    #[test]
    fn a_parked_step_is_signed_and_its_result_shown() {
        let (mut l, id) = with_a_parked_step();
        let sent = l.answer(id, true, None);
        let asked = ids(&sent);
        assert!(matches!(&sent[..], [FrontendMessage::Query {
            payload: QueryPayload::ResolveParkedStep { approve: true, .. }, ..
        }]));
        let (_, mut step) = parked();
        step.state = ParkedState::Approved;
        step.result = Some("deleted".into());
        reply(&mut l, &asked[0], QueryResponsePayload::ParkedStepResolved { step });
        let strip = l.desk.board.line.get(id).unwrap();
        assert_eq!((strip.state, strip.signed), (State::Done, true));
    }

    #[test]
    fn an_answer_that_got_lost_waits_again() {
        let (mut l, id) = with_a_parked_step();
        l.answer(id, true, None);
        l.lost();
        assert_eq!(l.desk.board.line.get(id).unwrap().state, State::Held);
        assert!(l.look(Instant::now()).is_empty(), "nobody to ask");
        l.session_started("s-2".into());
        assert_eq!(l.look(Instant::now()).len(), 3);
    }

    #[test]
    fn a_look_from_before_an_answer_is_not_believed() {
        let (mut l, id) = with_a_parked_step();
        let old = ids(&l.look(Instant::now()));
        l.answer(id, false, None);
        let (briefing, step) = parked();
        reply(&mut l, &old[1], QueryResponsePayload::TeamMissionList { missions: vec![] });
        let failed = QueryResponsePayload::QueryError { code: "x".into(), message: "no loop".into() };
        reply(&mut l, &old[2], failed);
        let more = reply(&mut l, &old[0], QueryResponsePayload::Briefing { briefing });
        let again = reply(&mut l, &ids(&more)[0], QueryResponsePayload::ParkedSteps { steps: vec![step] });
        assert_eq!(again.len(), 3, "it looks again at once");
        assert_eq!(l.desk.board.line.get(id).unwrap().state, State::SentBack);
    }

    #[test]
    fn unsent_messages_come_back_to_the_box() {
        let mut l = line();
        type_and_send(&mut l, "one");
        type_and_send(&mut l, "two");
        l.draft = "three".into();
        l.lost();
        assert_eq!(l.draft, "three\n\ntwo");
        assert!(l.send().is_empty(), "nothing is sent while offline");
        assert_eq!(l.draft, "three\n\ntwo");
    }

    #[test]
    fn a_question_about_another_model_is_asked_once() {
        let mut l = line();
        type_and_send(&mut l, "think hard");
        l.consent_asked = true;
        let outcome = "completed: This would use big. Send /allow-shared to allow it.".to_string();
        l.message(DaemonEnvelope::TurnComplete { session_id: "s-1".into(), outcome }, Instant::now());
        let reply = l.desk.board.line.below()[0].id();
        let shown = format!("{:?}", l.desk.board.parts_of(reply).unwrap());
        assert!(shown.contains("needs your answer") && !shown.contains("/allow-shared"), "{shown}");
    }

    #[test]
    fn a_mission_starts_from_the_box() {
        let mut l = line();
        l.draft = "Compare two taps".into();
        let sent = l.send_to_team();
        assert!(matches!(&sent[..], [FrontendMessage::Query { payload: QueryPayload::TeamRunGoal { goal, .. }, .. }]
            if goal == "Compare two taps"));
        let refused = QueryResponsePayload::QueryError { code: "x".into(), message: "no team".into() };
        reply(&mut l, &ids(&sent)[0], refused);
        assert!(l.desk.board.notice.as_deref().unwrap().contains("no team"));
        assert_eq!(l.draft, "Compare two taps", "it can be sent again");
    }

    #[test]
    fn a_message_sent_again_without_a_connection_goes_back_in_the_box() {
        let mut l = line();
        type_and_send(&mut l, "book it");
        l.message(DaemonEnvelope::TurnComplete { session_id: "s-1".into(), outcome: "completed: ok".into() }, Instant::now());
        l.lost();
        assert!(l.send_again().is_empty());
        assert_eq!(l.draft, "book it");
        assert!(l.desk.owed.is_empty(), "nothing waits for an answer that can't come");
    }
}

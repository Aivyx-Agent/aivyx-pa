//! What the terminal does, seen the way a person sees it: messages in,
//! keys in, screen out.

use super::*;
use aivyx_channel::team_mission::{TeamMissionPhase, TeamMissionRecord};
use aivyx_ipc::briefing::{Briefing, LogEntry, NeedsYouAction, NeedsYouItem, UpcomingItem};
use aivyx_ipc::parked::{ParkedState, ParkedStep};
use aivyx_ipc::protocol::StreamEventPayload;
use aivyx_line::{State, Strip};
use aivyx_team_types::{MissionPlan, Step};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::json;

/// The app and a clock the test moves.
struct T {
    app: App,
    now: Instant,
}

const LATER: Duration = Duration::from_secs(1);

impl T {
    fn new() -> Self {
        Self { app: App::new(None, Styles::new(Theme::Dark, Depth::True)), now: Instant::now() }
    }

    fn draw_at(&mut self, width: u16, height: u16) -> String {
        self.app.tick(self.now);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| self.app.render(frame)).unwrap();
        let cells = terminal.backend().buffer().content();
        let row = |r: &[ratatui::buffer::Cell]| r.iter().map(|c| c.symbol()).collect::<String>().trim_end().to_string();
        cells.chunks(width as usize).map(row).collect::<Vec<_>>().join("\n")
    }

    fn screen(&mut self) -> String {
        self.draw_at(120, 40)
    }

    /// Presses a key after a pause, on a screen that has been drawn.
    fn press(&mut self, code: KeyCode) -> Vec<Do> {
        self.press_with(code, KeyModifiers::NONE)
    }

    fn press_with(&mut self, code: KeyCode, modifiers: KeyModifiers) -> Vec<Do> {
        self.screen();
        self.now += LATER;
        self.app.event(Event::Key(KeyEvent::new(code, modifiers)), self.now)
    }

    fn key(&mut self, c: char) -> Vec<Do> {
        self.press(KeyCode::Char(c))
    }

    /// Types a line and sends it.
    fn send(&mut self, text: &str) -> Vec<Do> {
        self.app.event(Event::Paste(text.into()), self.now);
        self.press(KeyCode::Enter)
    }

    fn message(&mut self, message: DaemonEnvelope) -> Vec<Do> {
        self.app.message(message, self.now)
    }

    fn event(&mut self, event: StreamEventPayload) {
        self.message(DaemonEnvelope::StreamEvent { session_id: "s".into(), event });
    }

    fn say(&mut self, text: &str) {
        self.event(StreamEventPayload::Text { text: text.into() });
    }

    fn call(&mut self, tool: &str, input: Value) {
        self.event(StreamEventPayload::ToolCallStarted { tool_id: tool.into(), tool_name: tool.into(), input });
    }

    fn result(&mut self, tool: &str, outcome: &str) {
        self.event(StreamEventPayload::ToolCallFinished {
            tool_id: tool.into(),
            tool_name: tool.into(),
            outcome_summary: outcome.into(),
        });
    }

    fn ask(&mut self, tool: &str, input: Value) {
        self.event(StreamEventPayload::ApprovalRequest {
            request_id: "r-1".into(),
            tool: tool.into(),
            summary: tool.into(),
            input,
            reason: "It can't be undone.".into(),
            expires_in_secs: 600,
        });
    }

    fn ended(&mut self, outcome: &str) -> Vec<Do> {
        self.message(DaemonEnvelope::TurnComplete { session_id: "s".into(), outcome: outcome.into() })
    }

    fn news(&mut self, news: News) {
        assert!(self.app.desk.news(&news, self.app.desk.changes));
    }

    fn strips(&mut self) -> Vec<Strip> {
        self.app.tick(self.now);
        let line = &self.app.desk.board.line;
        line.ids().into_iter().filter_map(|id| line.get(id)).cloned().collect()
    }

    fn strip(&mut self, title: &str) -> Strip {
        let all = self.strips();
        all.iter().find(|s| s.title.contains(title)).unwrap_or_else(|| panic!("no strip {title}: {all:#?}")).clone()
    }

    fn open(&self) -> String {
        self.app.desk.board.line.open().map(|s| s.title.clone()).unwrap_or_default()
    }

    /// A reply that waits for a delete to be signed.
    fn waiting() -> Self {
        let mut t = T::new();
        t.send("tidy up");
        t.say("The list is done, so it can go.");
        t.call("fs.delete", json!({"path": "todo.md"}));
        t.result("fs.delete", "requires escalation");
        t.ask("fs.delete", json!({"path": "todo.md", "confirmed": true}));
        t
    }
}

fn words(strip: &Strip) -> String {
    let line = |l: &PageLine| match l {
        PageLine::Text(t) | PageLine::Heading(t) | PageLine::Code(t) => t.clone(),
        PageLine::Same(_, t) | PageLine::Added(_, t) | PageLine::Removed(_, t) => t.clone(),
    };
    strip.page.iter().map(line).collect::<Vec<_>>().join("\n")
}

fn briefing() -> Briefing {
    Briefing {
        last_active_unix: None,
        window_start_unix: 0,
        window_capped: false,
        spend_24h_usd: None,
        memory_topics: None,
        needs_you: vec![],
        log: vec![],
        log_more: 0,
        coming_up: vec![],
        spend_untracked: false,
    }
}

fn needs(key: &str, sentence: &str, action: NeedsYouAction) -> NeedsYouItem {
    NeedsYouItem { key: key.into(), sentence: sentence.into(), detail: None, action, link: "command".into() }
}

fn with(items: Vec<NeedsYouItem>) -> News {
    News { briefing: Some(Briefing { needs_you: items, ..briefing() }), missions: Some(vec![]), ..News::default() }
}

fn parked(id: &str) -> News {
    let action = NeedsYouAction::ParkedStep { id: id.into(), preview: None };
    let step = ParkedStep {
        id: id.into(),
        tool: "gmail.send".into(),
        input: json!({"to": "sam@x.org", "subject": "Lunch", "body": "At one?"}),
        reason: "Mail is supervised.".into(),
        summary: "gmail.send".into(),
        area: "mail".into(),
        origin: "loop".into(),
        trust_tier: aivyx_team_types::TrustTier::Trusted,
        parked_at: 0,
        state: ParkedState::Pending,
        resolved_at: None,
        result: None,
        preview: None,
        waiting: false,
    };
    News { parked: vec![step], ..with(vec![needs(&format!("parked:{id}"), "Send a mail to Sam", action)]) }
}

fn gate_mission(phase: TeamMissionPhase) -> TeamMissionRecord {
    let draft = Step::delegate("draft", "writer", "Write it");
    let mut check = Step::gate("check", "lead", "Is the letter fit to send?");
    check.deps = vec!["draft".into()];
    let plan = MissionPlan::new("Write to the landlord", vec![draft, check]);
    let mut m = TeamMissionRecord::new("m-1", "Write to the landlord", plan);
    m.outputs.insert("draft".into(), "Dear landlord".into());
    m.pending_gate = (phase == TeamMissionPhase::AwaitingApproval).then(|| "check".into());
    m.phase = phase;
    m
}

fn missions(m: TeamMissionRecord) -> News {
    News { missions: Some(vec![m]), ..with(vec![]) }
}

// ---- the conversation --------------------------------------------------

#[test]
fn a_reply_streams_onto_its_strip() {
    let mut t = T::new();
    assert!(t.screen().contains("Ask for something"));
    assert_eq!(t.send("what's on today?"), [Do::Submit("what's on today?".into())]);
    t.say("Two ");
    assert!(t.screen().contains("Two"), "shown before the reply ends");
    t.say("meetings.");
    t.call("calendar.list_events", json!({"day": "today"}));
    t.result("calendar.list_events", "completed");
    t.ended("completed: Two meetings.");
    let screen = t.screen();
    assert!(screen.contains("Two meetings.") && screen.contains("nothing needs you"), "{screen}");
    assert_eq!(t.strip("what's on").state, State::Done);
    assert_eq!(t.strip("today").amount, "1 step");
}

#[test]
fn what_the_daemon_adds_to_a_reply_is_shown() {
    let mut t = T::new();
    t.send("hi");
    t.say("Done.");
    t.ended("completed: Done.\n\n⚠ I never called calendar.list.");
    assert!(words(&t.strip("hi")).contains("never called calendar.list"));
    t.send("again");
    t.ended("failed: the model server went away");
    assert_eq!(t.strip("again").state, State::Failed);
    assert!(t.screen().contains("the model server went away"));
}

#[test]
fn messages_queue_and_escape_takes_one_back() {
    let mut t = T::new();
    t.send("one");
    assert_eq!(t.send("two"), []);
    assert_eq!(t.send("three"), []);
    assert_eq!(t.strip("three").status, "queued");
    assert_eq!(t.press(KeyCode::Esc), []);
    assert_eq!(t.app.input.lines(), ["three"]);
    assert_eq!(t.ended("completed: ok"), [Do::Submit("two".into())]);
    assert_eq!(t.strip("two").state, State::Running);
}

#[test]
fn escape_and_ctrl_c_stop_a_reply_and_ctrl_c_quits_when_idle() {
    let mut t = T::new();
    t.send("one");
    assert_eq!(t.press(KeyCode::Esc), [Do::Cancel]);
    t.ended("cancelled");
    assert_eq!(t.strip("one").status, "stopped");
    t.send("two");
    assert_eq!(t.press_with(KeyCode::Char('c'), KeyModifiers::CONTROL), [Do::Cancel]);
    t.ended("cancelled");
    assert_eq!(t.press_with(KeyCode::Char('c'), KeyModifiers::CONTROL), [Do::Quit]);
}

#[test]
fn two_calls_to_one_tool_end_in_order() {
    let mut t = T::new();
    t.send("look");
    t.call("fs.read", json!({"path": "a.md"}));
    t.call("fs.read", json!({"path": "b.md"}));
    t.result("fs.read", "failed — no such file");
    assert_eq!(t.strip("a.md").state, State::Failed);
    assert!(words(&t.strip("a.md")).contains("no such file"));
    assert_eq!(t.strip("b.md").state, State::Running);
}

// ---- a call that waits -------------------------------------------------

#[test]
fn a_call_that_needs_approval_waits_on_the_line_with_everything_it_does() {
    let mut t = T::waiting();
    let screen = t.screen();
    for text in ["todo.md", "It can't be undone.", "so it can go", "sign", "in 10:00"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    assert_eq!(t.strips().iter().filter(|s| s.title == "todo.md").count(), 1);
    assert_eq!(t.key('y'), [Do::Resolve { request_id: "r-1".into(), signed: true, note: None }]);
    // It starts again, on the same strip.
    t.call("fs.delete", json!({"path": "todo.md", "confirmed": true}));
    t.result("fs.delete", "completed");
    let strip = t.strip("todo.md");
    assert!(strip.state == State::Done && strip.signed && strip.status.starts_with("signed"), "{strip:?}");
    assert_eq!(t.strips().iter().filter(|s| s.title == "todo.md").count(), 1);
}

#[test]
fn enter_escape_and_n_all_say_no() {
    for code in [KeyCode::Enter, KeyCode::Esc, KeyCode::Char('n')] {
        let mut t = T::waiting();
        assert_eq!(t.press(code), [Do::Resolve { request_id: "r-1".into(), signed: false, note: None }]);
        assert_eq!(t.strip("todo.md").state, State::SentBack);
        assert_eq!(t.open(), "tidy up", "back to the reply");
    }
}

#[test]
fn a_note_goes_along_with_the_no() {
    let mut t = T::waiting();
    t.key('d');
    t.app.event(Event::Paste("keep\nit".into()), t.now);
    assert!(t.screen().contains("Why not?"));
    let note = Some("keep it".to_string());
    assert_eq!(t.press(KeyCode::Enter), [Do::Resolve { request_id: "r-1".into(), signed: false, note }]);
    let strip = t.strip("todo.md");
    assert!(strip.notes.iter().any(|n| n.by_operator && n.text == "keep it"), "{strip:?}");
}

#[test]
fn a_note_nobody_waits_for_any_more_is_not_lost() {
    let mut t = T::waiting();
    t.key('d');
    t.app.event(Event::Paste("keep it".into()), t.now);
    t.ended("completed");
    let screen = t.screen();
    assert_eq!(t.app.input.lines(), ["keep it"], "{screen}");
    assert!(screen.contains("Your note is in the message box"), "{screen}");
    assert!(!screen.contains("Why not?"), "{screen}");
}

#[test]
fn a_note_written_while_the_connection_is_gone_stays() {
    let mut t = T::waiting();
    t.key('d');
    t.app.event(Event::Paste("keep it".into()), t.now);
    t.app.desk.connected = false;
    assert_eq!(t.press(KeyCode::Enter), []);
    let note = t.app.approval.as_ref().and_then(|a| a.note.clone());
    assert_eq!(note.or(Some(t.app.input.lines().join(""))).as_deref(), Some("keep it"));
}

#[test]
fn typing_when_it_arrives_is_not_an_answer() {
    let mut t = T::waiting();
    t.screen();
    for c in "my y".chars() {
        t.now += Duration::from_millis(100);
        assert_eq!(t.app.event(Event::Key(KeyEvent::from(KeyCode::Char(c))), t.now), []);
    }
    assert_eq!(t.app.input.lines(), ["my y"]);
    assert_eq!(t.strip("todo.md").state, State::Held);
    t.app.event(Event::Paste("y".into()), t.now + LATER);
    assert_eq!(t.strip("todo.md").state, State::Held);
}

#[test]
fn nothing_is_signed_that_is_not_on_screen() {
    let mut t = T::waiting();
    t.draw_at(120, 3);
    t.now += LATER;
    assert_eq!(t.app.event(Event::Key(KeyEvent::from(KeyCode::Char('y'))), t.now), []);
    assert_eq!(t.key('y').len(), 1);
}

#[test]
fn no_answer_in_time_is_a_no() {
    let mut t = T::waiting();
    t.now += Duration::from_secs(601);
    let strip = t.strip("todo.md");
    assert!(strip.state == State::SentBack && strip.status == "no answer in time", "{strip:?}");
    assert_eq!(t.key('y'), [], "typed into the box now");
}

#[test]
fn stopping_a_reply_that_waits_says_no_first() {
    let mut t = T::waiting();
    let todo = t.press_with(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(todo, [Do::Resolve { request_id: "r-1".into(), signed: false, note: None }, Do::Cancel]);
}

#[test]
fn a_held_strip_warns_and_hides_nothing() {
    let mut t = T::new();
    t.send("mail sam");
    t.ask("gmail.send", json!({"to": "sam@x.org", "body": "see \u{202E}evil\u{200B} ~/.bashrc"}));
    let screen = t.screen();
    assert!(screen.contains("leaves this machine") && screen.contains("runs later"), "{screen}");
    assert!(!screen.contains('\u{202E}') && screen.contains("202E"), "{screen}");
}

#[test]
fn a_long_page_offers_its_end() {
    let mut t = T::new();
    t.send("go");
    let body: String = (0..80).map(|i| format!("line {i}\n")).collect();
    t.ask("shell.exec", json!({"command": format!("{body}rm -rf /")}));
    let screen = t.screen();
    assert!(screen.contains("show the end") && !screen.contains("rm -rf"), "{screen}");
    t.key('a');
    assert!(t.screen().contains("rm -rf /"));
}

// ---- what waits on its own ---------------------------------------------

#[test]
fn a_parked_step_needs_tab_before_it_takes_a_key() {
    let mut t = T::new();
    t.news(parked("p-1"));
    let screen = t.screen();
    for text in ["Lunch, to sam@x.org", "At one?", "Mail is supervised.", "leaves this machine", "pick up to answer"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    assert_eq!(t.key('y'), []);
    assert_eq!(t.app.input.lines(), ["y"], "typed, not signed");
    t.press(KeyCode::Tab);
    assert_eq!(t.press(KeyCode::Enter), [], "Enter is no answer here");
    let answer = Answer::Parked { id: "p-1".into() };
    let todo = t.key('y');
    let [Do::Give { strip, answer: given, signed: true, note: None }] = &todo[..] else { panic!("{todo:?}") };
    assert_eq!(*given, answer);
    // A look from before the answer doesn't bring it back.
    let changes = t.app.desk.changes;
    assert!(!t.app.desk.news(&parked("p-1"), changes - 1));
    t.news(parked("p-1"));
    assert_eq!(t.strip("Lunch").state, State::Running);
    t.app.came(Came::Gave { strip: *strip, answer, told: Told::Done(Some("Sent.".into())) });
    t.news(with(vec![]));
    let strip = t.strip("Lunch");
    assert!(strip.state == State::Done && strip.signed && words(&strip).contains("Sent."), "{strip:?}");
}

#[test]
fn escape_leaves_it_waiting() {
    let mut t = T::new();
    t.news(parked("p-1"));
    t.press(KeyCode::Tab);
    assert_eq!(t.press(KeyCode::Esc), []);
    assert_eq!(t.strip("Lunch").state, State::Held);
    assert_eq!(t.key('y'), []);
}

#[test]
fn an_answer_that_fails_waits_again() {
    let mut t = T::new();
    t.news(parked("p-1"));
    t.press(KeyCode::Tab);
    let todo = t.key('y');
    let [Do::Give { strip, answer, .. }] = &todo[..] else { panic!("{todo:?}") };
    t.app.came(Came::Gave { strip: *strip, answer: answer.clone(), told: Told::NotTaken("no network".into()) });
    let strip = t.strip("Lunch");
    assert!(strip.state == State::Held && !strip.signed, "{strip:?}");
    assert!(t.screen().contains("no network"));
    t.news(parked("p-1"));
    assert_eq!(t.strip("Lunch").state, State::Held);
}

#[test]
fn tab_goes_from_one_waiting_strip_to_the_next() {
    let mut t = T::new();
    let mut news = parked("p-1");
    let action = NeedsYouAction::MissionGate { mission_id: "m".into(), gate_id: "g".into() };
    news.briefing.as_mut().unwrap().needs_you.push(needs("gate:m:g", "The report wants to go out", action));
    t.news(news);
    t.press(KeyCode::Tab);
    let first = t.open();
    t.press(KeyCode::Tab);
    assert_ne!(t.open(), first);
    t.press(KeyCode::Tab);
    assert_eq!(t.open(), first);
}

#[test]
fn what_could_not_be_read_whole_can_not_be_signed() {
    let mut t = T::new();
    t.news(News { parked: vec![], ..parked("p-1") });
    assert!(t.screen().contains("can't be signed here yet"));
    t.press(KeyCode::Tab);
    assert_eq!(t.key('y'), []);
}

#[test]
fn a_waiting_strip_does_not_push_the_reply_away() {
    let mut t = T::new();
    t.send("hello");
    t.say("Hi.");
    t.news(parked("p-1"));
    t.screen();
    assert_eq!(t.open(), "hello");
}

#[test]
fn an_approved_gate_goes_on_as_a_reply_of_its_own() {
    let mut t = T::new();
    t.send("publish it");
    t.event(StreamEventPayload::ApprovalGate {
        mission_id: "m".into(),
        gate_id: "g".into(),
        reason: "Publish the report".into(),
        scope: None,
    });
    t.ended("escalated: needs approval");
    t.press(KeyCode::Tab);
    assert_eq!(t.key('y'), [Do::Gate { mission_id: "m".into(), gate_id: "g".into(), signed: true }]);
    // Sent meanwhile: it waits for the gate and the reply after it.
    assert_eq!(t.send("and then?"), []);
    let resolved = DaemonEnvelope::GateResolved { mission_id: "m".into(), gate_id: "g".into(), approved: true };
    assert_eq!(t.message(resolved), []);
    t.say("Published.");
    assert!(words(&t.strip("Go on: Publish")).contains("Published."));
    assert_eq!(t.ended("completed: Published."), [Do::Submit("and then?".into())]);
}

#[test]
fn a_mission_is_one_strip_that_asks_at_its_gate() {
    let mut t = T::new();
    t.news(missions(gate_mission(TeamMissionPhase::AwaitingApproval)));
    let strip = t.strip("Write to the landlord");
    let page = words(&strip);
    assert_eq!(strip.state, State::Held);
    assert!(page.contains("Is the letter fit to send?") && page.contains("Dear landlord"), "{page}");
    t.press(KeyCode::Tab);
    assert!(t.screen().contains("ends the mission"));
    let answer = Answer::Team { mission: "m-1".into(), step: "check".into() };
    let todo = t.key('y');
    assert!(matches!(&todo[..], [Do::Give { answer: a, signed: true, .. }] if *a == answer), "{todo:?}");
    t.news(missions(gate_mission(TeamMissionPhase::AwaitingApproval)));
    assert_eq!(t.strip("landlord").state, State::Running, "answered already");
    let mut done = gate_mission(TeamMissionPhase::Done);
    done.updated_at_unix_ms = 5000;
    t.news(missions(done));
    assert_eq!(t.strip("landlord").state, State::Done);
    assert_eq!(t.strips().len(), 1);
}

#[test]
fn a_mission_the_operator_stopped_did_not_fail() {
    for (why, state) in [("aborted by operator", (State::Done, "stopped")), ("no budget left", (State::Failed, ""))] {
        let mut t = T::new();
        let mut m = gate_mission(TeamMissionPhase::Executing);
        t.news(missions(m.clone()));
        (m.phase, m.halt_reason) = (TeamMissionPhase::Halted, Some(why.into()));
        t.news(missions(m.clone()));
        let strip = t.strip(&m.goal);
        assert_eq!((strip.state, strip.status.as_str()), state, "{why}");
    }
}

#[test]
fn a_mission_at_its_next_gate_has_to_be_picked_up_again() {
    let mut t = T::new();
    t.news(missions(gate_mission(TeamMissionPhase::AwaitingApproval)));
    t.press(KeyCode::Tab);
    let mut next = gate_mission(TeamMissionPhase::AwaitingApproval);
    let mut send = Step::gate("send", "lead", "Send it now?");
    send.deps = vec!["check".into()];
    next.plan = MissionPlan::new("Write to the landlord", next.plan.steps.into_iter().chain([send]).collect());
    next.pending_gate = Some("send".into());
    t.news(missions(next));
    assert_eq!(t.key('y'), []);
    assert_eq!(t.strip("landlord").state, State::Held);
}

#[test]
fn answering_something_else_goes_back_to_the_reply() {
    let mut t = T::new();
    t.send("hello");
    t.say("Hi.");
    t.news(parked("p-1"));
    t.press(KeyCode::Tab);
    assert_eq!(t.open(), "Lunch, to sam@x.org");
    t.key('n');
    t.screen();
    assert_eq!(t.open(), "hello");
}

// ---- what is next and what was done ------------------------------------

#[test]
fn the_briefing_fills_the_line_and_the_soonest_is_nearest_now() {
    let mut t = T::new();
    let now = Local::now().timestamp();
    let up = |at, s: &str| UpcomingItem { at_unix: at, sentence: s.into(), link: "schedules".into() };
    let mut news = with(vec![needs("reminder:r", "Reminder: call Sam", NeedsYouAction::Reminder { id: "r".into() })]);
    let b = news.briefing.as_mut().unwrap();
    b.coming_up = vec![up(Some(now + 90_000), "The weekly review"), up(Some(now + 9_000), "The backup")];
    b.log = vec![LogEntry { at_unix: now - 60, sentence: "The sync failed.".into(), warn: true, link: "schedules".into() }];
    t.news(news.clone());
    let titles: Vec<String> = t.strips().iter().map(|s| s.title.clone()).collect();
    assert_eq!(titles, ["The weekly review", "The backup", "call Sam", "The sync failed."]);
    assert_eq!(t.strip("sync").state, State::Failed);
    // Looking again adds nothing.
    t.news(news);
    assert_eq!(t.strips().len(), 4);
    // A queued message comes before all of it.
    t.send("one");
    t.send("two");
    assert_eq!(t.app.desk.board.line.planned().last().map(|s| s.title.as_str()), Some("two"));
    t.press(KeyCode::Esc);
    t.app.set_input("");
    t.ended("completed: ok");
    // The reminder nearest the line, ticked off.
    t.press_with(KeyCode::Up, KeyModifiers::CONTROL);
    assert_eq!(t.open(), "call Sam");
    let todo = t.send("/done");
    let [Do::Reminder { strip, id, done: true }] = &todo[..] else { panic!("{todo:?}") };
    assert_eq!(id, "r");
    t.app.came(Came::Reminder { strip: *strip, done: true, told: Ok(true) });
    assert_eq!(t.strip("call Sam").state, State::Done);
}

#[test]
fn what_could_not_be_read_stays_as_it_was() {
    let mut t = T::new();
    t.news(missions(gate_mission(TeamMissionPhase::Executing)));
    t.news(News::default());
    assert_eq!(t.strip("landlord").state, State::Running);
}

// ---- commands and the connection ---------------------------------------

#[test]
fn commands_are_done_here_or_sent_and_typos_are_neither() {
    let mut t = T::new();
    assert_eq!(t.send("/frob"), []);
    assert!(t.screen().contains("isn't a command"));
    t.app.set_input("");
    t.send("/help");
    let page = words(&t.strip("Commands and keys"));
    for c in crate::input::COMMANDS {
        assert!(page.contains(c.name), "{}: {page}", c.name);
    }
    assert_eq!(t.send("/mission tidy the notes"), [Do::Mission("tidy the notes".into())]);
    assert_eq!(t.strip("tidy the notes").state, State::Running);
    t.app.came(Came::Mission { goal: "tidy the notes".into(), told: Err("no team".into()) });
    assert!(t.screen().contains("no team"));
    assert_eq!(t.app.input.lines(), ["/mission tidy the notes"], "not lost");
    t.app.set_input("");
    assert_eq!(t.send("/tools"), [Do::Tools]);
    assert_eq!(t.send("/record"), [Do::Record(None)]);
    let entry = AuditEntrySummary {
        seq: 40,
        appended_at_unix_ms: 0,
        event_type: "ToolCall".into(),
        event: json!({"ToolCall": {"tool": "fs.read", "outcome": "Completed"}}),
        mac_hex: String::new(),
    };
    t.app.came(Came::Record(Ok((vec![entry], 41))));
    assert!(t.screen().contains("tool fs.read"));
    assert_eq!(t.send("/record older"), [Do::Record(Some(40))]);
    t.app.record_from = Some(0);
    assert_eq!(t.send("/record older"), [], "there is nothing older");
    assert!(t.screen().contains("goes back no further"));
    t.app.set_input("");
    assert_eq!(t.send("/models"), [Do::Submit("/models".into())]);
    t.ended("completed");
    assert_eq!(t.send("/image /gone.png what is it?"), []);
    assert!(t.screen().contains("cannot read '/gone.png'"));
    assert_eq!(t.app.input.lines(), ["/image /gone.png what is it?"], "not lost");
    t.app.set_input("");
    let dir = tempfile::tempdir().unwrap();
    let line = format!("/image {} what is it?", dir.path().join("a.png").display());
    std::fs::write(dir.path().join("a.png"), b"png").unwrap();
    assert_eq!(t.send(&line), [Do::Submit(line.clone())]);
    t.ended("completed");
    assert_eq!(t.send("/quit"), [Do::Quit]);
}

#[tokio::test]
async fn keys_pressed_together_arrive_together_and_later_ones_wake_it() {
    let (tx, rx) = mpsc::unbounded_channel();
    let mut keys = Box::pin(futures_util::stream::unfold(rx, |mut rx| async { rx.recv().await.map(|k| (k, rx)) }).fuse());
    tx.send(1).unwrap();
    tx.send(2).unwrap();
    assert_eq!(pressed(&mut keys).await, Some(vec![1, 2]));
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        tx.send(3).unwrap();
    });
    let next = tokio::time::timeout(Duration::from_secs(5), pressed(&mut keys)).await;
    assert_eq!(next.expect("woken by the next key"), Some(vec![3]));
    assert_eq!(pressed(&mut keys).await, None);
}

#[test]
fn the_record_says_what_a_person_can_read() {
    let event = json!({"ToolCall": {
        "kind": "ToolCall", "tool_id": "0191", "scope_used": "fs.delete:/x", "input_hash": [1, 2],
        "duration": {"secs": 1, "nanos": 500_000_000}, "outcome": {"Completed": {"verified": "Verified"}},
        "usage": {"input_tokens": 12, "cache_read": 0}, "extra": {"a": 1, "b": 2}
    }});
    let mut said: Vec<String> = record_line(&event).split(", ").map(String::from).collect();
    said.sort();
    assert_eq!(said, ["b 2", "duration 1.5 s", "extra a 1", "outcome Completed", "scope used fs.delete:/x", "usage input tokens 12"]);
}

#[test]
fn a_lost_connection_keeps_what_was_typed_and_says_so() {
    let mut t = T::waiting();
    t.app.lost();
    assert_eq!(t.strip("tidy up").status, "cut off");
    assert_eq!(t.strip("todo.md").status, "not done");
    assert_eq!(t.send("hello?"), []);
    assert_eq!(t.app.input.lines(), ["hello?"]);
    assert!(t.screen().contains("not connected"));
    t.app.desk.model = Some("old-pin".into());
    t.app.desk.back();
    assert_eq!(t.app.desk.model, None, "a new conversation");
    assert_eq!(t.press(KeyCode::Enter), [Do::Submit("hello?".into())]);
}

#[test]
fn it_draws_at_any_size() {
    let mut t = T::waiting();
    t.news(parked("p-1"));
    for width in [1, 20, 59, 60, 83, 100, 240] {
        for height in [1, 2, 5, 12, 40] {
            t.draw_at(width, height);
        }
    }
}

// ---- found in the core audit -------------------------------------------

/// Signs the parked step; the strip and the answer that went out.
fn signed(t: &mut T) -> (Id, Answer) {
    t.news(parked("p-1"));
    t.press(KeyCode::Tab);
    match &t.key('y')[..] {
        [Do::Give { strip, answer, .. }] => (*strip, answer.clone()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_signed_step_that_fails_does_not_wait_again() {
    // With and without a look while it ran: the daemon no longer lists it.
    for looked in [false, true] {
        let mut t = T::new();
        let (strip, answer) = signed(&mut t);
        if looked {
            t.news(with(vec![]));
        }
        let mut step = parked("p-1").parked.remove(0);
        (step.state, step.result) = (ParkedState::Failed, Some("mailbox full".into()));
        t.app.came(Came::Gave { strip, answer, told: Told::of(step, true) });
        t.news(with(vec![]));
        let strip = t.strip("Lunch");
        assert_eq!(strip.state, State::Failed, "looked: {looked}");
        assert!(words(&strip).contains("mailbox full"), "{strip:?}");
        t.press(KeyCode::Tab);
        assert_eq!(t.key('y'), [], "it can't be signed twice");
    }
}

#[test]
fn an_answer_not_taken_does_not_bring_back_what_no_longer_waits() {
    let mut t = T::new();
    let (strip, answer) = signed(&mut t);
    t.news(with(vec![]));
    t.app.came(Came::Gave { strip, answer, told: Told::NotTaken("it was answered elsewhere".into()) });
    assert_eq!(t.strip("Lunch").state, State::Failed);
}

#[test]
fn what_goes_wrong_while_it_is_open_is_shown() {
    let mut t = T::new();
    t.news(with(vec![]));
    let entry = |at, s: &str, warn, link: &str| LogEntry { at_unix: at, sentence: s.into(), warn, link: link.into() };
    let mut news = with(vec![]);
    news.briefing.as_mut().unwrap().log = vec![
        entry(1, "A notification to phone failed (timeout).", true, "notifications"),
        entry(2, "A parked step lapsed unreviewed: gmail.send.", true, "command"),
        entry(3, "I sent a notification to phone.", false, "notifications"),
        entry(4, "A parked step you approved failed: gmail.send.", true, "command"),
    ];
    t.news(news);
    let titles: Vec<String> = t.strips().into_iter().map(|s| s.title).collect();
    assert_eq!(titles, ["A parked step lapsed unreviewed: gmail.send.", "A notification to phone failed (timeout)."]);
}

#[test]
fn output_cut_in_the_middle_of_a_line_is_put_together() {
    let mut t = T::new();
    t.send("fetch it");
    t.call("web.fetch", json!({"url": "https://x.example"}));
    for chunk in ["one\ntw", "o\r", "\nthree\n", "four"] {
        t.event(StreamEventPayload::ToolOutput { tool_id: "w".into(), tool_name: "web.fetch".into(), chunk: chunk.into() });
    }
    t.result("web.fetch", "completed");
    let page = t.strip("x.example").page;
    let code: Vec<&str> = page.iter().filter_map(|l| match l { PageLine::Code(c) => Some(c.as_str()), _ => None }).collect();
    assert_eq!(code, ["one", "two", "three", "four"]);
}

#[test]
fn the_hint_says_what_escape_will_do() {
    let mut t = T::new();
    t.send("one");
    t.send("two");
    assert!(t.screen().contains("esc takes back"));
    t.app.set_input("half a thought");
    assert!(!t.screen().contains("esc takes back"), "with text in the box it stops the reply");
}

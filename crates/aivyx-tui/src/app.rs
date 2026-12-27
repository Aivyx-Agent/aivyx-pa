//! The run loop: what arrives and what is typed go into [`App`], which says
//! what to [`Do`]; the loop does it and draws. `App` talks to nothing, so
//! the tests drive it with messages and keys and read the screen.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aivyx_channel::daemon_client::{self as client, AUTO_SPAWN_TIMEOUT, DaemonSession, LiveSession};
use aivyx_channel::daemon_ipc::{
    AuditEntrySummary, DaemonEnvelope, FrontendType, ToolStat,
};
use aivyx_channel::daemon_server::DaemonError;
use aivyx_line::palette::{Depth, Theme};
use aivyx_line::tui::{InputBox, LineView, MIN_WIDTH, Styles};
use aivyx_line::{Id, PageLine};
use chrono::{Local, TimeZone};
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures_util::{Stream, StreamExt};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use serde_json::Value;
use tokio::sync::mpsc;
use tui_textarea::TextArea;

use aivyx_desk::approval::{Approval, takes_a_note};
use aivyx_desk::{Answer, Ask, Desk, Do, LOST, News, Told, Words};
use crate::input::{SlashInput, WELCOME, classify_slash, complete_slash, enter_is_part_of_paste, fitting, help, with_room};
use crate::news;
use crate::page::Page;
use crate::terminal::TerminalGuard;

/// The most rows the input box grows to; past that it scrolls.
const INPUT_ROWS: u16 = 6;
/// How often the daemon is asked what is new beside the conversation, and
/// how often a lost connection is tried again.
const LOOK: Duration = Duration::from_secs(3);
/// Audit entries on one `/record` page.
const RECORD: u32 = 100;
const SNOOZE_SECS: u64 = 3600;
const WORDS: Words = Words {
    earlier: " (/record shows them all)",
    reminder: "/done ticks it off, /snooze puts it off for an hour.",
    shared: " /allow-shared lets the next message go there.",
};

/// What came back from something done in the background.
enum Came {
    News { asked_at: u64, news: Box<News> },
    Gave { strip: Id, answer: Answer, told: Told },
    Mission { goal: String, told: Result<String, String> },
    Record(Result<(Vec<AuditEntrySummary>, u64), String>),
    Tools(Result<Vec<ToolStat>, String>),
    Reminder { strip: Id, done: bool, told: Result<bool, String> },
    Connected(Box<Result<DaemonSession, String>>),
}

pub(crate) struct App {
    desk: Desk,
    page: Page,
    input: TextArea<'static>,
    styles: Styles,
    /// The open strip, when it waits for an answer.
    approval: Option<Approval>,
    role: Option<String>,
    /// The oldest audit entry `/record` has shown.
    record_from: Option<u64>,
    last_key_at: Option<Instant>,
}

/// Connects (starting the daemon when none runs), shows the terminal UI and
/// puts the terminal back on every way out.
pub async fn run(socket: PathBuf, role: Option<String>, theme: Theme) -> Result<(), String> {
    let session = match connect(&socket, &role).await {
        Ok(session) => session,
        // Locked: starting another daemon won't help.
        Err(DaemonError::Locked(message)) => return Err(message),
        Err(_) => {
            client::spawn_daemon_and_wait(&socket, AUTO_SPAWN_TIMEOUT).await.map_err(|e| e.to_string())?;
            connect(&socket, &role).await.map_err(|e| e.to_string())?
        }
    };
    let mut app = App::new(role.clone(), Styles::new(theme, terminal_depth()));
    let mut guard = TerminalGuard::init().map_err(|e| format!("terminal: {e}"))?;
    let end = run_loop(&mut guard, &mut app, &socket, role, session).await;
    drop(guard);
    end
}

async fn connect(socket: &Path, role: &Option<String>) -> Result<DaemonSession, DaemonError> {
    DaemonSession::connect(socket, role.clone(), Some(FrontendType::Local)).await
}

async fn run_loop(
    guard: &mut TerminalGuard,
    app: &mut App,
    socket: &Path,
    role: Option<String>,
    session: DaemonSession,
) -> Result<(), String> {
    let (mut live, mut messages) = session.live();
    live.show_approvals().await.map_err(|e| e.to_string())?;
    let (tx, mut came) = mpsc::unbounded_channel::<Came>();
    let mut keys = EventStream::new();
    let mut look = tokio::time::interval(LOOK);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut looking = false;

    loop {
        app.tick(Instant::now());
        guard.terminal().draw(|frame| app.render(frame)).map_err(|e| format!("draw: {e}"))?;
        let redraw_after = app.redraw_after();
        let mut todo = Vec::new();
        tokio::select! {
            events = pressed(&mut keys) => match events {
                Some(events) => for event in events {
                    todo.extend(app.event(event.map_err(|e| format!("keys: {e}"))?, Instant::now()));
                },
                None => return Ok(()),
            },
            message = messages.recv(), if app.desk.connected => match message {
                Some(message) => {
                    todo = app.message(message, Instant::now());
                    // Everything already here goes into the same frame.
                    while let Ok(message) = messages.try_recv() {
                        todo.extend(app.message(message, Instant::now()));
                    }
                }
                None => app.lost(),
            },
            Some(back) = came.recv() => match back {
                Came::News { asked_at, news } => {
                    looking = false;
                    if !app.desk.news(&news, asked_at) {
                        look.reset_immediately();
                    }
                }
                Came::Connected(told) => {
                    looking = false;
                    match *told {
                        Ok(session) => {
                            (live, messages) = session.live();
                            if live.show_approvals().await.is_ok() {
                                app.desk.back();
                            }
                        }
                        Err(why) => app.desk.board.notice = Some(why),
                    }
                }
                other => {
                    app.came(other);
                    look.reset_immediately();
                }
            },
            _ = look.tick(), if !looking => {
                looking = true;
                let (tx, socket, role) = (tx.clone(), socket.to_path_buf(), role.clone());
                if app.desk.connected {
                    let asked_at = app.desk.changes;
                    tokio::spawn(async move {
                        let news = Box::new(news::fetch(socket).await);
                        let _ = tx.send(Came::News { asked_at, news });
                    });
                } else {
                    tokio::spawn(async move {
                        let told = connect(&socket, &role).await.map_err(|e| match e {
                            DaemonError::Locked(message) => message,
                            _ => LOST.to_string(),
                        });
                        let _ = tx.send(Came::Connected(Box::new(told)));
                    });
                }
            }
            // Times on the line move on even when nothing happens.
            _ = tokio::time::sleep(redraw_after) => {}
        }
        for what in todo {
            if what == Do::Quit {
                let _ = live.disconnect().await;
                return Ok(());
            }
            if perform(what, &live, socket, &tx).await.is_err() {
                app.lost();
            }
        }
    }
}

/// Every key already pressed, so they go into one frame: drawing after each
/// would let them pile up behind a slow frame and look pasted. Polls with the
/// task's own waker to the end, because the stream wakes only the last one
/// that found it empty.
async fn pressed<S: Stream + Unpin>(keys: &mut S) -> Option<Vec<S::Item>> {
    use std::task::Poll;
    let mut got = Vec::new();
    std::future::poll_fn(|cx| loop {
        match keys.poll_next_unpin(cx) {
            Poll::Ready(Some(event)) => got.push(event),
            Poll::Pending if got.is_empty() => return Poll::Pending,
            Poll::Ready(None) if got.is_empty() => return Poll::Ready(None),
            _ => return Poll::Ready(Some(std::mem::take(&mut got))),
        }
    })
    .await
}

/// Does one thing. What goes over the conversation's own connection is sent
/// here, in order; the rest runs in the background.
async fn perform(what: Do, live: &LiveSession, socket: &Path, tx: &mpsc::UnboundedSender<Came>) -> Result<(), DaemonError> {
    let (socket, tx) = (socket.to_path_buf(), tx.clone());
    match what {
        Do::Submit(text) => return live.submit(text).await,
        Do::Cancel => return live.cancel().await,
        Do::Resolve { request_id, signed, note } => return live.resolve_approval(request_id, signed, note).await,
        Do::Gate { mission_id, gate_id, signed } => return live.resolve_gate(mission_id, gate_id, signed).await,
        Do::Quit => {}
        Do::Give { strip, answer, signed, note } => {
            tokio::spawn(async move {
                let told = news::give(socket, answer.clone(), signed, note).await;
                let _ = tx.send(Came::Gave { strip, answer, told });
            });
        }
        Do::Mission(goal) => {
            tokio::spawn(async move {
                let told = client::team_run_goal(&socket, goal.clone(), None).await.map_err(|e| e.to_string());
                let _ = tx.send(Came::Mission { goal, told });
            });
        }
        Do::Record(before) => {
            tokio::spawn(async move {
                let told = record(&socket, before).await.map_err(|e| e.to_string());
                let _ = tx.send(Came::Record(told));
            });
        }
        Do::Tools => {
            tokio::spawn(async move {
                let told = client::get_tool_stats(&socket, None).await.map_err(|e| e.to_string());
                let _ = tx.send(Came::Tools(told));
            });
        }
        Do::Reminder { strip, id, done } => {
            tokio::spawn(async move {
                let snooze = (!done).then_some(SNOOZE_SECS);
                let told = client::update_reminder(&socket, id, snooze).await.map_err(|e| e.to_string());
                let _ = tx.send(Came::Reminder { strip, done, told });
            });
        }
    }
    Ok(())
}

/// The page of the audit trail that ends before entry `before`, or the
/// newest one.
async fn record(socket: &Path, before: Option<u64>) -> Result<(Vec<AuditEntrySummary>, u64), DaemonError> {
    let end = match before {
        Some(before) => before,
        None => client::list_audit_entries(socket, 0, 1).await?.1,
    };
    let from = end.saturating_sub(RECORD as u64);
    client::list_audit_entries(socket, from, (end - from).max(1) as u32).await
}

/// The colours this terminal can show.
fn terminal_depth() -> Depth {
    let var = |name| std::env::var(name).ok();
    Depth::detect(var("NO_COLOR").as_deref(), var("COLORTERM").as_deref(), var("TERM").as_deref())
}

impl App {
    fn new(role: Option<String>, styles: Styles) -> Self {
        Self {
            desk: Desk::new(WORDS),
            page: Page::default(),
            input: TextArea::default(),
            styles,
            approval: None,
            role,
            record_from: None,
            last_key_at: None,
        }
    }

    // ---- what arrives --------------------------------------------------

    fn message(&mut self, message: DaemonEnvelope, now: Instant) -> Vec<Do> {
        self.desk.message(message, now)
    }

    /// The connection closed.
    fn lost(&mut self) {
        if !self.desk.connected {
            return;
        }
        let unsent = self.desk.lost();
        if !unsent.is_empty() {
            self.put_back(unsent);
        }
        self.desk.board.notice = Some(LOST.into());
    }

    fn came(&mut self, back: Came) {
        match back {
            Came::Gave { strip, answer, told } => self.desk.gave(strip, answer, told),
            Came::Mission { goal, told } => {
                // Not lost, unless something else is being written.
                if told.is_err() && self.input.is_empty() {
                    self.set_input(&format!("/mission {goal}"));
                }
                self.desk.mission_told(told.map(|_| ()));
            }
            Came::Record(Ok((entries, total))) => self.show_record(&entries, total),
            Came::Tools(Ok(tools)) => {
                let page = tools.iter().filter(|t| t.registered || t.calls > 0).map(|t| {
                    let ran = if t.calls == 0 { String::new() } else { t.calls.to_string() };
                    let about = t.description.split(". ").next().unwrap_or_default().trim_end_matches('.');
                    PageLine::Text(format!("{ran:>6}  {:<24} {about}", t.name))
                });
                let mut page: Vec<PageLine> = page.collect();
                page.insert(0, PageLine::Heading("  runs  tool".into()));
                self.desk.board.show("tools", "The tools it can use".into(), page);
            }
            Came::Record(Err(why)) | Came::Tools(Err(why)) => {
                self.desk.board.warn(&format!("That couldn't be read: {why}"));
            }
            Came::Reminder { strip, done, told } => self.desk.reminder_told(strip, done, told),
            Came::News { .. } | Came::Connected(_) => {}
        }
    }

    fn show_record(&mut self, entries: &[AuditEntrySummary], total: u64) {
        let Some(first) = entries.first().map(|e| e.seq) else {
            self.desk.board.notice = Some("Nothing is on record.".into());
            return;
        };
        self.record_from = Some(first);
        let mut page: Vec<PageLine> = entries
            .iter()
            .rev()
            .map(|e| {
                let at = Local.timestamp_millis_opt(e.appended_at_unix_ms as i64).single();
                let at = at.map(|t| t.format("%d/%m %H:%M:%S").to_string()).unwrap_or_default();
                PageLine::Text(format!("{at}  {:<18} {}", e.event_type, record_line(&e.event)))
            })
            .collect();
        if first > 0 {
            page.push(PageLine::Text(String::new()));
            page.push(PageLine::Text("/record older shows what came before.".into()));
        }
        let last = first + entries.len() as u64;
        self.desk.board.show("record", format!("On record: {} to {last} of {total}", first + 1), page);
    }

    // ---- keys ----------------------------------------------------------

    fn event(&mut self, event: Event, now: Instant) -> Vec<Do> {
        match event {
            Event::Paste(text) => self.paste(&text),
            Event::Key(key) if key.kind == KeyEventKind::Press => return self.key(key, now),
            _ => {}
        }
        Vec::new()
    }

    fn key(&mut self, key: KeyEvent, now: Instant) -> Vec<Do> {
        let previous = self.last_key_at.replace(now);
        self.sync_approval(now);
        let typed = self.input.lines().join("\n");
        match (key.code, key.modifiers) {
            (KeyCode::Char('q'), KeyModifiers::CONTROL) => return vec![Do::Quit],
            (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                if self.desk.owed.is_empty() {
                    return vec![Do::Quit];
                }
                let mut todo = Vec::new();
                if self.waiting_call().is_some() {
                    todo = self.answer(false, None);
                }
                self.unqueue_all();
                todo.extend(self.desk.stop());
                return todo;
            }
            _ if self.approval.as_ref().is_some_and(|a| a.taken) => return self.approval_key(key, now),
            (KeyCode::Tab, KeyModifiers::NONE) => {
                match complete_slash(&typed) {
                    Some(completed) => self.set_input(&completed),
                    None => self.pick_up(now),
                }
            }
            (KeyCode::Enter, KeyModifiers::NONE) => {
                if enter_is_part_of_paste(previous, now) {
                    self.input.insert_newline();
                } else {
                    return self.enter(typed.trim());
                }
            }
            (KeyCode::Esc, KeyModifiers::NONE) => {
                if self.desk.board.is_picked() {
                    self.back();
                } else if !self.take_back_queued() {
                    if !self.desk.owed.is_empty() {
                        return self.desk.stop();
                    }
                    self.back();
                }
            }
            (KeyCode::PageUp, _) => self.page.scroll_page(&mut self.desk.board, false),
            (KeyCode::PageDown, _) => self.page.scroll_page(&mut self.desk.board, true),
            (KeyCode::Up | KeyCode::Down, KeyModifiers::CONTROL) => self.desk.board.go(key.code == KeyCode::Down),
            // In a message of several lines they move the cursor.
            (KeyCode::Up | KeyCode::Down, KeyModifiers::NONE) if self.input.lines().len() == 1 => {
                self.page.arrow(&mut self.desk.board, key.code == KeyCode::Down);
            }
            _ => {
                self.input.input(Event::Key(key));
            }
        }
        Vec::new()
    }

    fn enter(&mut self, text: &str) -> Vec<Do> {
        if text.is_empty() {
            self.desk.board.unfold();
            return Vec::new();
        }
        let (name, rest) = match classify_slash(text) {
            SlashInput::Complete(name) => {
                // The hint says what it does; a second Enter runs it.
                self.set_input(&with_room(name));
                return Vec::new();
            }
            SlashInput::Unknown(word) => {
                self.desk.board.notice = Some(format!("{word} isn't a command. /help lists them."));
                return Vec::new();
            }
            SlashInput::Command("/quit", _) => return vec![Do::Quit],
            SlashInput::Command(name, rest) => (name, rest),
            SlashInput::Message => ("", String::new()),
        };
        if !self.desk.connected && name != "/help" {
            self.desk.board.notice = Some(format!("{LOST} Your text stays here."));
            return Vec::new();
        }
        self.desk.board.notice = None;
        let todo = match name {
            "/help" => {
                let text = help();
                let page = text.lines().map(|l| match l {
                    "Commands" | "Keys" => PageLine::Heading(l.into()),
                    l => PageLine::Text(l.into()),
                });
                self.desk.board.show("help", "Commands and keys".into(), page.collect());
                Vec::new()
            }
            "/image" => {
                if let Some(Err(why)) = aivyx_channel::image_command::read(text) {
                    self.desk.board.notice = Some(why);
                    return Vec::new();
                }
                self.desk.say(text)
            }
            "/mission" if rest.is_empty() => {
                self.desk.board.notice = Some("Say what for: /mission <goal>".into());
                return Vec::new();
            }
            "/mission" => {
                self.desk.board.mission_starting(Some(&rest));
                vec![Do::Mission(rest)]
            }
            "/record" if rest == "older" && self.record_from == Some(0) => {
                self.desk.board.notice = Some("The record goes back no further.".into());
                return Vec::new();
            }
            "/record" => vec![Do::Record(self.record_from.filter(|_| rest == "older"))],
            "/tools" => vec![Do::Tools],
            "/done" | "/snooze" => match self.desk.board.open_reminder() {
                Some((strip, id)) => vec![Do::Reminder { strip, id, done: name == "/done" }],
                None => {
                    self.desk.board.notice = Some(format!("Open a reminder first (Ctrl+Up), then {name}."));
                    return Vec::new();
                }
            },
            // The rest is for the daemon, in turn.
            _ => self.desk.say(text),
        };
        self.input = TextArea::default();
        todo
    }

    /// Tab: the keys go to the strip that waits, or to the next one.
    fn pick_up(&mut self, now: Instant) {
        if self.approval.is_none() {
            if self.desk.board.line.held().is_empty() {
                self.desk.board.notice = Some("Nothing waits for you.".into());
                return;
            }
            self.desk.board.next_held();
            self.sync_approval(now);
        }
        match &mut self.approval {
            Some(a) => {
                a.taken = true;
                let strip = a.strip;
                self.desk.board.pick(strip);
            }
            None => self.desk.board.notice = Some("This one can't be signed here yet; its strip says why.".into()),
        }
    }

    /// The strip of the call the reply waits for, if one does.
    fn waiting_call(&self) -> Option<Id> {
        let a = self.approval.as_ref()?;
        matches!(a.ask, Ask::Call { .. }).then_some(a.strip)
    }

    /// A key while a held strip has the keyboard. Everything not named here
    /// is dropped, so nothing is signed or typed by accident.
    fn approval_key(&mut self, key: KeyEvent, now: Instant) -> Vec<Do> {
        let call = self.waiting_call().is_some();
        let Some(a) = self.approval.as_mut() else { return Vec::new() };
        let plain = matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT);
        if !a.keys_ready(now) {
            // Someone was writing a message: it isn't lost.
            match key.code {
                KeyCode::Char(c) if plain && call => self.input.insert_char(c),
                KeyCode::Backspace if call => {
                    self.input.delete_char();
                }
                _ => {}
            }
            return Vec::new();
        }
        if let Some(note) = &mut a.note {
            match key.code {
                KeyCode::Enter => {
                    let note = a.note.take().filter(|n| !n.trim().is_empty());
                    return self.answer(false, note);
                }
                KeyCode::Esc => a.note = None,
                KeyCode::Backspace => {
                    note.pop();
                }
                KeyCode::Char(c) if plain => note.push(c),
                _ => {}
            }
            return Vec::new();
        }
        let strip = a.strip;
        match (key.code, key.modifiers) {
            // Nobody signs what a tiny window can't show.
            (KeyCode::Char('y'), KeyModifiers::NONE) if a.on_screen => return self.answer(true, None),
            (KeyCode::Char('n'), KeyModifiers::NONE) => return self.answer(false, None),
            (KeyCode::Enter | KeyCode::Esc, KeyModifiers::NONE) if call => return self.answer(false, None),
            (KeyCode::Esc, KeyModifiers::NONE) => {
                self.approval = None;
                self.back();
            }
            (KeyCode::Tab, KeyModifiers::NONE) if !call => {
                self.desk.board.next_held();
                if self.desk.board.line.signable().map(|s| s.id) != Some(strip) {
                    self.approval = None;
                    self.sync_approval(now);
                    if let Some(a) = &mut self.approval {
                        a.taken = true;
                    }
                }
            }
            (KeyCode::Char('d'), KeyModifiers::NONE) if takes_a_note(&a.ask) => {
                a.note = Some(String::new());
            }
            (KeyCode::Char('a'), KeyModifiers::NONE) | (KeyCode::End, _) => self.page.scroll_by(&mut self.desk.board, isize::MAX / 2),
            (KeyCode::Down, KeyModifiers::NONE) => self.page.scroll_by(&mut self.desk.board, 1),
            (KeyCode::Up, KeyModifiers::NONE) => self.page.scroll_by(&mut self.desk.board, -1),
            (KeyCode::PageDown, _) => self.page.scroll_by(&mut self.desk.board, 10),
            (KeyCode::PageUp, _) => self.page.scroll_by(&mut self.desk.board, -10),
            (KeyCode::Home, _) => self.page.scroll_by(&mut self.desk.board, isize::MIN / 2),
            _ => {}
        }
        Vec::new()
    }

    /// The operator's answer to the strip that has the keyboard.
    fn answer(&mut self, signed: bool, note: Option<String>) -> Vec<Do> {
        let Some(strip) = self.approval.as_ref().map(|a| a.strip) else {
            return Vec::new();
        };
        if self.desk.connected {
            self.approval = None;
        } else if let Some(a) = &mut self.approval {
            a.note.clone_from(&note);
        }
        self.desk.answer(strip, signed, note)
    }

    fn back(&mut self) {
        self.desk.board.back();
        self.page.forget();
    }

    /// Keeps `approval` on the open strip. Another strip starts afresh: not
    /// picked up, not seen, and quiet for a moment.
    fn sync_approval(&mut self, now: Instant) {
        self.desk.board.refresh(now);
        self.page.keep_up(&self.desk.board);
        let open = self.desk.board.line.signable().map(|s| s.id);
        let ask = open.and_then(|id| self.desk.board.ask_of(id).map(|ask| (id, ask)));
        if let (Some((id, ask)), Some(a)) = (ask, &self.approval)
            && a.strip == id
            && a.ask == *ask
        {
            return;
        }
        let next = ask.map(|(id, ask)| Approval::new(id, ask, now));
        let gone = std::mem::replace(&mut self.approval, next);
        if let Some(note) = gone.and_then(|a| a.note).filter(|n| !n.trim().is_empty()) {
            self.put_back(vec![note]);
            self.desk.board.notice = Some("That no longer waits for an answer. Your note is in the message box.".into());
        }
    }

    fn paste(&mut self, text: &str) {
        if let Some(note) = self.approval.as_mut().and_then(|a| a.note.as_mut()) {
            note.push_str(&text.split_whitespace().collect::<Vec<_>>().join(" "));
            return;
        }
        self.input.insert_str(text.replace("\r\n", "\n").replace('\r', "\n"));
    }

    fn set_input(&mut self, text: &str) {
        self.input = TextArea::default();
        self.input.insert_str(text);
    }

    /// The last queued message back into the empty box, to edit or drop.
    fn take_back_queued(&mut self) -> bool {
        if !self.input.is_empty() {
            return false;
        }
        let Some(text) = self.desk.take_back() else { return false };
        self.set_input(&text);
        true
    }

    fn unqueue_all(&mut self) {
        let unsent = self.desk.take_back_all();
        if !unsent.is_empty() {
            self.put_back(unsent);
        }
    }

    /// Messages that were not sent, back into the box after what is there.
    fn put_back(&mut self, unsent: Vec<String>) {
        let mut parts = vec![self.input.lines().join("\n")];
        parts.retain(|p| !p.trim().is_empty());
        parts.extend(unsent);
        self.set_input(&parts.join("\n\n"));
        self.desk.board.notice = Some("Queued messages are back in the box; Enter sends them.".into());
    }

    // ---- drawing -------------------------------------------------------

    fn tick(&mut self, now: Instant) {
        self.desk.board.clock = Local::now().format("%H:%M").to_string();
        self.sync_approval(now);
    }

    /// How long until times on screen are out of date.
    fn redraw_after(&self) -> Duration {
        Duration::from_secs(if self.desk.board.is_running() { 1 } else { 15 })
    }

    /// What the now line says when nothing waits.
    fn status(&self) -> &'static str {
        match self.desk.status() {
            "working" => "working, Esc stops",
            other => other,
        }
    }

    fn hints(&self) -> &'static str {
        if self.approval.is_some() {
            ""
        } else if self.desk.board.line.listed().is_some() {
            "enter unfolds   esc back"
        } else if self.desk.board.is_picked() {
            "ctrl+down next strip   esc back"
        } else if !self.desk.queued.is_empty() && self.input.is_empty() {
            "esc takes back the last queued message"
        } else if !self.desk.board.line.held().is_empty() {
            "tab picks up what waits   /help"
        } else {
            "up and down open strips   /help"
        }
    }

    fn render(&mut self, frame: &mut ratatui::Frame) {
        let screen = frame.area();
        frame.render_widget(Block::new().style(self.styles.board), screen);
        // A margin, where it doesn't cost a field.
        let inset = if matches!(screen.width, 84..100 | 104..) { 2 } else { 0 };
        let above = u16::from(screen.height >= 30);
        let area = Rect {
            x: screen.x + inset,
            y: screen.y + above,
            width: screen.width - 2 * inset,
            height: screen.height - above,
        };

        let draft = self.input.lines().join("\n");
        let (row, col) = self.input.cursor();
        let before: usize = self.input.lines().iter().take(row).map(|l| l.chars().count() + 1).sum();
        let note = self.approval.as_ref().and_then(|a| a.note.clone());
        let input = match &note {
            Some(note) => {
                InputBox { styles: &self.styles, label: "Why not?", text: note, cursor: note.chars().count() }
            }
            None => InputBox { styles: &self.styles, label: "Write a strip", text: &draft, cursor: before + col },
        };
        let input_rows = input.height(area.width).clamp(1, INPUT_ROWS).min(area.height);
        let input_area = Rect { y: area.bottom() - input_rows, height: input_rows, ..area };
        let info_rows = u16::from(area.height > input_rows + 1);
        let info_area = Rect { y: input_area.y - info_rows, height: info_rows, ..area };
        let line_area = Rect { height: info_area.y - area.y, ..area };
        frame.render_widget(input, input_area);
        self.render_line(frame, line_area);
        if self.desk.board.line.ids().is_empty() && area.width >= MIN_WIDTH && line_area.height >= 4 {
            let under = Rect { x: area.x + 1, y: line_area.y + 2, width: area.width - 2, height: line_area.height - 2 };
            let lines: Vec<Line> = WELCOME.iter().map(|l| Line::styled(*l, self.styles.quiet)).collect();
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), under);
        }
        self.render_info(frame, info_area);

        let fits = fitting(&draft);
        if !fits.is_empty() && !self.approval.as_ref().is_some_and(|a| a.taken) {
            let rows = (fits.len() as u16).min(info_area.bottom().saturating_sub(area.y));
            let well = self.styles.well;
            let row = |c: &&crate::input::Command| {
                let name = Span::styled(format!(" {:<15}", c.name), well.patch(Style::new().add_modifier(Modifier::BOLD)));
                Line::from(vec![name, Span::styled(c.about, well)])
            };
            let lines: Vec<Line> = fits.iter().take(rows as usize).map(row).collect();
            let popup = Rect { y: info_area.bottom() - rows, height: rows, ..area };
            frame.render_widget(Clear, popup);
            frame.render_widget(Paragraph::new(lines).style(well), popup);
        }
    }

    /// The row above the input box: a remark, or else hints, and on the
    /// right what the session runs on.
    fn render_info(&self, frame: &mut ratatui::Frame, area: Rect) {
        let role = self.role.as_ref().map(|r| format!("role {r}"));
        let model = self.desk.model.as_ref().map(|m| format!("model {m}"));
        let facts = aivyx_line::visible(&role.into_iter().chain(model).collect::<Vec<_>>().join("   ")).into_owned();
        let facts = Span::styled(facts, self.styles.quiet);
        let room = (area.width as usize).saturating_sub(facts.width() + 2);
        let (left, style, facts) = match &self.desk.board.notice {
            Some(n) => {
                let fits = aivyx_line::visible(n).chars().count() <= room;
                (n.as_str(), self.styles.heading, fits.then_some(facts))
            }
            None if self.hints().len() > room => ("", self.styles.quiet, Some(facts)),
            None => (self.hints(), self.styles.quiet, Some(facts)),
        };
        frame.render_widget(Paragraph::new(aivyx_line::visible(left).into_owned()).style(style), area);
        if let Some(facts) = facts {
            let width = (facts.width() as u16).min(area.width);
            let right = Rect { x: area.right() - width, width, ..area };
            frame.render_widget(Paragraph::new(facts).alignment(Alignment::Right), right);
        }
    }

    /// The strips. Which keys a held strip offers depends on whether all of
    /// it fits, which only drawing it tells, so it is drawn again when that
    /// changes them.
    fn render_line(&mut self, frame: &mut ratatui::Frame, area: Rect) {
        for again in [false, true] {
            if again {
                // Styles add up: without this, bold and struck-out cells of
                // the first drawing show through.
                frame.render_widget(Clear, area);
                frame.render_widget(Block::new().style(self.styles.board), area);
            }
            if let Some(a) = &self.approval {
                let actions = a.actions();
                self.desk.board.line.update(a.strip, |s| s.actions = actions);
            }
            let view = LineView {
                line: &self.desk.board.line,
                styles: &self.styles,
                clock: &self.desk.board.clock,
                status: self.status(),
                hints: "",
            };
            // Set by drawing; stays at nothing shown when there's no room.
            (self.page.scroll.total, self.page.scroll.shown) = (0, 0);
            frame.render_stateful_widget(view, area, &mut self.page.scroll);
            let Some(a) = self.approval.as_mut() else { return };
            let scroll = self.page.scroll;
            let was = std::mem::replace(&mut a.clipped, scroll.shown < scroll.total);
            a.on_screen = scroll.shown > 0 && self.desk.board.line.signable().is_some_and(|s| s.id == a.strip);
            if was == a.clipped {
                return;
            }
            // More keys can take a row from the page: at its end, stay at
            // its end, or the last line would slip out of view again.
            if scroll.offset + scroll.shown >= scroll.total && scroll.offset > 0 {
                self.page.scroll.offset = usize::MAX;
            }
        }
    }
}

/// What an audit entry says, in one line. Ids, hashes and sizes of nothing
/// are left out; the whole entry is in `aivyx-pa audit export`.
fn record_line(event: &Value) -> String {
    let fields = match event.as_object() {
        // `{"ToolCall": {…}}`: the kind is shown already.
        Some(map) if map.len() == 1 => map.values().next().and_then(Value::as_object).unwrap_or(map),
        Some(map) => map,
        None => return String::new(),
    };
    let noise = |k: &str| matches!(k, "kind" | "type" | "id") || k.ends_with("_id") || k.ends_with("_unix_ms");
    let said = |(k, v): (&String, &Value)| Some(format!("{} {}", k.replace('_', " "), aivyx_desk::record::brief(v)?));
    let all = fields.iter().filter(|(k, _)| !noise(k)).filter_map(said).collect::<Vec<_>>().join(", ");
    let mut cut: String = all.chars().take(300).collect();
    if cut.len() < all.len() {
        cut.push('…');
    }
    cut
}

#[cfg(test)]
mod tests;

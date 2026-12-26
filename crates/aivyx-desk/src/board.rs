//! Turns what the daemon says into strips on the line.
//!
//! Every message is a strip whose page is the reply, and every tool call a
//! strip under it. What waits for the operator is held on the line, team
//! missions run below it, and the briefing fills in the rest: what is coming
//! up above, what was done below.

use std::collections::{HashMap, HashSet, VecDeque};

use aivyx_ipc::briefing::{Briefing, NeedsYouAction, NeedsYouItem};
use aivyx_ipc::team_mission::ABORTED_BY_OPERATOR;
use aivyx_ipc::{TeamMissionPhase, TeamMissionRecord, TeamStepState, goal_title};
use aivyx_line::{Id, Kind, Line, Note, PageLine, State, Strip};
use chrono::{DateTime, Local, TimeZone};
use serde_json::Value;
use web_time::{Duration, Instant};

use crate::news::{Answer, News};
use crate::strips::{
    arguments, call_page, first_line, kind_of, leaves_this_machine, prose, runs_later, title, written_out,
};

/// Lines of one reply kept on its page.
const REPLY_LINES: usize = 3000;
/// Lines of a tool's output kept, before the oldest start being dropped.
const OUTPUT_LINES: usize = 200;
/// Bytes after which a line of output goes on in the next one.
const OUTPUT_LINE: usize = 2000;
/// What was said before a call, at most this much of it, goes in the margin.
const REASON_CHARS: usize = 240;
/// What finished before this session folds together under this name.
const EARLIER: &str = "since you were last here";

/// What an answer to a held strip goes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// A call of this conversation. The reply waits for it, until `until`.
    Call { request_id: String, until: Instant },
    /// A mission waiting at a gate; answered on this connection.
    Gate { mission_id: String, gate_id: String },
    /// Anything that waits on its own.
    Other(Answer),
}

/// A piece of a reply, in the order it arrived.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Said(String),
    /// A plain remark from the program.
    Note(String),
    /// Something that went wrong or needs attention.
    Warning(String),
}

struct Turn {
    id: Id,
    parts: Vec<Part>,
    /// Everything the assistant said, as it arrived.
    said: String,
    running: bool,
    started: Instant,
    phase: String,
    dirty: bool,
    steps: usize,
}

struct Call {
    tool: String,
    input: Value,
    strip: Id,
    started: Instant,
    /// It asked for approval instead of running, and may run again.
    asking: bool,
    output: VecDeque<String>,
    dropped: usize,
}

/// What an interface says about its own commands. Empty where it has a button
/// instead.
#[derive(Debug, Clone, Copy, Default)]
pub struct Words {
    /// After "12 earlier entries".
    pub earlier: &'static str,
    /// Under a reminder.
    pub reminder: &'static str,
    /// After the question whether a message may leave this machine.
    pub shared: &'static str,
}

pub struct Board {
    pub line: Line,
    /// The time as shown on the now line.
    pub clock: String,
    /// One remark for the row above the input box.
    pub notice: Option<String>,
    turns: Vec<Turn>,
    calls: Vec<Call>,
    asks: HashMap<Id, Ask>,
    /// The strips that stand for something the daemon keeps, by its key.
    known: HashMap<String, Id>,
    /// Pages the operator asked for, by name.
    pages: HashMap<String, Id>,
    /// Answered here; an older look at the daemon may still show them.
    settled: HashSet<String>,
    reminders: HashMap<Id, String>,
    logged: Option<HashSet<(i64, String)>>,
    queued: Vec<Id>,
    next_id: Id,
    /// What was said since the last call.
    reason: String,
    reason_used: bool,
    /// Open while nothing else was picked: the reply, or a call that waits.
    lead: Option<Id>,
    picked: bool,
    words: Words,
}

pub fn duration(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min {} s", s / 60, s % 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// A moment as the first field shows it, and in full.
fn moment(unix: i64, now: DateTime<Local>) -> (String, String) {
    let Some(at) = Local.timestamp_opt(unix, 0).single() else {
        return Default::default();
    };
    let days = (at.date_naive() - now.date_naive()).num_days();
    match days {
        0 => (at.format("%H:%M").to_string(), at.format("%H:%M").to_string()),
        -6..=6 => (at.format("%a").to_string(), at.format("%a %H:%M").to_string()),
        _ => (at.format("%d/%m").to_string(), at.format("%-d %b %H:%M").to_string()),
    }
}

/// The last paragraph of what was said, short enough for the margin.
fn reason(text: &str) -> Option<String> {
    let last = text.trim().rsplit("\n\n").next()?.trim();
    if last.is_empty() || last.starts_with("```") {
        return None;
    }
    let flat = last.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = flat.chars().take(REASON_CHARS).collect();
    if cut.len() < flat.len() {
        cut.push('…');
    }
    Some(cut)
}

fn text(t: &str) -> Vec<PageLine> {
    t.trim_end().lines().map(|l| PageLine::Text(written_out(l))).collect()
}

fn gap(page: &mut Vec<PageLine>, more: Vec<PageLine>) {
    if !page.is_empty() && !more.is_empty() {
        page.push(PageLine::Text(String::new()));
    }
    page.extend(more);
}

fn page(parts: &[Part]) -> Vec<PageLine> {
    let mut out = Vec::new();
    for part in parts {
        gap(&mut out, match part {
            Part::Said(t) => prose(t),
            Part::Note(t) => text(t),
            Part::Warning(t) => t.trim_end().lines().map(|l| PageLine::Heading(l.to_string())).collect(),
        });
    }
    if out.len() > REPLY_LINES {
        out.drain(..out.len() - REPLY_LINES);
        out.insert(0, PageLine::Text("The start of this long reply is not shown.".into()));
    }
    out
}

/// Without a `confirmed` the model or the daemon put in.
fn unconfirmed(input: &Value) -> Value {
    let mut input = input.clone();
    if let Some(map) = input.as_object_mut() {
        map.remove("confirmed");
    }
    input
}

/// Why to look twice at a call, each as one line above the keys.
fn warnings(tool: &str, input: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(what) = runs_later(input) {
        out.push(format!("runs later: {what}"));
    }
    if leaves_this_machine(tool) {
        out.push("leaves this machine".into());
    }
    out
}

/// A call to be signed: the tool, every argument, and why it asks.
fn asked(tool: &str, input: &Value, why: &str) -> Vec<PageLine> {
    let mut out = vec![PageLine::Text(written_out(tool))];
    out.extend(call_page(tool, input));
    gap(&mut out, text(why));
    out
}

impl Board {
    pub fn new(words: Words) -> Self {
        Self {
            line: Line::new(),
            clock: String::new(),
            notice: None,
            turns: Vec::new(),
            calls: Vec::new(),
            asks: HashMap::new(),
            known: HashMap::new(),
            pages: HashMap::new(),
            settled: HashSet::new(),
            reminders: HashMap::new(),
            logged: None,
            queued: Vec::new(),
            next_id: 0,
            reason: String::new(),
            reason_used: false,
            lead: None,
            picked: false,
            words,
        }
    }

    fn id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id
    }

    pub fn is_running(&self) -> bool {
        self.turns.last().is_some_and(|t| t.running)
    }

    /// What an answer to this strip goes to, while it waits for one.
    pub fn ask_of(&self, id: Id) -> Option<&Ask> {
        self.asks.get(&id).filter(|_| self.line.get(id).is_some_and(|s| s.state == State::Held))
    }

    // ---- messages ------------------------------------------------------

    /// A message was sent: a new strip, running until `finish`.
    pub fn send(&mut self, message: &str) {
        self.finish(State::Done, "");
        self.notice = None;
        let id = self.id();
        let command = message.starts_with('/');
        let title = first_line(message);
        // The whole message, when the title can't hold it.
        let whole = message.trim().contains('\n').then(|| Part::Note(message.trim().to_string()));
        self.line.put(Strip {
            when: self.clock.clone(),
            phase: Some(title.clone()),
            ..Strip::new(id, State::Running, if command { Kind::Check } else { Kind::Ask }, title.clone())
        });
        self.turns.push(Turn {
            id,
            dirty: whole.is_some(),
            parts: whole.into_iter().collect(),
            said: String::new(),
            running: true,
            started: Instant::now(),
            phase: title,
            steps: 0,
        });
        self.reason.clear();
        (self.lead, self.picked) = (Some(id), false);
    }

    /// Adds to the latest reply. Without one it is shown above the input box.
    pub fn add(&mut self, part: Part) {
        let Some(turn) = self.turns.last_mut() else {
            if let Part::Note(t) | Part::Warning(t) = part {
                self.notice = Some(first_line(&t));
            }
            return;
        };
        turn.dirty = true;
        if let Part::Said(t) = &part {
            turn.said.push_str(t);
            let after_a_call = std::mem::take(&mut self.reason_used);
            if after_a_call {
                self.reason.clear();
            }
            self.reason.push_str(t);
            // A new paragraph after a call, not a longer old one.
            if let (Some(Part::Said(last)), false) = (turn.parts.last_mut(), after_a_call) {
                last.push_str(t);
                return;
            }
        }
        turn.parts.push(part);
    }

    pub fn warn(&mut self, message: &str) {
        self.notice = Some(first_line(message));
        if self.is_running() {
            self.add(Part::Warning(message.to_string()));
        }
    }

    /// Everything said in the latest reply.
    pub fn said(&self) -> &str {
        self.turns.last().map_or("", |t| t.said.as_str())
    }

    /// The reply ended. Does nothing when none was running.
    pub fn finish(&mut self, state: State, status: &str) {
        let Some(turn) = self.turns.last_mut().filter(|t| t.running) else {
            return;
        };
        (turn.running, turn.dirty) = (false, true);
        let took = turn.started.elapsed();
        let id = turn.id;
        let status = match status {
            "" if state == State::Done && took.as_secs() > 0 => duration(took),
            "" if state == State::Done => self.clock.clone(),
            status => status.to_string(),
        };
        for call in std::mem::take(&mut self.calls) {
            self.asks.remove(&call.strip);
            self.line.update(call.strip, |s| {
                s.state = State::Done;
                s.status = if call.asking { "not done" } else { "stopped" }.into();
                s.actions.clear();
                s.warnings.clear();
            });
        }
        // An approval that was not about a call on the line.
        let left: Vec<Id> = self.asks.iter().filter(|(_, a)| matches!(a, Ask::Call { .. })).map(|(id, _)| *id).collect();
        for id in left {
            self.end_ask(id, State::Done, "not done");
        }
        self.line.update(id, |s| (s.state, s.status) = (state, status));
        self.lead = Some(id);
    }

    /// Messages waiting for the reply in progress to end.
    pub fn queue(&mut self, queued: &VecDeque<String>) {
        for id in std::mem::take(&mut self.queued) {
            self.line.remove(id);
        }
        for message in queued {
            let id = self.id();
            self.line.put(Strip {
                status: "queued".into(),
                page: prose(message),
                ..Strip::new(id, State::Planned, Kind::Ask, first_line(message))
            });
            self.queued.push(id);
        }
        // They are next: anything else planned goes behind them.
        let rest: Vec<Strip> = self.line.planned().into_iter().rev().filter(|s| !self.queued.contains(&s.id)).cloned().collect();
        for strip in rest {
            self.line.remove(strip.id);
            self.line.put(strip);
        }
    }

    // ---- tool calls ----------------------------------------------------

    fn phase(&self) -> Option<String> {
        self.turns.last().map(|t| t.phase.clone())
    }

    fn margin(&mut self) -> Vec<Note> {
        self.reason_used = true;
        reason(&self.reason).map(|text| Note { line: 0, text, by_operator: false }).into_iter().collect()
    }

    pub fn call(&mut self, tool: &str, input: &Value) {
        let input = unconfirmed(input);
        // A call that was signed starts again: the same strip goes on.
        if let Some(call) = self.calls.iter_mut().find(|c| c.asking && c.tool == tool && c.input == input) {
            (call.asking, call.started) = (false, Instant::now());
            return;
        }
        let (strip, notes) = (self.id(), self.margin());
        let page = call_page(tool, &input);
        let written = page.iter().filter(|l| matches!(l, PageLine::Added(..))).count();
        self.line.put(Strip {
            when: self.clock.clone(),
            phase: self.phase(),
            amount: if written > 0 { format!("+{written}") } else { String::new() },
            page,
            notes,
            ..Strip::new(strip, State::Running, kind_of(tool).unwrap_or(Kind::Run), title(tool, &input))
        });
        if let Some(turn) = self.turns.last_mut() {
            (turn.steps, turn.dirty) = (turn.steps + 1, true);
        }
        self.calls.push(Call {
            tool: tool.to_string(),
            input,
            strip,
            started: Instant::now(),
            asking: false,
            output: VecDeque::new(),
            dropped: 0,
        });
    }

    /// The oldest call to `tool` that is running: the daemon names the tool,
    /// not the call.
    fn running(&self, tool: &str) -> Option<usize> {
        self.calls.iter().position(|c| c.tool == tool && !c.asking)
    }

    pub fn output(&mut self, tool: &str, chunk: &str) {
        let Some(i) = self.running(tool) else { return };
        let call = &mut self.calls[i];
        // A chunk ends anywhere, also in the middle of a line.
        for part in chunk.split_inclusive('\n') {
            match call.output.back_mut().filter(|l| !l.ends_with('\n') && l.len() < OUTPUT_LINE) {
                Some(line) => line.push_str(part),
                None => call.output.push_back(part.to_string()),
            }
        }
        while call.output.len() > OUTPUT_LINES {
            call.output.pop_front();
            call.dropped += 1;
        }
    }

    pub fn result(&mut self, tool: &str, outcome: &str) {
        let Some(i) = self.running(tool) else { return };
        if outcome == "requires escalation" {
            // Not an ending: it is about to ask.
            self.calls[i].asking = true;
            return;
        }
        let call = self.calls.remove(i);
        let clock = self.clock.clone();
        let took = call.started.elapsed();
        let mut more: Vec<PageLine> = Vec::new();
        if call.dropped > 0 {
            more.push(PageLine::Text(format!("{} earlier lines", call.dropped)));
        }
        more.extend(call.output.iter().map(|l| PageLine::Code(l.trim_end_matches(['\r', '\n']).to_string())));
        let ok = outcome.starts_with("completed");
        if !ok {
            gap(&mut more, text(outcome));
        }
        self.line.update(call.strip, |s| {
            s.state = if ok { State::Done } else { State::Failed };
            s.status = match ok {
                true if s.signed => format!("signed {clock}"),
                true if took.as_secs() > 1 => duration(took),
                true => clock,
                false if outcome.starts_with("failed") => String::new(),
                false => outcome.to_string(),
            };
            s.warnings.clear();
            gap(&mut s.page, more);
        });
    }

    // ---- what waits ----------------------------------------------------

    /// Holds the strip of the call an approval is about, or a new one when
    /// it isn't on the line (a step of a playbook, say).
    pub fn hold_call(&mut self, request_id: String, tool: &str, input: &Value, why: &str, until: Instant) -> Id {
        let input = unconfirmed(input);
        let of = |c: &&mut Call| c.tool == tool && c.input == input;
        let id = match self.calls.iter_mut().find(of) {
            Some(call) => {
                call.asking = true;
                call.strip
            }
            None => {
                let (id, notes) = (self.id(), self.margin());
                self.line.put(Strip {
                    when: self.clock.clone(),
                    phase: self.phase(),
                    notes,
                    ..Strip::new(id, State::Running, kind_of(tool).unwrap_or(Kind::Run), String::new())
                });
                id
            }
        };
        self.line.update(id, |s| {
            s.state = State::Held;
            s.title = written_out(&title(tool, &input));
            s.status.clear();
            s.page = asked(tool, &input, why);
            s.warnings = warnings(tool, &input);
            s.notes.iter_mut().for_each(|n| n.line = 1);
        });
        self.asks.insert(id, Ask::Call { request_id, until });
        // Whatever was being read, this comes first: the reply waits for it.
        (self.lead, self.picked) = (Some(id), false);
        id
    }

    /// A mission stopped at a gate.
    pub fn hold_gate(&mut self, mission_id: &str, gate_id: &str, page: Vec<PageLine>) {
        let key = format!("gate:{mission_id}:{gate_id}");
        if self.settled.contains(&key) || self.known.contains_key(&key) {
            return;
        }
        let ask = Ask::Gate { mission_id: mission_id.into(), gate_id: gate_id.into() };
        let title = page.iter().find_map(|l| match l {
            PageLine::Text(t) => Some(first_line(t)),
            _ => None,
        });
        let strip = Strip { page, ..Strip::new(0, State::Held, Kind::Plan, title.unwrap_or_default()) };
        self.keep(&key, strip, Some(ask));
    }

    fn end_ask(&mut self, id: Id, state: State, status: &str) {
        self.asks.remove(&id);
        self.line.update(id, |s| {
            (s.state, s.status) = (state, status.to_string());
            s.actions.clear();
            s.warnings.clear();
        });
    }

    /// The operator answered. Returns what the answer goes to.
    pub fn answered(&mut self, id: Id, signed: bool, note: Option<&str>) -> Option<Ask> {
        self.ask_of(id)?;
        let ask = self.asks.remove(&id)?;
        let clock = self.clock.clone();
        if let Some((key, _)) = self.known.iter().find(|(_, i)| **i == id) {
            let key = match &ask {
                // One mission can stop more than once.
                Ask::Other(Answer::Team { step, .. }) => format!("{key}:{step}"),
                _ => key.clone(),
            };
            self.settled.insert(key);
        }
        let goes_on = match &ask {
            Ask::Call { .. } => self.calls.iter().any(|c| c.strip == id),
            _ => true,
        };
        if !signed && matches!(ask, Ask::Call { .. }) {
            self.calls.retain(|c| c.strip != id);
        }
        self.line.update(id, |s| {
            s.actions.clear();
            s.warnings.clear();
            s.signed = signed;
            (s.state, s.status) = match signed {
                false => (State::SentBack, String::new()),
                true if goes_on => (State::Running, String::new()),
                true => (State::Done, format!("signed {clock}")),
            };
            if let Some(text) = note {
                s.notes.push(Note { line: 0, text: text.to_string(), by_operator: true });
            }
        });
        // Back to the reply when it goes on, else to what waits next.
        self.lead = self.turns.last().filter(|t| t.running).map(|t| t.id);
        self.picked = false;
        Some(ask)
    }

    /// The daemon took the answer to something that waited on its own.
    /// `ends`: that was all of it. A team mission goes on.
    pub fn accepted(&mut self, id: Id, said: Option<String>, ends: bool) {
        let clock = self.clock.clone();
        self.line.update(id, |s| {
            if ends && s.state == State::Running {
                (s.state, s.status) = (State::Done, format!("signed {clock}"));
            }
            gap(&mut s.page, said.as_deref().map(text).unwrap_or_default());
        });
    }

    /// What was signed failed. It can't be signed again.
    pub fn failed(&mut self, id: Id, why: &str) {
        self.notice = Some(format!("That didn't work: {}", first_line(why)));
        self.line.update(id, |s| {
            s.state = State::Failed;
            s.status.clear();
            gap(&mut s.page, text(why));
        });
    }

    /// The answer didn't get through: it waits again.
    pub fn refused(&mut self, id: Id, ask: Ask, why: &str) {
        // The daemon stopped listing it meanwhile: it no longer waits.
        if !self.known.values().any(|known| *known == id) {
            return self.failed(id, why);
        }
        self.notice = Some(format!("That didn't work: {}", first_line(why)));
        self.settled.retain(|k| match (&ask, self.known.iter().find(|(_, i)| **i == id)) {
            (_, Some((key, _))) => !k.starts_with(key.as_str()),
            _ => true,
        });
        self.line.update(id, |s| {
            (s.state, s.signed) = (State::Held, false);
            s.status.clear();
        });
        self.asks.insert(id, ask);
    }

    /// Calls nobody answered in time; the daemon has already said no.
    pub fn expire(&mut self, now: Instant) {
        let late: Vec<Id> = self
            .asks
            .iter()
            .filter(|(_, a)| matches!(a, Ask::Call { until, .. } if *until <= now))
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            self.calls.retain(|c| c.strip != id);
            self.end_ask(id, State::SentBack, "no answer in time");
            self.lead = self.turns.last().map(|t| t.id);
        }
    }

    // ---- the briefing --------------------------------------------------

    /// Puts a strip the daemon has a key for, or changes it in its place.
    fn keep(&mut self, key: &str, strip: Strip, ask: Option<Ask>) -> Id {
        let id = match self.known.get(key) {
            Some(id) => *id,
            None => {
                let id = self.id();
                self.known.insert(key.to_string(), id);
                id
            }
        };
        let signed = self.line.get(id).is_some_and(|s| s.signed);
        match ask {
            Some(ask) => {
                self.asks.insert(id, ask);
            }
            None => {
                self.asks.remove(&id);
            }
        }
        let when = match (strip.when.is_empty(), self.line.get(id)) {
            (true, Some(old)) => old.when.clone(),
            // Not when it was put on the line: when it is due isn't known.
            (true, None) if strip.state == State::Planned => String::new(),
            (true, None) => self.clock.clone(),
            (false, _) => strip.when.clone(),
        };
        self.line.put(Strip { id, when, signed: signed && strip.state != State::Held, ..strip });
        id
    }

    /// Brings the line in step with what the daemon says. What it no longer
    /// mentions goes, unless it ended here and stays as a record.
    pub fn news(&mut self, news: &News, now: DateTime<Local>) {
        let mut seen: HashSet<String> = HashSet::new();
        if let Some(b) = &news.briefing {
            self.log(b, now);
        }
        for mission in news.missions.iter().flatten() {
            self.mission(mission, news.briefing.as_ref(), &mut seen);
        }
        if let Some(b) = &news.briefing {
            for item in &b.needs_you {
                self.needs_you(item, b, news, &mut seen);
            }
            self.coming_up(b, news, now, &mut seen);
        }
        if let Some(left) = news.backlog {
            let strip = Strip {
                status: format!("{left} left"),
                ..Strip::new(0, State::Running, Kind::Plan, "Working through the backlog")
            };
            self.keep("backlog", strip, None);
            seen.insert("backlog".into());
        }
        let unread = |key: &str| match key.starts_with("team:") {
            true => news.missions.is_none(),
            false => news.briefing.is_none() && key != "backlog",
        };
        let gone: Vec<String> =
            self.known.keys().filter(|k| !seen.contains(*k) && !unread(k) && *k != "starting").cloned().collect();
        for key in gone {
            let Some(id) = self.known.remove(&key) else { continue };
            self.asks.remove(&id);
            self.reminders.remove(&id);
            // An answer on its way ends by itself (`accepted`).
            let answering = self.settled.contains(&key);
            match self.line.get(id).map(|s| s.state) {
                Some(State::Held | State::Planned) => self.line.remove(id),
                Some(State::Running) if !answering => self.line.remove(id),
                _ => {}
            }
            if !answering {
                continue;
            }
            self.settled.remove(&key);
        }
    }

    /// What was done since the last visit. Once it is there, only what
    /// happens elsewhere is added: this session's own work has its strips.
    fn log(&mut self, b: &Briefing, now: DateTime<Local>) {
        let first = self.logged.is_none();
        let mut logged = self.logged.take().unwrap_or_default();
        let words = self.words;
        let missed = |b: &Briefing| match b.log_more {
            0 => None,
            n => Some(format!("{n} earlier entries{}", words.earlier)),
        };
        if let Some(title) = missed(b).filter(|_| first) {
            let id = self.id();
            self.line.put(Strip { phase: Some(EARLIER.into()), ..Strip::new(id, State::Done, Kind::Check, title) });
        }
        for entry in &b.log {
            // A step signed here says on its own strip that it failed.
            let elsewhere = entry.link == "schedules"
                || (entry.warn && !entry.sentence.starts_with("A parked step you approved"));
            if !logged.insert((entry.at_unix, entry.sentence.clone())) || !(first || elsewhere) {
                continue;
            }
            let id = self.id();
            let (when, at) = moment(entry.at_unix, now);
            let kind = match entry.link.as_str() {
                "schedules" => Kind::Run,
                "notifications" => Kind::Mail,
                "memory" => Kind::Remember,
                "audit" => Kind::Edit,
                _ => Kind::Check,
            };
            self.line.put(Strip {
                when,
                status: if entry.warn { String::new() } else { at },
                phase: Some(EARLIER.into()),
                page: text(&entry.sentence),
                ..Strip::new(id, if entry.warn { State::Failed } else { State::Done }, kind, entry.sentence.clone())
            });
        }
        self.logged = Some(logged);
    }

    fn mission(&mut self, m: &TeamMissionRecord, b: Option<&Briefing>, seen: &mut HashSet<String>) {
        let view = m.to_view();
        let key = format!("team:{}", m.id);
        let ended = matches!(m.phase, TeamMissionPhase::Done | TeamMissionPhase::Rejected | TeamMissionPhase::Halted);
        let since = b.map_or(i64::MAX, |b| b.window_start_unix);
        if ended && (m.updated_at_unix_ms / 1000) as i64 <= since && !self.known.contains_key(&key) {
            return;
        }
        seen.insert(key.clone());
        let done = view.steps.iter().filter(|s| s.state == TeamStepState::Done).count();
        let total = view.steps.len();
        let gate = m.pending_gate.as_ref().filter(|step| {
            m.phase == TeamMissionPhase::AwaitingApproval && !self.settled.contains(&format!("{key}:{step}"))
        });
        // Stopped somewhere else, or not at all: a later stop at the same
        // step asks again.
        if m.phase != TeamMissionPhase::AwaitingApproval {
            self.settled.retain(|k| !k.starts_with(&format!("{key}:")));
        }
        let (state, status) = match m.phase {
            _ if gate.is_some() => (State::Held, String::new()),
            TeamMissionPhase::Planning => (State::Running, "being planned".into()),
            TeamMissionPhase::Executing | TeamMissionPhase::AwaitingApproval => {
                (State::Running, format!("step {} of {total}", (done + 1).min(total)))
            }
            TeamMissionPhase::Paused => (State::Planned, "paused".into()),
            TeamMissionPhase::Done => (State::Done, "done".into()),
            TeamMissionPhase::Rejected => (State::Failed, "turned down".into()),
            TeamMissionPhase::Halted if m.halt_reason.as_deref() == Some(ABORTED_BY_OPERATOR) => (State::Done, "stopped".into()),
            TeamMissionPhase::Halted => (State::Failed, String::new()),
        };
        let mut page = text(&m.goal);
        page.push(PageLine::Text(format!("led by {}", view.lead)));
        let steps = view.steps.iter().map(|s| {
            let word = match s.state {
                TeamStepState::Pending => "to do",
                TeamStepState::Running => "running",
                TeamStepState::Done => "done",
                TeamStepState::Awaiting => "needs you",
                TeamStepState::Rejected => "turned down",
            };
            let who = if s.kind == "gate" { "a check".into() } else { written_out(&s.member) };
            PageLine::Text(format!("{word:<12}{}, {who}", written_out(&s.step_id)))
        });
        gap(&mut page, steps.collect());
        gap(&mut page, m.halt_reason.as_deref().map(text).unwrap_or_default());
        if let Some(step) = gate {
            if m.verify_attempts > 0 {
                page.push(PageLine::Text(format!("This is attempt {}.", m.verify_attempts + 1)));
            }
            let what = m.plan.steps.iter().find(|s| &s.id == step);
            if let Some(aivyx_team_types::StepKind::Gate { criteria, .. }) = what.map(|s| &s.kind) {
                gap(&mut page, vec![PageLine::Heading("What you are signing".into())]);
                page.extend(text(criteria));
            }
        }
        // Every result so far: it is what a gate asks about.
        for step in m.plan.steps.iter().filter(|_| gate.is_some() || ended) {
            if let Some(result) = m.outputs.get(&step.id) {
                gap(&mut page, vec![PageLine::Heading(format!("Result of {}", step.id))]);
                page.extend(prose(result).into_iter().map(|l| match l {
                    PageLine::Text(t) => PageLine::Text(written_out(&t)),
                    PageLine::Code(t) => PageLine::Code(written_out(&t)),
                    other => other,
                }));
            }
        }
        let ask = gate.map(|step| Ask::Other(Answer::Team { mission: m.id.clone(), step: step.clone() }));
        let strip = Strip {
            status,
            amount: format!("{done} of {total}"),
            page,
            phase: Some(m.goal.clone()),
            ..Strip::new(0, state, Kind::Member("mission".into()), goal_title(&m.goal))
        };
        self.keep(&key, strip, ask);
    }

    fn needs_you(&mut self, item: &NeedsYouItem, b: &Briefing, news: &News, seen: &mut HashSet<String>) {
        let mut say = text(&item.sentence);
        say.extend(item.detail.as_deref().map(text).unwrap_or_default());
        let unread = PageLine::Text("The rest of it couldn't be read just now, so it can't be signed here yet.".into());
        let (strip, ask) = match &item.action {
            NeedsYouAction::MissionGate { mission_id, gate_id } => {
                let key = format!("gate:{mission_id}:{gate_id}");
                seen.insert(key);
                return self.hold_gate(mission_id, gate_id, say);
            }
            // The mission's own strip asks.
            NeedsYouAction::TeamGate { .. } if news.missions.is_some() => return,
            NeedsYouAction::TeamGate { mission_id, step } => {
                let strip = Strip::new(0, State::Held, Kind::Plan, item.sentence.clone());
                (strip, Some(Answer::Team { mission: mission_id.clone(), step: step.clone() }))
            }
            NeedsYouAction::ParkedStep { id, preview } => match news.parked.iter().find(|p| &p.id == id) {
                Some(p) => {
                    let mut page = asked(&p.tool, &p.input, &p.reason);
                    if let Some(now) = preview.as_deref().or(p.preview.as_deref()) {
                        gap(&mut page, now.lines().map(|l| PageLine::Code(written_out(l))).collect());
                    }
                    gap(&mut page, text(&format!("Asked by the {}.", p.origin)));
                    say = page;
                    let strip = Strip {
                        warnings: warnings(&p.tool, &p.input),
                        ..Strip::new(
                            0,
                            State::Held,
                            kind_of(&p.tool).unwrap_or(Kind::Run),
                            written_out(&title(&p.tool, &p.input)),
                        )
                    };
                    (strip, Some(Answer::Parked { id: id.clone() }))
                }
                None => {
                    say.push(unread);
                    (Strip::new(0, State::Held, Kind::Run, item.sentence.clone()), None)
                }
            },
            NeedsYouAction::Review => {
                let id = item.key.strip_prefix("proposal:").unwrap_or_default();
                let ask = match news.proposals.iter().find(|p| p.id == id) {
                    Some(p) => {
                        gap(&mut say, arguments(&p.proposed_op));
                        Some(Answer::Proposal { id: id.to_string() })
                    }
                    None => {
                        say.push(unread);
                        None
                    }
                };
                (Strip::new(0, State::Held, Kind::Remember, item.sentence.clone()), ask)
            }
            // Shown with what is coming up.
            NeedsYouAction::Reminder { .. } => return,
            // A failure that stops nothing: it is in the log already.
            NeedsYouAction::Look if !item.key.starts_with("source:") && b.log_more == 0 => return,
            NeedsYouAction::Look => (Strip::new(0, State::Failed, Kind::Check, item.sentence.clone()), None),
        };
        if self.settled.contains(&item.key) {
            seen.insert(item.key.clone());
            return;
        }
        seen.insert(item.key.clone());
        self.keep(&item.key, Strip { page: say, ..strip }, ask.map(Ask::Other));
    }

    fn coming_up(&mut self, b: &Briefing, news: &News, now: DateTime<Local>, seen: &mut HashSet<String>) {
        // (when, key, strip, the reminder it is)
        let mut next: Vec<(i64, String, Strip, Option<String>)> = Vec::new();
        for item in &b.needs_you {
            if let NeedsYouAction::Reminder { id } = &item.action {
                let words = item.sentence.strip_prefix("Reminder: ").unwrap_or(&item.sentence);
                let mut page = text(words);
                if !self.words.reminder.is_empty() {
                    page.push(PageLine::Text(self.words.reminder.into()));
                }
                let strip = Strip {
                    status: item.detail.clone().unwrap_or_default(),
                    page,
                    ..Strip::new(0, State::Planned, Kind::Remember, first_line(words))
                };
                // Already in order; all within two hours, so before the rest.
                next.push((0, item.key.clone(), strip, Some(id.clone())));
            }
        }
        for item in &b.coming_up {
            let Some(at) = item.at_unix else {
                // The missions' own strips say more.
                let shown = |m: &TeamMissionRecord| item.sentence.contains(&goal_title(&m.goal));
                let missions = news.missions.as_deref().unwrap_or_default();
                if missions.iter().any(shown) || (item.sentence.starts_with("and ") && !missions.is_empty()) {
                    continue;
                }
                let key = format!("doing:{}", item.sentence);
                self.keep(&key, Strip::new(0, State::Running, Kind::Plan, item.sentence.clone()), None);
                seen.insert(key);
                continue;
            };
            let (when, status) = moment(at, now);
            let strip = Strip {
                when,
                status,
                page: text(&item.sentence),
                ..Strip::new(0, State::Planned, Kind::Run, item.sentence.clone())
            };
            next.push((at, format!("next:{}", item.sentence), strip, None));
        }
        next.sort_by_key(|n| n.0);
        for (_, key, strip, reminder) in next {
            // Put again from the start, so the soonest is nearest the line.
            if let Some(id) = self.known.get(&key) {
                self.line.remove(*id);
            }
            let id = self.keep(&key, strip, None);
            if let Some(reminder) = reminder {
                self.reminders.insert(id, reminder);
            }
            seen.insert(key);
        }
    }

    /// The reminder a strip stands for.
    pub fn reminder_of(&self, id: Id) -> Option<&str> {
        self.reminders.get(&id).map(String::as_str)
    }

    /// The team mission a strip stands for.
    pub fn mission_of(&self, id: Id) -> Option<&str> {
        self.known.iter().find(|(_, i)| **i == id)?.0.strip_prefix("team:")
    }

    /// The reminder that is open, if one is.
    pub fn open_reminder(&self) -> Option<(Id, String)> {
        let id = self.line.open()?.id;
        self.reminders.get(&id).map(|r| (id, r.clone()))
    }

    /// The reminder was ticked off, or put off (it comes back by itself).
    pub fn reminder_changed(&mut self, id: Id, done: bool) {
        self.known.retain(|_, known| *known != id);
        self.reminders.remove(&id);
        let clock = self.clock.clone();
        if done {
            self.line.update(id, |s| (s.state, s.status, s.when) = (State::Done, "done".into(), clock));
        } else {
            self.line.remove(id);
        }
        self.picked = false;
        self.line.close();
    }

    /// A mission is being planned; its own strip replaces this one.
    pub fn mission_starting(&mut self, goal: Option<&str>) {
        match goal {
            Some(goal) => {
                let strip = Strip {
                    status: "being planned".into(),
                    page: prose(goal),
                    ..Strip::new(0, State::Running, Kind::Plan, first_line(goal))
                };
                self.keep("starting", strip, None);
            }
            None => {
                if let Some(id) = self.known.remove("starting") {
                    self.line.remove(id);
                }
            }
        }
    }

    /// A page to read, such as `/help`: opened, and replaced the next time.
    pub fn show(&mut self, name: &str, title: String, page: Vec<PageLine>) {
        if let Some(old) = self.pages.remove(name) {
            self.line.remove(old);
        }
        let id = self.id();
        self.pages.insert(name.to_string(), id);
        self.line.put(Strip {
            when: self.clock.clone(),
            page,
            ..Strip::new(id, State::Done, Kind::Read, title)
        });
        self.pick(id);
    }

    // ---- the open strip ------------------------------------------------

    pub fn pick(&mut self, id: Id) {
        self.picked = true;
        self.line.choose(id);
    }

    /// Opens the next strip that waits, oldest first.
    pub fn next_held(&mut self) {
        self.line.next_held();
        self.picked = true;
    }

    /// Everything that depends on time or on what arrived since the last
    /// frame. Call before drawing.
    pub fn refresh(&mut self, now: Instant) {
        self.expire(now);
        for turn in self.turns.iter_mut().filter(|t| t.dirty) {
            turn.dirty = false;
            let lines = page(&turn.parts);
            let steps = match turn.steps {
                0 => String::new(),
                1 => "1 step".into(),
                n => format!("{n} steps"),
            };
            self.line.update(turn.id, |s| (s.page, s.amount) = (lines, steps));
        }
        if let Some(turn) = self.turns.last().filter(|t| t.running) {
            let status = format!("working, {}", duration(turn.started.elapsed()));
            self.line.update(turn.id, |s| s.status = status);
        }
        for call in self.calls.iter().filter(|c| !c.asking) {
            let took = call.started.elapsed();
            if took.as_secs() > 1 && self.line.get(call.strip).is_some_and(|s| s.state == State::Running) {
                self.line.update(call.strip, |s| s.status = duration(took));
            }
        }
        for (id, ask) in &self.asks {
            if let Ask::Call { until, .. } = ask {
                let left = until.saturating_duration_since(now).as_secs();
                let clock = format!("answers itself \"no\" in {}:{:02}", left / 60, left % 60);
                self.line.update(*id, |s| {
                    s.warnings.retain(|w| !w.starts_with("answers itself"));
                    s.warnings.push(clock);
                });
            }
        }
        if !self.picked {
            let lead = self.lead.filter(|id| self.line.get(*id).is_some_and(|s| !s.page.is_empty()));
            match lead {
                Some(id) if self.line.open().map(|s| s.id) != Some(id) || !self.line.is_chosen() => self.line.choose(id),
                Some(_) => {}
                None => self.line.close(),
            }
        }
    }

    pub fn open_id(&self) -> Option<Id> {
        self.line.listed().map(|f| f.id).or_else(|| self.line.open().map(|s| s.id))
    }

    /// The strip of the latest reply.
    pub fn reply(&self) -> Option<Id> {
        self.turns.last().map(|t| t.id)
    }

    /// What a reply is made of, for an interface that can draw more than plain
    /// lines. `None` when the strip isn't a reply.
    pub fn parts_of(&self, id: Id) -> Option<&[Part]> {
        self.turns.iter().find(|t| t.id == id).map(|t| t.parts.as_slice())
    }

    /// The strip of the call the reply waits for.
    pub fn waiting_call(&self) -> Option<Id> {
        let calls = self.asks.iter().filter(|(_, a)| matches!(a, Ask::Call { .. }));
        calls.map(|(id, _)| *id).find(|id| self.ask_of(*id).is_some())
    }

    /// Something was picked to read.
    pub fn is_picked(&self) -> bool {
        self.picked
    }

    /// Opens the strip under (or above) the open one.
    pub fn go(&mut self, down: bool) {
        let ids = self.line.ids();
        let at = self.open_id().and_then(|id| ids.iter().position(|i| *i == id));
        let above = self.line.planned().len();
        let to = match (at, down) {
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => i.checked_sub(1),
            // Nothing open: start at the now line.
            (None, true) => Some(above + self.line.held().len()),
            (None, false) => above.checked_sub(1),
        };
        if let Some(id) = to.and_then(|i| ids.get(i)) {
            self.pick(*id);
        }
    }

    /// Esc: back from what was picked to the reply, then from the reply to
    /// what waits. `false` when there is nothing to go back from.
    pub fn back(&mut self) -> bool {
        if self.picked {
            self.picked = false;
            self.line.close();
            return true;
        }
        if self.lead.is_some() && !self.is_running() && !self.line.held().is_empty() {
            self.lead = None;
            return true;
        }
        false
    }

    /// Enter with nothing typed: puts a listed fold's strips on the line.
    pub fn unfold(&mut self) {
        self.line.unfold();
    }
}

//! Draws the Line: what is still to come, what waits for the operator, the
//! line that means now, and what runs and was done. `line_state` decides.

use aivyx_desk::approval::takes_a_note;
use aivyx_desk::{Answer, Ask, Part};
use aivyx_line::{Id, Note, PageLine, Row, State, Strip, visible};
use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;

use crate::slip::sentence;
use crate::line_state::{Control, LineUi};
use crate::{ConsentCard, Dashboard, RoutingUi, Sender, View};

/// Planned strips shown before "more later".
const NEXT_FEW: usize = 4;
/// How long a strip must be in view before its buttons count, so a click
/// meant for what was there a moment ago signs nothing.
const QUIET_MS: u32 = 600;
/// Code longer than this scrolls in its own box, unless it is to be signed.
const LONG_CODE: usize = 40;

const SUGGESTIONS: [&str; 3] = [
    "What can you help me with?",
    "Remember that I prefer short answers.",
    "Make a file with my to-dos for this week.",
];

fn send(ws: Sender, messages: Vec<aivyx_ipc::protocol::FrontendMessage>) {
    for message in messages {
        ws.send(message);
    }
}

/// Which answer a held strip offers besides signing.
#[derive(Clone, Copy, PartialEq)]
struct Offer {
    no: &'static str,
    note: bool,
}

fn offer(ask: &Ask) -> Offer {
    let no = match ask {
        Ask::Gate { .. } | Ask::Other(Answer::Team { .. }) => "Turn down, which ends the mission",
        _ => "Send back",
    };
    Offer { no, note: takes_a_note(ask) }
}

/// What is asked, so its buttons start afresh when that changes.
fn ask_key(ask: &Ask) -> String {
    match ask {
        Ask::Call { request_id, .. } => format!("call {request_id}"),
        Ask::Gate { mission_id, gate_id } => format!("gate {mission_id} {gate_id}"),
        Ask::Other(answer) => format!("{answer:?}"),
    }
}

/// What can be done with an open strip that asks nothing.
#[derive(Clone, Copy, PartialEq)]
enum Extra {
    None,
    Reminder,
    Mission { paused: bool },
    Routine,
}

/// One strip and all that drawing it takes.
#[derive(Clone, PartialEq, Props)]
struct Sheet {
    strip: Strip,
    open: bool,
    /// The reply itself, when the strip is one: markdown, and remarks.
    #[props(default)]
    parts: Vec<Part>,
    #[props(default)]
    offer: Option<Offer>,
    #[props(default)]
    ask: String,
    #[props(default = Extra::None)]
    extra: Extra,
    #[props(default)]
    crossed: bool,
}

#[component]
pub fn LinePanel() -> Element {
    let mut line = use_context::<Signal<LineUi>>();
    let view = use_context::<Signal<View>>();
    let ui = line.read();
    let board = &ui.desk.board;
    let open = board.open_id();
    let sheet = |s: &Strip| {
        let is_open = open == Some(s.id);
        let ask = board.ask_of(s.id);
        Sheet {
            open: is_open,
            parts: board.parts_of(s.id).filter(|_| is_open).map(<[Part]>::to_vec).unwrap_or_default(),
            offer: ask.map(offer),
            ask: ask.map(ask_key).unwrap_or_default(),
            extra: match s.state {
                State::Planned if board.reminder_of(s.id).is_some() => Extra::Reminder,
                State::Planned | State::Running if board.mission_of(s.id).is_some() => {
                    Extra::Mission { paused: s.state == State::Planned }
                }
                State::Planned if s.status != "queued" => Extra::Routine,
                _ => Extra::None,
            },
            crossed: ui.crossed == Some(s.id),
            strip: s.clone(),
        }
    };
    let planned: Vec<Sheet> = board.line.planned().into_iter().map(&sheet).collect();
    let later = if ui.all_planned { 0 } else { planned.len().saturating_sub(NEXT_FEW) };
    let held: Vec<Sheet> = board.line.held().into_iter().map(&sheet).collect();
    let waiting = held.len();
    let news = held.last().map(|s| s.strip.title.clone());
    let status = match waiting {
        0 => sentence(ui.desk.status()),
        n => format!("{n} waiting for you"),
    };
    let clock = board.clock.clone();
    let below = board.line.below();
    let not_set_up = use_context::<Signal<Dashboard>>()().not_set_up;
    let empty = ui.loaded && below.is_empty() && waiting == 0;

    // Opening from another page, or following a link, shows now.
    use_effect(move || {
        let _ = view();
        spawn(async move {
            TimeoutFuture::new(60).await;
            show_now();
        });
    });

    rsx! {
        div { class: "line-page",
            div { class: "line-scroll",
                if !planned.is_empty() {
                    h2 { class: "line-heading", "Still to come" }
                    ol { class: "strips", "aria-label": "Still to come",
                        if later > 0 {
                            li { class: "strip-row",
                                button { class: "strip folded", onclick: move |_| line.write().all_planned = true,
                                    span { class: "f when" }
                                    span { class: "f kind" }
                                    span { class: "f title", "{later} more later" }
                                    span { class: "f status", "show them" }
                                }
                            }
                        }
                        for (id, s) in planned.into_iter().skip(later).map(|s| (s.strip.id, s)) {
                            StripRow { key: "{id}", ..s }
                        }
                    }
                }
                ol { class: "strips held", "aria-label": "Waiting for you",
                    for (id, s) in held.into_iter().map(|s| (s.strip.id, s)) {
                        StripRow { key: "{id}", ..s }
                    }
                }
                div { id: "now" }
                div { class: "now", role: "separator", "aria-label": "Now",
                    "{clock}, now"
                    span { class: "now-status", "{status}" }
                }
                p { class: "visually-hidden", role: "status", "aria-live": "polite",
                    if let Some(title) = news {
                        "Waiting for you: {visible(&title)}"
                    }
                }
                ol { class: "strips", "aria-label": "Running and done",
                    for row in below {
                        match row {
                            Row::Strip(s) => {
                                let (id, s) = (s.id, sheet(s));
                                rsx! { StripRow { key: "{id}", ..s } }
                            }
                            Row::Fold(fold) => rsx! {
                                FoldRow {
                                    key: "fold {fold.id}",
                                    id: fold.id,
                                    title: fold.title(),
                                    count: fold.strips.len(),
                                    open: open == Some(fold.id),
                                    strips: if open == Some(fold.id) {
                                        fold.strips.iter().map(|s| (s.id, s.when.clone(), s.title.clone(), s.status_text())).collect()
                                    } else {
                                        Vec::new()
                                    },
                                }
                            },
                        }
                    }
                }
                if empty {
                    div { class: "line-empty",
                        p { "Nothing has happened yet. Ask for something below, or try one of these:" }
                        for suggestion in SUGGESTIONS {
                            button { class: "btn", onclick: move |_| line.write().draft = suggestion.to_string(),
                                "{suggestion}"
                            }
                        }
                        if not_set_up {
                            p {
                                "To give your assistant a name and a manner first, "
                                a { href: "#create", "create your agent" }
                                ". The "
                                a { href: "#guide", "guide" }
                                " shows you round."
                            }
                        }
                    }
                }
            }
            Composer {}
        }
    }
}

/// Brings what matters into view: the strip that waits, from its top, or
/// else the now line. What is in view already stays where it is. A reply
/// isn't followed as it grows, so its start stays put for reading.
fn show_now() {
    let find = |q: &str| web_sys::window()?.document()?.query_selector(q).ok().flatten();
    let Some(scroll) = find(".line-scroll").map(|e| e.get_bounding_client_rect()) else { return };
    let (target, below) = match find(".strips.held .strip-row.open") {
        Some(open) => (open, 32.0),
        None => match find("#now") {
            Some(now) => (now, 160.0),
            None => return,
        },
    };
    let at = target.get_bounding_client_rect();
    if at.top() < scroll.top() || at.bottom() + below > scroll.bottom() {
        target.scroll_into_view_with_bool(true);
    }
}

#[component]
fn StripRow(props: Sheet) -> Element {
    let mut line = use_context::<Signal<LineUi>>();
    let Sheet { strip, open, parts, offer, ask, extra, crossed } = props;
    let id = strip.id;
    let state = match strip.state {
        State::Planned => "planned",
        State::Held => "held",
        State::Running => "running",
        State::Done => "done",
        State::Failed => "failed",
        State::SentBack => "sentback",
    };
    // A strip that starts waiting comes into view from its top.
    let held = strip.state == State::Held;
    use_effect(use_reactive!(|(open, held)| {
        if open && held {
            spawn(async move {
                TimeoutFuture::new(30).await;
                show_now();
            });
        }
    }));
    let class = format!(
        "strip-row {state}{}{}",
        if open { " open" } else { "" },
        if crossed { " crossed" } else { "" }
    );
    rsx! {
        li { class: "{class}",
            button {
                class: "strip",
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| line.write().press(id),
                span { class: "f when", {visible(&strip.when).into_owned()} }
                span { class: "f kind", {sentence(&visible(strip.kind.word()))} }
                span { class: "f title", span { {visible(&strip.title).into_owned()} } }
                if !strip.amount.is_empty() {
                    span { class: "f amount", {visible(&strip.amount).into_owned()} }
                }
                span { class: "f status", {sentence(&visible(&strip.status_text()))} }
            }
            if open {
                // A routine has no page, only a way to change it.
                if extra != Extra::Routine {
                    Page { page: untitled(&strip), notes: strip.notes.clone(), parts, held, running: strip.state == State::Running }
                }
                if held {
                    Foot { key: "{ask}", id, warnings: strip.warnings.clone(), offer }
                } else if extra != Extra::None {
                    Extras { id, extra }
                }
            }
        }
    }
}

/// A strip's page. It may open with the title, for a terminal that has to
/// cut that short; here a title is always whole.
fn untitled(strip: &Strip) -> Vec<PageLine> {
    let titled = matches!(strip.page.first(), Some(PageLine::Text(t)) if *t == strip.title);
    strip.page.iter().skip(usize::from(titled)).cloned().collect()
}

/// Lines of one sort, drawn together.
#[derive(Clone, PartialEq, Debug)]
enum Block {
    Heading(String),
    Text(String),
    /// Two columns, which were lined up with spaces.
    Pair(String, String),
    Code(Vec<String>),
    /// `+`, `-` or a space, the line's number, and the line.
    Diff(Vec<(char, Option<u32>, String)>),
    Gap,
}

/// `word        rest` as its two columns.
fn columns(text: &str) -> Option<(&str, &str)> {
    let (left, rest) = text.split_once("  ")?;
    let right = rest.trim_start();
    (!left.trim().is_empty() && !right.is_empty()).then_some((left, right))
}

fn blocks(page: &[PageLine]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for l in page {
        let shown = |t: &str| visible(t).into_owned();
        let diff = |sign, n: &Option<u32>, t: &str| (sign, *n, shown(t));
        let row = match l {
            PageLine::Heading(t) => Block::Heading(shown(t)),
            PageLine::Text(t) if t.trim().is_empty() => Block::Gap,
            PageLine::Text(t) => match columns(t) {
                Some((a, b)) => Block::Pair(shown(a), shown(b)),
                None => Block::Text(shown(t)),
            },
            PageLine::Code(t) => {
                if let Some(Block::Code(lines)) = out.last_mut() {
                    lines.push(shown(t));
                    continue;
                }
                Block::Code(vec![shown(t)])
            }
            PageLine::Added(n, t) | PageLine::Removed(n, t) | PageLine::Same(n, t) => {
                let sign = match l {
                    PageLine::Added(..) => '+',
                    PageLine::Removed(..) => '−',
                    _ => ' ',
                };
                if let Some(Block::Diff(rows)) = out.last_mut() {
                    rows.push(diff(sign, n, t));
                    continue;
                }
                Block::Diff(vec![diff(sign, n, t)])
            }
        };
        out.push(row);
    }
    out
}

#[component]
fn Page(page: Vec<PageLine>, notes: Vec<Note>, parts: Vec<Part>, held: bool, running: bool) -> Element {
    if page.is_empty() && notes.is_empty() && parts.is_empty() {
        return rsx! {
            div { class: "page", div { class: "page-main",
                p { class: "quiet", if running { "Working on it." } else { "There is nothing more to show." } }
            } }
        };
    }
    let noted = !notes.is_empty();
    rsx! {
        div { class: if noted { "page noted" } else { "page" },
            div { class: "page-main",
                if parts.is_empty() {
                    for (i, block) in blocks(&page).into_iter().enumerate() {
                        PageBlock { key: "{i}", block, held }
                    }
                } else {
                    for (i, part) in parts.into_iter().enumerate() {
                        ReplyPart { key: "{i}", part }
                    }
                }
            }
            if noted {
                aside { class: "margin", "aria-label": "In the margin",
                    for (i, note) in notes.into_iter().enumerate() {
                        p { key: "{i}", class: if note.by_operator { "mine" } else { "" },
                            if note.by_operator {
                                strong { "You: " }
                            }
                            {visible(&note.text).into_owned()}
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PageBlock(block: Block, held: bool) -> Element {
    match block {
        Block::Heading(t) => rsx! { h3 { "{t}" } },
        Block::Text(t) => rsx! { p { "{t}" } },
        Block::Pair(a, b) => rsx! { p { class: "pair", span { "{a}" } span { "{b}" } } },
        Block::Gap => rsx! { div { class: "gap" } },
        Block::Code(lines) => {
            let long = !held && lines.len() > LONG_CODE;
            let text = lines.join("\n");
            rsx! { pre { class: if long { "code long" } else { "code" }, tabindex: if long { "0" }, "{text}" } }
        }
        Block::Diff(rows) => rsx! {
            div { class: "diff",
                for (i, (sign, n, text)) in rows.into_iter().enumerate() {
                    div {
                        key: "{i}",
                        class: match sign { '+' => "added", '−' => "removed", _ => "same" },
                        span { class: "no", {n.map(|n| n.to_string()).unwrap_or_default()} }
                        span { class: "sign", "{sign}" }
                        span { class: "text", "{text}" }
                    }
                }
            }
        },
    }
}

/// A piece of a reply. What the assistant wrote is markdown, rendered
/// without its HTML and without loading pictures from anywhere.
#[component]
fn ReplyPart(part: Part) -> Element {
    match part {
        Part::Said(text) => {
            let html = crate::guide::render_reply(&text);
            rsx! { div { class: "said", dangerous_inner_html: html } }
        }
        Part::Note(text) => rsx! { p { class: "remark", {visible_lines(&text)} } },
        Part::Warning(text) => rsx! { p { class: "trouble", {visible_lines(&text)} } },
    }
}

fn visible_lines(text: &str) -> String {
    text.trim_end().lines().map(visible).collect::<Vec<_>>().join("\n")
}

/// Under a held strip: why to look twice, and the answers. It comes after
/// everything that is signed, so signing means going past it.
#[component]
fn Foot(id: Id, warnings: Vec<String>, offer: Option<Offer>) -> Element {
    let ws = use_context::<Sender>();
    let mut line = use_context::<Signal<LineUi>>();
    let mut ready = use_signal(|| false);
    let mut note = use_signal(|| None::<String>);
    use_future(move || async move {
        TimeoutFuture::new(QUIET_MS).await;
        ready.set(true);
    });
    let mut answer = move |signed: bool, why: Option<String>| {
        if ready() {
            let messages = line.write().answer(id, signed, why);
            send(ws, messages);
        }
    };
    rsx! {
        div { class: "foot",
            for w in warnings {
                p { key: "{w}", class: "warning", {sentence(&visible(&w))} }
            }
            match (offer, note()) {
                (None, _) => rsx! {},
                (Some(_), Some(text)) => rsx! {
                    label { class: "note",
                        "Why not?"
                        textarea {
                            rows: 2,
                            maxlength: 2000,
                            value: "{text}",
                            onmounted: move |e| async move { let _ = e.set_focus(true).await; },
                            oninput: move |e| note.set(Some(e.value())),
                        }
                    }
                    div { class: "answers",
                        button { class: "answer first", onclick: move |_| answer(false, note()), "Send back with this note" }
                        button { class: "answer", onclick: move |_| note.set(None), "Go back" }
                    }
                },
                (Some(offer), None) => rsx! {
                    div { class: "answers",
                        button { class: "answer first", disabled: !ready(), onclick: move |_| answer(true, None), "Sign" }
                        button { class: "answer", disabled: !ready(), onclick: move |_| answer(false, None), "{offer.no}" }
                        if offer.note {
                            button { class: "answer", onclick: move |_| note.set(Some(String::new())), "Send back with a note" }
                        }
                    }
                },
            }
        }
    }
}

/// What else can be done with an open strip.
#[component]
fn Extras(id: Id, extra: Extra) -> Element {
    let ws = use_context::<Sender>();
    let mut line = use_context::<Signal<LineUi>>();
    let mut sure = use_signal(|| false);
    let mission = line.peek().desk.board.mission_of(id).map(str::to_string);
    let mut control = move |what: Control| {
        let messages = line.write().control(id, what);
        send(ws, messages);
    };
    let mut reminder = move |done: bool| {
        let messages = line.write().reminder(id, done);
        send(ws, messages);
    };
    rsx! {
        div { class: "foot plain", div { class: "answers",
            match extra {
                Extra::None => rsx! {},
                Extra::Routine => rsx! { a { href: "#schedules", "Change it in Schedules" } },
                Extra::Reminder => rsx! {
                    button { class: "answer first", onclick: move |_| reminder(true), "Done" }
                    button { class: "answer", onclick: move |_| reminder(false), "Put off for an hour" }
                },
                Extra::Mission { paused } => rsx! {
                    if paused {
                        button { class: "answer first", onclick: move |_| control(Control::GoOn), "Go on" }
                    } else {
                        button { class: "answer", onclick: move |_| control(Control::Pause), "Pause" }
                    }
                    // The daemon stops only a mission that runs.
                    if !paused {
                        button {
                            class: "answer",
                            onclick: move |_| if sure() { control(Control::Stop) } else { sure.set(true) },
                            if sure() { "Yes, stop the mission" } else { "Stop" }
                        }
                    }
                    a {
                        href: "#missions",
                        onclick: move |_| *crate::missions_view::OPEN.write() = mission.clone(),
                        "Show its steps as a drawing"
                    }
                },
            }
        } }
    }
}

/// Finished strips folded into one, and the list of them when it is open.
#[component]
fn FoldRow(id: Id, title: String, count: usize, open: bool, strips: Vec<(Id, String, String, String)>) -> Element {
    let mut line = use_context::<Signal<LineUi>>();
    rsx! {
        li { class: if open { "strip-row done open" } else { "strip-row" },
            button {
                class: "strip folded",
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| line.write().press(id),
                span { class: "f when" }
                span { class: "f kind" }
                span { class: "f title", span { {visible(&sentence(&title)).into_owned()} } }
                span { class: "f status", "{count} folded" }
            }
            if open {
                div { class: "page", ul { class: "page-main listed",
                    for (id, when, title, status) in strips {
                        li { key: "{id}",
                            button { onclick: move |_| line.write().desk.board.pick(id),
                                span { "{when}" }
                                strong { {visible(&title).into_owned()} }
                                span { {visible(&status).into_owned()} }
                            }
                        }
                    }
                } }
            }
        }
    }
}

/// The box at the bottom, and whatever there is to say right above it.
#[component]
fn Composer() -> Element {
    let ws = use_context::<Sender>();
    let mut line = use_context::<Signal<LineUi>>();
    let mut routing = use_context::<Signal<RoutingUi>>();
    let view = use_context::<Signal<View>>();
    let ui = line.read();
    let ready = ui.ready();
    let busy = !ui.desk.owed.is_empty();
    let queued = !ui.desk.queued.is_empty();
    let notice = ui.desk.board.notice.clone();
    let draft = ui.draft.clone();
    let empty = draft.trim().is_empty();
    let rows = draft.lines().count().clamp(1, 8);
    drop(ui);
    let mut go = move |team: bool| {
        let messages = if team { line.write().send_to_team() } else { line.write().send() };
        if !messages.is_empty() || line.peek().draft.is_empty() {
            routing.write().consent = None;
        }
        send(ws, messages);
        spawn(async move {
            TimeoutFuture::new(60).await;
            show_now();
        });
    };
    rsx! {
        div { class: "composer",
            if let Some((info, state)) = routing().consent {
                ConsentCard { info, state }
            }
            if let Some(notice) = notice {
                p { class: "line-notice", role: "status",
                    span { {visible(&notice).into_owned()} }
                    button { class: "quiet-btn", onclick: move |_| line.write().desk.board.notice = None, "Close" }
                }
            }
            div { class: "well",
                label { r#for: "write", "Write a strip" }
                textarea {
                    id: "write",
                    rows,
                    placeholder: if ready { "What should happen next?" } else { "Waiting for the connection" },
                    value: "{draft}",
                    onmounted: move |e| async move {
                        if view() == View::Chat {
                            let _ = e.set_focus(true).await;
                        }
                    },
                    oninput: move |e| line.write().draft = e.value(),
                    onkeydown: move |e| {
                        if e.key() == Key::Enter && !e.modifiers().shift() && !e.is_composing() {
                            e.prevent_default();
                            go(false);
                        }
                    },
                }
                if busy {
                    button { class: "btn", onclick: move |_| { let m = line.write().stop(); send(ws, m); }, "Stop" }
                }
                if queued {
                    button {
                        class: "btn",
                        disabled: !empty,
                        title: "Puts the last message that waits back in the box",
                        onclick: move |_| {
                            let mut ui = line.write();
                            if let Some(text) = ui.desk.take_back() {
                                ui.draft = text;
                            }
                        },
                        "Take back"
                    }
                }
                button {
                    class: "btn",
                    disabled: !ready || empty,
                    title: "The team plans it and works through it step by step",
                    onclick: move |_| go(true),
                    "Give to the team"
                }
                button { class: "btn send", disabled: !ready || empty, onclick: move |_| go(false), "Send" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_one_sort_are_drawn_together() {
        let page = [
            PageLine::Text("done        draft, writer".into()),
            PageLine::Text(String::new()),
            PageLine::Code("a".into()),
            PageLine::Code("  b".into()),
            PageLine::Added(Some(1), "x".into()),
            PageLine::Added(Some(2), "y".into()),
        ];
        assert_eq!(blocks(&page), [
            Block::Pair("done".into(), "draft, writer".into()),
            Block::Gap,
            Block::Code(vec!["a".into(), "  b".into()]),
            Block::Diff(vec![('+', Some(1), "x".into()), ('+', Some(2), "y".into())]),
        ]);
    }

    #[test]
    fn nothing_on_a_page_can_hide() {
        let page = [PageLine::Code("rm \u{202E}txt.sh".into()), PageLine::Text("a\u{200B}b".into())];
        assert_eq!(blocks(&page), [Block::Code(vec!["rm <202E>txt.sh".into()]), Block::Text("a<200B>b".into())]);
    }

    #[test]
    fn an_indented_line_is_not_two_columns() {
        assert_eq!(columns("  indented"), None);
        assert_eq!(columns("path: a b"), None);
        assert_eq!(columns("needs you   check, a check"), Some(("needs you", "check, a check")));
    }

    #[test]
    fn a_mission_says_what_turning_it_down_does() {
        let gate = Ask::Other(Answer::Team { mission: "m".into(), step: "s".into() });
        assert!(offer(&gate).no.contains("ends the mission"));
        assert!(!offer(&gate).note);
        assert!(offer(&Ask::Other(Answer::Proposal { id: "p".into() })).note);
    }
}

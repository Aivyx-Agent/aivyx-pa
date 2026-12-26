//! The list of tasks the assistant works through on its own, one at a time,
//! and whether it is doing that now.

use aivyx_ipc::protocol::{FrontendMessage, QueryPayload};
use aivyx_ipc::{LoopRunState, Story, StoryStatus};
use chrono::Local;
use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;

use crate::form::{Act, FormFoot, FormText, Forms, Trouble, filled, send_form};
use crate::routing::with_thousands;
use crate::slip::{PairRows, Slip, Tone, clock, day, in_sentence, shown};
use crate::{POLL_INTERVAL_MS, Sender, View, guide_view};

const NEW: &str = "loop/new";
const RUN: &str = "loop/run";
/// Ended tasks shown before "more".
const ENDED_FEW: usize = 10;

#[derive(Clone, Default, PartialEq)]
pub struct LoopUiState {
    pub state: LoopRunState,
    pub armed: bool,
    pub max_run_secs: Option<u64>,
    pub max_run_tokens: Option<u64>,
    pub loaded: bool,
    pub stories: Vec<Story>,
    pub notes: Vec<String>,
}

pub fn status_query() -> FrontendMessage {
    FrontendMessage::Query { id: "loop-status".into(), payload: QueryPayload::LoopStatus }
}

/// The list and the notes. They change less often than the status.
pub fn list_queries() -> [FrontendMessage; 2] {
    [
        FrontendMessage::Query { id: "loop-list".into(), payload: QueryPayload::LoopList },
        FrontendMessage::Query { id: "loop-log".into(), payload: QueryPayload::LoopLog { limit: None } },
    ]
}

/// What the loop is doing, and the short word for it.
fn state(s: &LoopRunState) -> (String, &'static str) {
    if !s.active {
        ("Not working on the list".into(), "stopped")
    } else if s.consecutive_idle > 0 {
        ("Gets no further with the list".into(), "stuck")
    } else {
        (format!("Works through the list, turn {} of at most {}", s.iteration.max(1), s.max_iterations), "running")
    }
}

/// What is to do in the order it is done, and what ended, newest first.
fn split(stories: &[Story]) -> (Vec<Story>, Vec<(u64, Story)>) {
    let mut to_do = Vec::new();
    let mut ended = Vec::new();
    for s in stories {
        match &s.status {
            StoryStatus::Pending => to_do.push(s.clone()),
            StoryStatus::Done { resolved_at_unix_ms } | StoryStatus::Skipped { resolved_at_unix_ms, .. } => ended.push((*resolved_at_unix_ms, s.clone())),
        }
    }
    to_do.sort_by_key(|s| (s.priority, s.created_seq));
    ended.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    (to_do, ended)
}

#[component]
pub fn LoopPanel() -> Element {
    let ws = use_context::<Sender>();
    let st = use_context::<Signal<LoopUiState>>();
    let mut forms = use_context::<Signal<Forms>>();
    let mut open = use_signal(|| None::<String>);
    let mut all = use_signal(|| false);
    use_future(move || async move {
        let mut turn = 0u32;
        loop {
            ws.send(status_query());
            if turn & 3 == 0 {
                list_queries().into_iter().for_each(|q| ws.send(q));
            }
            turn = turn.wrapping_add(1);
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
        }
    });
    let mut toggle = move |id: String| {
        let next = if open.peek().as_deref() == Some(id.as_str()) { None } else { Some(id) };
        open.set(next);
    };
    let is = move |id: &str| open.read().as_deref() == Some(id);
    let l = st.read().clone();
    if !l.loaded {
        return rsx! { section { class: "place", p { class: "place-note", "Loading." } } };
    }
    let (words, short) = state(&l.state);
    let (to_do, ended) = split(&l.stories);
    let active = l.state.active;
    let more = if all() { 0 } else { ended.len().saturating_sub(ENDED_FEW) };
    let now = Local::now();
    let mut facts = vec![("used".to_string(), format!("{} tokens in {} turns", with_thousands(l.state.tokens_used), l.state.iteration))];
    if let Some(why) = l.state.last_stop_reason.clone().filter(|_| !active) {
        facts.insert(0, ("stopped because".into(), why));
    }
    if let Some(most) = l.max_run_tokens {
        facts.push(("at most".into(), format!("{} tokens", with_thousands(most))));
    }
    if let Some(secs) = l.max_run_secs {
        facts.push(("no longer than".into(), format!("{} minutes", secs.div_ceil(60))));
    }
    rsx! {
        section { class: "place",
            if !l.armed {
                Off {}
            } else {
                ol { class: "strips", "aria-label": "Now",
                    Slip {
                        kind: "now", title: words, status: short, tone: Tone::There, open: is(RUN), press: move |_| toggle(RUN.into()),
                        div { class: "page", div { class: "page-main",
                            p { "It takes the next task, works on it, writes down what it learned, and goes on. What can't be undone still waits for you." }
                            PairRows { pairs: facts }
                        } }
                        div { class: "foot plain",
                            Trouble { why: forms.read().trouble(RUN) }
                            div { class: "answers",
                                if active {
                                    Act { words: "Stop after this turn", first: true, off: forms.read().busy(RUN), on: move |_| send_form(ws, forms, RUN, QueryPayload::LoopStop) }
                                } else {
                                    Act { words: "Start", first: true, off: to_do.is_empty() || forms.read().busy(RUN), on: move |_| send_form(ws, forms, RUN, QueryPayload::LoopStart { max_iterations: None }) }
                                }
                            }
                        }
                    }
                }
            }
            h2 { class: "place-day", "To do" }
            if to_do.is_empty() {
                p { class: "place-note", "The list is empty." }
            }
            ol { class: "strips", "aria-label": "To do",
                for (i, s) in to_do.into_iter().enumerate() {
                    StoryStrip { key: "{s.id}", s: s.clone(), when: "", status: if i == 0 { "next" } else { "to do" }, open: is(&s.id), press: toggle }
                }
                Slip {
                    kind: "new", title: "Add a task", tone: Tone::Folded, open: is(NEW), press: move |_| toggle(NEW.into()),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        FormText { form: NEW, field: "title", label: "Task", example: "Sort the photos of last summer" }
                        FormText { form: NEW, field: "body", label: "More about it", lines: 3, example: "What it must know, and when it is done" }
                    } } }
                    FormFoot {
                        form: NEW, save: "Add it",
                        on_save: move |_| {
                            let f = forms.peek().clone();
                            match filled(&f.text(NEW, "title", "")) {
                                Some(title) => send_form(ws, forms, NEW, QueryPayload::LoopAdd { title, body: f.text(NEW, "body", "").trim().to_string(), priority: None }),
                                None => forms.write().refuse(NEW, "Say what the task is."),
                            }
                        },
                    }
                }
            }
            if !ended.is_empty() || !l.notes.is_empty() {
                h2 { class: "place-day", "Ended" }
                ol { class: "strips", "aria-label": "Ended",
                    for (at, s) in ended.iter().take(ended.len() - more).cloned() {
                        StoryStrip {
                            key: "{s.id}", s: s.clone(), when: clock(at), status: if matches!(s.status, StoryStatus::Done { .. }) { "done" } else { "skipped" },
                            ended: in_sentence(&day(at, now)), open: is(&s.id), press: toggle,
                        }
                    }
                    if more > 0 {
                        Slip { kind: "tasks", title: "{more} more", tone: Tone::Folded, press: move |_| all.set(true) }
                    }
                    if !l.notes.is_empty() {
                        Slip {
                            kind: "notes", title: "What it wrote down on the way", amount: l.notes.len().to_string(), tone: Tone::Folded, open: is("notes"), press: move |_| toggle("notes".into()),
                            div { class: "page", div { class: "page-main",
                                for (i, n) in l.notes.iter().enumerate() {
                                    p { key: "{i}", {shown(n)} }
                                }
                            } }
                        }
                    }
                }
            }
        }
    }
}

/// The daemon doesn't work through lists. It says how to change that.
#[component]
fn Off() -> Element {
    let mut view = use_context::<Signal<View>>();
    let mut open = use_signal(|| true);
    rsx! {
        ol { class: "strips", "aria-label": "Now",
            Slip {
                kind: "now", title: "Your assistant doesn't work through a list", status: "off", tone: Tone::There, open: open(), press: move |_| open.toggle(),
                div { class: "page", div { class: "page-main",
                    p { "It can take tasks from a list on its own, one at a time, until the list is empty or a limit is reached." }
                    p { "To turn that on, add this to aivyx-pa.toml and restart the daemon." }
                    pre { code { "[loop]\nenabled = true\nmax_iterations = 20" } }
                } }
                div { class: "foot plain", div { class: "answers",
                    button {
                        class: "answer",
                        onclick: move |_| {
                            guide_view::go_to("autonomy-and-routines");
                            view.set(View::Guide);
                        },
                        "Read about it in the guide"
                    }
                } }
            }
        }
    }
}

#[component]
fn StoryStrip(s: Story, when: String, status: String, #[props(default)] ended: String, open: bool, press: EventHandler<String>) -> Element {
    let ws = use_context::<Sender>();
    let forms = use_context::<Signal<Forms>>();
    let form = format!("loop/{}", s.id);
    let (id, story_id) = (s.id.clone(), s.id.clone());
    let pending = s.status == StoryStatus::Pending;
    let mut facts = vec![("added".to_string(), crate::rel_time(s.created_at_unix_ms))];
    if !ended.is_empty() {
        facts.push(("ended".into(), format!("{ended} at {when}")));
    }
    if let StoryStatus::Skipped { reason: Some(why), .. } = &s.status {
        facts.push(("skipped because".into(), why.clone()));
    }
    rsx! {
        Slip {
            when, kind: "task", title: s.title.clone(), status, tone: if pending { Tone::There } else { Tone::Done }, open, press: move |_| press.call(id.clone()),
            div { class: "page", div { class: "page-main",
                if !s.body.trim().is_empty() {
                    p { {shown(&s.body)} }
                }
                PairRows { pairs: facts }
            } }
            if pending {
                div { class: "foot plain",
                    Trouble { why: forms.read().trouble(&form) }
                    div { class: "answers",
                        Act { words: "Take it off the list", sure: "Yes, take it off", on: move |_| send_form(ws, forms, &form, QueryPayload::LoopSkip { story_id: story_id.clone() }) }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_in_the_order_it_is_worked_and_the_rest_newest_first() {
        let s = |id: &str, priority, created_seq, status| Story { id: id.into(), priority, title: id.into(), body: String::new(), created_at_unix_ms: 0, created_seq, status };
        let all = [
            s("later", 5, 1, StoryStatus::Pending),
            s("old", 1, 2, StoryStatus::Done { resolved_at_unix_ms: 10 }),
            s("second", 1, 4, StoryStatus::Pending),
            s("first", 1, 3, StoryStatus::Pending),
            s("new", 1, 5, StoryStatus::Skipped { reason: None, resolved_at_unix_ms: 20 }),
        ];
        let (to_do, ended) = split(&all);
        assert_eq!(to_do.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["first", "second", "later"]);
        assert_eq!(ended.iter().map(|(_, s)| s.id.as_str()).collect::<Vec<_>>(), ["new", "old"]);
    }

    #[test]
    fn the_loop_says_what_it_does() {
        let mut s = LoopRunState::default();
        assert_eq!(state(&s).1, "stopped");
        s.active = true;
        s.max_iterations = 20;
        assert_eq!(state(&s).0, "Works through the list, turn 1 of at most 20");
        s.consecutive_idle = 2;
        assert_eq!(state(&s).1, "stuck");
    }
}

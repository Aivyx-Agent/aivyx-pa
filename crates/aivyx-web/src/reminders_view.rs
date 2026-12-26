//! What the assistant will remind the operator of, by day, soonest first.

use aivyx_ipc::protocol::{FrontendMessage, QueryPayload, ReminderView};
use chrono::{DateTime, Local, TimeZone};
use dioxus::prelude::*;
use gloo_timers::future::TimeoutFuture;

use crate::form::{Act, Forms, Trouble, send_form};
use crate::slip::{PairRows, Slip, Tone, clock};
use crate::{POLL_INTERVAL_MS, Sender, rel_time};

#[derive(Clone, Default, PartialEq)]
pub struct RemindersState {
    pub reminders: Vec<ReminderView>,
    pub loaded: bool,
}

pub fn reminders_query() -> FrontendMessage {
    FrontendMessage::Query { id: "reminders".into(), payload: QueryPayload::GetReminders }
}

/// The day a reminder is for, as a heading.
fn heading(due: DateTime<Local>, now: DateTime<Local>) -> String {
    if due <= now {
        return "Overdue".into();
    }
    match (due.date_naive() - now.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        _ if due.format("%Y").to_string() == now.format("%Y").to_string() => due.format("%A %-d %B").to_string(),
        _ => due.format("%A %-d %B %Y").to_string(),
    }
}

/// `in 5 minutes`, `in 3 hours`, `in 2 days`, or how long ago it was due.
fn wait(due: i64, now: i64) -> String {
    let d = (due - now).unsigned_abs();
    let (n, unit) = match d {
        0..60 => return if due > now { "in a moment".into() } else { "just now".into() },
        60..3_600 => (d / 60, "minute"),
        3_600..86_400 => (d / 3_600, "hour"),
        _ => (d / 86_400, "day"),
    };
    let span = if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") };
    if due > now { format!("in {span}") } else { format!("{span} ago") }
}

fn days(reminders: &[ReminderView], now: DateTime<Local>) -> Vec<(String, Vec<ReminderView>)> {
    let mut sorted = reminders.to_vec();
    sorted.sort_by(|a, b| (a.due_unix, &a.id).cmp(&(b.due_unix, &b.id)));
    let mut out: Vec<(String, Vec<ReminderView>)> = Vec::new();
    for r in sorted {
        let Some(due) = Local.timestamp_opt(r.due_unix, 0).single() else { continue };
        let name = heading(due, now);
        match out.last_mut() {
            Some((last, rows)) if *last == name => rows.push(r),
            _ => out.push((name, vec![r])),
        }
    }
    out
}

#[component]
pub fn RemindersPanel() -> Element {
    let ws = use_context::<Sender>();
    let st = use_context::<Signal<RemindersState>>();
    let mut open = use_signal(|| None::<String>);
    use_future(move || async move {
        loop {
            ws.send(reminders_query());
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
        }
    });
    let s = st.read().clone();
    let now = Local::now();
    rsx! {
        section { class: "place",
            if !s.loaded {
                p { class: "place-note", "Loading." }
            } else if s.reminders.is_empty() {
                p { class: "place-note", "None. Ask for one on the Line, such as: remind me at three to call the dentist." }
            }
            for (day, rows) in days(&s.reminders, now) {
                h2 { class: "place-day", key: "{day}", "{day}" }
                ol { class: "strips", "aria-label": "{day}",
                    for r in rows {
                        ReminderStrip {
                            key: "{r.id}", r: r.clone(), status: wait(r.due_unix, now.timestamp()), open: open.read().as_deref() == Some(r.id.as_str()),
                            press: move |id: String| { let next = if open.peek().as_deref() == Some(id.as_str()) { None } else { Some(id) }; open.set(next); },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ReminderStrip(r: ReminderView, status: String, open: bool, press: EventHandler<String>) -> Element {
    let ws = use_context::<Sender>();
    let forms = use_context::<Signal<Forms>>();
    let form = format!("reminders/{}", r.id);
    let act = {
        let form = form.clone();
        move |payload: QueryPayload| send_form(ws, forms, &form, payload)
    };
    let (done, hour, day) = (act.clone(), act.clone(), act);
    let (id, id_done, id_hour, id_day) = (r.id.clone(), r.id.clone(), r.id.clone(), r.id.clone());
    let mut facts = vec![("asked for".to_string(), rel_time((r.created_unix.max(0) as u64).saturating_mul(1000)))];
    if !r.notify_targets.is_empty() {
        facts.push(("also sent to".into(), r.notify_targets.join(", ")));
    }
    rsx! {
        Slip {
            when: clock((r.due_unix.max(0) as u64).saturating_mul(1000)), kind: "reminder", title: r.message.clone(), status, tone: Tone::There,
            open, press: move |_| press.call(id.clone()),
            div { class: "page", div { class: "page-main", PairRows { pairs: facts } } }
            div { class: "foot plain",
                Trouble { why: forms.read().trouble(&form) }
                div { class: "answers",
                    Act { words: "Done", first: true, on: move |_| done(QueryPayload::CompleteReminder { id: id_done.clone() }) }
                    Act { words: "Put off for an hour", on: move |_| hour(QueryPayload::SnoozeReminder { id: id_hour.clone(), secs: 3_600 }) }
                    Act { words: "Put off for a day", on: move |_| day(QueryPayload::SnoozeReminder { id: id_day.clone(), secs: 86_400 }) }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn reminders_stand_under_their_day_soonest_first() {
        let now = Local.with_ymd_and_hms(2026, 12, 26, 9, 0, 0).unwrap();
        let at = |id: &str, d: Duration| ReminderView { id: id.into(), due_unix: (now + d).timestamp(), message: id.into(), notify_targets: vec![], created_unix: 0 };
        let all = [at("next year", Duration::days(9)), at("tomorrow", Duration::hours(16)), at("late", Duration::hours(-1)), at("today", Duration::hours(3)), at("week", Duration::days(4))];
        let got: Vec<_> = days(&all, now).into_iter().map(|(d, r)| (d, r[0].id.clone())).collect();
        let want = [("Overdue", "late"), ("Today", "today"), ("Tomorrow", "tomorrow"), ("Wednesday 30 December", "week"), ("Monday 4 January 2027", "next year")];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b.to_string())));
    }

    #[test]
    fn the_wait_reads_as_words() {
        assert_eq!([wait(30, 0), wait(60, 0), wait(7_200, 0), wait(0, 90_000), wait(0, 0)], ["in a moment", "in 1 minute", "in 2 hours", "1 day ago", "just now"]);
    }
}

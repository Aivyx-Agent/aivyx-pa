//! A strip in the places beside the Line: the same fields and the same page,
//! without a now line, an answer or a state of its own.

use chrono::{DateTime, Local, TimeZone};
use dioxus::prelude::*;

use aivyx_line::visible;

/// What a strip's colour says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Something that is there: a file, a session.
    There,
    /// Something that was done.
    Done,
    Failed,
    /// It waits for the operator.
    Needs,
    /// Several strips in one.
    Folded,
}

/// `press` opens it, or closes it when it is open. The children are its page.
#[component]
pub fn Slip(
    #[props(default)] when: String,
    kind: String,
    title: String,
    #[props(default)] amount: String,
    #[props(default)] status: String,
    tone: Tone,
    #[props(default)] open: bool,
    press: EventHandler<()>,
    children: Element,
) -> Element {
    let tone_class = match tone {
        Tone::There => "running",
        Tone::Done | Tone::Folded => "done",
        Tone::Failed => "failed",
        Tone::Needs => "held",
    };
    rsx! {
        li { class: if open { "strip-row {tone_class} open" } else { "strip-row {tone_class}" },
            button {
                class: if tone == Tone::Folded { "strip folded" } else { "strip" },
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| press.call(()),
                if !when.is_empty() {
                    span { class: "f when", "{when}" }
                }
                span { class: "f kind", {sentence(&visible(&kind))} }
                span { class: "f title", span { {visible(&title).into_owned()} } }
                if !amount.is_empty() {
                    span { class: "f amount", {visible(&amount).into_owned()} }
                }
                if !status.is_empty() {
                    span { class: "f status", {sentence(&visible(&status))} }
                }
            }
            if open {
                {children}
            }
        }
    }
}

/// Named values on a strip's page.
#[component]
pub fn Pairs(pairs: Vec<(String, String)>) -> Element {
    rsx! {
        div { class: "page", div { class: "page-main", PairRows { pairs } } }
    }
}

/// The same, among other things on a page.
#[component]
pub fn PairRows(pairs: Vec<(String, String)>) -> Element {
    rsx! {
        for (i, (name, value)) in pairs.into_iter().enumerate() {
            p { key: "{i}", class: "pair",
                span { {sentence(&visible(&name))} }
                span { {shown(&value)} }
            }
        }
    }
}

/// A text of several lines, with characters that hide or reorder it shown.
pub fn shown(text: &str) -> String {
    text.trim_end().lines().map(visible).collect::<Vec<_>>().join("\n")
}

/// The first letter as a capital.
pub fn sentence(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn local(ms: u64) -> Option<DateTime<Local>> {
    Local.timestamp_millis_opt(ms as i64).single()
}

/// `14:05`.
pub fn clock(ms: u64) -> String {
    local(ms).map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

/// The day something happened, as a heading: `Today`, `Yesterday`, or its date.
pub fn day(ms: u64, now: DateTime<Local>) -> String {
    let Some(then) = local(ms) else { return String::new() };
    match (now.date_naive() - then.date_naive()).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if then.format("%Y").to_string() == now.format("%Y").to_string() => then.format("%A %-d %B").to_string(),
        _ => then.format("%A %-d %B %Y").to_string(),
    }
}

/// `today`, `yesterday`, or `on Friday 25 December`.
pub fn in_sentence(day: &str) -> String {
    match day {
        "Today" | "Yesterday" => day.to_lowercase(),
        date => format!("on {date}"),
    }
}

/// Newest first, under a heading for each day.
pub fn by_day<T>(rows: impl IntoIterator<Item = (u64, T)>, now: DateTime<Local>) -> Vec<(String, Vec<T>)> {
    let mut days: Vec<(String, Vec<T>)> = Vec::new();
    for (ms, row) in rows {
        let name = day(ms, now);
        match days.last_mut() {
            Some((last, rows)) if *last == name => rows.push(row),
            _ => days.push((name, vec![row])),
        }
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn a_text_keeps_its_lines_and_hides_nothing() {
        assert_eq!(shown("one\ntwo\u{202e}\n"), format!("one\n{}", visible("two\u{202e}")));
        assert!(!shown("a\u{202e}b").contains('\u{202e}'));
    }

    #[test]
    fn days_are_named_and_kept_together() {
        let now = Local.with_ymd_and_hms(2026, 12, 26, 9, 0, 0).unwrap();
        let ms = |back: Duration| (now - back).timestamp_millis() as u64;
        let rows = [(ms(Duration::hours(1)), 'a'), (ms(Duration::hours(2)), 'b'), (ms(Duration::hours(12)), 'c')];
        let old = (ms(Duration::days(400)), 'd');
        let days = by_day(rows.into_iter().chain([old]), now);
        assert_eq!(days[0], ("Today".to_string(), vec!['a', 'b']));
        assert_eq!(days[1], ("Yesterday".to_string(), vec!['c']));
        assert_eq!(days[2].0, "Friday 21 November 2025");
        assert_eq!((in_sentence(&days[0].0), in_sentence(&days[2].0)), ("today".into(), "on Friday 21 November 2025".into()));
    }
}

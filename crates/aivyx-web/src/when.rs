//! When something repeats: a cron pattern as a few plain choices, and back.

use dioxus::prelude::*;

use crate::cron_text::{day_name, describe_cron};
use crate::form::{FormPick, FormText, Forms};

const HOURS: [&str; 6] = ["1", "2", "3", "4", "6", "12"];
const FIELDS: [&str; 5] = ["every", "at", "day", "hours", "cron"];

/// The choices that a pattern comes down to. One that they can't say is kept
/// as it is, under `cron`.
#[derive(Debug, Clone, PartialEq)]
pub struct When {
    every: &'static str,
    at: String,
    day: String,
    hours: String,
    cron: String,
}

impl When {
    pub fn of(cron: &str) -> When {
        let mut w = When { every: "day", at: "09:00".into(), day: "Mon".into(), hours: "6".into(), cron: cron.trim().into() };
        if w.cron.is_empty() {
            return w;
        }
        let f: Vec<&str> = w.cron.split_whitespace().collect();
        let at = |h: &str, m: &str| {
            let (h, m) = (h.parse::<u32>().ok().filter(|h| *h < 24)?, m.parse::<u32>().ok().filter(|m| *m < 60)?);
            Some(format!("{h:02}:{m:02}"))
        };
        w.every = match f[..] {
            ["0", m, h, "*", "*", day] | ["0", m, h, "*", "*", day, "*"] => match (at(h, m), day_name(day), h.strip_prefix("*/")) {
                (Some(t), _, _) if day == "*" => {
                    w.at = t;
                    "day"
                }
                (Some(t), Some(name), _) if !day.contains(['-', ',']) => {
                    (w.at, w.day) = (t, name[..3].into());
                    "week"
                }
                (_, _, Some(n)) if m == "0" && day == "*" && HOURS.contains(&n) => {
                    w.hours = n.into();
                    "hours"
                }
                _ => "own",
            },
            _ => "own",
        };
        w
    }

    /// For something that needn't repeat.
    pub fn or_never(cron: Option<&str>) -> When {
        match cron {
            Some(cron) => When::of(cron),
            None => When { every: "never", ..When::of("") },
        }
    }

    fn saved(&self, field: &str) -> &str {
        match field {
            "every" => self.every,
            "at" => &self.at,
            "day" => &self.day,
            "hours" => &self.hours,
            _ => &self.cron,
        }
    }

    /// The pattern the form says now. Untouched, it is the saved one, to the
    /// letter.
    pub fn cron(&self, forms: &Forms, form: &str) -> Result<String, String> {
        let get = |field: &str| forms.text(form, field, self.saved(field));
        if !self.cron.is_empty() && FIELDS.iter().all(|f| get(f) == self.saved(f)) {
            return Ok(self.cron.clone());
        }
        let time = || {
            let at = get("at");
            let (h, m) = at.split_once(':').ok_or("Say at what time.")?;
            match (h.parse::<u32>(), m.parse::<u32>()) {
                (Ok(h), Ok(m)) => Ok::<_, String>((h, m)),
                _ => Err("Say at what time.".into()),
            }
        };
        match get("every").as_str() {
            "day" => time().map(|(h, m)| format!("0 {m} {h} * * *")),
            "week" => time().map(|(h, m)| format!("0 {m} {h} * * {}", get("day"))),
            "never" => Ok(String::new()),
            "hours" => Ok(format!("0 0 */{} * * *", get("hours"))),
            _ => Some(get("cron").trim().to_string()).filter(|c| !c.is_empty()).ok_or("Write the cron pattern.".into()),
        }
    }
}

/// A pattern in words, or the pattern itself.
pub fn words(cron: &str) -> String {
    describe_cron(cron).unwrap_or_else(|| cron.to_string())
}

/// The rows of a form that say when. With `never`, it needn't repeat, and an
/// empty `cron` says it doesn't.
#[component]
pub fn WhenRows(form: String, #[props(default)] cron: String, #[props(default)] never: bool) -> Element {
    let forms = use_context::<Signal<Forms>>();
    let w = if never { When::or_never(Some(cron.as_str()).filter(|c| !c.is_empty())) } else { When::of(&cron) };
    let every = forms.read().text(&form, "every", w.every);
    let pick = |list: &[(&str, &str)]| list.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect::<Vec<_>>();
    let mut kinds = pick(&[("day", "Every day"), ("week", "Once a week"), ("hours", "Every few hours"), ("own", "Your own pattern")]);
    if never {
        kinds.insert(0, ("never".into(), "Not on its own".into()));
    }
    rsx! {
        FormPick { form: form.clone(), field: "every", label: "When", saved: w.every, options: kinds }
        if every == "week" {
            FormPick {
                form: form.clone(), field: "day", label: "On", saved: w.day.clone(),
                options: pick(&[("Mon", "Monday"), ("Tue", "Tuesday"), ("Wed", "Wednesday"), ("Thu", "Thursday"), ("Fri", "Friday"), ("Sat", "Saturday"), ("Sun", "Sunday")]),
            }
        }
        if every == "day" || every == "week" {
            FormText { form: form.clone(), field: "at", label: "At", kind: "time", saved: w.at.clone() }
        }
        if every == "hours" {
            FormPick {
                form: form.clone(), field: "hours", label: "Every", saved: w.hours.clone(),
                options: HOURS.iter().map(|h| (h.to_string(), if *h == "1" { "hour".into() } else { format!("{h} hours") })).collect::<Vec<_>>(),
            }
        }
        if every == "own" {
            FormText {
                form: form.clone(), field: "cron", label: "Pattern", saved: w.cron.clone(), example: "0 0 9 * * *",
                help: "A cron pattern: second, minute, hour, day, month, day of the week. In your own time.",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_comes_back_to_the_letter_when_it_is_left_alone() {
        for cron in ["0 0 7 * * *", "0 30 9 * * * *", "0 5 18 * * FRI", "0 0 8 * * 1", "0 0 */6 * * * *", "0 */15 * * * *", "0 0 9 * * Mon-Fri", "7 0 9 1 * *"] {
            assert_eq!(When::of(cron).cron(&Forms::default(), "f").as_deref(), Ok(cron));
        }
    }

    #[test]
    fn plain_patterns_are_shown_as_choices_and_others_as_they_are() {
        let w = When::of("0 5 18 * * FRI");
        assert_eq!((w.every, w.at.as_str(), w.day.as_str()), ("week", "18:05", "Fri"));
        assert_eq!(When::of("0 0 8 * * 1").day, "Sun", "the scheduler counts from Sunday");
        assert_eq!((When::of("0 30 9 * * *").every, When::of("0 30 9 * * *").at.as_str()), ("day", "09:30"));
        assert_eq!((When::of("0 0 */6 * * *").every, When::of("0 0 */6 * * *").hours.as_str()), ("hours", "6"));
        for own in ["0 0 9 * * Mon-Fri", "0 0 9 1 * *", "5 0 9 * * *", "0 0 */5 * * *", "nonsense"] {
            assert_eq!(When::of(own).every, "own", "{own}");
        }
    }

    #[test]
    fn a_change_makes_a_new_pattern() {
        let mut f = Forms::default();
        let w = When::of("0 0 7 * * *");
        f.put("f", "at", "08:15".into(), "07:00");
        assert_eq!(w.cron(&f, "f").as_deref(), Ok("0 15 8 * * *"));
        f.put("f", "every", "week".into(), "day");
        f.put("f", "day", "Sat".into(), "Mon");
        assert_eq!(w.cron(&f, "f").as_deref(), Ok("0 15 8 * * Sat"));
        f.put("f", "at", "".into(), "07:00");
        assert!(w.cron(&f, "f").is_err(), "a time that was cleared isn't guessed");
        assert_eq!(When::or_never(None).cron(&Forms::default(), "a").as_deref(), Ok(""));
        assert_eq!(When::or_never(Some("0 0 7 * * *")), When::of("0 0 7 * * *"));
        assert_eq!(When::of("").cron(&Forms::default(), "new").as_deref(), Ok("0 0 9 * * *"));
    }
}

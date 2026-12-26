//! Relative-time formatting for `calendar.upcoming`.
//!
//! Phase 141 — substrate behind the
//! `starts_in_human` and `is_imminent` fields the
//! tool adds to each event in its output. Given an
//! RFC 3339 / ISO 8601 timestamp string from the
//! Google Calendar API and a `now`, produce a
//! short human phrase ("in 5 minutes",
//! "in 3 hours", "tomorrow", "2 days ago") and a
//! boolean "imminent" flag.
//!
//! `now` is parameterized rather than read from
//! the clock so the tests can pin specific
//! "current times" and exercise every output
//! range deterministically.
//!
//! ## Phrase ranges
//!
//! Future events:
//! - Δ < 60s             → "now"
//! - Δ < 60min           → "in N minutes"
//! - Δ < 24h             → "in N hours"
//! - the next date       → "tomorrow"
//! - later               → "in N days"
//!
//! Past events:
//! - Δ ≥ -60s            → "now"
//! - Δ ≥ -60min          → "N minutes ago"
//! - Δ ≥ -24h            → "N hours ago"
//! - the date before     → "yesterday"
//! - earlier             → "N days ago"
//!
//! All-day events are counted in days only ("today", "tomorrow").
//!
//! Past events surface only because some API
//! responses include very-recently-started events
//! that haven't ended; the agent saying "your
//! standup started 3 minutes ago" is more useful
//! than just dropping it.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};

/// Parse the event timestamp string Google returns
/// (RFC 3339 with timezone offset, or ISO 8601
/// date for all-day events) into a UTC `DateTime`.
/// Returns `None` if the string can't be parsed —
/// the caller falls back to omitting the relative-
/// time fields.
///
/// `pub(crate)` since Phase 142 — Phase 142's
/// multi-calendar `calendar.upcoming` reuses this
/// to compute sort keys for the merged event
/// list, so all timestamps land in one
/// timezone-normalized total ordering.
pub(crate) fn parse_event_time(s: &str) -> Option<DateTime<Utc>> {
    // Try RFC 3339 first (the dateTime case from
    // flatten_timestamp).
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    // All-day events come as just "2026-06-10" —
    // treat as midnight UTC on that day.
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        // and_hms_opt returns Option<NaiveDateTime>;
        // 00:00:00 always exists.
        let ndt = d.and_hms_opt(0, 0, 0)?;
        return Some(DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc));
    }
    None
}

/// Short human phrase describing when the event
/// starts relative to `now`. Returns an empty
/// string if the timestamp can't be parsed (the
/// caller decides whether to surface the field or
/// drop it).
pub fn format_relative_time<Z: TimeZone>(event_iso8601: &str, now: DateTime<Z>) -> String {
    // An all-day event has no hour, only days from the user's today.
    if let Ok(day) = NaiveDate::parse_from_str(event_iso8601, "%Y-%m-%d") {
        return match (day - now.date_naive()).num_days() {
            0 => "today".to_string(),
            days => days_phrase(days),
        };
    }
    let Ok(event_time) = DateTime::parse_from_rfc3339(event_iso8601) else {
        return String::new();
    };
    let secs = event_time.signed_duration_since(&now).num_seconds();

    // Within a minute either direction reads as
    // "now" — the agent's "starting now" framing
    // matches operator expectation.
    if secs.abs() < 60 {
        return "now".to_string();
    }
    let (minutes, hours) = (secs.abs() / 60, secs.abs() / 3600);
    let (n, unit) = match (minutes, hours) {
        (0..60, _) => (minutes, "minute"),
        (_, 0..24) => (hours, "hour"),
        _ => {
            // The event carries the offset of its calendar: "tomorrow"
            // is about dates there, not about 24 to 48 hours.
            let today = now.with_timezone(event_time.offset()).date_naive();
            return days_phrase((event_time.date_naive() - today).num_days());
        }
    };
    let s = if n == 1 { "" } else { "s" };
    if secs > 0 {
        format!("in {n} {unit}{s}")
    } else {
        format!("{n} {unit}{s} ago")
    }
}

fn days_phrase(days: i64) -> String {
    match days {
        1 => "tomorrow".to_string(),
        -1 => "yesterday".to_string(),
        d if d < 0 => format!("{} days ago", -d),
        d => format!("in {d} days"),
    }
}

/// True when the event starts within
/// `threshold_secs` of `now` (or has already
/// started but not yet ended at +threshold_secs).
/// The tool uses this to flag events the agent
/// should treat as "very soon."
pub fn is_imminent(event_iso8601: &str, now: DateTime<Utc>, threshold_secs: i64) -> bool {
    // An all-day event has no starting moment, so it never is.
    let Ok(event_time) = DateTime::parse_from_rfc3339(event_iso8601) else {
        return false;
    };
    let delta_secs = event_time.signed_duration_since(now).num_seconds();
    // Event in the future within threshold_secs:
    // 0 <= delta <= threshold.
    // Event recently started (negative delta) but
    // within threshold of now: -threshold <= delta < 0.
    delta_secs >= -threshold_secs && delta_secs <= threshold_secs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now_fixed() -> DateTime<Utc> {
        // Deterministic "current time" for every
        // test that doesn't need a specific value.
        Utc.with_ymd_and_hms(2026, 6, 3, 12, 0, 0).unwrap()
    }

    fn at_offset(seconds: i64) -> String {
        let dt = now_fixed() + chrono::Duration::seconds(seconds);
        dt.to_rfc3339()
    }

    #[test]
    fn relative_unparseable_input_returns_empty() {
        let got = format_relative_time("not-a-timestamp", now_fixed());
        assert_eq!(got, "");
    }

    #[test]
    fn relative_within_a_minute_reads_as_now() {
        // 30 seconds in the future.
        assert_eq!(format_relative_time(&at_offset(30), now_fixed()), "now");
        // 30 seconds in the past.
        assert_eq!(format_relative_time(&at_offset(-30), now_fixed()), "now");
        // Boundary: exactly 60s reads as "in 1 minute".
        assert_eq!(
            format_relative_time(&at_offset(60), now_fixed()),
            "in 1 minute"
        );
    }

    #[test]
    fn relative_future_minutes_phrase() {
        // 5 minutes ahead.
        assert_eq!(
            format_relative_time(&at_offset(5 * 60), now_fixed()),
            "in 5 minutes"
        );
        // 59 minutes ahead — still minutes.
        assert_eq!(
            format_relative_time(&at_offset(59 * 60), now_fixed()),
            "in 59 minutes"
        );
    }

    #[test]
    fn relative_future_hours_phrase() {
        // 2 hours ahead.
        assert_eq!(
            format_relative_time(&at_offset(2 * 3600), now_fixed()),
            "in 2 hours"
        );
        // 23 hours ahead — still hours.
        assert_eq!(
            format_relative_time(&at_offset(23 * 3600), now_fixed()),
            "in 23 hours"
        );
    }

    #[test]
    fn relative_future_tomorrow_window() {
        // 25 hours ahead reads as "tomorrow".
        assert_eq!(
            format_relative_time(&at_offset(25 * 3600), now_fixed()),
            "tomorrow"
        );
        // 47 hours ahead is 11:00 on the day after tomorrow.
        assert_eq!(
            format_relative_time(&at_offset(47 * 3600), now_fixed()),
            "in 2 days"
        );
        // 48 hours ahead — flips to "in N days".
        assert_eq!(
            format_relative_time(&at_offset(48 * 3600), now_fixed()),
            "in 2 days"
        );
    }

    #[test]
    fn relative_future_days_phrase() {
        // 3 days ahead.
        assert_eq!(
            format_relative_time(&at_offset(3 * 86_400), now_fixed()),
            "in 3 days"
        );
        // 7 days ahead.
        assert_eq!(
            format_relative_time(&at_offset(7 * 86_400), now_fixed()),
            "in 7 days"
        );
    }

    #[test]
    fn relative_past_phrases_mirror_future() {
        // 5 minutes ago.
        assert_eq!(
            format_relative_time(&at_offset(-5 * 60), now_fixed()),
            "5 minutes ago"
        );
        // 2 hours ago.
        assert_eq!(
            format_relative_time(&at_offset(-2 * 3600), now_fixed()),
            "2 hours ago"
        );
        // 25 hours ago → "yesterday".
        assert_eq!(
            format_relative_time(&at_offset(-25 * 3600), now_fixed()),
            "yesterday"
        );
        // 3 days ago.
        assert_eq!(
            format_relative_time(&at_offset(-3 * 86_400), now_fixed()),
            "3 days ago"
        );
    }

    #[test]
    fn relative_parses_all_day_date_format() {
        // Google returns "2026-06-10" for all-day
        // events (the `date` field, not
        // `dateTime`): counted in days, not hours.
        for (day, want) in [
            ("2026-06-02", "yesterday"),
            ("2026-06-03", "today"),
            ("2026-06-04", "tomorrow"),
            ("2026-06-10", "in 7 days"),
        ] {
            assert_eq!(format_relative_time(day, now_fixed()), want, "{day}");
        }
    }

    #[test]
    fn an_all_day_event_counts_from_the_users_day() {
        // 20:00 on June 3 in Los Angeles is June 4 in UTC.
        let zone = chrono::FixedOffset::west_opt(7 * 3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 6, 3, 20, 0, 0).unwrap();
        assert_eq!(format_relative_time("2026-06-04", now), "tomorrow");
        assert_eq!(format_relative_time("2026-06-03", now), "today");
    }

    #[test]
    fn days_are_counted_in_the_events_own_zone() {
        // From 23:00, 26 hours ahead is the day after tomorrow.
        let now = Utc.with_ymd_and_hms(2026, 6, 3, 23, 0, 0).unwrap();
        assert_eq!(format_relative_time("2026-06-05T01:00:00Z", now), "in 2 days");
        assert_eq!(format_relative_time("2026-06-05T00:30:00-01:00", now), "in 2 days");
        assert_eq!(format_relative_time("2026-06-04T23:30:00-01:00", now), "tomorrow");
    }

    #[test]
    fn an_all_day_event_is_never_imminent() {
        let midnight = Utc.with_ymd_and_hms(2026, 6, 3, 0, 5, 0).unwrap();
        assert!(!is_imminent("2026-06-03", midnight, 30 * 60));
    }

    #[test]
    fn imminent_within_threshold_returns_true() {
        // 20 minutes ahead with 30-minute threshold.
        assert!(is_imminent(&at_offset(20 * 60), now_fixed(), 30 * 60));
        // 30 minutes ahead — boundary inclusive.
        assert!(is_imminent(&at_offset(30 * 60), now_fixed(), 30 * 60));
        // 5 minutes ago — recently started, still
        // within window.
        assert!(is_imminent(&at_offset(-5 * 60), now_fixed(), 30 * 60));
    }

    #[test]
    fn imminent_outside_threshold_returns_false() {
        // 31 minutes ahead — just outside.
        assert!(!is_imminent(&at_offset(31 * 60), now_fixed(), 30 * 60));
        // 31 minutes ago — also outside.
        assert!(!is_imminent(&at_offset(-31 * 60), now_fixed(), 30 * 60));
    }

    #[test]
    fn imminent_unparseable_returns_false() {
        assert!(!is_imminent("garbage", now_fixed(), 30 * 60));
    }
}

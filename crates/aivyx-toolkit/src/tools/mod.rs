//! Tool-trait implementations registered by the IPC harness.
//!
//! Phase 125 — Chapter G #1. Each tool implements
//! [`aivyx_core::Tool`] so it can be served by the multi-tool
//! IPC harness (see [`crate::harness`]).
//!
//! ## Module layout
//!
//! - [`web_search`] — Task 3: `web.search` (Brave Search API,
//!   `web.search` scope).
//! - [`tasks`] — Task 4: `task.create / list / complete /
//!   delete` (`task.read` + `task.write` scopes).
//! - [`health_check`] — Task 6: `health.check.add / list /
//!   recent_changes` (`health.read` + `health.write` scopes;
//!   wraps Task 5's polling-loop substrate).
//! - [`calc`] — Chapter Abacus (AB.1): `calc.eval`, a
//!   pure-compute arithmetic evaluator (`calc.eval` scope,
//!   SemiTrusted-reachable — no I/O, no data).
//! - [`convert`] — Chapter Abacus (AB.2): `convert.units` +
//!   `convert.time`, pure-compute unit + timezone conversion
//!   (both gated by the `convert.units` group scope,
//!   SemiTrusted-reachable).
//! - [`date`] — Chapter Abacus (AB.3): `date.diff` + `date.add`,
//!   calendar-correct date arithmetic (both gated by the
//!   `date.compute` group scope, SemiTrusted-reachable; a missing
//!   date defaults to now — the pack's one clock dependence).

pub mod budget;
pub mod calc;
pub mod convert;
pub mod date;
pub mod health_check;
pub mod tasks;
pub mod web_search;

pub use budget::{
    BudgetCategoriesTool, BudgetDelete, BudgetListTool, BudgetRecord, BudgetSummaryTool,
    BudgetTrendTool, BudgetUpdate,
};
pub use calc::CalcEval;
pub use convert::{ConvertTime, ConvertUnits};
pub use date::{DateAdd, DateDiff};
pub use health_check::{
    HealthCheckAdd, HealthCheckList, HealthCheckRecentChanges, HealthCheckRemove,
};
pub use tasks::{TaskComplete, TaskCreate, TaskDelete, TaskList};
pub use web_search::WebSearch;

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde_json::Value;

/// `field` as a whole number, if it is there. Models write `10.0` too.
pub(crate) fn whole_number(input: &Value, field: &str) -> Result<Option<u64>, String> {
    match input.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64))
            .map(Some)
            .ok_or_else(|| format!("`{field}` must be a whole number, 0 or more")),
    }
}

/// `value` without the stray digits binary fractions leave (0.1 + 0.2 is
/// 0.30000000000000004): the 15 digits it is exact to.
pub(crate) fn tidy(value: f64) -> f64 {
    if value.fract() == 0.0 {
        return value;
    }
    format!("{value:.14e}").parse().unwrap_or(value)
}

/// The moment `at` is on this computer's clock. In the hour a clock skips, the
/// one after it.
pub(crate) fn local_moment(at: NaiveDateTime) -> DateTime<Utc> {
    in_zone(&Local, at)
}

pub(crate) fn in_zone<Tz: TimeZone>(zone: &Tz, at: NaiveDateTime) -> DateTime<Utc> {
    let found = |at| zone.from_local_datetime(&at).earliest().map(|t| t.with_timezone(&Utc));
    found(at).or_else(|| found(at + chrono::Duration::hours(1))).unwrap_or_else(|| at.and_utc())
}

/// A date (`2026-06-01`), a date and time (`2026-06-01T12:00`), both on this
/// computer's clock, or a full RFC 3339 moment.
pub(crate) fn parse_moment(text: &str) -> Option<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(text) {
        return Some(at.with_timezone(&Utc));
    }
    const FORMS: &[&str] =
        &["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"];
    FORMS
        .iter()
        .find_map(|form| NaiveDateTime::parse_from_str(text, form).ok())
        .or_else(|| {
            let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
            Some(day.and_time(NaiveTime::MIN))
        })
        .map(local_moment)
}

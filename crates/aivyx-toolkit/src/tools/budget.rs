//! `budget.*` — lightweight personal spending
//! tracker.
//!
//! Phase 143 — Chapter G #2. Two tools sharing
//! the [`crate::budget_store::BudgetStore`]
//! handle through `Arc`. Two capability scopes:
//! `budget.read` for `budget.summary`;
//! `budget.write` for `budget.record`.
//!
//! Data lives at
//! `~/.aivyx-pa/tool-processes/toolkit/budget.json`
//! (0600 perms, atomic write — see
//! [`crate::budget_store`] for the storage
//! substrate).
//!
//! ## Tool surface
//!
//! - `budget.record` — `{amount, category, note?}`
//!   → `{id, amount, category, note, recorded_at}`.
//! - `budget.summary` — `{period?, since?, until?}`
//!   → `{period, since, until, total, entry_count,
//!   by_category: [{category, total, count}]}`.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{
    AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification,
};

use crate::budget_store::{
    month_start, suggest_category, BudgetEntry, BudgetStore, BudgetStoreError,
};

// =====================================================================
// budget.record
// =====================================================================

pub struct BudgetRecord {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetRecord {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: record_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetRecord {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.record"
    }
    fn description(&self) -> &str {
        "Record a budget entry. Input: \
         `{amount: number (required; positive = \
         expense, negative = income/refund), \
         category: string (required; free-text — \
         \"food\", \"transport\", \"rent\"), \
         note: string (optional), date: string \
         (optional, default now — \"2026-06-01\" for \
         an earlier day)}`. Returns \
         `{id, amount, category, note, \
         recorded_at}`. Scope: `budget.write`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.write").expect(
            "budget.write must parse — it is in KNOWN_BASES from Phase 143",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_record_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.record: {reason}"),
                });
            }
        };
        // Phase 150 — compute category suggestion
        // against the pre-record known list. This
        // happens BEFORE the record call so the
        // operator's chosen category is matched
        // against the existing categories (not
        // self-matched after insertion).
        let known = self.store.known_categories().await;
        let category_suggestion = suggest_category(&parsed.category, &known);
        let entry = match self
            .store
            .record_at(
                parsed.amount,
                parsed.category,
                parsed.note,
                parsed.date.unwrap_or_else(Utc::now),
            )
            .await
        {
            Ok(e) => e,
            Err(e) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.record: {e}"),
                });
            }
        };
        ToolOutcome::Completed {
            output: json!({
                "id": entry.id,
                "amount": entry.amount,
                "category": entry.category,
                "note": entry.note,
                "recorded_at": entry.recorded_at.to_rfc3339(),
                "category_suggestion": category_suggestion,
            }),
            verified: Verification::Verified,
        }
    }
}

fn record_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "amount": { "type": "number", "description": "Positive = expense, negative = income/refund" },
            "category": { "type": "string", "description": "Free-text category (food, transport, etc.)" },
            "note": { "type": "string", "description": "Optional context" },
            "date": { "type": "string", "description": "When it was, if not now: `2026-06-01`, `2026-06-01T12:00` (local time) or RFC 3339" }
        },
        "required": ["amount", "category"],
        "additionalProperties": false
    })
}

#[derive(Debug)]
struct RecordInput {
    amount: f64,
    category: String,
    note: Option<String>,
    date: Option<DateTime<Utc>>,
}

/// The entry's day, when one was given.
fn optional_date(input: &Value) -> Result<Option<DateTime<Utc>>, String> {
    match input.get("date") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(v) => v.as_str().and_then(super::parse_moment).map(Some).ok_or_else(|| {
            format!("`date` must look like `2026-06-01`, `2026-06-01T12:00` or RFC 3339, not {v}")
        }),
    }
}

fn parse_record_input(input: &Value) -> Result<RecordInput, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let amount = obj
        .get("amount")
        .ok_or_else(|| "`amount` is required".to_string())?
        .as_f64()
        .ok_or_else(|| "`amount` must be a number".to_string())?;
    let category = obj
        .get("category")
        .ok_or_else(|| "`category` is required".to_string())?
        .as_str()
        .ok_or_else(|| "`category` must be a string".to_string())?
        .to_string();
    let note = match obj.get("note") {
        None => None,
        Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| "`note` must be a string".to_string())?
                .to_string(),
        ),
    };
    Ok(RecordInput {
        amount,
        category,
        note,
        date: optional_date(input)?,
    })
}

// =====================================================================
// budget.summary
// =====================================================================

pub struct BudgetSummaryTool {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetSummaryTool {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: summary_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetSummaryTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.summary"
    }
    fn description(&self) -> &str {
        "Aggregate budget entries over a period. \
         Input: `{period: \"today\" | \"this_week\" | \
         \"this_month\" | \"this_year\" | \
         \"all_time\" (default \"this_week\"), \
         since: string (optional, date or RFC 3339 — \
         overrides period lower bound), until: \
         string (optional, date or RFC 3339 — overrides \
         period upper bound)}`. Period definitions \
         are calendar-based (this_week = current \
         ISO week Mon-Sun; this_month = current \
         calendar month). For rolling windows \
         (\"last 7 days\"), pass explicit since/ \
         until. Returns `{period, since, until, \
         total, entry_count, by_category: \
         [{category, total, count}]}` sorted \
         descending by total. Scope: `budget.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.read")
            .expect("budget.read must parse — it is in KNOWN_BASES from Phase 143")
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_summary_input(&input, Local::now()) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.summary: {reason}"),
                });
            }
        };
        let summary = self.store.summary(parsed.since, parsed.until).await;
        let by_category: Vec<Value> = summary
            .by_category
            .iter()
            .map(|c| {
                json!({
                    "category": c.category,
                    "total": c.total,
                    "count": c.count,
                })
            })
            .collect();
        ToolOutcome::Completed {
            output: json!({
                "period": parsed.period_label,
                "since": parsed.since.with_timezone(&Local).to_rfc3339(),
                "until": parsed.until.with_timezone(&Local).to_rfc3339(),
                "total": summary.total,
                "entry_count": summary.entry_count,
                "by_category": by_category,
            }),
            verified: Verification::NotApplicable,
        }
    }
}

fn summary_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "period": {
                "type": "string",
                "enum": ["today", "this_week", "this_month", "this_year", "all_time"],
                "description": "Calendar-based window (default this_week)"
            },
            "since": { "type": "string", "description": "Lower bound (inclusive), a date or RFC 3339 — overrides period" },
            "until": { "type": "string", "description": "Upper bound (exclusive), a date or RFC 3339 — overrides period" }
        },
        "additionalProperties": false
    })
}

#[derive(Debug)]
struct SummaryInput {
    period_label: String,
    since: DateTime<Utc>,
    until: DateTime<Utc>,
}

/// Parameterized `now` so tests can pin deterministic
/// windows.
fn parse_summary_input<Tz: TimeZone>(
    input: &Value,
    now: DateTime<Tz>,
) -> Result<SummaryInput, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let period = match obj.get("period") {
        None => "this_week".to_string(),
        Some(v) => v
            .as_str()
            .ok_or_else(|| "`period` must be a string".to_string())?
            .to_string(),
    };
    let (mut since, mut until) = period_window(&period, now)?;

    if let Some(v) = obj.get("since") {
        let s = v
            .as_str()
            .ok_or_else(|| "`since` must be an RFC 3339 string".to_string())?;
        since = super::parse_moment(s)
            .ok_or_else(|| format!("`since` isn't a date: {s:?}"))?;
    }
    if let Some(v) = obj.get("until") {
        let s = v
            .as_str()
            .ok_or_else(|| "`until` must be an RFC 3339 string".to_string())?;
        until = super::parse_moment(s)
            .ok_or_else(|| format!("`until` isn't a date: {s:?}"))?;
    }
    if since >= until {
        return Err("`since` must be earlier than `until`".to_string());
    }
    Ok(SummaryInput {
        period_label: period,
        since,
        until,
    })
}

/// Map a period label to a (since, until) window
/// anchored on `now`. Pure substrate.
fn period_window<Tz: TimeZone>(
    period: &str,
    now: DateTime<Tz>,
) -> Result<(DateTime<Utc>, DateTime<Utc>), String> {
    // On the clock `now` is on: the operator's days start at their midnight.
    let zone = now.timezone();
    let today = now.date_naive();
    let start_of = |day: NaiveDate| super::in_zone(&zone, day.and_time(NaiveTime::MIN));
    match period {
        "today" => Ok((start_of(today), start_of(today + Duration::days(1)))),
        "this_week" => {
            let monday = today - Duration::days(today.weekday().num_days_from_monday().into());
            Ok((start_of(monday), start_of(monday + Duration::days(7))))
        }
        "this_month" => {
            let (year, month) = (today.year(), today.month());
            let (next_year, next_month) =
                if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            Ok((month_start(&zone, year, month), month_start(&zone, next_year, next_month)))
        }
        "this_year" => {
            let year = today.year();
            Ok((month_start(&zone, year, 1), month_start(&zone, year + 1, 1)))
        }
        "all_time" => Ok((DateTime::UNIX_EPOCH, month_start(&Utc, 3000, 1))),
        other => Err(format!("unknown period {other:?}")),
    }
}

/// How many entries `budget.list` gives, unless asked for another number, and
/// at most.
const DEFAULT_ENTRIES: u64 = 50;
const MAX_ENTRIES: u64 = 500;

/// `budget.list` — the entries themselves, with the ids that `budget.update`
/// and `budget.delete` need.
pub struct BudgetListTool {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetListTool {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        let mut schema = summary_schema();
        schema["properties"]["period"]["description"] =
            "Calendar-based window (default this_month)".into();
        schema["properties"]["category"] =
            json!({ "type": "string", "description": "Only entries in this category" });
        schema["properties"]["limit"] = json!({
            "type": "integer", "minimum": 1, "maximum": MAX_ENTRIES, "default": DEFAULT_ENTRIES,
        });
        Self { id: ToolId::new(), schema, store }
    }

    async fn list(&self, mut input: Value) -> Result<Value, String> {
        if let Some(fields) = input.as_object_mut()
            && fields.get("period").is_none_or(Value::is_null)
        {
            fields.insert("period".into(), "this_month".into());
        }
        let window = parse_summary_input(&input, Local::now())?;
        let limit = super::whole_number(&input, "limit")?.unwrap_or(DEFAULT_ENTRIES);
        let limit = limit.clamp(1, MAX_ENTRIES) as usize;
        let category = match input.get("category") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().ok_or("`category` must be a string")?.trim()),
        };
        let found = self
            .store
            .list(window.since, window.until, category.filter(|c| !c.is_empty()))
            .await;
        Ok(json!({
            "entries": found.iter().take(limit).map(shape_entry).collect::<Vec<_>>(),
            "entry_count": found.len(),
        }))
    }
}

fn shape_entry(entry: &BudgetEntry) -> Value {
    json!({
        "id": entry.id,
        "amount": entry.amount,
        "category": entry.category,
        "note": entry.note,
        "recorded_at": entry.recorded_at.with_timezone(&Local).to_rfc3339(),
    })
}

#[async_trait]
impl Tool for BudgetListTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.list"
    }
    fn description(&self) -> &str {
        "List budget entries, newest first, with the ids that \
         budget.update and budget.delete need. Input: `{period, since, \
         until: as in budget.summary (default \"this_month\"), category: \
         string (optional), limit: integer (default 50, max 500)}`. \
         Returns `{entries: [{id, amount, category, note, recorded_at}], \
         entry_count}`, where `entry_count` counts all that match. \
         Scope: `budget.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.read")
            .expect("budget.read must parse — it is in KNOWN_BASES from Phase 143")
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        match self.list(input).await {
            Ok(output) => {
                ToolOutcome::Completed { output, verified: Verification::NotApplicable }
            }
            Err(e) => ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("budget.list: {e}"),
            }),
        }
    }
}

// =====================================================================
// budget.update — Phase 144
// =====================================================================

pub struct BudgetUpdate {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetUpdate {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: update_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetUpdate {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.update"
    }
    fn description(&self) -> &str {
        "Update an existing budget entry by id. \
         Partial update: only the fields you \
         supply change. Input: `{id: string \
         (required), amount?: number, category?: \
         string, note?: string|null, date?: \
         string}`. Find the id with budget.list. For \
         `note`, JSON `null` explicitly clears \
         the note; omitting the key leaves it \
         unchanged (standard JSON-PATCH \
         semantics). Returns the updated entry. \
         Errors with NotFound if no entry has the \
         given id. Scope: `budget.write`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.write").expect(
            "budget.write must parse — it is in KNOWN_BASES from Phase 143",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_update_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.update: {reason}"),
                });
            }
        };
        // Phase 150 — compute category
        // suggestion against pre-update known
        // list if the operator supplied a new
        // category. Skipped when the category
        // field is None (operator only changed
        // amount/note).
        let category_suggestion = if let Some(ref cat) = parsed.category {
            let known = self.store.known_categories().await;
            suggest_category(cat, &known)
        } else {
            None
        };
        let result = self
            .store
            .update(&parsed.id, parsed.amount, parsed.category, parsed.note, parsed.date)
            .await;
        match result {
            Ok(entry) => ToolOutcome::Completed {
                output: json!({
                    "id": entry.id,
                    "amount": entry.amount,
                    "category": entry.category,
                    "note": entry.note,
                    "recorded_at": entry.recorded_at.to_rfc3339(),
                    "category_suggestion": category_suggestion,
                }),
                verified: Verification::Verified,
            },
            Err(BudgetStoreError::NotFound(id)) => ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("budget.update: no entry with id {id:?}"),
            }),
            Err(e) => ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("budget.update: {e}"),
            }),
        }
    }
}

fn update_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "amount": { "type": "number" },
            "category": { "type": "string" },
            "note": { "type": ["string", "null"], "description": "Null explicitly clears; absent key leaves unchanged" },
            "date": { "type": "string", "description": "Move it to another day: `2026-06-01`, `2026-06-01T12:00` (local time) or RFC 3339" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

#[derive(Debug)]
struct UpdateInput {
    id: String,
    amount: Option<f64>,
    category: Option<String>,
    note: Option<Option<String>>,
    date: Option<DateTime<Utc>>,
}

fn parse_update_input(input: &Value) -> Result<UpdateInput, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let id = obj
        .get("id")
        .ok_or_else(|| "`id` is required".to_string())?
        .as_str()
        .ok_or_else(|| "`id` must be a string".to_string())?
        .to_string();
    if id.is_empty() {
        return Err("`id` must not be empty".to_string());
    }
    let amount = match obj.get("amount") {
        None => None,
        Some(v) => Some(
            v.as_f64()
                .ok_or_else(|| "`amount` must be a number".to_string())?,
        ),
    };
    let category = match obj.get("category") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| "`category` must be a string".to_string())?
                .to_string(),
        ),
    };
    // Phase 144 — JSON null vs absent-key
    // distinguished here. Absent → leave alone
    // (Option::None on the outer); null →
    // explicit clear (Some(None) on the outer);
    // string → Some(Some(s)) on the outer.
    let note = if obj.contains_key("note") {
        let v = obj.get("note").expect("contains_key just succeeded");
        if v.is_null() {
            Some(None)
        } else {
            Some(Some(
                v.as_str()
                    .ok_or_else(|| {
                        "`note` must be a string or null".to_string()
                    })?
                    .to_string(),
            ))
        }
    } else {
        None
    };
    Ok(UpdateInput {
        id,
        amount,
        category,
        note,
        date: optional_date(input)?,
    })
}

// =====================================================================
// budget.delete — Phase 144
// =====================================================================

pub struct BudgetDelete {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetDelete {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: delete_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetDelete {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.delete"
    }
    fn description(&self) -> &str {
        "Delete a budget entry by id (find it with \
         budget.list). Idempotent — \
         deleting a missing id succeeds with \
         `was_already_deleted: true` rather than \
         erroring. Same posture as \
         `calendar.delete_event`. Input: \
         `{id: string}`. Returns `{id, \
         was_already_deleted}`. Scope: \
         `budget.write`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.write").expect(
            "budget.write must parse — it is in KNOWN_BASES from Phase 143",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let id = match parse_delete_input(&input) {
            Ok(id) => id,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.delete: {reason}"),
                });
            }
        };
        match self.store.delete(&id).await {
            Ok(outcome) => ToolOutcome::Completed {
                output: json!({
                    "id": outcome.id,
                    "was_already_deleted": outcome.was_already_deleted,
                }),
                verified: Verification::Verified,
            },
            Err(e) => ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail: format!("budget.delete: {e}"),
            }),
        }
    }
}

fn delete_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" }
        },
        "required": ["id"],
        "additionalProperties": false
    })
}

fn parse_delete_input(input: &Value) -> Result<String, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let id = obj
        .get("id")
        .ok_or_else(|| "`id` is required".to_string())?
        .as_str()
        .ok_or_else(|| "`id` must be a string".to_string())?
        .to_string();
    if id.is_empty() {
        return Err("`id` must not be empty".to_string());
    }
    Ok(id)
}

// =====================================================================
// budget.trend — Phase 149
// =====================================================================

const DEFAULT_MONTHS_BACK: u32 = 6;
const MAX_MONTHS_BACK: u32 = 36;

pub struct BudgetTrendTool {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetTrendTool {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: trend_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetTrendTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.trend"
    }
    fn description(&self) -> &str {
        "Month-over-month trend of budget \
         entries. Input: `{months_back?: \
         integer (default 6, capped at 36), \
         category?: string (optional — when \
         supplied, only entries with this \
         category are counted)}`. Returns \
         `{months: [{month, total, entry_count, \
         delta_vs_prior, pct_change_vs_prior}], \
         category, months_back}` where months \
         is ordered oldest-first. \
         `delta_vs_prior` and \
         `pct_change_vs_prior` are null for the \
         first month (no prior to compare) AND \
         when the prior month's total was zero \
         (clean null rather than infinity). \
         Calendar months — `months_back: 6` \
         from June means Jan-June, not last 180 \
         days. Scope: `budget.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.read")
            .expect("budget.read must parse — it is in KNOWN_BASES from Phase 143")
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_trend_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("budget.trend: {reason}"),
                });
            }
        };
        let now = Local::now();
        let trend = self
            .store
            .trend(now, parsed.months_back, parsed.category.as_deref())
            .await;
        let months: Vec<Value> = trend
            .months
            .iter()
            .map(|m| {
                json!({
                    "month": m.month,
                    "total": m.total,
                    "entry_count": m.entry_count,
                    "delta_vs_prior": m.delta_vs_prior,
                    "pct_change_vs_prior": m.pct_change_vs_prior,
                })
            })
            .collect();
        ToolOutcome::Completed {
            output: json!({
                "months": months,
                "category": trend.category,
                "months_back": parsed.months_back,
            }),
            verified: Verification::NotApplicable,
        }
    }
}

fn trend_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "months_back": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_MONTHS_BACK,
                "description": "Number of calendar-month buckets to return ending with the current month. Default 6, capped at 36."
            },
            "category": {
                "type": "string",
                "description": "Optional category filter — when supplied, only entries with this category are counted in each bucket."
            }
        },
        "additionalProperties": false
    })
}

#[derive(Debug)]
struct TrendInput {
    months_back: u32,
    category: Option<String>,
}

fn parse_trend_input(input: &Value) -> Result<TrendInput, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let months_back =
        super::whole_number(input, "months_back")?.unwrap_or(DEFAULT_MONTHS_BACK.into());
    if months_back == 0 {
        return Err("`months_back` must be >= 1".to_string());
    }
    let months_back = months_back.min(MAX_MONTHS_BACK.into()) as u32;
    let category = match obj.get("category") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| "`category` must be a string".to_string())?
                .trim()
                .to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }
    };
    Ok(TrendInput {
        months_back,
        category,
    })
}

// =====================================================================
// budget.categories — Phase 150
// =====================================================================

pub struct BudgetCategoriesTool {
    id: ToolId,
    schema: Value,
    store: Arc<BudgetStore>,
}

impl BudgetCategoriesTool {
    pub fn new(store: Arc<BudgetStore>) -> Self {
        Self {
            id: ToolId::new(),
            schema: categories_schema(),
            store,
        }
    }
}

#[async_trait]
impl Tool for BudgetCategoriesTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "budget.categories"
    }
    fn description(&self) -> &str {
        "List every unique category present in \
         the budget store, sorted ascending. \
         Takes no arguments. Returns \
         `{categories: [string]}`. New entries \
         (recorded via `budget.record` from \
         Phase 150 onward) are case-folded and \
         trimmed at record time, so the typical \
         list is canonical lowercase. Legacy \
         entries (recorded pre-Phase 150) may \
         surface non-normalized variants — the \
         operator can `budget.update` them to \
         canonicalize. The agent uses this list \
         to answer \"what categories have I \
         used\" and to confirm category names \
         before recording an entry whose category \
         is unfamiliar. Scope: `budget.read`."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("budget.read")
            .expect("budget.read must parse — it is in KNOWN_BASES from Phase 143")
    }

    async fn execute(&self, _input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let categories = self.store.known_categories().await;
        ToolOutcome::Completed {
            output: json!({ "categories": categories }),
            verified: Verification::NotApplicable,
        }
    }
}

fn categories_schema() -> Value {
    json!({
        "type": "object",
        "properties": {},
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn record_input_minimum_fields() {
        let parsed = parse_record_input(&json!({
            "amount": 12.50,
            "category": "food",
        }))
        .unwrap();
        assert_eq!(parsed.amount, 12.50);
        assert_eq!(parsed.category, "food");
        assert!(parsed.note.is_none());
    }

    #[test]
    fn record_input_with_note() {
        let parsed = parse_record_input(&json!({
            "amount": 4.75,
            "category": "coffee",
            "note": "morning",
        }))
        .unwrap();
        assert_eq!(parsed.note, Some("morning".to_string()));
    }

    #[test]
    fn record_input_rejects_missing_amount() {
        let err = parse_record_input(&json!({ "category": "food" })).unwrap_err();
        assert!(err.contains("`amount`"), "{err}");
    }

    #[test]
    fn record_input_rejects_non_number_amount() {
        let err =
            parse_record_input(&json!({ "amount": "five", "category": "food" }))
                .unwrap_err();
        assert!(err.contains("must be a number"), "{err}");
    }

    #[test]
    fn summary_default_period_is_this_week() {
        // 2026-06-03 is a Wednesday — ISO week
        // starts 2026-06-01 Mon; next 2026-06-08.
        let now = ts("2026-06-03T12:00:00Z");
        let parsed = parse_summary_input(&json!({}), now).unwrap();
        assert_eq!(parsed.period_label, "this_week");
        assert_eq!(parsed.since, ts("2026-06-01T00:00:00Z"));
        assert_eq!(parsed.until, ts("2026-06-08T00:00:00Z"));
    }

    #[test]
    fn periods_start_at_the_operators_midnight() {
        // 7 in the morning of 1 July in Perth, still 30 June in UTC.
        let perth = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        let now = perth.with_ymd_and_hms(2026, 7, 1, 7, 0, 0).unwrap();
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        for (period, since, until) in [
            ("today", "2026-06-30T16:00:00Z", "2026-07-01T16:00:00Z"),
            ("this_week", "2026-06-28T16:00:00Z", "2026-07-05T16:00:00Z"),
            ("this_month", "2026-06-30T16:00:00Z", "2026-07-31T16:00:00Z"),
            ("this_year", "2025-12-31T16:00:00Z", "2026-12-31T16:00:00Z"),
        ] {
            assert_eq!(period_window(period, now).unwrap(), (at(since), at(until)), "{period}");
        }
    }

    #[test]
    fn summary_today_window() {
        let now = ts("2026-06-03T15:30:00Z");
        let parsed = parse_summary_input(&json!({"period": "today"}), now).unwrap();
        assert_eq!(parsed.since, ts("2026-06-03T00:00:00Z"));
        assert_eq!(parsed.until, ts("2026-06-04T00:00:00Z"));
    }

    #[test]
    fn summary_this_month_window() {
        let now = ts("2026-06-15T08:00:00Z");
        let parsed =
            parse_summary_input(&json!({"period": "this_month"}), now).unwrap();
        assert_eq!(parsed.since, ts("2026-06-01T00:00:00Z"));
        assert_eq!(parsed.until, ts("2026-07-01T00:00:00Z"));
    }

    #[test]
    fn summary_this_month_december_handles_year_rollover() {
        let now = ts("2026-12-15T08:00:00Z");
        let parsed =
            parse_summary_input(&json!({"period": "this_month"}), now).unwrap();
        assert_eq!(parsed.since, ts("2026-12-01T00:00:00Z"));
        assert_eq!(parsed.until, ts("2027-01-01T00:00:00Z"));
    }

    #[test]
    fn summary_this_year_window() {
        let now = ts("2026-06-15T08:00:00Z");
        let parsed = parse_summary_input(&json!({"period": "this_year"}), now).unwrap();
        assert_eq!(parsed.since, ts("2026-01-01T00:00:00Z"));
        assert_eq!(parsed.until, ts("2027-01-01T00:00:00Z"));
    }

    #[test]
    fn summary_explicit_since_until_override_period() {
        let now = ts("2026-06-03T12:00:00Z");
        let parsed = parse_summary_input(
            &json!({
                "period": "this_week",
                "since": "2026-05-01T00:00:00Z",
                "until": "2026-05-31T23:59:59Z",
            }),
            now,
        )
        .unwrap();
        // Period label preserved, but actual since/
        // until come from explicit overrides.
        assert_eq!(parsed.period_label, "this_week");
        assert_eq!(parsed.since, ts("2026-05-01T00:00:00Z"));
        assert_eq!(parsed.until, ts("2026-05-31T23:59:59Z"));
    }

    #[test]
    fn summary_inverted_window_rejected() {
        let now = ts("2026-06-03T12:00:00Z");
        let err = parse_summary_input(
            &json!({
                "since": "2026-06-04T00:00:00Z",
                "until": "2026-06-03T00:00:00Z",
            }),
            now,
        )
        .unwrap_err();
        assert!(err.contains("earlier than"), "{err}");
    }

    #[test]
    fn summary_unknown_period_rejected() {
        let now = ts("2026-06-03T12:00:00Z");
        let err = parse_summary_input(&json!({"period": "last_week"}), now).unwrap_err();
        assert!(err.contains("unknown period"), "{err}");
    }

    // ---- Phase 144 — update + delete input parsing ----

    #[test]
    fn update_input_id_only_leaves_all_fields_unchanged() {
        let parsed = parse_update_input(&json!({ "id": "abc" })).unwrap();
        assert_eq!(parsed.id, "abc");
        assert!(parsed.amount.is_none());
        assert!(parsed.category.is_none());
        assert!(parsed.note.is_none());
    }

    #[test]
    fn update_input_amount_and_category_replace() {
        let parsed = parse_update_input(&json!({
            "id": "abc",
            "amount": 7.50,
            "category": "transport",
        }))
        .unwrap();
        assert_eq!(parsed.amount, Some(7.50));
        assert_eq!(parsed.category, Some("transport".to_string()));
        // note absent → leave unchanged.
        assert!(parsed.note.is_none());
    }

    #[test]
    fn update_input_note_string_means_replace() {
        let parsed = parse_update_input(&json!({
            "id": "abc",
            "note": "new note",
        }))
        .unwrap();
        // Some(Some("new note")) — "explicit
        // replace".
        assert_eq!(parsed.note, Some(Some("new note".to_string())));
    }

    #[test]
    fn update_input_note_null_means_explicit_clear() {
        let parsed = parse_update_input(&json!({
            "id": "abc",
            "note": null,
        }))
        .unwrap();
        // Some(None) — "explicit clear".
        assert_eq!(parsed.note, Some(None));
    }

    #[test]
    fn update_input_missing_id_rejected() {
        let err = parse_update_input(&json!({ "amount": 5.0 })).unwrap_err();
        assert!(err.contains("`id`"), "{err}");
    }

    #[test]
    fn update_input_empty_id_rejected() {
        let err = parse_update_input(&json!({ "id": "" })).unwrap_err();
        assert!(err.contains("must not be empty"), "{err}");
    }

    #[test]
    fn delete_input_simple_id() {
        let id = parse_delete_input(&json!({ "id": "abc-123" })).unwrap();
        assert_eq!(id, "abc-123");
    }

    #[test]
    fn delete_input_missing_id_rejected() {
        let err = parse_delete_input(&json!({})).unwrap_err();
        assert!(err.contains("`id`"), "{err}");
    }

    // ---- Phase 149 — trend input parsing ----

    #[test]
    fn trend_input_defaults_to_six_months_no_category() {
        let p = parse_trend_input(&json!({})).unwrap();
        assert_eq!(p.months_back, 6);
        assert!(p.category.is_none());
    }

    #[test]
    fn trend_input_explicit_months_back_honored() {
        let p = parse_trend_input(&json!({"months_back": 12})).unwrap();
        assert_eq!(p.months_back, 12);
    }

    #[test]
    fn trend_input_clamps_months_back_at_36() {
        let p = parse_trend_input(&json!({"months_back": 9999})).unwrap();
        assert_eq!(p.months_back, 36);
    }

    #[test]
    fn trend_input_rejects_zero_months_back() {
        let err = parse_trend_input(&json!({"months_back": 0})).unwrap_err();
        assert!(err.contains(">= 1"), "{err}");
    }

    #[test]
    fn trend_input_category_filter_extracted() {
        let p = parse_trend_input(&json!({"category": "food"})).unwrap();
        assert_eq!(p.category.as_deref(), Some("food"));
    }

    #[test]
    fn trend_input_empty_category_string_is_none() {
        let p = parse_trend_input(&json!({"category": "  "})).unwrap();
        assert!(p.category.is_none());
    }

    #[test]
    fn trend_input_null_category_is_none() {
        let p = parse_trend_input(&json!({"category": null})).unwrap();
        assert!(p.category.is_none());
    }
}

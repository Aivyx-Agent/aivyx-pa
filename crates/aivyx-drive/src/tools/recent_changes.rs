//! `drive.recent_changes` — files visible to the
//! operator that were modified in the last N
//! hours.
//!
//! Phase 145 — sibling to
//! [`super::recent_files`]. Where `recent_files`
//! filters to `'me' in owners` (the cognitive
//! shape "what did *I* work on"), this tool
//! drops the owner filter so collaborator edits,
//! shared docs, and incoming uploads all
//! surface. The cognitive shape is "what changed
//! in my Drive."
//!
//! ## API call
//!
//! Single GET to `/files` with a composed `q`:
//!
//! ```text
//! modifiedTime > '<now - window_hours>'
//! ```
//!
//! `trashed = false` is prepended unless the
//! operator explicitly sets `include_trashed:
//! true`. Results are ordered by `modifiedTime
//! desc` so the most-recent change appears
//! first.
//!
//! ## Output shape
//!
//! Same `file_summary` shape `drive.search` and
//! `drive.recent_files` return; the agent reads
//! `owner_email` to distinguish "this is mine"
//! from "this is from someone else" without
//! requiring a second `drive.get_metadata`
//! lookup.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::drive_client::SharedDriveClient;
use crate::tools::search::{build_q_string, file_summary};

const MAX_RESULTS_CAP: u64 = 100;
const DEFAULT_MAX_RESULTS: u64 = 25;
const DEFAULT_WINDOW_HOURS: u64 = 24;
const MAX_WINDOW_HOURS: u64 = 24 * 30; // 30 days

const FILES_LIST_FIELDS: &str =
    "files(id,name,mimeType,size,modifiedTime,owners(emailAddress),parents),nextPageToken";

pub struct DriveRecentChanges {
    id: ToolId,
    schema: Value,
    client: SharedDriveClient,
}

impl DriveRecentChanges {
    pub fn new(client: SharedDriveClient) -> Self {
        Self {
            id: ToolId::new(),
            schema: input_schema(),
            client,
        }
    }
}

#[async_trait]
impl Tool for DriveRecentChanges {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "drive.recent_changes"
    }

    // Chapter Picket follow-up (Finding 3) — a list of recently
    // changed files' externally authored names/metadata.
    fn output_is_untrusted(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "List Google Drive files visible to the \
         operator that were modified within the \
         last N hours, across every owner — \
         collaborator edits, shared docs, \
         incoming uploads. Input is a JSON \
         object with optional `window_hours` \
         (default 24, capped at 720 = 30 days), \
         `max_results` (default 25, capped at \
         100), `include_trashed` (default \
         false), and `parent_folder_id` \
         (optional — when supplied, scopes \
         results to direct children of that \
         folder only; not recursive). Returns \
         `{files: [...], more_files, \
         folders_left_out, window_hours}` (`more_files`: \
         there are more than `max_results`; \
         `folders_left_out`: a recursive search \
         stopped before the last folder) sorted by modifiedTime \
         descending. Read `owner_email` on each \
         entry to distinguish operator-owned \
         from collaborator-edited files. For \
         operator-owned files only, use \
         `drive.recent_files`."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn required_scope(&self, _input: &Value) -> Scope {
        Scope::parse("drive.read").expect(
            "drive.read must parse — it is in KNOWN_BASES from Phase 129",
        )
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let parsed = match parse_input(&input) {
            Ok(p) => p,
            Err(reason) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("drive.recent_changes: {reason}"),
                });
            }
        };

        let now = Utc::now();
        // Phase 153 — compose parent clause; see
        // recent_files.rs for the matching shape.
        let mut folders_left_out = false;
        let parent_clause: Option<String> = match (
            parsed.parent_folder_id.as_deref(),
            parsed.recursive,
        ) {
            (None, _) => None,
            (Some(pf), false) => {
                Some(super::compose_recursive_parent_clause(&[pf.to_string()]))
            }
            (Some(pf), true) => {
                let max_depth = parsed
                    .recursive_max_depth
                    .unwrap_or(super::RECURSIVE_MAX_DEPTH);
                let max_folders = parsed
                    .recursive_max_folders
                    .unwrap_or(super::RECURSIVE_MAX_FOLDERS);
                match super::walk_folder_tree(
                    &self.client,
                    pf,
                    max_depth,
                    max_folders,
                    parsed.drive_id.as_deref(),
                    parsed.walk_max_concurrent,
                    parsed.walk_min_concurrent,
                )
                .await
                {
                    Ok((folder_ids, cut_short)) => {
                        folders_left_out = cut_short;
                        Some(super::compose_recursive_parent_clause(&folder_ids))
                    }
                    Err(e) => {
                        return ToolOutcome::Failed(AivyxError::Tool {
                            tool: self.id,
                            detail: format!(
                                "drive.recent_changes: recursive walk from {pf:?} failed: {e}"
                            ),
                        });
                    }
                }
            }
        };
        let base_q =
            build_recent_changes_q(now, parsed.window_hours, parent_clause.as_deref());
        let q_string = build_q_string(Some(&base_q), parsed.include_trashed);
        let max_results_str = parsed.max_results.to_string();
        let mut query: Vec<(&str, String)> = vec![
            ("pageSize", max_results_str),
            ("fields", FILES_LIST_FIELDS.to_string()),
            ("orderBy", "modifiedTime desc".to_string()),
        ];
        // Phase 153 — scope to a Shared Drive
        // when drive_id is supplied. Same 4-param
        // shape recent_files uses.
        if let Some(ref drive_id) = parsed.drive_id {
            query.push(("corpora", "drive".to_string()));
            query.push(("driveId", drive_id.clone()));
        }
        if let Some(ref q) = q_string {
            query.push(("q", q.clone()));
        }

        let body: Value = match self.client.get_json("/files", &query).await {
            Ok(v) => v,
            Err(e) => {
                return ToolOutcome::Failed(AivyxError::Tool {
                    tool: self.id,
                    detail: format!("drive.recent_changes: API call failed: {e}"),
                });
            }
        };

        let files: Vec<Value> = body
            .get("files")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().map(file_summary).collect())
            .unwrap_or_default();

        ToolOutcome::Completed {
            output: json!({
                "files": files,
                // Not the page token: the time window moves with every
                // call, so Google would not take it.
                "more_files": body["nextPageToken"].is_string(),
                "folders_left_out": folders_left_out,
                "window_hours": parsed.window_hours,
            }),
            verified: Verification::NotApplicable,
        }
    }
}

/// Compose the `q` clause for any-files-modified-
/// recently. Pure substrate — `now` is
/// parameterized so unit tests can pin a
/// deterministic timestamp and assert the exact
/// string.
///
/// Phase 148 — optional `parent_clause` appends
/// scope filtering. Phase 153 widens the
/// signature to accept a pre-composed clause
/// string so both single-folder and recursive
/// (`'<id>' in parents or ...`) shapes go through
/// the same path.
pub(crate) fn build_recent_changes_q(
    now: DateTime<Utc>,
    window_hours: u64,
    parent_clause: Option<&str>,
) -> String {
    let since = now - chrono::Duration::hours(window_hours as i64);
    let mut q = format!("modifiedTime > '{}'", since.to_rfc3339());
    if let Some(clause) = parent_clause {
        q.push_str(&format!(" and ({})", clause));
    }
    q
}

fn input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "window_hours": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_WINDOW_HOURS,
                "description": "Hours into the past to scan (default 24, max 720)"
            },
            "max_results": {
                "type": "integer",
                "minimum": 1,
                "maximum": MAX_RESULTS_CAP,
                "description": "Cap on files returned (default 25, max 100)"
            },
            "include_trashed": {
                "type": "boolean",
                "description": "Include files in Trash (default false)"
            },
            "parent_folder_id": {
                "type": "string",
                "description": "Scope results to direct children of this folder (not recursive unless `recursive: true`)"
            },
            "recursive": {
                "type": "boolean",
                "description": "Phase 153 — when true and parent_folder_id is set, walks the folder tree (max_depth 5, max_folders 100) and matches files anywhere under the root. Default false."
            },
            "drive_id": {
                "type": "string",
                "description": "Phase 153 — scope results to a specific Shared Drive (Team Drive). Pair with `drive.list_drives` to discover IDs. Composable with parent_folder_id and recursive."
            },
            "recursive_max_depth": {
                "type": "integer",
                "minimum": 1,
                "maximum": 20,
                "description": "Phase 157 — override the default recursive walk depth cap. Default 5; upper bound 20."
            },
            "recursive_max_folders": {
                "type": "integer",
                "minimum": 1,
                "maximum": 1000,
                "description": "Phase 157 — override the default recursive walk folder cap. Default 100; upper bound 1000."
            },
            "walk_max_concurrent": {
                "type": "integer",
                "minimum": 1,
                "maximum": 32,
                "description": "Phase 160 — throttle the recursive walk's parallel fan-out. At most N per-folder children-queries run simultaneously per depth level. Default unlimited (level width). Upper bound 32. Useful for rate-limited operators hitting 429s on large folder trees."
            },
            "walk_min_concurrent": {
                "type": "integer",
                "minimum": 1,
                "maximum": 16,
                "description": "Phase 166 — floor on the recursive walk's permit count; composes with walk_max_concurrent. Default unlimited. Upper bound 16. Mirrors Phase 158 calendar.upcoming min_concurrent."
            }
        },
        "additionalProperties": false
    })
}

#[derive(Debug)]
struct ParsedInput {
    window_hours: u64,
    max_results: u64,
    include_trashed: bool,
    parent_folder_id: Option<String>,
    recursive: bool,
    drive_id: Option<String>,
    recursive_max_depth: Option<usize>,
    recursive_max_folders: Option<usize>,
    walk_max_concurrent: Option<usize>,
    walk_min_concurrent: Option<usize>,
}

fn parse_input(input: &Value) -> Result<ParsedInput, String> {
    let obj = input
        .as_object()
        .ok_or_else(|| "input must be a JSON object".to_string())?;
    let window_hours = match obj.get("window_hours") {
        None => DEFAULT_WINDOW_HOURS,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| "`window_hours` must be a positive integer".to_string())?,
    };
    if window_hours == 0 {
        return Err("`window_hours` must be >= 1".to_string());
    }
    let window_hours = window_hours.min(MAX_WINDOW_HOURS);

    let max_results = match obj.get("max_results") {
        None => DEFAULT_MAX_RESULTS,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| "`max_results` must be a positive integer".to_string())?,
    };
    if max_results == 0 {
        return Err("`max_results` must be >= 1".to_string());
    }
    let max_results = max_results.min(MAX_RESULTS_CAP);

    let include_trashed = match obj.get("include_trashed") {
        None => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| "`include_trashed` must be a boolean".to_string())?,
    };

    let parent_folder_id = match obj.get("parent_folder_id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| "`parent_folder_id` must be a string".to_string())?
                .trim()
                .to_string();
            if s.is_empty() {
                None
            } else if s.contains('\'') {
                return Err(
                    "`parent_folder_id` must not contain single quotes".to_string(),
                );
            } else {
                Some(s)
            }
        }
    };

    let recursive = match obj.get("recursive") {
        None => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| "`recursive` must be a boolean".to_string())?,
    };

    let drive_id = match obj.get("drive_id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| "`drive_id` must be a string".to_string())?
                .trim()
                .to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }
    };

    let recursive_max_depth = super::recent_files::parse_recursive_cap(
        obj.get("recursive_max_depth"),
        "recursive_max_depth",
        20,
    )?;
    let recursive_max_folders = super::recent_files::parse_recursive_cap(
        obj.get("recursive_max_folders"),
        "recursive_max_folders",
        1000,
    )?;
    let walk_max_concurrent = super::recent_files::parse_recursive_cap(
        obj.get("walk_max_concurrent"),
        "walk_max_concurrent",
        32,
    )?;
    let walk_min_concurrent = super::recent_files::parse_recursive_cap(
        obj.get("walk_min_concurrent"),
        "walk_min_concurrent",
        16,
    )?;
    if let (Some(min), Some(max)) =
        (walk_min_concurrent, walk_max_concurrent)
    {
        if min > max {
            return Err(format!(
                "`walk_min_concurrent` ({min}) must be <= `walk_max_concurrent` ({max})"
            ));
        }
    }

    Ok(ParsedInput {
        window_hours,
        max_results,
        include_trashed,
        parent_folder_id,
        recursive,
        drive_id,
        recursive_max_depth,
        recursive_max_folders,
        walk_max_concurrent,
        walk_min_concurrent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn make_tool() -> DriveRecentChanges {
        use crate::{DriveClient, OAuthConfig, TokenSet};
        use std::sync::Arc;
        let client = Arc::new(DriveClient::new(
            reqwest::Client::new(),
            OAuthConfig::new("id", "secret", "http://127.0.0.1:0/cb"),
            TokenSet {
                access_token: "x".to_string(),
                refresh_token: None,
                expires_at_unix_secs: 0,
                granted_scope: "scope".to_string(),
                token_type: "Bearer".to_string(),
            },
            std::path::PathBuf::from("/tmp/unused"),
        ));
        DriveRecentChanges::new(client)
    }

    #[test]
    fn drive_recent_changes_output_is_untrusted_for_bulwark() {
        assert!(make_tool().output_is_untrusted());
    }

    fn now_fixed() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 6, 3, 12, 0, 0).unwrap()
    }

    #[test]
    fn parse_defaults_to_24_hours_25_results() {
        let p = parse_input(&json!({})).unwrap();
        assert_eq!(p.window_hours, 24);
        assert_eq!(p.max_results, 25);
        assert!(!p.include_trashed);
    }

    #[test]
    fn parse_honors_explicit_window_and_results() {
        let p = parse_input(&json!({
            "window_hours": 6,
            "max_results": 50,
        }))
        .unwrap();
        assert_eq!(p.window_hours, 6);
        assert_eq!(p.max_results, 50);
    }

    #[test]
    fn parse_clamps_window_to_thirty_days() {
        let p = parse_input(&json!({"window_hours": 9999})).unwrap();
        assert_eq!(p.window_hours, MAX_WINDOW_HOURS);
    }

    #[test]
    fn parse_clamps_max_results_to_one_hundred() {
        let p = parse_input(&json!({"max_results": 9999})).unwrap();
        assert_eq!(p.max_results, MAX_RESULTS_CAP);
    }

    #[test]
    fn parse_zero_window_rejected() {
        let err = parse_input(&json!({"window_hours": 0})).unwrap_err();
        assert!(err.contains(">= 1"), "{err}");
    }

    #[test]
    fn build_recent_changes_q_does_not_include_owner_filter() {
        let q = build_recent_changes_q(now_fixed(), 24, None);
        assert!(
            !q.contains("owners"),
            "recent_changes must NOT filter by owner: {q}"
        );
        assert!(q.contains("modifiedTime > '"), "{q}");
    }

    #[test]
    fn build_recent_changes_q_24_hour_window() {
        // 24 hours before 2026-06-03 noon UTC =
        // 2026-06-02 noon UTC.
        let q = build_recent_changes_q(now_fixed(), 24, None);
        assert!(q.contains("modifiedTime > '2026-06-02T12:00:00"), "{q}");
    }

    #[test]
    fn build_recent_changes_q_one_hour_window() {
        let q = build_recent_changes_q(now_fixed(), 1, None);
        assert!(q.contains("modifiedTime > '2026-06-03T11:00:00"), "{q}");
    }

    #[test]
    fn build_recent_changes_q_thirty_day_window() {
        let q = build_recent_changes_q(now_fixed(), 24 * 30, None);
        // 720 hours before 2026-06-03 = 2026-05-04 noon UTC.
        assert!(q.contains("modifiedTime > '2026-05-04T12:00:00"), "{q}");
    }

    #[test]
    fn build_q_string_wraps_trashed_clause_when_excluded() {
        let base = build_recent_changes_q(now_fixed(), 24, None);
        let wrapped = build_q_string(Some(&base), false).expect("some");
        assert!(wrapped.starts_with("trashed = false and ("), "{wrapped}");
        assert!(wrapped.contains("modifiedTime > '"), "{wrapped}");
        assert!(!wrapped.contains("owners"), "{wrapped}");
    }

    // ---- Phase 148 — parent_folder_id filter ----

    #[test]
    fn build_recent_changes_q_appends_folder_clause_when_provided() {
        // Phase 153 — helper now takes a pre-
        // composed clause.
        let q = build_recent_changes_q(
            now_fixed(),
            24,
            Some("'0AAfolder123' in parents"),
        );
        assert!(q.contains("modifiedTime > '"), "{q}");
        assert!(q.contains("'0AAfolder123' in parents"), "{q}");
        assert!(!q.contains("owners"), "still no owner filter: {q}");
    }

    #[test]
    fn build_recent_changes_q_omits_folder_clause_when_none() {
        let q = build_recent_changes_q(now_fixed(), 24, None);
        assert!(!q.contains("in parents"), "{q}");
    }

    #[test]
    fn parse_input_extracts_parent_folder_id() {
        let p = parse_input(&json!({"parent_folder_id": "0AAfolder123"})).unwrap();
        assert_eq!(p.parent_folder_id.as_deref(), Some("0AAfolder123"));
    }

    #[test]
    fn parse_input_rejects_parent_folder_id_with_quote() {
        let err = parse_input(&json!({"parent_folder_id": "0AA'inject"})).unwrap_err();
        assert!(err.contains("single quotes"), "{err}");
    }

    // ---- Phase 153 — drive_id + recursive ----

    #[test]
    fn parse_default_recursive_is_false_and_drive_id_none() {
        let p = parse_input(&json!({})).unwrap();
        assert!(!p.recursive);
        assert!(p.drive_id.is_none());
    }

    #[test]
    fn parse_input_extracts_drive_id() {
        let p = parse_input(&json!({"drive_id": "0AAteamdrive"})).unwrap();
        assert_eq!(p.drive_id.as_deref(), Some("0AAteamdrive"));
    }

    #[test]
    fn parse_input_recursive_flag_honored() {
        let p = parse_input(&json!({"recursive": true})).unwrap();
        assert!(p.recursive);
    }

    // ---- Phase 157 — tunable recursive caps ----

    #[test]
    fn parse_input_recursive_max_depth_honored() {
        let p = parse_input(&json!({"recursive_max_depth": 7})).unwrap();
        assert_eq!(p.recursive_max_depth, Some(7));
        assert_eq!(p.recursive_max_folders, None);
    }

    #[test]
    fn parse_input_recursive_max_folders_honored() {
        let p = parse_input(&json!({"recursive_max_folders": 500})).unwrap();
        assert_eq!(p.recursive_max_folders, Some(500));
        assert_eq!(p.recursive_max_depth, None);
    }

    #[test]
    fn parse_input_recursive_max_depth_over_cap_rejected() {
        let err =
            parse_input(&json!({"recursive_max_depth": 99})).unwrap_err();
        assert!(err.contains("recursive_max_depth"));
        assert!(err.contains("<= 20"));
    }

    #[test]
    fn parse_input_recursive_max_folders_over_cap_rejected() {
        let err =
            parse_input(&json!({"recursive_max_folders": 9999})).unwrap_err();
        assert!(err.contains("recursive_max_folders"));
        assert!(err.contains("<= 1000"));
    }

    // ---- Phase 160 — walk_max_concurrent ----

    #[test]
    fn parse_input_walk_max_concurrent_default_none() {
        let p = parse_input(&json!({})).unwrap();
        assert_eq!(p.walk_max_concurrent, None);
    }

    #[test]
    fn parse_input_walk_max_concurrent_honored() {
        let p = parse_input(&json!({"walk_max_concurrent": 8})).unwrap();
        assert_eq!(p.walk_max_concurrent, Some(8));
    }

    #[test]
    fn parse_input_walk_max_concurrent_over_cap_rejected() {
        let err =
            parse_input(&json!({"walk_max_concurrent": 99})).unwrap_err();
        assert!(err.contains("walk_max_concurrent"));
        assert!(err.contains("<= 32"));
    }

    // ---- Phase 166 — walk_min_concurrent ----

    #[test]
    fn parse_input_walk_min_concurrent_honored() {
        let p = parse_input(&json!({"walk_min_concurrent": 4})).unwrap();
        assert_eq!(p.walk_min_concurrent, Some(4));
    }

    #[test]
    fn parse_input_walk_min_concurrent_over_cap_rejected() {
        let err = parse_input(&json!({"walk_min_concurrent": 99}))
            .unwrap_err();
        assert!(err.contains("walk_min_concurrent"));
        assert!(err.contains("<= 16"));
    }

    #[test]
    fn parse_input_walk_min_greater_than_max_rejected() {
        let err = parse_input(&json!({
            "walk_min_concurrent": 8,
            "walk_max_concurrent": 4,
        }))
        .unwrap_err();
        assert!(err.contains("walk_min_concurrent"));
        assert!(err.contains("walk_max_concurrent"));
    }
}

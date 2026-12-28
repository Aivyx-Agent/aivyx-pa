//! `data.xlsx` — read a spreadsheet into structured rows.
//!
//! Chapter Sheaf (SH.2). The second structured-data reader, reusing
//! the [`crate::sandbox::ReaderSandbox`] spine (so it gates on the
//! existing `fs.read` capability, no new base). Unlike `data.csv`,
//! the `.xlsx` format is a binary zip+XML container `fs.read` cannot
//! expose at all — `calamine` parses it in-memory from the
//! sandbox-read bytes (no temp files).
//!
//! ## Tool surface
//!
//! - `data.xlsx` — `{path, sheet?, has_headers?, skip_rows?, max_rows?}` →
//!   `{path, sheet, sheet_names, headers, rows, row_count, total_rows,
//!   truncated}`. Cells are text: dates as `2026-03-01`, times as `14:30:00`.
//!
//! Cells are streamed, not loaded as a grid: one stray cell in the far corner
//! would make that grid billions of cells.

use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use calamine::{open_workbook_from_rs, Data, ExcelDateTime, Reader, Xlsx};
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::sandbox::{
    cap_cell, off_thread, whole_number, ReaderSandbox, MAX_TABLE_CELLS, MAX_TABLE_CHARS,
    MAX_UNPACKED_BYTES,
};

const DEFAULT_MAX_ROWS: usize = 1_000;
const HARD_MAX_ROWS: usize = 100_000;

pub struct DataXlsxTool {
    id: ToolId,
    schema: Value,
    sandbox: ReaderSandbox,
}

impl DataXlsxTool {
    pub fn new(sandbox: ReaderSandbox) -> Self {
        Self {
            id: ToolId::new(),
            schema: xlsx_schema(),
            sandbox,
        }
    }
}

#[async_trait]
impl Tool for DataXlsxTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "data.xlsx"
    }
    // Chapter Bulwark — parsed file content is untrusted external content.
    fn output_is_untrusted(&self) -> bool {
        true
    }
    fn description(&self) -> &str {
        "Read an .xlsx spreadsheet from under the agent's sandbox root \
         into structured rows. Input: `{path: string (required), \
         sheet: string (optional, default first sheet), has_headers: \
         bool (optional, default true), skip_rows: number (optional, \
         data rows to pass over), max_rows: number (optional, default \
         1000)}`. Returns `{path, sheet, sheet_names, headers, rows, \
         row_count, total_rows, truncated}` with every cell as text \
         (dates as 2026-03-01); read a long sheet in parts with \
         skip_rows. fs.read cannot expose the binary .xlsx format — use \
         this instead. Scope: `fs.read` (same sandbox as fs.read)."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, input: &Value) -> Scope {
        self.sandbox.scope_for(input)
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let sheet = match input.get("sheet") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
            Some(Value::String(_)) => None,
            Some(_) => return fail(self.id, "data.xlsx: `sheet` must be a string".to_string()),
        };
        let has_headers = input
            .get("has_headers")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let limits = parse_max_rows(&input)
            .and_then(|max_rows| Ok((whole_number(&input, "skip_rows", 0)?, max_rows)));
        let (skip_rows, max_rows) = match limits {
            Ok(n) => n,
            Err(e) => return fail(self.id, format!("data.xlsx: {e}")),
        };

        let file = match self.sandbox.read_guarded(&input, self.id, self.name()) {
            Ok(f) => f,
            Err(outcome) => return outcome,
        };

        if file.truncated {
            // Its table of contents is at the end.
            return fail(self.id, "data.xlsx: the file is too large to read".to_string());
        }
        let (path, bytes) = (file.path, file.bytes);
        let parsed = off_thread(move |stop| {
            parse_xlsx(&bytes, sheet.as_deref(), has_headers, skip_rows, max_rows, stop)
        });

        match parsed.await {
            Ok(parsed) => ToolOutcome::Completed {
                output: json!({
                    "path": path.display().to_string(),
                    "sheet": parsed.sheet,
                    "sheet_names": parsed.sheet_names,
                    "headers": parsed.headers,
                    "rows": parsed.rows,
                    "row_count": parsed.row_count,
                    "total_rows": parsed.total_rows,
                    "truncated": parsed.rows_truncated,
                }),
                verified: Verification::NotApplicable,
            },
            Err(e) => fail(self.id, format!("data.xlsx: {e}")),
        }
    }
}

fn xlsx_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "description": "Spreadsheet path under the sandbox root." },
            "sheet": { "type": "string", "description": "Sheet name (default: the first sheet)." },
            "has_headers": { "type": "boolean", "description": "Treat the first row as headers (default true)." },
            "skip_rows": { "type": "number", "description": "Data rows to pass over first, to read a long sheet in parts." },
            "max_rows": { "type": "number", "description": "Cap on data rows returned (default 1000)." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

// =====================================================================
// Pure parsing
// =====================================================================

pub struct XlsxData {
    /// The sheet actually read.
    pub sheet: String,
    /// All sheet names in the workbook (so the LLM can re-query).
    pub sheet_names: Vec<String>,
    pub headers: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
    pub row_count: usize,
    /// Data rows in the sheet, empty ones between them included.
    pub total_rows: usize,
    pub rows_truncated: bool,
}

/// Refuses a file whose parts unpack to more than [`MAX_UNPACKED_BYTES`]:
/// calamine would hold it all in memory. Sizes are counted, not looked up: the
/// file can lie about them.
fn check_unpacked_size(bytes: &[u8], stop: &AtomicBool) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("not a readable .xlsx workbook: {e}"))?;
    let mut left = MAX_UNPACKED_BYTES;
    for i in 0..archive.len() {
        let Ok(part) = archive.by_index(i) else { continue };
        let unpacked =
            std::io::copy(&mut part.take(left + 1), &mut std::io::sink()).unwrap_or_default();
        left = left.checked_sub(unpacked).ok_or_else(|| {
            format!("the spreadsheet unpacks to more than {} MB", MAX_UNPACKED_BYTES >> 20)
        })?;
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".to_string());
        }
    }
    Ok(())
}

/// Parse xlsx bytes, selecting `sheet` (or the first sheet).
pub fn parse_xlsx(
    bytes: &[u8],
    sheet: Option<&str>,
    has_headers: bool,
    skip_rows: usize,
    max_rows: usize,
    stop: &AtomicBool,
) -> Result<XlsxData, String> {
    // The start of every .xls, and of a password-protected .xlsx.
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err("this is an old .xls or a password-protected workbook; open it in a \
                    spreadsheet program and save it as .xlsx without a password"
            .to_string());
    }
    check_unpacked_size(bytes, stop)?;
    let mut workbook: Xlsx<_> = open_workbook_from_rs(Cursor::new(bytes))
        .map_err(|e| format!("not a readable .xlsx workbook: {e}"))?;
    let sheet_names = workbook.sheet_names().to_vec();
    if sheet_names.is_empty() {
        return Err("workbook has no sheets".to_string());
    }
    let target = match sheet {
        Some(name) => {
            if !sheet_names.iter().any(|s| s == name) {
                return Err(format!(
                    "sheet {name:?} not found; available: {sheet_names:?}"
                ));
            }
            name.to_string()
        }
        None => sheet_names[0].clone(),
    };
    let unreadable = |e| format!("cannot read sheet {target:?}: {e}");
    let mut cells = workbook.worksheet_cells_reader(&target).map_err(unreadable)?;
    let mut table = Table::new(has_headers, skip_rows, max_rows);
    let mut seen = 0usize;
    while let Some(cell) = cells.next_cell().map_err(unreadable)? {
        seen += 1;
        if seen % 4096 == 0 && stop.load(Ordering::Relaxed) {
            return Err("stopped".to_string());
        }
        let (row, col) = cell.get_position();
        table.add(row, col, &Data::from(cell.get_value().clone()));
    }

    let (headers, rows, total_rows, rows_truncated) = table.finish();
    let row_count = rows.len();
    Ok(XlsxData {
        sheet: target,
        sheet_names,
        headers,
        rows,
        row_count,
        total_rows,
        rows_truncated,
    })
}

/// The part of a sheet that was asked for, built from its cells in order.
struct Table {
    has_headers: bool,
    skip_rows: usize,
    max_rows: usize,
    /// The first row and column with anything in them: where the table starts.
    first_row: Option<u32>,
    first_col: u32,
    last_row: u32,
    /// `(row, column, text)` of the header and the rows asked for.
    kept: Vec<(u32, u32, String)>,
    chars: usize,
}

impl Table {
    fn new(has_headers: bool, skip_rows: usize, max_rows: usize) -> Self {
        Self {
            has_headers,
            skip_rows,
            max_rows,
            first_row: None,
            first_col: u32::MAX,
            last_row: 0,
            kept: Vec::new(),
            chars: 0,
        }
    }

    fn add(&mut self, row: u32, col: u32, cell: &Data) {
        if matches!(cell, Data::Empty) {
            return;
        }
        let first = *self.first_row.get_or_insert(row);
        self.first_col = self.first_col.min(col);
        self.last_row = self.last_row.max(row);
        let Some(at) = row.checked_sub(first).map(|n| n as usize) else { return };
        let wanted = match at.checked_sub(usize::from(self.has_headers)) {
            None => true,
            Some(data_row) => {
                data_row >= self.skip_rows
                    && data_row - self.skip_rows < self.max_rows
                    && self.chars < MAX_TABLE_CHARS
            }
        };
        if wanted {
            let text = stringify_cell(cell);
            self.chars += text.len();
            self.kept.push((row, col, text));
        }
    }

    /// Headers, rows, the number of data rows in the sheet, and whether rows
    /// after the returned ones were left out.
    #[allow(clippy::type_complexity)]
    fn finish(self) -> (Option<Vec<String>>, Vec<Vec<String>>, usize, bool) {
        let Some(first_row) = self.first_row else {
            return (self.has_headers.then(Vec::new), Vec::new(), 0, false);
        };
        let header_rows = usize::from(self.has_headers);
        let total = (self.last_row - first_row) as usize + 1 - header_rows;
        let width =
            self.kept.iter().map(|(_, col, _)| (col - self.first_col) as usize + 1).max().unwrap_or(0);
        let count = total
            .saturating_sub(self.skip_rows)
            .min(self.max_rows)
            // Rows past the last one that fitted are left out, not shown empty.
            .min(MAX_TABLE_CELLS / width.max(1));
        let count = if self.chars < MAX_TABLE_CHARS {
            count
        } else {
            let last = self.kept.last().map_or(first_row, |(row, _, _)| *row);
            count.min(((last - first_row) as usize + 1).saturating_sub(header_rows + self.skip_rows))
        };
        let mut header = vec![String::new(); if self.has_headers { width } else { 0 }];
        let mut rows = vec![vec![String::new(); width]; count];
        for (row, col, text) in self.kept {
            let col = (col - self.first_col) as usize;
            match ((row - first_row) as usize).checked_sub(header_rows) {
                None => header[col] = text,
                Some(at) => {
                    if let Some(cells) = rows.get_mut(at - self.skip_rows) {
                        cells[col] = text;
                    }
                }
            }
        }
        let left_out = self.skip_rows.saturating_add(count) < total;
        (self.has_headers.then_some(header), rows, total, left_out)
    }
}

/// Stringify a single spreadsheet cell. Empty cells become `""`, dates and
/// times ISO text; the rest goes through `Display` and is length-capped.
fn stringify_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::DateTime(at) => date_text(at).unwrap_or_else(|| at.to_string()),
        other => cap_cell(&other.to_string()),
    }
}

/// `2026-03-01`, `2026-03-01T14:30:00`, `14:30:00`, or `36:00:00` for a length
/// of time. Excel stores all of them as a number of days.
fn date_text(at: &ExcelDateTime) -> Option<String> {
    if at.is_duration() {
        let secs = (at.as_f64() * 86_400.0).round() as i64;
        let (sign, secs) = (if secs < 0 { "-" } else { "" }, secs.unsigned_abs());
        return Some(format!("{sign}{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60));
    }
    // To the second: the number of days is rarely exact.
    let moment = at.as_datetime()? + chrono::Duration::milliseconds(500);
    let form = match (at.as_f64(), moment.time().format("%H%M%S").to_string().as_str()) {
        (days, _) if (0.0..1.0).contains(&days) => "%H:%M:%S",
        (_, "000000") => "%Y-%m-%d",
        _ => "%Y-%m-%dT%H:%M:%S",
    };
    Some(moment.format(form).to_string())
}

fn parse_max_rows(input: &Value) -> Result<usize, String> {
    Ok(whole_number(input, "max_rows", DEFAULT_MAX_ROWS)?.min(HARD_MAX_ROWS))
}

fn fail(tool: ToolId, detail: String) -> ToolOutcome {
    ToolOutcome::Failed(aivyx_core::AivyxError::Tool { tool, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type Rows = (Option<Vec<String>>, Vec<Vec<String>>, usize, bool);

    /// A header and two data rows of mixed types, starting at B2.
    fn sample(has_headers: bool, max_rows: usize) -> Rows {
        let mut t = Table::new(has_headers, 0, max_rows);
        t.add(0, 0, &Data::Empty);
        t.add(1, 1, &Data::String("name".into()));
        t.add(1, 2, &Data::String("age".into()));
        t.add(2, 1, &Data::String("Ada".into()));
        t.add(2, 2, &Data::Int(36));
        t.add(3, 2, &Data::Float(45.5));
        t.finish()
    }

    #[test]
    fn a_table_starts_at_its_first_cell() {
        let (headers, rows, total, cut) = sample(true, 1000);
        assert_eq!(headers.unwrap(), vec!["name", "age"]);
        assert_eq!(rows, vec![vec!["Ada", "36"], vec!["", "45.5"]]);
        assert_eq!((total, cut), (2, false));
        let (headers, rows, total, _) = sample(false, 1000);
        assert!(headers.is_none());
        assert_eq!((rows.len(), total), (3, 3), "the header row is data");
        let (_, rows, _, cut) = sample(true, 1);
        assert_eq!((rows.len(), cut), (1, true));
    }

    #[test]
    fn an_empty_sheet_has_no_rows() {
        let (headers, rows, total, cut) = Table::new(true, 0, 10).finish();
        assert_eq!((headers.unwrap().len(), rows.len(), total, cut), (0, 0, 0, false));
    }

    #[test]
    fn a_very_wide_sheet_is_cut_not_padded_to_gigabytes() {
        let mut t = Table::new(false, 0, HARD_MAX_ROWS);
        t.add(0, 0, &Data::Int(1));
        t.add(90_000, 16_383, &Data::Int(1));
        let (_, rows, total, cut) = t.finish();
        assert_eq!((total, cut), (90_001, true));
        assert!(rows.len() * 16_384 <= MAX_TABLE_CELLS);
    }

    #[test]
    fn bad_bytes_are_rejected() {
        assert!(parse_xlsx(b"not a spreadsheet", None, true, 0, 100, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn tool_metadata_is_sound() {
        let dir = std::env::temp_dir();
        let sb = ReaderSandbox::new(&dir, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataXlsxTool::new(sb);
        assert_eq!(tool.name(), "data.xlsx");
        assert!(!tool.description().is_empty());
        assert_eq!(tool.input_schema()["type"], "object");
        assert_eq!(tool.required_scope(&json!({"path": "x.xlsx"})).base(), "fs.read");
    }
}

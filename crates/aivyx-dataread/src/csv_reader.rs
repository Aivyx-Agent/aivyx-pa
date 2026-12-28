//! `data.csv` — read a delimited-text file into structured rows.
//!
//! Chapter Sheaf (SH.1). The first structured-data reader, and the
//! one that carries the chapter's sandbox-reuse spine
//! ([`crate::sandbox::ReaderSandbox`]). It gates on the existing
//! `fs.read` capability (no new base) and returns the column structure
//! the LLM would otherwise re-derive token-by-token from raw bytes.
//!
//! ## Tool surface
//!
//! - `data.csv` — `{path, delimiter?, has_headers?, skip_rows?, max_rows?}` →
//!   `{path, headers, rows, row_count, total_rows, truncated}`. The separator
//!   is worked out from the first line when none is given. Text that isn't
//!   UTF-8 is read as UTF-16 (with its mark) or Windows-1252, what Excel saves.

use std::borrow::Cow;

use async_trait::async_trait;
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::sandbox::{
    cap_cell, off_thread, whole_number, ReaderSandbox, MAX_TABLE_CELLS, MAX_TABLE_CHARS,
};

/// Default and hard-ceiling row caps. `max_rows` may lower the default
/// but never raise it past the ceiling (bounding context + memory).
const DEFAULT_MAX_ROWS: usize = 1_000;
const HARD_MAX_ROWS: usize = 100_000;

pub struct DataCsvTool {
    id: ToolId,
    schema: Value,
    sandbox: ReaderSandbox,
}

impl DataCsvTool {
    pub fn new(sandbox: ReaderSandbox) -> Self {
        Self {
            id: ToolId::new(),
            schema: csv_schema(),
            sandbox,
        }
    }
}

#[async_trait]
impl Tool for DataCsvTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "data.csv"
    }
    // Chapter Bulwark — parsed file content is untrusted external content.
    fn output_is_untrusted(&self) -> bool {
        true
    }
    fn description(&self) -> &str {
        "Read a CSV / delimited-text file from under the agent's \
         sandbox root into structured rows. Input: `{path: string \
         (required), delimiter: string (optional single char, worked \
         out from the first line by default; \"\\t\" for TSV), \
         has_headers: bool (optional, default true), skip_rows: number \
         (optional, data rows to pass over), max_rows: number (optional, \
         default 1000)}`. Returns `{path, headers, rows, row_count, \
         total_rows, truncated}` (`headers` is null when has_headers is \
         false); read a long file in parts with skip_rows. Prefer this \
         over fs.read for CSV data. Scope: `fs.read` (same sandbox as \
         fs.read)."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, input: &Value) -> Scope {
        self.sandbox.scope_for(input)
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let delimiter = match parse_delimiter(&input) {
            Ok(d) => d,
            Err(e) => return fail(self.id, format!("data.csv: {e}")),
        };
        let has_headers = input
            .get("has_headers")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let limits = parse_max_rows(&input)
            .and_then(|max_rows| Ok((whole_number(&input, "skip_rows", 0)?, max_rows)));
        let (skip_rows, max_rows) = match limits {
            Ok(n) => n,
            Err(e) => return fail(self.id, format!("data.csv: {e}")),
        };

        let file = match self.sandbox.read_guarded(&input, self.id, self.name()) {
            Ok(f) => f,
            Err(outcome) => return outcome,
        };
        let (path, cut, mut bytes) = (file.path, file.truncated, file.bytes);
        let parsed = off_thread(move |_| {
            if cut {
                // The last line is only half there.
                let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
                bytes.truncate(end);
            }
            parse_csv(&bytes, delimiter, has_headers, skip_rows, max_rows)
        });

        match parsed.await {
            Ok(parsed) => ToolOutcome::Completed {
                output: json!({
                    "path": path.display().to_string(),
                    "headers": parsed.headers,
                    "rows": parsed.rows,
                    "row_count": parsed.row_count,
                    "total_rows": parsed.total_rows,
                    // Truncated if the bytes were capped OR rows were capped.
                    "truncated": cut || parsed.rows_truncated,
                }),
                verified: Verification::NotApplicable,
            },
            Err(e) => fail(self.id, format!("data.csv: {e}")),
        }
    }
}

fn csv_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "description": "File path under the sandbox root." },
            "delimiter": { "type": "string", "description": "Single-character field separator; worked out from the first line when not given. \"\\t\" for TSV." },
            "has_headers": { "type": "boolean", "description": "Treat the first row as headers (default true)." },
            "skip_rows": { "type": "number", "description": "Data rows to pass over first, to read a long file in parts." },
            "max_rows": { "type": "number", "description": "Cap on data rows returned (default 1000)." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

// =====================================================================
// Pure parsing
// =====================================================================

/// Structured result of a CSV parse.
pub struct CsvData {
    /// Header row when `has_headers`, else `None`.
    pub headers: Option<Vec<String>>,
    /// Data rows (each a vector of cell strings).
    pub rows: Vec<Vec<String>>,
    /// Number of data rows returned (== `rows.len()`).
    pub row_count: usize,
    /// Data rows in the file.
    pub total_rows: usize,
    /// `true` if rows after the ones returned were left out.
    pub rows_truncated: bool,
}

/// The file's text, whatever Windows or Excel saved it as.
fn decode(bytes: &[u8]) -> Cow<'_, str> {
    // A byte-order mark decides; else UTF-8 when it is that.
    if let Some((encoding, mark)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[mark..]).0;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

/// The separator the first line uses: the most frequent of the usual four,
/// outside quotes; a comma when it can't be told.
fn guess_delimiter(text: &str) -> u8 {
    const USUAL: [u8; 4] = *b",;\t|";
    let mut counts = [0usize; 4];
    let mut quoted = false;
    for b in text.trim_start().bytes() {
        match b {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => break,
            _ if !quoted => {
                if let Some(i) = USUAL.iter().position(|d| *d == b) {
                    counts[i] += 1;
                }
            }
            _ => {}
        }
    }
    let mut best = 0;
    for i in 1..USUAL.len() {
        if counts[i] > counts[best] {
            best = i;
        }
    }
    USUAL[best]
}

/// Parse CSV bytes into rows. `delimiter` is a single byte (`None`: guess);
/// `skip_rows` and `max_rows` choose the data rows (cells are capped to
/// [`MAX_CELL_CHARS`](crate::sandbox::MAX_CELL_CHARS)).
pub fn parse_csv(
    bytes: &[u8],
    delimiter: Option<u8>,
    has_headers: bool,
    skip_rows: usize,
    max_rows: usize,
) -> Result<CsvData, String> {
    let text = decode(bytes);
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter.unwrap_or_else(|| guess_delimiter(&text)))
        .has_headers(has_headers)
        // Flexible: don't error on ragged rows — the LLM should see the
        // data as-is rather than have a read fail on one bad line.
        .flexible(true)
        .from_reader(text.as_bytes());

    let headers = if has_headers {
        let hdr = rdr
            .headers()
            .map_err(|e| format!("header parse failed: {e}"))?;
        Some(hdr.iter().map(cap_cell).collect())
    } else {
        None
    };

    let mut rows: Vec<Vec<String>> = Vec::new();
    let (mut total_rows, mut cells, mut chars) = (0, 0, 0);
    let mut full = false;
    for result in rdr.records() {
        let record = result.map_err(|e| format!("row parse failed: {e}"))?;
        total_rows += 1;
        if total_rows <= skip_rows || full {
            continue;
        }
        if rows.len() >= max_rows || cells >= MAX_TABLE_CELLS || chars >= MAX_TABLE_CHARS {
            full = true;
            continue;
        }
        cells += record.len();
        chars += record.as_slice().len();
        rows.push(record.iter().map(cap_cell).collect());
    }

    let row_count = rows.len();
    Ok(CsvData { headers, rows, row_count, total_rows, rows_truncated: full })
}

fn parse_delimiter(input: &Value) -> Result<Option<u8>, String> {
    match input.get("delimiter") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => match s.as_str() {
            "" => Ok(None),
            // A literal tab, the escape "\t", or a single byte.
            "\\t" => Ok(Some(b'\t')),
            other if other.len() == 1 => Ok(Some(other.as_bytes()[0])),
            _ => Err(format!("`delimiter` must be a single character, got {s:?}")),
        },
        Some(_) => Err("`delimiter` must be a string".to_string()),
    }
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
    use crate::sandbox::MAX_CELL_CHARS;

    fn rows_of(data: &CsvData) -> Vec<Vec<&str>> {
        data.rows
            .iter()
            .map(|r| r.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn parses_headers_and_rows() {
        let csv = b"name,age\nAda,36\nGrace,45\n";
        let d = parse_csv(csv, Some(b','), true, 0, 1000).unwrap();
        assert_eq!(d.headers.as_ref().unwrap(), &["name", "age"]);
        assert_eq!(rows_of(&d), vec![vec!["Ada", "36"], vec!["Grace", "45"]]);
        assert_eq!(d.row_count, 2);
        assert!(!d.rows_truncated);
    }

    #[test]
    fn no_headers_returns_null_headers() {
        let csv = b"1,2,3\n4,5,6\n";
        let d = parse_csv(csv, Some(b','), false, 0, 1000).unwrap();
        assert!(d.headers.is_none());
        assert_eq!(d.row_count, 2);
    }

    #[test]
    fn respects_quoting_and_embedded_commas() {
        let csv = b"a,b\n\"x,y\",\"line\nbreak\"\n";
        let d = parse_csv(csv, Some(b','), true, 0, 1000).unwrap();
        assert_eq!(rows_of(&d), vec![vec!["x,y", "line\nbreak"]]);
    }

    #[test]
    fn tsv_via_tab_delimiter() {
        let csv = b"a\tb\n1\t2\n";
        let d = parse_csv(csv, Some(b'\t'), true, 0, 1000).unwrap();
        assert_eq!(d.headers.as_ref().unwrap(), &["a", "b"]);
        assert_eq!(rows_of(&d), vec![vec!["1", "2"]]);
    }

    #[test]
    fn ragged_rows_are_tolerated() {
        let csv = b"a,b,c\n1,2\n3,4,5,6\n";
        let d = parse_csv(csv, Some(b','), true, 0, 1000).unwrap();
        assert_eq!(d.row_count, 2);
        assert_eq!(rows_of(&d)[0], vec!["1", "2"]);
        assert_eq!(rows_of(&d)[1], vec!["3", "4", "5", "6"]);
    }

    #[test]
    fn max_rows_truncates_and_flags() {
        let csv = b"h\n1\n2\n3\n4\n";
        let d = parse_csv(csv, Some(b','), true, 0, 2).unwrap();
        assert_eq!(d.row_count, 2);
        assert!(d.rows_truncated);
    }

    #[test]
    fn oversize_cell_is_capped() {
        let big = "x".repeat(MAX_CELL_CHARS + 50);
        let csv = format!("h\n{big}\n");
        let d = parse_csv(csv.as_bytes(), Some(b','), true, 0, 1000).unwrap();
        let cell = &d.rows[0][0];
        assert!(cell.chars().count() <= MAX_CELL_CHARS + 1); // +1 for the ellipsis
        assert!(cell.ends_with('…'));
    }

    // ---- input helpers ------------------------------------------

    #[test]
    fn delimiter_parsing() {
        assert_eq!(parse_delimiter(&json!({})).unwrap(), None);
        assert_eq!(parse_delimiter(&json!({"delimiter": ";"})).unwrap(), Some(b';'));
        assert_eq!(parse_delimiter(&json!({"delimiter": "\\t"})).unwrap(), Some(b'\t'));
        assert!(parse_delimiter(&json!({"delimiter": "ab"})).is_err());
    }

    #[test]
    fn max_rows_parsing_and_ceiling() {
        assert_eq!(parse_max_rows(&json!({})).unwrap(), DEFAULT_MAX_ROWS);
        assert_eq!(parse_max_rows(&json!({"max_rows": 5})).unwrap(), 5);
        assert_eq!(parse_max_rows(&json!({"max_rows": 10_000_000})).unwrap(), HARD_MAX_ROWS);
        assert!(parse_max_rows(&json!({"max_rows": "lots"})).is_err());
    }

    // ---- tool wiring --------------------------------------------

    #[test]
    fn tool_metadata_is_sound() {
        let dir = std::env::temp_dir();
        let sb = ReaderSandbox::new(&dir, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataCsvTool::new(sb);
        assert_eq!(tool.name(), "data.csv");
        assert!(!tool.description().is_empty());
        assert_eq!(tool.input_schema()["type"], "object");
        // Gated by fs.read, not a new base.
        assert_eq!(
            tool.required_scope(&json!({"path": "x.csv"})).base(),
            "fs.read"
        );
    }
}

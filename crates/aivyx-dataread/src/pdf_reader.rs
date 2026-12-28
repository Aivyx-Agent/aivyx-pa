//! `data.pdf` — extract the text layer from a PDF.
//!
//! Chapter Sheaf (SH.3). The third structured-data reader, reusing the
//! [`crate::sandbox::ReaderSandbox`] spine (gated on the existing
//! `fs.read` capability, no new base). It is the readability pass for
//! documents — the file-content analogue of `web.extract` for PDFs:
//! `fs.read` hands the LLM a wall of binary, this hands it the text.
//!
//! **Text layer only — no OCR.** A scanned/image-only PDF has no text
//! layer and yields empty (or near-empty) output; that is reported,
//! not faked.
//!
//! ## Tool surface
//!
//! - `data.pdf` — `{path, first_page?, last_page?, max_chars?}` → `{path,
//!   text, pages, last_page_read, unreadable_pages, char_count, truncated,
//!   note?}`. Pages are read one at a time, in memory, so a damaged one costs
//!   only itself.
//!
//! ## Hostile files
//!
//! This runs in the daemon, and `pdf-extract` follows whatever the file says:
//! a drawing that draws itself, or a page that is its own parent, recursed
//! until the stack overflowed, which ends the process and can't be caught.
//! [`page_ends`] walks each page the same way first, with limits.

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use lopdf::{Dictionary, Document, ObjectId};
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{Tool, ToolContext, ToolId, ToolOutcome, Verification};

use crate::sandbox::{off_thread, whole_number, ReaderSandbox, MAX_UNPACKED_BYTES, TIME_LIMIT};

/// Default + hard ceiling on extracted characters (a PDF can hold a
/// lot of text; bound the context). `max_chars` may lower the default
/// but never raise it past the ceiling.
const DEFAULT_MAX_CHARS: usize = 100_000;
const HARD_MAX_CHARS: usize = 1_000_000;

pub struct DataPdfTool {
    id: ToolId,
    schema: Value,
    sandbox: ReaderSandbox,
}

impl DataPdfTool {
    pub fn new(sandbox: ReaderSandbox) -> Self {
        Self {
            id: ToolId::new(),
            schema: pdf_schema(),
            sandbox,
        }
    }
}

#[async_trait]
impl Tool for DataPdfTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "data.pdf"
    }
    // Chapter Bulwark — parsed file content is untrusted external content.
    fn output_is_untrusted(&self) -> bool {
        true
    }
    fn description(&self) -> &str {
        "Extract the text layer from a PDF under the agent's sandbox \
         root. Input: `{path: string (required), first_page: number \
         (optional), last_page: number (optional), max_chars: number \
         (optional, default 100000)}`. Returns `{path, text, pages, \
         last_page_read, unreadable_pages, char_count, truncated}`; read \
         a long document in parts with first_page. Text layer only — a \
         scanned/image-only PDF has no text and yields empty output (no \
         OCR). fs.read only gives raw binary; use this for readable PDF \
         text. Scope: `fs.read` (same sandbox as fs.read)."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, input: &Value) -> Scope {
        self.sandbox.scope_for(input)
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let part = match PdfPart::parse(&input) {
            Ok(p) => p,
            Err(e) => return fail(self.id, format!("data.pdf: {e}")),
        };

        let file = match self.sandbox.read_guarded(&input, self.id, self.name()) {
            Ok(f) => f,
            Err(outcome) => return outcome,
        };
        if file.truncated {
            // Its table of contents is at the end.
            return fail(self.id, "data.pdf: the file is too large to read".to_string());
        }
        let (path, bytes) = (file.path, file.bytes);

        match off_thread(move |stop| parse_pdf(&bytes, &part, stop)).await {
            Ok(parsed) => {
                let mut output = json!({
                    "path": path.display().to_string(),
                    "text": parsed.text,
                    "pages": parsed.pages,
                    "last_page_read": parsed.last_page_read,
                    "unreadable_pages": parsed.unreadable_pages,
                    "char_count": parsed.char_count,
                    "truncated": parsed.text_truncated,
                });
                if parsed.char_count == 0 && !parsed.text_truncated {
                    output["note"] = "These pages have no text, only pictures: the document is \
                                      probably scanned, and this tool can't read scans."
                        .into();
                }
                ToolOutcome::Completed { output, verified: Verification::NotApplicable }
            }
            Err(e) => fail(self.id, format!("data.pdf: {e}")),
        }
    }
}

fn pdf_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "description": "PDF path under the sandbox root." },
            "first_page": { "type": "number", "description": "First page to read, counted from 1 (default 1)." },
            "last_page": { "type": "number", "description": "Last page to read (default: the last)." },
            "max_chars": { "type": "number", "description": "Cap on extracted characters (default 100000)." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

// =====================================================================
// Pure parsing
// =====================================================================

/// The pages asked for, and how much text.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPart {
    pub first_page: usize,
    pub last_page: usize,
    pub max_chars: usize,
}

impl PdfPart {
    fn parse(input: &Value) -> Result<Self, String> {
        let part = Self {
            first_page: whole_number(input, "first_page", 1)?.max(1),
            last_page: whole_number(input, "last_page", usize::MAX)?,
            max_chars: parse_max_chars(input)?,
        };
        if part.last_page < part.first_page {
            return Err("`last_page` must not come before `first_page`".to_string());
        }
        Ok(part)
    }
}

pub struct PdfData {
    pub text: String,
    /// Pages in the document.
    pub pages: usize,
    /// The last page whose text is here in full; 0 if none is.
    pub last_page_read: usize,
    pub unreadable_pages: Vec<usize>,
    pub char_count: usize,
    pub text_truncated: bool,
}

/// Extract the text of the pages `part` names, until `stop` or its limit.
pub fn parse_pdf(bytes: &[u8], part: &PdfPart, stop: &AtomicBool) -> Result<PdfData, String> {
    let started = Instant::now();
    check_unpacked_size(bytes, stop)?;
    let mut doc =
        Document::load_mem(bytes).map_err(|e| format!("not a readable PDF: {e}"))?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err("the PDF is protected with a password".to_string());
    }
    let ids: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    let pages = ids.len();
    if part.first_page > pages.max(1) {
        return Err(format!("there is no page {}: the PDF has {pages} pages", part.first_page));
    }

    let mut data = PdfData {
        text: String::new(),
        pages,
        last_page_read: 0,
        unreadable_pages: Vec::new(),
        char_count: 0,
        text_truncated: false,
    };
    let mut forms = Forms::new(&doc);
    for (number, id) in ids.iter().skip(part.first_page - 1) {
        let at = *number as usize;
        if at > part.last_page {
            break;
        }
        // Half the time is kept for a slow page: it can't be interrupted.
        if stop.load(Ordering::Relaxed) || started.elapsed() > TIME_LIMIT / 2 {
            data.text_truncated = true;
            break;
        }
        // `pdf-extract` panics on much that is wrong with a page.
        let page = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !page_ends(&doc, *id, &mut forms) {
                return None;
            }
            let mut text = String::new();
            let mut output = pdf_extract::PlainTextOutput::new(&mut text);
            pdf_extract::output_doc_page(&doc, &mut output, *number).ok()?;
            Some(text)
        }));
        let Ok(Some(text)) = page else {
            data.unreadable_pages.push(at);
            continue;
        };
        let text = text.trim_matches('\n').trim_end();
        if !text.is_empty() {
            let gap = if data.text.is_empty() { "" } else { "\n\n" };
            let room = part.max_chars.saturating_sub(data.char_count + gap.len());
            let (text, cut) = cap_text(text.to_string(), room);
            if !text.is_empty() {
                data.text.push_str(gap);
                data.text.push_str(&text);
                data.char_count += gap.len() + text.chars().count();
            }
            if cut {
                data.text_truncated = true;
                break;
            }
        }
        data.last_page_read = at;
    }
    Ok(data)
}

/// Refuses a file with a part that unpacks to more than
/// [`MAX_UNPACKED_BYTES`]. Looks for packed data itself: some of it is
/// unpacked while the file is being opened.
fn check_unpacked_size(bytes: &[u8], stop: &AtomicBool) -> Result<(), String> {
    let mut from = 0;
    while let Some(found) = memchr::memmem::find(&bytes[from..], b"stream") {
        let mut at = from + found + b"stream".len();
        from = at;
        at += bytes[at..].iter().take(2).take_while(|b| matches!(b, b'\r' | b'\n')).count();
        // How zlib data begins.
        let Some([first, second]) = bytes.get(at..at + 2) else { continue };
        if first & 0x0f != 8 || (u32::from(*first) * 256 + u32::from(*second)) % 31 != 0 {
            continue;
        }
        let mut packed = flate2::read::ZlibDecoder::new(&bytes[at..]);
        let mut block = [0u8; 64 * 1024];
        while let Ok(1..) = packed.read(&mut block) {
            if packed.total_out() > MAX_UNPACKED_BYTES {
                return Err(format!("the PDF unpacks to more than {} MB", MAX_UNPACKED_BYTES >> 20));
            }
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".to_string());
            }
        }
        from = at + packed.total_in() as usize;
    }
    Ok(())
}

/// How deep drawings may nest, and how many steps a page may take in all.
const MAX_FORM_DEPTH: usize = 20;
const MAX_PAGE_STEPS: usize = 2_000_000;
/// How long a chain of parents may be (as in `lopdf`'s own page tree).
const MAX_PARENTS: usize = 256;

/// The names of what a drawing draws, and how many steps it takes itself.
type Drawn = (Vec<Vec<u8>>, usize);

/// What each drawing draws in turn, looked up once.
struct Forms<'a> {
    doc: &'a Document,
    seen: HashMap<ObjectId, std::rc::Rc<Drawn>>,
}

impl<'a> Forms<'a> {
    fn new(doc: &'a Document) -> Self {
        Self { doc, seen: HashMap::new() }
    }

    fn drawn_by(content: &[u8]) -> Drawn {
        let Ok(content) = lopdf::content::Content::decode(content) else {
            return (Vec::new(), 1);
        };
        let names = content
            .operations
            .iter()
            .filter(|op| op.operator == "Do")
            .filter_map(|op| op.operands.first()?.as_name().ok().map(<[u8]>::to_vec))
            .collect();
        (names, content.operations.len() + 1)
    }

    /// Whether drawing `names` comes to an end within the limits.
    fn end(
        &mut self,
        names: &[Vec<u8>],
        resources: &'a Dictionary,
        depth: usize,
        steps: &mut usize,
    ) -> bool {
        let doc = self.doc;
        let resolve = |dict: &'a Dictionary, key: &[u8]| {
            dict.get(key).ok().and_then(|o| doc.dereference(o).ok())
        };
        let Some(objects) = resolve(resources, b"XObject").and_then(|(_, o)| o.as_dict().ok())
        else {
            return true;
        };
        for name in names {
            let Some((Some(id), object)) = resolve(objects, name) else { continue };
            let Ok(form) = object.as_stream() else { continue };
            let drawn = match self.seen.get(&id) {
                Some(drawn) => std::rc::Rc::clone(drawn),
                None => {
                    let content =
                        form.decompressed_content().unwrap_or_else(|_| form.content.clone());
                    let drawn = std::rc::Rc::new(Self::drawn_by(&content));
                    self.seen.insert(id, std::rc::Rc::clone(&drawn));
                    drawn
                }
            };
            *steps += drawn.1;
            if depth >= MAX_FORM_DEPTH || *steps > MAX_PAGE_STEPS {
                return false;
            }
            let own = resolve(&form.dict, b"Resources")
                .and_then(|(_, o)| o.as_dict().ok())
                .unwrap_or(resources);
            if !self.end(&drawn.0, own, depth + 1, steps) {
                return false;
            }
        }
        true
    }
}

/// Whether reading the page comes to an end: its parents don't go in a circle
/// and its drawings don't draw themselves.
fn page_ends<'a>(doc: &'a Document, page: ObjectId, forms: &mut Forms<'a>) -> bool {
    let Ok(dict) = doc.get_dictionary(page) else { return false };
    let mut resources = None;
    let mut at = Some(dict);
    for _ in 0..MAX_PARENTS {
        let Some(dict) = at else { break };
        resources = resources.or_else(|| {
            let (_, found) = doc.dereference(dict.get(b"Resources").ok()?).ok()?;
            found.as_dict().ok()
        });
        at = dict
            .get(b"Parent")
            .and_then(lopdf::Object::as_reference)
            .and_then(|id| doc.get_dictionary(id))
            .ok();
    }
    if at.is_some() {
        return false;
    }
    let (Some(resources), Ok(content)) = (resources, doc.get_page_content(page)) else {
        return true;
    };
    let (names, mut steps) = Forms::drawn_by(&content);
    forms.end(&names, resources, 0, &mut steps)
}

/// Truncate extracted text to `max` characters at a char boundary.
fn cap_text(s: String, max: usize) -> (String, bool) {
    if s.chars().count() <= max {
        return (s, false);
    }
    (s.chars().take(max).collect(), true)
}

fn parse_max_chars(input: &Value) -> Result<usize, String> {
    Ok(whole_number(input, "max_chars", DEFAULT_MAX_CHARS)?.min(HARD_MAX_CHARS))
}

fn fail(tool: ToolId, detail: String) -> ToolOutcome {
    ToolOutcome::Failed(aivyx_core::AivyxError::Tool { tool, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cap_text_truncates() {
        let (t, trunc) = cap_text("héllo wörld".to_string(), 5);
        assert_eq!(t.chars().count(), 5);
        assert!(trunc);
        let (t2, trunc2) = cap_text("short".to_string(), 100);
        assert_eq!(t2, "short");
        assert!(!trunc2);
    }

    #[test]
    fn non_pdf_bytes_are_rejected() {
        let part = PdfPart::parse(&json!({})).unwrap();
        let stop = AtomicBool::new(false);
        assert!(parse_pdf(b"definitely not a pdf", &part, &stop).is_err());
    }

    #[test]
    fn max_chars_parsing_and_ceiling() {
        assert_eq!(parse_max_chars(&json!({})).unwrap(), DEFAULT_MAX_CHARS);
        assert_eq!(parse_max_chars(&json!({"max_chars": 10})).unwrap(), 10);
        assert_eq!(
            parse_max_chars(&json!({"max_chars": 99_999_999})).unwrap(),
            HARD_MAX_CHARS
        );
        assert!(parse_max_chars(&json!({"max_chars": "lots"})).is_err());
    }

    #[test]
    fn pages_are_counted_from_one_and_in_order() {
        let part = PdfPart::parse(&json!({"first_page": 2.0, "last_page": 3})).unwrap();
        assert_eq!((part.first_page, part.last_page), (2, 3));
        assert!(PdfPart::parse(&json!({"first_page": 3, "last_page": 2})).is_err());
    }

    #[test]
    fn tool_metadata_is_sound() {
        let dir = std::env::temp_dir();
        let sb = ReaderSandbox::new(&dir, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataPdfTool::new(sb);
        assert_eq!(tool.name(), "data.pdf");
        assert!(!tool.description().is_empty());
        assert_eq!(tool.input_schema()["type"], "object");
        assert_eq!(tool.required_scope(&json!({"path": "x.pdf"})).base(), "fs.read");
    }
}

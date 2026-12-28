//! `data.pdf.write` — lay text out into a new, real PDF.
//!
//! Chapter Sheaf SH.6. The write-side symmetric to `data.pdf` (SH.3):
//! the reader extracts a PDF's text layer; this tool constructs a new
//! one. Reuses the **existing `fs.write` capability** via
//! [`crate::sandbox::ReaderSandbox::scope_for_write`] — no new
//! capability base, no new I/O reach.
//!
//! Deliberately modest, matching the reader's own "text layer only, no
//! OCR" honesty: one Helvetica font, word-wrap and automatic pagination onto
//! US-Letter pages. No images, tables, or rich formatting — for anything
//! beyond plain text, write Markdown via `fs.write` instead.
//!
//! Helvetica is one of the fonts every PDF reader brings, and in a PDF it has
//! the 220 or so characters of Windows-1252: Western European letters and the
//! usual punctuation. Text in another script is refused rather than garbled;
//! emoji and the like are left out, and the answer says which.
//!
//! ## Tool surface
//!
//! - `data.pdf.write` — `{path: string (required), title?: string,
//!   text: string (required), overwrite?: bool (default false)}` →
//!   `{path, page_count, left_out?}`.

use async_trait::async_trait;
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use serde_json::{json, Value};

use aivyx_capability::Scope;
use aivyx_core::{AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification};

use unicode_normalization::UnicodeNormalization;

use crate::sandbox::{off_thread, ReaderSandbox};

/// US Letter in points (matches the existing lopdf test fixture).
const PAGE_WIDTH: f32 = 612.0;
const PAGE_HEIGHT: f32 = 792.0;
const MARGIN: f32 = 72.0; // 1 inch
const BODY_FONT_SIZE: f32 = 11.0;
const TITLE_FONT_SIZE: f32 = 16.0;
const LINE_HEIGHT: f32 = 14.0;
const TITLE_LINE_HEIGHT: f32 = 20.0;
/// Hard cap on generated pages — bounds a pathological huge `text` input.
const MAX_PAGES: usize = 200;

pub struct DataPdfWriteTool {
    id: ToolId,
    schema: Value,
    sandbox: ReaderSandbox,
}

impl DataPdfWriteTool {
    pub fn new(sandbox: ReaderSandbox) -> Self {
        Self {
            id: ToolId::new(),
            schema: schema(),
            sandbox,
        }
    }
}

#[async_trait]
impl Tool for DataPdfWriteTool {
    fn id(&self) -> ToolId {
        self.id
    }
    fn name(&self) -> &str {
        "data.pdf.write"
    }
    /// Writes a real PDF file under fs_root via `fs.write` — checkpoint
    /// before every call, same as FsWriteTool/FsDeleteTool/ShellExecTool.
    fn mutates_fs_root(&self) -> bool {
        true
    }
    fn description(&self) -> &str {
        "Lay plain text out into a new PDF under the agent's sandbox \
         root. Input: `{path: string (required), title: string \
         (optional), text: string (required), overwrite: bool \
         (optional, default false — required to replace an existing \
         file)}`. Returns `{path, page_count}`, and `left_out` with the \
         characters the font doesn't have (emoji). Single Helvetica \
         font with Western European letters, word-wrap, automatic \
         pagination — no images, tables, rich formatting or other \
         scripts; for anything beyond that write Markdown via fs.write \
         instead. Scope: `fs.write` (same \
         sandbox as fs.write)."
    }
    fn input_schema(&self) -> &Value {
        &self.schema
    }
    fn required_scope(&self, input: &Value) -> Scope {
        self.sandbox.scope_for_write(input)
    }
    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let title = input.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let text = match input.get("text").and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => s.to_string(),
            _ => {
                return fail(
                    self.id,
                    "data.pdf.write: input must have a non-empty string `text` field"
                        .to_string(),
                )
            }
        };

        let built = off_thread(move |_| {
            let mut left_out = Vec::new();
            let title = encode(&title, &mut left_out)?;
            let text = encode(&text, &mut left_out)?;
            let pages = paginate(&title, &text);
            if pages.len() > MAX_PAGES {
                return Err(format!(
                    "text needs {} pages, exceeds the {MAX_PAGES} limit",
                    pages.len()
                ));
            }
            Ok((build_pdf(&pages)?, pages.len(), left_out))
        });
        let (bytes, page_count, left_out) = match built.await {
            Ok(b) => b,
            Err(e) => return fail(self.id, format!("data.pdf.write: {e}")),
        };

        let (tmp_path, final_path) = match self.sandbox.resolve_write_target(&input, self.id, self.name()) {
            Ok(paths) => paths,
            Err(outcome) => return outcome,
        };
        if let Err(outcome) = ReaderSandbox::commit_write(&tmp_path, &final_path, &bytes, self.id) {
            return outcome;
        }

        let mut output = json!({
            "path": final_path.display().to_string(),
            "page_count": page_count,
        });
        if !left_out.is_empty() {
            output["left_out"] = left_out.iter().map(char::to_string).collect();
        }
        ToolOutcome::Completed { output, verified: Verification::NotApplicable }
    }
}

/// Windows-1252 (a PDF's `WinAnsiEncoding`) from 0x80 to 0x9f; from 0xa0 on it
/// is Unicode's own order. `\0` where it has nothing.
const HIGH: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘',
    '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// How wide each character is, in thousandths of the font size, from 0x20 on:
/// Adobe's published measurements for Helvetica.
#[rustfmt::skip]
const WIDTHS: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 0,
    556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0,
    0, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667,
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,
    400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];

fn width(byte: u8) -> u32 {
    byte.checked_sub(0x20).map_or(0, |i| u32::from(WIDTHS[usize::from(i)]))
}

/// `text` in the font's encoding, line breaks kept. What it lacks is written
/// another way where there is one, or added to `left_out`; letters it lacks
/// are an error, since the text would lose its words.
fn encode(text: &str, left_out: &mut Vec<char>) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len());
    let mut missing: Vec<char> = Vec::new();
    // A letter and its accent as one character.
    for c in text.nfc() {
        let other: &[u8] = match c {
            // Only says where a word may be broken.
            '\u{ad}' => b"",
            '\n' | ' '..='~' | '\u{a0}'..='ÿ' => {
                out.push(c as u8);
                continue;
            }
            '\t' => b"    ",
            // Spaces and dashes of other widths.
            '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => b" ",
            '\u{2010}' | '\u{2011}' | '\u{2212}' => b"-",
            '\u{2028}' | '\u{2029}' => b"\n",
            '→' | '⇒' => b"->",
            '←' | '⇐' => b"<-",
            '≤' => b"<=",
            '≥' => b">=",
            '≠' => b"!=",
            '′' => b"'",
            '″' => b"\"",
            '☐' => b"[ ]",
            '☑' | '☒' => b"[x]",
            '◦' | '‣' | '▪' | '●' | '■' => &[0x95],
            // Marks that show nothing themselves.
            c if c.is_control() => b"",
            '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' => b"",
            c => match HIGH.iter().position(|h| *h == c) {
                Some(i) => {
                    out.push(0x80 + i as u8);
                    continue;
                }
                None => {
                    let list = if c.is_alphanumeric() { &mut missing } else { &mut *left_out };
                    if !list.contains(&c) && list.len() < 20 {
                        list.push(c);
                    }
                    b""
                }
            },
        };
        out.extend_from_slice(other);
    }
    if missing.is_empty() {
        return Ok(out);
    }
    Err(format!(
        "the PDF font has only Western European letters, not {}. Write the text as Markdown or \
         HTML with fs.write instead, or rewrite it without them",
        missing.iter().map(char::to_string).collect::<Vec<_>>().join(" ")
    ))
}

/// One line on one page, in the font's encoding (the title renders larger
/// than body lines).
struct PageLine {
    text: Vec<u8>,
    font_size: f32,
    height: f32,
}

/// Word-wrap at the page's width for `font_size`. A line keeps its indent, and
/// so do the lines it wraps onto; a word wider than the page is cut.
fn wrap_text(text: &[u8], font_size: f32) -> Vec<Vec<u8>> {
    let room = ((PAGE_WIDTH - 2.0 * MARGIN) * 1000.0 / font_size) as u32;
    let mut out = Vec::new();
    for paragraph in text.split(|b| *b == b'\n') {
        let spaces = paragraph.iter().take_while(|b| **b == b' ').count();
        if spaces == paragraph.len() {
            out.push(Vec::new());
            continue;
        }
        // An indent past half the page would leave no room for words.
        let indent = spaces.min((room / 2 / width(b' ')) as usize);
        let indent_width = indent as u32 * width(b' ');
        let fresh = || (vec![b' '; indent], indent_width);
        let (mut line, mut used) = fresh();
        for word in paragraph[spaces..].split(|b| *b == b' ').filter(|w| !w.is_empty()) {
            let word_width: u32 = word.iter().map(|b| width(*b)).sum();
            let has_words = line.len() > indent;
            if has_words && used + width(b' ') + word_width > room {
                out.push(std::mem::take(&mut line));
                (line, used) = fresh();
            } else if has_words {
                line.push(b' ');
                used += width(b' ');
            }
            for b in word {
                if used + width(*b) > room {
                    out.push(std::mem::take(&mut line));
                    (line, used) = fresh();
                }
                line.push(*b);
                used += width(*b);
            }
        }
        out.push(line);
    }
    out
}

/// Lay the title (if any) and the text out over as many pages as they need.
fn paginate(title: &[u8], text: &[u8]) -> Vec<Vec<PageLine>> {
    let mut lines = Vec::new();
    if !title.is_empty() {
        for text in wrap_text(title, TITLE_FONT_SIZE) {
            lines.push(PageLine { text, font_size: TITLE_FONT_SIZE, height: TITLE_LINE_HEIGHT });
        }
        lines.push(PageLine { text: Vec::new(), font_size: BODY_FONT_SIZE, height: LINE_HEIGHT });
    }
    for text in wrap_text(text, BODY_FONT_SIZE) {
        lines.push(PageLine { text, font_size: BODY_FONT_SIZE, height: LINE_HEIGHT });
    }
    let mut pages = vec![Vec::new()];
    let mut left = PAGE_HEIGHT - 2.0 * MARGIN;
    for line in lines {
        if line.height > left {
            pages.push(Vec::new());
            left = PAGE_HEIGHT - 2.0 * MARGIN;
        }
        left -= line.height;
        pages.last_mut().expect("there is always a page").push(line);
    }
    pages
}

/// Build the actual PDF bytes: one Type1 Helvetica font resource
/// shared by every page's content stream (only the `Tf` size argument
/// varies for the title), one Page object per pagination chunk.
fn build_pdf(pages: &[Vec<PageLine>]) -> Result<Vec<u8>, String> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        // Without it, anything but plain ASCII shows as something else.
        "Encoding" => "WinAnsiEncoding",
    });
    let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });

    let mut page_ids = Vec::with_capacity(pages.len());
    for page_lines in pages {
        let mut operations = vec![Operation::new("BT", vec![])];
        let mut first_line = true;
        for line in page_lines {
            operations.push(Operation::new("Tf", vec!["F1".into(), line.font_size.into()]));
            if first_line {
                operations.push(Operation::new("Td", vec![MARGIN.into(), (PAGE_HEIGHT - MARGIN).into()]));
                first_line = false;
            } else {
                operations.push(Operation::new("Td", vec![0.into(), (-line.height).into()]));
            }
            if !line.text.is_empty() {
                operations.push(Operation::new(
                    "Tj",
                    vec![Object::string_literal(line.text.clone())],
                ));
            }
        }
        operations.push(Operation::new("ET", vec![]));
        let content = Content { operations };
        let content_bytes = content.encode().map_err(|e| format!("content stream encode: {e}"))?;
        let content_id = doc.add_object(Stream::new(dictionary! {}, content_bytes));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), PAGE_WIDTH.into(), PAGE_HEIGHT.into()],
        });
        page_ids.push(page_id);
    }

    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => page_ids.iter().map(|id| (*id).into()).collect::<Vec<_>>(),
            "Count" => page_ids.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);

    let mut buf = Vec::new();
    doc.save_to(&mut buf).map_err(|e| format!("cannot serialize PDF: {e}"))?;
    Ok(buf)
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "description": "Where to write the PDF, under the sandbox root." },
            "title": { "type": "string", "description": "Optional title, rendered larger at the top of page one." },
            "text": { "type": "string", "minLength": 1, "description": "Body text. Newlines start new paragraphs; long lines word-wrap automatically." },
            "overwrite": { "type": "boolean", "description": "Must be true to replace an existing file (default false)." },
            "confirmed": { "type": "boolean", "description": "Set only by Aivyx PA after the operator approves replacing an existing file." }
        },
        "required": ["path", "text"],
        "additionalProperties": false
    })
}

fn fail(tool: ToolId, detail: String) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool { tool, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn a_wrapped_paragraph_keeps_its_words_and_its_indent() {
        let words = "the quick brown fox jumps over the lazy dog ".repeat(10);
        let lines = wrap_text(format!("  {words}").as_bytes(), BODY_FONT_SIZE);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| l.starts_with(b"  t") || l.starts_with(b"  ")));
        let back: Vec<_> = lines.iter().map(|l| String::from_utf8_lossy(&l[2..])).collect();
        assert_eq!(back.join(" "), words.trim_end());
    }

    #[test]
    fn wrap_text_cuts_a_word_wider_than_the_page_and_keeps_empty_lines() {
        let lines = wrap_text("x".repeat(500).as_bytes(), BODY_FONT_SIZE);
        assert!(lines.len() > 1);
        assert_eq!(lines.concat().len(), 500);
        assert_eq!(wrap_text(b"first\n\nsecond", 11.0), [&b"first"[..], b"", b"second"]);
        // An indent wider than the page still leaves room for the word.
        let lines = wrap_text(format!("{}word", " ".repeat(9000)).as_bytes(), BODY_FONT_SIZE);
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn paginate_splits_long_content_across_multiple_pages() {
        let text: Vec<String> = (0..200).map(|i| format!("line {i}")).collect();
        let pages = paginate(b"Report", text.join("\n").as_bytes());
        assert!(pages.len() > 1, "200 lines must not fit on one page");
        // Every line once, the title and the empty line under it.
        assert_eq!(pages.iter().map(Vec::len).sum::<usize>(), 200 + 2);
        for page in &pages {
            assert!(page.iter().map(|l| l.height).sum::<f32>() <= PAGE_HEIGHT - 2.0 * MARGIN);
        }
    }

    #[test]
    fn every_character_the_font_has_is_measured() {
        for b in (0x20..0x7f).chain(0xa0..=0xff) {
            assert!(width(b) > 0, "{b:#x}");
        }
        for (i, c) in HIGH.iter().enumerate() {
            assert_eq!(width(0x80 + i as u8) > 0, *c != '\0', "{c}");
        }
    }

    #[test]
    fn build_pdf_produces_bytes_lopdf_can_reopen() {
        let bytes = build_pdf(&paginate(b"Title", b"hello")).expect("build");
        assert!(lopdf::Document::load_mem(&bytes).is_ok());
    }

    fn scratch_root() -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aivyx-pdfwrite-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct NoopChannel;
    #[async_trait]
    impl aivyx_core::ChannelContext for NoopChannel {
        fn channel_name(&self) -> &str {
            "test"
        }
        fn platform(&self) -> aivyx_core::ChannelPlatform {
            aivyx_core::ChannelPlatform::Local
        }
        fn trust_tier(&self) -> aivyx_capability::TrustTier {
            aivyx_capability::TrustTier::Trusted
        }
        fn session_id(&self) -> aivyx_core::SessionId {
            aivyx_core::SessionId::new()
        }
        async fn stream_event(
            &self,
            _: aivyx_core::StreamEvent<'_>,
        ) -> Result<(), aivyx_core::ChannelError> {
            Ok(())
        }
        async fn finalize(
            &self,
            _: &aivyx_core::TurnOutcome,
        ) -> Result<(), aivyx_core::ChannelError> {
            Ok(())
        }
        fn cancellation_token(&self) -> aivyx_core::CancellationToken {
            aivyx_core::CancellationToken::new()
        }
    }
    struct NoopAudit;
    impl aivyx_core::AuditHook for NoopAudit {
        fn on_event(&self, _: aivyx_core::AuditTag) {}
    }

    #[tokio::test]
    async fn writes_a_real_pdf_the_reader_can_extract() {
        let root = scratch_root();
        let sandbox = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataPdfWriteTool::new(sandbox);
        let channel = NoopChannel;
        let audit = NoopAudit;
        let cancellation = aivyx_core::CancellationToken::new();
        let ctx = ToolContext {
            agent_id: aivyx_core::AgentId::new(),
            session_id: aivyx_core::SessionId::new(),
            turn_id: aivyx_core::TurnId::new(),
            channel: &channel,
            audit: &audit,
            cancellation: &cancellation,
            message_origin: aivyx_core::MessageOrigin::Operator,
        };

        let out = tool
            .execute(
                json!({"path": "report.pdf", "title": "Weekly Report", "text": "Hello Sheaf PDF writer."}),
                &ctx,
            )
            .await;
        let ToolOutcome::Completed { output, .. } = out else {
            panic!("expected Completed, got {out:?}");
        };
        assert_eq!(output["page_count"], 1);

        let bytes = std::fs::read(root.join("report.pdf")).unwrap();
        let extracted = pdf_extract::extract_text_from_mem(&bytes).unwrap();
        assert!(extracted.contains("Hello Sheaf PDF writer"));
    }

    /// With confirm-first on, replacing an existing file needs `overwrite`
    /// AND the operator's `confirmed` (set by the agent once approved):
    /// without it the writer asks (`RequiresEscalation`).
    #[tokio::test]
    async fn replacing_a_file_under_confirm_first_asks_then_runs_when_confirmed() {
        let root = scratch_root();
        std::fs::write(root.join("report.pdf"), b"the operator's file").unwrap();
        let tool =
            DataPdfWriteTool::new(ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap().with_confirm_destructive(true));
        let (channel, audit) = (NoopChannel, NoopAudit);
        let cancellation = aivyx_core::CancellationToken::new();
        let ctx = ToolContext {
            agent_id: aivyx_core::AgentId::new(),
            session_id: aivyx_core::SessionId::new(),
            turn_id: aivyx_core::TurnId::new(),
            channel: &channel,
            audit: &audit,
            cancellation: &cancellation,
            message_origin: aivyx_core::MessageOrigin::Operator,
        };
        let asked = tool
            .execute(json!({"path": "report.pdf", "text": "new", "overwrite": true}), &ctx)
            .await;
        assert!(matches!(asked, ToolOutcome::RequiresEscalation { .. }), "{asked:?}");
        assert_eq!(std::fs::read(root.join("report.pdf")).unwrap(), b"the operator's file");
        let ran = tool
            .execute(
                json!({"path": "report.pdf", "text": "new", "overwrite": true, "confirmed": true}),
                &ctx,
            )
            .await;
        assert!(matches!(ran, ToolOutcome::Completed { .. }), "{ran:?}");
    }

    #[test]
    fn tool_metadata_is_sound() {
        let dir = std::env::temp_dir();
        let sb = ReaderSandbox::new(&dir, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataPdfWriteTool::new(sb);
        assert_eq!(tool.name(), "data.pdf.write");
        assert!(!tool.description().is_empty());
        assert_eq!(tool.input_schema()["type"], "object");
        assert_eq!(
            tool.required_scope(&json!({"path": "x.pdf"})).base(),
            "fs.write"
        );
    }

    #[test]
    fn data_pdf_write_mutates_fs_root() {
        let dir = std::env::temp_dir();
        let sb = ReaderSandbox::new(&dir, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let tool = DataPdfWriteTool::new(sb);
        assert!(tool.mutates_fs_root());
    }
}

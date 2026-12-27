//! The document tools on the files people really have: dates, other
//! encodings, long and damaged files, and text beyond plain English.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use aivyx_dataread::{
    DataCsvTool, DataPdfTool, DataPdfWriteTool, DataXlsxTool, DataXlsxWriteTool, ReaderSandbox,
};
use aivyx_tool::test_support::{call_err, call_ok};
use serde_json::json;

struct Folder {
    outer: PathBuf,
    root: PathBuf,
}

impl Folder {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let outer = std::env::temp_dir().join(format!(
            "aivyx-documents-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
        ));
        let root = outer.join("root");
        std::fs::create_dir_all(&root).unwrap();
        Self { outer, root }
    }
    fn sandbox(&self) -> ReaderSandbox {
        ReaderSandbox::new(&self.root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap()
    }
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.outer);
    }
}

// ---- writing where it shouldn't -----------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn a_refused_write_leaves_no_folders_outside_the_root() {
    let f = Folder::new();
    let outside = f.outer.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.root.join("link")).unwrap();
    let tool = DataPdfWriteTool::new(f.sandbox());
    let err = call_err(&tool, json!({"path": "link/new/a.pdf", "text": "x"})).await;
    assert!(err.contains("escapes"), "{err}");
    assert!(!outside.join("new").exists());
}

#[tokio::test]
async fn a_write_that_cannot_work_makes_no_folders() {
    let f = Folder::new();
    let tool = DataXlsxWriteTool::new(f.sandbox());
    let err =
        call_err(&tool, json!({"path": "new/a.xlsx", "sheet_name": "a/b", "rows": [["x"]]})).await;
    assert!(err.contains("sheet name"), "{err}");
    assert!(!f.root.join("new").exists());
}

// ---- data.csv -----------------------------------------------------------

#[tokio::test]
async fn csv_reads_files_saved_by_excel() {
    let f = Folder::new();
    let tool = DataCsvTool::new(f.sandbox());
    f.file("latin.csv", b"name,price\nCaf\xe9,5\x80\n");
    let out = call_ok(&tool, json!({"path": "latin.csv"})).await;
    assert_eq!(out["rows"], json!([["Café", "5€"]]));

    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend("name\tcity\nAda\tKöln\n".encode_utf16().flat_map(u16::to_le_bytes));
    f.file("unicode.txt", &utf16);
    let out = call_ok(&tool, json!({"path": "unicode.txt", "delimiter": "\t"})).await;
    assert_eq!(out["headers"], json!(["name", "city"]));
    assert_eq!(out["rows"], json!([["Ada", "Köln"]]));

    f.file("bom.csv", "\u{feff}name,city\nAda,Köln\n".as_bytes());
    let out = call_ok(&tool, json!({"path": "bom.csv"})).await;
    assert_eq!(out["headers"], json!(["name", "city"]));
}

#[tokio::test]
async fn csv_finds_the_separator_when_none_is_given() {
    let f = Folder::new();
    let tool = DataCsvTool::new(f.sandbox());
    f.file("semi.csv", b"name;price\nTea;1,50\n");
    let out = call_ok(&tool, json!({"path": "semi.csv"})).await;
    assert_eq!(out["headers"], json!(["name", "price"]));
    assert_eq!(out["rows"], json!([["Tea", "1,50"]]));
    // A separator inside quotes doesn't count.
    f.file("quoted.csv", b"\"a;b;c\",d\n1,2\n");
    let out = call_ok(&tool, json!({"path": "quoted.csv"})).await;
    assert_eq!(out["headers"], json!(["a;b;c", "d"]));
}

#[tokio::test]
async fn csv_can_be_read_in_parts() {
    let f = Folder::new();
    let tool = DataCsvTool::new(f.sandbox());
    f.file("a.csv", b"n\n1\n2\n3\n4\n5\n");
    let out = call_ok(&tool, json!({"path": "a.csv", "skip_rows": 2, "max_rows": 2.0})).await;
    assert_eq!(out["headers"], json!(["n"]));
    assert_eq!(out["rows"], json!([["3"], ["4"]]));
    assert_eq!(out["row_count"], 2);
    assert_eq!(out["total_rows"], 5);
    assert_eq!(out["truncated"], true);
    let out = call_ok(&tool, json!({"path": "a.csv", "skip_rows": 4})).await;
    assert_eq!(out["rows"], json!([["5"]]));
    assert_eq!(out["truncated"], false);
    let err = call_err(&tool, json!({"path": "a.csv", "max_rows": -1})).await;
    assert!(err.contains("data.csv: `max_rows`"), "{err}");
}

// ---- data.xlsx ----------------------------------------------------------

fn workbook(path: &Path, fill: impl FnOnce(&mut rust_xlsxwriter::Worksheet)) {
    let mut wb = rust_xlsxwriter::Workbook::new();
    fill(wb.add_worksheet());
    wb.save(path).unwrap();
}

#[tokio::test]
async fn xlsx_gives_dates_as_dates() {
    use rust_xlsxwriter::{ExcelDateTime, Format};
    let f = Folder::new();
    workbook(&f.root.join("d.xlsx"), |s| {
        let day = Format::new().set_num_format("yyyy-mm-dd");
        let moment = Format::new().set_num_format("yyyy-mm-dd hh:mm");
        let time = Format::new().set_num_format("hh:mm");
        let long = Format::new().set_num_format("[h]:mm:ss");
        s.write_with_format(0, 0, ExcelDateTime::from_ymd(2026, 3, 1).unwrap(), &day).unwrap();
        let at = ExcelDateTime::from_ymd(2026, 3, 1).unwrap().and_hms(14, 30, 0).unwrap();
        s.write_with_format(0, 1, &at, &moment).unwrap();
        s.write_with_format(0, 2, ExcelDateTime::from_hms(9, 15, 0).unwrap(), &time).unwrap();
        s.write_with_format(0, 3, 1.5, &long).unwrap();
        s.write_number(0, 4, 0.25).unwrap();
    });
    let tool = DataXlsxTool::new(f.sandbox());
    let out = call_ok(&tool, json!({"path": "d.xlsx", "has_headers": false})).await;
    assert_eq!(
        out["rows"],
        json!([["2026-03-01", "2026-03-01T14:30:00", "09:15:00", "36:00:00", "0.25"]])
    );
}

#[tokio::test]
async fn xlsx_can_be_read_in_parts_and_keeps_its_empty_rows() {
    let f = Folder::new();
    workbook(&f.root.join("p.xlsx"), |s| {
        s.write_string(0, 0, "n").unwrap();
        s.write_string(0, 1, "note").unwrap();
        for i in [1u32, 2, 4, 5] {
            s.write_number(i, 0, i).unwrap();
        }
    });
    let tool = DataXlsxTool::new(f.sandbox());
    let out = call_ok(&tool, json!({"path": "p.xlsx", "skip_rows": 1, "max_rows": 3})).await;
    assert_eq!(out["headers"], json!(["n", "note"]));
    assert_eq!(out["rows"], json!([["2", ""], ["", ""], ["4", ""]]));
    assert_eq!(out["total_rows"], 5);
    assert_eq!(out["truncated"], true);
}

#[tokio::test]
async fn xlsx_with_a_stray_far_cell_still_reads() {
    let f = Folder::new();
    workbook(&f.root.join("far.xlsx"), |s| {
        s.write_string(0, 0, "a").unwrap();
        s.write_string(1, 0, "b").unwrap();
        s.write_string(1_048_575, 16_383, "stray").unwrap();
    });
    let tool = DataXlsxTool::new(f.sandbox());
    let out = call_ok(&tool, json!({"path": "far.xlsx", "max_rows": 2})).await;
    assert_eq!(out["headers"][0], "a");
    assert_eq!(out["rows"][0][0], "b");
    assert_eq!(out["truncated"], true);
}

#[tokio::test]
async fn a_spreadsheet_that_unpacks_to_gigabytes_is_refused() {
    use std::io::Write;
    let f = Folder::new();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(f.root.join("bomb.xlsx")).unwrap());
    zip.start_file("xl/sharedStrings.xml", zip::write::SimpleFileOptions::default()).unwrap();
    let blank = vec![b' '; 1 << 20];
    for _ in 0..600 {
        zip.write_all(&blank).unwrap();
    }
    zip.finish().unwrap();
    let tool = DataXlsxTool::new(f.sandbox());
    let err = call_err(&tool, json!({"path": "bomb.xlsx"})).await;
    assert!(err.contains("unpacks to more than"), "{err}");
}

#[tokio::test]
async fn an_old_spreadsheet_format_says_what_to_do() {
    let f = Folder::new();
    f.file("old.xls", &[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0, 0]);
    let err = call_err(&DataXlsxTool::new(f.sandbox()), json!({"path": "old.xls"})).await;
    assert!(err.contains("save it as .xlsx"), "{err}");
}

// ---- data.xlsx.write ----------------------------------------------------

#[tokio::test]
async fn xlsx_write_keeps_numbers_as_numbers() {
    use calamine::{Data, Reader};
    let f = Folder::new();
    let tool = DataXlsxWriteTool::new(f.sandbox());
    let out = call_ok(
        &tool,
        json!({"path": "n.xlsx", "headers": ["what", "eur", "paid", "id"],
               "rows": [["Tea", 1.5, true, "007"], ["Milk", 2, null, 9007199254740993u64]]}),
    )
    .await;
    assert_eq!(out["row_count"], 2);
    let mut wb: calamine::Xlsx<_> = calamine::open_workbook(f.root.join("n.xlsx")).unwrap();
    let sheet = wb.worksheet_range("Sheet1").unwrap();
    let cell = |r, c| sheet.get_value((r, c)).cloned().unwrap_or(Data::Empty);
    assert_eq!(cell(1, 1), Data::Float(1.5));
    assert_eq!(cell(2, 1), Data::Float(2.0));
    assert_eq!(cell(1, 2), Data::Bool(true));
    assert_eq!(cell(1, 3), Data::String("007".into()), "text stays text");
    assert_eq!(cell(2, 2), Data::Empty);
    // Excel keeps 15 digits: a longer number stays whole only as text.
    assert_eq!(cell(2, 3), Data::String("9007199254740993".into()));
}

#[tokio::test]
async fn xlsx_write_refuses_too_many_headers() {
    let f = Folder::new();
    let headers: Vec<String> = (0..1001).map(|i| i.to_string()).collect();
    let err = call_err(
        &DataXlsxWriteTool::new(f.sandbox()),
        json!({"path": "h.xlsx", "headers": headers, "rows": []}),
    )
    .await;
    assert!(err.contains("1000"), "{err}");
}

// ---- data.pdf.write -----------------------------------------------------

async fn written(f: &Folder, input: serde_json::Value) -> serde_json::Value {
    call_ok(&DataPdfWriteTool::new(f.sandbox()), input).await;
    call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await
}

#[tokio::test]
async fn pdf_write_shows_western_european_letters_and_marks() {
    let f = Folder::new();
    let text = "Café Größe – “quoted” … 5 € • señor’s";
    let back = written(&f, json!({"path": "a.pdf", "title": "Übersicht", "text": text})).await;
    let got = back["text"].as_str().unwrap();
    assert!(got.contains(text), "{got}");
    assert!(got.contains("Übersicht"), "{got}");
    // A letter and a separate accent are the same letter.
    let back = written(
        &f,
        json!({"path": "a.pdf", "overwrite": true, "text": "Cafe\u{301} a\u{2011}b x\u{202f}y so\u{ad}ft"}),
    )
    .await;
    assert!(back["text"].as_str().unwrap().contains("Café a-b x y soft"), "{back}");
}

#[tokio::test]
async fn pdf_write_says_what_it_left_out_and_refuses_other_scripts() {
    let f = Folder::new();
    let tool = DataPdfWriteTool::new(f.sandbox());
    let out = call_ok(&tool, json!({"path": "a.pdf", "text": "Done ✅ a → b"})).await;
    assert_eq!(out["left_out"], json!(["✅"]));
    let back = call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    assert!(back["text"].as_str().unwrap().contains("a -> b"), "{back}");
    let err = call_err(&tool, json!({"path": "b.pdf", "text": "こんにちは"})).await;
    assert!(err.contains("こ") && err.contains("fs.write"), "{err}");
    assert!(!f.root.join("b.pdf").exists());
}

#[tokio::test]
async fn pdf_write_keeps_every_line_inside_the_page() {
    let f = Folder::new();
    let long_title = "A long title that goes on ".repeat(8);
    let text = format!("{}\n\n{}\n    indented", "WWWW MMMM ".repeat(60), "illi ".repeat(100));
    call_ok(
        &DataPdfWriteTool::new(f.sandbox()),
        json!({"path": "a.pdf", "title": long_title, "text": text}),
    )
    .await;
    let doc = lopdf::Document::load(f.root.join("a.pdf")).unwrap();
    let mut widest = 0.0f32;
    let mut size = 0.0f32;
    let mut lines = Vec::new();
    for page in doc.get_pages().into_values() {
        let content = lopdf::content::Content::decode(&doc.get_page_content(page).unwrap()).unwrap();
        for op in content.operations {
            match op.operator.as_str() {
                "Tf" => size = op.operands[1].as_float().unwrap(),
                "Tj" => {
                    let bytes = op.operands[0].as_str().unwrap().to_vec();
                    let width: f32 = bytes.iter().map(|b| match b {
                        b'W' => 944.0,
                        b'M' => 833.0,
                        b'i' | b'l' => 222.0,
                        b' ' => 278.0,
                        _ => 0.0,
                    }).sum::<f32>() * size / 1000.0;
                    widest = widest.max(width);
                    lines.push(String::from_utf8(bytes).unwrap());
                }
                _ => {}
            }
        }
    }
    assert!(widest <= 468.0, "a line is {widest} points wide");
    assert!(widest > 400.0, "lines fill the page: {widest}");
    assert!(lines.iter().filter(|l| l.contains("long title")).count() > 1, "{lines:?}");
    assert!(lines.contains(&"    indented".to_string()), "{lines:?}");
}

#[tokio::test]
async fn pdf_write_is_quick_on_one_very_long_word() {
    let f = Folder::new();
    let started = std::time::Instant::now();
    call_ok(
        &DataPdfWriteTool::new(f.sandbox()),
        json!({"path": "a.pdf", "text": "x".repeat(600_000)}),
    )
    .await;
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

// ---- data.pdf -----------------------------------------------------------

/// A PDF of `pages`, `None` for a page without a size (pdf-extract panics on it).
fn pdf(pages: &[Option<&str>]) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
    let mut kids: Vec<Object> = Vec::new();
    for text in pages {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![72.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(text.unwrap_or("lost"))]),
                Operation::new("ET", vec![]),
            ],
        };
        let content = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content, "Resources" => resources,
        };
        if text.is_some() {
            page.set("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()]);
        }
        kids.push(doc.add_object(page).into());
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[tokio::test]
async fn pdf_can_be_read_page_by_page() {
    let f = Folder::new();
    f.file("a.pdf", &pdf(&[Some("one"), Some("two"), Some("three")]));
    let tool = DataPdfTool::new(f.sandbox());
    let out = call_ok(&tool, json!({"path": "a.pdf", "first_page": 2, "last_page": 2})).await;
    let text = out["text"].as_str().unwrap();
    assert!(text.contains("two") && !text.contains("one") && !text.contains("three"), "{text}");
    assert_eq!(out["pages"], 3);
    let err = call_err(&tool, json!({"path": "a.pdf", "first_page": 9})).await;
    assert!(err.contains("3 pages"), "{err}");
    // A cut answer says where to go on.
    let out = call_ok(&tool, json!({"path": "a.pdf", "max_chars": 8})).await;
    assert_eq!(out["truncated"], true);
    assert!(out["last_page_read"].as_u64().unwrap() < 3, "{out}");
}

#[tokio::test]
async fn a_damaged_page_costs_only_itself() {
    let f = Folder::new();
    f.file("a.pdf", &pdf(&[Some("one"), None, Some("three")]));
    let out = call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    let text = out["text"].as_str().unwrap();
    assert!(text.contains("one") && text.contains("three"), "{text}");
    assert_eq!(out["unreadable_pages"], json!([2]));
}

#[tokio::test]
async fn a_scanned_pdf_says_so() {
    let f = Folder::new();
    f.file("a.pdf", &pdf(&[Some("")]));
    let out = call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    assert!(out["note"].as_str().unwrap().contains("scanned"), "{out}");
}

#[tokio::test]
async fn a_pdf_over_eight_megabytes_is_read_whole() {
    let f = Folder::new();
    // What pictures add to a real file.
    let mut doc = lopdf::Document::load_mem(&pdf(&[Some("big one")])).unwrap();
    doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), vec![b'x'; 9 * 1024 * 1024]));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    assert!(out.len() > 8 * 1024 * 1024);
    f.file("a.pdf", &out);
    let out = call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    assert!(out["text"].as_str().unwrap().contains("big one"), "{out}");
}

/// A PDF whose one page draws form 0 of `count`; form `i` draws the forms `uses(i)`.
fn pdf_with_forms(count: usize, uses: impl Fn(usize) -> Vec<usize>) -> Vec<u8> {
    use lopdf::content::{Content, Operation};
    use lopdf::{dictionary, Dictionary, Object, Stream};
    let mut doc = lopdf::Document::load_mem(&pdf(&[Some("page")])).unwrap();
    let ids: Vec<_> = (0..count).map(|_| doc.new_object_id()).collect();
    let mut all = Dictionary::new();
    for (i, id) in ids.iter().enumerate() {
        all.set(format!("F{i}"), Object::Reference(*id));
    }
    let resources = doc.add_object(dictionary! { "XObject" => all });
    let draw = |names: Vec<usize>| {
        let operations =
            names.iter().map(|n| Operation::new("Do", vec![format!("F{n}").as_str().into()]));
        Content { operations: operations.collect::<Vec<_>>() }.encode().unwrap()
    };
    for (i, id) in ids.iter().enumerate() {
        let dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "Resources" => resources,
            "BBox" => vec![0.into(), 0.into(), 9.into(), 9.into()],
        };
        doc.objects.insert(*id, Stream::new(dict, draw(uses(i))).into());
    }
    let page = doc.get_pages()[&1];
    let content = doc.add_object(Stream::new(Dictionary::new(), draw(vec![0])));
    let page = doc.get_object_mut(page).unwrap().as_dict_mut().unwrap();
    page.set("Contents", content);
    page.set("Resources", resources);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[tokio::test]
async fn a_pdf_that_draws_itself_without_end_is_refused() {
    let f = Folder::new();
    let tool = DataPdfTool::new(f.sandbox());
    // A form that draws itself, and one that doubles at each of 40 steps.
    f.file("loop.pdf", &pdf_with_forms(1, |_| vec![0]));
    f.file("double.pdf", &pdf_with_forms(40, |i| if i < 39 { vec![i + 1; 2] } else { vec![] }));
    for name in ["loop.pdf", "double.pdf"] {
        let out = call_ok(&tool, json!({"path": name})).await;
        assert_eq!(out["unreadable_pages"], json!([1]), "{name}: {out}");
    }
    // Forms that share one list of names without a loop are ordinary.
    f.file("fine.pdf", &pdf_with_forms(3, |i| if i < 2 { vec![i + 1] } else { vec![] }));
    let out = call_ok(&tool, json!({"path": "fine.pdf"})).await;
    assert_eq!(out["unreadable_pages"], json!([]), "{out}");
    // So is a deep nest, within the limit.
    f.file("deep.pdf", &pdf_with_forms(20, |i| if i < 19 { vec![i + 1] } else { vec![] }));
    let out = call_ok(&tool, json!({"path": "deep.pdf"})).await;
    assert_eq!(out["unreadable_pages"], json!([]), "{out}");
}

#[tokio::test]
async fn a_pdf_page_that_is_its_own_parent_is_refused() {
    let f = Folder::new();
    let mut doc = lopdf::Document::load_mem(&pdf(&[None])).unwrap();
    let page = doc.get_pages()[&1];
    doc.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("Parent", page);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    f.file("a.pdf", &out);
    let out = call_ok(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    assert_eq!(out["unreadable_pages"], json!([1]), "{out}");
}

#[tokio::test]
async fn a_pdf_that_unpacks_to_gigabytes_is_refused() {
    use std::io::Write;
    let f = Folder::new();
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let blank = vec![b' '; 1 << 20];
    for _ in 0..300 {
        packed.write_all(&blank).unwrap();
    }
    let mut doc = lopdf::Document::load_mem(&pdf(&[Some("x")])).unwrap();
    let dict = lopdf::dictionary! { "Filter" => "FlateDecode" };
    let content = doc.add_object(lopdf::Stream::new(dict, packed.finish().unwrap()));
    let page = doc.get_pages()[&1];
    doc.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("Contents", content);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    f.file("a.pdf", &out);
    let err = call_err(&DataPdfTool::new(f.sandbox()), json!({"path": "a.pdf"})).await;
    assert!(err.contains("unpacks to more than"), "{err}");
}

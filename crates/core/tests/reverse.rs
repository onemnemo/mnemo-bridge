mod common;

use std::io::Write;

use bridge_core::mnemo::{Block, BlockType, Payload, Span, TextStyle};
use bridge_core::notion::PushResult;
use common::*;
use serde_json::{json, Value};

/// Pushes block JSON that the writer's own types cannot produce, such as unmerged spans.
fn push_raw(blocks: Value) -> (FakeNotion, PushResult) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("notes.db");
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute_batch("CREATE TABLE Notes (NoteId TEXT, Json TEXT); CREATE TABLE Folders (FolderId TEXT, Json TEXT);")
        .unwrap();
    let note = json!({ "noteId": "n1", "title": "N", "blocks": blocks }).to_string();
    db.execute("INSERT INTO Notes VALUES ('n1', ?)", [note]).unwrap();
    drop(db);

    let path = dir.path().join("raw.mnemo");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, data) in [("manifest.json", b"{}".to_vec()), ("payloads/notes/notes.db", std::fs::read(&db_path).unwrap())] {
        zip.start_file(name, options).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();

    let fake = FakeNotion::default();
    let result = push_file(&fake, &path);
    (fake, result)
}

fn appended(blocks: Vec<Block>) -> (Vec<Value>, Vec<String>) {
    let (fake, result) = push_blocks(blocks);
    let out = fake.state().appended().into_iter().cloned().collect();
    (out, result.warnings)
}

/// The rich text of one paragraph made from these spans.
fn runs(spans: Vec<Span>) -> (Vec<Value>, Vec<String>) {
    let (blocks, warnings) = appended(vec![blk(BlockType::Text).spans(spans)]);
    (blocks[0]["paragraph"]["rich_text"].as_array().unwrap().clone(), warnings)
}

fn styled(style: TextStyle) -> Value {
    runs(vec![Span::styled("a", style)]).0.remove(0)
}

fn token(name: &str) -> Option<String> {
    Some(name.to_owned())
}

#[test]
fn style_flags_and_links_map_back_one_to_one() {
    let run = styled(TextStyle {
        bold: true,
        italic: true,
        underline: true,
        strikethrough: true,
        code: true,
        link_url: token("https://mnemo.one"),
        ..Default::default()
    });
    for mark in ["bold", "italic", "underline", "strikethrough", "code"] {
        assert_eq!(run["annotations"][mark], true, "{mark}");
    }
    assert_eq!(run["text"]["link"]["url"], "https://mnemo.one");
}

#[test]
fn a_run_takes_one_colour_and_a_background_wins() {
    let color = |style: TextStyle| styled(style)["annotations"]["color"].clone();
    let d = TextStyle::default;
    assert_eq!(color(TextStyle { foreground_color: token("swatch5"), ..d() }), "red");
    assert_eq!(color(TextStyle { background_color: token("swatch7"), ..d() }), "yellow_background");
    let both = TextStyle { foreground_color: token("swatch5"), background_color: token("swatch9"), ..d() };
    assert_eq!(color(both), "blue_background");
    assert_eq!(color(TextStyle { highlight: true, ..d() }), "yellow_background");
}

#[test]
fn colours_are_stable_after_one_round_trip() {
    let notion = ["gray", "brown", "orange", "yellow", "green", "blue", "purple", "pink", "red"];
    let trip = |colors: &[String]| -> Vec<String> {
        let blocks = colors
            .iter()
            .enumerate()
            .map(|(i, c)| block(&format!("b{i}"), "paragraph", json!({ "rich_text": rich_with("x", json!({ "color": c })) })))
            .collect();
        let tokens = convert(blocks).blocks;
        let spans = tokens
            .iter()
            .map(|b| {
                let foreground = b["spans"][0]["style"]["foregroundColor"].as_str().unwrap().to_owned();
                text_block("x").spans(vec![Span::styled("x", TextStyle { foreground_color: Some(foreground), ..Default::default() })])
            })
            .collect();
        let (out, _) = appended(spans);
        out.iter().map(|b| b["paragraph"]["rich_text"][0]["annotations"]["color"].as_str().unwrap().to_owned()).collect()
    };
    let once = trip(&notion.map(str::to_owned));
    assert_eq!(trip(&once), once);
}

#[test]
fn long_text_splits_at_notions_cap() {
    let (out, _) = runs(vec![Span::plain("x".repeat(4500))]);
    let sizes: Vec<usize> = out.iter().map(|r| r["text"]["content"].as_str().unwrap().len()).collect();
    assert_eq!(sizes, [2000, 2000, 500]);
}

#[test]
fn inline_equations_stay_equations_unless_too_long_for_notion() {
    let equation = |latex: String| runs(vec![Span::Equation { latex, style: Default::default() }]);
    let (short, _) = equation("e^x".into());
    assert_eq!(short[0]["type"], "equation");
    assert_eq!(short[0]["equation"]["expression"], "e^x");

    let (long, warnings) = equation("x".repeat(1500));
    assert_eq!(long[0]["type"], "text");
    assert_eq!(long[0]["annotations"]["code"], true);
    assert!(warned(&warnings, "limit of 1000"));
}

#[test]
fn headings_stop_at_the_third_level() {
    let kinds = [BlockType::Heading1, BlockType::Heading2, BlockType::Heading3, BlockType::Heading4];
    let (out, _) = appended(kinds.map(|k| blk(k).spans(vec![Span::plain("x")])).to_vec());
    let kinds: Vec<&Value> = out.iter().map(|b| &b["type"]).collect();
    assert_eq!(kinds, ["heading_1", "heading_2", "heading_3", "heading_3"]);
}

#[test]
fn checklists_code_equations_and_callouts_keep_their_details() {
    let code = Payload::Code {
        language: "csharp".into(),
        source: "var x = 1;".into(),
        wrap: false,
        numbers: false,
        caption: "sample".into(),
    };
    let (out, _) = appended(vec![
        blk(BlockType::Checklist).payload(Payload::Checklist { checked: true }),
        blk(BlockType::Code).payload(code),
        blk(BlockType::Equation).payload(Payload::Equation { latex: "E=mc^2".into() }),
        blk(BlockType::Callout).payload(Payload::Callout { emoji: "💡".into(), tone: "warn" }),
    ]);
    assert_eq!(out[0]["to_do"]["checked"], true);
    assert_eq!(out[1]["code"]["language"], "c#");
    assert_eq!(out[1]["code"]["rich_text"][0]["text"]["content"], "var x = 1;");
    assert_eq!(out[1]["code"]["caption"][0]["text"]["content"], "sample");
    assert_eq!(out[2]["equation"]["expression"], "E=mc^2");
    assert_eq!(out[3]["callout"]["icon"]["emoji"], "💡");
    assert_eq!(out[3]["callout"]["color"], "red_background");
}

#[test]
fn children_are_written_separately_not_inside_the_block() {
    let inner = blk(BlockType::BulletList).spans(vec![Span::plain("inner")]);
    let (out, _) = appended(vec![blk(BlockType::BulletList).children(vec![inner])]);
    assert_eq!(out.len(), 2);
    assert!(out[0]["bulleted_list_item"].get("children").is_none());
}

#[test]
fn a_missing_image_becomes_text_with_a_warning() {
    let payload = Payload::Image { path: "missing.png".into(), alt: "diagram".into(), width: 0, align: "left" };
    let (out, warnings) = appended(vec![blk(BlockType::Image).spans(vec![Span::plain("diagram")]).payload(payload)]);
    assert_eq!(out[0]["type"], "paragraph");
    assert!(warned(&warnings, "could not be sent"));
}

fn table(header_rows: Vec<bool>, rows: &[&[&str]]) -> Block {
    let cell = |text: &&str| blk(BlockType::TableCell).spans(vec![Span::plain(*text)]).payload(Payload::cell());
    let rows = rows.iter().map(|r| blk(BlockType::TableRow).children(r.iter().map(cell).collect())).collect();
    blk(BlockType::Table).payload(Payload::table(header_rows, vec![false, false])).children(rows)
}

#[test]
fn a_table_rides_in_one_request_with_its_header_flag() {
    let (out, warnings) = appended(vec![table(vec![true, false], &[&["Name", "Value"], &["a", "1"]])]);
    assert_eq!(out.len(), 1);
    let body = &out[0]["table"];
    assert_eq!(body["table_width"], 2);
    assert_eq!(body["has_column_header"], true);
    assert_eq!(body["has_row_header"], false);
    assert_eq!(body["children"].as_array().unwrap().len(), 2);
    assert_eq!(body["children"][0]["table_row"]["cells"][0][0]["text"]["content"], "Name");
    assert!(warnings.is_empty());
}

#[test]
fn a_header_past_the_first_row_warns() {
    let (_, warnings) = appended(vec![table(vec![false, true], &[&["a"], &["b"]])]);
    assert!(warned(&warnings, "header past its first row"));
}

#[test]
fn ragged_rows_are_padded() {
    let (out, _) = appended(vec![table(Vec::new(), &[&["a", "b"], &["only"]])]);
    assert_eq!(out[0]["table"]["children"][1]["table_row"]["cells"].as_array().unwrap().len(), 2);
}

#[test]
fn two_columns_carry_width_ratios_and_an_empty_one_gets_a_placeholder() {
    let group = |blocks| blk(BlockType::ColumnGroup).children(blocks);
    let split = blk(BlockType::TwoColumn)
        .payload(Payload::TwoColumn { split_ratio: 0.6 })
        .children(vec![group(Vec::new()), group(vec![text_block("right")])]);
    let (out, _) = appended(vec![split]);
    assert_eq!(out[0]["type"], "column_list");
    let columns = out[0]["column_list"]["children"].as_array().unwrap();
    assert_eq!(columns.len(), 2);
    assert!((columns[0]["column"]["width_ratio"].as_f64().unwrap() - 0.6).abs() < 1e-7);
    assert!((columns[1]["column"]["width_ratio"].as_f64().unwrap() - 0.4).abs() < 1e-7);
    assert_eq!(columns[0]["column"]["children"].as_array().unwrap().len(), 1);
}

#[test]
fn a_page_block_is_a_note_reference_not_a_notion_block() {
    let page = blk(BlockType::Page).payload(Payload::Page { reference_note_id: "n42".into() });
    let (out, warnings) = appended(vec![page]);
    assert!(out.is_empty());
    assert!(warned(&warnings, "isn't in the file"));
}

fn spans(count: usize, bold: impl Fn(usize) -> bool) -> Value {
    (0..count).map(|i| json!({ "kind": "text", "text": i.to_string(), "style": { "bold": bold(i) } })).collect()
}

#[test]
fn more_than_a_hundred_runs_spill_into_a_following_paragraph() {
    let (fake, _) = push_raw(json!([{ "type": "BulletList", "spans": spans(150, |i| i % 2 == 0) }]));
    let state = fake.state();
    let out = state.appended();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["type"], "bulleted_list_item");
    assert_eq!(out[0]["bulleted_list_item"]["rich_text"].as_array().unwrap().len(), 100);
    assert_eq!(out[1]["type"], "paragraph");
    assert_eq!(out[1]["paragraph"]["rich_text"].as_array().unwrap().len(), 50);
}

#[test]
fn adjacent_runs_with_one_style_merge_instead_of_spilling() {
    let (fake, _) = push_raw(json!([{ "type": "Text", "spans": spans(150, |_| false) }]));
    let state = fake.state();
    assert_eq!(state.appended().len(), 1);
    assert_eq!(state.appended()[0]["paragraph"]["rich_text"].as_array().unwrap().len(), 1);
}

#[test]
fn huge_code_splits_into_blocks_with_the_caption_on_the_last() {
    let source = "x".repeat(2000 * 150);
    let (fake, _) = push_raw(json!([{ "type": "Code", "payload": { "source": source, "caption": "c" } }]));
    let state = fake.state();
    let out = state.appended();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["code"]["rich_text"].as_array().unwrap().len(), 100);
    assert!(out[0]["code"].get("caption").is_none());
    assert!(out[1]["code"].get("caption").is_some());
}

#[test]
fn a_database_block_becomes_a_placeholder_line_with_a_warning() {
    let (fake, result) = push_raw(json!([{ "type": "Database", "spans": [], "payload": {} }]));
    let state = fake.state();
    assert_eq!(state.appended()[0]["type"], "paragraph");
    assert_eq!(state.paragraphs(), ["[database]"]);
    assert!(warned(&result.warnings, "fields and views stay in Mnemo"));
}

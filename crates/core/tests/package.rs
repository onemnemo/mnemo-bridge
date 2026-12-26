mod common;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use bridge_core::mnemo::{normalize_spans, stable_id, Block, BlockType, Folder, Note, Payload, Span, TextStyle};
use bridge_core::package::{write_package, Package};
use common::*;
use serde_json::{json, Value};

fn asset_id() -> String {
    format!("{}.png", "a".repeat(32))
}

fn sample_note() -> Note {
    let id = |name: &str| stable_id(&["block", name]);
    let image = Payload::Image { path: asset_id(), alt: "Graph".into(), width: 0, align: "left" };
    let blocks = vec![
        Block::new(BlockType::Heading1, id("b1")).spans(vec![Span::plain("Kinematics")]),
        Block::new(BlockType::Equation, id("b2")).payload(Payload::Equation { latex: "v = v_0 + at".into() }),
        Block::new(BlockType::Image, id("b3")).spans(vec![Span::plain("Graph")]).payload(image),
    ];
    let mut sample = note(&stable_id(&["note", "page-1"]), "Physics", blocks);
    sample.emoji = Some("⚛️".into());
    sample.tags = vec!["term-1".into()];
    sample
}

fn write(path: &Path, assets: &BTreeMap<String, Vec<u8>>) {
    let folder = Folder { id: "f1".into(), name: "Notion".into(), parent_id: None, order: 0 };
    write_package(path, &[sample_note()], &[folder], &[], assets, "test", STAMP).unwrap();
}

fn written() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mnemo");
    write(&path, &BTreeMap::from([(asset_id(), PNG.to_vec())]));
    (dir, path)
}

#[test]
fn entry_paths_are_safe_and_match_what_import_looks_for() {
    let (_dir, path) = written();
    let archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let names: Vec<&str> = archive.file_names().collect();
    let asset = format!("payloads/notes/assets/note-assets/{}", asset_id());
    for expected in ["manifest.json", "payloads/notes/notes.db", &asset] {
        assert!(names.contains(&expected), "{expected}");
    }
    for name in names {
        assert!(!name.starts_with('/') && !name.contains("../"), "{name}");
        assert!(name.split('/').filter(|p| !p.is_empty()).count() <= 32, "{name}");
    }
}

#[test]
fn the_manifest_describes_one_notes_payload() {
    let (_dir, path) = written();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    archive.by_name("manifest.json").unwrap().read_to_string(&mut text).unwrap();
    let manifest: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(manifest["format"], "mnemo-package");
    assert_eq!(manifest["version"], 1);
    let entry = &manifest["entries"][0];
    assert_eq!(entry["payloadType"], "notes");
    assert_eq!(entry["path"], "payloads/notes");
    assert_eq!(entry["itemCount"], 1);
    assert_eq!(entry["schemaVersion"], 1);
}

#[test]
fn notes_folders_and_blocks_survive_the_sqlite_round_trip() {
    let (_dir, path) = written();
    let package = Package::read(&path).unwrap();
    assert_eq!(package.notes.len(), 1);
    let note = &package.notes[0];
    assert_eq!(note["title"], "Physics");
    assert_eq!(note["emoji"], "⚛️");
    assert_eq!(note["tags"], json!(["term-1"]));
    assert_eq!(package.folders[0]["name"], "Notion");
    assert_eq!(package.assets.keys().collect::<Vec<_>>(), [&asset_id()]);
    let blocks = note["blocks"].as_array().unwrap();
    let field = |key: &str| blocks.iter().map(|b| b[key].clone()).collect::<Vec<_>>();
    assert_eq!(field("type"), ["Heading1", "Equation", "Image"]);
    assert_eq!(field("order"), [0, 1, 2]);
    assert_eq!(blocks[1]["payload"]["latex"], "v = v_0 + at");
    assert_eq!(blocks[2]["payload"]["path"], asset_id());
}

#[test]
fn the_same_content_gives_identical_bytes() {
    let (dir, first) = written();
    let second = dir.path().join("b.mnemo");
    write(&second, &BTreeMap::from([(asset_id(), PNG.to_vec())]));
    assert_eq!(std::fs::read(first).unwrap(), std::fs::read(second).unwrap());
}

#[test]
fn an_empty_asset_set_is_valid() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.mnemo");
    write(&path, &BTreeMap::new());
    let package = Package::read(&path).unwrap();
    assert!(package.assets.is_empty());
    assert_eq!(package.notes.len(), 1);
}

#[test]
fn a_style_writes_its_flags_always_and_its_colours_only_when_set() {
    let plain = serde_json::to_value(TextStyle::default()).unwrap();
    assert_eq!(plain, json!({
        "bold": false, "italic": false, "underline": false, "strikethrough": false,
        "code": false, "highlight": false, "suppressAutoLink": false,
    }));
    let style = TextStyle {
        foreground_color: Some("swatch3".into()),
        background_color: Some("swatch7".into()),
        ..Default::default()
    };
    let colored = serde_json::to_value(style).unwrap();
    assert_eq!(colored["foregroundColor"], "swatch3");
    assert_eq!(colored["backgroundColor"], "swatch7");
}

#[test]
fn a_span_says_its_kind_and_an_equation_carries_latex_not_text() {
    let bold = Span::styled("hi", TextStyle { bold: true, ..Default::default() });
    assert_eq!(serde_json::to_value(bold).unwrap()["kind"], "text");
    let equation = Span::Equation { latex: "e^{i\\pi}".into(), style: Default::default() };
    let value = serde_json::to_value(equation).unwrap();
    assert_eq!(value["kind"], "equation");
    assert_eq!(value["latex"], "e^{i\\pi}");
    assert!(value.get("text").is_none());
}

#[test]
fn spans_merge_only_with_the_same_style_and_never_across_an_equation() {
    let texts = |spans: Vec<Span>| {
        normalize_spans(spans).iter().map(|s| s.display_text().to_owned()).collect::<Vec<_>>()
    };
    let bold = Span::styled("b", TextStyle { bold: true, ..Default::default() });
    let equation = Span::Equation { latex: "x".into(), style: Default::default() };
    assert_eq!(texts(vec![Span::plain("foo"), Span::plain("bar")]), ["foobar"]);
    assert_eq!(texts(vec![Span::plain("a"), bold]), ["a", "b"]);
    assert_eq!(texts(vec![Span::plain("a"), equation, Span::plain("b")]), ["a", "x", "b"]);
    assert_eq!(texts(Vec::new()), [""]);
    assert_eq!(texts(vec![Span::plain("a\u{FFFC}b")]), ["ab"]);
}

#[test]
fn block_json_omits_empty_children_and_the_sid_and_keeps_a_span() {
    let leaf = text_block("x").to_json(0);
    assert!(leaf.get("children").is_none());
    assert!(leaf.get("sid").is_none());
    assert_eq!(blk(BlockType::Divider).to_json(0)["spans"].as_array().unwrap().len(), 1);
    let list = blk(BlockType::BulletList).children(vec![text_block("a"), text_block("b")]).to_json(0);
    assert_eq!(list["children"][0]["order"], 0);
    assert_eq!(list["children"][1]["order"], 1);
}

#[test]
fn every_payload_kind_is_one_mnemo_can_read() {
    let known = [
        "empty", "equation", "image", "code", "checklist", "twocolumn", "page", "table", "tablecell", "callout",
    ];
    let payloads = [
        Payload::Empty,
        Payload::Equation { latex: "x".into() },
        Payload::Image { path: "a.png".into(), alt: String::new(), width: 0, align: "left" },
        Payload::Code { language: "python".into(), source: "x = 1".into(), wrap: false, numbers: false, caption: String::new() },
        Payload::Checklist { checked: true },
        Payload::TwoColumn { split_ratio: 0.5 },
        Payload::Page { reference_note_id: "id".into() },
        Payload::Callout { emoji: "!".into(), tone: "warn" },
        Payload::table(vec![true], vec![false]),
        Payload::cell(),
    ];
    for payload in payloads {
        let kind = serde_json::to_value(&payload).unwrap()["kind"].as_str().unwrap().to_lowercase();
        assert!(known.contains(&kind.as_str()), "{kind}");
    }
}

#[test]
fn note_json_uses_camel_case_names_and_utc_times() {
    let value = note("n1", "T", Vec::new()).to_json();
    for key in ["noteId", "folderId", "parentNoteId", "folderPath", "isFavorite"] {
        assert!(value.get(key).is_some(), "{key}");
    }
    assert!(value["createdAt"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn note_content_is_flattened_from_its_blocks() {
    let blocks = vec![
        blk(BlockType::Heading1).spans(vec![Span::plain("Title")]),
        blk(BlockType::Equation).payload(Payload::Equation { latex: "a^2".into() }),
    ];
    assert_eq!(note("n1", "T", blocks).plain_text(), "Title\na^2");
}

#[test]
fn ids_are_stable_and_distinct() {
    assert_eq!(stable_id(&["note", "abc"]), stable_id(&["note", "abc"]));
    assert_ne!(stable_id(&["note", "abc"]), stable_id(&["note", "abd"]));
}

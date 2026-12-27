mod common;

use bridge_core::mnemo::stable_id;
use bridge_core::notion::ColorMap;
use common::*;
use serde_json::{json, Value};

fn text_of(block: &Value) -> &str {
    block["spans"][0]["text"].as_str().unwrap_or_default()
}

fn kinds(blocks: &[Value]) -> Vec<&str> {
    blocks.iter().map(|b| b["type"].as_str().unwrap()).collect()
}

fn prose(id: &str, kind: &str, content: &str) -> Value {
    block(id, kind, json!({ "rich_text": rich(content) }))
}

#[test]
fn prose_and_list_blocks_keep_their_kind_and_text() {
    let out = convert(vec![
        prose("1", "paragraph", "hello"),
        prose("2", "heading_1", "h"),
        prose("3", "heading_2", "h"),
        prose("4", "heading_3", "h"),
        prose("5", "quote", "q"),
        prose("6", "bulleted_list_item", "a"),
        prose("7", "numbered_list_item", "a"),
        block("8", "to_do", json!({ "rich_text": rich("a"), "checked": true })),
        block("9", "divider", json!({})),
        block("10", "paragraph", json!({ "rich_text": rich("warn"), "color": "red" })),
    ]);
    assert_eq!(
        kinds(&out.blocks),
        ["Text", "Heading1", "Heading2", "Heading3", "Quote", "BulletList", "NumberedList", "Checklist", "Divider", "Text"]
    );
    assert_eq!(text_of(&out.blocks[0]), "hello");
    assert_eq!(out.blocks[7]["payload"]["checked"], true);
    assert_eq!(out.blocks[8]["spans"].as_array().unwrap().len(), 1);
    assert_eq!(out.blocks[9]["spans"][0]["style"]["foregroundColor"], "swatch5");
}

#[test]
fn nested_items_toggles_and_synced_blocks_keep_their_contents() {
    let fake = FakeNotion::default()
        .with_children("list", vec![prose("kid", "bulleted_list_item", "inner")])
        .with_children("toggle", vec![para("k", "hidden")])
        .with_children("synced", vec![para("s", "shared")]);
    let out = convert_with(fake, &ColorMap::default(), vec![
        parent("list", "bulleted_list_item", json!({ "rich_text": rich("outer") })),
        parent("toggle", "toggle", json!({ "rich_text": rich("Summary") })),
        parent("synced", "synced_block", json!({ "synced_from": null })),
    ]);
    assert_eq!(out.blocks[0]["children"].as_array().unwrap().len(), 1);
    assert_eq!(text_of(&out.blocks[0]["children"][0]), "inner");
    assert_eq!(out.blocks[1]["type"], "Text");
    assert_eq!(text_of(&out.blocks[1]["children"][0]), "hidden");
    assert_eq!(text_of(&out.blocks[2]), "shared");
}

#[test]
fn synced_copies_get_ids_of_their_own() {
    let fake = FakeNotion::default()
        .with_children("orig", vec![para("x1", "shared")])
        .with_children("copy", vec![para("x1", "shared")]);
    let out = convert_with(fake, &ColorMap::default(), vec![
        parent("orig", "synced_block", json!({ "synced_from": null })),
        parent("copy", "synced_block", json!({ "synced_from": { "block_id": "orig" } })),
    ]);
    assert_eq!(out.blocks.len(), 2);
    assert_ne!(out.blocks[0]["id"], out.blocks[1]["id"]);
}

#[test]
fn unreadable_children_cost_only_that_block() {
    let fake = FakeNotion::default();
    fake.state().unreadable.insert("s1".to_owned());
    let out = convert_with(fake, &ColorMap::default(), vec![
        parent("s1", "synced_block", json!({ "synced_from": { "block_id": "gone" } })),
        para("p1", "still here"),
    ]);
    assert_eq!(out.blocks.len(), 1);
    assert_eq!(text_of(&out.blocks[0]), "still here");
    assert!(warned(&out.warnings, "could not read"));
}

#[test]
fn a_block_that_contains_itself_stops_at_a_depth_limit() {
    let looped = parent("loop", "paragraph", json!({ "rich_text": rich("x") }));
    let fake = FakeNotion::default().with_children("loop", vec![looped.clone()]);
    let out = convert_with(fake, &ColorMap::default(), vec![looped]);
    assert!(warned(&out.warnings, "nesting depth"));
}

#[test]
fn callouts_take_their_emoji_and_tone_without_highlighting_the_text() {
    let out = convert(vec![
        block("1", "callout", json!({
            "rich_text": rich("remember"), "color": "gray_background",
            "icon": { "type": "emoji", "emoji": "📌" },
        })),
        block("2", "callout", json!({ "rich_text": rich("careful"), "color": "red_background" })),
        block("3", "callout", json!({
            "rich_text": rich("x"),
            "icon": { "type": "external", "external": { "url": "https://example.com/i.png" } },
        })),
    ]);
    assert_eq!(out.blocks[0]["type"], "Callout");
    assert_eq!(out.blocks[0]["payload"]["emoji"], "📌");
    assert_eq!(out.blocks[0]["payload"]["tone"], "note");
    assert!(out.blocks[0]["spans"][0]["style"].get("backgroundColor").is_none());
    assert_eq!(out.blocks[1]["payload"]["tone"], "warn");
    assert!(!out.blocks[2]["payload"]["emoji"].as_str().unwrap().is_empty());
}

#[test]
fn code_carries_its_source_twice_and_translates_the_language_name() {
    let names = [
        ("python", "python"), ("plain text", "text"), ("c++", "cpp"), ("c#", "csharp"),
        ("objective-c", "objectivec"), ("shell", "bash"), ("nix", "nix"),
    ];
    let mut runs = rich("print");
    runs.as_array_mut().unwrap().extend(rich("(1)").as_array().unwrap().clone());
    let mut blocks: Vec<Value> = names
        .iter()
        .map(|(notion, _)| block(notion, "code", json!({ "rich_text": runs, "language": notion, "caption": [] })))
        .collect();
    blocks.push(block("none", "code", json!({ "language": "python" })));
    let out = convert(blocks);
    for ((notion, expected), code) in names.iter().zip(&out.blocks) {
        assert_eq!(code["type"], "Code");
        assert_eq!(code["payload"]["language"], *expected, "{notion}");
        assert_eq!(code["payload"]["source"], "print(1)");
        assert_eq!(text_of(code), "print(1)");
    }
    assert_eq!(out.blocks[names.len()]["payload"]["source"], "");
}

#[test]
fn an_equation_block_renders_from_its_payload() {
    let out = convert(vec![block("b", "equation", json!({ "expression": "E = mc^2" }))]);
    assert_eq!(out.blocks[0]["type"], "Equation");
    assert_eq!(out.blocks[0]["payload"]["latex"], "E = mc^2");
    assert_eq!(text_of(&out.blocks[0]), "");
}

#[test]
fn an_image_becomes_an_asset_and_one_url_is_downloaded_once() {
    let image = |id: &str| {
        block(id, "image", json!({
            "type": "file", "file": { "url": "https://files.notion.so/a.png" }, "caption": rich("Figure 1"),
        }))
    };
    let fake = FakeNotion::default();
    let out = convert_with(fake.clone(), &ColorMap::default(), vec![image("b1"), image("b2")]);
    let path = out.blocks[0]["payload"]["path"].as_str().unwrap();
    let name = path.strip_suffix(".png").unwrap();
    assert!(name.len() == 32 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{path}");
    assert_eq!(out.blocks[0]["type"], "Image");
    assert_eq!(out.blocks[0]["payload"]["alt"], "Figure 1");
    assert_eq!(text_of(&out.blocks[0]), "Figure 1");
    assert!(out.files.contains_key(path));
    assert_eq!(out.blocks[1]["payload"]["path"], path);
    assert_eq!(fake.state().downloads.len(), 1);
}

#[test]
fn an_image_that_cannot_be_carried_becomes_a_link() {
    let image = |id: &str, url: &str, caption: Value| {
        block(id, "image", json!({ "type": "external", "external": { "url": url }, "caption": caption }))
    };
    let out = convert(vec![
        image("1", "https://x/broken.png", rich("diagram")),
        image("2", "https://x/vector", json!([])),
    ]);
    assert_eq!(kinds(&out.blocks), ["Text", "Text"]);
    assert_eq!(out.blocks[0]["spans"][0]["style"]["linkUrl"], "https://x/broken.png");
    assert_eq!(out.blocks[1]["spans"][0]["style"]["linkUrl"], "https://x/vector");
    assert!(warned(&out.warnings, "could not download"));
    assert!(warned(&out.warnings, "cannot store"));
}

#[test]
fn a_table_is_rows_of_cells_with_notion_headers_on_the_first_row_or_column() {
    for (column_header, row_header) in [(true, false), (false, true)] {
        let row = |id: &str, a: &str, b: &str| block(id, "table_row", json!({ "cells": [rich(a), rich(b)] }));
        let fake = FakeNotion::default().with_children("t", vec![row("r1", "Name", "Value"), row("r2", "a", "1")]);
        let data = json!({ "table_width": 2, "has_column_header": column_header, "has_row_header": row_header });
        let out = convert_with(fake, &ColorMap::default(), vec![parent("t", "table", data)]);
        let table = &out.blocks[0];
        let rows = table["children"].as_array().unwrap();
        assert_eq!(table["type"], "Table");
        assert_eq!(kinds(rows), ["TableRow", "TableRow"]);
        assert_eq!(kinds(rows[0]["children"].as_array().unwrap()), ["TableCell", "TableCell"]);
        assert_eq!(text_of(&rows[1]["children"][0]), "a");
        assert_eq!(table["payload"]["headerRows"], json!([column_header, false]));
        assert_eq!(table["payload"]["headerColumns"], json!([row_header, false]));
    }
}

#[test]
fn short_table_rows_are_padded_to_the_table_width() {
    let fake = FakeNotion::default().with_children("t", vec![
        block("r1", "table_row", json!({ "cells": [rich("a"), rich("b")] })),
        block("r2", "table_row", json!({ "cells": [rich("c")] })),
    ]);
    let out = convert_with(fake, &ColorMap::default(), vec![parent("t", "table", json!({ "table_width": 2 }))]);
    for row in out.blocks[0]["children"].as_array().unwrap() {
        assert_eq!(row["children"].as_array().unwrap().len(), 2);
    }
}

/// A column list with one paragraph per column.
fn columns(ratios: &[Option<f64>]) -> Vec<Value> {
    let mut fake = FakeNotion::default();
    let mut list = Vec::new();
    for (index, ratio) in ratios.iter().enumerate() {
        let id = format!("c{index}");
        let data = ratio.map_or(json!({}), |r| json!({ "width_ratio": r }));
        list.push(parent(&id, "column", data));
        fake = fake.with_children(&id, vec![para(&format!("p{index}"), &format!("col{index}"))]);
    }
    let fake = fake.with_children("list", list);
    convert_with(fake, &ColorMap::default(), vec![parent("list", "column_list", json!({}))]).blocks
}

#[test]
fn two_columns_become_one_split_that_follows_and_clamps_the_widths() {
    let out = columns(&[None, None]);
    assert_eq!(out[0]["type"], "TwoColumn");
    let groups = out[0]["children"].as_array().unwrap();
    assert_eq!(kinds(groups), ["ColumnGroup", "ColumnGroup"]);
    assert_eq!(text_of(&groups[0]["children"][0]), "col0");
    assert_eq!(text_of(&groups[1]["children"][0]), "col1");

    let ratio = |ratios: &[Option<f64>]| columns(ratios)[0]["payload"]["splitRatio"].as_f64().unwrap();
    assert!((ratio(&[Some(0.75), Some(0.25)]) - 0.75).abs() < 0.001);
    assert!(ratio(&[Some(0.99), Some(0.01)]) <= 0.9);
}

#[test]
fn three_columns_nest_and_a_single_column_is_spliced_in() {
    let out = columns(&[None, None, None]);
    let inner = &out[0]["children"][1]["children"][0];
    assert_eq!(out[0]["type"], "TwoColumn");
    assert_eq!(inner["type"], "TwoColumn");
    assert_eq!(text_of(&out[0]["children"][0]["children"][0]), "col0");
    assert_eq!(text_of(&inner["children"][0]["children"][0]), "col1");
    assert_eq!(text_of(&inner["children"][1]["children"][0]), "col2");

    assert_eq!(columns(&[None])[0]["type"], "Text");
}

#[test]
fn an_empty_column_is_seeded_with_a_text_block() {
    let fake = FakeNotion::default()
        .with_children("list", vec![block("c0", "column", json!({})), parent("c1", "column", json!({}))])
        .with_children("c1", vec![para("p", "right")]);
    let out = convert_with(fake, &ColorMap::default(), vec![parent("list", "column_list", json!({}))]);
    let left = out.blocks[0]["children"][0]["children"].as_array().unwrap();
    assert_eq!(kinds(left), ["Text"]);
}

#[test]
fn child_pages_and_page_links_point_at_the_converted_note() {
    let fake = FakeNotion::default()
        .with_pages(vec![top("p", "Page"), top("sub", "Sub"), top("target", "Target")])
        .with_children("p", vec![
            block("sub", "child_page", json!({ "title": "Sub" })),
            block("l", "link_to_page", json!({ "type": "page_id", "page_id": "target" })),
        ]);
    let (result, _) = run(&fake, &ColorMap::default(), &Default::default(), &[]);
    let blocks = &result.notes[0].to_json()["blocks"];
    assert_eq!(blocks[0]["type"], "Page");
    assert_eq!(blocks[0]["payload"]["referenceNoteId"], stable_id(&["note", "sub"]));
    assert_eq!(blocks[1]["type"], "Page");
}

#[test]
fn a_child_page_outside_the_export_keeps_its_title() {
    let out = convert(vec![block("sub", "child_page", json!({ "title": "Sub" }))]);
    assert_eq!(out.blocks[0]["type"], "Heading3");
    assert_eq!(text_of(&out.blocks[0]), "Sub");
    assert!(warned(&out.warnings, "outside the export"));
}

#[test]
fn bookmarks_embeds_and_videos_keep_their_links() {
    let out = convert(vec![
        block("1", "bookmark", json!({ "url": "https://example.com", "caption": rich("Ref") })),
        block("2", "embed", json!({ "url": "https://v/1", "caption": [] })),
        block("3", "video", json!({ "type": "external", "external": { "url": "https://v/1" }, "caption": [] })),
    ]);
    assert_eq!(out.blocks[0]["type"], "Text");
    assert_eq!(text_of(&out.blocks[0]), "Ref");
    assert_eq!(out.blocks[0]["spans"][0]["style"]["linkUrl"], "https://example.com");
    assert_eq!(out.blocks[1]["spans"][0]["style"]["linkUrl"], "https://v/1");
    assert_eq!(out.blocks[2]["spans"][0]["style"]["linkUrl"], "https://v/1");
}

#[test]
fn generated_views_are_dropped_quietly_and_unknown_blocks_warn() {
    let quiet = convert(vec![block("b", "table_of_contents", json!({ "color": "default" })), para("p", "x")]);
    assert_eq!(quiet.blocks.len(), 1);
    assert!(quiet.warnings.is_empty());
    let loud = convert(vec![block("b", "some_future_block", json!({})), para("p", "x")]);
    assert_eq!(loud.blocks.len(), 1);
    assert!(warned(&loud.warnings, "no match in Mnemo"));
}

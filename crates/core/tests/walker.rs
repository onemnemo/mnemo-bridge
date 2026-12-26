mod common;

use bridge_core::mnemo::{stable_id, BlockType, Note};
use bridge_core::notion::{ColorMap, Databases, WalkOptions, WalkResult};
use bridge_core::package::{write_package, Package};
use common::*;
use serde_json::{json, Value};

fn walked(fake: &FakeNotion, options: WalkOptions) -> WalkResult {
    run(fake, &ColorMap::default(), &options, &[]).0
}

fn one_page(page: Value) -> FakeNotion {
    FakeNotion::default().with_pages(vec![page])
}

fn named<'a>(result: &'a WalkResult, title: &str) -> &'a Note {
    result.notes.iter().find(|n| n.title == title).unwrap()
}

fn parent_and_child() -> FakeNotion {
    FakeNotion::default()
        .with_pages(vec![top("p1", "Parent"), page("p2", "Child", json!({ "type": "page_id", "page_id": "p1" }))])
        .with_children("p1", vec![parent("p2", "child_page", json!({ "title": "Child" }))])
        .with_children("p2", vec![para("b1", "inner")])
}

#[test]
fn top_level_pages_land_in_the_root_folder() {
    let result = walked(&one_page(top("p1", "Notes")).with_children("p1", vec![para("b1", "hello")]), Default::default());
    assert_eq!(result.notes.len(), 1);
    assert_eq!(result.notes[0].title, "Notes");
    assert_eq!(result.notes[0].folder_path, "Notion");
    assert_eq!(result.notes[0].parent_note_id, None);
}

#[test]
fn a_page_without_a_title_is_untitled() {
    let mut bare = top("p1", "x");
    bare["properties"] = json!({});
    assert_eq!(walked(&one_page(bare), Default::default()).notes[0].title, "Untitled");
}

#[test]
fn a_sub_page_becomes_a_sub_note_in_its_parents_folder() {
    let result = walked(&parent_and_child(), Default::default());
    let (above, child) = (named(&result, "Parent"), named(&result, "Child"));
    assert_eq!(child.parent_note_id.as_deref(), Some(above.id.as_str()));
    assert_eq!(child.folder_id, above.folder_id);
    let embeds: Vec<Value> = above.to_json()["blocks"].as_array().unwrap().clone();
    let embeds: Vec<&Value> = embeds.iter().filter(|b| b["type"] == "Page").collect();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0]["payload"]["referenceNoteId"], child.id);
}

#[test]
fn a_page_made_inside_a_toggle_nests_under_its_page() {
    let fake = FakeNotion::default()
        .with_pages(vec![top("p1", "Parent"), page("p2", "Child", json!({ "type": "block_id", "block_id": "toggle1" }))])
        .with_children("p2", vec![para("b1", "inner")]);
    fake.state().blocks.insert("toggle1".to_owned(), json!({ "id": "toggle1", "parent": { "type": "page_id", "page_id": "p1" } }));
    let result = walked(&fake, Default::default());
    assert_eq!(named(&result, "Child").parent_note_id.as_ref(), Some(&named(&result, "Parent").id));
}

#[test]
fn the_root_folder_can_be_switched_off() {
    let options = WalkOptions { root_folder: String::new(), ..Default::default() };
    let result = walked(&one_page(top("p1", "Notes")), options);
    assert!(result.folders.is_empty());
    assert_eq!(result.notes[0].folder_id, None);
}

#[test]
fn an_empty_page_still_gets_one_editable_block() {
    let result = walked(&one_page(top("p1", "Blank")), Default::default());
    let kinds: Vec<BlockType> = result.notes[0].blocks.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BlockType::Text]);
}

#[test]
fn a_limit_leaves_no_page_block_pointing_at_nothing() {
    let result = walked(&parent_and_child(), WalkOptions { limit: Some(1), ..Default::default() });
    assert_eq!(result.notes.len(), 1);
    let kinds: Vec<BlockType> = result.notes[0].blocks.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BlockType::Heading3]);
}

#[test]
fn trashed_pages_are_skipped() {
    let mut gone = top("p2", "Gone");
    gone["in_trash"] = json!(true);
    let fake = FakeNotion::default().with_pages(vec![top("p1", "Kept"), gone]);
    let titles: Vec<String> = walked(&fake, Default::default()).notes.into_iter().map(|n| n.title).collect();
    assert_eq!(titles, ["Kept"]);
}

/// One database, "Reading list", holding one row with these extra properties.
fn database(properties: Value) -> FakeNotion {
    let mut row = page("r1", "Row one", json!({ "type": "database_id", "database_id": "d1" }));
    for (name, value) in properties.as_object().unwrap() {
        row["properties"][name] = value.clone();
    }
    let fake = one_page(row.clone()).with_children("r1", vec![para("b1", "body")]);
    fake.state().databases = vec![json!({ "object": "database", "id": "d1", "title": rich("Reading list") })];
    fake.state().rows.insert("d1".to_owned(), vec![row]);
    fake
}

fn as_folders() -> WalkOptions {
    WalkOptions { databases: Databases::Folders, ..Default::default() }
}

/// The property table's rows as name and shown value.
fn property_rows(note: &Note) -> Vec<(String, String)> {
    let table = note.to_json()["blocks"][0].clone();
    assert_eq!(table["type"], "Table");
    assert_eq!(table["payload"]["headerColumns"][0], true);
    let cell = |row: &Value, i: usize| row["children"][i]["spans"][0]["text"].as_str().unwrap().to_owned();
    table["children"].as_array().unwrap().iter().map(|row| (cell(row, 0), cell(row, 1))).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn a_database_becomes_a_folder_of_notes() {
    let result = walked(&database(json!({})), as_folders());
    let folder = result.folders.iter().find(|f| f.name == "Reading list").unwrap();
    assert_eq!(result.notes[0].folder_id.as_ref(), Some(&folder.id));
    assert_eq!(result.notes[0].folder_path, "Notion / Reading list");
}

#[test]
fn select_status_and_multi_select_become_tags() {
    let fake = database(json!({
        "Status": { "type": "status", "status": { "name": "Reading" } },
        "Topics": { "type": "multi_select", "multi_select": [{ "name": "physics" }, { "name": "optics" }] },
    }));
    assert_eq!(walked(&fake, as_folders()).notes[0].tags, ["Reading", "optics", "physics"]);
}

#[test]
fn properties_render_as_a_table_at_the_top_without_the_unset_ones() {
    let fake = database(json!({
        "Author": { "type": "rich_text", "rich_text": rich("Feynman") },
        "Done": { "type": "checkbox", "checkbox": true },
        "Pages": { "type": "number", "number": 320 },
        "Subtitle": { "type": "rich_text", "rich_text": [] },
    }));
    let result = walked(&fake, as_folders());
    assert_eq!(property_rows(&result.notes[0]), pairs(&[("Author", "Feynman"), ("Done", "✓"), ("Pages", "320")]));
}

#[test]
fn formulas_and_rollups_show_false_and_zero_but_not_an_empty_string() {
    let formula = |kind: &str, value: Value| {
        let mut body = json!({ "type": kind });
        body[kind] = value;
        json!({ "type": "formula", "formula": body })
    };
    let fake = database(json!({
        "a yes": formula("boolean", json!(true)),
        "b no": formula("boolean", json!(false)),
        "c zero": formula("number", json!(0)),
        "d empty": formula("string", json!("")),
        "e rollup": { "type": "rollup", "rollup": { "type": "boolean", "boolean": false } },
    }));
    let result = walked(&fake, as_folders());
    assert_eq!(property_rows(&result.notes[0]), pairs(&[("a yes", "✓"), ("b no", "✗"), ("c zero", "0"), ("e rollup", "✗")]));
}

#[test]
fn formula_and_rollup_dates_show_as_start_to_end() {
    let date = json!({ "start": "2026-01-01", "end": "2026-01-05" });
    let fake = database(json!({
        "a formula": { "type": "formula", "formula": { "type": "date", "date": date } },
        "b rollup": { "type": "rollup", "rollup": { "type": "date", "date": date } },
        "c open": { "type": "formula", "formula": { "type": "date", "date": { "start": "2026-01-01", "end": null } } },
    }));
    let result = walked(&fake, as_folders());
    let range = "2026-01-01 to 2026-01-05";
    assert_eq!(property_rows(&result.notes[0]), pairs(&[("a formula", range), ("b rollup", range), ("c open", "2026-01-01")]));
}

#[test]
fn the_property_table_can_be_dropped() {
    let fake = database(json!({ "Pages": { "type": "number", "number": 7 } }));
    let result = walked(&fake, WalkOptions { property_table: false, ..as_folders() });
    assert_ne!(result.notes[0].blocks[0].kind, BlockType::Table);
}

#[test]
fn icon_and_timestamps_carry_over() {
    let mut physics = top("p1", "Physics");
    physics["icon"] = json!({ "type": "emoji", "emoji": "⚛️" });
    let result = walked(&one_page(physics), Default::default());
    assert_eq!(result.notes[0].emoji.as_deref(), Some("⚛️"));
    assert_eq!(result.notes[0].created_at.year(), 2026);
    assert_eq!(u8::from(result.notes[0].modified_at.month()), 2);
}

#[test]
fn a_cover_is_only_fetched_when_asked_for() {
    let mut covered = top("p1", "P");
    covered["cover"] = json!({ "type": "external", "external": { "url": "https://x/cover.png" } });
    let fake = one_page(covered);
    assert_eq!(walked(&fake, Default::default()).notes[0].cover, None);
    assert!(fake.state().downloads.is_empty());

    let options = WalkOptions { covers: true, ..Default::default() };
    let (result, files) = run(&fake, &ColorMap::default(), &options, &[]);
    assert!(result.notes[0].cover.as_deref().unwrap().starts_with("asset:"));
    assert_eq!(files.len(), 1);
}

#[test]
fn two_conversions_produce_the_same_package() {
    let fake = one_page(top("p1", "Notes")).with_children("p1", vec![para("b1", "hello")]);
    let dir = tempfile::tempdir().unwrap();
    let paths = ["a.mnemo", "b.mnemo"].map(|name| {
        let (result, files) = run(&fake, &ColorMap::default(), &Default::default(), &[]);
        let path = dir.path().join(name);
        write_package(&path, &result.notes, &result.folders, &result.databases, &files, "test", STAMP).unwrap();
        path
    });
    assert_eq!(std::fs::read(&paths[0]).unwrap(), std::fs::read(&paths[1]).unwrap());
    let package = Package::read(&paths[0]).unwrap();
    assert_eq!((package.notes.len(), package.folders.len()), (1, 1));
    assert_eq!(package.notes[0]["noteId"], stable_id(&["note", "p1"]));
}

fn spans(colors: &ColorMap, runs: Vec<Value>, color: &str) -> Vec<Value> {
    let text: Vec<Value> = runs.iter().flat_map(|r| r.as_array().cloned().unwrap_or_else(|| vec![r.clone()])).collect();
    let data = json!({ "rich_text": text, "color": color });
    let out = convert_with(FakeNotion::default(), colors, vec![block("b", "paragraph", data)]);
    out.blocks[0]["spans"].as_array().unwrap().clone()
}

fn one_span(run: Value) -> Value {
    spans(&ColorMap::default(), vec![run], "default").remove(0)
}

#[test]
fn rich_text_marks_and_links_carry_over_and_like_runs_merge() {
    let marks = json!({ "bold": true, "italic": true, "underline": true, "strikethrough": true, "code": true });
    let style = one_span(rich_with("x", marks))["style"].clone();
    for mark in ["bold", "italic", "underline", "strikethrough", "code"] {
        assert_eq!(style[mark], true, "{mark}");
    }

    let mut link = rich("Mnemo");
    link[0]["href"] = json!("https://mnemo.one");
    link[0]["text"]["link"] = json!({ "url": "https://mnemo.one" });
    assert_eq!(one_span(link)["style"]["linkUrl"], "https://mnemo.one");

    let merged = spans(&ColorMap::default(), vec![rich("foo"), rich("bar")], "default");
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0]["text"], "foobar");
}

#[test]
fn a_notion_colour_becomes_a_foreground_or_background_token() {
    let style = |color: &str| one_span(rich_with("x", json!({ "color": color })))["style"].clone();
    assert_eq!(style("red")["foregroundColor"], "swatch5");
    assert!(style("red").get("backgroundColor").is_none());
    assert_eq!(style("yellow_background")["backgroundColor"], "swatch7");
    assert!(style("yellow_background").get("foregroundColor").is_none());
    assert_eq!(style("blue_background")["backgroundColor"], "swatch9");
    assert_eq!(style("blue_background")["highlight"], false);
    for color in ["default", "chartreuse"] {
        assert!(style(color).get("foregroundColor").is_none(), "{color}");
        assert!(style(color).get("backgroundColor").is_none(), "{color}");
    }
}

#[test]
fn a_block_colour_fills_the_runs_that_have_none() {
    let runs = vec![rich("a"), rich_with("b", json!({ "color": "red" }))];
    let out = spans(&ColorMap::default(), runs, "green");
    assert_eq!(out[0]["style"]["foregroundColor"], "swatch6");
    assert_eq!(out[1]["style"]["foregroundColor"], "swatch5");
}

#[test]
fn colour_overrides_replace_or_drop_the_built_in_mapping() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("colors.json");
    std::fs::write(&path, r#"{"text": {"red": "swatch10", "gray": ""}}"#).unwrap();
    let colors = ColorMap::from_file(&path).unwrap();
    let style = |color: &str| spans(&colors, vec![rich_with("x", json!({ "color": color }))], "default")[0]["style"].clone();
    assert_eq!(style("red")["foregroundColor"], "swatch10");
    assert!(style("gray").get("foregroundColor").is_none());
}

fn equation(latex: &str, marks: Value) -> Value {
    let mut run = rich_with("", marks)[0].clone();
    run["type"] = json!("equation");
    run["equation"] = json!({ "expression": latex });
    run["plain_text"] = json!(latex);
    run
}

#[test]
fn inline_equations_stay_atoms_and_keep_their_marks() {
    let out = spans(&ColorMap::default(), vec![rich("Given "), equation("n>0", json!({})), rich(", we have")], "default");
    assert_eq!(out.len(), 3);
    assert_eq!(out[1]["kind"], "equation");
    assert_eq!(out[1]["latex"], "n>0");

    let styled = one_span(equation("x^2", json!({ "bold": true, "color": "blue" })));
    assert_eq!(styled["style"]["bold"], true);
    assert_eq!(styled["style"]["foregroundColor"], "swatch3");
}

#[test]
fn mentions_keep_their_label_and_link_and_an_unlabelled_date_still_shows() {
    let mention = |mention: Value, label: &str, href: Value| {
        let mut run = rich_with("", json!({}))[0].clone();
        run["type"] = json!("mention");
        run["mention"] = mention;
        run["plain_text"] = json!(label);
        run["href"] = href;
        run
    };
    let page = one_span(mention(
        json!({ "type": "page", "page": { "id": "abc" } }),
        "Design notes",
        json!("https://www.notion.so/abc"),
    ));
    assert_eq!(page["kind"], "text");
    assert_eq!(page["text"], "Design notes");
    assert_eq!(page["style"]["linkUrl"], "https://www.notion.so/abc");

    let date = json!({ "type": "date", "date": { "start": "2026-01-01", "end": "2026-01-05" } });
    assert_eq!(one_span(mention(date, "", Value::Null))["text"], "2026-01-01 to 2026-01-05");
}

#[test]
fn a_chosen_page_that_cannot_be_read_is_counted_as_skipped() {
    let fake = one_page(top("p1", "Here"));
    let result = run(&fake, &ColorMap::default(), &WalkOptions::default(), &["p1", "gone"]).0;
    assert_eq!((result.notes.len(), result.skipped), (1, 1));
}

#[test]
fn a_page_whose_contents_cannot_be_searched_is_counted_once() {
    let fake = one_page(top("p1", "Here"));
    fake.state().unreadable.insert("p1".into());
    let result = run(&fake, &ColorMap::default(), &WalkOptions::default(), &["p1"]).0;
    assert_eq!((result.notes.len(), result.skipped), (0, 1));
}

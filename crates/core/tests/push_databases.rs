//! Mnemo databases written into Notion.

mod common;

use std::collections::BTreeMap;

use bridge_core::database::{Database, Placement, Row};
use bridge_core::mnemo::{Block, BlockType, Note, Payload};
use bridge_core::notion::{push_package, PushOptions, PushResult};
use bridge_core::package::write_package;
use common::*;
use serde_json::{json, Value};

fn database_block(id: &str) -> Block {
    blk(BlockType::Database).payload(Payload::Database { database_id: id.to_owned() })
}

fn row_note(id: &str, title: &str) -> Note {
    let mut row = note(id, title, vec![text_block("body")]);
    row.parent_note_id = Some("host".to_owned());
    row
}

fn tasks(placement: Placement) -> Database {
    let field = |id: &str, name: &str, kind: &str, config: Value| json!({ "id": id, "name": name, "type": kind, "config": config });
    let options = json!({ "options": [
        { "id": "o1", "name": "Oslo, Norway", "color": "violet", "group": "todo" },
        { "id": "o2", "name": "OSLO; NORWAY", "color": "teal", "group": "done" },
        { "id": "o3", "name": "Gone", "deleted": true },
    ] });
    let values = json!({
        "place": { "t": "select", "v": "o1" },
        "state": { "t": "status", "v": "o2" },
        "tags": { "t": "multi", "v": ["o2", "o1", "o3"] },
        "share": { "t": "number", "v": 7 },
        "due": { "t": "date", "v": { "start": "2026-03-01" } },
        "done": { "t": "check", "v": true },
        "site": { "t": "text", "v": "https://mnemo.one" },
        "empty": { "t": "text", "v": "" },
    });
    let row = |id: &str, values: &Value| Row { note_id: id.to_owned(), values: values.as_object().unwrap().clone(), modified_at: STAMP };
    Database {
        id: "db1".to_owned(),
        host_note_id: "host".to_owned(),
        placement,
        title: "Tasks".to_owned(),
        properties: vec![
            field("title", "Task", "title", json!({})),
            field("place", "Place", "select", options.clone()),
            field("state", "", "status", options.clone()),
            field("tags", "Tags", "multi", options),
            field("share", "Share", "number", json!({ "format": "percent" })),
            field("due", "Due", "date", json!({})),
            field("done", "due", "check", json!({})),
            field("site", "Site", "url", json!({})),
            field("empty", "Empty", "text", json!({})),
            field("made", "Made", "created", json!({})),
            json!({ "id": "old", "name": "Old", "type": "text", "deleted": true }),
            field("future", "Future", "hologram", json!({})),
        ],
        views: vec![
            json!({
                "id": "v2", "name": "", "layout": "board", "order": "k", "visible": ["title"],
                "group": { "propertyId": "state", "hideEmpty": true },
            }),
            json!({
                "id": "v1", "name": "Main", "layout": "table", "order": "b", "visible": ["share", "title"], "widths": { "share": 90.4 },
                "filters": [
                    { "id": "1", "propertyId": "share", "condition": "gt", "value": 50 },
                    { "id": "2", "propertyId": "place", "condition": "is", "value": ["o1"] },
                    { "id": "3", "propertyId": "due", "condition": "between", "value": { "start": "2026-01-01", "end": "2026-02-01" } },
                    { "id": "4", "propertyId": "site", "condition": "is_empty" },
                    { "id": "5", "propertyId": "site", "condition": "contains" },
                ],
                "sorts": [{ "id": "6", "propertyId": "due", "direction": "desc" }],
            }),
        ],
        rows: vec![row("r1", &values), row("r2", &json!({}))],
        created_at: STAMP,
        modified_at: STAMP,
    }
}

fn push(fake: &FakeNotion, host: Vec<Block>, database: Database) -> PushResult {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("in.mnemo");
    let mut host = note("host", "Home", host);
    host.emoji = Some("✅".to_owned());
    // The file's order must not matter.
    let notes = [row_note("r2", "Second"), row_note("r1", "First"), host];
    write_package(&path, &notes, &[], &[database], &BTreeMap::new(), "t", STAMP).unwrap();
    let mut result = PushResult::default();
    push_package(&fake.client(), &path, "root", &PushOptions::default(), &mut result, &mut |_| Ok(())).unwrap();
    result
}

#[test]
fn an_inline_database_is_made_in_its_page_with_fields_and_rows() {
    let fake = FakeNotion::default();
    let result = push(&fake, vec![text_block("above"), database_block("db1"), text_block("below")], tasks(Placement::Inline));
    let state = fake.state();
    let database = state.written("/databases")[0].clone();
    assert_eq!(database["is_inline"], true);
    assert_eq!(database["title"][0]["text"]["content"], "Tasks");
    let label = |name: &str, color: &str| json!({ "name": name, "color": color });
    let group = |mut label: Value, group: &str| {
        label["group"] = json!(group);
        label
    };
    let options = [label("Oslo; Norway", "purple"), label("OSLO; NORWAY 2", "green")];
    let expected = json!({
        "Task": { "title": {} },
        "Place": { "select": { "options": options } },
        "Status": { "status": { "options": [group(options[0].clone(), "To-do"), group(options[1].clone(), "Complete")] } },
        "Tags": { "multi_select": { "options": options } },
        "Share": { "number": { "format": "percent" } },
        "Due": { "date": {} },
        "due 2": { "checkbox": {} },
        "Site": { "url": {} },
        "Empty": { "rich_text": {} },
        "Made": { "date": {} },
    });
    assert_eq!(database["initial_data_source"]["properties"], expected);
    assert!(warned(&result.warnings, "'Future' has a type"));

    // The page, then its two rows in order, inside the new data source.
    let rows = &state.created()[1..];
    assert_eq!(rows[0]["parent"], json!({ "type": "data_source_id", "data_source_id": "db3-source" }));
    let title = |row: &Value| row["properties"]["Task"]["title"][0]["text"]["content"].clone();
    assert_eq!([title(rows[0]), title(rows[1])], ["First", "Second"]);
    let first = &rows[0]["properties"];
    assert_eq!(first["Place"], json!({ "select": { "name": "Oslo; Norway" } }));
    assert_eq!(first["Status"], json!({ "status": { "name": "OSLO; NORWAY 2" } }));
    assert_eq!(first["Tags"], json!({ "multi_select": [{ "name": "OSLO; NORWAY 2" }, { "name": "Oslo; Norway" }] }));
    assert_eq!(first["Share"], json!({ "number": 0.07 }));
    assert_eq!(first["Due"], json!({ "date": { "start": "2026-03-01" } }));
    assert_eq!(first["due 2"], json!({ "checkbox": true }));
    assert_eq!(first["Site"], json!({ "url": "https://mnemo.one" }));
    assert!(first.get("Empty").is_none());
    assert_eq!(first["Made"], json!({ "date": { "start": "2026-02-03T04:05:06.000Z" } }));
    assert_eq!(state.paragraphs(), ["above", "body", "body", "below"]);
    assert_eq!((result.notes, result.pages, result.databases, result.incomplete), (3, 4, 1, 0));
}

#[test]
fn views_are_made_in_order_and_replace_the_first_one() {
    let fake = FakeNotion::default();
    let result = push(&fake, vec![database_block("db1"), text_block("x")], tasks(Placement::Inline));
    let state = fake.state();
    let views = state.written("/views");
    assert_eq!((&views[0]["name"], &views[1]["name"]), (&json!("Main"), &json!("Board")));
    let filter = json!({ "and": [
        { "property": "Share", "number": { "greater_than": 0.5 } },
        { "property": "Place", "select": { "equals": ["Oslo; Norway"] } },
        { "property": "Due", "date": { "on_or_after": "2026-01-01" } },
        { "property": "Due", "date": { "on_or_before": "2026-02-01" } },
        { "property": "Site", "rich_text": { "is_empty": true } },
    ] });
    assert_eq!(views[0]["filter"], filter);
    assert_eq!(views[0]["sorts"], json!([{ "property": "Due", "direction": "descending" }]));
    let shown = views[0]["configuration"]["properties"].as_array().unwrap();
    assert_eq!(shown[0], json!({ "property_id": "f4", "visible": true, "width": 90 }));
    assert_eq!(shown[1], json!({ "property_id": "f0", "visible": true }));
    assert!(shown[2..].iter().all(|entry| entry["visible"] == false));
    let group = &views[1]["configuration"]["group_by"];
    assert_eq!((&group["type"], &group["property_id"], &group["group_by"]), (&json!("status"), &json!("f2"), &json!("option")));
    let deleted: Vec<&str> = state.writes.iter().filter(|w| w.0 == "DELETE").map(|w| w.1.as_str()).collect();
    assert_eq!(deleted, ["/views/db2-default"]);
    assert!(!warned(&result.warnings, "view"));
}

#[test]
fn a_note_that_is_only_its_database_becomes_the_database() {
    let fake = FakeNotion::default();
    let result = push(&fake, vec![database_block("db1"), text_block("")], tasks(Placement::Page));
    let state = fake.state();
    let database = state.written("/databases")[0];
    assert_eq!((&database["is_inline"], &database["parent"]["page_id"]), (&json!(false), &json!("root")));
    assert_eq!((&database["title"][0]["text"]["content"], &database["icon"]["emoji"]), (&json!("Home"), &json!("✅")));
    assert_eq!(state.created().len(), 2);
    assert_eq!((result.notes, result.pages, result.databases), (3, 3, 1));
}

#[test]
fn refused_status_fields_become_select_fields() {
    let fake = FakeNotion::default();
    fake.state().refuse_status = true;
    let result = push(&fake, vec![database_block("db1"), text_block("x")], tasks(Placement::Inline));
    let state = fake.state();
    let field = &state.written("/databases")[0]["initial_data_source"]["properties"]["Status"];
    assert!(field["select"]["options"][0].get("group").is_none());
    assert_eq!(state.created()[1]["properties"]["Status"], json!({ "select": { "name": "OSLO; NORWAY 2" } }));
    assert_eq!(state.written("/views")[1]["configuration"]["group_by"]["type"], "select");
    assert!(warned(&result.warnings, "became select fields"));
}

#[test]
fn a_refused_view_or_row_keeps_what_it_can() {
    let fake = FakeNotion::default();
    fake.state().refuse = Some(|body| !body["filter"].is_null() || !body["properties"]["Share"].is_null());
    let result = push(&fake, vec![database_block("db1"), text_block("x")], tasks(Placement::Inline));
    let state = fake.state();
    assert_eq!(state.written("/views")[0].get("filter"), None);
    assert!(warned(&result.warnings, "refused the settings of the view 'Main'"));
    assert_eq!(state.created()[1]["properties"].as_object().unwrap().len(), 1);
    assert!(warned(&result.warnings, "refused the fields of the row 'First'"));
    assert_eq!((result.notes, result.incomplete), (3, 1));
}

#[test]
fn when_a_database_is_refused_its_rows_still_arrive_as_pages() {
    let fake = FakeNotion::default();
    fake.state().refuse = Some(|body| !body["initial_data_source"].is_null());
    for placement in [Placement::Inline, Placement::Page] {
        fake.state().writes.clear();
        let result = push(&fake, vec![database_block("db1")], tasks(placement));
        assert_eq!(fake.state().titles().len(), 3);
        assert!(warned(&result.warnings, "could not create the database"));
        assert_eq!((result.notes, result.databases, result.incomplete), (3, 0, 1));
    }
}

#[test]
fn values_notion_would_refuse_are_left_out_and_named() {
    let mut database = tasks(Placement::Inline);
    database.rows[0].values.insert("site".to_owned(), json!({ "t": "url", "v": format!("https://x/{}", "a".repeat(2000)) }));
    let fake = FakeNotion::default();
    let result = push(&fake, vec![database_block("db1")], database);
    assert!(fake.state().created()[1]["properties"].get("Site").is_none());
    assert!(warned(&result.warnings, "'Site' is longer than Notion allows"));
}

#[test]
fn a_database_that_is_not_in_the_file_is_skipped_with_a_warning() {
    let fake = FakeNotion::default();
    let result = push(&fake, vec![database_block("other")], tasks(Placement::Inline));
    assert!(fake.state().written("/databases").is_empty());
    assert!(warned(&result.warnings, "isn't in the file"));
}

fn page_block(id: &str) -> Block {
    blk(BlockType::Page).payload(Payload::Page { reference_note_id: id.to_owned() })
}

#[test]
fn a_link_to_a_row_leaves_the_row_in_its_database() {
    let fake = FakeNotion::default();
    let result = push(&fake, vec![page_block("r1"), database_block("db1")], tasks(Placement::Inline));
    let state = fake.state();
    let first = state.created().into_iter().find(|page| page["properties"]["Task"]["title"][0]["text"]["content"] == "First").unwrap().clone();
    assert_eq!(first["properties"]["Share"], json!({ "number": 0.07 }));
    assert!(warned(&result.warnings, "a link to 'First' was left out"));
    assert_eq!((result.notes, result.incomplete), (3, 0));
}

#[test]
fn a_refused_icon_costs_only_the_icon() {
    let fake = FakeNotion::default();
    fake.state().refuse_icon = true;
    let result = push(&fake, vec![database_block("db1")], tasks(Placement::Page));
    let state = fake.state();
    let database = state.written("/databases")[0];
    assert!(database.get("icon").is_none());
    assert!(!database["initial_data_source"]["properties"]["Status"]["status"].is_null());
    assert!(warned(&result.warnings, "refused the icon ✅"));
    assert!(!warned(&result.warnings, "status fields"));
}

#[test]
fn refused_status_fields_do_not_cost_the_icon() {
    let fake = FakeNotion::default();
    fake.state().refuse_status = true;
    let result = push(&fake, vec![database_block("db1")], tasks(Placement::Page));
    assert_eq!(fake.state().written("/databases")[0]["icon"]["emoji"], "✅");
    assert!(!warned(&result.warnings, "refused the icon"));
    assert!(warned(&result.warnings, "became select fields"));
}

#[test]
fn an_unclear_answer_leaves_the_rows_out_and_counts_them() {
    let fake = FakeNotion::default();
    fake.state().database_status = Some(503);
    let result = push(&fake, vec![database_block("db1"), text_block("x")], tasks(Placement::Inline));
    assert_eq!(fake.state().created().len(), 1);
    assert!(warned(&result.warnings, "its rows were left out to avoid writing them twice"));
    assert_eq!((result.notes, result.incomplete), (1, 3));
}

#[test]
fn a_full_page_database_beside_other_text_is_named_after_its_note() {
    let mut database = tasks(Placement::Page);
    database.title = String::new();
    let fake = FakeNotion::default();
    push(&fake, vec![text_block("About"), database_block("db1")], database);
    assert_eq!(fake.state().written("/databases")[0]["title"][0]["text"]["content"], "Home");
}

#[test]
fn a_changed_cell_counts_as_an_edit() {
    let mut database = tasks(Placement::Inline);
    database.properties[9]["type"] = json!("edited");
    database.rows[0].modified_at = STAMP + std::time::Duration::from_secs(3600);
    let fake = FakeNotion::default();
    push(&fake, vec![database_block("db1"), text_block("x")], database);
    let state = fake.state();
    let made = |row: usize| state.created()[row]["properties"]["Made"]["date"]["start"].clone();
    assert_eq!([made(1), made(2)], ["2026-02-03T05:05:06.000Z", "2026-02-03T04:05:06.000Z"]);
}

#[test]
fn a_board_is_grouped_as_mnemo_shows_it() {
    let group_of = |group: Value, remove: &[&str]| {
        let mut database = tasks(Placement::Inline);
        database.properties.retain(|property| !remove.contains(&property["id"].as_str().unwrap()));
        database.views = vec![json!({ "id": "v", "name": "B", "layout": "board", "order": "k", "group": group })];
        let fake = FakeNotion::default();
        let result = push(&fake, vec![database_block("db1"), text_block("x")], database);
        let view = fake.state().written("/views")[0].clone();
        (view["type"].clone(), view["configuration"]["group_by"]["type"].clone(), result.warnings)
    };
    let kinds = |(layout, group, _): (Value, Value, Vec<String>)| (layout, group);
    assert_eq!(kinds(group_of(json!({ "propertyId": "place" }), &[])), (json!("board"), json!("select")));
    // Mnemo can't group a board by labels, and shows the status first.
    assert_eq!(kinds(group_of(json!({ "propertyId": "tags" }), &[])), (json!("board"), json!("status")));
    assert_eq!(kinds(group_of(Value::Null, &["state", "place"])), (json!("board"), json!("checkbox")));
    let (layout, group, warnings) = group_of(Value::Null, &["state", "place", "done"]);
    assert_eq!((layout, group), (json!("table"), Value::Null));
    assert!(warned(&warnings, "became a table"));
}

//! Notion databases that stay databases in Mnemo.

mod common;

use bridge_core::mnemo::{stable_id, BlockType};
use bridge_core::notion::{ColorMap, WalkOptions, WalkResult};
use bridge_core::package::{write_package, Package};
use common::*;
use serde_json::{json, Value};

fn fields() -> Value {
    json!({
        "Priority": { "id": "prio", "type": "select", "select": { "options": [
            { "id": "o1", "name": "High", "color": "red" }, { "id": "o2", "name": "Low", "color": "default" },
        ] } },
        "Task": { "id": "title", "type": "title", "title": {} },
        "Status": { "id": "stat", "type": "status", "status": {
            "default_option": "Not started",
            "options": [
                { "id": "s1", "name": "Not started", "color": "gray" },
                { "id": "s2", "name": "Doing it", "color": "blue" },
                { "id": "s3", "name": "Done", "color": "green" },
            ],
            "groups": [
                { "name": "Å gjøre", "option_ids": ["s1"] },
                { "name": "In progress", "option_ids": ["s2"] },
                { "name": "Complete", "option_ids": ["s3"] },
            ],
        } },
        "Tags": { "id": "tags", "type": "multi_select", "multi_select": { "options": [
            { "id": "t1", "name": "a", "color": "purple" }, { "id": "t2", "name": "b", "color": "brown" },
        ] } },
        "Due": { "id": "due", "type": "date", "date": {} },
        "Share": { "id": "share", "type": "number", "number": { "format": "percent" } },
        "Price": { "id": "price", "type": "number", "number": { "format": "euro" } },
        "Notes": { "id": "notes", "type": "rich_text", "rich_text": {}, "description": "What to remember" },
        "Paid": { "id": "paid", "type": "checkbox", "checkbox": {} },
        "Site": { "id": "site", "type": "url", "url": {} },
        "Total": { "id": "total", "type": "formula", "formula": { "expression": "1" } },
        "People": { "id": "ppl", "type": "people", "people": {} },
        "Related": { "id": "rel", "type": "relation", "relation": {} },
        "Made": { "id": "made", "type": "created_time", "created_time": {} },
        "Go": { "id": "go", "type": "button", "button": {} },
    })
}

fn row(id: &str, title: &str, created: &str, values: Value) -> Value {
    let mut row = page(id, title, json!({ "type": "data_source_id", "data_source_id": "d1-source", "database_id": "d1" }));
    let name = row["properties"]["title"].take();
    row["properties"] = json!({ "Task": name });
    row["created_time"] = json!(created);
    for (name, value) in values.as_object().unwrap() {
        let kind = value.as_object().unwrap().keys().next().unwrap().clone();
        row["properties"][name] = value.clone();
        row["properties"][name]["type"] = json!(kind);
    }
    row
}

fn rows() -> Vec<Value> {
    vec![
        row("r2", "Second", "2026-01-02T00:00:00.000Z", json!({ "Total": { "formula": { "type": "number", "number": 2 } } })),
        row(
            "r1",
            "First",
            "2026-01-01T00:00:00.000Z",
            json!({
                "Priority": { "select": { "id": "o1", "name": "High" } },
                "Status": { "status": { "id": "s2", "name": "Doing it" } },
                "Tags": { "multi_select": [{ "name": "b" }, { "name": "a" }, { "name": "b" }] },
                "Due": { "date": { "start": "2026-03-01", "end": "2026-03-04", "time_zone": null } },
                "Share": { "number": 0.07 },
                "Price": { "number": 12.5 },
                "Notes": { "rich_text": rich("Remember") },
                "Paid": { "checkbox": true },
                "Site": { "url": "https://mnemo.one" },
                "Total": { "formula": { "type": "number", "number": 3 } },
                "People": { "people": [{ "name": "Ada" }, { "name": "Grace" }] },
                "Related": { "relation": [{ "id": "r2" }] },
            }),
        ),
        row("r3", "", "2026-01-03T00:00:00.000Z", json!({ "Paid": { "checkbox": false }, "Site": { "url": null } })),
    ]
}

fn view(id: &str, kind: &str, more: Value) -> Value {
    let mut view = json!({ "id": id, "type": kind, "name": id, "data_source_id": "d1-source", "filter": null, "sorts": null, "configuration": null });
    for (key, value) in more.as_object().unwrap() {
        view[key] = value.clone();
    }
    view
}

/// A page with an inline database between two paragraphs.
fn inline() -> FakeNotion {
    let fake = FakeNotion::default()
        .with_pages(vec![top("p1", "Home")].into_iter().chain(rows()).collect())
        .with_children("p1", vec![para("b1", "above"), block("d1", "child_database", json!({ "title": "Tasks" })), para("b2", "below")])
        .with_children("r1", vec![para("b3", "body")]);
    fake.state().databases = vec![json!({
        "object": "database", "id": "d1", "title": rich("Tasks"), "is_inline": true, "properties": fields(),
        "parent": { "type": "page_id", "page_id": "p1" },
        "created_time": "2026-01-01T00:00:00.000Z", "last_edited_time": "2026-01-05T00:00:00.000Z",
    })];
    fake.state().rows.insert("d1".to_owned(), rows());
    fake
}

fn full_page() -> FakeNotion {
    let fake = inline();
    fake.state().databases[0]["is_inline"] = json!(false);
    fake.state().databases[0]["icon"] = json!({ "type": "emoji", "emoji": "✅" });
    fake
}

fn exported(fake: &FakeNotion, pages: &[&str]) -> WalkResult {
    run(fake, &ColorMap::default(), &WalkOptions::default(), pages).0
}

fn property<'a>(result: &'a WalkResult, name: &str) -> &'a Value {
    result.databases[0].properties.iter().find(|p| p["name"] == name).unwrap_or_else(|| panic!("no field {name}"))
}

fn option_id(result: &WalkResult, name: &str, option: &str) -> Value {
    let options = property(result, name)["config"]["options"].as_array().unwrap();
    options.iter().find(|o| o["name"] == option).unwrap()["id"].clone()
}

fn cell(result: &WalkResult, row: usize, name: &str) -> Value {
    let id = property(result, name)["id"].as_str().unwrap();
    result.databases[0].rows[row].values.get(id).cloned().unwrap_or_default()
}

#[test]
fn an_inline_database_is_hosted_by_its_page_where_it_sat() {
    let result = exported(&inline(), &["p1"]);
    let home = &result.notes[0];
    let kinds: Vec<BlockType> = home.blocks.iter().map(|b| b.kind).collect();
    assert_eq!(kinds, [BlockType::Text, BlockType::Database, BlockType::Text]);
    let database = &result.databases[0];
    assert_eq!(home.to_json()["blocks"][1]["payload"], json!({ "kind": "database", "databaseId": database.id }));
    assert_eq!((&database.host_note_id, database.title.as_str()), (&home.id, "Tasks"));

    // Rows are sub-notes of the host, oldest first, without a table or tags for their fields.
    let titles: Vec<&str> = database
        .rows
        .iter()
        .map(|row| {
            let note = result.notes.iter().find(|n| n.id == row.note_id).unwrap();
            assert_eq!(note.parent_note_id.as_ref(), Some(&home.id));
            assert!(note.tags.is_empty() && note.blocks.iter().all(|b| b.kind != BlockType::Table));
            note.title.as_str()
        })
        .collect();
    assert_eq!(titles, ["First", "Second", ""]);
    assert_eq!(result.folders.len(), 1);
    assert_eq!(result.skipped, 0);
}

#[test]
fn a_full_page_database_gets_a_note_that_its_page_links_to() {
    let result = exported(&full_page(), &["p1"]);
    let host = result.notes.iter().find(|n| n.title == "Tasks").unwrap();
    assert_eq!(host.emoji.as_deref(), Some("✅"));
    assert_eq!(host.parent_note_id.as_ref(), Some(&result.notes[0].id));
    assert_eq!(result.notes[0].to_json()["blocks"][1]["payload"]["referenceNoteId"], host.id);
    assert_eq!(host.blocks.len(), 1);
    assert_eq!(result.databases[0].host_note_id, host.id);
    // Rows keep the note ids earlier versions gave them.
    assert_eq!(result.databases[0].rows[0].note_id, stable_id(&["note", "r1"]));
}

#[test]
fn a_database_exported_without_its_page_shares_no_ids_with_the_inline_one() {
    let fake = inline();
    let client = fake.client();
    let mut assets = bridge_core::notion::AssetStore::new(&client);
    let options = WalkOptions::default();
    let alone = bridge_core::notion::walk(&client, &ColorMap::default(), &mut assets, &options, &[], &["d1".into()], &mut |_| Ok(())).unwrap();
    let together = exported(&fake, &["p1"]);
    assert_eq!(alone.databases[0].rows.len(), 3);
    assert_ne!(alone.databases[0].id, together.databases[0].id);
    assert_ne!(alone.databases[0].rows[0].note_id, together.databases[0].rows[0].note_id);
}

#[test]
fn fields_keep_their_type_and_settings() {
    let result = exported(&inline(), &["p1"]);
    let kinds: Vec<(&str, &str)> =
        result.databases[0].properties.iter().map(|p| (p["name"].as_str().unwrap(), p["type"].as_str().unwrap())).collect();
    let expected = [
        ("Task", "title"), ("Priority", "select"), ("Status", "status"), ("Tags", "multi"), ("Due", "date"),
        ("Share", "number"), ("Price", "number"), ("Notes", "text"), ("Paid", "check"), ("Site", "url"),
        ("Total", "number"), ("People", "text"), ("Related", "text"), ("Made", "created"),
    ];
    assert_eq!(kinds, expected);
    assert_eq!(property(&result, "Task")["id"], "title");
    assert_eq!(property(&result, "Share")["config"]["format"], "percent");
    assert_eq!(property(&result, "Price")["config"], json!({ "currency": "EUR", "format": "currency" }));
    assert_eq!(property(&result, "Notes")["description"], "What to remember");
    let status = &property(&result, "Status")["config"];
    let groups: Vec<&Value> = status["options"].as_array().unwrap().iter().map(|o| &o["group"]).collect();
    assert_eq!(groups, ["todo", "doing", "done"]);
    assert_eq!(status["default"], option_id(&result, "Status", "Not started"));
    let tags = &property(&result, "Tags")["config"]["options"];
    assert_eq!((&tags[0]["color"], &tags[1]["color"]), (&json!("violet"), &json!("amber")));
    assert!(property(&result, "Priority")["config"]["options"][1].get("color").is_none());
}

#[test]
fn values_become_cells_and_empty_ones_have_none() {
    let result = exported(&inline(), &["p1"]);
    let first = |name: &str| cell(&result, 0, name);
    assert_eq!(first("Priority"), json!({ "t": "select", "v": option_id(&result, "Priority", "High") }));
    assert_eq!(first("Status"), json!({ "t": "status", "v": option_id(&result, "Status", "Doing it") }));
    let tags = [option_id(&result, "Tags", "b"), option_id(&result, "Tags", "a")];
    assert_eq!(first("Tags"), json!({ "t": "multi", "v": tags }));
    assert_eq!(first("Due"), json!({ "t": "date", "v": { "start": "2026-03-01", "end": "2026-03-04" } }));
    assert_eq!(first("Share"), json!({ "t": "number", "v": 7.0 }));
    assert_eq!(first("Price"), json!({ "t": "number", "v": 12.5 }));
    assert_eq!(first("Notes"), json!({ "t": "text", "v": "Remember" }));
    assert_eq!(first("Paid"), json!({ "t": "check", "v": true }));
    assert_eq!(first("Site"), json!({ "t": "url", "v": "https://mnemo.one" }));
    assert_eq!(first("Total"), json!({ "t": "number", "v": 3 }));
    assert_eq!(first("People"), json!({ "t": "text", "v": "Ada, Grace" }));
    assert_eq!(first("Related"), json!({ "t": "text", "v": "Second" }));
    assert!(result.databases[0].rows[2].values.is_empty());
}

#[test]
fn views_keep_layout_fields_filters_sorts_and_grouping() {
    let fake = inline();
    let table = json!({
        "filter": { "and": [
            { "property": "Priority", "select": { "equals": ["High", "Low"] } },
            { "property": "share", "number": { "greater_than": 0.5 } },
            { "property": "Total", "formula": { "number": { "less_than": 9 } } },
            { "property": "Notes", "rich_text": { "is_not_empty": true } },
            { "timestamp": "created_time", "created_time": { "on_or_after": "2026-01-01" } },
        ] },
        "quick_filters": { "Paid": { "checkbox": { "equals": true } }, "Site": {} },
        "sorts": [{ "property": "Due", "direction": "descending" }, { "timestamp": "created_time", "direction": "ascending" }],
        "configuration": { "type": "table", "properties": [
            { "property_id": "due", "visible": true, "width": 120 },
            { "property_id": "title", "visible": true, "width": 300 },
            { "property_id": "site", "visible": false },
        ] },
    });
    let board = json!({ "configuration": {
        "type": "board",
        "group_by": { "type": "status", "property_id": "stat", "group_by": "group", "hide_empty_groups": true },
        "properties": [{ "property_id": "prio", "visible": true }],
    } });
    let views = vec![view("Main", "table", table), view("Board", "board", board), view("Cal", "calendar", json!({})), view("Form", "form", json!({}))];
    fake.state().views.insert("d1".to_owned(), views);
    let result = exported(&fake, &["p1"]);
    let id = |name: &str| property(&result, name)["id"].clone();
    let views = &result.databases[0].views;
    let layouts: Vec<&Value> = views.iter().map(|v| &v["layout"]).collect();
    assert_eq!(layouts, ["table", "board", "table"]);

    let main = &views[0];
    let filters: Vec<Value> =
        main["filters"].as_array().unwrap().iter().map(|f| json!([f["propertyId"], f["condition"], f["value"]])).collect();
    let options = [option_id(&result, "Priority", "High"), option_id(&result, "Priority", "Low")];
    let expected = [
        json!([id("Priority"), "is", options]),
        json!([id("Share"), "gt", 50.0]),
        json!([id("Total"), "lt", 9]),
        json!([id("Notes"), "is_not_empty", null]),
        json!([id("Made"), "on_or_after", { "start": "2026-01-01" }]),
        json!([id("Paid"), "is", true]),
    ];
    assert_eq!(filters, expected);
    let sorts: Vec<(&Value, &Value)> = main["sorts"].as_array().unwrap().iter().map(|s| (&s["propertyId"], &s["direction"])).collect();
    assert_eq!(sorts, [(&id("Due"), &json!("desc")), (&id("Made"), &json!("asc"))]);
    assert_eq!(main["visible"].as_array().unwrap()[..2], [id("Due"), json!("title")]);
    assert!(!main["visible"].as_array().unwrap().contains(&id("Site")));
    assert_eq!(main["widths"]["title"], 300.0);
    // The first view decides the order of the fields.
    assert_eq!(result.databases[0].properties[1]["name"], "Due");

    assert_eq!(views[1]["group"], json!({ "propertyId": id("Status"), "hideEmpty": true }));
    assert_eq!(views[1]["visible"], json!(["title", id("Priority")]));
    assert!(warned(&result.warnings, "'Cal' is a calendar") && warned(&result.warnings, "'Form' is a form"));
    assert!(!warned(&result.warnings, "has a filter"));
}

#[test]
fn a_filter_mnemo_does_not_have_is_named_and_the_rest_are_kept() {
    let fake = inline();
    let filters = [
        json!({ "or": [{ "property": "Paid", "checkbox": { "equals": true } }, { "property": "Site", "url": { "is_empty": true } }] }),
        json!({ "property": "Due", "date": { "past_week": {} } }),
        json!({ "property": "Due", "date": { "equals": "today" } }),
        json!({ "property": "People", "people": { "contains": "me" } }),
    ];
    let paid = json!({ "property": "Paid", "checkbox": { "equals": true } });
    let views = filters.iter().enumerate().map(|(i, f)| view(&format!("v{i}"), "table", json!({ "filter": { "and": [f, paid] } })));
    fake.state().views.insert("d1".to_owned(), views.collect());
    let result = exported(&fake, &["p1"]);
    for (index, view) in result.databases[0].views.iter().enumerate() {
        assert_eq!(view["filters"].as_array().unwrap().len(), 1, "{index}");
        assert!(warned(&result.warnings, &format!("'v{index}' has a filter")), "{index}");
    }
}

#[test]
fn unreadable_views_leave_one_table_with_every_field() {
    let fake = inline();
    fake.state().unreadable.insert("views of d1".to_owned());
    let result = exported(&fake, &["p1"]);
    assert_eq!(result.databases[0].views.len(), 1);
    assert_eq!(result.databases[0].views[0]["visible"].as_array().unwrap().len(), 14);
    assert!(warned(&result.warnings, "could not read the views"));
}

#[test]
fn a_whole_workspace_keeps_databases_and_finds_rows_the_search_missed() {
    let fake = inline();
    fake.state().pages.retain(|page| page["id"] != "r2");
    let result = exported(&fake, &[]);
    assert_eq!(result.databases[0].rows.len(), 3);
    assert_eq!(result.databases[0].host_note_id, stable_id(&["note", "p1"]));
}

#[test]
fn a_database_inside_a_row_is_hosted_by_the_row() {
    for whole in [true, false] {
        let fake = inline();
        {
            let mut state = fake.state();
            let mut inner = row("i1", "Inner", "2026-01-01T00:00:00.000Z", json!({}));
            inner["parent"] = json!({ "type": "database_id", "database_id": "d2" });
            state.pages.push(inner.clone());
            state.rows.insert("d2".to_owned(), vec![inner]);
            state.children.insert("r1".to_owned(), vec![block("d2", "child_database", json!({ "title": "Sub" }))]);
            // Listed first, so its host has to wait for the outer one.
            state.databases.insert(0, json!({
                "id": "d2", "title": rich("Sub"), "is_inline": true, "properties": fields(), "parent": { "type": "page_id", "page_id": "r1" },
            }));
        }
        let result = exported(&fake, if whole { &[] } else { &["p1"] });
        let outer = result.databases.iter().find(|d| d.title == "Tasks").unwrap();
        let inner = result.databases.iter().find(|d| d.title == "Sub").unwrap();
        assert_eq!(inner.host_note_id, outer.rows[0].note_id);
        let host = result.notes.iter().find(|n| n.id == inner.host_note_id).unwrap();
        assert_eq!(host.blocks[0].kind, BlockType::Database);
        assert_eq!(result.notes.iter().find(|n| n.title == "Inner").unwrap().parent_note_id.as_ref(), Some(&host.id));
    }
}

#[test]
fn each_data_source_is_a_database_of_its_own() {
    let fake = full_page();
    {
        let mut state = fake.state();
        let source = |id: &str, name: &str| json!({ "id": id, "title": rich(name), "properties": fields() });
        state.databases[0]["data_sources"] = json!([
            source("sa", "Books"), source("sb", "Films"),
            { "id": "sc", "title": rich("Elsewhere"), "properties": fields(), "parent": { "type": "database_id", "database_id": "other" } },
        ]);
        let rows = state.rows.remove("d1").unwrap();
        state.rows.insert("sa".to_owned(), rows[..1].to_vec());
        state.rows.insert("sb".to_owned(), rows[1..].to_vec());
    }
    let result = exported(&fake, &["p1"]);
    let titles: Vec<(&str, usize)> = result.databases.iter().map(|d| (d.title.as_str(), d.rows.len())).collect();
    assert_eq!(titles, [("Books", 1), ("Films", 2)]);
    let host = result.notes.iter().find(|n| n.title == "Tasks").unwrap();
    assert_eq!(host.blocks.len(), 2);
}

#[test]
fn a_linked_database_keeps_its_title() {
    let fake = inline();
    fake.state().databases[0]["data_sources"] = json!([]);
    let result = exported(&fake, &["p1"]);
    assert!(result.databases.is_empty());
    assert_eq!(result.notes[0].to_json()["blocks"][1]["spans"][0]["text"], "Tasks");
}

#[test]
fn rows_past_the_limit_are_left_out_of_the_database() {
    let options = WalkOptions { limit: Some(2), ..Default::default() };
    let result = run(&inline(), &ColorMap::default(), &options, &["p1"]).0;
    assert_eq!(result.notes.len(), 2);
    assert_eq!(result.databases[0].rows.len(), 1);
}

#[test]
fn a_row_exported_without_its_database_keeps_the_table() {
    let result = exported(&inline(), &["r1"]);
    assert!(result.databases.is_empty());
    assert_eq!(result.notes[0].blocks[0].kind, BlockType::Table);
    assert_eq!(result.notes[0].tags, ["Doing it", "High", "a", "b"]);
}

#[test]
fn the_package_lists_databases_only_when_it_has_some() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.mnemo");
    let write = |result: &WalkResult| {
        write_package(&path, &result.notes, &result.folders, &result.databases, &Default::default(), "t", STAMP).unwrap();
        Package::read(&path).unwrap()
    };
    let package = write(&exported(&inline(), &["p1"]));
    let entry = &package.manifest["entries"][1];
    assert_eq!((&entry["payloadType"], &entry["itemCount"], &entry["path"]), (&json!("databases"), &json!(1), &json!("payloads/databases")));
    assert_eq!(package.databases["databases"][0]["placement"], "inline");
    assert_eq!(package.databases["rows"].as_array().unwrap().len(), 3);

    let plain = FakeNotion::default().with_pages(vec![top("p1", "Plain")]);
    let package = write(&exported(&plain, &["p1"]));
    assert_eq!(package.manifest["entries"].as_array().unwrap().len(), 1);
    assert!(package.databases.is_null());
}

#[test]
fn a_page_the_database_did_not_list_keeps_its_fields_in_a_table() {
    let fake = inline();
    fake.state().rows.get_mut("d1").unwrap().retain(|row| row["id"] != "r1");
    let result = exported(&fake, &[]);
    assert_eq!(result.databases[0].rows.len(), 2);
    let note = result.notes.iter().find(|note| note.title == "First").unwrap();
    assert_eq!(note.blocks[0].kind, BlockType::Table);
    assert_eq!(note.tags, ["Doing it", "High", "a", "b"]);
}

#[test]
fn rows_listed_with_only_a_title_are_fetched() {
    let fake = inline();
    fake.state().bare_rows = true;
    let result = exported(&fake, &["p1"]);
    assert_eq!(cell(&result, 0, "Share"), json!({ "t": "number", "v": 7.0 }));
}

#[test]
fn a_formula_notion_cannot_give_leaves_the_others_as_numbers() {
    let fake = inline();
    for row in fake.state().rows.get_mut("d1").unwrap() {
        if row["id"] == "r2" {
            row["properties"]["Total"]["formula"] = json!({ "type": "unsupported", "unsupported": {} });
        }
    }
    let result = exported(&fake, &["p1"]);
    assert_eq!(property(&result, "Total")["type"], "number");
    assert_eq!(cell(&result, 0, "Total"), json!({ "t": "number", "v": 3 }));
    assert!(warned(&result.warnings, "doesn't give the result of the field 'Total'"));
}

#[test]
fn views_find_fields_by_encoded_ids_and_name_what_mnemo_changes() {
    let fake = inline();
    let mut state = fake.state();
    state.databases[0]["properties"]["Paid"]["id"] = json!("%3Apa");
    let configuration = json!({ "group_by": { "property_id": ":pa" } });
    let sorts = json!([{ "property": "Go", "direction": "ascending" }]);
    let people = json!({ "group_by": { "property_id": "ppl" } });
    let views = vec![
        view("v1", "board", json!({ "configuration": configuration, "sorts": sorts })),
        view("v2", "board", json!({ "configuration": people })),
    ];
    state.views.insert("d1".to_owned(), views);
    drop(state);
    let result = exported(&fake, &["p1"]);
    assert_eq!(result.databases[0].views[0]["group"]["propertyId"], property(&result, "Paid")["id"]);
    assert!(warned(&result.warnings, "'v1' is sorted by a field"));
    assert!(!warned(&result.warnings, "board 'v1' is grouped"));
    assert!(warned(&result.warnings, "board 'v2' is grouped by a field"));
}

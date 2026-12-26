//! Mnemo's saved views as Notion's.

use serde_json::{json, Value};

use super::reverse_schema::{Column, Columns};
use super::vocabulary::{conditions, EMPTINESS};
use crate::database::{live, TITLE};
use crate::json::{first, items, text};

const LOST_FILTER: &str = "has a filter Notion doesn't have, so it can show more rows";

/// A view as Notion takes it, and the same with only what it can't do without.
pub struct NewView {
    pub name: String,
    pub body: Value,
    pub plain: Value,
    /// What could not be kept, as the end of a sentence about the view.
    pub lost: Vec<&'static str>,
}

/// The views in order. `fields` holds Notion's own settings for each field by name.
pub fn reverse_views(database: &Value, columns: &Columns, fields: &Value) -> Vec<NewView> {
    let mut views: Vec<&Value> = live(&database["views"]).collect();
    views.sort_by_key(|view| text(&view["order"]));
    views.into_iter().map(|view| reverse_view(view, columns, fields)).collect()
}

fn reverse_view(view: &Value, columns: &Columns, fields: &Value) -> NewView {
    let field_id = |column: &Column| fields[&column.name]["id"].clone();
    let own = columns.find(text(&view["group"]["propertyId"])).filter(|column| column.kind != TITLE);
    let mut lost = Vec::new();
    // The types Mnemo groups a board by, in the order it tries them.
    let board_types = ["status", "select", "check"];
    let fallback = || board_types.iter().find_map(|kind| columns.0.iter().find(|column| column.kind == *kind));
    let layout = text(&view["layout"]);
    let group = match layout {
        "board" => own.filter(|column| board_types.contains(&column.kind.as_str())).or_else(fallback),
        _ => own,
    };
    if layout == "board" && group.is_none() {
        lost.push("is a board without a field to group by, which Notion doesn't have, so it became a table");
    }
    let layout = match layout {
        "board" if group.is_some() => "board",
        "list" => "list",
        _ => "table",
    };
    let label = match layout {
        "board" => "Board",
        "list" => "List",
        _ => "Table",
    };
    let name = first(&[text(&view["name"]).trim(), label]).to_owned();
    let group = group.filter(|_| layout != "list").map(|column| {
        let mut group = json!({
            "type": match column.notion_type { "rich_text" => "text", other => other },
            "property_id": field_id(column),
            "sort": { "type": if matches!(column.notion_type, "select" | "multi_select" | "status") { "manual" } else { "ascending" } },
            "hide_empty_groups": view["group"]["hideEmpty"] == true,
        });
        let by = match column.notion_type {
            "status" => Some("option"),
            "date" => Some("month"),
            "rich_text" | "url" | "email" | "phone_number" => Some("exact"),
            _ => None,
        };
        if let Some(by) = by {
            group["group_by"] = json!(by);
        }
        group
    });

    let shown = items(&view["visible"]);
    let mut listed: Vec<(&Column, bool)> = shown.iter().filter_map(|id| Some((columns.find(text(id))?, true))).collect();
    // A view without a list shows everything.
    let rest = columns.0.iter().filter(|column| !shown.iter().any(|id| *id == column.id));
    listed.extend(rest.map(|column| (column, view["visible"].is_null())));
    let properties = listed.into_iter().map(|(column, visible)| {
        let mut entry = json!({ "property_id": field_id(column), "visible": visible });
        if let Some(width) = view["widths"][&column.id].as_f64().filter(|_| layout == "table") {
            entry["width"] = json!(width.round() as u64);
        }
        entry
    });
    let mut configuration = json!({ "type": layout, "properties": properties.collect::<Vec<_>>() });
    let mut plain = json!({ "name": name, "type": layout });
    if let Some(group) = group {
        if layout == "board" {
            plain["configuration"] = json!({ "type": layout, "group_by": group });
        }
        configuration["group_by"] = group;
    }

    let mut filters = Vec::new();
    for filter in live(&view["filters"]) {
        match reverse_filter(filter, columns) {
            Ok(parts) => filters.extend(parts),
            Err(()) if lost.contains(&LOST_FILTER) => {}
            Err(()) => lost.push(LOST_FILTER),
        }
    }
    let sorts: Vec<Value> = live(&view["sorts"])
        .filter_map(|sort| {
            let column = columns.find(text(&sort["propertyId"]))?;
            let direction = if sort["direction"] == "desc" { "descending" } else { "ascending" };
            Some(json!({ "property": column.name, "direction": direction }))
        })
        .collect();

    let mut body = json!({ "name": name, "type": layout, "configuration": configuration });
    match filters.len() {
        0 => {}
        1 => body["filter"] = filters.remove(0),
        _ => body["filter"] = json!({ "and": filters }),
    }
    if !sorts.is_empty() {
        body["sorts"] = json!(sorts);
    }
    NewView { name, body, plain, lost }
}

/// The conditions a filter becomes. One without a value does nothing in Mnemo, so it becomes none.
fn reverse_filter(filter: &Value, columns: &Columns) -> Result<Vec<Value>, ()> {
    let Some(column) = columns.find(text(&filter["propertyId"])) else { return Ok(Vec::new()) };
    let (condition, value) = (text(&filter["condition"]), &filter["value"]);
    let kind = match column.notion_type {
        "title" | "url" | "email" | "phone_number" => "rich_text",
        other => other,
    };
    let part = |condition: &str, value: Value| json!({ "property": column.name, kind: { condition: value } });
    if EMPTINESS.contains(&condition) {
        return Ok(vec![part(condition, json!(true))]);
    }
    if value.is_null() || *value == "" || *value == json!([]) {
        return Ok(Vec::new());
    }
    if condition == "between" {
        let (start, end) = (&value["start"], &value["end"]);
        return if end.is_null() { Ok(Vec::new()) } else { Ok(vec![part("on_or_after", start.clone()), part("on_or_before", end.clone())]) };
    }
    let (_, condition) = conditions(&column.kind).iter().find(|(name, _)| *name == condition).ok_or(())?;
    let value = match column.kind.as_str() {
        "number" => column.number(value).ok_or(())?,
        "select" | "status" | "multi" => {
            json!(items(value).iter().map(|id| column.option(text(id))).collect::<Option<Vec<_>>>().ok_or(())?)
        }
        "date" | "created" | "edited" => value["start"].clone(),
        _ => value.clone(),
    };
    Ok(vec![part(condition, value)])
}

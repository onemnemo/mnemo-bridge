//! Notion's saved views as Mnemo's. A layout Mnemo doesn't have becomes the closest one it has, and
//! a filter it can't express is left out and named in the warnings.

use serde_json::{json, Map, Value};

use super::schema::{decoded, is_moment, Field, Schema};
use super::vocabulary::{conditions, EMPTINESS};
use crate::database::{cut, sort_keys, ItemIds, MAX_NAME, TITLE};
use crate::json::{first, items, text};

/// The ids of the fields in the order the first view shows them.
pub fn field_order(views: &[Value]) -> Vec<String> {
    let shown = views.iter().map(|view| items(&view["configuration"]["properties"])).find(|list| !list.is_empty());
    shown.unwrap_or_default().iter().map(|entry| decoded(text(&entry["property_id"]))).collect()
}

/// The views in order, or one plain table when there are none.
pub fn convert_views(views: &[Value], schema: &Schema, ids: &mut ItemIds, warnings: &mut Vec<String>) -> Vec<Value> {
    let mut out: Vec<Value> = views.iter().filter_map(|view| convert_view(view, schema, ids, warnings)).collect();
    if out.is_empty() {
        out.push(json!({
            "id": ids.id(&["view", "default"]),
            "name": "",
            "layout": "table",
            "filters": [],
            "sorts": [],
            "visible": schema.fields.iter().map(|field| &field.id).collect::<Vec<_>>(),
        }));
    }
    let count = out.len();
    for (view, key) in out.iter_mut().zip(sort_keys(count)) {
        view["order"] = json!(key);
        view["openIn"] = json!("peek");
        view["ownerBlockId"] = Value::Null;
    }
    out
}

fn convert_view(view: &Value, schema: &Schema, ids: &mut ItemIds, warnings: &mut Vec<String>) -> Option<Value> {
    let kind = text(&view["type"]);
    let name = first(&[text(&view["name"]), kind]);
    let layout = match kind {
        "table" | "board" | "list" => kind,
        "gallery" => "list",
        "calendar" | "timeline" | "map" => "table",
        _ => {
            warnings.push(format!("the view '{name}' is a {kind}, which Mnemo doesn't have, so it was left out"));
            return None;
        }
    };
    if layout != kind {
        warnings.push(format!("the view '{name}' is a {kind}, which Mnemo doesn't have, so it became a {layout}"));
    }

    let id = text(&view["id"]);
    let config = &view["configuration"];
    let mut widths = Map::new();
    let listed = items(&config["properties"]);
    let mut visible: Vec<&String> = Vec::new();
    for entry in listed {
        let Some(field) = schema.find(text(&entry["property_id"])) else { continue };
        if entry["visible"] != false {
            visible.push(&field.id);
        }
        if let Some(width) = entry["width"].as_f64().filter(|width| *width > 0.0 && kind == "table") {
            widths.insert(field.id.clone(), json!(width));
        }
    }
    // A table shows the fields it has no setting for. Other layouts hide them.
    if listed.is_empty() || layout == "table" {
        let named = |field: &&Field| listed.iter().any(|entry| schema.find(text(&entry["property_id"])).is_some_and(|f| f.id == field.id));
        visible.extend(schema.fields.iter().filter(|field| !named(field)).map(|field| &field.id));
    }
    if !visible.iter().any(|id| *id == TITLE) {
        visible.insert(0, &schema.fields[0].id);
    }

    let mut filters = Vec::new();
    let mut left_out = false;
    let quick = view["quick_filters"].as_object().into_iter().flatten().filter_map(|(property, test)| {
        let mut filter = test.as_object().filter(|test| !test.is_empty())?.clone();
        filter.insert("property".to_owned(), json!(property));
        Some(Value::Object(filter))
    });
    for filter in std::iter::once(view["filter"].clone()).chain(quick).filter(|filter| !filter.is_null()) {
        for part in parts(&filter) {
            match convert_filter(part, schema) {
                Some(mut filter) => {
                    filter["id"] = json!(ids.id(&["filter", id, &filters.len().to_string()]));
                    filters.push(filter);
                }
                None => left_out = true,
            }
        }
    }
    if left_out {
        warnings.push(format!("the view '{name}' has a filter Mnemo doesn't have, so it can show more rows than in Notion"));
    }

    let mut sorts = Vec::new();
    for sort in items(&view["sorts"]) {
        let field = target(sort, schema);
        if field.is_none() {
            warnings.push(format!("the view '{name}' is sorted by a field Mnemo doesn't have, so its rows can be in another order"));
        }
        if let Some(field) = field {
            sorts.push(json!({
                "id": ids.id(&["sort", id, &sorts.len().to_string()]),
                "propertyId": field.id,
                "direction": if sort["direction"] == "descending" { "desc" } else { "asc" },
            }));
        }
    }

    let group = &config["group_by"];
    let field = schema.find(text(&group["property_id"])).filter(|field| field.kind != TITLE);
    if layout == "board" && !field.is_some_and(|field| matches!(field.kind, "status" | "select" | "check")) {
        warnings.push(format!("the board '{name}' is grouped by a field Mnemo can't group a board by, so Mnemo chooses another"));
    }
    let group = field.map(|field| {
        json!({ "propertyId": field.id, "hideEmpty": group["hide_empty_groups"] == true })
    });

    let name = if view["name"].is_null() { "" } else { cut(text(&view["name"]), MAX_NAME) };
    Some(json!({
        "id": ids.id(&["view", id]),
        "name": name,
        "layout": layout,
        "filters": filters,
        "sorts": sorts,
        "group": group,
        "visible": visible,
        "widths": widths,
    }))
}

/// The field a filter or sort is about.
fn target<'a>(rule: &Value, schema: &'a Schema) -> Option<&'a Field> {
    match text(&rule["timestamp"]) {
        "" => schema.find(text(&rule["property"])),
        timestamp => schema.fields.iter().find(|field| field.notion_type == timestamp),
    }
}

/// The conditions that must all hold. Mnemo has no other way to join them.
fn parts(filter: &Value) -> Vec<&Value> {
    match (&filter["and"], &filter["or"]) {
        (Value::Array(all), _) => all.iter().flat_map(parts).collect(),
        (_, Value::Array(any)) if any.len() == 1 => parts(&any[0]),
        _ => vec![filter],
    }
}

fn convert_filter(filter: &Value, schema: &Schema) -> Option<Value> {
    let field = target(filter, schema)?;
    let (mut kind, mut test) = filter.as_object()?.iter().find(|(_, value)| value.is_object())?;
    if kind == "formula" || (kind == "rollup" && !field_is_text(field)) {
        (kind, test) = test.as_object()?.iter().find(|(_, value)| value.is_object())?;
    }
    let (condition, value) = test.as_object()?.iter().next()?;
    if EMPTINESS.contains(&condition.as_str()) {
        return Some(json!({ "propertyId": field.id, "condition": condition }));
    }
    // People and relations are compared by id, and only their names are in Mnemo.
    if matches!(kind.as_str(), "people" | "relation" | "files" | "rollup" | "unique_id" | "verification") {
        return None;
    }
    let (condition, _) = conditions(field.kind).iter().find(|(_, notion)| notion == condition)?;
    let value = match field.kind {
        "number" => field.number(value)?,
        "check" => json!(value.as_bool()?),
        "select" | "status" | "multi" => {
            let names = if value.is_array() { items(value) } else { std::slice::from_ref(value) };
            json!(names.iter().map(|name| field.option(text(name))).collect::<Option<Vec<_>>>()?)
        }
        "date" | "created" | "edited" => {
            let day = text(value).get(..10).filter(|day| is_moment(day))?;
            json!({ "start": day })
        }
        _ => json!(value.as_str()?),
    };
    Some(json!({ "propertyId": field.id, "condition": condition, "value": value }))
}

fn field_is_text(field: &Field) -> bool {
    field.kind == "text"
}

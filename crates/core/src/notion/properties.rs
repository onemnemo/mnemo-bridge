//! A database row's properties, as a table at the top of its note and as tags.

use serde_json::Value;

use super::colors::ColorMap;
use super::rich_text::{date_text, spans};
use crate::json::{flag, items, text};
use crate::mnemo::{stable_id, Block, BlockType, Payload, Span, TextStyle};

pub fn property_table(page: &Value, colors: &ColorMap) -> Option<Block> {
    let page_id = text(&page["id"]);
    let mut properties: Vec<(&String, &Value)> = page["properties"].as_object()?.iter().collect();
    properties.sort_unstable_by_key(|(name, _)| *name);

    // Ids come from the name, so adding a property keeps the others.
    let cell = |role: &str, name: &str, spans: Vec<Span>| {
        Block::new(BlockType::TableCell, stable_id(&[role, page_id, name])).spans(spans).payload(Payload::cell())
    };
    let rows: Vec<Block> = properties
        .into_iter()
        .filter(|(_, property)| property["type"] != "title")
        .filter_map(|(name, property)| {
            let value = property_spans(property, colors)?;
            let label = Span::styled(name, TextStyle { bold: true, ..TextStyle::default() });
            Some(
                Block::new(BlockType::TableRow, stable_id(&["prop-row", page_id, name]))
                    .children(vec![cell("prop-key", name, vec![label]), cell("prop-value", name, value)]),
            )
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(
        Block::new(BlockType::Table, stable_id(&["prop-table", page_id]))
            .payload(Payload::table(vec![false; rows.len()], vec![true, false]))
            .children(rows),
    )
}

/// One property's value, or `None` when it is unset.
fn property_spans(property: &Value, colors: &ColorMap) -> Option<Vec<Span>> {
    let kind = text(&property["type"]);
    let value = &property[kind];
    let link = |prefix: &str| {
        let target = text(value);
        (!target.is_empty()).then(|| vec![Span::styled(target, TextStyle::link(&format!("{prefix}{target}")))])
    };
    let shown = match kind {
        "rich_text" => return flag(value).then(|| spans(value, colors)),
        "url" => return link(""),
        "email" => return link("mailto:"),
        "phone_number" => return link("tel:"),
        "select" | "status" | "created_by" | "last_edited_by" => text(&value["name"]).to_owned(),
        "multi_select" | "people" | "files" => names(value),
        "checkbox" => mark(flag(value)),
        "formula" => scalar(&value[text(&value["type"])]),
        "rollup" => match &value[text(&value["type"])] {
            Value::Array(list) if list.is_empty() => String::new(),
            Value::Array(list) => format!("{} item(s)", list.len()),
            inner => scalar(inner),
        },
        "relation" => match items(value).len() {
            0 => String::new(),
            count => format!("{count} linked page(s)"),
        },
        "unique_id" => match (text(&value["prefix"]), scalar(&value["number"])) {
            ("", number) => number,
            (_, number) if number.is_empty() => number,
            (prefix, number) => format!("{prefix}-{number}"),
        },
        "verification" => text(&value["state"]).to_owned(),
        _ => scalar(value),
    };
    (!shown.is_empty()).then(|| vec![Span::plain(shown)])
}

/// A value of any type as text. Formulas and rollups can hold all of these.
fn scalar(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(on) => mark(*on),
        Value::Number(number) => number.to_string(),
        Value::String(content) => content.clone(),
        Value::Array(list) if list.is_empty() => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        Value::Object(map) if map.contains_key("start") => date_text(value),
        Value::Object(map) if flag(map.get("name").unwrap_or(&Value::Null)) => text(&value["name"]).to_owned(),
        other => other.to_string(),
    }
}

fn mark(on: bool) -> String {
    if on { "✓" } else { "✗" }.to_owned()
}

fn names(list: &Value) -> String {
    let names: Vec<&str> = items(list).iter().map(|item| text(&item["name"])).filter(|n| !n.is_empty()).collect();
    names.join(", ")
}

/// Sorted, so exporting again doesn't reorder them.
pub fn tags(page: &Value) -> Vec<String> {
    let mut tags = Vec::new();
    for property in page["properties"].as_object().into_iter().flat_map(|p| p.values()) {
        match text(&property["type"]) {
            kind @ ("select" | "status") => tags.push(text(&property[kind]["name"])),
            kind @ "multi_select" => tags.extend(items(&property[kind]).iter().map(|item| text(&item["name"]))),
            _ => {}
        }
    }
    tags.retain(|tag| !tag.is_empty());
    tags.sort_unstable();
    tags.dedup();
    tags.into_iter().map(str::to_owned).collect()
}

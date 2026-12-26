//! A Notion database's fields and values as Mnemo's. A type Mnemo doesn't have becomes text, and a
//! formula or rollup becomes the type all its results have.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};

use super::properties::property_text;
use super::vocabulary::{currency_code, mnemo_type, tint, type_label, STATUS_GROUPS};
use crate::database::{cell, cut, unique_name, ItemIds, MAX_NAME, TITLE};
use crate::json::{flag, items, text};

/// Mnemo shows a longer field description cut off.
const MAX_DESCRIPTION: usize = 280;

pub struct Field {
    pub id: String,
    /// Mnemo's type.
    pub kind: &'static str,
    pub notion_type: String,
    pub notion_id: String,
    pub name: String,
    pub percent: bool,
    options: HashMap<String, String>,
    json: Value,
}

impl Field {
    /// The Mnemo id of an option, by its name in Notion.
    pub fn option(&self, name: &str) -> Option<&String> {
        self.options.get(&name.to_lowercase())
    }

    /// Notion shows 0.5 as 50% and Mnemo shows 50 as 50%.
    pub fn number(&self, value: &Value) -> Option<Value> {
        let number = value.as_f64()?;
        if !self.percent {
            return Some(value.clone());
        }
        // Rounded, because 0.07 times 100 is a little more than 7.
        let scaled = format!("{:.12e}", number * 100.0).parse::<f64>().ok()?;
        Some(json!(scaled))
    }
}

pub struct Schema {
    pub fields: Vec<Field>,
}

impl Schema {
    /// Reads the fields of a data source. `order` holds field ids as the first view shows them.
    pub fn new(source: &Value, rows: &[&Value], order: &[String], ids: &mut ItemIds) -> Self {
        let mut found: Vec<(&String, &Value)> = source["properties"].as_object().into_iter().flatten().collect();
        found.retain(|(_, property)| property["type"] != "button");
        let place = |property: &Value| order.iter().position(|id| *id == decoded(text(&property["id"]))).unwrap_or(usize::MAX);
        found.sort_by_key(|(_, property)| (property["type"] != "title", place(property)));

        let mut used = HashSet::new();
        let mut fields: Vec<Field> = found.into_iter().map(|(name, property)| field(name, property, rows, ids, &mut used)).collect();
        if fields.first().is_none_or(|first| first.kind != TITLE) {
            fields.insert(0, field("", &json!({ "type": "title", "id": "title" }), rows, ids, &mut used));
        }
        Self { fields }
    }

    pub fn to_json(&self) -> Vec<Value> {
        self.fields.iter().map(|field| field.json.clone()).collect()
    }

    /// The field with this id or name, as views refer to fields.
    pub fn find(&self, key: &str) -> Option<&Field> {
        let id = decoded(key);
        self.fields.iter().find(|field| field.notion_id == id).or_else(|| self.fields.iter().find(|field| field.name == key))
    }

    /// A row's cells. `lost` collects what could not be kept, once per field.
    pub fn cells(&self, page: &Value, titles: &dyn Fn(&str) -> Option<String>, lost: &mut BTreeSet<String>) -> Map<String, Value> {
        let mut cells = Map::new();
        for field in &self.fields {
            let property = &page["properties"][&field.name];
            if property["type"] != field.notion_type.as_str() {
                continue;
            }
            if let Some(value) = self::value(field, property, titles, lost) {
                cells.insert(field.id.clone(), cell(field.kind, value));
            }
        }
        cells
    }
}

fn field(name: &str, property: &Value, rows: &[&Value], ids: &mut ItemIds, used: &mut HashSet<String>) -> Field {
    let notion_type = text(&property["type"]).to_owned();
    let notion_id = decoded(text(&property["id"]));
    let kind = mnemo_type(&notion_type).unwrap_or_else(|| computed_type(&notion_type, name, rows));
    let id = if kind == TITLE { TITLE.to_owned() } else { ids.id(&["field", &notion_id]) };
    let config = &property[&notion_type];

    let mut options = HashMap::new();
    let mut settings = Map::new();
    if matches!(kind, "select" | "multi" | "status") {
        let list: Vec<Value> = items(&config["options"])
            .iter()
            .map(|option| {
                let name = text(&option["name"]);
                let id = ids.id(&["option", &notion_id, text(&option["id"])]);
                options.insert(name.to_lowercase(), id.clone());
                let mut out = json!({ "id": id, "name": cut(name, MAX_NAME) });
                if let Some(tint) = tint(text(&option["color"])) {
                    out["color"] = json!(tint);
                }
                if kind == "status" {
                    // The groups can be renamed, so their order tells which is which.
                    let mut groups = items(&config["groups"]).iter();
                    let group = groups.position(|group| items(&group["option_ids"]).contains(&option["id"]));
                    out["group"] = json!(group.and_then(|index| STATUS_GROUPS.get(index)).unwrap_or(&STATUS_GROUPS[0]).0);
                }
                out
            })
            .collect();
        settings.insert("options".to_owned(), json!(list));
        if let Some(default) = options.get(&text(&config["default_option"]).to_lowercase()) {
            settings.insert("default".to_owned(), json!(default));
        }
    }
    let format = text(&config["format"]);
    if notion_type == "number" {
        let shown = match format {
            "number_with_commas" => "separators",
            "percent" => "percent",
            other => match currency_code(other) {
                Some(code) => {
                    settings.insert("currency".to_owned(), json!(code));
                    "currency"
                }
                None => "plain",
            },
        };
        settings.insert("format".to_owned(), json!(shown));
    }

    let shown_name = unique_name(name, type_label(kind), MAX_NAME, used);
    let mut json = json!({ "id": id, "name": shown_name, "type": kind, "config": settings });
    let description = cut(text(&property["description"]).trim(), MAX_DESCRIPTION);
    if !description.is_empty() {
        json["description"] = json!(description);
    }
    let percent = notion_type == "number" && format == "percent";
    Field { id, kind, notion_type, notion_id, name: name.to_owned(), percent, options, json }
}

/// A field's id without URL encoding. Notion's docs allow both forms, so two places can differ.
pub fn decoded(id: &str) -> String {
    let mut out = Vec::with_capacity(id.len());
    let mut rest = id.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| byte == b'%').and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(code.unwrap_or(byte));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    String::from_utf8(out).unwrap_or_else(|_| id.to_owned())
}

/// Whether Notion could not work out a formula or rollup for the API.
fn uncomputed(value: &Value) -> bool {
    matches!(text(&value["type"]), "unsupported" | "incomplete")
}

/// The type a formula or rollup has in every row, or text when they differ.
fn computed_type(notion_type: &str, name: &str, rows: &[&Value]) -> &'static str {
    if !matches!(notion_type, "formula" | "rollup") {
        return "text";
    }
    let mut kinds: Vec<&str> = rows
        .iter()
        .map(|row| &row["properties"][name][notion_type])
        .filter(|value| !value[text(&value["type"])].is_null() && !uncomputed(value))
        .map(|value| text(&value["type"]))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    match kinds[..] {
        ["number"] => "number",
        ["boolean"] => "check",
        ["date"] => "date",
        _ => "text",
    }
}

fn value(field: &Field, property: &Value, titles: &dyn Fn(&str) -> Option<String>, lost: &mut BTreeSet<String>) -> Option<Value> {
    let mut value = &property[&field.notion_type];
    if uncomputed(value) {
        lost.insert(format!("Notion doesn't give the result of the field '{}' for every row, so some are empty", field.name));
        return None;
    }
    if matches!(field.notion_type.as_str(), "formula" | "rollup") && field.kind != "text" {
        value = &value[text(&value["type"])];
    }
    match field.kind {
        "text" => {
            if field.notion_type == "relation" {
                if flag(&property["has_more"]) {
                    lost.insert(format!("the field '{}' links to more pages than Notion lists in a row, so some are missing", field.name));
                }
                if items(value).iter().any(|page| titles(text(&page["id"])).is_none()) {
                    lost.insert(format!("the field '{}' links to pages outside the export, so those are missing", field.name));
                }
            }
            if field.notion_type == "files" && !items(value).is_empty() {
                lost.insert(format!("the files in the field '{}' stay in Notion, so only their names were kept", field.name));
            }
            Some(property_text(property, titles)).filter(|content| !content.is_empty()).map(Value::String)
        }
        "url" | "email" | "phone" => Some(value.clone()).filter(|v| !text(v).is_empty()),
        "number" => field.number(value),
        "select" | "status" => field.option(text(&value["name"])).map(|id| json!(id)),
        "multi" => {
            let mut seen = HashSet::new();
            let ids = items(value).iter().filter_map(|option| field.option(text(&option["name"])));
            let ids: Vec<&String> = ids.filter(|id| seen.insert(*id)).collect();
            (!ids.is_empty()).then(|| json!(ids))
        }
        "check" => flag(value).then(|| json!(true)),
        "date" if flag(value) => date(value, &Local).or_else(|| {
            lost.insert(format!("a date in the field '{}' could not be read, so it was left empty", field.name));
            None
        }),
        _ => None,
    }
}

const DAY: usize = 10;

/// Mnemo keeps a day, or the time a clock shows to the minute. A time without a named zone is one
/// in the reader's zone, so an instant is written as `here` shows it.
fn date(value: &Value, here: &impl TimeZone) -> Option<Value> {
    let (start, end) = (text(&value["start"]), text(&value["end"]));
    let zone = text(&value["time_zone"]);
    let timed = start.len() > DAY && (end.is_empty() || end.len() > DAY);
    let shown = |moment: &str| {
        let clock = match DateTime::parse_from_rfc3339(moment) {
            Ok(instant) if timed && zone.is_empty() => instant.with_timezone(here).naive_local().format("%Y-%m-%dT%H:%M").to_string(),
            _ => moment.get(..if timed { 16 } else { DAY })?.to_owned(),
        };
        is_moment(&clock).then_some(clock)
    };
    let start = shown(start)?;
    let mut out = json!({ "start": start });
    if let Some(end) = shown(end).filter(|end| *end >= start) {
        out["end"] = json!(end);
    }
    if timed && !zone.is_empty() {
        out["tz"] = json!(zone);
    }
    Some(out)
}

/// Whether a text is a real day or minute, written the one way Mnemo reads.
pub fn is_moment(moment: &str) -> bool {
    let day = NaiveDate::parse_from_str(moment, "%Y-%m-%d").is_ok() && moment.len() == DAY;
    let minute = NaiveDateTime::parse_from_str(moment, "%Y-%m-%dT%H:%M").is_ok() && moment.len() == 16;
    (day || minute) && moment.starts_with(|c: char| c.is_ascii_digit()) && !moment.starts_with("0000")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_days_or_times_on_this_clock() {
        let here = chrono::FixedOffset::east_opt(3600).unwrap();
        let date = |start: &str, end: Value, zone: Value| date(&json!({ "start": start, "end": end, "time_zone": zone }), &here);
        let none = Value::Null;
        assert_eq!(date("2026-01-02", none.clone(), none.clone()), Some(json!({ "start": "2026-01-02" })));
        assert_eq!(
            date("2026-01-02T09:30:00.000+02:00", json!("2026-01-02T10:00:00.000+02:00"), none.clone()),
            Some(json!({ "start": "2026-01-02T08:30", "end": "2026-01-02T09:00" }))
        );
        assert_eq!(date("2026-01-02T23:30:00Z", none.clone(), none.clone()), Some(json!({ "start": "2026-01-03T00:30" })));
        assert_eq!(
            date("2026-01-02T09:30:00.000+09:00", none.clone(), json!("Asia/Tokyo")),
            Some(json!({ "start": "2026-01-02T09:30", "tz": "Asia/Tokyo" }))
        );
        // Mnemo reads a range only when both ends have the same form and are in order.
        assert_eq!(
            date("2026-01-02", json!("2026-01-03T10:00:00Z"), none.clone()),
            Some(json!({ "start": "2026-01-02", "end": "2026-01-03" }))
        );
        assert_eq!(date("2026-01-02", json!("2026-01-01"), none.clone()), Some(json!({ "start": "2026-01-02" })));
        assert_eq!(date("2026-02-30", none.clone(), none.clone()), None);
        assert_eq!(date("soon", none.clone(), none), None);
    }
}

//! A Mnemo database's fields and cells as Notion's.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Datelike, Local, NaiveDateTime, SecondsFormat, TimeDelta, TimeZone};
use serde_json::{json, Map, Value};

use super::reverse_text::{capped, text_items};
use super::schema::is_moment;
use super::vocabulary::{currency_format, notion_type, option_color, type_label, STATUS_GROUPS};
use crate::database::{live, unique_name, MAX_NAME, TITLE};
use crate::json::{flag, items, text};

const MAX_OPTION_NAME: usize = 100;
const MAX_OPTIONS: usize = 1000;
/// Labels on one row.
const MAX_CHOSEN: usize = 100;

pub struct Column {
    pub id: String,
    /// Mnemo's type.
    pub kind: String,
    pub notion_type: &'static str,
    pub name: String,
    percent: bool,
    /// The options' names in Notion by their id, in order.
    options: Vec<(String, String)>,
    /// The same by the name in Mnemo, for a text that became an option.
    by_name: HashMap<String, String>,
    config: Value,
}

impl Column {
    pub fn option(&self, id: &str) -> Option<&str> {
        self.options.iter().find(|(other, _)| other == id).map(|(_, name)| name.as_str())
    }

    /// Notion shows 0.5 as 50% and Mnemo shows 50 as 50%.
    pub fn number(&self, value: &Value) -> Option<Value> {
        let number = value.as_f64()?;
        if !self.percent {
            return Some(value.clone());
        }
        Some(json!(format!("{:.12e}", number / 100.0).parse::<f64>().ok()?))
    }
}

pub struct Columns(pub Vec<Column>);

impl Columns {
    pub fn new(database: &Value, warnings: &mut BTreeSet<String>) -> Self {
        let mut used = HashSet::new();
        let mut columns: Vec<Column> = Vec::new();
        for property in live(&database["properties"]) {
            let kind = text(&property["type"]);
            match notion_type(kind) {
                Some(notion_type) => columns.push(column(property, kind, notion_type, &mut used, warnings)),
                None => {
                    warnings.insert(format!("the field '{}' has a type Notion doesn't have, so it was left out", text(&property["name"])));
                }
            }
        }
        if !columns.iter().any(|column| column.kind == TITLE) {
            columns.insert(0, column(&json!({ "id": TITLE }), TITLE, TITLE, &mut used, warnings));
        }
        Self(columns)
    }

    /// Notion may not take status fields from a program, and a select holds the same values.
    pub fn without_status(&mut self) -> bool {
        let mut changed = false;
        for column in self.0.iter_mut().filter(|column| column.notion_type == "status") {
            column.notion_type = "select";
            for option in column.config["options"].as_array_mut().into_iter().flatten() {
                option.as_object_mut().map(|option| option.remove("group"));
            }
            if column.config["options"].is_null() {
                column.config = json!({ "options": [] });
            }
            changed = true;
        }
        changed
    }

    pub fn to_json(&self) -> Value {
        let fields = self.0.iter().map(|column| (column.name.clone(), json!({ column.notion_type: column.config })));
        Value::Object(fields.collect())
    }

    pub fn find(&self, id: &str) -> Option<&Column> {
        self.0.iter().find(|column| column.id == id)
    }

    pub fn title(&self, title: &str) -> Value {
        let runs = if title.is_empty() { Vec::new() } else { text_items(title) };
        let name = self.0.iter().find(|column| column.kind == TITLE).map(|column| column.name.clone());
        json!({ name.unwrap_or_default(): { "title": runs } })
    }

    /// A row's fields as Notion takes them. An empty one is left out.
    pub fn properties(&self, row: &Value, note: &Value, lost: &mut BTreeSet<String>) -> Value {
        let mut out = self.title(text(&note["title"]));
        for column in &self.0 {
            let value = match column.kind.as_str() {
                // Notion would show the day of the import in fields of its own.
                "created" => instant(&[&note["createdAt"]]),
                "edited" => instant(&[&note["modifiedAt"], &row["updatedAt"]]),
                _ => value(column, &row["values"][&column.id], lost),
            };
            if let Some(value) = value {
                out[&column.name] = json!({ column.notion_type: value });
            }
        }
        out
    }
}

fn column(property: &Value, kind: &str, notion_type: &'static str, used: &mut HashSet<String>, warnings: &mut BTreeSet<String>) -> Column {
    let name = unique_name(text(&property["name"]), type_label(kind), MAX_NAME, used);
    let settings = &property["config"];
    let mut options = Vec::new();
    let mut by_name = HashMap::new();
    let mut config = json!({});
    if matches!(kind, "select" | "multi" | "status") {
        let mut used = HashSet::new();
        let list: Vec<Value> = live(&settings["options"])
            .take(MAX_OPTIONS)
            .map(|option| {
                let id = text(&option["id"]).to_owned();
                // Notion separates labels with commas, so a name can't hold one.
                let name = unique_name(&text(&option["name"]).replace(',', ";"), "Untitled", MAX_OPTION_NAME, &mut used);
                by_name.entry(text(&option["name"]).to_owned()).or_insert_with(|| id.clone());
                options.push((id, name.clone()));
                let mut out = json!({ "name": name, "color": option_color(text(&option["color"])) });
                if kind == "status" {
                    let group = STATUS_GROUPS.iter().find(|(group, _)| option["group"] == *group);
                    out["group"] = json!(group.unwrap_or(&STATUS_GROUPS[0]).1);
                }
                out
            })
            .collect();
        if live(&settings["options"]).count() > MAX_OPTIONS {
            warnings.insert(format!("the field '{name}' has more than the {MAX_OPTIONS} options Notion allows, so the last ones were left out"));
        }
        // A status without options gets Notion's own.
        if !list.is_empty() || kind != "status" {
            config = json!({ "options": list });
        }
    }
    if kind == "number" {
        let format = match text(&settings["format"]) {
            "separators" => "number_with_commas",
            "percent" => "percent",
            "currency" => currency_format(text(&settings["currency"])).unwrap_or("number"),
            _ => "number",
        };
        config = json!({ "format": format });
    }
    // A date holds the times Mnemo keeps by itself.
    let notion_type = if matches!(kind, "created" | "edited") { "date" } else { notion_type };
    let percent = config["format"] == "percent";
    Column { id: text(&property["id"]).to_owned(), kind: kind.to_owned(), notion_type, name, percent, options, by_name, config }
}

/// The latest of some moments. Mnemo counts a change to a cell as an edit of its row.
fn instant(moments: &[&Value]) -> Option<Value> {
    let moment = moments.iter().filter_map(|moment| DateTime::parse_from_rfc3339(text(moment)).ok()).max()?.to_utc();
    // Mnemo writes year 1 for a time it doesn't know.
    (moment.year() > 1).then(|| json!({ "start": moment.to_rfc3339_opts(SecondsFormat::Millis, true) }))
}

fn value(column: &Column, cell: &Value, lost: &mut BTreeSet<String>) -> Option<Value> {
    let cell = read(column, cell)?;
    let mut too_long = |limit: usize| {
        let long = text(&cell).encode_utf16().count() > limit;
        if long {
            lost.insert(format!("a value in the field '{}' is longer than Notion allows, so it was left out", column.name));
        }
        long
    };
    match column.kind.as_str() {
        "text" => {
            let mut cut = Vec::new();
            let runs = capped(text_items(text(&cell)), &mut cut, &format!("a text in the field '{}'", column.name));
            lost.extend(cut);
            Some(json!(runs))
        }
        "url" => (!too_long(2000)).then_some(cell),
        "email" | "phone" => (!too_long(200)).then_some(cell),
        "number" => column.number(&cell),
        "select" | "status" => Some(json!({ "name": column.option(text(&cell))? })),
        "multi" => {
            let chosen = items(&cell);
            if chosen.len() > MAX_CHOSEN {
                lost.insert(format!("a row has more than the {MAX_CHOSEN} options in '{}' Notion allows, so the last ones were left out", column.name));
            }
            let names = chosen.iter().take(MAX_CHOSEN).filter_map(|id| column.option(text(id)));
            Some(names.map(|name| json!({ "name": name })).collect())
        }
        "check" => Some(cell),
        "date" => date(&cell, &Local),
        _ => None,
    }
}

/// A cell read as its field's type. A change of type in Mnemo leaves the old cells as they were, and
/// this shows them the way Mnemo does.
fn read(column: &Column, cell: &Value) -> Option<Value> {
    let (tag, value) = (text(&cell["t"]), &cell["v"]);
    let shown = || -> Option<String> {
        match tag {
            "text" | "url" | "email" | "phone" => Some(text(value).to_owned()),
            "select" | "status" => column.option(text(value)).map(str::to_owned),
            _ => None,
        }
    };
    let known = |id: &str| column.option(id).map(|_| json!(id));
    let named = || column.by_name.get(text(value).trim()).filter(|_| shown().is_some()).map(|id| json!(id));
    let out = match column.kind.as_str() {
        "text" | "url" | "email" | "phone" => json!(match tag {
            "number" => value.as_f64()?.to_string(),
            "date" => text(&value["start"]).to_owned(),
            "multi" => items(value).iter().filter_map(|id| column.option(text(id))).collect::<Vec<_>>().join(", "),
            _ => shown()?,
        }),
        "number" if tag == "number" => value.clone(),
        "number" => {
            let shown = shown()?;
            let digits = shown.trim();
            let plain = digits.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c));
            json!(digits.parse::<f64>().ok().filter(|number| plain && number.is_finite())?)
        }
        "select" | "status" => match tag {
            "select" | "status" => known(text(value))?,
            "multi" => items(value).iter().find_map(|id| known(text(id)))?,
            _ => named()?,
        },
        "multi" => match tag {
            "multi" => items(value).iter().filter_map(|id| known(text(id))).collect(),
            "select" | "status" => json!([known(text(value))?]),
            _ => json!([named()?]),
        },
        "check" if tag == "check" => value.clone(),
        "date" if tag == "date" => value.clone(),
        "date" => json!({ "start": shown().map(|day| day.trim().to_owned()).filter(|day| is_moment(day))? }),
        _ => return None,
    };
    (out.is_number() || flag(&out)).then_some(out)
}

/// Mnemo's time without a zone is one on the reader's clock, so it is sent with this computer's offset.
fn date(value: &Value, here: &impl TimeZone) -> Option<Value> {
    let zone = text(&value["tz"]);
    let sent = |moment: &str| -> Option<String> {
        let Ok(clock) = NaiveDateTime::parse_from_str(moment, "%Y-%m-%dT%H:%M") else {
            return is_moment(moment).then(|| moment.to_owned());
        };
        if !zone.is_empty() {
            return Some(format!("{moment}:00"));
        }
        // A time the clock skipped in spring has no offset of its own, so it gets the one from before.
        let offset = here.offset_from_local_datetime(&clock).earliest();
        let offset = offset.unwrap_or_else(|| here.offset_from_utc_datetime(&(clock - TimeDelta::days(1))));
        Some(clock.and_local_timezone(chrono::Offset::fix(&offset)).single()?.to_rfc3339())
    };
    let mut out = Map::new();
    out.insert("start".to_owned(), json!(sent(text(&value["start"]))?));
    if let Some(end) = sent(text(&value["end"])) {
        out.insert("end".to_owned(), json!(end));
    }
    if !zone.is_empty() {
        out.insert("time_zone".to_owned(), json!(zone));
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_sent_with_the_offset_of_this_clock_unless_it_names_a_zone() {
        let here = chrono::FixedOffset::east_opt(3600).unwrap();
        let date = |value: Value| date(&value, &here);
        assert_eq!(date(json!({ "start": "2026-01-02" })), Some(json!({ "start": "2026-01-02" })));
        assert_eq!(
            date(json!({ "start": "2026-01-02T09:30", "end": "2026-01-02T10:00" })),
            Some(json!({ "start": "2026-01-02T09:30:00+01:00", "end": "2026-01-02T10:00:00+01:00" }))
        );
        assert_eq!(
            date(json!({ "start": "2026-01-02T09:30", "tz": "Asia/Tokyo" })),
            Some(json!({ "start": "2026-01-02T09:30:00", "time_zone": "Asia/Tokyo" }))
        );
        assert_eq!(date(json!({ "start": "soon" })), None);
    }

    #[test]
    fn a_time_the_clock_skipped_gets_the_offset_from_before() {
        #[derive(Clone)]
        struct Spring;
        impl TimeZone for Spring {
            type Offset = chrono::FixedOffset;
            fn from_offset(_: &Self::Offset) -> Self {
                Self
            }
            fn offset_from_local_date(&self, _: &chrono::NaiveDate) -> chrono::LocalResult<Self::Offset> {
                chrono::LocalResult::None
            }
            fn offset_from_local_datetime(&self, _: &NaiveDateTime) -> chrono::LocalResult<Self::Offset> {
                chrono::LocalResult::None
            }
            fn offset_from_utc_date(&self, day: &chrono::NaiveDate) -> Self::Offset {
                self.offset_from_utc_datetime(&day.and_hms_opt(0, 0, 0).unwrap())
            }
            fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
                let summer = utc.to_string() .as_str() >= "2026-03-29 01:00:00";
                chrono::FixedOffset::east_opt(if summer { 7200 } else { 3600 }).unwrap()
            }
        }
        let sent = date(&json!({ "start": "2026-03-29T02:30" }), &Spring);
        assert_eq!(sent, Some(json!({ "start": "2026-03-29T02:30:00+01:00" })));
    }

    #[test]
    fn cells_of_an_earlier_type_read_as_the_current_one() {
        let read = |kind: &str, cell: Value| {
            let options = json!([{ "id": "a", "name": "12" }, { "id": "b", "name": "2026-01-02" }]);
            let property = json!({ "id": "f", "name": "F", "type": kind, "config": { "options": options } });
            let mut column = column(&property, kind, "rich_text", &mut HashSet::new(), &mut BTreeSet::new());
            column.options = vec![("a".into(), "12".into()), ("b".into(), "2026-01-02".into())];
            super::read(&column, &cell)
        };
        let cell = |tag: &str, value: Value| json!({ "t": tag, "v": value });
        assert_eq!(read("text", cell("number", json!(3.0))), Some(json!("3")));
        assert_eq!(read("text", cell("multi", json!(["b", "a"]))), Some(json!("2026-01-02, 12")));
        assert_eq!(read("number", cell("text", json!(" 1.5 "))), Some(json!(1.5)));
        assert_eq!(read("number", cell("text", json!("inf"))), None);
        assert_eq!(read("number", cell("number", json!(0))), Some(json!(0)));
        assert_eq!(read("number", cell("select", json!("a"))), Some(json!(12.0)));
        assert_eq!(read("number", cell("text", json!("0"))), Some(json!(0.0)));
        assert_eq!(read("date", cell("select", json!("b"))), Some(json!({ "start": "2026-01-02" })));
        assert_eq!(read("select", cell("multi", json!(["gone", "b"]))), Some(json!("b")));
        assert_eq!(read("multi", cell("text", json!("12"))), Some(json!(["a"])));
        assert_eq!(read("check", cell("text", json!("true"))), None);
        assert_eq!(read("text", Value::Null), None);
    }
}

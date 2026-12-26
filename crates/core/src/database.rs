//! Mnemo's databases, written to match `DatabasesMnemoPayloadHandler` in Mnemo.Infrastructure.
//! A database sits in a host note and each row is a note of its own. Fields, views and cells stay
//! JSON, because Mnemo keeps any it can't read as opaque data.

use std::collections::HashSet;

use serde_json::{json, Map, Value};
use time::OffsetDateTime;

use crate::json::{first, items, text};
use crate::mnemo::{iso, stable_id};

/// The id of the field that holds the row's title. Mnemo expects exactly this one.
pub const TITLE: &str = "title";

/// The longest name of a database, field, option or view.
pub const MAX_NAME: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Among other blocks in its host note.
    Inline,
    /// The host note is the database and gives it its title.
    Page,
}

#[derive(Clone, Debug)]
pub struct Database {
    pub id: String,
    pub host_note_id: String,
    pub placement: Placement,
    pub title: String,
    pub properties: Vec<Value>,
    pub views: Vec<Value>,
    /// In order.
    pub rows: Vec<Row>,
    pub created_at: OffsetDateTime,
    pub modified_at: OffsetDateTime,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub note_id: String,
    /// Cells by field id. An empty value has no cell.
    pub values: Map<String, Value>,
    pub modified_at: OffsetDateTime,
}

pub fn payload(databases: &[Database]) -> Value {
    let rows = databases.iter().flat_map(|database| {
        let keys = sort_keys(database.rows.len());
        database.rows.iter().zip(keys).map(|(row, key)| {
            json!({
                "noteId": row.note_id,
                "databaseId": database.id,
                "sortKey": key,
                "values": row.values,
                "updatedAt": iso(row.modified_at),
            })
        })
    });
    let list = databases.iter().map(|database| {
        json!({
            "id": database.id,
            "hostNoteId": database.host_note_id,
            "placement": match database.placement {
                Placement::Inline => "inline",
                Placement::Page => "page",
            },
            "title": if database.placement == Placement::Page { "" } else { &database.title },
            "properties": database.properties,
            "views": database.views,
            "createdAt": iso(database.created_at),
            "updatedAt": iso(database.modified_at),
        })
    });
    json!({ "databases": list.collect::<Vec<_>>(), "rows": rows.collect::<Vec<_>>() })
}

pub fn cell(tag: &str, value: impl Into<Value>) -> Value {
    json!({ "t": tag, "v": value.into() })
}

/// Evenly spread keys that sort in order. Mnemo compares them as text and wants no trailing zero.
pub fn sort_keys(count: usize) -> Vec<String> {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut width = 3;
    while 36usize.pow(width) <= count {
        width += 1;
    }
    let step = 36usize.pow(width) / (count + 1);
    (1..=count)
        .map(|index| {
            let mut left = index * step;
            let mut key = vec![b'i'; width as usize + 1];
            for digit in key[..width as usize].iter_mut().rev() {
                *digit = DIGITS[left % 36];
                left /= 36;
            }
            key.into_iter().map(char::from).collect()
        })
        .collect()
}

/// Ids for the fields, options and views of one database. The same parts give the same id on each
/// export, so importing again updates the database.
pub struct ItemIds {
    database: String,
    taken: HashSet<String>,
}

impl ItemIds {
    const ALPHABET: &'static [u8; 30] = b"23456789abcdefghjkmnpqrstvwxyz";
    const LENGTH: usize = 8;

    pub fn new(database: &str) -> Self {
        Self { database: database.to_owned(), taken: HashSet::from([TITLE.to_owned()]) }
    }

    pub fn id(&mut self, parts: &[&str]) -> String {
        for attempt in 0u32.. {
            let salt = attempt.to_string();
            let parts: Vec<&str> = ["item", &self.database, &salt].into_iter().chain(parts.iter().copied()).collect();
            let hash = stable_id(&parts);
            let hex = hash.bytes().filter(|byte| *byte != b'-');
            let mut number = hex.fold(0u128, |sum, digit| (sum << 4) | u128::from((digit as char).to_digit(16).unwrap_or(0)));
            let id: String = (0..Self::LENGTH)
                .map(|_| {
                    let digit = Self::ALPHABET[(number % 30) as usize];
                    number /= 30;
                    char::from(digit)
                })
                .collect();
            if self.taken.insert(id.clone()) {
                return id;
            }
        }
        unreachable!("an id is free long before the counter ends")
    }
}

/// The elements of a stored list that aren't deleted.
pub fn live(list: &Value) -> impl Iterator<Item = &Value> {
    items(list).iter().filter(|item| item["deleted"] != true && !text(&item["id"]).is_empty())
}

/// Makes a name differ from the ones used, ignoring case, by numbering it.
pub fn unique_name(name: &str, fallback: &str, limit: usize, used: &mut HashSet<String>) -> String {
    let base = cut(first(&[name.trim(), fallback]), limit);
    let mut name = base.to_owned();
    for number in 2.. {
        if used.insert(name.to_lowercase()) {
            break;
        }
        let suffix = format!(" {number}");
        name = format!("{}{suffix}", cut(base, limit - suffix.len()));
    }
    name
}

/// The start of a text, at most `limit` UTF-16 units long, which is what Mnemo and Notion count.
pub fn cut(content: &str, limit: usize) -> &str {
    let mut units = 0;
    for (at, c) in content.char_indices() {
        units += c.len_utf16();
        if units > limit {
            return &content[..at];
        }
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_keys_are_ordered_and_valid() {
        for count in [0, 1, 2, 35, 36, 1000, 50_000] {
            let keys = sort_keys(count);
            assert_eq!(keys.len(), count);
            assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{count}");
            assert!(keys.iter().all(|key| !key.ends_with('0')), "{count}");
        }
    }

    #[test]
    fn item_ids_repeat_between_runs_and_not_within_one() {
        let (mut one, mut two) = (ItemIds::new("db"), ItemIds::new("db"));
        let first = one.id(&["field", "a"]);
        assert_eq!(first, two.id(&["field", "a"]));
        assert_ne!(first, one.id(&["field", "a"]));
        assert_eq!(first.len(), 8);
    }

    #[test]
    fn names_are_numbered_and_cut() {
        let mut used = HashSet::new();
        assert_eq!(unique_name("Tag", "Text", 5, &mut used), "Tag");
        assert_eq!(unique_name("tag", "Text", 5, &mut used), "tag 2");
        assert_eq!(unique_name(" ", "Text", 5, &mut used), "Text");
        assert_eq!(unique_name("Textual", "Text", 5, &mut used), "Textu");
        assert_eq!(unique_name("Textual", "Text", 5, &mut used), "Tex 2");
        assert_eq!(cut("a😀b", 2), "a");
    }
}

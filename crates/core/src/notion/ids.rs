use serde_json::Value;

use super::rich_text::plain_text;

pub const UNTITLED: &str = "Untitled";

/// A database row keeps its title in whichever property has type `title`, under a name the user chose.
pub fn page_title(page: &Value) -> String {
    let properties = page["properties"].as_object();
    let typed = properties.into_iter().flat_map(|p| p.values()).filter(|p| p["type"] == "title");
    let named = std::iter::once(&page["properties"]["title"]);
    typed.chain(named).map(|p| title(&p["title"])).find(|t| !t.is_empty()).unwrap_or_else(|| UNTITLED.to_owned())
}

pub fn database_title(database: &Value) -> String {
    Some(title(&database["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| UNTITLED.to_owned())
}

/// Whether a page or database has no title of its own.
pub fn is_untitled(node: &Value) -> bool {
    page_title(node) == UNTITLED && database_title(node) == UNTITLED
}

fn title(rich_text: &Value) -> String {
    plain_text(rich_text).trim().to_owned()
}

/// Turns a bare id, a dashed id or a Notion URL into the dashed id. Anything else is returned as it was.
pub fn normalize_id(value: &str) -> String {
    let original = value.trim();
    let path = original.split(['#', '?']).next().unwrap_or_default().trim_end_matches('/');
    let segment = path.rsplit('/').next().unwrap_or_default();
    // A slug ends in the id: "My-Page-<32 hex>".
    let slug_tail = segment.rsplit('-').next().unwrap_or_default().to_owned();
    [segment.replace('-', ""), slug_tail]
        .into_iter()
        .find(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|id| id.to_ascii_lowercase())
        .map(|id| format!("{}-{}-{}-{}-{}", &id[..8], &id[8..12], &id[12..16], &id[16..20], &id[20..]))
        .unwrap_or_else(|| original.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DASHED: &str = "1234abcd-1234-abcd-1234-abcd1234abcd";

    #[test]
    fn every_form_of_an_id_normalises() {
        for form in [
            "https://www.notion.so/My-Page-1234abcd1234abcd1234abcd1234abcd?pvs=4",
            "https://www.notion.so/My-Page-1234abcd1234abcd1234abcd1234abcd#5678",
            "https://www.notion.so/team/My-Page-1234abcd1234abcd1234abcd1234abcd/",
            "My-Page-1234abcd1234abcd1234abcd1234abcd",
            "1234abcd1234abcd1234abcd1234abcd",
            DASHED,
        ] {
            assert_eq!(normalize_id(form), DASHED, "{form}");
        }
        assert_eq!(normalize_id(" not an id "), "not an id");
    }

    #[test]
    fn a_row_title_is_found_by_type() {
        let row = json!({ "properties": { "Task": { "type": "title", "title": [{ "plain_text": "Ship it" }] } } });
        assert_eq!(page_title(&row), "Ship it");
        assert_eq!(page_title(&json!({ "properties": {} })), UNTITLED);
    }
}

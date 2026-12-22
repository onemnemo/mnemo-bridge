use std::time::Duration;

use bridge_core::notion::{database_title, page_title};
use serde::Serialize;
use serde_json::Value;

use crate::problem::Problem;
use crate::runs::notion_client;

#[derive(Serialize)]
pub struct Item {
    id: String,
    title: String,
    emoji: String,
    database: bool,
    /// Sits inside another page or database, so it comes along with that one.
    nested: bool,
}

impl Item {
    fn new(node: &Value, database: bool) -> Option<Self> {
        let gone = |key: &str| node[key].as_bool().unwrap_or(false);
        if gone("in_trash") || gone("archived") {
            return None;
        }
        let emoji = node["icon"]["emoji"].as_str().filter(|_| node["icon"]["type"] == "emoji");
        Some(Self {
            id: node["id"].as_str()?.to_owned(),
            title: if database { database_title(node) } else { page_title(node) },
            emoji: emoji.unwrap_or_default().to_owned(),
            database,
            nested: matches!(
                node["parent"]["type"].as_str(),
                Some("page_id" | "database_id" | "data_source_id" | "block_id")
            ),
        })
    }
}

/// Everything the integration can see.
#[tauri::command(async)]
pub fn list_content(token: String) -> Result<Vec<Item>, Problem> {
    // Few attempts and a short wait, so being offline shows within seconds.
    let client = notion_client(&token, Duration::from_secs(20), 2, None);
    let (pages, databases) = (client.search_pages()?, client.search_databases()?);
    let items: Vec<Item> = pages
        .iter()
        .filter_map(|page| Item::new(page, false))
        .chain(databases.iter().filter_map(|database| Item::new(database, true)))
        .collect();
    if items.is_empty() {
        return Err(Problem::new(
            "The secret works, but no pages are connected to it yet",
            &["In Notion, open a page you want to move and add your integration under **⋯ > Connections**. Sub-pages are included."],
        ));
    }
    Ok(items)
}

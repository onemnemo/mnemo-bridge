//! The API's database calls. From version 2025-09-03 a database holds data sources, and those have
//! the fields and the rows. Before that the database had them itself.

use serde_json::{json, Value};

use super::client::Client;
use super::ids::normalize_id;
use crate::json::{items, text};
use crate::Result;

const DATA_SOURCE_VERSION: &str = "2025-09-03";

/// Notion ends a listing of rows here.
pub const MAX_ROWS: usize = 10_000;

impl Client {
    fn has_data_sources(&self) -> bool {
        self.version() >= DATA_SOURCE_VERSION
    }

    /// One entry per database. Newer versions find data sources instead, which name their database
    /// and say where it sits.
    pub fn search_databases(&self) -> Result<Vec<Value>> {
        if !self.has_data_sources() {
            return self.search("database");
        }
        let mut databases: Vec<Value> = Vec::new();
        for mut source in self.search("data_source")? {
            let id = source["parent"]["database_id"].take();
            if text(&id).is_empty() || databases.iter().any(|database| database["id"] == id) {
                continue;
            }
            source["id"] = id;
            source["object"] = json!("database");
            source["parent"] = source["database_parent"].take();
            databases.push(source);
        }
        Ok(databases)
    }

    pub fn get_database(&self, id: &str) -> Result<Value> {
        self.read("GET", &format!("/databases/{id}"), None)
    }

    /// What holds the database's fields and rows. A linked database has nothing of its own, so it
    /// gives an empty list.
    pub fn data_sources(&self, database: &Value) -> Result<Vec<Value>> {
        if !self.has_data_sources() {
            return Ok(vec![database.clone()]);
        }
        let mut sources = Vec::new();
        for id in items(&database["data_sources"]).iter().map(|source| text(&source["id"])).filter(|id| !id.is_empty()) {
            let source = self.read("GET", &format!("/data_sources/{id}"), None)?;
            let owner = text(&source["parent"]["database_id"]);
            if owner.is_empty() || normalize_id(owner) == normalize_id(text(&database["id"])) {
                sources.push(source);
            }
        }
        Ok(sources)
    }

    /// The rows, oldest first. Notion gives times to the minute, so only it can order rows made together.
    pub fn query_rows(&self, source: &Value) -> Result<Vec<Value>> {
        let kind = if self.has_data_sources() { "data_sources" } else { "databases" };
        let oldest_first = json!({ "sorts": [{ "timestamp": "created_time", "direction": "ascending" }] });
        self.query(&format!("/{kind}/{}/query", text(&source["id"])), oldest_first)
    }

    /// The database's saved views in order. Older versions have no way to read them.
    pub fn views(&self, database_id: &str) -> Result<Vec<Value>> {
        if !self.has_data_sources() {
            return Ok(Vec::new());
        }
        let listed = self.list("/views", &format!("&database_id={database_id}"))?;
        listed.iter().map(|view| self.read("GET", &format!("/views/{}", text(&view["id"])), None)).collect()
    }
}

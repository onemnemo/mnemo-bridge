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

/// A database as created, and where its rows go.
pub struct NewDatabase {
    pub id: String,
    /// The parent of a row, as Notion wants it.
    pub parent: Value,
    /// The fields as Notion made them, by name.
    pub fields: Value,
}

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

    /// Creates a database under a page. `body` holds everything but the fields.
    pub fn create_database(&self, mut body: Value, fields: Value) -> Result<NewDatabase> {
        if !self.has_data_sources() {
            body["properties"] = fields;
            let mut created = self.call("POST", "/databases", Some(&body), false)?;
            let id = text(&created["id"]).to_owned();
            let parent = json!({ "type": "database_id", "database_id": id });
            return Ok(NewDatabase { id, parent, fields: created["properties"].take() });
        }
        body["initial_data_source"] = json!({ "properties": fields });
        let created = self.call("POST", "/databases", Some(&body), false)?;
        let source = text(&created["data_sources"][0]["id"]);
        let parent = json!({ "type": "data_source_id", "data_source_id": source });
        // The rows only need the names. Without the ids there are just no views.
        let fields = match self.call("GET", &format!("/data_sources/{source}"), None, true) {
            Ok(mut source) => source["properties"].take(),
            Err(error) => {
                error.absorb()?;
                Value::Null
            }
        };
        Ok(NewDatabase { id: text(&created["id"]).to_owned(), parent, fields })
    }

    /// The ids of the views a new database starts with.
    pub fn starting_views(&self, database_id: &str) -> Result<Vec<String>> {
        let mut answer = self.call("GET", &format!("/views?database_id={database_id}"), None, true)?;
        Ok(items(&answer["results"].take()).iter().map(|view| text(&view["id"]).to_owned()).collect())
    }

    pub fn create_view(&self, database: &NewDatabase, mut body: Value) -> Result<()> {
        body["database_id"] = json!(database.id);
        body["data_source_id"] = database.parent["data_source_id"].clone();
        self.call("POST", "/views", Some(&body), false).map(drop)
    }

    pub fn delete_view(&self, id: &str) -> Result<()> {
        self.call("DELETE", &format!("/views/{id}"), None, true).map(drop)
    }

    pub fn can_save_views(&self) -> bool {
        self.has_data_sources()
    }
}

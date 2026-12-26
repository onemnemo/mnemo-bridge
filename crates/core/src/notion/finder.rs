//! Finds the pages and databases to export, and reads what is below them.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{Map, Value};

use super::client::Client;
use super::client_databases::MAX_ROWS;
use super::ids::{database_title, normalize_id, page_title};
use super::walker::{Databases, WalkOptions};
use crate::json::{flag, text};
use crate::{Listener, Progress, Result};

/// Pages can link in circles through databases, and nobody nests this deep on purpose.
pub const MAX_DEPTH: usize = 32;

/// The converter stops before this, so nothing deeper can reference a page.
const MAX_LEVEL: usize = 32;

/// One data source of a database with everything it holds. Most databases have one.
pub struct Source {
    pub node: Value,
    pub views: Vec<Value>,
    /// Page ids, oldest first. Notion documents no way to read an order made by hand.
    pub rows: Vec<String>,
}

pub struct Finder<'a, 'l> {
    pub client: &'a Client,
    pub options: &'a WalkOptions,
    pub listener: &'a mut Listener<'l>,
    /// Which of the chosen pages and databases is being read, and how many there are.
    pub position: (usize, usize),
    pub pages: IndexMap<String, Value>,
    pub databases: IndexMap<String, Value>,
    /// Children read while looking for sub-pages, so converting doesn't fetch them again.
    pub read: HashMap<String, Vec<Value>>,
    pub sources: HashMap<String, Vec<Source>>,
    pub warnings: Vec<String>,
    /// Pages and databases that could not be read, or whose sub-pages could not all be found.
    pub gaps: HashSet<String>,
}

impl Finder<'_, '_> {
    fn keeps_databases(&self) -> bool {
        self.options.databases == Databases::Keep
    }

    pub fn search(&mut self) -> Result<()> {
        let mut pages = self.client.search_pages()?;
        let mut databases =
            if self.options.databases == Databases::Skip { Vec::new() } else { self.client.search_databases()? };
        for (nodes, title) in [(&mut pages, page_title as fn(&Value) -> String), (&mut databases, database_title)] {
            // Note ids come from Notion ids, so two items without one would overwrite each other.
            nodes.retain(|node| {
                let known = !text(&node["id"]).is_empty();
                if !known {
                    self.warnings.push(format!("'{}' came without an id and was skipped", title(node)));
                }
                known
            });
        }
        let keyed = |nodes: Vec<Value>| nodes.into_iter().map(|node| (text(&node["id"]).to_owned(), node)).collect();
        self.pages = keyed(pages);
        if !self.keeps_databases() {
            self.databases = keyed(databases);
            return Ok(());
        }
        // A search finds neither the fields and views nor, for certain, every row.
        self.position = (0, databases.len());
        for database in databases {
            self.position.0 += 1;
            self.database(text(&database["id"]), 0)?;
        }
        Ok(())
    }

    fn report(&mut self, title: &str) -> Result<()> {
        let (index, total) = self.position;
        (self.listener)(Progress::Reading { index, total, title })
    }

    /// Turns a failed read into a warning.
    fn attempt<T>(&mut self, what: &str, id: &str, read: Result<T>) -> Result<Option<T>> {
        match read {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                self.warnings.push(format!("could not read {what} {id}: {}", error.absorb()?));
                Ok(None)
            }
        }
    }

    pub fn page(&mut self, id: &str, depth: usize) -> Result<()> {
        if self.pages.contains_key(id) {
            return Ok(());
        }
        let Some(page) = self.attempt("page", id, self.client.get_page(id))? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
        self.found_page(id, page, depth)
    }

    fn found_page(&mut self, id: &str, page: Value, depth: usize) -> Result<()> {
        if self.pages.contains_key(id) {
            return Ok(());
        }
        if depth > MAX_DEPTH {
            self.warnings.push(format!("pages nested more than {MAX_DEPTH} deep were not included (at {id})"));
            self.gaps.insert(id.to_owned());
            return Ok(());
        }
        self.report(&page_title(&page))?;
        self.pages.insert(id.to_owned(), page);
        self.below(id, id, depth, 0)
    }

    /// Looks for pages and databases among a block's descendants. `level` counts blocks within `page_id`.
    fn below(&mut self, page_id: &str, block_id: &str, depth: usize, level: usize) -> Result<()> {
        if level > MAX_LEVEL {
            self.warnings.push(format!("blocks nested more than {MAX_LEVEL} deep were not searched for sub-pages (at {block_id})"));
            self.gaps.insert(page_id.to_owned());
            return Ok(());
        }
        let read = self.client.block_children(block_id);
        let Some(children) = self.attempt("the contents of", block_id, read)? else {
            self.gaps.insert(page_id.to_owned());
            return Ok(());
        };
        for child in &children {
            let id = text(&child["id"]);
            match text(&child["type"]) {
                "child_page" => {
                    self.page(id, depth + 1)?;
                    continue;
                }
                "child_database" if self.options.databases != Databases::Skip => self.database(id, depth + 1)?,
                _ => {}
            }
            if flag(&child["has_children"]) {
                self.below(page_id, id, depth, level + 1)?;
            }
        }
        self.read.insert(block_id.to_owned(), children);
        Ok(())
    }

    pub fn database(&mut self, id: &str, depth: usize) -> Result<()> {
        if self.databases.contains_key(id) {
            return Ok(());
        }
        let Some(database) = self.attempt("database", id, self.client.get_database(id))? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
        self.report(&database_title(&database))?;
        self.databases.insert(id.to_owned(), database.clone());
        self.contents(id, &database, depth)
    }

    /// Reads a database's rows, and in `Keep` mode what is needed to rebuild it.
    fn contents(&mut self, id: &str, database: &Value, depth: usize) -> Result<()> {
        let read = self.client.data_sources(database);
        let Some(sources) = self.attempt("the fields of database", id, read)? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
        if sources.is_empty() {
            self.warnings.push(format!("'{}' shows a database from another place, so only its title was kept", database_title(database)));
        }
        let mut views = Vec::new();
        if self.keeps_databases() && !sources.is_empty() {
            let read = self.client.views(id);
            // Without them the database gets one plain table.
            views = self.attempt("the views of database", id, read)?.unwrap_or_default();
        }
        let mut found = Vec::new();
        for (index, node) in sources.into_iter().enumerate() {
            let read = self.client.query_rows(&node);
            let rows = self.attempt("the rows of database", id, read)?.unwrap_or_else(|| {
                self.gaps.insert(id.to_owned());
                Vec::new()
            });
            if rows.len() >= MAX_ROWS {
                self.warnings.push(format!(
                    "'{}' has {MAX_ROWS} rows or more, and Notion lists no more than that, so some may be missing",
                    database_title(database)
                ));
                self.gaps.insert(id.to_owned());
            }
            let mut ids = Vec::new();
            for row in rows {
                let row_id = text(&row["id"]).to_owned();
                if row["object"] == "data_source" {
                    // A wiki lists the databases in it among its pages.
                    let inner = normalize_id(text(&row["parent"]["database_id"]));
                    if !inner.is_empty() {
                        self.database(&inner, depth + 1)?;
                    }
                } else if !row_id.is_empty() {
                    ids.push(row_id.clone());
                    // Newer versions of the API list rows with only their title.
                    let count = |node: &Value| node["properties"].as_object().map_or(0, Map::len);
                    if count(&row) > 1 || count(&row) == count(&node) {
                        self.found_page(&row_id, row, depth + 1)?;
                    } else {
                        self.page(&row_id, depth + 1)?;
                    }
                }
            }
            // A dashboard has no source, so it goes with the first and is reported once.
            let source_id = text(&node["id"]).to_owned();
            let own = |view: &Value| view["data_source_id"] == *source_id || (index == 0 && view["data_source_id"].is_null());
            let views = views.iter().filter(|view| own(view)).cloned().collect();
            found.push(Source { node, views, rows: ids });
        }
        self.sources.insert(id.to_owned(), found);
        Ok(())
    }
}

//! Finds the pages to export and turns each into a note. A sub-page becomes a sub-note and a
//! database becomes a folder of notes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::Value;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use super::assets::{file_url, AssetStore};
use super::client::{has_expired_files, Client};
use super::colors::ColorMap;
use super::convert::{Converter, Pages, Stats};
use super::ids::{database_title, normalize_id, page_title};
use super::properties::{property_table, tags};
use crate::json::{first, flag, text};
use crate::mnemo::{stable_id, Block, BlockType, Folder, Note};
use crate::{Listener, Progress, Result};

/// Pages can link in circles through databases, and nobody nests this deep on purpose.
const MAX_DEPTH: usize = 32;

/// The converter stops before this, so nothing deeper can reference a page.
const MAX_LEVEL: usize = 32;

pub struct WalkOptions {
    /// Empty puts the notes at the top level.
    pub root_folder: String,
    pub property_table: bool,
    pub databases: bool,
    pub covers: bool,
    pub limit: Option<usize>,
}

impl Default for WalkOptions {
    fn default() -> Self {
        Self { root_folder: "Notion".to_owned(), property_table: true, databases: true, covers: false, limit: None }
    }
}

#[derive(Default)]
pub struct WalkResult {
    pub notes: Vec<Note>,
    pub folders: Vec<Folder>,
    pub warnings: Vec<String>,
    pub stats: Stats,
    pub skipped: usize,
}

/// Exports the given pages and databases with everything below them, or the whole workspace when
/// both lists are empty.
pub fn walk(
    client: &Client,
    colors: &ColorMap,
    assets: &mut AssetStore,
    options: &WalkOptions,
    page_ids: &[String],
    database_ids: &[String],
    listener: &mut Listener,
) -> Result<WalkResult> {
    let total = page_ids.len() + database_ids.len();
    let mut finder = Finder {
        client,
        options,
        listener,
        position: (0, total),
        pages: IndexMap::new(),
        databases: IndexMap::new(),
        read: HashMap::new(),
        warnings: Vec::new(),
        gaps: HashSet::new(),
    };
    if page_ids.is_empty() && database_ids.is_empty() {
        (finder.listener)(Progress::Message("Searching the workspace"))?;
        finder.search()?;
    } else {
        for id in page_ids {
            finder.position.0 += 1;
            finder.page(&normalize_id(id), 0)?;
        }
        for id in database_ids {
            finder.position.0 += 1;
            finder.database(&normalize_id(id), 0)?;
        }
    }
    let Finder { mut pages, mut databases, read, warnings, gaps, .. } = finder;
    let kept = |_: &String, node: &mut Value| !flag(&node["in_trash"]) && !flag(&node["archived"]);
    pages.retain(kept);
    databases.retain(kept);
    listener(Progress::Message(&format!("Found {} page(s) and {} database(s)", pages.len(), databases.len())))?;

    let included = pages.keys().take(options.limit.unwrap_or(usize::MAX)).cloned().collect();
    let mut builder = Builder {
        workspace: Workspace { client, pages, included, read: RefCell::new(read) },
        colors,
        assets,
        options,
        folders: Folders::default(),
        result: WalkResult { warnings, ..WalkResult::default() },
        gaps,
    };
    builder.add_folders(&databases);
    builder.add_notes(listener)?;
    builder.result.skipped = builder.gaps.len();
    Ok(builder.result)
}

struct Finder<'a, 'l> {
    client: &'a Client,
    options: &'a WalkOptions,
    listener: &'a mut Listener<'l>,
    /// Which of the chosen pages and databases is being read, and how many there are.
    position: (usize, usize),
    pages: IndexMap<String, Value>,
    databases: IndexMap<String, Value>,
    /// Children read while looking for sub-pages, so converting doesn't fetch them again.
    read: HashMap<String, Vec<Value>>,
    warnings: Vec<String>,
    /// Pages and databases that could not be read, or whose sub-pages could not all be found.
    gaps: HashSet<String>,
}

impl Finder<'_, '_> {
    fn search(&mut self) -> Result<()> {
        let mut pages = self.client.search_pages()?;
        let mut databases = if self.options.databases { self.client.search_databases()? } else { Vec::new() };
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
        self.databases = keyed(databases);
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

    fn page(&mut self, id: &str, depth: usize) -> Result<()> {
        if self.pages.contains_key(id) {
            return Ok(());
        }
        if depth > MAX_DEPTH {
            self.warnings.push(format!("pages nested more than {MAX_DEPTH} deep were not included (at {id})"));
            self.gaps.insert(id.to_owned());
            return Ok(());
        }
        let Some(page) = self.attempt("page", id, self.client.get_page(id))? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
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
                "child_database" if self.options.databases => self.database(id, depth + 1)?,
                _ => {}
            }
            if flag(&child["has_children"]) {
                self.below(page_id, id, depth, level + 1)?;
            }
        }
        self.read.insert(block_id.to_owned(), children);
        Ok(())
    }

    fn database(&mut self, id: &str, depth: usize) -> Result<()> {
        if self.databases.contains_key(id) {
            return Ok(());
        }
        let Some(database) = self.attempt("database", id, self.client.get_database(id))? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
        self.report(&database_title(&database))?;
        self.databases.insert(id.to_owned(), database);
        let Some(rows) = self.attempt("the rows of database", id, self.client.query_database(id))? else {
            self.gaps.insert(id.to_owned());
            return Ok(());
        };
        for row in &rows {
            let row_id = text(&row["id"]);
            if !row_id.is_empty() {
                self.page(row_id, depth + 1)?;
            }
        }
        Ok(())
    }
}

struct Workspace<'a> {
    client: &'a Client,
    pages: IndexMap<String, Value>,
    included: HashSet<String>,
    read: RefCell<HashMap<String, Vec<Value>>>,
}

impl Pages for Workspace<'_> {
    fn children(&self, block_id: &str) -> Result<Vec<Value>> {
        if let Some(children) = self.read.borrow_mut().remove(block_id) {
            let now = OffsetDateTime::now_utc();
            if !children.iter().any(|child| has_expired_files(child, now)) {
                return Ok(children);
            }
        }
        self.client.block_children(block_id)
    }

    fn note_id(&self, page_id: &str) -> Option<String> {
        [page_id.to_owned(), normalize_id(page_id)]
            .into_iter()
            .find(|id| self.included.contains(id))
            .map(|id| stable_id(&["note", &id]))
    }
}

#[derive(Default)]
struct Folders {
    root: Option<String>,
    by_database: HashMap<String, String>,
    paths: HashMap<String, String>,
}

struct Builder<'a, 'c> {
    workspace: Workspace<'a>,
    colors: &'a ColorMap,
    assets: &'a mut AssetStore<'c>,
    options: &'a WalkOptions,
    folders: Folders,
    result: WalkResult,
    gaps: HashSet<String>,
}

/// The database a row belongs to, or `None` for any other page.
fn parent_database(page: &Value) -> Option<&str> {
    let parent = &page["parent"];
    matches!(text(&parent["type"]), "database_id" | "data_source_id")
        .then(|| first(&[text(&parent["database_id"]), text(&parent["data_source_id"])]))
}

impl Builder<'_, '_> {
    /// Folders hold notes, so a database inside a page gets a folder beside it.
    fn add_folders(&mut self, databases: &IndexMap<String, Value>) {
        let root = self.options.root_folder.as_str();
        if !root.is_empty() {
            let id = stable_id(&["folder", "root", root]);
            self.folders.paths.insert(id.clone(), root.to_owned());
            self.folders.root = Some(id.clone());
            self.result.folders.push(Folder { id, name: root.to_owned(), parent_id: None, order: 0 });
        }
        let mut sorted: Vec<_> = databases.iter().collect();
        sorted.sort_unstable_by_key(|(id, _)| *id);
        for (index, (database_id, database)) in sorted.into_iter().enumerate() {
            let id = stable_id(&["folder", database_id]);
            let name = database_title(database);
            let path = if root.is_empty() { name.clone() } else { format!("{root} / {name}") };
            self.folders.paths.insert(id.clone(), path);
            self.folders.by_database.insert(database_id.clone(), id.clone());
            self.result.folders.push(Folder { id, name, parent_id: self.folders.root.clone(), order: index + 1 });
        }
    }

    fn add_notes(&mut self, listener: &mut Listener) -> Result<()> {
        let total = self.workspace.included.len();
        for order in 0..total {
            let page = self.workspace.pages[order].clone();
            let title = page_title(&page);
            listener(Progress::Item { index: order + 1, total, title: &title })?;
            match self.note(&page, title.clone(), order) {
                Ok(note) => self.result.notes.push(note),
                Err(error) => {
                    self.result.warnings.push(format!("could not convert page '{title}': {}", error.absorb()?));
                    self.gaps.insert(text(&page["id"]).to_owned());
                }
            }
        }
        self.result.warnings.append(&mut self.assets.warnings);
        Ok(())
    }

    fn note(&mut self, page: &Value, title: String, order: usize) -> Result<Note> {
        let page_id = text(&page["id"]);
        let parent = self.parent_page(page, &title)?;
        let folder_id = self.folder_for(match &parent {
            Some(id) => self.workspace.pages.get(id).unwrap_or(&Value::Null),
            None => page,
        });

        let mut blocks = Vec::new();
        if self.options.property_table && parent_database(page).is_some() {
            blocks.extend(property_table(page, self.colors));
        }
        let children = self.workspace.children(page_id)?;
        let mut warnings = Vec::new();
        let mut converter = Converter {
            colors: self.colors,
            assets: self.assets,
            pages: &self.workspace,
            warnings: &mut warnings,
            stats: &mut self.result.stats,
        };
        blocks.extend(converter.blocks(&children, 0)?);
        self.result.warnings.extend(warnings.into_iter().map(|warning| format!("'{title}': {warning}")));
        if blocks.is_empty() {
            blocks.push(Block::new(BlockType::Text, stable_id(&["empty", page_id])));
        }

        let cover = match file_url(&page["cover"]) {
            url if self.options.covers && !url.is_empty() => self.assets.add(url, &format!("cover of {title}"))?,
            _ => None,
        };
        let icon = &page["icon"];
        let (created, edited) = (&page["created_time"], &page["last_edited_time"]);
        Ok(Note {
            id: stable_id(&["note", page_id]),
            title,
            blocks,
            folder_path: folder_id.as_ref().and_then(|id| self.folders.paths.get(id)).cloned().unwrap_or_default(),
            folder_id,
            parent_note_id: parent.and_then(|id| self.workspace.note_id(&id)),
            order,
            emoji: icon["emoji"].as_str().filter(|_| icon["type"] == "emoji").map(str::to_owned),
            cover: cover.map(|id| format!("asset:{id}")),
            tags: tags(page),
            created_at: parse_time(created, edited),
            modified_at: parse_time(edited, created),
        })
    }

    /// The page this one sits in. A page inside a toggle or column names that block as its parent.
    fn parent_page(&mut self, page: &Value, title: &str) -> Result<Option<String>> {
        let mut parent = page["parent"].clone();
        for _ in 0..MAX_DEPTH {
            match text(&parent["type"]) {
                "page_id" => return Ok(Some(text(&parent["page_id"]).to_owned()).filter(|id| !id.is_empty())),
                "block_id" => match self.workspace.client.get_block(text(&parent["block_id"])) {
                    Ok(mut block) => parent = block["parent"].take(),
                    Err(error) => {
                        let error = error.absorb()?;
                        self.result.warnings.push(format!("'{title}': could not find the page it sits in, so it is a top-level note: {error}"));
                        return Ok(None);
                    }
                },
                _ => break,
            }
        }
        Ok(None)
    }

    /// A sub-note shares its parent's folder, so this follows pages up to a database or the root.
    fn folder_for(&self, page: &Value) -> Option<String> {
        let mut page = page;
        // Bounded, because damaged data can make pages each other's parent.
        for _ in 0..=self.workspace.pages.len() {
            if let Some(database) = parent_database(page) {
                return self.folders.by_database.get(database).cloned().or_else(|| self.folders.root.clone());
            }
            match self.workspace.pages.get(text(&page["parent"]["page_id"])) {
                Some(parent) => page = parent,
                None => break,
            }
        }
        self.folders.root.clone()
    }
}

/// The clock is the last resort, because it makes two exports of the same page differ.
fn parse_time(time: &Value, fallback: &Value) -> OffsetDateTime {
    [time, fallback]
        .into_iter()
        .find_map(|value| OffsetDateTime::parse(text(value), &Rfc3339).ok())
        .unwrap_or_else(OffsetDateTime::now_utc)
}

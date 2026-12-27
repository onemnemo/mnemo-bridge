//! Finds the pages to export and turns each into a note. A sub-page becomes a sub-note, and a
//! database's rows become notes in that database or in a folder.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::Value;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use super::assets::{file_url, AssetStore};
use super::client::{has_expired_files, Client};
use super::colors::ColorMap;
use super::convert::{Converter, Pages, Stats};
use super::finder::{Finder, MAX_DEPTH};
use super::ids::{database_title, is_untitled, normalize_id, page_title};
use super::kept::{Kept, Spot};
use super::properties::{property_table, tags};
use crate::database::Database;
use crate::json::{first, flag, text};
use crate::mnemo::{stable_id, Block, BlockType, Folder, Note};
use crate::{Listener, Progress, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Databases {
    /// As databases, which Mnemo reads from 0.10.0.
    #[default]
    Keep,
    /// As folders of notes.
    Folders,
    Skip,
}

pub struct WalkOptions {
    /// Empty puts the notes at the top level.
    pub root_folder: String,
    /// Shows the fields as a table in notes that aren't in a database any more.
    pub property_table: bool,
    pub databases: Databases,
    pub covers: bool,
    pub limit: Option<usize>,
}

impl Default for WalkOptions {
    fn default() -> Self {
        Self { root_folder: "Notion".to_owned(), property_table: true, databases: Databases::Keep, covers: false, limit: None }
    }
}

#[derive(Default)]
pub struct WalkResult {
    pub notes: Vec<Note>,
    pub folders: Vec<Folder>,
    pub databases: Vec<Database>,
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
        sources: HashMap::new(),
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
    let Finder { mut pages, mut databases, read, sources, warnings, gaps, .. } = finder;
    let kept = |_: &String, node: &mut Value| !flag(&node["in_trash"]) && !flag(&node["archived"]);
    pages.retain(kept);
    databases.retain(kept);
    listener(Progress::Message(&format!("Found {} page(s) and {} database(s)", pages.len(), databases.len())))?;

    let empty = IndexMap::new();
    let included = pages.keys().take(options.limit.unwrap_or(usize::MAX)).cloned().collect();
    let mut builder = Builder {
        workspace: Workspace {
            client,
            pages,
            included,
            read: RefCell::new(read),
            kept: IndexMap::new(),
            rows: HashSet::new(),
            row_notes: HashMap::new(),
            current: String::new(),
        },
        colors,
        assets,
        options,
        folders: Folders::default(),
        result: WalkResult { warnings, ..WalkResult::default() },
        gaps,
    };
    let keep = options.databases == Databases::Keep;
    builder.add_folders(if keep { &empty } else { &databases });
    if keep {
        builder.place_databases(&databases, sources)?;
    }
    builder.add_notes(listener)?;
    builder.add_databases()?;
    builder.result.skipped = builder.gaps.len();
    Ok(builder.result)
}

pub(super) struct Workspace<'a> {
    client: &'a Client,
    pub(super) pages: IndexMap<String, Value>,
    included: HashSet<String>,
    read: RefCell<HashMap<String, Vec<Value>>>,
    /// The databases that stay databases.
    pub(super) kept: IndexMap<String, Kept>,
    /// The pages that are rows of those.
    pub(super) rows: HashSet<String>,
    /// The rows whose note id isn't made from the page id alone.
    pub(super) row_notes: HashMap<String, String>,
    /// The note being converted.
    current: String,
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
        let ids = [page_id.to_owned(), normalize_id(page_id)];
        let note = |id: &String| self.row_notes.get(id).cloned().unwrap_or_else(|| stable_id(&["note", id]));
        let page = ids.iter().find(|id| self.included.contains(*id)).map(note);
        page.or_else(|| ids.iter().find_map(|id| self.kept.get(id)).map(|database| database.host.clone()))
    }

    fn database(&self, id: &str) -> Option<Spot> {
        self.kept.get(id)?.spot(&self.current)
    }
}

#[derive(Default)]
pub(super) struct Folders {
    pub(super) root: Option<String>,
    by_database: HashMap<String, String>,
    paths: HashMap<String, String>,
}

pub(super) struct Builder<'a, 'c> {
    pub(super) workspace: Workspace<'a>,
    pub(super) colors: &'a ColorMap,
    assets: &'a mut AssetStore<'c>,
    options: &'a WalkOptions,
    pub(super) folders: Folders,
    pub(super) result: WalkResult,
    pub(super) gaps: HashSet<String>,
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

    pub(super) fn root_path(&self) -> String {
        self.folders.root.as_ref().and_then(|id| self.folders.paths.get(id)).cloned().unwrap_or_default()
    }

    pub(super) fn cover(&mut self, node: &Value, title: &str) -> Result<Option<String>> {
        let url = file_url(&node["cover"]);
        if !self.options.covers || url.is_empty() {
            return Ok(None);
        }
        Ok(self.assets.add(url, &format!("cover of {title}"))?.map(|id| format!("asset:{id}")))
    }

    fn note(&mut self, page: &Value, title: String, order: usize) -> Result<Note> {
        let page_id = text(&page["id"]);
        let id = self.workspace.note_id(page_id).unwrap_or_default();
        self.workspace.current = id.clone();
        // A row of a kept database has its fields there, and Mnemo leaves an unnamed row unnamed.
        let row = self.workspace.rows.contains(page_id);
        let parent = self.parent_page(page, &title)?;
        let folder_id = self.folder_for(match &parent {
            Some(id) => self.workspace.pages.get(id).unwrap_or(&Value::Null),
            None => page,
        });

        let mut blocks = Vec::new();
        if self.options.property_table && !row && parent_database(page).is_some() {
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

        let cover = self.cover(page, &title)?;
        let (created, edited) = (&page["created_time"], &page["last_edited_time"]);
        Ok(Note {
            id,
            title: if row && is_untitled(page) { String::new() } else { title },
            blocks,
            folder_path: folder_id.as_ref().and_then(|id| self.folders.paths.get(id)).cloned().unwrap_or_default(),
            folder_id,
            parent_note_id: parent.and_then(|id| self.workspace.note_id(&id)),
            order,
            emoji: emoji(page),
            cover,
            tags: if row { Vec::new() } else { tags(page) },
            created_at: parse_time(created, edited),
            modified_at: parse_time(edited, created),
        })
    }

    /// The page this one sits in. A page inside a toggle or column names that block as its parent.
    pub(super) fn parent_page(&mut self, page: &Value, title: &str) -> Result<Option<String>> {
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

pub(super) fn emoji(node: &Value) -> Option<String> {
    let icon = &node["icon"];
    icon["emoji"].as_str().filter(|_| icon["type"] == "emoji").map(str::to_owned)
}

/// The clock is the last resort, because it makes two exports of the same page differ.
pub(super) fn parse_time(time: &Value, fallback: &Value) -> OffsetDateTime {
    [time, fallback]
        .into_iter()
        .find_map(|value| OffsetDateTime::parse(text(value), &Rfc3339).ok())
        .unwrap_or_else(OffsetDateTime::now_utc)
}

//! Databases that stay databases. One that is inline in a page is hosted by that page's note. Any
//! other gets a note of its own, the way Mnemo stores a full-page database.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;
use serde_json::Value;

use super::colors::ColorMap;
use super::convert::Pages;
use super::finder::Source;
use super::ids::{database_title, is_untitled, page_title};
use super::rich_text::{plain_text, spans};
use super::schema::Schema;
use super::views::{convert_views, field_order};
use super::walker::{emoji, parse_time, Builder};
use crate::database::{cut, Database, ItemIds, Placement, Row, MAX_NAME};
use crate::json::{flag, text};
use crate::mnemo::{stable_id, Block, BlockType, Note, Payload};
use crate::Result;

/// Where a database's block goes.
pub enum Spot {
    /// In place of the block being converted.
    Here(Vec<Block>),
    /// The database is in another note.
    Note(String),
}

pub struct Kept {
    /// The note that holds the database.
    pub host: String,
    inline: bool,
    placed: Cell<bool>,
    node: Value,
    sources: Vec<(String, Source)>,
    blocks: Vec<Block>,
}

impl Kept {
    pub fn spot(&self, current: &str) -> Option<Spot> {
        if self.host != current {
            return Some(Spot::Note(self.host.clone()));
        }
        // Mnemo takes one block for a database. A synced copy in the same page keeps only its title.
        (self.inline && !self.placed.replace(true)).then(|| Spot::Here(self.blocks.clone()))
    }
}

/// The blocks that show a database: its description, if any, and the database.
fn blocks(database: &Value, database_id: &str, ids: &[String], colors: &ColorMap) -> Vec<Block> {
    let description = &database["description"];
    let about = (!plain_text(description).trim().is_empty())
        .then(|| Block::new(BlockType::Text, stable_id(&["description", database_id])).spans(spans(description, colors)));
    let list = ids.iter().map(|id| {
        Block::new(BlockType::Database, stable_id(&["database-block", id])).payload(Payload::Database { database_id: id.clone() })
    });
    about.into_iter().chain(list).collect()
}

impl Builder<'_, '_> {
    /// Decides where each database goes, so links and sub-notes can point there.
    pub(super) fn place_databases(&mut self, databases: &IndexMap<String, Value>, mut sources: HashMap<String, Vec<Source>>) -> Result<()> {
        let mut waiting = Vec::new();
        for (id, node) in databases {
            let sources = sources.remove(id).unwrap_or_default();
            if !sources.is_empty() {
                let page = if flag(&node["is_inline"]) { self.parent_page(node, &database_title(node))? } else { None };
                waiting.push((id, node, page, sources));
            }
        }
        // A database can sit in a row of another, whose note id is settled with that one.
        while !waiting.is_empty() {
            let ready = waiting.iter().position(|(_, _, page, _)| {
                let rows = waiting.iter().flat_map(|(.., sources)| sources).flat_map(|source| &source.rows);
                page.as_ref().is_none_or(|page| !rows.into_iter().any(|row| row == page))
            });
            let (id, node, page, sources) = waiting.remove(ready.unwrap_or(0));
            self.place_database(id, node, page, sources);
        }
        Ok(())
    }

    fn place_database(&mut self, id: &str, node: &Value, page: Option<String>, sources: Vec<Source>) {
        let page_note = page.and_then(|page| self.workspace.note_id(&page));
        let inline = page_note.is_some();
        let host = page_note.unwrap_or_else(|| stable_id(&["note", id]));
        // The page is part of an inline database's ids. Exported alone it is hosted elsewhere, and
        // Mnemo gives a database a new id when its host changes, which would leave the rows behind.
        let within: &[&str] = if inline { &["in", &host] } else { &[] };
        self.workspace.rows.extend(sources.iter().flat_map(|source| &source.rows).cloned());
        if inline {
            for row in sources.iter().flat_map(|source| &source.rows) {
                let note = stable_id(&["note", row, "in", &host]);
                self.workspace.row_notes.insert(row.clone(), note);
            }
        }
        let sources: Vec<(String, Source)> = sources
            .into_iter()
            .map(|source| (stable_id(&[&["database", text(&source.node["id"])], within].concat()), source))
            .collect();
        let ids: Vec<String> = sources.iter().map(|(id, _)| id.clone()).collect();
        let blocks = blocks(node, id, &ids, self.colors);
        let kept = Kept { host, inline, placed: Cell::new(false), node: node.clone(), sources, blocks };
        self.workspace.kept.insert(id.to_owned(), kept);
    }

    /// Writes the databases once all notes exist.
    pub(super) fn add_databases(&mut self) -> Result<()> {
        let kept = std::mem::take(&mut self.workspace.kept);
        for (id, database) in &kept {
            let title = database_title(&database.node);
            if !database.inline {
                let note = self.host_note(id, database, title.clone())?;
                self.result.notes.push(note);
            } else if !database.placed.get() {
                let Some(host) = self.result.notes.iter_mut().find(|note| note.id == database.host) else {
                    self.result.warnings.push(format!(
                        "the page the database '{title}' is in could not be converted, so its rows are notes without fields"
                    ));
                    self.gaps.insert(id.clone());
                    continue;
                };
                host.blocks.extend(database.blocks.clone());
            }
            for (database_id, source) in &database.sources {
                let built = self.build(database_id, database, source);
                self.result.databases.push(built);
            }
        }
        Ok(())
    }

    fn host_note(&mut self, id: &str, database: &Kept, title: String) -> Result<Note> {
        let node = &database.node;
        let parent = self.parent_page(node, &title)?;
        Ok(Note {
            id: database.host.clone(),
            blocks: database.blocks.clone(),
            folder_id: self.folders.root.clone(),
            folder_path: self.root_path(),
            parent_note_id: parent.filter(|page| page != id).and_then(|page| self.workspace.note_id(&page)),
            order: self.result.notes.len(),
            emoji: emoji(node),
            cover: self.cover(node, &title)?,
            tags: Vec::new(),
            created_at: parse_time(&node["created_time"], &node["last_edited_time"]),
            modified_at: parse_time(&node["last_edited_time"], &node["created_time"]),
            title,
        })
    }

    fn build(&mut self, id: &str, database: &Kept, source: &Source) -> Database {
        let node = &database.node;
        let single = database.sources.len() == 1;
        let title = if single { node } else { &source.node };
        let title = if is_untitled(title) { String::new() } else { cut(&database_title(title), MAX_NAME).to_owned() };

        let mut notes: HashMap<&str, usize> = HashMap::new();
        for (index, note) in self.result.notes.iter().enumerate() {
            notes.insert(&note.id, index);
        }
        let rows: Vec<(usize, &Value)> = source
            .rows
            .iter()
            .filter_map(|row| Some((*notes.get(self.workspace.note_id(row)?.as_str())?, self.workspace.pages.get(row)?)))
            .collect();

        let mut ids = ItemIds::new(id);
        let pages: Vec<&Value> = rows.iter().map(|(_, page)| *page).collect();
        let schema = Schema::new(&source.node, &pages, &field_order(&source.views), &mut ids);
        let mut warnings = Vec::new();
        let views = convert_views(&source.views, &schema, &mut ids, &mut warnings);
        let titles = |page: &str| self.workspace.pages.get(page).map(page_title);
        let mut lost = BTreeSet::new();
        let cells: Vec<_> = pages.iter().map(|page| schema.cells(page, &titles, &mut lost)).collect();

        let rows: Vec<usize> = rows.into_iter().map(|(note, _)| note).collect();
        let rows = rows
            .into_iter()
            .zip(cells)
            .map(|(note, values)| {
                let note = &mut self.result.notes[note];
                note.parent_note_id = Some(database.host.clone());
                Row { note_id: note.id.clone(), values, modified_at: note.modified_at }
            })
            .collect();
        let name = database_title(node);
        self.result.warnings.extend(warnings.into_iter().chain(lost).map(|warning| format!("'{name}': {warning}")));
        Database {
            id: id.to_owned(),
            host_note_id: database.host.clone(),
            placement: if single && !database.inline { Placement::Page } else { Placement::Inline },
            title,
            properties: schema.to_json(),
            views,
            rows,
            created_at: parse_time(&node["created_time"], &node["last_edited_time"]),
            modified_at: parse_time(&node["last_edited_time"], &node["created_time"]),
        }
    }
}

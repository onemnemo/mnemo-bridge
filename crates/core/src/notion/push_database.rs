//! Writes a package's databases: the fields, then the views, then a page for each row.

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Value};

use super::client_databases::NewDatabase;
use super::push::{note_title, Place, Writer};
use super::reverse_schema::Columns;
use super::reverse_text::text_items;
use super::reverse_views::reverse_views;
use crate::json::{first, items, text};
use crate::{Error, Result};

/// The databases in a package by id, and their rows in order.
#[derive(Default)]
pub struct Stored<'a> {
    databases: HashMap<&'a str, &'a Value>,
    rows: HashMap<&'a str, Vec<&'a Value>>,
    /// The database of each row by its note.
    row_of: HashMap<&'a str, &'a str>,
}

impl<'a> Stored<'a> {
    pub fn new(payload: &'a Value) -> Self {
        let databases = items(&payload["databases"]).iter().map(|database| (text(&database["id"]), database)).collect();
        let mut rows: HashMap<&str, Vec<&Value>> = HashMap::new();
        let mut row_of = HashMap::new();
        for row in items(&payload["rows"]) {
            rows.entry(text(&row["databaseId"])).or_default().push(row);
            row_of.insert(text(&row["noteId"]), text(&row["databaseId"]));
        }
        for rows in rows.values_mut() {
            rows.sort_by_key(|row| text(&row["sortKey"]));
        }
        Self { databases, rows, row_of }
    }

    /// The database a note stands for: a full-page one that is all the note holds.
    fn page_of(&self, note: &Value) -> Option<&'a str> {
        let blank = |block: &Value| {
            let empty = items(&block["spans"]).iter().all(|span| span["kind"] == "text" && text(&span["text"]).trim().is_empty());
            block["type"] == "Text" && empty && items(&block["children"]).is_empty()
        };
        let mut filled = items(&note["blocks"]).iter().filter(|block| !blank(block));
        let (Some(only), None) = (filled.next(), filled.next()) else { return None };
        let database = self.databases.get(text(&only["payload"]["databaseId"]))?;
        let page = only["type"] == "Database" && database["placement"] == "page" && database["hostNoteId"] == note["noteId"];
        page.then(|| text(&database["id"]))
    }
}

impl<'a> Writer<'a, '_> {
    /// Whether a note is a row of a database that is still to be written.
    pub(super) fn row_waits(&self, note: &str) -> bool {
        let Some(id) = self.stored.row_of.get(note) else { return false };
        let host = self.stored.databases.get(id).map(|database| text(&database["hostNoteId"]));
        !self.databases.contains_key(id) && host.is_some_and(|host| self.notes.contains_key(host))
    }

    /// Writes a note that is a full-page database as one. Says whether it did.
    pub(super) fn note_as_database(&mut self, note: &'a Value, parent: &str) -> Result<bool> {
        let Some(id) = self.stored.page_of(note).filter(|id| !self.databases.contains_key(id)) else {
            return Ok(false);
        };
        let emoji = Some(text(&note["emoji"])).filter(|e| !e.is_empty());
        let whole_above = std::mem::replace(&mut self.whole, true);
        let made = self.database(id, parent, note_title(note), emoji, false);
        let whole = std::mem::replace(&mut self.whole, whole_above);
        if made? {
            // Pages can't go inside a database, so a sub-note that isn't a row goes beside it.
            self.page_ids.insert(text(&note["noteId"]), parent.to_owned());
            self.result.notes += 1;
            self.result.incomplete += usize::from(!whole);
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn embedded_database(&mut self, id: &str, page: &str, nested: bool) -> Result<()> {
        let Some(database) = self.stored.databases.get(id).copied() else {
            self.warn("a database block points to a database that isn't in the file, so it was skipped");
            return Ok(());
        };
        let host = text(&database["hostNoteId"]);
        let mut title = text(&database["title"]);
        if title.is_empty() && database["placement"] == "page" {
            // Mnemo shows the note's title for it.
            title = self.notes.get(host).map_or("", |host| text(&host["title"]));
        }
        let tried = self.databases.get(id).copied();
        if tried.is_some() || (host != self.current && self.notes.contains_key(host)) {
            if host != self.current {
                self.warn(format!("the database '{title}' is also shown in another note, and only its own note has it in Notion"));
            }
            self.whole &= tried != Some(false) || host != self.current;
            return Ok(());
        }
        if nested {
            self.warn(format!(
                "the database '{title}' was inside a column or list, and Notion takes databases only directly on a page, so it follows that block"
            ));
        }
        self.database(text(&database["id"]), page, title, None, true).map(drop)
    }

    /// Whether the database was created.
    fn database(&mut self, id: &'a str, page: &str, title: &str, emoji: Option<&str>, inline: bool) -> Result<bool> {
        let database = self.stored.databases[id];
        self.databases.insert(id, false);
        let shown = first(&[title, "Untitled"]).to_owned();
        let mut lost = BTreeSet::new();
        let mut columns = Columns::new(database, &mut lost);
        let created = self.create_database(page, title, emoji, inline, &mut columns, &mut lost);
        let created = match created {
            Ok(created) => created,
            Err(error) => {
                self.whole = false;
                let unclear = error.status().is_none_or(|status| status >= 500);
                self.warn(format!("could not create the database '{shown}': {}", error.absorb()?));
                if unclear {
                    // The database may exist, so its rows don't go in as pages beside it.
                    let rows = self.stored.rows.get(id).into_iter().flatten().map(|row| text(&row["noteId"]));
                    let left_out: Vec<&str> = rows.filter(|row| self.notes.contains_key(row) && self.started.insert(row)).collect();
                    self.result.incomplete += left_out.len();
                    self.warn(format!("Notion gave no clear answer about '{shown}', so its rows were left out to avoid writing them twice"));
                }
                return Ok(false);
            }
        };
        self.databases.insert(id, true);
        self.result.pages += 1;
        self.result.databases += 1;
        self.views(database, &created, &columns, &shown)?;

        let written = self.rows(id, &columns, &created, &mut lost);
        let warnings = lost.into_iter().map(|warning| format!("'{shown}': {warning}"));
        self.result.warnings.extend(warnings);
        written.map(|()| true)
    }

    fn rows(&mut self, id: &str, columns: &Columns, created: &NewDatabase, lost: &mut BTreeSet<String>) -> Result<()> {
        for row in self.stored.rows.get(id).cloned().unwrap_or_default() {
            let Some(note) = self.notes.get(text(&row["noteId"])).copied() else { continue };
            if self.started.contains(text(&note["noteId"])) {
                lost.insert(format!("the row '{}' was already written as a page, so it isn't in the database", note_title(note)));
                self.whole = false;
                continue;
            }
            let properties = columns.properties(row, note, lost);
            let title = columns.title(text(&note["title"]));
            self.note(note, &Place::Row { parent: &created.parent, properties, title })?;
        }
        Ok(())
    }

    fn create_database(
        &mut self,
        page: &str,
        title: &str,
        emoji: Option<&str>,
        inline: bool,
        columns: &mut Columns,
        lost: &mut BTreeSet<String>,
    ) -> Result<NewDatabase> {
        let mut body = json!({
            "parent": { "type": "page_id", "page_id": page },
            "title": if title.is_empty() { Vec::new() } else { text_items(title) },
            "is_inline": inline,
        });
        let plain = body.clone();
        if let Some(emoji) = emoji {
            body["icon"] = json!({ "type": "emoji", "emoji": emoji });
        }
        let mut selects = false;
        loop {
            let mut created = self.client.create_database(body.clone(), columns.to_json());
            let refused = |created: &Result<NewDatabase>| created.as_ref().is_err_and(|error| error.status() == Some(400));
            if let Some(emoji) = emoji.filter(|_| refused(&created)) {
                created = self.client.create_database(plain.clone(), columns.to_json());
                if created.is_ok() {
                    lost.insert(format!("Notion refused the icon {emoji}, so the database has none"));
                }
            }
            if !refused(&created) || selects || !columns.without_status() {
                if selects && created.is_ok() {
                    lost.insert("Notion refused the status fields, so they became select fields".to_owned());
                }
                return created;
            }
            selects = true;
        }
    }

    /// Creates the saved views and removes the one Notion starts with.
    fn views(&mut self, database: &Value, created: &NewDatabase, columns: &Columns, title: &str) -> Result<()> {
        if !self.client.can_save_views() {
            return Ok(());
        }
        if !created.fields.is_object() {
            self.warn(format!("the fields of '{title}' could not be read back, so its views were not created"));
            return Ok(());
        }
        let old = match self.client.starting_views(&created.id) {
            Ok(ids) => ids,
            Err(error) => {
                error.absorb()?;
                Vec::new()
            }
        };
        let mut made = 0;
        for view in reverse_views(database, columns, &created.fields) {
            let name = &view.name;
            for lost in &view.lost {
                self.warn(format!("the view '{name}' of '{title}' {lost}"));
            }
            let mut done = self.client.create_view(created, view.body);
            if done.as_ref().is_err_and(|error: &Error| error.status() == Some(400)) {
                done = self.client.create_view(created, view.plain);
                if done.is_ok() {
                    self.warn(format!("Notion refused the settings of the view '{name}' of '{title}', so it was created without them"));
                }
            }
            match done {
                Ok(()) => made += 1,
                Err(error) => {
                    let error = error.absorb()?;
                    self.warn(format!("could not create the view '{name}' of '{title}': {error}"));
                }
            }
        }
        if made > 0 {
            for id in old {
                if let Err(error) = self.client.delete_view(&id) {
                    // One table too many does no harm.
                    error.absorb()?;
                }
            }
        }
        Ok(())
    }
}

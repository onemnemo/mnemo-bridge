//! Writes a package into Notion as pages.
//!
//! Notion takes 100 blocks per append, 1000 per request and two levels of nesting, so deeper
//! children are appended to their parent once it exists. Pages always land at the bottom of their
//! parent, so a sub-note is created when its page block comes up. Upload ids expire after an hour,
//! so images are uploaded as they are used.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

use super::assets::{known_extension, MAX_FILE_BYTES};
use super::client::Client;
use super::push_layout::{
    embeddable, flatten_columns, parents_first, place_children, placeholder, takes_children,
};
use super::reverse::{Node, Reverser};
use crate::json::{first, text};
use crate::package::Package;
use crate::{Error, Listener, Progress, Result};

const MAX_BATCH: usize = 100;
const MAX_REQUEST_BLOCKS: usize = 1000;
/// Notion refuses bodies over 500 KB.
const MAX_REQUEST_BYTES: usize = 400_000;

pub struct PushOptions {
    pub upload_images: bool,
    pub limit: Option<usize>,
}

impl Default for PushOptions {
    fn default() -> Self {
        Self { upload_images: true, limit: None }
    }
}

#[derive(Default)]
pub struct PushResult {
    /// Every page made, including the ones for folders.
    pub pages: usize,
    /// Notes that got a page.
    pub notes: usize,
    /// Notes that got no page, or a page with only part of the note.
    pub incomplete: usize,
    pub blocks: usize,
    pub images: usize,
    pub warnings: Vec<String>,
}

/// Creates the package's notes under a Notion page. `result` is filled in as it goes, so it is
/// right about what already exists in Notion when the run fails or is stopped.
pub fn push_package(
    client: &Client,
    path: &Path,
    parent: &str,
    options: &PushOptions,
    result: &mut PushResult,
    listener: &mut Listener,
) -> Result<()> {
    let package = Package::read(path)?;
    let notes = package.notes.iter().map(|note| (text(&note["noteId"]), note)).collect();
    let mut writer = Writer { 
        client,
        package: &package,
        options,
        result,
        listener,
        notes,
        page_ids: HashMap::new(),
        started: HashSet::new(),
        whole: true,
    };

    let mut folders: Vec<&Value> = package.folders.iter().collect();
    folders.sort_by_key(|folder| (folder["order"].as_i64().unwrap_or(0), text(&folder["name"])));
    let mut folder_pages: HashMap<&str, String> = HashMap::new();
    for folder in parents_first(&folders, "folderId", "parentId") {
        let above = folder_pages.get(text(&folder["parentId"])).map_or(parent, String::as_str).to_owned();
        let name = first(&[text(&folder["name"]), "Folder"]);
        (writer.listener)(Progress::Message(&format!("Creating {name}")))?;
        let page = match client.create_page(&above, name, None) {
            Ok(page) => {
                writer.result.pages += 1;
                text(&page["id"]).to_owned()
            }
            Err(error) => {
                // Its notes go where the folder would have.
                writer.result.warnings.push(format!("could not create folder page '{name}': {}", error.absorb()?));
                above
            }
        };
        folder_pages.insert(text(&folder["folderId"]), page);
    }
    let folder_page = |note: &Value| folder_pages.get(text(&note["folderId"])).map_or(parent, String::as_str).to_owned();

    let (sub_notes, top_level): (Vec<&Value>, Vec<&Value>) =
        package.notes.iter().partition(|note| !text(&note["parentNoteId"]).is_empty());
    for note in top_level {
        writer.note(note, &folder_page(note))?;
    }

    // Most sub-notes were created where their parent embeds them. These are the ones left over.
    for note in parents_first(&sub_notes, "noteId", "parentNoteId") {
        if writer.started.contains(text(&note["noteId"])) {
            continue;
        }
        let title = note_title(note);
        let (target, why) = match writer.page_ids.get(text(&note["parentNoteId"])) {
            Some(page) => (page.clone(), "its parent doesn't embed it, so it was added at the end of the parent page"),
            None => (folder_page(note), "its parent note was not written, so it was placed in its folder instead"),
        };
        if writer.note(note, &target)? {
            writer.result.warnings.push(format!("sub-note '{title}': {why}"));
        }
    }
    Ok(())
}

fn note_title(note: &Value) -> &str {
    first(&[text(&note["title"]), "Untitled"])
}

struct Writer<'a, 'l> {
    client: &'a Client,
    package: &'a Package,
    options: &'a PushOptions,
    result: &'a mut PushResult,
    listener: &'a mut Listener<'l>,
    notes: HashMap<&'a str, &'a Value>,
    /// Mnemo note id to the Notion page created for it.
    page_ids: HashMap<&'a str, String>,
    /// Notes that were tried, so one embedded twice is written once.
    started: HashSet<&'a str>,
    /// Whether everything in the note being written has reached Notion so far.
    whole: bool,
}

impl<'a> Writer<'a, '_> {
    fn warn(&mut self, warning: impl Into<String>) {
        self.result.warnings.push(warning.into());
    }

    /// Whether the note got a page.
    fn note(&mut self, note: &'a Value, parent: &str) -> Result<bool> {
        let id = text(&note["noteId"]);
        if self.started.contains(id) || self.options.limit.is_some_and(|limit| self.started.len() >= limit) {
            return Ok(false);
        }
        self.started.insert(id);

        let title = note_title(note);
        let total = self.package.notes.len().min(self.options.limit.unwrap_or(usize::MAX));
        (self.listener)(Progress::Item { index: self.started.len(), total, title })?;
        let emoji = Some(text(&note["emoji"])).filter(|e| !e.is_empty());
        let mut created = self.client.create_page(parent, title, emoji);
        if let (Err(error), Some(emoji)) = (&created, emoji) {
            // Notion takes only the emoji it has artwork for.
            if error.status() == Some(400) {
                created = self.client.create_page(parent, title, None);
                if created.is_ok() {
                    self.warn(format!("'{title}': Notion refused the icon {emoji}, so the page has none"));
                }
            }
        }
        let page = match created {
            Ok(page) => text(&page["id"]).to_owned(),
            Err(error) => {
                self.warn(format!("could not create page '{title}': {}", error.absorb()?));
                self.result.incomplete += 1;
                return Ok(false);
            }
        };
        self.page_ids.insert(id, page.clone());
        self.result.pages += 1;
        self.result.notes += 1;

        let mut warnings = Vec::new();
        let nodes = {
            let mut images = |path: &str, warnings: &mut Vec<String>| self.image(path, warnings);
            Reverser { images: &mut images, warnings: &mut warnings }.nodes(&note["blocks"])
        };
        self.result.warnings.extend(warnings.iter().map(|warning| format!("'{title}': {warning}")));

        let whole_above = std::mem::replace(&mut self.whole, true);
        if let Err(error) = self.nodes(&page, nodes, &page) {
            self.warn(format!("page '{title}' was only partially written: {}", error.absorb()?));
            self.whole = false;
        }
        self.result.incomplete += usize::from(!self.whole);
        self.whole = whole_above;
        Ok(true)
    }

    /// Appends nodes to `parent` in order. `page` is where a sub-page goes, because Notion takes
    /// pages only directly on a page.
    fn nodes(&mut self, parent: &str, nodes: Vec<Node>, page: &str) -> Result<()> {
        let mut batch = Batch::default();
        for node in place_children(nodes) {
            if let Some(note) = &node.note_ref {
                self.flush(parent, &mut batch, page)?;
                self.referenced_note(note, page, parent != page)?;
                continue;
            }
            if node.block.is_none() {
                self.flush(parent, &mut batch, page)?;
                self.nodes(parent, node.children, page)?;
                continue;
            }
            let (block, unfinished, count) = serialize(&node);
            let bytes = block.to_string().len();
            if batch.is_full_for(count, bytes) {
                self.flush(parent, &mut batch, page)?;
            }
            batch.push(block, count, bytes, unfinished.then_some(node));
        }
        self.flush(parent, &mut batch, page)
    }

    fn flush(&mut self, parent: &str, batch: &mut Batch, page: &str) -> Result<()> {
        let Batch { blocks, unfinished, .. } = std::mem::take(batch);
        if blocks.is_empty() {
            return Ok(());
        }
        let ids = self.append(parent, &blocks)?;
        for (index, node) in unfinished {
            if let Some(Some(id)) = ids.get(index) {
                self.rest_of(id, node, page)?;
            }
        }
        Ok(())
    }

    /// Appends blocks and returns their ids, with `None` for one Notion refused.
    fn append(&mut self, parent: &str, blocks: &[Value]) -> Result<Vec<Option<String>>> {
        match self.client.append_children(parent, blocks) {
            Ok(created) => {
                self.result.blocks += blocks.len();
                Ok(created.iter().map(|block| Some(text(&block["id"]).to_owned())).collect())
            }
            // A 400 means nothing was written, so each block can be tried alone.
            Err(error) if error.status() == Some(400) => match blocks {
                [block] => self.append_without_icon(parent, block, error).map(|id| vec![id]),
                _ => {
                    let mut ids = Vec::with_capacity(blocks.len());
                    for block in blocks {
                        ids.extend(self.append(parent, std::slice::from_ref(block))?);
                    }
                    Ok(ids)
                }
            },
            Err(error) => Err(error),
        }
    }

    fn append_without_icon(&mut self, parent: &str, block: &Value, mut error: Error) -> Result<Option<String>> {
        let kind = text(&block["type"]);
        let mut plain = block.clone();
        if kind == "callout" && plain["callout"].as_object_mut().and_then(|c| c.remove("icon")).is_some() {
            match self.client.append_children(parent, &[plain]) {
                Ok(created) => {
                    self.result.blocks += 1;
                    self.warn("Notion refused a callout's icon, so the callout has none");
                    return Ok(created.first().map(|block| text(&block["id"]).to_owned()));
                }
                Err(again) if again.status() == Some(400) => error = again,
                Err(again) => return Err(again),
            }
        }
        let kind = kind.replace('_', " ");
        self.warn(format!("Notion refused a {kind} block, so it and anything inside it were skipped: {error}"));
        self.whole = false;
        Ok(None)
    }

    fn referenced_note(&mut self, id: &str, page: &str, nested: bool) -> Result<()> {
        let Some(note) = self.notes.get(id).copied() else {
            self.warn("a page block points to a note that isn't in the file, so it was skipped");
            return Ok(());
        };
        let title = note_title(note);
        if self.started.contains(id) {
            self.warn(format!("note '{title}' is embedded more than once, so only the first became a page"));
            return Ok(());
        }
        if nested {
            self.warn(format!(
                "sub-page '{title}' was inside a column or list, and Notion takes pages only directly on a page, so it follows that block"
            ));
        }
        self.note(note, page).map(drop)
    }

    /// Writes what `serialize` left out, now that the block has an id.
    fn rest_of(&mut self, id: &str, node: Node, page: &str) -> Result<()> {
        match node.kind() {
            _ if !node.inline_children => self.nodes(id, node.children, page),
            "table" => {
                let rows: Vec<Value> = node.children.into_iter().skip(MAX_BATCH).filter_map(|row| row.block).collect();
                for rows in rows.chunks(MAX_BATCH) {
                    self.append(id, rows)?;
                }
                Ok(())
            }
            _ => {
                let created = self.client.block_children(id)?;
                for (column, created) in node.children.into_iter().zip(&created) {
                    self.fill_column(text(&created["id"]), column.children, page)?;
                }
                Ok(())
            }
        }
    }

    fn fill_column(&mut self, id: &str, mut nodes: Vec<Node>, page: &str) -> Result<()> {
        let mut placeholder = None;
        if nodes.first().is_some_and(embeddable) {
            let first = nodes.remove(0);
            if takes_children(first.kind()) {
                if !first.children.is_empty() {
                    if let Some(first_id) = self.first_child(id)? {
                        self.nodes(&first_id, first.children, page)?;
                    }
                }
            } else {
                nodes.splice(0..0, first.children);
            }
        } else if !nodes.is_empty() {
            placeholder = self.first_child(id)?;
        }
        if nodes.is_empty() {
            return Ok(());
        }
        self.nodes(id, flatten_columns(nodes), page)?;
        if let Some(placeholder) = placeholder {
            if let Err(error) = self.client.delete_block(&placeholder) {
                // An empty line left behind does no harm.
                error.absorb()?;
            }
        }
        Ok(())
    }

    fn first_child(&self, id: &str) -> Result<Option<String>> {
        Ok(self.client.block_children(id)?.first().map(|child| text(&child["id"]).to_owned()))
    }

    fn image(&mut self, path: &str, warnings: &mut Vec<String>) -> Option<Value> {
        if path.starts_with("http://") || path.starts_with("https://") {
            return Some(json!({ "type": "external", "external": { "url": path } }));
        }
        let size = *self.package.assets.get(path).filter(|_| self.options.upload_images)?;
        let kind = match known_extension(path)? {
            ".png" => "image/png",
            ".gif" => "image/gif",
            ".webp" => "image/webp",
            ".bmp" => "image/bmp",
            _ => "image/jpeg",
        };
        if size > MAX_FILE_BYTES {
            let limit = MAX_FILE_BYTES / (1024 * 1024);
            warnings.push(format!("image '{path}' is over Notion's {limit} MB upload limit"));
            return None;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let upload = self.package.asset(path, MAX_FILE_BYTES).and_then(|data| self.client.upload_file(name, kind, &data));
        match upload {
            Ok(id) => {
                self.result.images += 1;
                Some(json!({ "type": "file_upload", "file_upload": { "id": id } }))
            }
            Err(error) => {
                warnings.push(format!("image upload failed: {error}"));
                None
            }
        }
    }
}

#[derive(Default)]
struct Batch {
    blocks: Vec<Value>,
    /// Blocks with content left to write once they have an id, by their place in `blocks`.
    unfinished: Vec<(usize, Node)>,
    count: usize,
    bytes: usize,
}

impl Batch {
    fn is_full_for(&self, count: usize, bytes: usize) -> bool {
        !self.blocks.is_empty()
            && (self.blocks.len() >= MAX_BATCH
                || self.count + count > MAX_REQUEST_BLOCKS
                || self.bytes + bytes > MAX_REQUEST_BYTES)
    }

    fn push(&mut self, block: Value, count: usize, bytes: usize, unfinished: Option<Node>) {
        self.unfinished.extend(unfinished.map(|node| (self.blocks.len(), node)));
        self.blocks.push(block);
        self.count += count;
        self.bytes += bytes;
    }
}

/// A node as one request-ready block, whether anything is left to write after it, and how many
/// blocks it holds. Tables and columns carry the least that makes them valid.
fn serialize(node: &Node) -> (Value, bool, usize) {
    let mut block = node.block.clone().unwrap_or_default();
    match node.kind() {
        "table" if node.inline_children => {
            let rows: Vec<&Value> = node.children.iter().take(MAX_BATCH).filter_map(|row| row.block.as_ref()).collect();
            let count = 1 + rows.len();
            block["table"]["children"] = json!(rows);
            (block, node.children.len() > MAX_BATCH, count)
        }
        "column_list" if node.inline_children => {
            let mut unfinished = false;
            let columns: Vec<Value> = node
                .children
                .iter()
                .map(|column| {
                    let first = column.children.first().filter(|first| embeddable(first));
                    unfinished |= match first {
                        Some(first) => column.children.len() > 1 || !first.children.is_empty(),
                        None => !column.children.is_empty(),
                    };
                    let mut block = column.block.clone().unwrap_or_default();
                    block["column"]["children"] = json!([first.and_then(|f| f.block.clone()).unwrap_or_else(placeholder)]);
                    block
                })
                .collect();
            let count = 1 + 2 * columns.len();
            block["column_list"] = json!({ "children": columns });
            (block, unfinished, count)
        }
        _ => (block, !node.children.is_empty(), 1),
    }
}

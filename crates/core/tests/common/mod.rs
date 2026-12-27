#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bridge_core::mnemo::{Block, BlockType, Folder, Note, Span};
use bridge_core::notion::{
    push_package, walk, AssetStore, Client, ClientOptions, ColorMap, Failure, PushOptions, PushResult, Request,
    Response, Transport, WalkOptions, WalkResult, API_ROOT,
};
use bridge_core::package::write_package;
use serde_json::{json, Value};
use time::macros::datetime;
use time::OffsetDateTime;

pub const STAMP: OffsetDateTime = datetime!(2026-02-03 04:05:06 UTC);
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

#[derive(Default)]
pub struct State {
    pub pages: Vec<Value>,
    pub databases: Vec<Value>,
    pub blocks: HashMap<String, Value>,
    pub children: HashMap<String, Vec<Value>>,
    pub rows: HashMap<String, Vec<Value>>,
    /// Saved views by the database they belong to.
    pub views: HashMap<String, Vec<Value>>,
    pub unreadable: HashSet<String>,
    pub refuse: Option<fn(&Value) -> bool>,
    pub refuse_icon: bool,
    /// Pages with this title are refused.
    pub refuse_title: Option<&'static str>,
    pub downloads: Vec<String>,
    /// Accepted writes in order, as method, path and body.
    pub writes: Vec<(String, String, Value)>,
    /// Whether a new database's status fields are refused.
    pub refuse_status: bool,
    /// The status a new database is answered with instead of being created.
    pub database_status: Option<u16>,
    /// Lists rows with only their title, as newer versions do.
    pub bare_rows: bool,
    counter: usize,
}

impl State {
    fn new_id(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}{}", self.counter)
    }

    fn add_child(&mut self, parent: &str, prefix: &str, kind: &Value) -> String {
        let id = self.new_id(prefix);
        let child = json!({ "id": id, "type": kind, "has_children": false });
        self.children.entry(parent.to_owned()).or_default().push(child);
        id
    }

    /// Created pages as their bodies, each with the `id` it was given.
    pub fn created(&self) -> Vec<&Value> {
        self.writes.iter().filter(|w| w.1 == "/pages").map(|w| &w.2).collect()
    }

    pub fn titles(&self) -> Vec<&str> {
        let pages = self.created().into_iter();
        pages.filter_map(|p| p["properties"]["title"]["title"][0]["text"]["content"].as_str()).collect()
    }

    pub fn appends(&self) -> Vec<(&str, &Vec<Value>)> {
        self.writes
            .iter()
            .filter(|w| w.0 == "PATCH")
            .filter_map(|w| Some((w.1.split('/').nth(2)?, w.2["children"].as_array()?)))
            .collect()
    }

    pub fn appended(&self) -> Vec<&Value> {
        self.appends().into_iter().flat_map(|(_, children)| children).collect()
    }

    pub fn deleted(&self) -> usize {
        self.writes.iter().filter(|w| w.0 == "DELETE").count()
    }

    pub fn uploads(&self) -> Vec<&str> {
        self.writes.iter().filter(|w| w.1 == "/file_uploads").filter_map(|w| w.2["filename"].as_str()).collect()
    }

    /// Every paragraph's first run, in the order written, looking inside embedded columns.
    pub fn paragraphs(&self) -> Vec<String> {
        fn visit(blocks: &[Value], out: &mut Vec<String>) {
            for block in blocks {
                if let Some(text) = block["paragraph"]["rich_text"][0]["text"]["content"].as_str() {
                    out.push(text.to_owned());
                }
                for column in block["column_list"]["children"].as_array().into_iter().flatten() {
                    visit(column["column"]["children"].as_array().map_or(&[], Vec::as_slice), out);
                }
            }
        }
        let mut out = Vec::new();
        for (_, children) in self.appends() {
            visit(children, &mut out);
        }
        out
    }

    fn route(&mut self, method: &str, path: &str, body: Value) -> Response {
        let parts: Vec<&str> = path.split('?').next().unwrap_or_default().trim_matches('/').split('/').collect();
        let results = |list: Option<&Vec<Value>>| {
            reply(200, &json!({ "results": list.cloned().unwrap_or_default(), "has_more": false }))
        };
        match (method, parts.as_slice()) {
            ("GET", ["pages", id]) => found(&self.pages, id),
            ("GET", ["databases", id]) => match self.databases.iter().find(|database| database["id"] == *id) {
                Some(database) => {
                    let mut database = database.clone();
                    database.as_object_mut().unwrap().remove("properties");
                    if database["data_sources"].is_null() {
                        database["data_sources"] = json!([{ "id": format!("{id}-source") }]);
                    }
                    reply(200, &database)
                }
                None => reply(404, &json!({ "message": "not found" })),
            },
            ("GET", ["data_sources", id]) => match self.source(id) {
                Some(source) => reply(200, &source),
                None => reply(404, &json!({ "message": "not found" })),
            },
            ("POST", ["data_sources", id, "query"]) => {
                let mut rows = self.rows.get(*id).or_else(|| self.rows.get(id.trim_end_matches("-source"))).cloned().unwrap_or_default();
                if body["sorts"][0] == json!({ "timestamp": "created_time", "direction": "ascending" }) {
                    rows.sort_by_key(|row| row["created_time"].as_str().unwrap_or_default().to_owned());
                }
                if self.bare_rows {
                    for row in &mut rows {
                        row["properties"].as_object_mut().unwrap().retain(|_, value| value["type"] == "title");
                    }
                }
                results(Some(&rows))
            }
            ("GET", ["views"]) => {
                let id = path.split("database_id=").nth(1).unwrap_or_default().split('&').next().unwrap_or_default();
                if self.unreadable.contains(&format!("views of {id}")) {
                    return reply(403, &json!({}));
                }
                let views: Vec<Value> =
                    self.views.get(id).into_iter().flatten().map(|view| json!({ "object": "view", "id": view["id"] })).collect();
                results(Some(&views))
            }
            ("GET", ["views", id]) => {
                found(&self.views.values().flatten().cloned().collect::<Vec<_>>(), id)
            }
            ("GET", ["blocks", id]) => self.blocks.get(*id).map_or_else(|| reply(404, &json!({})), |b| reply(200, b)),
            ("GET", ["blocks", id, "children"]) if self.unreadable.contains(*id) => reply(404, &json!({})),
            ("GET", ["blocks", id, "children"]) => results(self.children.get(*id)),
            ("POST", ["search"]) if body["filter"]["value"] == "page" => results(Some(&self.pages)),
            ("POST", ["search"]) => {
                let ids: Vec<String> = self.databases.iter().map(|d| format!("{}-source", d["id"].as_str().unwrap())).collect();
                results(Some(&ids.iter().filter_map(|id| self.source(id)).collect()))
            }
            ("POST", ["pages"]) => self.create_page(path, body),
            ("POST", ["databases"]) => self.create_database(path, body),
            ("POST", ["views"]) if self.refuse.is_some_and(|refuse| refuse(&body)) => reply(400, &json!({ "message": "bad view" })),
            ("POST", ["views"]) | ("DELETE", ["views", _]) => {
                self.writes.push((method.to_owned(), path.to_owned(), body));
                reply(200, &json!({ "id": "view" }))
            }
            ("PATCH", ["blocks", id, "children"]) => self.append(id, path, body),
            ("DELETE", ["blocks", id]) => {
                for list in self.children.values_mut() {
                    list.retain(|child| child["id"] != *id);
                }
                self.writes.push((method.to_owned(), path.to_owned(), body));
                reply(200, &json!({}))
            }
            ("POST", ["file_uploads"]) => {
                let id = self.new_id("upload");
                self.writes.push((method.to_owned(), path.to_owned(), body));
                reply(200, &json!({ "id": id }))
            }
            ("POST", ["file_uploads", _, "send"]) => reply(200, &json!({})),
            _ => reply(404, &json!({ "message": "no such route" })),
        }
    }

    /// A database's data source. Tests keep its fields on the database unless it has several.
    fn source(&self, id: &str) -> Option<Value> {
        let listed = |database: &&Value| {
            let id = json!(id);
            database["data_sources"].as_array().is_some_and(|sources| sources.iter().any(|source| source["id"] == id))
        };
        if let Some(database) = self.databases.iter().find(listed) {
            let mut source = database["data_sources"].as_array()?.iter().find(|source| source["id"] == *id)?.clone();
            if source["parent"].is_null() {
                source["parent"] = json!({ "type": "database_id", "database_id": database["id"] });
            }
            return Some(source);
        }
        let database = self.databases.iter().find(|database| database["id"] == *id.trim_end_matches("-source"))?;
        let mut source = database.clone();
        source["object"] = json!("data_source");
        source["database_parent"] = source["parent"].take();
        source["parent"] = json!({ "type": "database_id", "database_id": source["id"] });
        source["id"] = json!(id);
        Some(source)
    }

    /// Like Notion, it refuses labels that hold a comma or differ only in case.
    fn create_database(&mut self, path: &str, body: Value) -> Response {
        if let Some(status) = self.database_status {
            return reply(status, &json!({ "message": "unavailable" }));
        }
        let fields = body["initial_data_source"]["properties"].as_object().unwrap().clone();
        let bad_labels = fields.values().any(|field| {
            let labels = field.as_object().unwrap().values().flat_map(|config| config["options"].as_array().into_iter().flatten());
            let names: Vec<String> = labels.map(|label| label["name"].as_str().unwrap().to_lowercase()).collect();
            names.iter().any(|name| name.contains(',')) || names.iter().collect::<HashSet<_>>().len() < names.len()
        });
        if bad_labels
            || body.get("icon").is_some_and(|icon| self.refuse_icon || icon.is_null())
            || (self.refuse_status && fields.values().any(|field| !field["status"].is_null()))
            || self.refuse.is_some_and(|refuse| refuse(&body))
        {
            return reply(400, &json!({ "message": "validation_error" }));
        }
        let id = self.new_id("db");
        let properties: serde_json::Map<String, Value> =
            fields.keys().enumerate().map(|(index, name)| (name.clone(), json!({ "id": format!("f{index}") }))).collect();
        self.databases.push(json!({ "id": id, "properties": properties }));
        self.views.insert(id.clone(), vec![json!({ "id": format!("{id}-default") })]);
        self.writes.push(("POST".to_owned(), path.to_owned(), body));
        reply(200, &json!({ "id": id, "data_sources": [{ "id": format!("{id}-source") }] }))
    }

    /// The bodies of accepted writes to `path`.
    pub fn written(&self, path: &str) -> Vec<&Value> {
        self.writes.iter().filter(|w| w.0 == "POST" && w.1 == path).map(|w| &w.2).collect()
    }

    fn create_page(&mut self, path: &str, mut body: Value) -> Response {
        if path == "/pages" && self.refuse.is_some_and(|refuse| refuse(&body)) {
            return reply(400, &json!({ "message": "validation_error" }));
        }
        if self.refuse_icon && !body["icon"].is_null() {
            return reply(400, &json!({ "message": "invalid emoji" }));
        }
        if self.refuse_title.is_some_and(|title| body["properties"]["title"]["title"][0]["text"]["content"] == title) {
            return reply(403, &json!({ "message": "Insufficient permissions" }));
        }
        let id = self.new_id("page");
        body["id"] = json!(id);
        self.writes.push(("POST".to_owned(), path.to_owned(), body));
        reply(200, &json!({ "id": id }))
    }

    fn append(&mut self, parent: &str, path: &str, body: Value) -> Response {
        let children = body["children"].as_array().cloned().unwrap_or_default();
        let nested = parent.starts_with("col") && children.iter().any(|c| c["type"] == "column_list");
        if nested || self.refuse.is_some_and(|refuse| children.iter().any(refuse)) {
            return reply(400, &json!({ "message": "validation_error" }));
        }
        let mut results = Vec::new();
        for child in &children {
            let id = self.add_child(parent, "block", &child["type"]);
            results.push(json!({ "id": id, "type": child["type"] }));
            for column in child["column_list"]["children"].as_array().into_iter().flatten() {
                let column_id = self.add_child(&id, "col", &json!("column"));
                for inner in column["column"]["children"].as_array().into_iter().flatten() {
                    self.add_child(&column_id, "blk", &inner["type"]);
                }
            }
        }
        self.writes.push(("PATCH".to_owned(), path.to_owned(), body));
        reply(200, &json!({ "results": results }))
    }

    fn download(&mut self, url: &str) -> Response {
        self.downloads.push(url.to_owned());
        let (status, kind, body): (u16, &str, &[u8]) = if url.contains("broken") {
            (404, "text/plain", b"")
        } else if url.contains("vector") {
            (200, "image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg'/>")
        } else {
            (200, "image/png", PNG)
        };
        Response { status, content_type: kind.to_owned(), body: body.to_vec(), ..Response::default() }
    }
}

fn found(list: &[Value], id: &str) -> Response {
    match list.iter().find(|item| item["id"] == id) {
        Some(item) => reply(200, item),
        None => reply(404, &json!({ "message": "not found" })),
    }
}

pub fn reply(status: u16, body: &Value) -> Response {
    Response { status, body: body.to_string().into_bytes(), ..Response::default() }
}

fn options() -> ClientOptions {
    ClientOptions { requests_per_second: 0.0, ..Default::default() }
}

#[derive(Clone, Default)]
pub struct FakeNotion(Arc<Mutex<State>>);

impl FakeNotion {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn client(&self) -> Client {
        Client::new("t", self.clone(), options())
    }

    pub fn with_children(self, id: &str, children: Vec<Value>) -> Self {
        self.state().children.insert(id.to_owned(), children);
        self
    }

    pub fn with_pages(self, pages: Vec<Value>) -> Self {
        self.state().pages = pages;
        self
    }
}

impl Transport for FakeNotion {
    fn send(&self, request: &Request) -> Result<Response, Failure> {
        let mut state = self.state();
        let Some(path) = request.url.strip_prefix(API_ROOT) else { return Ok(state.download(request.url)) };
        let body = request.body.and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
        Ok(state.route(request.method, path, body))
    }

    fn sleep(&self, _duration: Duration) {}
}

pub struct Scripted(Mutex<VecDeque<Result<Response, Failure>>>);

impl Scripted {
    pub fn client(outcomes: Vec<Result<Response, Failure>>, extra: ClientOptions) -> Client {
        let options = ClientOptions { requests_per_second: 0.0, ..extra };
        Client::new("t", Self(Mutex::new(outcomes.into())), options)
    }
}

impl Transport for Scripted {
    fn send(&self, _request: &Request) -> Result<Response, Failure> {
        self.0.lock().unwrap().pop_front().expect("no scripted outcome left")
    }

    fn sleep(&self, _duration: Duration) {}
}

pub fn rich_with(content: &str, marks: Value) -> Value {
    let mut annotations = json!({
        "bold": false, "italic": false, "strikethrough": false,
        "underline": false, "code": false, "color": "default",
    });
    for (key, value) in marks.as_object().into_iter().flatten() {
        annotations[key] = value.clone();
    }
    json!([{
        "type": "text", "text": { "content": content, "link": null },
        "annotations": annotations, "plain_text": content, "href": null,
    }])
}

pub fn rich(content: &str) -> Value {
    rich_with(content, json!({}))
}

pub fn block(id: &str, kind: &str, data: Value) -> Value {
    let mut block = json!({ "id": id, "type": kind, "has_children": false });
    block[kind] = data;
    block
}

pub fn parent(id: &str, kind: &str, data: Value) -> Value {
    let mut block = block(id, kind, data);
    block["has_children"] = json!(true);
    block
}

pub fn para(id: &str, content: &str) -> Value {
    block(id, "paragraph", json!({ "rich_text": rich(content), "color": "default" }))
}

pub fn page(id: &str, title: &str, parent: Value) -> Value {
    json!({
        "object": "page", "id": id, "parent": parent,
        "created_time": "2026-01-01T00:00:00.000Z",
        "last_edited_time": "2026-02-01T00:00:00.000Z",
        "properties": { "title": { "type": "title", "title": rich(title) } },
    })
}

pub fn top(id: &str, title: &str) -> Value {
    page(id, title, json!({ "type": "workspace", "workspace": true }))
}

/// Walks the given pages, or the whole fake workspace when there are none.
pub fn run(
    fake: &FakeNotion,
    colors: &ColorMap,
    options: &WalkOptions,
    pages: &[&str],
) -> (WalkResult, BTreeMap<String, Vec<u8>>) {
    let client = fake.client();
    let mut assets = AssetStore::new(&client);
    let pages: Vec<String> = pages.iter().map(|p| p.to_string()).collect();
    let result = walk(&client, colors, &mut assets, options, &pages, &[], &mut |_| Ok(())).unwrap();
    (result, assets.files)
}

pub struct Converted {
    pub blocks: Vec<Value>,
    pub warnings: Vec<String>,
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Converts `blocks` as the body of one page.
pub fn convert_with(fake: FakeNotion, colors: &ColorMap, blocks: Vec<Value>) -> Converted {
    let fake = fake.with_pages(vec![top("p", "Page")]).with_children("p", blocks);
    let (result, files) = run(&fake, colors, &WalkOptions::default(), &[]);
    let blocks = result.notes[0].to_json()["blocks"].as_array().unwrap().clone();
    Converted { blocks, warnings: result.warnings, files }
}

pub fn convert(blocks: Vec<Value>) -> Converted {
    convert_with(FakeNotion::default(), &ColorMap::default(), blocks)
}

pub fn warned(warnings: &[String], part: &str) -> bool {
    warnings.iter().any(|w| w.contains(part))
}

pub fn blk(kind: BlockType) -> Block {
    Block::new(kind, "b".to_owned())
}

pub fn text_block(content: &str) -> Block {
    blk(BlockType::Text).spans(vec![Span::plain(content)])
}

pub fn note(id: &str, title: &str, blocks: Vec<Block>) -> Note {
    Note {
        id: id.to_owned(),
        title: title.to_owned(),
        blocks,
        folder_id: None,
        folder_path: String::new(),
        parent_note_id: None,
        order: 0,
        emoji: None,
        cover: None,
        tags: Vec::new(),
        created_at: STAMP,
        modified_at: STAMP,
    }
}

pub fn push_file(fake: &FakeNotion, path: &Path) -> PushResult {
    let mut result = PushResult::default();
    push_package(&fake.client(), path, "root", &PushOptions::default(), &mut result, &mut |_| Ok(())).unwrap();
    result
}

pub fn push_all(
    fake: &FakeNotion,
    notes: &[Note],
    folders: &[Folder],
    assets: &BTreeMap<String, Vec<u8>>,
) -> PushResult {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mnemo");
    write_package(&path, notes, folders, &[], assets, "t", STAMP).unwrap();
    push_file(fake, &path)
}

pub fn push_blocks(blocks: Vec<Block>) -> (FakeNotion, PushResult) {
    let fake = FakeNotion::default();
    let result = push_all(&fake, &[note("n1", "N", blocks)], &[], &BTreeMap::new());
    (fake, result)
}

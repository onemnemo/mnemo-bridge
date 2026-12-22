//! Notion API client with throttling, retries and an optional cache of responses on disk.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use time::format_description::well_known::{Rfc2822, Rfc3339};
use time::OffsetDateTime;

use super::http::{Failure, Request, Response, Transport};
use crate::json::{flag, items, text};
use crate::{Error, Result};

pub const API_ROOT: &str = "https://api.notion.com/v1";

/// Covers every page and every database with one data source.
pub const DEFAULT_VERSION: &str = "2022-06-28";

/// From this version a database is a container of data sources.
const DATA_SOURCE_VERSION: &str = "2025-09-03";

const DOWNLOAD_ATTEMPTS: u32 = 3;

pub type CancelFlag = Arc<AtomicBool>;

pub struct ClientOptions {
    pub api_root: String,
    pub version: String,
    pub cache_dir: Option<PathBuf>,
    /// Notion allows about three a second and answers a burst with 429.
    pub requests_per_second: f64,
    pub max_attempts: u32,
    /// Stops the client before its next request. Leave it unset when a half-finished write matters.
    pub cancel: Option<CancelFlag>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            api_root: API_ROOT.to_owned(),
            version: DEFAULT_VERSION.to_owned(),
            cache_dir: None,
            requests_per_second: 2.5,
            max_attempts: 5,
            cancel: None,
        }
    }
}

pub struct Client {
    http: Box<dyn Transport>,
    auth: String,
    options: ClientOptions,
    last_call: Mutex<Option<Instant>>,
    requests: AtomicUsize,
    cache_hits: AtomicUsize,
}

impl Client {
    pub fn new(token: &str, http: impl Transport + 'static, options: ClientOptions) -> Self {
        Self {
            http: Box::new(http),
            auth: format!("Bearer {token}"),
            options,
            last_call: Mutex::new(None),
            requests: AtomicUsize::new(0),
            cache_hits: AtomicUsize::new(0),
        }
    }

    pub fn request_count(&self) -> usize {
        self.requests.load(Ordering::Relaxed)
    }

    pub fn cache_hits(&self) -> usize {
        self.cache_hits.load(Ordering::Relaxed)
    }

    fn check_cancelled(&self) -> Result<()> {
        match &self.options.cancel {
            Some(flag) if flag.load(Ordering::Relaxed) => Err(Error::Cancelled),
            _ => Ok(()),
        }
    }

    fn pause(&self, mut left: Duration) -> Result<()> {
        const SLICE: Duration = Duration::from_millis(100);
        while !left.is_zero() {
            self.check_cancelled()?;
            let slice = left.min(SLICE);
            self.http.sleep(slice);
            left -= slice;
        }
        Ok(())
    }

    fn throttle(&self) -> Result<()> {
        let rate = self.options.requests_per_second;
        if rate > 0.0 {
            let gap = Duration::from_secs_f64(1.0 / rate);
            let last = *self.last_call.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(last) = last {
                self.pause(gap.saturating_sub(last.elapsed()))?;
            }
            *self.last_call.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        self.check_cancelled()
    }

    /// Sends until it gets a 2xx. A write is repeated only after a 429 or when it never left this
    /// machine, because Notion may already have applied it and would create duplicates.
    fn send(&self, method: &str, path: &str, kind: &str, body: Option<&[u8]>, safe: bool, label: &str) -> Result<Response> {
        let url = format!("{}{path}", self.options.api_root);
        let headers = [
            ("Authorization", self.auth.as_str()),
            ("Notion-Version", self.options.version.as_str()),
            ("Content-Type", kind),
        ];
        let request = Request { method, url: &url, headers: &headers, body };
        let attempts = self.options.max_attempts;
        let mut last_error = String::new();
        let mut last_status = None;
        for attempt in 0..attempts {
            self.throttle()?;
            self.requests.fetch_add(1, Ordering::Relaxed);
            match self.http.send(&request) {
                Ok(response) if response.status == 429 => {
                    last_status = Some(429);
                    last_error = "429 rate limited".to_owned();
                    self.pause(retry_after(response.retry_after.as_deref()).min(Duration::from_secs(60)))?;
                    continue;
                }
                Ok(response) if response.status < 400 => return Ok(response),
                Ok(response) => {
                    let excerpt: String = String::from_utf8_lossy(&response.body).chars().take(400).collect();
                    let answer = format!("{} {excerpt}", response.status);
                    if response.status < 500 || !safe {
                        return Err(Error::notion(format!("{label} failed: {answer}"), Some(response.status)));
                    }
                    last_error = answer;
                    last_status = Some(response.status);
                }
                Err(Failure::NotSent(why)) => (last_error, last_status) = (format!("could not connect: {why}"), None),
                Err(Failure::NoAnswer(why)) if safe => (last_error, last_status) = (why, None),
                Err(Failure::NoAnswer(why)) => {
                    return Err(Error::notion(
                        format!("{label} got no answer, and Notion may or may not have applied it: {why}"),
                        None,
                    ));
                }
            }
            if attempt + 1 < attempts {
                self.pause(Duration::from_secs(1 << attempt.min(5)).min(Duration::from_secs(30)))?;
            }
        }
        Err(Error::notion(format!("{label} failed after {attempts} attempts: {last_error}"), last_status))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>, safe: bool) -> Result<Value> {
        let label = format!("{method} {path}");
        let bytes = body.map(|b| b.to_string().into_bytes());
        let response = self.send(method, path, "application/json", bytes.as_deref(), safe, &label)?;
        serde_json::from_slice(&response.body)
            .map_err(|_| Error::notion(format!("{label} answered with something that isn't JSON"), None))
    }

    fn read(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let Some(dir) = &self.options.cache_dir else {
            return self.call(method, path, body, true);
        };
        let entry = self.cache_path(dir, method, path, body);
        if let Some(cached) = read_cache(&entry) {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok(cached);
        }
        let data = self.call(method, path, body, true)?;
        write_cache(dir, &entry, &data);
        Ok(data)
    }

    fn cache_path(&self, dir: &Path, method: &str, path: &str, body: Option<&Value>) -> PathBuf {
        let key = json!([self.options.version, method, path, body]).to_string();
        dir.join(format!("{}.json", short_hash(key.as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<Value>> {
        paginate(|cursor| {
            let cursor = cursor.map(|c| format!("&start_cursor={c}")).unwrap_or_default();
            self.read("GET", &format!("{path}?page_size=100{cursor}"), None)
        })
    }

    fn query(&self, path: &str, body: Value) -> Result<Vec<Value>> {
        paginate(|cursor| {
            let mut body = body.clone();
            body["page_size"] = json!(100);
            if let Some(cursor) = cursor {
                body["start_cursor"] = json!(cursor);
            }
            self.read("POST", path, Some(&body))
        })
    }

    fn search(&self, object: &str) -> Result<Vec<Value>> {
        self.query("/search", json!({ "filter": { "property": "object", "value": object } }))
    }

    fn has_data_sources(&self) -> bool {
        self.options.version.as_str() >= DATA_SOURCE_VERSION
    }

    pub fn search_pages(&self) -> Result<Vec<Value>> {
        self.search("page")
    }

    /// Newer API versions list data sources instead of databases, so those are folded back into
    /// one entry per database.
    pub fn search_databases(&self) -> Result<Vec<Value>> {
        if !self.has_data_sources() {
            return self.search("database");
        }
        let mut databases: Vec<Value> = Vec::new();
        for mut source in self.search("data_source")? {
            let id = text(&source["parent"]["database_id"]).to_owned();
            if id.is_empty() || databases.iter().any(|d| text(&d["id"]) == id) {
                continue;
            }
            databases.push(match self.get_database(&id) {
                Ok(database) => database,
                Err(error) => {
                    error.absorb()?;
                    source["id"] = json!(id);
                    source["object"] = json!("database");
                    source
                }
            });
        }
        Ok(databases)
    }

    pub fn get_page(&self, id: &str) -> Result<Value> {
        self.read("GET", &format!("/pages/{id}"), None)
    }

    pub fn get_database(&self, id: &str) -> Result<Value> {
        self.read("GET", &format!("/databases/{id}"), None)
    }

    pub fn get_block(&self, id: &str) -> Result<Value> {
        self.read("GET", &format!("/blocks/{id}"), None)
    }

    pub fn block_children(&self, id: &str) -> Result<Vec<Value>> {
        self.list(&format!("/blocks/{id}/children"))
    }

    pub fn query_database(&self, id: &str) -> Result<Vec<Value>> {
        if self.has_data_sources() {
            let database = self.get_database(id)?;
            let sources: Vec<&str> =
                items(&database["data_sources"]).iter().map(|s| text(&s["id"])).filter(|id| !id.is_empty()).collect();
            if !sources.is_empty() {
                let mut rows = Vec::new();
                for source in sources {
                    rows.extend(self.query(&format!("/data_sources/{source}/query"), json!({}))?);
                }
                return Ok(rows);
            }
        }
        self.query(&format!("/databases/{id}/query"), json!({}))
    }

    /// Fetches a file and its content type. Files live outside the API, so there is no throttle and
    /// no key: the storage host rejects a key it did not issue.
    pub fn download(&self, url: &str) -> Result<(Vec<u8>, String)> {
        let request = Request { method: "GET", url, headers: &[], body: None };
        let mut last_error = String::new();
        for attempt in 0..DOWNLOAD_ATTEMPTS {
            self.check_cancelled()?;
            match self.http.send(&request) {
                Ok(response) if response.status < 400 => return Ok((response.body, response.content_type)),
                Ok(response) if response.status < 500 => {
                    return Err(Error::notion(format!("the server answered {}", response.status), Some(response.status)));
                }
                Ok(response) => last_error = format!("the server answered {}", response.status),
                Err(Failure::NotSent(why) | Failure::NoAnswer(why)) => last_error = why,
            }
            if attempt + 1 < DOWNLOAD_ATTEMPTS {
                self.pause(Duration::from_secs(1 << attempt))?;
            }
        }
        Err(Error::notion(last_error, None))
    }

    pub fn create_page(&self, parent: &str, title: &str, emoji: Option<&str>) -> Result<Value> {
        let title = super::reverse_text::chunks(title, super::reverse_text::MAX_TEXT)[0];
        let mut body = json!({
            "parent": { "type": "page_id", "page_id": parent },
            "properties": { "title": { "title": [{ "type": "text", "text": { "content": title } }] } },
        });
        if let Some(emoji) = emoji {
            body["icon"] = json!({ "type": "emoji", "emoji": emoji });
        }
        self.call("POST", "/pages", Some(&body), false)
    }

    /// Appends up to 100 blocks and returns the created blocks in order.
    pub fn append_children(&self, id: &str, children: &[Value]) -> Result<Vec<Value>> {
        let body = json!({ "children": children });
        let mut data = self.call("PATCH", &format!("/blocks/{id}/children"), Some(&body), false)?;
        Ok(take_list(&mut data["results"]))
    }

    /// Moves a block to the trash.
    pub fn delete_block(&self, id: &str) -> Result<()> {
        self.call("DELETE", &format!("/blocks/{id}"), None, true).map(drop)
    }

    /// Uploads a file and returns its upload id, which expires unless it is attached within an hour.
    pub fn upload_file(&self, name: &str, kind: &str, data: &[u8]) -> Result<String> {
        // Safe to repeat: an upload that is never attached expires by itself.
        let created = self.call("POST", "/file_uploads", Some(&json!({ "filename": name, "content_type": kind })), true)?;
        let id = text(&created["id"]).to_owned();

        let boundary = format!("mnemo-bridge-{}", short_hash(data));
        let quoted = name.replace(['"', '\r', '\n'], "_");
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{quoted}\"\r\nContent-Type: {kind}\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        self.send(
            "POST",
            &format!("/file_uploads/{id}/send"),
            &format!("multipart/form-data; boundary={boundary}"),
            Some(&body),
            false,
            &format!("uploading '{name}'"),
        )?;
        Ok(id)
    }
}

fn paginate(mut fetch: impl FnMut(Option<&str>) -> Result<Value>) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut page = fetch(cursor.as_deref())?;
        out.append(&mut take_list(&mut page["results"]));
        cursor = Some(text(&page["next_cursor"]).to_owned()).filter(|c| !c.is_empty());
        if cursor.is_none() || !flag(&page["has_more"]) {
            return Ok(out);
        }
    }
}

fn take_list(value: &mut Value) -> Vec<Value> {
    match value.take() {
        Value::Array(list) => list,
        _ => Vec::new(),
    }
}

pub(super) fn short_hash(data: &[u8]) -> String {
    Sha256::digest(data).iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

/// The header holds seconds or an HTTP date.
fn retry_after(header: Option<&str>) -> Duration {
    let header = header.unwrap_or_default().trim();
    if let Ok(seconds) = header.parse::<f64>() {
        return Duration::try_from_secs_f64(seconds).unwrap_or_default();
    }
    match OffsetDateTime::parse(header, &Rfc2822) {
        Ok(moment) => (moment - OffsetDateTime::now_utc()).try_into().unwrap_or_default(),
        Err(_) => Duration::from_secs(1),
    }
}

fn read_cache(path: &Path) -> Option<Value> {
    let data = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (!has_expired_files(&data, OffsetDateTime::now_utc())).then_some(data)
}

fn write_cache(dir: &Path, path: &Path, data: &Value) {
    // A cache that cannot be written only costs a refetch.
    let _ = std::fs::create_dir_all(dir);
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, data.to_string()).and_then(|()| std::fs::rename(&temp, path)).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

/// Notion signs links to uploaded files for about an hour. Data holding an expired one is stale.
pub(super) fn has_expired_files(data: &Value, now: OffsetDateTime) -> bool {
    match data {
        Value::Array(list) => list.iter().any(|item| has_expired_files(item, now)),
        Value::Object(map) => map.iter().any(|(key, value)| match value {
            Value::String(expiry) if key == "expiry_time" => OffsetDateTime::parse(expiry, &Rfc3339)
                // A minute of margin, because the download happens a little later.
                .map_or(true, |moment| moment - time::Duration::MINUTE <= now),
            other => has_expired_files(other, now),
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_file_links_are_stale() {
        let holding = |when: &str| json!({ "results": [{ "image": { "file": { "url": "u", "expiry_time": when } } }] });
        let now = OffsetDateTime::now_utc();
        assert!(has_expired_files(&holding("2000-01-01T00:00:00.000Z"), now));
        assert!(!has_expired_files(&holding("2999-01-01T00:00:00.000Z"), now));
    }

    #[test]
    fn retry_after_reads_seconds_and_dates() {
        assert_eq!(retry_after(Some("2")), Duration::from_secs(2));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")), Duration::ZERO);
        assert_eq!(retry_after(Some("soon")), Duration::from_secs(1));
        assert_eq!(retry_after(None), Duration::from_secs(1));
    }
}

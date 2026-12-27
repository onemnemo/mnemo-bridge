//! Notion images to Mnemo assets.
//!
//! Mnemo stores an image as `{32 hex}{ext}` and a note refers to it by that name. The id is a hash
//! of the content, so a picture used on many pages is stored once and every run gives the same id.

use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use std::sync::Mutex;

use serde_json::Value;

use super::client::{short_hash, Client};
use crate::json::text;
use crate::{Error, Result};

/// The extensions Mnemo's image store accepts.
const EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"];

/// The most Mnemo's image store and Notion's upload both take.
pub const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

const PARALLEL_DOWNLOADS: usize = 6;

type Download = Result<(Vec<u8>, String)>;

pub struct AssetStore<'a> {
    client: &'a Client,
    pub files: BTreeMap<String, Vec<u8>>,
    pub warnings: Vec<String>,
    ids: HashMap<String, String>,
    fetched: HashMap<String, Download>,
}

impl<'a> AssetStore<'a> {
    pub fn new(client: &'a Client) -> Self {
        Self { client, files: BTreeMap::new(), warnings: Vec::new(), ids: HashMap::new(), fetched: HashMap::new() }
    }

    /// Downloads images side by side so the `add` calls that follow don't wait on each one.
    pub fn prefetch(&mut self, mut urls: Vec<String>) {
        urls.retain(|url| !url.is_empty() && !self.ids.contains_key(url) && !self.fetched.contains_key(url));
        urls.sort_unstable();
        urls.dedup();
        if urls.len() < 2 {
            return;
        }
        let workers = urls.len().min(PARALLEL_DOWNLOADS);
        let queue = Mutex::new(urls);
        let done = Mutex::new(&mut self.fetched);
        let client = self.client;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    let Some(url) = queue.lock().unwrap_or_else(|e| e.into_inner()).pop() else { break };
                    let download = client.download(&url);
                    done.lock().unwrap_or_else(|e| e.into_inner()).insert(url, download);
                });
            }
        });
    }

    /// The asset id for an image, or `None` with a warning when it can't be carried.
    pub fn add(&mut self, url: &str, label: &str) -> Result<Option<String>> {
        if url.is_empty() {
            return Ok(None);
        }
        if let Some(id) = self.ids.get(url) {
            return Ok(Some(id.clone()));
        }
        let name = if label.is_empty() { "image".to_owned() } else { format!("image ({label})") };
        let (mut data, kind) = match self.fetched.remove(url).unwrap_or_else(|| self.client.download(url)) {
            Ok(file) => file,
            Err(error) => return self.refuse(format!("could not download {name}: {}", error.absorb()?)),
        };
        if data.is_empty() {
            return self.refuse(format!("{name} is empty"));
        }
        let extension = match extension(&data, &kind, url) {
            Some(extension) => extension,
            None => match to_png(&data) {
                Some(png) => {
                    data = png;
                    ".png"
                }
                None => return self.refuse(format!("{name} is a format Mnemo cannot store, so it was linked instead")),
            },
        };
        if data.len() as u64 > MAX_FILE_BYTES {
            let size = data.len() / (1024 * 1024);
            return self.refuse(format!("{name} is {size} MB, over Mnemo's 20 MB limit, so it was linked instead"));
        }
        let id = format!("{}{extension}", short_hash(&data));
        self.files.entry(id.clone()).or_insert(data);
        self.ids.insert(url.to_owned(), id.clone());
        Ok(Some(id))
    }

    fn refuse(&mut self, warning: String) -> std::result::Result<Option<String>, Error> {
        self.warnings.push(warning);
        Ok(None)
    }
}

/// The content decides first, because Notion's file host often answers `application/octet-stream`.
fn extension(data: &[u8], content_type: &str, url: &str) -> Option<&'static str> {
    sniff(data).or_else(|| from_content_type(content_type)).or_else(|| from_url(url))
}

fn sniff(data: &[u8]) -> Option<&'static str> {
    match data {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(".png"),
        [0xff, 0xd8, 0xff, ..] => Some(".jpg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(".gif"),
        [b'B', b'M', ..] => Some(".bmp"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(".webp"),
        _ => None,
    }
}

fn from_content_type(content_type: &str) -> Option<&'static str> {
    match content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(".png"),
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "image/bmp" | "image/x-ms-bmp" => Some(".bmp"),
        _ => None,
    }
}

fn from_url(url: &str) -> Option<&'static str> {
    known_extension(url.split(['?', '#']).next().unwrap_or_default())
}

pub fn known_extension(name: &str) -> Option<&'static str> {
    let extension = name[name.rfind('.')?..].to_ascii_lowercase();
    EXTENSIONS.into_iter().find(|known| *known == extension)
}

/// Re-encodes a TIFF or an icon, the formats Notion takes and Mnemo doesn't.
fn to_png(data: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(data).ok()?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// The URL in a Notion file object. Uploaded files have signed URLs that expire.
pub fn file_url(file: &Value) -> &str {
    [text(&file["type"]), "file", "external", "file_upload"]
        .into_iter()
        .map(|key| text(&file[key]["url"]))
        .find(|url| !url.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_beats_headers_and_names() {
        assert_eq!(extension(b"GIF89a...", "image/png", "https://x/a.jpg"), Some(".gif"));
        assert_eq!(extension(b"????", "image/JPEG; charset=x", ""), Some(".jpg"));
        assert_eq!(extension(b"????", "application/octet-stream", "https://x/a.WEBP?sig=1.2"), Some(".webp"));
        assert_eq!(extension(b"<svg/>", "image/svg+xml", "https://x/a.svg"), None);
    }

    #[test]
    fn a_tiff_becomes_a_png() {
        let mut tiff = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 2).write_to(&mut tiff, image::ImageFormat::Tiff).unwrap();
        assert_eq!(sniff(&to_png(tiff.get_ref()).unwrap()), Some(".png"));
        assert!(to_png(b"<svg/>").is_none());
    }
}

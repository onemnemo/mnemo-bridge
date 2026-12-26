//! Reads and writes a `.mnemo` package, as defined by `MnemoPackageService` in Mnemo.Infrastructure:
//! `manifest.json`, `payloads/notes/notes.db` (SQLite rows of id and JSON) and the images under
//! `payloads/notes/assets/note-assets/`. Databases are in `payloads/databases/databases.json`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{json, Value};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zip::{write::SimpleFileOptions, CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::database::{self, Database};
use crate::mnemo::{Folder, Note};
use crate::{Error, Result};

const DB: &str = "payloads/notes/notes.db";
const DATABASES: &str = "payloads/databases/databases.json";
const ASSETS: &str = "payloads/notes/assets/note-assets/";

/// Guards against a crafted package that inflates to gigabytes when read.
const MAX_DB_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

fn failed(what: &str) -> impl Fn(&dyn std::fmt::Display) -> Error + '_ {
    move |error| Error::Package(format!("{what}: {error}"))
}

macro_rules! check {
    ($result:expr, $what:expr) => {
        $result.map_err(|error| failed($what)(&error))
    };
}

fn build_db(notes: &[Note], folders: &[Folder]) -> Result<Vec<u8>> {
    let what = "could not build the notes database";
    let dir = check!(tempfile::tempdir(), what)?;
    let path = dir.path().join("notes.db");
    {
        let mut db = check!(Connection::open(&path), what)?;
        check!(
            db.execute_batch(
                "CREATE TABLE Notes (NoteId TEXT PRIMARY KEY, Json TEXT NOT NULL);
                 CREATE TABLE Folders (FolderId TEXT PRIMARY KEY, Json TEXT NOT NULL);",
            ),
            what
        )?;
        let batch = check!(db.transaction(), what)?;
        for note in notes {
            let row = [&note.id, &note.to_json().to_string()];
            check!(batch.execute("INSERT OR REPLACE INTO Notes VALUES (?, ?)", row), what)?;
        }
        for folder in folders {
            let row = [&folder.id, &folder.to_json().to_string()];
            check!(batch.execute("INSERT OR REPLACE INTO Folders VALUES (?, ?)", row), what)?;
        }
        check!(batch.commit(), what)?;
    }
    check!(fs::read(&path), what)
}

fn build_manifest(notes: usize, databases: usize, app_version: &str, created_at: OffsetDateTime) -> Value {
    let entry = |kind: &str, count: usize| {
        json!({
            "payloadType": kind,
            "itemCount": count,
            "schemaVersion": 1,
            // Import finds a payload's files by this prefix.
            "path": format!("payloads/{kind}"),
            "capabilities": [],
        })
    };
    let mut entries = vec![entry("notes", notes)];
    if databases > 0 {
        entries.push(entry("databases", databases));
    }
    json!({
        "format": "mnemo-package",
        "version": 1,
        "createdAtUtc": created_at.format(&Rfc3339).unwrap_or_default(),
        "createdByAppVersion": app_version,
        "packageKind": "notes",
        "entries": entries,
        "assets": [],
    })
}

pub fn write_package(
    path: &Path,
    notes: &[Note],
    folders: &[Folder],
    databases: &[Database],
    assets: &BTreeMap<String, Vec<u8>>,
    app_version: &str,
    created_at: OffsetDateTime,
) -> Result<()> {
    let what = format!("could not write {}", path.display());
    let what = what.as_str();
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    check!(fs::create_dir_all(dir), what)?;

    let manifest = build_manifest(notes.len(), databases.len(), app_version, created_at);
    let db = build_db(notes, folders)?;

    // Written beside the target and renamed once complete, so a failure leaves no half package.
    let temp = check!(tempfile::Builder::new().prefix(".mnemo-bridge.").tempfile_in(dir), what)?;
    let mut archive = ZipWriter::new(std::io::BufWriter::new(temp));
    // A fixed time keeps packages byte-identical for unchanged input.
    let stamp = DateTime::from_date_and_time(2000, 1, 1, 0, 0, 0).unwrap_or_default();
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(stamp)
        .unix_permissions(0o644);
    let mut add = |name: &str, data: &[u8]| -> Result<()> {
        check!(archive.start_file(name, options), what)?;
        check!(archive.write_all(data), what)
    };
    add("manifest.json", format!("{manifest:#}").as_bytes())?;
    add(DB, &db)?;
    if !databases.is_empty() {
        add(DATABASES, database::payload(databases).to_string().as_bytes())?;
    }
    for (id, data) in assets {
        add(&format!("{ASSETS}{id}"), data)?;
    }
    let temp = check!(check!(archive.finish(), what)?.into_inner(), what)?;
    check!(temp.persist(path), what)?;
    Ok(())
}

pub struct Package {
    pub path: PathBuf,
    pub manifest: Value,
    pub notes: Vec<Value>,
    pub folders: Vec<Value>,
    /// The databases payload as Mnemo wrote it, or null.
    pub databases: Value,
    /// Image ids and their sizes. The bytes are read one image at a time.
    pub assets: BTreeMap<String, u64>,
}

impl Package {
    pub fn read(path: &Path) -> Result<Self> {
        let mut archive = open(path)?;
        let manifest = check!(
            serde_json::from_slice(&entry(&mut archive, "manifest.json", MAX_MANIFEST_BYTES)?),
            "manifest.json is not valid"
        )?;
        let db = entry(&mut archive, DB, MAX_DB_BYTES)?;
        let databases = match archive.index_for_name(DATABASES) {
            Some(_) => check!(serde_json::from_slice(&entry(&mut archive, DATABASES, MAX_DB_BYTES)?), "the databases are not valid")?,
            None => Value::Null,
        };
        let mut assets = BTreeMap::new();
        for index in 0..archive.len() {
            let file = check!(archive.by_index_raw(index), "could not read the file")?;
            if let Some(id) = file.name().strip_prefix(ASSETS).filter(|id| !id.is_empty() && !file.is_dir()) {
                assets.insert(id.to_owned(), file.size());
            }
        }
        let (notes, folders) = read_db(&db)?;
        Ok(Self { path: path.to_owned(), manifest, notes, folders, databases, assets })
    }

    /// Fails when the image is larger than `limit` bytes.
    pub fn asset(&self, id: &str, limit: u64) -> Result<Vec<u8>> {
        entry(&mut open(&self.path)?, &format!("{ASSETS}{id}"), limit)
    }
}

fn open(path: &Path) -> Result<ZipArchive<File>> {
    let file = check!(File::open(path), "could not open the file")?;
    check!(ZipArchive::new(file), "the file is not a package")
}

fn entry<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let file = check!(archive.by_name(name), name)?;
    let mut data = Vec::new();
    // Reads one byte past the limit because the size in the header can lie.
    check!(file.take(limit.saturating_add(1)).read_to_end(&mut data), name)?;
    if data.len() as u64 > limit {
        return Err(Error::Package(format!("{name} is too large")));
    }
    Ok(data)
}

fn read_db(bytes: &[u8]) -> Result<(Vec<Value>, Vec<Value>)> {
    let what = "could not read the notes database";
    let dir = check!(tempfile::tempdir(), what)?;
    let path = dir.path().join("notes.db");
    check!(fs::write(&path, bytes), what)?;
    let db = check!(Connection::open(&path), what)?;
    let rows = |sql: &str| -> Result<Vec<Value>> {
        let mut query = check!(db.prepare(sql), what)?;
        let texts = check!(query.query_map([], |row| row.get::<_, String>(0)), what)?;
        texts.map(|text| check!(serde_json::from_str(&check!(text, what)?), what)).collect()
    };
    Ok((rows("SELECT Json FROM Notes")?, rows("SELECT Json FROM Folders")?))
}

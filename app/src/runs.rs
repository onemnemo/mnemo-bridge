//! Runs one conversion at a time and reports back to the page.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use bridge_core::notion::{
    push_package, walk, AssetStore, CancelFlag, Client, ClientOptions, ColorMap, Databases, PushOptions, PushResult, WalkOptions, Web,
};
use bridge_core::package::write_package;
use bridge_core::{Error, Progress, STACK_BYTES};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::State;

use crate::problem::Problem;

const TIMEOUT: Duration = Duration::from_secs(60);
const ATTEMPTS: u32 = 5;

#[derive(Default)]
pub struct Runs {
    running: Mutex<()>,
    cancel: CancelFlag,
}

#[derive(Clone, Serialize)]
pub struct Step {
    /// Which stage the count belongs to. It starts over in each one.
    reading: bool,
    text: String,
    index: usize,
    total: usize,
}

type Listener = Box<dyn FnMut(Progress<'_>) -> Result<(), Error> + Send>;

fn listener(steps: Channel<Step>, cancel: CancelFlag) -> Listener {
    Box::new(move |progress| {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let step = match progress {
            Progress::Message(text) => Step { reading: false, text: text.to_owned(), index: 0, total: 0 },
            Progress::Reading { index, total, title } => Step { reading: true, text: title.to_owned(), index, total },
            Progress::Item { index, total, title } => Step { reading: false, text: title.to_owned(), index, total },
        };
        // A page that crashed must not stop the run halfway.
        let _ = steps.send(step);
        Ok(())
    })
}

impl Runs {
    pub fn is_running(&self) -> bool {
        matches!(self.running.try_lock(), Err(TryLockError::WouldBlock))
    }

    /// A panic in `work` comes back as a problem, and the next run can still start.
    fn run<T: Send>(&self, work: impl FnOnce(CancelFlag) -> Result<T, Problem> + Send) -> Result<T, Problem> {
        let _running = match self.running.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(Problem::new("A conversion is already running", &[])),
        };
        self.cancel.store(false, Ordering::Relaxed);
        let cancel = Arc::clone(&self.cancel);
        std::thread::scope(|scope| {
            let guarded = move || {
                catch_unwind(AssertUnwindSafe(|| work(cancel))).unwrap_or_else(|panic| {
                    let text = panic.downcast_ref::<String>().cloned();
                    let text = text.or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
                    Err(Problem::unexpected(text.unwrap_or_else(|| "The conversion stopped.".to_owned())))
                })
            };
            let thread = std::thread::Builder::new().stack_size(STACK_BYTES).spawn_scoped(scope, guarded);
            match thread {
                Ok(thread) => thread.join().unwrap_or_else(|_| Err(Problem::unexpected("The conversion stopped."))),
                Err(error) => Err(Problem::unexpected(error)),
            }
        })
    }
}

pub fn notion_client(token: &str, timeout: Duration, max_attempts: u32, cancel: Option<CancelFlag>) -> Client {
    let mut options = ClientOptions { max_attempts, cancel, ..ClientOptions::default() };
    // Points a development build at a stand-in for Notion.
    if let Some(root) = std::env::var("MNEMO_BRIDGE_API").ok().filter(|_| cfg!(debug_assertions)) {
        options.api_root = root;
    }
    Client::new(token.trim(), Web::new(timeout), options)
}

/// Stops at the next safe point.
#[tauri::command]
pub fn stop_run(runs: State<Runs>) {
    runs.cancel.store(true, Ordering::Relaxed);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    token: String,
    output: PathBuf,
    page_ids: Vec<String>,
    database_ids: Vec<String>,
    folder: String,
    covers: bool,
    keep_databases: bool,
    limit: Option<usize>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    cancelled: bool,
    path: PathBuf,
    notes: usize,
    databases: usize,
    /// Pages and databases that aren't in the file.
    skipped: usize,
    images: usize,
    bytes: u64,
    warnings: Vec<String>,
}

#[tauri::command(async)]
pub fn export_from_notion(runs: State<Runs>, params: Export, steps: Channel<Step>) -> Result<Exported, Problem> {
    runs.run(|cancel| match export(params, listener(steps, cancel.clone()), cancel) {
        Err(Error::Cancelled) => Ok(Exported { cancelled: true, ..Exported::default() }),
        Err(error) => Err(error.into()),
        Ok(done) if done.notes == 0 => {
            let mut problem = Problem::new(
                "No pages could be exported",
                &["The pages may not be connected any more. In Notion, check **⋯ > Connections** on each one."],
            );
            if !done.warnings.is_empty() {
                problem = problem.detail(done.warnings.join("\n"));
            }
            Err(problem)
        }
        Ok(done) => Ok(done),
    })
}

fn export(params: Export, mut listen: Listener, cancel: CancelFlag) -> Result<Exported, Error> {
    // Nothing is saved until the end, so an export can stop before any request.
    let client = notion_client(&params.token, TIMEOUT, ATTEMPTS, Some(cancel));
    let mut assets = AssetStore::new(&client);
    let options = WalkOptions {
        root_folder: params.folder.trim().to_owned(),
        databases: if params.keep_databases { Databases::Keep } else { Databases::Folders },
        covers: params.covers,
        limit: params.limit,
        ..WalkOptions::default()
    };
    let colors = ColorMap::default();
    let result =
        walk(&client, &colors, &mut assets, &options, &params.page_ids, &params.database_ids, &mut listen)?;
    if result.notes.is_empty() {
        return Ok(Exported { warnings: result.warnings, ..Exported::default() });
    }
    listen(Progress::Message("Writing the file"))?;
    let version = concat!("mnemo-bridge ", env!("CARGO_PKG_VERSION"));
    let now = time::OffsetDateTime::now_utc();
    write_package(&params.output, &result.notes, &result.folders, &result.databases, &assets.files, version, now)?;
    Ok(Exported {
        cancelled: false,
        bytes: std::fs::metadata(&params.output).map_or(0, |file| file.len()),
        path: params.output,
        notes: result.notes.len(),
        databases: result.databases.len(),
        skipped: result.skipped,
        images: assets.files.len(),
        warnings: result.warnings,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Create {
    token: String,
    package: PathBuf,
    parent: String,
    upload_images: bool,
}

#[derive(Serialize)]
pub struct Created {
    cancelled: bool,
    pages: usize,
    notes: usize,
    databases: usize,
    incomplete: usize,
    images: usize,
    warnings: Vec<String>,
}

#[tauri::command(async)]
pub fn create_in_notion(runs: State<Runs>, params: Create, steps: Channel<Step>) -> Result<Created, Problem> {
    runs.run(|cancel| {
        // Only the listener stops this one, before a note starts, so no request is cut off.
        let client = notion_client(&params.token, TIMEOUT, ATTEMPTS, None);
        let options = PushOptions { upload_images: params.upload_images, limit: None };
        let mut result = PushResult::default();
        let mut listen = listener(steps, cancel);
        let done = push_package(&client, &params.package, &params.parent, &options, &mut result, &mut listen);
        let cancelled = match done {
            Ok(()) => false,
            Err(Error::Cancelled) => true,
            Err(error) => return Err(Problem { pages_created: result.pages, ..error.into() }),
        };
        if result.notes == 0 && !cancelled {
            let problem = Problem::new(
                "No notes could be added",
                &["In your integration's settings, allow it to **insert** content, and check that it is connected to the page you chose."],
            );
            return Err(Problem { pages_created: result.pages, ..problem.detail(result.warnings.join("\n")) });
        }
        Ok(Created {
            cancelled,
            pages: result.pages,
            notes: result.notes,
            databases: result.databases,
            incomplete: result.incomplete,
            images: result.images,
            warnings: result.warnings,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_reported_and_the_next_run_starts() {
        let runs = Runs::default();
        let failed = runs.run::<()>(|_| panic!("bad item"));
        assert_eq!(failed.unwrap_err().detail, "bad item");
        assert_eq!(runs.run(|_| Ok(7)).unwrap(), 7);
    }

    #[test]
    fn only_one_run_at_a_time() {
        let runs = Runs::default();
        let second = runs.run(|_| Ok(runs.run(|_| Ok(())).unwrap_err().title)).unwrap();
        assert_eq!(second, "A conversion is already running");
    }

    #[test]
    fn an_old_stop_does_not_reach_the_next_run() {
        let runs = Runs::default();
        runs.cancel.store(true, Ordering::Relaxed);
        assert!(!runs.run(|cancel| Ok(cancel.load(Ordering::Relaxed))).unwrap());
    }
}

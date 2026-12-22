//! Updates from the feeds on the GitHub release. A copy that wasn't installed never offers one.

use std::sync::mpsc;
use std::sync::Mutex;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::State;
use velopack::sources::GithubSource;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager};

use crate::problem::Problem;

const REPOSITORY: &str = "https://github.com/onemnemo/mnemo-bridge";

/// The update last offered, kept for when it is accepted.
#[derive(Default)]
pub struct Updates(Mutex<Option<(UpdateManager, UpdateInfo)>>);

#[derive(Serialize)]
pub struct Release {
    version: String,
    /// Written on GitHub, so the page shows it as text and never as markup.
    notes: String,
}

#[tauri::command(async)]
pub fn check_for_update(updates: State<Updates>) -> Option<Release> {
    let manager = UpdateManager::new(GithubSource::new(REPOSITORY, None, false), None, None).ok()?;
    let UpdateCheck::UpdateAvailable(info) = manager.check_for_updates().ok()? else { return None };
    let release = Release {
        version: info.TargetFullRelease.Version.clone(),
        notes: info.TargetFullRelease.NotesMarkdown.trim().to_owned(),
    };
    *updates.0.lock().unwrap_or_else(|e| e.into_inner()) = Some((manager, *info));
    Some(release)
}

/// Downloads the offered update and restarts into it. It only returns when that fails.
#[tauri::command(async)]
pub fn install_update(updates: State<Updates>, percent: Channel<i16>) -> Result<(), Problem> {
    let offered = updates.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some((manager, info)) = offered else { return Err(Problem::unexpected("There is no update to install.")) };
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for value in receiver {
            let _ = percent.send(value);
        }
    });
    manager
        .download_updates(&info, Some(sender))
        .and_then(|()| manager.apply_updates_and_restart(&info))
        .map_err(|error| {
            Problem::new(
                "The update could not be installed",
                &["This version still works. Try again later, or download the latest version from GitHub."],
            )
            .detail(error)
        })
}

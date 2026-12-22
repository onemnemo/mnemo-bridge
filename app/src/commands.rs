use std::path::{Path, PathBuf};

use bridge_core::package::Package;
use rfd::FileDialog;
use serde::Serialize;

use tauri::WebviewWindow;

use crate::problem::Problem;
use crate::settings::TokenStore;

const FILTER: (&str, &[&str]) = ("Mnemo file", &["mnemo"]);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    version: &'static str,
    platform: &'static str,
    token: String,
    default_output: PathBuf,
}

fn documents() -> PathBuf {
    if cfg!(debug_assertions) {
        return std::env::temp_dir();
    }
    let home = std::env::home_dir().unwrap_or_default();
    Some(home.join("Documents")).filter(|dir| dir.is_dir()).unwrap_or(home)
}

#[tauri::command(async)]
pub fn app_state() -> AppState {
    AppState {
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        token: TokenStore::default().load(),
        default_output: documents().join("notion-export.mnemo"),
    }
}

#[tauri::command(async)]
pub fn remember_token(token: String, remember: bool) {
    TokenStore::default().store(Some(token.as_str()).filter(|token| remember && !token.is_empty()));
}

#[tauri::command(async)]
pub fn open_url(url: String) {
    if url.starts_with("https://") {
        let _ = open::that_detached(url);
    }
}

#[tauri::command(async)]
pub fn pick_output(window: WebviewWindow, current: PathBuf) -> Option<PathBuf> {
    let mut dialog = FileDialog::new().set_parent(&window).add_filter(FILTER.0, FILTER.1);
    if let Some(dir) = current.parent().filter(|dir| dir.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(name) = current.file_name() {
        dialog = dialog.set_file_name(name.to_string_lossy());
    }
    let path = dialog.save_file()?;
    if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("mnemo")) {
        return Some(path);
    }
    // Mnemo only lists files with its extension. The dialog asked about replacing the name without it.
    let mut name = path.into_os_string();
    name.push(".mnemo");
    Some(unused(Path::new(&name)))
}

/// A name beside `path` that no file has yet, starting with `path` itself.
#[tauri::command(async)]
pub fn unused_output(path: PathBuf) -> PathBuf {
    unused(&path)
}

fn unused(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let numbered = (2..1000).map(|n| path.with_file_name(format!("{stem} {n}.mnemo")));
    std::iter::once(path.to_owned()).chain(numbered).find(|path| !path.exists()).unwrap_or_else(|| path.to_owned())
}

#[derive(Serialize)]
pub struct PackageInfo {
    path: PathBuf,
    notes: usize,
    images: usize,
}

#[tauri::command(async)]
pub fn pick_package(window: WebviewWindow) -> Result<Option<PackageInfo>, Problem> {
    let picked = FileDialog::new().set_parent(&window).add_filter(FILTER.0, FILTER.1).pick_file();
    picked.map(inspect_package).transpose()
}

#[tauri::command(async)]
pub fn inspect_package(path: PathBuf) -> Result<PackageInfo, Problem> {
    match Package::read(&path) {
        Ok(package) => Ok(PackageInfo { path, notes: package.notes.len(), images: package.assets.len() }),
        Err(error) => Err(Problem::new(
            "That file doesn't hold Mnemo notes",
            &["Export one from Mnemo under **Notes > Export > Mnemo file**."],
        )
        .detail(error)),
    }
}

/// Shows a file in the system's file manager.
#[tauri::command(async)]
pub fn reveal(path: PathBuf) {
    if !path.exists() {
        return;
    }
    #[cfg(windows)]
    let shown = {
        use std::os::windows::process::CommandExt;
        // Explorer needs the quotes around the path only, which `arg` would put elsewhere.
        std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn().map(drop)
    };
    #[cfg(target_os = "macos")]
    let shown = std::process::Command::new("open").arg("-R").arg(&path).spawn().map(drop);
    #[cfg(target_os = "linux")]
    let shown = open::that_detached(path.parent().unwrap_or(&path));
    // Nothing more to offer when there is no file manager.
    let _ = shown;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unused_name_is_numbered_past_the_files_already_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes v1.2.mnemo");
        assert_eq!(unused(&path), path);
        std::fs::write(&path, "").unwrap();
        std::fs::write(dir.path().join("notes v1.2 2.mnemo"), "").unwrap();
        assert_eq!(unused(&path), dir.path().join("notes v1.2 3.mnemo"));
    }
}

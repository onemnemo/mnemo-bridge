use std::time::Duration;

use tauri::{App, AppHandle, DragDropEvent, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};

use crate::runs::Runs;

const LABEL: &str = "main";
const START_RETRIES: u32 = if cfg!(windows) { 20 } else { 0 };

/// Set by CI to check that the packaged app starts: the window stays hidden, the result is printed
/// and the app exits.
fn is_smoke_test() -> bool {
    std::env::var("MNEMO_BRIDGE_SMOKE").is_ok_and(|v| v == "1")
}

/// WebView2 refuses to start while a browser with other settings still uses the same data folder.
/// That can be the previous version, still shutting down when the app restarts into an update.
pub fn open(app: &App) -> tauri::Result<()> {
    let mut attempt = build(app);
    for _ in 0..START_RETRIES {
        if attempt.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
        attempt = build(app);
    }
    attempt?;
    watch(app);
    Ok(())
}

fn build(app: &App) -> tauri::Result<()> {
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title("Mnemo Bridge")
        .inner_size(860.0, 680.0)
        .min_inner_size(640.0, 560.0)
        .center()
        // Shown by `page_ready`, so an empty window never appears.
        .visible(false);
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    builder.build().map(drop)
}

/// Covers a page that never reports ready.
fn watch(app: &App) {
    let app = app.handle().clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(if is_smoke_test() { 30 } else { 5 }));
        if is_smoke_test() {
            println!("SMOKE ready=False");
            app.exit(1);
        } else if let Some(window) = app.get_webview_window(LABEL) {
            // A page that failed to load must not leave the app running without a window.
            let _ = window.show();
        }
    });
}

#[tauri::command]
pub fn page_ready(app: AppHandle, window: WebviewWindow) {
    if is_smoke_test() {
        println!("SMOKE ready=True");
        app.exit(0);
        return;
    }
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
pub fn window_action(window: WebviewWindow, action: &str) -> tauri::Result<()> {
    match action {
        "minimize" => window.minimize(),
        "maximize" if window.is_maximized()? => window.unmaximize(),
        "maximize" => window.maximize(),
        // The person has already said yes to stopping the run.
        "force-close" => window.destroy(),
        _ => window.close(),
    }
}

pub fn on_event(window: &Window, event: &WindowEvent) {
    let sent = match event {
        WindowEvent::CloseRequested { api, .. } if window.state::<Runs>().is_running() => {
            api.prevent_close();
            window.emit("close-asked", ())
        }
        WindowEvent::Resized(_) => window.emit("maximized", window.is_maximized().unwrap_or(false)),
        WindowEvent::DragDrop(DragDropEvent::Enter { .. }) => window.emit("file-over", true),
        WindowEvent::DragDrop(DragDropEvent::Leave) => window.emit("file-over", false),
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => window.emit("file-dropped", paths.first()),
        _ => Ok(()),
    };
    // Only the page listens, and it can be gone while the window closes.
    let _ = sent;
}

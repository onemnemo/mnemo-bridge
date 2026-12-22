#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod content;
mod problem;
mod runs;
mod settings;
mod updates;
mod window;

fn main() {
    // Velopack starts the app with hook arguments during install and update and expects it to exit
    // before a window opens.
    velopack::VelopackApp::build().run();

    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        // WebKitGTK's DMA-BUF renderer shows blank windows on some Wayland and NVIDIA setups.
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    if let Err(error) = run() {
        eprintln!("{error}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Mnemo Bridge")
            .set_description(format!("Mnemo Bridge could not start. Restart your computer and try again.\n\n{error}"))
            .show();
        std::process::exit(1);
    }
}

fn run() -> tauri::Result<()> {
    let app = tauri::Builder::default()
        .manage(runs::Runs::default())
        .manage(updates::Updates::default())
        .on_window_event(window::on_event)
        .invoke_handler(tauri::generate_handler![
            commands::app_state,
            commands::remember_token,
            commands::open_url,
            commands::pick_output,
            commands::unused_output,
            commands::pick_package,
            commands::inspect_package,
            commands::reveal,
            content::list_content,
            runs::export_from_notion,
            runs::create_in_notion,
            runs::stop_run,
            updates::check_for_update,
            updates::install_update,
            window::page_ready,
            window::window_action,
        ])
        .build(tauri::generate_context!())?;
    // Opened here and not in Tauri's setup hook, which panics when it fails.
    window::open(&app)?;
    app.run(|_, _| {});
    Ok(())
}

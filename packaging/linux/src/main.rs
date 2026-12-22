//! Starts the app beside this file, which is packaged as `MnemoBridge-app` on Linux.
//!
//! The app links the system's WebKitGTK, and without it the system stops the app before any of its
//! code runs. This starter needs no libraries, so it can say what to install.

#[cfg(target_os = "linux")]
fn main() {
    use std::os::unix::process::CommandExt;
    use std::process::{exit, Command};

    if let Some(message) = linux::missing_library() {
        linux::show(&message);
        exit(1);
    }
    let app = std::env::current_exe().unwrap_or_default().with_file_name("MnemoBridge-app");
    let error = Command::new(&app).args(std::env::args_os().skip(1)).exec();
    linux::show(&format!("Mnemo Bridge could not start: {error}"));
    exit(1);
}

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::process::Command;

    const RTLD_LAZY: c_int = 1;

    extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    }

    const LIBRARIES: [(&CStr, &str, &str); 2] = [
        (c"libgtk-3.so.0", "GTK 3", "libgtk-3-0"),
        (c"libwebkit2gtk-4.1.so.0", "WebKitGTK 4.1", "libwebkit2gtk-4.1-0"),
    ];

    pub fn missing_library() -> Option<String> {
        // SAFETY: the names are nul-terminated, and these libraries are safe to load on the main thread.
        let missing = |name: &CStr| unsafe { dlopen(name.as_ptr(), RTLD_LAZY) }.is_null();
        let (_, name, package) = LIBRARIES.into_iter().find(|(library, ..)| missing(library))?;
        Some(format!(
            "Mnemo Bridge needs {name}, which isn't installed.\n\nOn Ubuntu and Debian:\nsudo apt install {package}\n\nOther distributions have it under a similar name."
        ))
    }

    /// Uses whichever dialog tool the desktop has, and always writes to the terminal.
    pub fn show(message: &str) {
        eprintln!("{message}");
        let dialogs: [(&str, &[&str]); 3] = [
            ("zenity", &["--error", "--no-markup", "--title=Mnemo Bridge", "--text"]),
            ("kdialog", &["--title", "Mnemo Bridge", "--error"]),
            ("xmessage", &["-center"]),
        ];
        for (tool, args) in dialogs {
            if Command::new(tool).args(args).arg(message).status().is_ok_and(|status| status.success()) {
                return;
            }
        }
    }
}

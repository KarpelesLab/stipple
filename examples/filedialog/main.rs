//! Exercises Stipple's native file dialogs (`stipple::platform::dialog`): the
//! xdg-desktop-portal `FileChooser` on Linux (over the hand-written D-Bus
//! client: no GTK/Qt, no `zbus`/`dbus` crate), `IFileOpenDialog` /
//! `IFileSaveDialog` on Windows, `NSOpenPanel` / `NSSavePanel` on macOS.
//!
//! ```text
//! filedialog [open|many|save|folder] [--window]
//! filedialog serve                 (Linux: the mock portal)
//! ```
//!
//! - `many`: choose several videos. With `--window`, use the asynchronous
//!   picker so timers and redraws continue while it is open.
//! - `open` (the default), `save`, `folder`: open that dialog and print
//!   `PICKED: <path>`, or `NONE: ...` (and exit 1) when nothing was chosen.
//!   `save` then writes [`SAVED`] to the path and prints `WROTE: <n> bytes`;
//!   `folder` picks through `pick_folder_then` and prints `ENTRY: <name>`
//!   for each thing in the folder (its [`Folder`] listing).
//! - `--window`: open a small window first and the dialog from its event
//!   loop once it runs, as an app's button would (modal to the window), then
//!   print the same lines and exit. CI drives these dialogs from outside on
//!   Windows (UI Automation) and macOS (the AX API).
//! - `serve` (Linux): run the built-in mock portal, so CI can check the
//!   whole round trip inside a private `dbus-run-session` with no real portal
//!   backend: own `org.freedesktop.portal.Desktop`, answer one `OpenFile`
//!   with a request handle, then emit the `Response` signal carrying a
//!   canned `file://` URI.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use stipple::platform::dialog::{self, FileDialog, Folder};
use stipple::prelude::*;

/// What `save` writes to the path the dialog returned.
const SAVED: &str = "Saved by stipple's filedialog example.\n";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "open".into());
    #[cfg(target_os = "linux")]
    if mode == "serve" {
        // The path the mock portal "returns" to whoever opens a file.
        match stipple::platform::a11y::run_mock_file_portal("file:///tmp/stipple-pick.txt") {
            Ok(()) => println!("mock portal served one request"),
            Err(e) => {
                eprintln!("mock portal error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--window") {
        in_window(mode);
    } else if mode == "many" {
        for path in dialog::open_files(&videos()) {
            report(&mode, Some(path));
        }
    } else if !report(&mode, pick(&mode)) {
        std::process::exit(1);
    }
}

fn videos() -> FileDialog {
    FileDialog::new()
        .title("Choose videos")
        .accept("video/*,.mkv")
}

/// Open the dialog `mode` names.
fn pick(mode: &str) -> Option<PathBuf> {
    match mode {
        "save" => dialog::save_file(&FileDialog::new().title("Save a file")),
        "folder" => {
            // On the desktops the callback runs before pick_folder_then
            // returns.
            let picked = Rc::new(RefCell::new(None));
            let slot = picked.clone();
            dialog::pick_folder_then(&FileDialog::new().title("Pick a folder"), move |f| {
                *slot.borrow_mut() = f.and_then(|f| f.path().map(PathBuf::from));
            });
            picked.take()
        }
        _ => dialog::open_file(&FileDialog::new().title("Pick a file")),
    }
}

/// Print what the dialog returned (and, for `save`, write the file there;
/// for `folder`, list what's in it); whether something was chosen.
fn report(mode: &str, picked: Option<PathBuf>) -> bool {
    let Some(path) = picked else {
        println!("NONE: no file chosen (cancelled, or no dialog here)");
        return false;
    };
    println!("PICKED: {}", path.display());
    if mode == "save" {
        match std::fs::write(&path, SAVED) {
            Ok(()) => println!("WROTE: {} bytes", SAVED.len()),
            Err(e) => println!("WRITE FAILED: {e}"),
        }
    }
    if mode == "folder" {
        match Folder::new(&path).entries() {
            Ok(entries) => {
                for e in entries {
                    println!("ENTRY: {}", e.name);
                }
            }
            Err(e) => println!("LIST FAILED: {e}"),
        }
    }
    true
}

/// A window whose event loop opens the dialog once it runs, then exits.
fn in_window(mode: String) {
    let app = App::new((), |_: &(), cx: &mut Cx<()>| {
        column(vec![label(cx, "Opening a file dialog…")])
            .grow(1.0)
            .align(Align::Center, Align::Center)
    })
    .title("Stipple File Dialog")
    .logical_size(Size::new(420.0, 160.0));
    let handle = app.handle();
    app.handle()
        .after(Duration::from_millis(500), move |_: &mut ()| {
            println!("filedialog: window up, opening the {mode} dialog");
            if mode == "many" {
                let ui = std::thread::current().id();
                handle.after(Duration::from_millis(60), |_| println!("timer fired"));
                dialog::open_files_then(&videos(), move |paths| {
                    assert_eq!(ui, std::thread::current().id());
                    println!("selected {} files", paths.len());
                    for path in paths {
                        report(&mode, Some(path));
                    }
                    handle.exit();
                });
                println!("picker returned");
            } else {
                report(&mode, pick(&mode));
                handle.exit();
            }
        });
    app.run();
    println!("filedialog: event loop exited");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What CI checks the app printed and wrote rests on `report`.
    #[test]
    fn save_writes_the_file_and_open_and_none_do_not() {
        let path = std::env::temp_dir().join(format!(
            "stipple-filedialog-test-{}.txt",
            std::process::id()
        ));
        assert!(report("save", Some(path.clone())));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), SAVED);
        std::fs::remove_file(&path).unwrap();
        assert!(report("open", Some(path.clone())));
        assert!(!path.exists(), "open doesn't write");
        assert!(!report("save", None));
        assert!(!report("folder", None));
    }

    /// A folder is listed, not written to.
    #[test]
    fn folder_lists_and_writes_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "stipple-filedialog-test-dir-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("in-the-folder.txt"), "x").unwrap();
        assert!(report("folder", Some(dir.clone())));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

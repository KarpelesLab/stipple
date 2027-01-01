//! Native file dialogs, and message boxes (see [`message`] and
//! [`AppHandle::message`](crate::core::AppHandle::message)).
//!
//! A tiny platform-neutral surface — [`open_file`], [`save_file`],
//! [`pick_folder`] — backed by each OS's own dialog so apps get the system file
//! picker (with its bookmarks, permissions, and look) rather than a drawn-in-app
//! imitation:
//!
//! - **Linux**: `org.freedesktop.portal.FileChooser` over D-Bus
//!   (`xdg-desktop-portal`), driven by the hand-written D-Bus client in `platform::a11y`.
//!   Works inside sandboxes and across desktops without linking GTK/Qt.
//! - **Windows**: the shell's `IFileOpenDialog` / `IFileSaveDialog` (COM, with
//!   hand-written vtables), `FOS_PICKFOLDERS` for folders. The dialog is modal
//!   to the thread's active window.
//! - **macOS**: `NSOpenPanel` / `NSSavePanel`, run with `runModal`. Call these
//!   from the main thread (the event handler runs there).
//! - **iOS, Android, the web**: no paths; these calls return `None`, as if
//!   the user cancelled. Use the contents-based calls below.
//!
//! All three return `None` when the user cancels (or no backend is available).
//! These calls block until the user dismisses the dialog.
//!
//! For several paths, use [`open_files`]. Use [`open_file_then`] or
//! [`open_files_then`] from a running app to keep the window responsive.
//!
//! ## Contents: the web and mobile
//!
//! A browser can't block for a dialog, and gives a page a file's contents, not
//! its path; iOS and Android pickers answer asynchronously too, with a
//! document the app may read rather than a path it owns. [`open_file_contents`],
//! [`save_file_contents`] and [`save_file_contents_then`] work there and
//! everywhere else, so an app that wants to run on the web or a phone uses
//! them:
//!
//! - [`open_file_contents`] reads the chosen file and passes its name and bytes
//!   to a callback. On the desktops the callback runs before the call returns.
//!   On the web, iOS and Android the call returns at once; the picker opens
//!   (an `<input type=file>`, a `UIDocumentPickerViewController`, the Storage
//!   Access Framework's `ACTION_OPEN_DOCUMENT`), and the callback runs later,
//!   from the event loop, once the file has been read (or with `None` if the
//!   picker was cancelled). Change the state from the callback through an
//!   [`AppHandle`](crate::core::AppHandle), whose update then re-renders.
//! - [`save_file_contents`] asks where to save and writes the bytes. On the web
//!   it downloads them as [`FileDialog::file_name`] instead. On iOS (an export
//!   picker) and Android (`ACTION_CREATE_DOCUMENT`) the bytes are written once
//!   the user has chosen; [`save_file_contents_then`] says whether they were.
//!
//! On the web, iOS and Android [`open_file`], [`save_file`] and
//! [`pick_folder`] return `None`.
//!
//! ## Folders
//!
//! [`pick_folder_then`] works on the desktops, iOS and Android: it hands the
//! callback a [`Folder`], whose files are listed, read and written by name
//! (a directory on the desktops and iOS, a document tree on Android, where
//! there's no path).
//!
//! [`open_file`]: crate::platform::dialog::open_file
//! [`save_file`]: crate::platform::dialog::save_file
//! [`pick_folder`]: crate::platform::dialog::pick_folder
//! [`open_file_contents`]: crate::platform::dialog::open_file_contents
//! [`save_file_contents`]: crate::platform::dialog::save_file_contents
//! [`FileDialog::file_name`]: crate::platform::dialog::FileDialog::file_name
//! [`pick_folder_then`]: crate::platform::dialog::pick_folder_then
//! [`Folder`]: crate::platform::dialog::Folder

use std::path::PathBuf;

mod folder;
mod message;
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod mobile;
#[cfg(target_os = "ios")]
#[allow(unsafe_code)]
pub(crate) mod picker_ios;
pub use folder::{Folder, FolderEntry};
pub(crate) use message::native_allowed;
pub use message::{
    MessageBox, MessageDone, MessageInput, MessageKind, MessageResponse, message,
    press_native_button,
};

pub(crate) fn set_event_loop_running(running: bool) {
    message::set_event_loop_running(running);
    #[cfg(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "macos",
        target_os = "windows"
    ))]
    paths::set_running(running);
}

/// How a file dialog should be presented.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct FileDialog {
    /// Window title for the dialog.
    pub title: String,
    /// The file name [`save_file_contents`] suggests: the download's name on
    /// the web, the document's on Android and the exported file's on iOS
    /// (where it's the name, as no field lets the user change it). The
    /// desktop dialogs don't pre-fill it yet.
    pub file_name: String,
    /// File types offered by the picker, as an `<input accept>` list
    /// (`".txt,.md"`, `"video/*,.mkv"`). Empty for any. The filter is a hint.
    /// Windows maps common MIME types to extensions. Android maps common
    /// extensions to MIME types. Apple platforms use uniform types.
    pub accept: String,
    /// Override whether [`open_files`] and [`open_files_then`] allow several
    /// files (default yes). Single-file calls always request one file.
    pub multiple: Option<bool>,
}

impl FileDialog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = name.into();
        self
    }

    /// Allow or restrict multiple selection for [`open_files`] and [`open_files_then`].
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = Some(multiple);
        self
    }

    pub fn accept(mut self, accept: impl Into<String>) -> Self {
        self.accept = accept.into();
        self
    }
}

/// A file's name (without its directory) and contents.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileContents {
    /// The file's name, without its directory.
    pub name: String,
    /// What the file holds.
    pub bytes: Vec<u8>,
}

/// Let the user choose a file, read it, and pass it to `done`, or `None` if
/// they cancelled (or it couldn't be read).
///
/// On the desktops `done` runs before this returns. On the web, iOS and
/// Android it runs later, from the event loop (see the
/// [module docs](self#contents-the-web-and-mobile)); call this from the UI
/// thread, in an input handler (a tap), or the browser won't open a picker.
pub fn open_file_contents(opts: &FileDialog, done: impl FnOnce(Option<FileContents>) + 'static) {
    #[cfg(target_arch = "wasm32")]
    {
        web::open(&opts.accept, Box::new(done));
    }
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let id = mobile::register(mobile::Done::Open(Box::new(done)));
        if !mobile_open(id, opts) {
            mobile::finish_open(id, None);
        }
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "ios", target_os = "android")))]
    {
        let contents = open_file(opts).and_then(|path| {
            let bytes = std::fs::read(&path).ok()?;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(FileContents { name, bytes })
        });
        done(contents);
    }
}

/// Ask where to save, then write `bytes` there. Returns whether they were
/// written. On the web this downloads `bytes` as
/// [`file_name`](FileDialog::file_name) (`"download"` if empty) and returns
/// `true`. On iOS and Android it returns whether the picker opened: the bytes
/// are written later, once the user has chosen where (see
/// [`save_file_contents_then`] to hear how that went).
pub fn save_file_contents(opts: &FileDialog, bytes: &[u8]) -> bool {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let id = mobile::register(mobile::Done::Save(Box::new(|_| {})));
        let shown = mobile_save(id, opts, bytes);
        if !shown {
            mobile::finish_save(id, false);
        }
        shown
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        save_now(opts, bytes)
    }
}

/// [`save_file_contents`], then `done` with whether the bytes were written:
/// `false` if the user cancelled or writing failed.
///
/// On the desktops and the web `done` runs before this returns (on the web
/// with `true`, once the download is handed to the browser). On iOS and
/// Android it runs later, from the event loop, once the user has chosen where
/// and the bytes are written; call this from the UI thread.
pub fn save_file_contents_then(opts: &FileDialog, bytes: &[u8], done: impl FnOnce(bool) + 'static) {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let id = mobile::register(mobile::Done::Save(Box::new(done)));
        if !mobile_save(id, opts, bytes) {
            mobile::finish_save(id, false);
        }
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        done(save_now(opts, bytes));
    }
}

/// Save `bytes` where the platform's blocking dialog says (or download them,
/// on the web).
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn save_now(opts: &FileDialog, bytes: &[u8]) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let name = if opts.file_name.is_empty() {
            "download"
        } else {
            &opts.file_name
        };
        crate::platform::backend::web::save_file(name, bytes);
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        save_file(opts).is_some_and(|path| std::fs::write(path, bytes).is_ok())
    }
}

/// Show the platform's document picker for request `id`; `false` if it
/// couldn't be shown.
#[cfg(target_os = "ios")]
fn mobile_open(id: u32, opts: &FileDialog) -> bool {
    picker_ios::open(id, &mobile::ios_content_types(&opts.accept))
}

#[cfg(target_os = "ios")]
fn mobile_save(id: u32, opts: &FileDialog, bytes: &[u8]) -> bool {
    picker_ios::export(id, &save_name(opts), bytes)
}

#[cfg(target_os = "android")]
fn mobile_open(id: u32, opts: &FileDialog) -> bool {
    crate::platform::backend::android::open_document(id, mobile::android_mime_types(&opts.accept))
}

#[cfg(target_os = "android")]
fn mobile_save(id: u32, opts: &FileDialog, bytes: &[u8]) -> bool {
    let name = save_name(opts);
    let mime = mobile::mime_for_name(&name);
    crate::platform::backend::android::create_document(id, name, mime, bytes.to_vec())
}

/// The name a mobile save suggests: [`FileDialog::file_name`], else
/// `"Untitled"`.
#[cfg(any(target_os = "ios", target_os = "android"))]
fn save_name(opts: &FileDialog) -> String {
    // A path separator would make the name a path.
    let name = opts.file_name.replace(['/', '\\', '\0'], "_");
    if name.trim().is_empty() {
        "Untitled".into()
    } else {
        name
    }
}

/// The web's pending pickers, by request id.
#[cfg(target_arch = "wasm32")]
mod web {
    use super::FileContents;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    type Done = Box<dyn FnOnce(Option<FileContents>)>;

    thread_local! {
        static PENDING: RefCell<HashMap<u32, Done>> = RefCell::new(HashMap::new());
        static NEXT: Cell<u32> = const { Cell::new(1) };
    }

    pub(super) fn open(accept: &str, done: Done) {
        let id = NEXT.with(|n| n.replace(n.get().wrapping_add(1)));
        PENDING.with(|p| p.borrow_mut().insert(id, done));
        crate::platform::backend::web::open_file(id, accept);
    }

    pub(crate) fn picked(id: u32, file: Option<(String, Vec<u8>)>) {
        if let Some(done) = PENDING.with(|p| p.borrow_mut().remove(&id)) {
            done(file.map(|(name, bytes)| FileContents { name, bytes }));
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) use web::picked as web_picked;

/// Prompt the user to choose an existing file to open.
pub fn open_file(opts: &FileDialog) -> Option<PathBuf> {
    choose(opts, Op::Open, false).into_iter().next()
}

/// Choose one or more files on a desktop. Returns their paths in dialog
/// order, or an empty vector on cancellation or platforms without paths.
/// No file contents are read. See [`open_files_then`] for a running app.
pub fn open_files(opts: &FileDialog) -> Vec<PathBuf> {
    choose(opts, Op::Open, opts.multiple.unwrap_or(true))
}

/// Like [`open_file`], delivering the result on the UI thread.
/// See [`open_files_then`] for timing and platform support.
pub fn open_file_then(opts: &FileDialog, done: impl FnOnce(Option<PathBuf>) + 'static) {
    open_then(opts, false, move |paths| done(paths.into_iter().next()));
}

/// Open a desktop file picker without blocking the app. Call on the UI
/// thread from a running [`App`](crate::App). The event loop delivers
/// `done` once with the selected paths, or an empty vector on cancellation.
/// Closing the app while a pick is pending also counts as cancellation.
/// Outside the app loop this falls back to a blocking pick. On mobile and
/// the web it returns no paths. Use [`open_file_contents`] there.
///
/// ```no_run
/// use stipple::platform::dialog::{self, FileDialog};
/// let opts = FileDialog::new().title("Choose videos").accept("video/*,.mkv");
/// dialog::open_files_then(&opts, |paths| {
///     for path in paths { println!("{}", path.display()); }
/// });
/// ```
pub fn open_files_then(opts: &FileDialog, done: impl FnOnce(Vec<PathBuf>) + 'static) {
    open_then(opts, opts.multiple.unwrap_or(true), done);
}

fn open_then(opts: &FileDialog, multiple: bool, done: impl FnOnce(Vec<PathBuf>) + 'static) {
    #[cfg(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "macos",
        target_os = "windows"
    ))]
    if paths::RUNNING.get() {
        paths::start(opts, multiple, done);
        return;
    }
    done(choose(opts, Op::Open, multiple));
}

/// Prompt the user to choose a destination to save a file.
pub fn save_file(opts: &FileDialog) -> Option<PathBuf> {
    choose(opts, Op::Save, false).into_iter().next()
}

/// Prompt the user to choose a directory.
pub fn pick_folder(opts: &FileDialog) -> Option<PathBuf> {
    choose(opts, Op::Folder, false).into_iter().next()
}

fn choose(opts: &FileDialog, op: Op, multiple: bool) -> Vec<PathBuf> {
    #[cfg(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "macos",
        target_os = "windows"
    ))]
    {
        backend::file_chooser(&paths::Request::new(opts, op, multiple))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "macos",
        target_os = "windows"
    )))]
    {
        let _ = (opts, op, multiple);
        Vec::new()
    }
}

/// Let the user choose a folder, and pass it to `done` (or `None` if they
/// cancelled): a [`Folder`], whose files the app then lists, reads and
/// writes by name, the same way on every platform.
///
/// On the desktops this is [`pick_folder`], and `done` runs before this
/// returns. On iOS (`UIDocumentPickerViewController` for `public.folder`,
/// the picked URL accessed as a security-scoped resource) and Android (the
/// Storage Access Framework's `ACTION_OPEN_DOCUMENT_TREE`, the folder a
/// document tree with no path) the picker opens and `done` runs later,
/// from the event loop; call this from the UI thread. The web has no
/// folder picker here: `done` gets `None`.
pub fn pick_folder_then(opts: &FileDialog, done: impl FnOnce(Option<Folder>) + 'static) {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let _ = opts;
        let id = mobile::register(mobile::Done::Folder(Box::new(done)));
        #[cfg(target_os = "ios")]
        let shown = picker_ios::open_folder(id);
        #[cfg(target_os = "android")]
        let shown = crate::platform::backend::android::open_document_tree(id);
        if !shown {
            mobile::finish_folder(id, None);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = opts;
        done(None);
    }
    #[cfg(not(any(target_os = "ios", target_os = "android", target_arch = "wasm32")))]
    {
        done(pick_folder(opts).map(Folder::new));
    }
}

/// Let the user pick a color in the platform's color dialog, starting from
/// `initial`; `None` if they cancelled or there's no dialog. Blocks until the
/// dialog closes, like [`open_file`].
///
/// Only Windows has one (`ChooseColorW`, which keeps `initial`'s alpha);
/// elsewhere this returns `None` at once: use the drawn
/// [`color_picker`](crate::widgets::color_picker) or
/// [`color_button`](crate::widgets::color_button), which work everywhere.
/// (macOS's `NSColorPanel` is a floating panel rather than a dialog, and the
/// desktop portal only picks a color off the screen.)
pub fn pick_color(initial: crate::render::Color) -> Option<crate::render::Color> {
    #[cfg(target_os = "windows")]
    {
        backend::pick_color(initial)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = initial;
        None
    }
}

/// Which dialog flavour to present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Open,
    Save,
    Folder,
}

#[cfg(any(
    target_os = "linux",
    target_os = "fullrust",
    target_os = "macos",
    target_os = "windows"
))]
mod paths;

pub(crate) fn on_event(_window: &dyn crate::platform::Window, _event: &crate::platform::Event) {
    #[cfg(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "macos",
        target_os = "windows"
    ))]
    paths::on_event(_window, _event);
}

#[cfg(any(target_os = "linux", target_os = "fullrust"))]
mod backend {
    use super::{Op, PathBuf, paths::Request};

    pub(super) fn file_chooser(request: &Request) -> Vec<PathBuf> {
        let member = if request.op == Op::Save {
            "SaveFile"
        } else {
            "OpenFile"
        };
        crate::platform::a11y::DBus::connect_session()
            .and_then(|mut bus| {
                bus.portal_paths(
                    member,
                    &request.title,
                    &request.parent,
                    request.op == Op::Folder,
                    request.multiple,
                    &request.accept,
                )
            })
            .unwrap_or_default()
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
#[path = "windows.rs"]
mod backend;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[path = "macos.rs"]
mod backend;

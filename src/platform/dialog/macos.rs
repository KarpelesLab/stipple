//! macOS file dialogs: `NSOpenPanel` / `NSSavePanel`, modal or attached to the active window.

use super::{Op, PathBuf, mobile::ContentType, paths::Request};
use crate::platform::native::objc::{
    Id, class, load_framework, msg, nsstring, once_block, with_pool,
};
use std::ffi::{CStr, OsStr, c_char};
use std::os::unix::ffi::OsStrExt;

/// `NSModalResponseOK`.
const MODAL_RESPONSE_OK: isize = 1;

/// An `NSURL`'s path, from its `fileSystemRepresentation` (the exact bytes the
/// file system uses, rather than a display string).
unsafe fn url_path(url: Id) -> Option<PathBuf> {
    if url.is_null() {
        return None;
    }
    let p = unsafe { msg!(url, "fileSystemRepresentation", () -> *const c_char) };
    if p.is_null() {
        return None;
    }
    let bytes = unsafe { CStr::from_ptr(p) }.to_bytes();
    Some(PathBuf::from(OsStr::from_bytes(bytes)))
}

/// The caller holds an autorelease pool until the panel has been presented.
unsafe fn make_panel(request: &Request) -> Id {
    let op = request.op;
    unsafe {
        // Panels need the shared application; this is a no-op once it exists.
        let _ = msg!(class("NSApplication"), "sharedApplication", () -> Id);
        let panel = match op {
            Op::Save => msg!(class("NSSavePanel"), "savePanel", () -> Id),
            Op::Open | Op::Folder => msg!(class("NSOpenPanel"), "openPanel", () -> Id),
        };
        if panel.is_null() {
            return panel;
        }

        // Modern macOS doesn't draw panel titles, so show it as the message too.
        let text = nsstring(&request.title);
        msg!(panel, "setTitle:", (text: Id) -> ());
        msg!(panel, "setMessage:", (text: Id) -> ());
        let yes = true;
        msg!(panel, "setCanCreateDirectories:", (yes: bool) -> ());
        if op != Op::Save {
            let files = op == Op::Open;
            let dirs = op == Op::Folder;
            let multiple = request.multiple;
            msg!(panel, "setCanChooseFiles:", (files: bool) -> ());
            msg!(panel, "setCanChooseDirectories:", (dirs: bool) -> ());
            msg!(panel, "setAllowsMultipleSelection:", (multiple: bool) -> ());
        }

        if !request.accept.is_empty() && !load_framework("UniformTypeIdentifiers").is_null() {
            let ut = class("UTType");
            let array = msg!(class("NSMutableArray"), "array", () -> Id);
            for item in super::mobile::ios_content_types(&request.accept) {
                let ty = match item {
                    ContentType::Identifier(s) => {
                        let name = nsstring(&s);
                        msg!(ut, "typeWithIdentifier:", (name: Id) -> Id)
                    }
                    ContentType::Extension(e) => {
                        let ext = nsstring(&e);
                        msg!(ut, "typeWithFilenameExtension:", (ext: Id) -> Id)
                    }
                    ContentType::Mime(m) => {
                        let mime = nsstring(&m);
                        msg!(ut, "typeWithMIMEType:", (mime: Id) -> Id)
                    }
                };
                if !ty.is_null() {
                    msg!(array, "addObject:", (ty: Id) -> ());
                }
            }
            if msg!(array, "count", () -> usize) != 0 {
                msg!(panel, "setAllowedContentTypes:", (array: Id) -> ());
            }
        }
        panel
    }
}

unsafe fn results(panel: Id, op: Op, response: isize) -> Vec<PathBuf> {
    if response != MODAL_RESPONSE_OK {
        return Vec::new();
    }
    unsafe {
        if op == Op::Save {
            return url_path(msg!(panel, "URL", () -> Id)).into_iter().collect();
        }
        let urls = msg!(panel, "URLs", () -> Id);
        (0..msg!(urls, "count", () -> usize))
            .filter_map(|i| url_path(msg!(urls, "objectAtIndex:", (i: usize) -> Id)))
            .collect()
    }
}

pub(super) fn file_chooser(request: &Request) -> Vec<PathBuf> {
    with_pool(|| unsafe {
        let panel = make_panel(request);
        if panel.is_null() {
            return Vec::new();
        }
        let response = msg!(panel, "runModal", () -> isize);
        results(panel, request.op, response)
    })
}

pub(super) fn begin(request: &Request, done: impl FnOnce(Vec<PathBuf>) + Send + 'static) {
    with_pool(|| unsafe {
        let panel = make_panel(request);
        if panel.is_null() {
            done(Vec::new());
            return;
        }
        let app = msg!(class("NSApplication"), "sharedApplication", () -> Id);
        let window = msg!(app, "keyWindow", () -> Id);
        // AppKit delivers the completion on the main thread. Hold the
        // panel across the autorelease pool until its URLs have been read.
        let held = msg!(panel, "retain", () -> Id) as usize;
        let block = once_block(move |response: isize| {
            let panel = held as Id;
            let paths = results(panel, Op::Open, response);
            msg!(panel, "release", () -> ());
            done(paths);
        });
        if window.is_null() {
            msg!(panel, "beginWithCompletionHandler:", (block: Id) -> ());
        } else {
            msg!(panel, "beginSheetModalForWindow:completionHandler:", (window: Id, block: Id) -> ());
        }
    });
}

//! Keep path-picking callbacks on the UI thread. Workers only receive the
//! request and send paths back, so handlers can capture UI-only state.
use super::{FileDialog, Op, PathBuf, backend};
use crate::platform::{Event, Window};
use std::{cell::RefCell, sync::mpsc};

pub(super) struct Request {
    pub op: Op,
    pub title: String,
    pub multiple: bool,
    pub accept: String,
    #[cfg(any(target_os = "linux", target_os = "fullrust"))]
    pub parent: String,
    #[cfg(target_os = "windows")]
    pub parent: isize,
}

impl Request {
    pub fn new(opts: &FileDialog, op: Op, multiple: bool) -> Self {
        let title = if opts.title.is_empty() {
            match op {
                Op::Open if multiple => "Open Files",
                Op::Open => "Open File",
                Op::Save => "Save File",
                Op::Folder => "Select Folder",
            }
            .to_owned()
        } else {
            opts.title.clone()
        };
        Self {
            op,
            title,
            multiple,
            accept: if op == Op::Folder {
                String::new()
            } else {
                opts.accept.clone()
            },
            #[cfg(any(target_os = "linux", target_os = "fullrust"))]
            parent: PARENT.with_borrow(Clone::clone),
            #[cfg(target_os = "windows")]
            parent: backend::active_window(),
        }
    }
}

type Paths = Vec<PathBuf>;
type Pending = (mpsc::Receiver<Paths>, Box<dyn FnOnce(Paths)>);
thread_local! {
    pub(super) static RUNNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
    #[cfg(any(target_os = "linux", target_os = "fullrust"))]
    static PARENT: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) fn set_running(running: bool) {
    RUNNING.set(running);
    if !running {
        // A worker may outlive this app. Never deliver its result to a new loop.
        #[cfg(any(target_os = "linux", target_os = "fullrust"))]
        PARENT.with_borrow_mut(String::clear);
        let pending = PENDING.with_borrow_mut(std::mem::take);
        for (_, done) in pending {
            done(Vec::new());
        }
    }
}

pub(super) fn start(opts: &FileDialog, multiple: bool, done: impl FnOnce(Paths) + 'static) {
    let request = Request::new(opts, Op::Open, multiple);
    let (tx, rx) = mpsc::channel();
    PENDING.with_borrow_mut(|p| p.push((rx, Box::new(done))));
    let finish = move |paths| {
        let _ = tx.send(paths);
        crate::platform::wake::wake();
    };
    #[cfg(target_os = "macos")]
    backend::begin(&request, finish);
    #[cfg(not(target_os = "macos"))]
    if std::thread::Builder::new()
        .name("file-picker".into())
        .spawn(move || finish(backend::file_chooser(&request)))
        .is_err()
    {
        // The disconnected receiver is completed as cancellation.
        crate::platform::wake::wake();
    }
}

pub(super) fn on_event(_window: &dyn Window, event: &Event) {
    #[cfg(any(target_os = "linux", target_os = "fullrust"))]
    PARENT.with_borrow_mut(|parent| {
        let id = _window.portal_parent();
        if parent != id {
            id.clone_into(parent);
        }
    });
    if matches!(event, Event::Wake) {
        drain();
    }
}

fn drain() {
    // A callback can open another picker.
    let pending = PENDING.with_borrow_mut(std::mem::take);
    for (rx, done) in pending {
        match rx.try_recv() {
            Ok(paths) => done(paths),
            Err(mpsc::TryRecvError::Disconnected) => done(Vec::new()),
            Err(mpsc::TryRecvError::Empty) => PENDING.with_borrow_mut(|p| p.push((rx, done))),
        }
    }
}

#[test]
fn the_last_window_cancels_pending_picks_once() {
    use std::{cell::Cell, rc::Rc};
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    set_running(true);
    let (tx, rx) = mpsc::channel();
    PENDING.with_borrow_mut(|p| {
        p.push((
            rx,
            Box::new(move |paths| {
                assert!(paths.is_empty());
                count.set(count.get() + 1);
            }),
        ))
    });
    set_running(false);
    assert!(!RUNNING.get());
    assert!(tx.send(vec![PathBuf::from("late")]).is_err());
    drain();
    assert_eq!(calls.get(), 1);
}

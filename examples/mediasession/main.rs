//! Media session: a pretend player in the system's media controls (GNOME's
//! and KDE's media widgets and `playerctl` through MPRIS, Windows' volume
//! flyout, macOS's Control Center, Android's notification shade and lock
//! screen, the browser's media hub), with a title, an artist, an album,
//! artwork and a position
//! that moves along while it "plays". It plays no sound: the controls show
//! what the app says. The media keys, a headset's buttons and the
//! controls' own buttons come back as commands (`App::on_media_command`),
//! each of which the window lists and prints.
//!
//! ```sh
//! cargo run --example mediasession
//! # Quit by itself after 60 seconds (what CI's checks run); with --drop 40,
//! # drop the session 40 seconds in, which takes the app out of the controls.
//! cargo run --example mediasession -- --seconds 60 --drop 40
//! # The platform's side of it on stderr.
//! STIPPLE_DEBUG_MEDIA=1 cargo run --example mediasession
//! ```
//!
//! Each line it prints starts with `mediasession:`: `session started`,
//! `track <n> <title>`, `command <MediaCommand>`, `playing at <secs>` or
//! `paused at <secs>`, `session dropped`, `done`. With `--play` it starts
//! playing at once.
//!
//! On Android it's the `mediasession_android` example (`android.rs`), which
//! takes its flags from a system property (see there).

use std::sync::Arc;
use std::time::Duration;
use stipple::platform::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
use stipple::prelude::*;
use stipple::render::Pixmap;

/// A track of the pretend album.
struct Track {
    title: &'static str,
    artist: &'static str,
    album: &'static str,
    seconds: u64,
    /// The artwork's colors, top and bottom.
    colors: ([u8; 3], [u8; 3]),
}

const TRACKS: [Track; 3] = [
    Track {
        title: "Stipple Overture",
        artist: "The Example Ensemble",
        album: "Pretend Music",
        seconds: 228,
        colors: ([0x3b, 0x82, 0xf6], [0x1e, 0x1b, 0x4b]),
    },
    Track {
        title: "Second Movement",
        artist: "The Example Ensemble",
        album: "Pretend Music",
        seconds: 95,
        colors: ([0xf5, 0x9e, 0x0b], [0x7c, 0x2d, 0x12]),
    },
    Track {
        title: "Finale (Live)",
        artist: "The Example Ensemble",
        album: "Pretend Music",
        seconds: 301,
        colors: ([0x10, 0xb9, 0x81], [0x06, 0x4e, 0x3b]),
    },
];

/// How far the skip buttons go.
const SKIP: Duration = Duration::from_secs(10);

struct Player {
    session: Option<MediaSession>,
    /// Each track's artwork, made once (images compare by identity).
    artwork: Vec<Arc<Pixmap>>,
    track: usize,
    playing: bool,
    position: Duration,
    /// What was heard, newest first.
    log: Vec<String>,
}

impl Player {
    fn new(session: Option<MediaSession>) -> Player {
        let player = Player {
            session,
            artwork: TRACKS.iter().map(|t| Arc::new(artwork(t))).collect(),
            track: 0,
            playing: false,
            position: Duration::ZERO,
            log: Vec::new(),
        };
        if let Some(session) = &player.session {
            session.set_commands(&[
                MediaCommand::Play,
                MediaCommand::Pause,
                MediaCommand::Toggle,
                MediaCommand::Stop,
                MediaCommand::Next,
                MediaCommand::Previous,
                MediaCommand::SeekTo(Duration::ZERO),
                MediaCommand::SeekForward(SKIP),
                MediaCommand::SeekBackward(SKIP),
            ]);
        }
        player.show_track();
        player
    }

    fn duration(&self) -> Duration {
        Duration::from_secs(TRACKS[self.track].seconds)
    }

    /// Tell the controls what plays now.
    fn show_track(&self) {
        let t = &TRACKS[self.track];
        println!("mediasession: track {} {}", self.track + 1, t.title);
        if let Some(session) = &self.session {
            session.set_metadata(
                MediaMetadata::new(t.title)
                    .artist(t.artist)
                    .album(t.album)
                    .artwork(self.artwork[self.track].clone())
                    .duration(self.duration()),
            );
        }
        self.show_playback();
    }

    /// Tell the controls whether it plays, and where.
    fn show_playback(&self) {
        let secs = self.position.as_secs_f64();
        let state = if self.playing {
            println!("mediasession: playing at {secs:.1}");
            PlaybackState::Playing
        } else {
            println!("mediasession: paused at {secs:.1}");
            PlaybackState::Paused
        };
        if let Some(session) = &self.session {
            session.set_playback(state, self.position, 1.0);
        }
    }

    fn go_to(&mut self, track: usize) {
        self.track = track % TRACKS.len();
        self.position = Duration::ZERO;
        self.show_track();
    }

    /// Act on `command`, from the controls (`from` says where).
    fn command(&mut self, command: MediaCommand, from: &str) {
        println!("mediasession: command {command:?}");
        self.log.insert(0, format!("{command:?} ({from})"));
        self.log.truncate(10);
        match command {
            MediaCommand::Play => self.playing = true,
            MediaCommand::Pause => self.playing = false,
            MediaCommand::Toggle => self.playing = !self.playing,
            MediaCommand::Stop => {
                self.playing = false;
                self.position = Duration::ZERO;
            }
            MediaCommand::Next => return self.go_to(self.track + 1),
            MediaCommand::Previous => {
                // Back to the start, or to the track before from its start.
                if self.position < Duration::from_secs(3) {
                    return self.go_to(self.track + TRACKS.len() - 1);
                }
                self.position = Duration::ZERO;
            }
            MediaCommand::SeekTo(at) => self.position = at.min(self.duration()),
            MediaCommand::SeekForward(by) => {
                self.position = (self.position + by).min(self.duration())
            }
            MediaCommand::SeekBackward(by) => self.position = self.position.saturating_sub(by),
            _ => {}
        }
        self.show_playback();
    }

    /// A second went by: move along while playing, to the next track at the
    /// end of this one.
    fn tick(&mut self) {
        if !self.playing {
            return;
        }
        self.position += Duration::from_secs(1);
        if self.position >= self.duration() {
            self.go_to(self.track + 1);
        }
    }
}

/// A track's cover: a vertical gradient between its two colors with a
/// lighter disc in the middle.
fn artwork(track: &Track) -> Pixmap {
    let n = 256u32;
    let (top, bottom) = track.colors;
    let mut data = Vec::with_capacity((n * n * 4) as usize);
    let c = (n as f64 - 1.0) / 2.0;
    for y in 0..n {
        let t = y as f64 / (n - 1) as f64;
        for x in 0..n {
            let d = ((x as f64 - c).powi(2) + (y as f64 - c).powi(2)).sqrt();
            let disc = if d < n as f64 * 0.3 { 0.35 } else { 0.0 };
            for i in 0..3 {
                let v = top[i] as f64 * (1.0 - t) + bottom[i] as f64 * t;
                data.push((v + (255.0 - v) * disc) as u8);
            }
            data.push(255);
        }
    }
    Pixmap::from_rgba8(stipple::geometry::PhysicalSize::new(n, n), data)
}

fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

fn view(p: &Player, cx: &mut Cx<Player>) -> Element {
    let theme = *cx.theme();
    let t = &TRACKS[p.track];
    let controls = row(vec![
        button(cx, "Previous").on_tap(cx, |s| s.command(MediaCommand::Previous, "button")),
        button(cx, format!("-{}s", SKIP.as_secs())).on_tap(cx, |s| {
            s.command(MediaCommand::SeekBackward(SKIP), "button")
        }),
        button(cx, if p.playing { "Pause" } else { "Play" })
            .on_tap(cx, |s| s.command(MediaCommand::Toggle, "button")),
        button(cx, format!("+{}s", SKIP.as_secs()))
            .on_tap(cx, |s| s.command(MediaCommand::SeekForward(SKIP), "button")),
        button(cx, "Next").on_tap(cx, |s| s.command(MediaCommand::Next, "button")),
    ])
    .gap(theme.spacing.sm);
    let mut children = vec![
        heading(cx, "Now playing"),
        image(&p.artwork[p.track]).width(160.0).height(160.0),
        label(cx, t.title),
        label(cx, format!("{} · {}", t.artist, t.album)),
        label(
            cx,
            format!(
                "{} / {}{}",
                clock(p.position),
                clock(p.duration()),
                if p.playing { "  (playing)" } else { "" }
            ),
        ),
        controls,
        label(
            cx,
            if p.session.is_some() {
                "In the system's media controls: try the media keys."
            } else {
                "No media controls on this platform."
            },
        ),
        label(cx, "Commands heard:"),
    ];
    if p.log.is_empty() {
        children.push(label(cx, "(none yet)"));
    }
    for line in &p.log {
        children.push(label(cx, line.clone()));
    }
    column(children)
        .gap(theme.spacing.sm)
        .padding(Insets::uniform(theme.spacing.lg))
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let args: Vec<String> = std::env::args().collect();
    #[cfg(target_arch = "wasm32")]
    let args: Vec<String> = Vec::new();
    run(args);
}

/// The player, with the command line's flags in `args`.
pub fn run(args: Vec<String>) {
    let session = match MediaSession::new() {
        Ok(session) => {
            println!("mediasession: session started");
            Some(session)
        }
        Err(e) => {
            println!("mediasession: no media controls: {e}");
            None
        }
    };
    let mut player = Player::new(session);
    if args.iter().any(|a| a == "--play") {
        player.playing = true;
        player.show_playback();
    }
    let number = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u64>().ok())
    };
    let app = App::new(player, view)
        .on_media_command(|p, command| p.command(command, "media controls"))
        .title("Stipple media session")
        .logical_size(Size::new(460.0, 640.0));
    let handle = app.handle();
    handle.every(Duration::from_secs(1), Player::tick);
    if let Some(secs) = number("--drop") {
        handle.after(Duration::from_secs(secs), |p| {
            p.session = None;
            println!("mediasession: session dropped");
        });
    }
    if let Some(secs) = number("--seconds") {
        let exit = handle.clone();
        handle.after(Duration::from_secs(secs), move |p| {
            // Out of the controls before going.
            p.session = None;
            println!("mediasession: done");
            exit.exit();
        });
    }
    app.run();
}

// In the browser, `web.rs` builds this file as a library and the page
// runs `main`'s app (on the web, `App::run` hands it to the page).
stipple::web_app!(main);

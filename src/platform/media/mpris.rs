//! Linux: the session as an MPRIS player (`org.mpris.MediaPlayer2`), served
//! by hand over the session bus, as the tray icon is.
//!
//! The first [`apply`] starts a thread that owns a session-bus connection:
//! it claims `org.mpris.MediaPlayer2.<app>` (`.instance<pid>` after it when
//! another instance holds the name), and answers calls on
//! `/org/mpris/MediaPlayer2`: the `org.mpris.MediaPlayer2` and
//! `….Player` interfaces' properties and methods. GNOME's and KDE's media
//! widgets, `playerctl` and the desktops' media-key daemons find players by
//! that name. Later changes update the shared model and poke the thread
//! through a socket pair; it tells the bus with `PropertiesChanged` (and
//! `Seeked` when the position jumps). Method calls (`PlayPause`, `Next`,
//! `Seek`, `SetPosition`…) are [`post`](super::post)ed to the event loop as
//! [`MediaCommand`]s. Ending the session closes the connection, which takes
//! the name, and the player, off the bus.
//!
//! The artwork goes to a PNG file under `$XDG_RUNTIME_DIR` (the temporary
//! directory without one), named anew for each picture so that a shell
//! caching by URL shows the new one, and given as its `file://` URL in
//! `mpris:artUrl`.
//!
//! `STIPPLE_DEBUG_MEDIA=1` logs what the service does on stderr.

use super::{Changed, MediaCommand, PlaybackState, SessionState};
use crate::platform::a11y::{DBus, Message, align_to, read_string};
use crate::platform::shell::linux::W;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPS: &str = "org.freedesktop.DBus.Properties";
/// Each title's `mpris:trackid` is this and a number.
const TRACK_PREFIX: &str = "/org/stipple/MediaSession/Track";

/// What changed, as the bits of a poke.
const POKE_METADATA: u8 = 1;
const POKE_PLAYBACK: u8 = 2;
const POKE_COMMANDS: u8 = 4;
const POKE_SEEKED: u8 = 8;

pub(super) fn debug(args: std::fmt::Arguments) {
    if std::env::var_os("STIPPLE_DEBUG_MEDIA").is_some() {
        eprintln!("stipple media: {args}");
    }
}

/// What the bus is shown, shared with the service thread.
#[derive(Debug, Default)]
struct Model {
    state: SessionState,
    /// The artwork's file, if there is one.
    art: Option<PathBuf>,
    /// The title's number, for its `mpris:trackid`.
    track: u64,
    /// The app's name and its desktop entry, as the root interface says.
    identity: String,
    desktop_entry: Option<String>,
}

impl Model {
    fn track_id(&self) -> String {
        format!("{TRACK_PREFIX}{}", self.track)
    }
}

struct Service {
    model: Arc<Mutex<Model>>,
    /// Writing a byte tells the thread what changed; dropping it ends the
    /// thread, which closes the connection.
    poke: UnixStream,
}

static SERVICE: Mutex<Option<Service>> = Mutex::new(None);

/// Hand the session to the bus (`None`: take the player off it).
pub(super) fn apply(state: Option<&SessionState>, changed: Changed) -> bool {
    let mut service = SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = state else {
        if let Some(s) = service.take() {
            let art = s.model.lock().ok().and_then(|mut m| m.art.take());
            remove_art(art);
            debug(format_args!("session ended"));
        }
        return true;
    };
    if let Some(s) = service.as_mut() {
        let mut bits = 0;
        if let Ok(mut m) = s.model.lock() {
            if changed.metadata {
                bits |= POKE_METADATA;
                m.track += 1;
                if m.state.metadata.artwork != state.metadata.artwork {
                    let old = m.art.take();
                    m.art = state.metadata.artwork.as_deref().and_then(write_art);
                    remove_art(old);
                }
            }
            if changed.playback {
                bits |= POKE_PLAYBACK;
                if m.state.playback.jumps_to(&state.playback) {
                    bits |= POKE_SEEKED;
                }
            }
            if changed.commands {
                bits |= POKE_COMMANDS;
            }
            m.state = state.clone();
        }
        if bits != 0 {
            let _ = s.poke.write_all(&[bits]);
        }
        return true;
    }
    match start(state) {
        Ok(s) => *service = Some(s),
        // No session bus: the session shows nowhere, and isn't tried again
        // until it changes.
        Err(e) => debug(format_args!("no MPRIS player: {e}")),
    }
    true
}

/// The player's bus name: `org.mpris.MediaPlayer2.` and the app's id, made a
/// valid bus name (elements of letters, digits, `_` and `-`, none starting
/// with a digit).
fn bus_name(id: &str) -> String {
    let mut name = String::from(ROOT);
    for element in id.split('.').filter(|e| !e.is_empty()) {
        name.push('.');
        if element.starts_with(|c: char| c.is_ascii_digit()) {
            name.push('_');
        }
        name.extend(element.chars().map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        }));
    }
    if name.len() == ROOT.len() {
        name.push_str(".stipple");
    }
    name
}

/// Connect, claim the player's name, and start serving.
fn start(state: &SessionState) -> Result<Service, String> {
    let info = crate::platform::app_info();
    let mut bus = DBus::connect_session()?;
    bus.set_read_timeout(Some(Duration::from_secs(2)));
    const DO_NOT_QUEUE: u32 = 4;
    const PRIMARY_OWNER: u32 = 1;
    let mut name = bus_name(&info.id);
    if bus.request_name_flags(&name, DO_NOT_QUEUE)? != PRIMARY_OWNER {
        // Another instance has it: the spec's suffix.
        name = format!("{name}.instance{}", std::process::id());
        if bus.request_name_flags(&name, DO_NOT_QUEUE)? != PRIMARY_OWNER {
            return Err(format!("{name} is taken"));
        }
    }
    bus.set_read_timeout(None);
    debug(format_args!("serving {name}"));
    let model = Arc::new(Mutex::new(Model {
        state: state.clone(),
        art: state.metadata.artwork.as_deref().and_then(write_art),
        track: 1,
        identity: info.name,
        desktop_entry: crate::platform::bundle::given_id(),
    }));
    let (poke, wake) = UnixStream::pair().map_err(|e| e.to_string())?;
    let mut server = Server {
        bus,
        model: model.clone(),
    };
    std::thread::Builder::new()
        .name("stipple-mpris".into())
        .spawn(move || {
            if let Err(e) = server.run(wake) {
                debug(format_args!("MPRIS service ended: {e}"));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Service { model, poke })
}

/// Write `art` as a PNG file of its own; `None` if it can't be.
fn write_art(art: &crate::render::Pixmap) -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(std::env::temp_dir);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("stipple-mpris-{}-{n}.png", std::process::id()));
    // `create_new`: never through a link someone left at that name.
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| f.write_all(&art.encode_png()));
    match written {
        Ok(()) => Some(path),
        Err(e) => {
            debug(format_args!(
                "artwork not written to {}: {e}",
                path.display()
            ));
            None
        }
    }
}

fn remove_art(art: Option<PathBuf>) {
    if let Some(path) = art {
        let _ = std::fs::remove_file(path);
    }
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn poll(fds: *mut PollFd, nfds: std::ffi::c_ulong, timeout: i32) -> i32;
}

const POLLIN: i16 = 1;

struct Server {
    bus: DBus,
    model: Arc<Mutex<Model>>,
}

impl Server {
    fn run(&mut self, mut wake: UnixStream) -> Result<(), String> {
        loop {
            let mut fds = [
                PollFd {
                    fd: self.bus.raw_fd(),
                    events: POLLIN,
                    revents: 0,
                },
                PollFd {
                    fd: std::os::fd::AsRawFd::as_raw_fd(&wake),
                    events: POLLIN,
                    revents: 0,
                },
            ];
            let r = unsafe { poll(fds.as_mut_ptr(), 2, -1) };
            if r < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err("poll failed".into());
            }
            if fds[1].revents != 0 {
                let mut buf = [0u8; 64];
                match wake.read(&mut buf) {
                    // The session ended (or the app is going away).
                    Ok(0) | Err(_) => return Ok(()),
                    Ok(n) => {
                        let bits = buf[..n].iter().fold(0, |a, b| a | b);
                        self.changed(bits)?;
                    }
                }
            }
            if fds[0].revents != 0 {
                let m = self.bus.read_message()?;
                self.handle(m)?;
            }
        }
    }

    /// Tell the bus what changed: `PropertiesChanged` for the player's
    /// properties, `Seeked` for a jump.
    fn changed(&mut self, bits: u8) -> Result<(), String> {
        let model = self.model.clone();
        let model = model.lock().map_err(|_| "media model poisoned")?;
        let mut names: Vec<&str> = Vec::new();
        if bits & POKE_METADATA != 0 {
            names.push("Metadata");
        }
        if bits & POKE_PLAYBACK != 0 {
            names.extend(["PlaybackStatus", "Rate", "MinimumRate", "MaximumRate"]);
        }
        if bits & POKE_COMMANDS != 0 {
            names.extend([
                "CanGoNext",
                "CanGoPrevious",
                "CanPlay",
                "CanPause",
                "CanSeek",
            ]);
        }
        if !names.is_empty() {
            let mut w = W::default();
            w.str(PLAYER);
            w.array(8, |w| {
                for name in &names {
                    w.strukt(|w| {
                        w.str(name);
                        player_property(&model, name, w);
                    });
                }
            });
            w.array(4, |_| {});
            self.bus
                .emit_signal(PATH, PROPS, "PropertiesChanged", "sa{sv}as", &w.buf)?;
        }
        if bits & POKE_SEEKED != 0 {
            let mut w = W::default();
            put_i64(&mut w, position_us(&model));
            self.bus.emit_signal(PATH, PLAYER, "Seeked", "x", &w.buf)?;
        }
        debug(format_args!(
            "changed {names:?}, seeked {}",
            bits & POKE_SEEKED != 0
        ));
        Ok(())
    }

    fn handle(&mut self, m: Message) -> Result<(), String> {
        if m.mtype != 1 {
            return Ok(());
        }
        let model = self.model.clone();
        let model = model.lock().map_err(|_| "media model poisoned")?;
        let mut w = W::default();
        match (m.path.as_str(), m.interface.as_str(), m.member.as_str()) {
            (_, "org.freedesktop.DBus.Peer", "Ping") => self.bus.send_return(&m, "", &[]),
            (_, "org.freedesktop.DBus.Peer", "GetMachineId") => self
                .bus
                .send_error(&m, "org.freedesktop.DBus.Error.NotSupported"),
            (PATH, "org.freedesktop.DBus.Introspectable", "Introspect") => {
                w.str(INTROSPECTION);
                self.bus.send_return(&m, "s", &w.buf)
            }
            (PATH, PROPS, "Get") => {
                let mut off = 0;
                let iface = read_string(&m.body, &mut off).unwrap_or_default();
                let prop = read_string(&m.body, &mut off).unwrap_or_default();
                if property(&model, &iface, &prop, &mut w) {
                    self.bus.send_return(&m, "v", &w.buf)
                } else {
                    self.bus
                        .send_error(&m, "org.freedesktop.DBus.Error.UnknownProperty")
                }
            }
            (PATH, PROPS, "GetAll") => {
                let iface = read_string(&m.body, &mut 0).unwrap_or_default();
                let names: &[&str] = match iface.as_str() {
                    ROOT => &ROOT_PROPERTIES,
                    PLAYER => &PLAYER_PROPERTIES,
                    _ => &[],
                };
                w.array(8, |w| {
                    for name in names {
                        // Without a desktop entry, there's no such property.
                        if *name == "DesktopEntry" && model.desktop_entry.is_none() {
                            continue;
                        }
                        w.strukt(|w| {
                            w.str(name);
                            property(&model, &iface, name, w);
                        });
                    }
                });
                self.bus.send_return(&m, "a{sv}", &w.buf)
            }
            (PATH, PROPS, "Set") => self
                .bus
                .send_error(&m, "org.freedesktop.DBus.Error.PropertyReadOnly"),
            (PATH, ROOT, "Raise" | "Quit") => self.bus.send_return(&m, "", &[]),
            (PATH, PLAYER, "OpenUri") => self
                .bus
                .send_error(&m, "org.freedesktop.DBus.Error.NotSupported"),
            (PATH, PLAYER, member) => {
                let command = player_command(&model, member, &m.body);
                debug(format_args!("{member} from {}: {command:?}", m.sender));
                if let Some(command) = command {
                    super::post(command);
                }
                match member {
                    "Next" | "Previous" | "Pause" | "PlayPause" | "Stop" | "Play" | "Seek"
                    | "SetPosition" => self.bus.send_return(&m, "", &[]),
                    _ => self
                        .bus
                        .send_error(&m, "org.freedesktop.DBus.Error.UnknownMethod"),
                }
            }
            (PATH, _, _) => self
                .bus
                .send_error(&m, "org.freedesktop.DBus.Error.UnknownMethod"),
            _ => self
                .bus
                .send_error(&m, "org.freedesktop.DBus.Error.UnknownObject"),
        }
    }
}

/// The command a call to the player's `member` asks for, if any: the
/// transport methods, `Seek` (a signed offset in microseconds) as a skip,
/// and `SetPosition` (to the current track only, within it) as a seek.
fn player_command(model: &Model, member: &str, body: &[u8]) -> Option<MediaCommand> {
    Some(match member {
        "Play" => MediaCommand::Play,
        "Pause" => MediaCommand::Pause,
        "PlayPause" => MediaCommand::Toggle,
        "Stop" => MediaCommand::Stop,
        "Next" => MediaCommand::Next,
        "Previous" => MediaCommand::Previous,
        "Seek" => {
            let offset = read_i64(body, &mut 0)?;
            let by = Duration::from_micros(offset.unsigned_abs());
            match offset {
                0 => return None,
                o if o > 0 => MediaCommand::SeekForward(by),
                _ => MediaCommand::SeekBackward(by),
            }
        }
        "SetPosition" => {
            let mut off = 0;
            let track = read_string(body, &mut off).ok()?;
            let at = read_i64(body, &mut off)?;
            if track != model.track_id() || at < 0 {
                return None;
            }
            let at = Duration::from_micros(at as u64);
            if model.state.metadata.duration.is_some_and(|d| at > d) {
                return None;
            }
            MediaCommand::SeekTo(at)
        }
        _ => return None,
    })
}

const ROOT_PROPERTIES: [&str; 7] = [
    "CanQuit",
    "CanRaise",
    "HasTrackList",
    "Identity",
    "DesktopEntry",
    "SupportedUriSchemes",
    "SupportedMimeTypes",
];

const PLAYER_PROPERTIES: [&str; 13] = [
    "PlaybackStatus",
    "Rate",
    "Metadata",
    "Volume",
    "Position",
    "MinimumRate",
    "MaximumRate",
    "CanGoNext",
    "CanGoPrevious",
    "CanPlay",
    "CanPause",
    "CanSeek",
    "CanControl",
];

/// Write interface `iface`'s property `name` as a variant; `false` if
/// there's no such property.
fn property(model: &Model, iface: &str, name: &str, w: &mut W) -> bool {
    match iface {
        ROOT => root_property(model, name, w),
        PLAYER => player_property(model, name, w),
        _ => false,
    }
}

fn root_property(model: &Model, name: &str, w: &mut W) -> bool {
    match name {
        "CanQuit" | "CanRaise" | "HasTrackList" => w.variant("b", |w| w.bool(false)),
        "Identity" => w.variant("s", |w| w.str(&model.identity)),
        "DesktopEntry" => match &model.desktop_entry {
            Some(entry) => w.variant("s", |w| w.str(entry)),
            None => return false,
        },
        "SupportedUriSchemes" | "SupportedMimeTypes" => w.variant("as", |w| w.array(4, |_| {})),
        _ => return false,
    }
    true
}

fn player_property(model: &Model, name: &str, w: &mut W) -> bool {
    let s = &model.state;
    let commands = &s.commands;
    let playing = s.playback.state == PlaybackState::Playing;
    match name {
        "PlaybackStatus" => w.variant("s", |w| {
            w.str(match s.playback.state {
                PlaybackState::Playing => "Playing",
                PlaybackState::Paused => "Paused",
                _ => "Stopped",
            })
        }),
        "Rate" => w.variant("d", |w| {
            put_f64(w, if playing { s.playback.rate } else { 1.0 })
        }),
        "MinimumRate" => w.variant("d", |w| put_f64(w, s.playback.rate.min(1.0))),
        "MaximumRate" => w.variant("d", |w| put_f64(w, s.playback.rate.max(1.0))),
        "Volume" => w.variant("d", |w| put_f64(w, 1.0)),
        "Position" => w.variant("x", |w| put_i64(w, position_us(model))),
        "Metadata" => w.variant("a{sv}", |w| write_metadata(model, w)),
        "CanGoNext" => w.variant("b", |w| w.bool(commands.has(MediaCommand::Next))),
        "CanGoPrevious" => w.variant("b", |w| w.bool(commands.has(MediaCommand::Previous))),
        "CanPlay" | "CanPause" => w.variant("b", |w| w.bool(commands.play_pause())),
        "CanSeek" => w.variant("b", |w| {
            w.bool(
                commands.has(MediaCommand::SeekTo(Duration::ZERO))
                    || commands.has(commands.skip_forward())
                    || commands.has(commands.skip_backward()),
            )
        }),
        "CanControl" => w.variant("b", |w| w.bool(true)),
        _ => return false,
    }
    true
}

/// The position now, in microseconds.
fn position_us(model: &Model) -> i64 {
    let now = crate::platform::time::now();
    let mut at = model.state.playback.position_at(now);
    if let Some(d) = model.state.metadata.duration {
        at = at.min(d);
    }
    at.as_micros().min(i64::MAX as u128) as i64
}

/// The `Metadata` map (`a{sv}`): the track id, the length, the artwork's
/// URL, the title, the artists and the album.
fn write_metadata(model: &Model, w: &mut W) {
    let meta = &model.state.metadata;
    let entry = |w: &mut W, key: &str, f: &dyn Fn(&mut W)| {
        w.strukt(|w| {
            w.str(key);
            f(w);
        });
    };
    w.array(8, |w| {
        let track = model.track_id();
        entry(w, "mpris:trackid", &|w| w.variant("o", |w| w.str(&track)));
        if let Some(d) = meta.duration {
            let us = d.as_micros().min(i64::MAX as u128) as i64;
            entry(w, "mpris:length", &|w| w.variant("x", |w| put_i64(w, us)));
        }
        if let Some(art) = &model.art {
            let url = crate::platform::shell::file_url(art);
            entry(w, "mpris:artUrl", &|w| w.variant("s", |w| w.str(&url)));
        }
        entry(w, "xesam:title", &|w| {
            w.variant("s", |w| w.str(&meta.title))
        });
        if let Some(artist) = &meta.artist {
            entry(w, "xesam:artist", &|w| {
                w.variant("as", |w| w.array(4, |w| w.str(artist)))
            });
        }
        if let Some(album) = &meta.album {
            entry(w, "xesam:album", &|w| w.variant("s", |w| w.str(album)));
        }
    });
}

fn put_i64(w: &mut W, v: i64) {
    w.pad(8);
    w.buf.extend_from_slice(&v.to_le_bytes());
}

fn put_f64(w: &mut W, v: f64) {
    w.pad(8);
    w.buf.extend_from_slice(&v.to_le_bytes());
}

/// Read an INT64 at `*off` (8-aligned), advancing.
fn read_i64(buf: &[u8], off: &mut usize) -> Option<i64> {
    align_to(off, 8);
    let bytes = buf.get(*off..*off + 8)?;
    *off += 8;
    Some(i64::from_le_bytes(bytes.try_into().ok()?))
}

const INTROSPECTION: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
 <interface name="org.freedesktop.DBus.Introspectable">
  <method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
 </interface>
 <interface name="org.freedesktop.DBus.Peer">
  <method name="Ping"/>
 </interface>
 <interface name="org.freedesktop.DBus.Properties">
  <method name="Get"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="out"/></method>
  <method name="GetAll"><arg name="interface" type="s" direction="in"/><arg name="properties" type="a{sv}" direction="out"/></method>
  <method name="Set"><arg name="interface" type="s" direction="in"/><arg name="property" type="s" direction="in"/><arg name="value" type="v" direction="in"/></method>
  <signal name="PropertiesChanged"><arg name="interface" type="s"/><arg name="changed" type="a{sv}"/><arg name="invalidated" type="as"/></signal>
 </interface>
 <interface name="org.mpris.MediaPlayer2">
  <method name="Raise"/>
  <method name="Quit"/>
  <property name="CanQuit" type="b" access="read"/>
  <property name="CanRaise" type="b" access="read"/>
  <property name="HasTrackList" type="b" access="read"/>
  <property name="Identity" type="s" access="read"/>
  <property name="DesktopEntry" type="s" access="read"/>
  <property name="SupportedUriSchemes" type="as" access="read"/>
  <property name="SupportedMimeTypes" type="as" access="read"/>
 </interface>
 <interface name="org.mpris.MediaPlayer2.Player">
  <method name="Next"/>
  <method name="Previous"/>
  <method name="Pause"/>
  <method name="PlayPause"/>
  <method name="Stop"/>
  <method name="Play"/>
  <method name="Seek"><arg name="Offset" type="x" direction="in"/></method>
  <method name="SetPosition"><arg name="TrackId" type="o" direction="in"/><arg name="Position" type="x" direction="in"/></method>
  <method name="OpenUri"><arg name="Uri" type="s" direction="in"/></method>
  <signal name="Seeked"><arg name="Position" type="x"/></signal>
  <property name="PlaybackStatus" type="s" access="read"/>
  <property name="Rate" type="d" access="read"/>
  <property name="Metadata" type="a{sv}" access="read"/>
  <property name="Volume" type="d" access="read"/>
  <property name="Position" type="x" access="read"/>
  <property name="MinimumRate" type="d" access="read"/>
  <property name="MaximumRate" type="d" access="read"/>
  <property name="CanGoNext" type="b" access="read"/>
  <property name="CanGoPrevious" type="b" access="read"/>
  <property name="CanPlay" type="b" access="read"/>
  <property name="CanPause" type="b" access="read"/>
  <property name="CanSeek" type="b" access="read"/>
  <property name="CanControl" type="b" access="read"/>
 </interface>
</node>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::a11y::read_u32;
    use crate::platform::{MediaMetadata, PlaybackState};

    fn model() -> Model {
        let state = SessionState {
            metadata: MediaMetadata::new("Song")
                .artist("Band")
                .album("Record")
                .duration(Duration::from_secs(200)),
            playback: super::super::Playback {
                state: PlaybackState::Paused,
                position: Duration::from_secs(12),
                rate: 1.0,
                at: None,
            },
            commands: super::super::Commands::of(&[
                MediaCommand::Toggle,
                MediaCommand::Next,
                MediaCommand::SeekTo(Duration::ZERO),
            ]),
        };
        Model {
            state,
            art: Some(PathBuf::from("/run/user/1000/art 1.png")),
            track: 3,
            identity: "Player".into(),
            desktop_entry: None,
        }
    }

    #[test]
    fn bus_names_are_valid() {
        assert_eq!(
            bus_name("mediasession"),
            "org.mpris.MediaPlayer2.mediasession"
        );
        assert_eq!(
            bus_name("org.example.My Player"),
            "org.mpris.MediaPlayer2.org.example.My_Player"
        );
        assert_eq!(bus_name("2048.game"), "org.mpris.MediaPlayer2._2048.game");
        assert_eq!(bus_name(""), "org.mpris.MediaPlayer2.stipple");
    }

    #[test]
    fn methods_are_commands() {
        let m = model();
        assert_eq!(
            player_command(&m, "PlayPause", &[]),
            Some(MediaCommand::Toggle)
        );
        assert_eq!(player_command(&m, "Next", &[]), Some(MediaCommand::Next));
        let mut w = W::default();
        put_i64(&mut w, -5_000_000);
        assert_eq!(
            player_command(&m, "Seek", &w.buf),
            Some(MediaCommand::SeekBackward(Duration::from_secs(5)))
        );
        // SetPosition: only on the current track, and within it.
        let set = |track: &str, us: i64| {
            let mut w = W::default();
            w.str(track);
            put_i64(&mut w, us);
            player_command(&m, "SetPosition", &w.buf)
        };
        assert_eq!(
            set("/org/stipple/MediaSession/Track3", 30_000_000),
            Some(MediaCommand::SeekTo(Duration::from_secs(30)))
        );
        assert_eq!(set("/org/stipple/MediaSession/Track2", 30_000_000), None);
        assert_eq!(set("/org/stipple/MediaSession/Track3", 300_000_000), None);
        assert_eq!(player_command(&m, "Bogus", &[]), None);
    }

    #[test]
    fn properties_say_the_state() {
        let m = model();
        let mut w = W::default();
        assert!(player_property(&m, "PlaybackStatus", &mut w));
        let mut off = 0;
        // A variant: signature "s", then the string.
        assert_eq!(&w.buf[..3], b"\x01s\0");
        off += 3;
        assert_eq!(read_string(&w.buf, &mut off).unwrap(), "Paused");
        for (name, want) in [
            ("CanGoNext", true),
            ("CanGoPrevious", false),
            ("CanPlay", true),
            ("CanSeek", true),
        ] {
            let mut w = W::default();
            assert!(player_property(&m, name, &mut w));
            let mut off = 3;
            assert_eq!(read_u32(&w.buf, &mut off).unwrap() != 0, want, "{name}");
        }
        let mut w = W::default();
        assert!(player_property(&m, "Position", &mut w));
        assert_eq!(read_i64(&w.buf, &mut 3), Some(12_000_000));
        assert!(!root_property(&m, "DesktopEntry", &mut W::default()));
        assert!(!player_property(&m, "Shuffle", &mut W::default()));
    }

    #[test]
    fn metadata_holds_the_track() {
        let m = model();
        let mut w = W::default();
        write_metadata(&m, &mut w);
        let b = &w.buf;
        let mut off = 0;
        let len = read_u32(b, &mut off).unwrap() as usize;
        align_to(&mut off, 8);
        let end = off + len;
        assert_eq!(end, b.len());
        let mut keys = Vec::new();
        while off < end {
            align_to(&mut off, 8);
            let key = read_string(b, &mut off).unwrap();
            let sig_len = b[off] as usize;
            let sig = std::str::from_utf8(&b[off + 1..off + 1 + sig_len])
                .unwrap()
                .to_string();
            off += sig_len + 2;
            let value = match sig.as_str() {
                "o" | "s" => read_string(b, &mut off).unwrap(),
                "x" => read_i64(b, &mut off).unwrap().to_string(),
                "as" => {
                    let _len = read_u32(b, &mut off).unwrap();
                    read_string(b, &mut off).unwrap()
                }
                other => panic!("unexpected {other}"),
            };
            keys.push((key, value));
        }
        let get = |k: &str| {
            keys.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            get("mpris:trackid"),
            Some("/org/stipple/MediaSession/Track3")
        );
        assert_eq!(get("mpris:length"), Some("200000000"));
        assert_eq!(
            get("mpris:artUrl"),
            Some("file:///run/user/1000/art%201.png")
        );
        assert_eq!(get("xesam:title"), Some("Song"));
        assert_eq!(get("xesam:artist"), Some("Band"));
        assert_eq!(get("xesam:album"), Some("Record"));
    }
}

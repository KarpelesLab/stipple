# System media controls and media keys

A music, podcast or video app shows up in the system's own media controls
with what it plays (title, artist, album, artwork, a moving position) and
answers their buttons, the keyboard's media keys and a headset's: play,
pause, next, previous, stop and seeking. `platform::MediaSession` says what
plays; `App::on_media_command` hears the commands.

<!-- live: mediasession -->

```rust,no_run
use stipple::platform::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
use stipple::prelude::*;

struct Player {
    session: Option<MediaSession>,
    playing: bool,
    at: Duration,
}

impl Player {
    /// Tell the controls where the player is (they move the position along
    /// on their own while it plays).
    fn show(&self) {
        if let Some(session) = &self.session {
            let state = if self.playing { PlaybackState::Playing } else { PlaybackState::Paused };
            session.set_playback(state, self.at, 1.0);
        }
    }
}

fn view(p: &Player, cx: &mut Cx<Player>) -> Element {
    label(cx, if p.playing { "Playing" } else { "Paused" })
}

fn main() {
    let session = MediaSession::new().ok();
    if let Some(session) = &session {
        session.set_metadata(
            MediaMetadata::new("Blue in Green")
                .artist("Miles Davis")
                .album("Kind of Blue")
                .duration(Duration::from_secs(337)),
        );
        session.set_commands(&[
            MediaCommand::Toggle,
            MediaCommand::Next,
            MediaCommand::Previous,
            MediaCommand::SeekTo(Duration::ZERO),
        ]);
    }
    let player = Player { session, playing: false, at: Duration::ZERO };
    player.show();
    App::new(player, view)
        .on_media_command(|p, command| {
            match command {
                MediaCommand::Play => p.playing = true,
                MediaCommand::Pause | MediaCommand::Stop => p.playing = false,
                MediaCommand::Toggle => p.playing = !p.playing,
                MediaCommand::SeekTo(at) => p.at = at,
                MediaCommand::SeekForward(by) => p.at += by,
                MediaCommand::SeekBackward(by) => p.at = p.at.saturating_sub(by),
                _ => {} // Next, Previous: change the track and its metadata
            }
            p.show();
        })
        .run();
}
```

The app says what plays: nothing in the session plays sound or watches
`stipple::audio` or `stipple::video`. The controls show what the session
says, not what they asked for: after acting on a command, tell the session
what changed (a new title, the new position).

## The session

`MediaSession::new()` puts the app in the controls, with no title yet,
stopped, offering play and pause. It fails only where the target has no
media controls at all; where the system turns out to be unreachable (no
session bus), the session works and shows nowhere.

| Method | Says |
|---|---|
| `set_metadata(MediaMetadata)` | The title, artist (or channel, show), album, artwork (an `Arc<Pixmap>`, a few hundred pixels square) and duration (`None` for a live stream). `MediaMetadata::new(title).artist(…).album(…).artwork(…).duration(…)`. |
| `set_playback(PlaybackState, position, rate)` | `Playing`, `Paused` or `Stopped`, the position from the start as of now, and the rate (1.0 normal speed). Call it when playback starts, pauses, stops or seeks, or the rate changes: while playing, the controls move the position along on their own, and a position that only follows that course changes nothing. |
| `set_commands(&[MediaCommand])` | Which commands the controls offer, the others greyed out or hidden. Play, Pause and Toggle: any of them offers both. `SeekTo` with any value offers a scrubber; `SeekForward(by)` and `SeekBackward(by)` offer skips, `by` the skip they show (Apple's "10") and send when the control doesn't say how far. |

Dropping the session takes the app out of the controls. An app has one: a
new session takes over from the one before, whose changes then go nowhere
(and whose drop ends nothing). A session can be changed from any thread and
before the app runs: changes reach the system between events, on the UI
thread, once per change (artwork is encoded or copied when it changes, not
on every call).

## The commands

Each command comes to `App::on_media_command` (and to the event loop as
`Event::MediaCommand`), whether or not the app's window has the focus, and
the views are built again after it:

| `MediaCommand` | From |
|---|---|
| `Play`, `Pause` | the controls' buttons; the Play/Pause key on Windows, Android and Apple's systems, which send whichever the playback state calls for |
| `Toggle` | the Play/Pause key and a headset's button through MPRIS (`PlayPause`) and Apple's `togglePlayPauseCommand` |
| `Stop`, `Next`, `Previous` | the buttons and keys |
| `SeekTo(position)` | a scrubber: MPRIS `SetPosition` (on the current track, within it), Windows' `PlaybackPositionChangeRequested`, Apple's `changePlaybackPositionCommand`, Android's `onSeekTo`, the web's `seekto` |
| `SeekForward(by)`, `SeekBackward(by)` | MPRIS `Seek` (by its signed offset), Windows' fast-forward and rewind buttons, Apple's skip commands, Android's `onFastForward` and `onRewind`, the web's `seekforward` and `seekbackward` (by the offered skip where they don't say) |

A command the app didn't offer may still come (a headset's one button):
ignore what makes no sense. `App::media_command(command)` delivers one by
hand, for an app's tests.

## The media keys

With a session, the system takes the transport keys (Play/Pause, Next,
Previous, Stop) and hands them to it as commands, focused or not. Without
one, a focused window gets them as keys: `KeyCode::MediaPlayPause`,
`MediaPlay`, `MediaPause`, `MediaStop`, `MediaTrackNext` and
`MediaTrackPrevious`, in `Event::Key` and as raw keys (see
[keyboard.md](keyboard.md#media-keys)). Where the window sees a key, the
system may still act on it too: on Windows and Android a media key the
window gets goes on to the system (so a player in the background hears it),
and while the app has a session the window doesn't get it at all, so it
isn't heard twice. On Linux the desktop's media-key daemon (GNOME's, KDE's)
grabs the keys and calls the MPRIS player it picks; without such a daemon
the focused window gets them. On macOS the active app gets the keyboard's
Play/Pause, Next and Previous keys (and its ⏪ and ⏩ keys, as previous and
next) as `NSEventTypeSystemDefined` events, and without a session they
come to its window as keys; macOS routes the keys to the Now Playing app on
its own too, so such a key may also act on another app that is Now Playing
(or start Music when none is). With a session they go to the system, which
hands them to the session.

## On each platform

| | Through | Shows in |
|---|---|---|
| Linux | MPRIS: `org.mpris.MediaPlayer2.<app id>` (`.instance<pid>` after it when another instance has the name) on the session bus, served by Stipple's own D-Bus client: the root and `Player` interfaces, `PropertiesChanged` and `Seeked`. The artwork is a PNG file under `$XDG_RUNTIME_DIR`, given as its `file://` URL (`mpris:artUrl`). | GNOME's and KDE's media widgets and lock screens, `playerctl`, the media-key daemons |
| Windows | `SystemMediaTransportControls` for the app's main window (`ISystemMediaTransportControlsInterop::GetForWindow`, WinRT by COM vtable, `combase.dll` loaded at run time): the display updater (music: title, artist, album, the artwork as a PNG in a memory stream), the playback status and rate, the timeline, and the buttons. | the volume flyout, the lock screen, the media keys |
| macOS, iOS | `MPNowPlayingInfoCenter` (title, artist, album, duration, elapsed time, rate, artwork; on macOS its `playbackState`) and `MPRemoteCommandCenter` (a target for each command offered), MediaPlayer.framework loaded at run time | Control Center, the lock screen, the Touch Bar, AirPods and other headsets |
| Android | `android.media.session.MediaSession` (its `Callback` a class Stipple assembles at run time, run on the main looper), its metadata (the artwork as a `Bitmap`) and `PlaybackState` (the actions offered); a `Notification.MediaStyle` with the session's token, on a channel of its own; and, where the manifest declares it, a foreground service of type `mediaPlayback` while it plays | the notification shade and the lock screen, the media keys, Bluetooth headsets and cars, `dumpsys media_session` |
| Web | the Media Session API: `navigator.mediaSession`'s `metadata` (the artwork a Blob URL of a PNG), `playbackState`, `setPositionState` and an action handler per command, through `web/stipple.js` | the browser's media hub, the hardware media keys |

Notes:

- **Windows** needs the window: a session made before it waits for the main
  window to exist, and moves to the next window if that one closes while
  others stay. An unpackaged app shows under its executable's name.
- **macOS**: setting `playbackState` is what makes the app the one Control
  Center shows and the media keys go to.
- **iOS** shows an app as Now Playing only while its audio session plays
  (the `playback` category): a session in an app that plays nothing shows
  nowhere.
- **Android**: the session gets the media keys and Bluetooth's commands,
  and its `MediaStyle` notification puts it in the notification shade and on
  the lock screen: the title, artist, album and artwork, and play or pause,
  previous and next (then the skips and stop, five buttons at most, three in
  the compact view) acting on the session. From Android 13 the system draws
  those controls from the session itself (its metadata, state and actions)
  and sends the session the commands; before, it shows the notification's
  own buttons, whose broadcasts reach the app through a receiver Stipple
  registers at run time (not exported). The notification is on a channel of
  its own (`stipple-media`, "Media playback", low importance: silent, no
  badge), public on the lock screen, ongoing while it plays, and removed when
  the session is dropped. It needs no `POST_NOTIFICATIONS`: a media
  session's notification is exempt from that permission, and posts even with
  the app's other notifications turned off. Tapping it, or the system's
  controls, opens the app (the session's `setSessionActivity`). See
  [Android in the background](#android-in-the-background) for what keeps a
  playing app going once it leaves the screen.
- **The web**: browsers show a page's session only while it plays media;
  the API needs a secure context (`https:` or `localhost`).

`STIPPLE_DEBUG_MEDIA=1` logs what each platform's side does (on stderr; on
Android in logcat).

### Android in the background

A session's commands reach the app only while its process runs. Once the
app leaves the screen with nothing in the foreground, Android treats its
process as a cached one: recent releases freeze it a few seconds later (it
runs nothing, and hears nothing, until it's thawed), and any release may end
it to reclaim memory. Android's answer for a player is a foreground service
of type `mediaPlayback` (from Android 14 the type is required), which keeps
the process in the foreground, playing and listening, while its
notification shows.

Stipple has that service: `org.stipple.android.MediaPlayback`, in the
APK's `classes.dex` (from `stipple::platform::android_receiver_dex`). Where
the manifest declares it, the session puts it in the foreground while it
plays (`startForegroundService`, then `startForeground` with the session's
notification); when playback pauses or stops it leaves the foreground, the
notification left in place (and no longer ongoing, so it can be swiped
away), and stops; when the session is dropped, the notification goes too.
`cargo-stipple` declares it with `media-playback = true` under
`[package.metadata.stipple.android]` (see [packaging.md](packaging.md));
by hand, with `android:hasCode="true"` and that `classes.dex`:

```xml
<uses-permission android:name="android.permission.FOREGROUND_SERVICE"/>
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK"/>
<application ...>
  <service android:name="org.stipple.android.MediaPlayback" android:exported="false"
      android:foregroundServiceType="mediaPlayback"/>
</application>
```

It's the app's choice, not a default: Google Play asks an app that declares
a foreground service type to say what it's for, and an app that shows what
plays but plays nothing in the background (a video player that pauses when
it's hidden) doesn't need it. Without it, the session and its notification
work the same, for as long as Android lets the process run.

What holds, and what doesn't:

- Starting it needs the app in the foreground, or a reason Android accepts:
  from Android 12, a start from the background may be refused
  (`ForegroundServiceStartNotAllowedException`, logged as `the media
  playback service didn't start`), and playback goes on without it. Android
  lets an app start one in answer to its session's commands from the
  system's controls and the media keys (CI checks a Play dispatched to the
  app in the background); a timer starting playback in the background may
  be refused.
- Paused in the background, the app is a cached one again: Play from the
  shade or the lock screen reaches it while its process runs, not once
  Android has ended it (the system then drops the session, and the
  notification may stay behind until it's swiped away).
- `adb logcat -s stipple` shows `media playback service: declared` (or why
  not: no service in the manifest, no `mediaPlayback` type, a missing
  permission) once, then `media playback service in the foreground` and
  `stopping` as playback starts and pauses; `adb shell dumpsys activity
  services <package>` shows `isForeground=true` while it plays.

## Testing it

- Unit tests cover the session's bookkeeping (what changed, a position on
  its course, a new session taking over, a platform that can't take it yet),
  the App's hook, the MPRIS marshalling and method mapping (on Linux), the
  Android notification's buttons (which show for the commands offered, the
  compact view's, the command each button's broadcast stands for), macOS's
  media keys read from `NSEventTypeSystemDefined` events, and the media
  keys' tables (`cargo test media`).
- `examples/mediasession` is a pretend player: three tracks with artwork, a
  position that moves while it "plays", and each command it hears listed
  and printed (`mediasession: command Toggle`). `--seconds N` quits after N
  seconds, `--drop N` drops the session N seconds in, `--play` starts
  playing. It runs on the site too, and on Android as `mediasession_android`
  (`examples/mediasession/android.rs`, with a manifest that declares the
  media playback service), its flags from the `debug.stipple.mediasession`
  property (`adb shell setprop debug.stipple.mediasession play,drop,60`).
- CI (the Linux, macOS and Android steps are on trial: they report
  failures as `::error::` lines without failing the job until they have
  passed on the runner):
  - Linux: `.github/scripts/media-session-linux.sh` runs the example on a
    private session bus, reads the player with `gdbus`, calls `PlayPause`,
    `Next`, `Seek` and `SetPosition`, drives it with `playerctl`, watches the
    signals with `dbus-monitor`, and checks the player leaves the bus when
    the session is dropped.
  - Web: `.github/scripts/media-session-web.py` reads
    `navigator.mediaSession` in headless Chrome over DevTools, runs the
    handlers as the browser's controls would (`mediaAction` from
    `stipple.js`'s `start`; a page can't press the browser's own) and reads
    the app's answers back.
  - Windows: `.github/scripts/media-session-windows.ps1` finds the session
    through `GlobalSystemMediaTransportControlsSessionManager`, reads it, and
    sends a toggle, a skip and a position.
  - macOS: `.github/scripts/media-session-macos.sh` reads Now Playing and
    sends commands through the private MediaRemote framework, which since
    macOS 15.4 answers only entitled processes: a runner may see nothing.
    Then the media keys: `STIPPLE_COCOA_MEDIA_KEYS=2,6` has the app post
    Play/Pause into its own event queue as the keyboard's system-defined
    events 2 and 6 seconds in (nothing outside the app sees them), and print
    where each went; with `--drop 4`, the first goes to the session, the
    second to the app as a key.
  - Android (on trial, API 34 and 30, an emulator of its own):
    `.github/scripts/media-session-android.sh` installs the example's APK and
    reads the session back from `dumpsys media_session` (active, its title,
    artist and album, playing), the notification from `dumpsys notification`
    (MediaStyle, its channel, public, its title, posted without
    `POST_NOTIFICATIONS`) and the shade (uiautomator), and the service from
    `dumpsys activity services` (in the foreground while it plays, not when
    paused); it sends Play/Pause and Next with `cmd media_session dispatch`,
    in the foreground and from the background, and before Android 13 a
    notification button's broadcast, and finds each command in logcat; and
    it checks the session, the notification and the service are gone once
    the app drops the session.
- Not run on CI: iOS (no audio session to make the app Now Playing in a
  test), the media keys of a real keyboard on macOS, and the system's own
  buttons in Android's shade and lock screen (tapped by a person, not
  `uiautomator`).

//! The media notification's buttons, system-free (tested on every host):
//! which buttons the notification shows for the commands the session offers
//! and whether it plays, which of them the compact view keeps, and the
//! command each button's broadcast stands for.
//!
//! From Android 13 the system's media controls draw their buttons from the
//! session's `PlaybackState` and send its callback the commands themselves;
//! before, they show the notification's own actions, each a `PendingIntent`
//! broadcasting one of [`ACTIONS`] to the app's run-time receiver, which
//! hands the app the button's [`command`](Button::command).

use std::time::Duration;

use crate::platform::MediaCommand;
use crate::platform::media::Commands;

/// A button of the media notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    Previous,
    Rewind,
    Play,
    Pause,
    FastForward,
    Next,
    Stop,
}

/// Every button, in the order of [`ACTIONS`].
const ALL: [Button; 7] = [
    Button::Previous,
    Button::Rewind,
    Button::Play,
    Button::Pause,
    Button::FastForward,
    Button::Next,
    Button::Stop,
];

/// The broadcasts the buttons send, for the receiver's filter.
pub(crate) const ACTIONS: [&str; 7] = [
    "org.stipple.media.PREVIOUS",
    "org.stipple.media.REWIND",
    "org.stipple.media.PLAY",
    "org.stipple.media.PAUSE",
    "org.stipple.media.FAST_FORWARD",
    "org.stipple.media.NEXT",
    "org.stipple.media.STOP",
];

/// The most actions a `MediaStyle` notification shows.
const MOST: usize = 5;
/// The most its compact view (and the lock screen) shows.
const MOST_COMPACT: usize = 3;

impl Button {
    /// The broadcast its `PendingIntent` sends.
    pub(crate) fn action(self) -> &'static str {
        ACTIONS[ALL.iter().position(|&b| b == self).unwrap_or(0)]
    }

    /// The button a broadcast stands for, if it's one of [`ACTIONS`].
    pub(crate) fn from_action(action: &str) -> Option<Button> {
        let i = ACTIONS.iter().position(|&a| a == action)?;
        Some(ALL[i])
    }

    /// Its icon: a field of `android.R.drawable` (the system's own media
    /// icons; there is none for stop).
    pub(crate) fn icon(self) -> &'static std::ffi::CStr {
        match self {
            Button::Previous => c"ic_media_previous",
            Button::Rewind => c"ic_media_rew",
            Button::Play => c"ic_media_play",
            Button::Pause => c"ic_media_pause",
            Button::FastForward => c"ic_media_ff",
            Button::Next => c"ic_media_next",
            Button::Stop => c"ic_menu_close_clear_cancel",
        }
    }

    /// Its title, which screen readers read.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Button::Previous => "Previous",
            Button::Rewind => "Rewind",
            Button::Play => "Play",
            Button::Pause => "Pause",
            Button::FastForward => "Fast forward",
            Button::Next => "Next",
            Button::Stop => "Stop",
        }
    }

    /// The command it sends the app, the skips by the offered amounts.
    pub(crate) fn command(self, forward: Duration, backward: Duration) -> MediaCommand {
        match self {
            Button::Previous => MediaCommand::Previous,
            Button::Rewind => MediaCommand::SeekBackward(backward),
            Button::Play => MediaCommand::Play,
            Button::Pause => MediaCommand::Pause,
            Button::FastForward => MediaCommand::SeekForward(forward),
            Button::Next => MediaCommand::Next,
            Button::Stop => MediaCommand::Stop,
        }
    }
}

/// The notification's buttons, in order: previous, rewind, play or pause
/// (pause while `playing`), fast forward, next, then stop, those the
/// commands offer and at most five (stop is the one left out); and the
/// indices of those the compact view shows: play or pause between previous
/// and next, or rewind and fast forward where those aren't offered.
pub(crate) fn buttons(commands: &Commands, playing: bool) -> (Vec<Button>, Vec<i32>) {
    let mut list = Vec::new();
    let mut offer = |on: bool, button: Button| {
        if on {
            list.push(button);
        }
    };
    offer(commands.has(MediaCommand::Previous), Button::Previous);
    offer(commands.has(commands.skip_backward()), Button::Rewind);
    let toggle = if playing { Button::Pause } else { Button::Play };
    offer(commands.play_pause(), toggle);
    offer(commands.has(commands.skip_forward()), Button::FastForward);
    offer(commands.has(MediaCommand::Next), Button::Next);
    offer(commands.has(MediaCommand::Stop), Button::Stop);
    list.truncate(MOST);
    let at = |b: Button| list.iter().position(|&x| x == b);
    let mut compact = Vec::new();
    let back = at(Button::Previous).or_else(|| at(Button::Rewind));
    let forth = at(Button::Next).or_else(|| at(Button::FastForward));
    for i in [back, at(toggle), forth].into_iter().flatten() {
        compact.push(i as i32);
    }
    compact.sort_unstable();
    compact.truncate(MOST_COMPACT);
    (list, compact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Button::*;

    fn offering(commands: &[MediaCommand]) -> Commands {
        Commands::of(commands)
    }

    #[test]
    fn a_full_player_shows_five_buttons_and_three_in_the_compact_view() {
        let skip = Duration::from_secs(10);
        let all = offering(&[
            MediaCommand::Toggle,
            MediaCommand::Stop,
            MediaCommand::Next,
            MediaCommand::Previous,
            MediaCommand::SeekTo(Duration::ZERO),
            MediaCommand::SeekForward(skip),
            MediaCommand::SeekBackward(skip),
        ]);
        let (list, compact) = buttons(&all, true);
        // Stop is the sixth: left out.
        assert_eq!(list, [Previous, Rewind, Pause, FastForward, Next]);
        assert_eq!(compact, [0, 2, 4]);
        let (list, _) = buttons(&all, false);
        assert_eq!(list[2], Play, "play while paused");
    }

    #[test]
    fn the_buttons_follow_the_commands_offered() {
        // The default: play and pause only.
        let (list, compact) = buttons(&Commands::default(), false);
        assert_eq!(list, [Play]);
        assert_eq!(compact, [0]);
        let (list, compact) = buttons(&offering(&[MediaCommand::Play, MediaCommand::Next]), true);
        assert_eq!(list, [Pause, Next]);
        assert_eq!(compact, [0, 1]);
        // Stop shows when there's room.
        let (list, compact) = buttons(&offering(&[MediaCommand::Toggle, MediaCommand::Stop]), true);
        assert_eq!(list, [Pause, Stop]);
        assert_eq!(compact, [0]);
        // Skips stand in for previous and next in the compact view.
        let skips = offering(&[
            MediaCommand::Pause,
            MediaCommand::SeekForward(Duration::from_secs(30)),
            MediaCommand::SeekBackward(Duration::from_secs(15)),
        ]);
        let (list, compact) = buttons(&skips, false);
        assert_eq!(list, [Rewind, Play, FastForward]);
        assert_eq!(compact, [0, 1, 2]);
        // Nothing offered, nothing shown.
        let (list, compact) = buttons(&offering(&[]), true);
        assert!(list.is_empty() && compact.is_empty());
        // Previous and next without play: the compact view keeps them.
        let (list, compact) = buttons(
            &offering(&[MediaCommand::Previous, MediaCommand::Next]),
            false,
        );
        assert_eq!(list, [Previous, Next]);
        assert_eq!(compact, [0, 1]);
    }

    #[test]
    fn each_broadcast_stands_for_its_button_and_command() {
        let (f, b) = (Duration::from_secs(30), Duration::from_secs(15));
        for button in ALL {
            assert_eq!(Button::from_action(button.action()), Some(button));
            assert!(button.action().starts_with("org.stipple.media."));
            assert!(!button.title().is_empty());
            assert!(button.icon().to_bytes().starts_with(b"ic_"));
        }
        assert_eq!(Button::from_action("org.stipple.ALARM"), None);
        assert_eq!(Button::from_action(""), None);
        assert_eq!(Next.command(f, b), MediaCommand::Next);
        assert_eq!(Previous.command(f, b), MediaCommand::Previous);
        assert_eq!(Play.command(f, b), MediaCommand::Play);
        assert_eq!(Pause.command(f, b), MediaCommand::Pause);
        assert_eq!(Stop.command(f, b), MediaCommand::Stop);
        assert_eq!(FastForward.command(f, b), MediaCommand::SeekForward(f));
        assert_eq!(Rewind.command(f, b), MediaCommand::SeekBackward(b));
        // Every action is unique, so each has a PendingIntent of its own.
        for (i, a) in ACTIONS.iter().enumerate() {
            assert!(!ACTIONS[i + 1..].contains(a), "{a}");
        }
    }
}

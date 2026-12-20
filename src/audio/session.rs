//! The audio session: what kind of sound the app makes, and what happens
//! when the system takes the output away (a phone call, another app's
//! playback, the headphones coming out).
//!
//! ```no_run
//! use stipple::audio::session::{self, Interruption, InterruptionPolicy, SessionKind};
//!
//! // A music player: other apps' playback stops for ours.
//! session::set_kind(SessionKind::Media);
//! // Keep the output stopped after a call until the listener presses play.
//! session::set_policy(InterruptionPolicy::default().resume(false));
//! session::on_interruption(|change| match change {
//!     Interruption::Began => println!("interrupted"),
//!     Interruption::Ended { should_resume } => {
//!         if should_resume {
//!             session::resume();
//!         }
//!     }
//!     _ => {}
//! });
//! ```
//!
//! The session is the process's, like the OS's own (`AVAudioSession` on iOS,
//! audio focus on Android): it covers every [`Audio`](super::Audio) playing
//! through a device. With no settings, a game's sound stops while it's
//! interrupted and starts again by itself when the interruption ends.
//!
//! | | iOS | Android |
//! |---|---|---|
//! | [`SessionKind::Game`] | the ambient category | usage "game", focus `AUDIOFOCUS_GAIN` |
//! | [`SessionKind::Ambient`] | the ambient category | usage "game", no focus asked for |
//! | [`SessionKind::Media`] | the playback category | usage "media", focus `AUDIOFOCUS_GAIN` |
//! | [`SessionKind::Transient`] | playback, ducking others | usage "assistance sonification", focus `AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK` |
//!
//! On the desktops and the web there is no session: the settings are kept,
//! and nothing interrupts.

use std::collections::VecDeque;
use std::sync::{Mutex, Weak};

use super::mixer::Shared;
use super::output::lock;

/// What the app's sound is, which decides how it shares the output with
/// other apps.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SessionKind {
    /// A game (the default). On iOS its sound mixes with other apps' (the
    /// user's music plays on) and follows the silent switch; on Android it
    /// takes the audio focus, as games there do, so other players pause.
    #[default]
    Game,
    /// Sound that plays alongside whatever else is playing, on both
    /// systems: an app's clicks and chimes. Android's audio focus isn't
    /// asked for, so other apps play on (and nothing tells this one to
    /// stop for them; calls still do on iOS).
    Ambient,
    /// Music, video, a podcast: what the user is listening to. Other apps'
    /// playback stops for it, the silent switch doesn't mute it, and it
    /// pauses when the headphones come out.
    Media,
    /// Short sounds over other apps' playback, which is turned down
    /// meanwhile: spoken directions, a timer's alert.
    Transient,
}

impl SessionKind {
    /// Whether this kind asks for Android's audio focus.
    fn takes_focus(self) -> bool {
        self != SessionKind::Ambient
    }

    /// What an output stream of this kind is opened as.
    pub(crate) fn usage(self) -> Usage {
        match self {
            SessionKind::Game | SessionKind::Ambient => Usage::Game,
            SessionKind::Media => Usage::Media,
            SessionKind::Transient => Usage::Sonification,
        }
    }
}

/// What an output stream says it carries, where a stream says so when it
/// is opened and keeps it (Android's stream usage, which decides the volume
/// it follows and where it is routed): fewer than the kinds, since some
/// differ only in how the session shares the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Usage {
    /// Android's `USAGE_GAME`.
    Game,
    /// `USAGE_MEDIA`.
    Media,
    /// `USAGE_ASSISTANCE_SONIFICATION`.
    Sonification,
}

/// What the session does by itself when the output is interrupted (see
/// [`set_policy`]). The app hears of every change either way, through
/// [`on_interruption`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterruptionPolicy {
    /// Stop the output while it's interrupted (voices hold where they
    /// were). On by default. Off, an Android app plays on through a loss of
    /// focus; iOS stops the output itself whatever this says.
    pub pause: bool,
    /// Start the output again when an interruption ends and the system says
    /// to resume, and when the app comes back to the foreground. On by
    /// default. Off, the output stays stopped until [`resume`].
    pub resume: bool,
    /// The gain while the system asks for quieter sound (Android's "can
    /// duck" loss, for a notification or spoken directions): 0.25 by
    /// default, 1 to play on at full volume.
    pub duck: f32,
    /// Pause every mixer ([`Audio::pause_all`](super::Audio::pause_all))
    /// when the output it played on is taken away (headphones unplugged,
    /// a Bluetooth speaker gone), so sound doesn't burst out of the phone's
    /// speaker; the app resumes with
    /// [`Audio::resume_all`](super::Audio::resume_all). `None`, the
    /// default, does what the platforms ask of the session's kind: pause
    /// for [`SessionKind::Media`], play on for the others.
    pub pause_when_unplugged: Option<bool>,
}

impl Default for InterruptionPolicy {
    fn default() -> Self {
        Self {
            pause: true,
            resume: true,
            duck: 0.25,
            pause_when_unplugged: None,
        }
    }
}

impl InterruptionPolicy {
    /// Leave everything to the app: the output isn't stopped (where the
    /// system leaves it running) or restarted, and nothing is turned down.
    pub fn manual() -> Self {
        Self {
            pause: false,
            resume: false,
            duck: 1.0,
            pause_when_unplugged: Some(false),
        }
    }
    /// Set [`pause`](Self::pause).
    pub fn pause(mut self, pause: bool) -> Self {
        self.pause = pause;
        self
    }
    /// Set [`resume`](Self::resume).
    pub fn resume(mut self, resume: bool) -> Self {
        self.resume = resume;
        self
    }
    /// Set [`duck`](Self::duck).
    pub fn duck(mut self, gain: f32) -> Self {
        self.duck = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self
    }
    /// Set [`pause_when_unplugged`](Self::pause_when_unplugged).
    pub fn pause_when_unplugged(mut self, pause: bool) -> Self {
        self.pause_when_unplugged = Some(pause);
        self
    }
}

/// A change in the session, as [`on_interruption`] reports it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Interruption {
    /// The system took the output: a phone call, an alarm, another app's
    /// playback. Nothing is heard until it ends.
    Began,
    /// The interruption is over. `should_resume` is the system's word on
    /// whether playing should carry on by itself (it does, under the
    /// default policy) or wait for the user. Also reported when the app
    /// comes back to the foreground still interrupted: whatever took the
    /// output, the user chose this app again. An interruption that never
    /// ends (another app started playing for good) is only ended by that,
    /// or by [`resume`].
    Ended {
        /// Whether the system suggests playing again without asking.
        should_resume: bool,
    },
    /// The system asks for quieter sound for a moment; the mix is turned
    /// down to the policy's [`duck`](InterruptionPolicy::duck).
    Ducked,
    /// Back to full volume.
    Unducked,
    /// The output the sound played on is gone (headphones unplugged, a
    /// Bluetooth speaker out of reach) and it now comes out of another one,
    /// often the phone's speaker.
    OutputRemoved,
}

/// What the system (or a test standing in for it) tells the session.
///
/// Public for `examples/audiodemo`'s self-test, which drives the session
/// through [`simulate`] where no system interrupts: not for apps.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// An interruption the system will end (iOS's "began", Android's
    /// transient loss of focus).
    Began,
    /// An interruption with no end to wait for (Android's `AUDIOFOCUS_LOSS`,
    /// or a refused request).
    Lost,
    /// The interruption ended (iOS's "ended", Android's `AUDIOFOCUS_GAIN`).
    Ended {
        /// iOS's `AVAudioSessionInterruptionOptionShouldResume`.
        should_resume: bool,
    },
    /// Turn down (`true`, Android's "can duck" loss) or back up.
    Duck(bool),
    /// The output's device went away (iOS's "old device unavailable" route
    /// change, Android's "becoming noisy" broadcast).
    OutputRemoved,
    /// iOS's media services were reset: every audio object is dead.
    Reset,
}

/// What reaches the [`Machine`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Input {
    /// From the system.
    Signal(Signal),
    /// An output opened.
    Opened,
    /// An output closed.
    Closed,
    /// The app went to the background (`true`) or came back.
    Background(bool),
    /// The app asks for the output back ([`resume`]).
    Resume,
    /// [`set_kind`].
    Kind(SessionKind),
    /// [`set_policy`].
    Policy(InterruptionPolicy),
}

/// What the platform is to do after an [`Input`], in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Action {
    /// Stop (`true`) or start every output.
    Pause(bool),
    /// Scale every mixer's master gain.
    Duck(f32),
    /// Ask for the audio focus (Android).
    RequestFocus(SessionKind),
    /// Give the audio focus back (Android).
    AbandonFocus,
    /// Apply the kind to the OS's session (iOS's category).
    Configure(SessionKind),
    /// Open every output's stream again as this usage, the kind having
    /// changed to one that plays as another (Android, where a stream keeps
    /// the usage it was opened with). The outputs stay stopped if they are.
    Reopen(Usage),
    /// Make every output's OS objects again (iOS, after a reset).
    Rebuild,
    /// Pause every mixer: the output's device went away.
    PauseMixers,
    /// Tell the app.
    Notify(Interruption),
}

/// Where an interruption stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hold {
    /// Not interrupted.
    None,
    /// Interrupted; the system will say when it's over.
    Waiting,
    /// The interruption ended, but playing waits for the app's [`resume`]
    /// (the system said not to resume, or the policy leaves it to the app).
    Ready,
    /// Interrupted for good: only the app's [`resume`] or its return to the
    /// foreground asks for the output again.
    Lost,
}

/// The session's state and policy, apart from any platform: [`Input`]s in,
/// [`Action`]s out.
#[derive(Clone, Debug)]
pub(crate) struct Machine {
    kind: SessionKind,
    policy: InterruptionPolicy,
    /// The system stops the output itself when it interrupts (iOS), so the
    /// output counts as stopped whatever the policy says.
    system_stops: bool,
    /// Open outputs.
    outputs: usize,
    background: bool,
    hold: Hold,
    ducked: bool,
    /// The focus is asked for (held, or waiting to come back).
    focus: bool,
    /// The outputs are told to stop.
    paused: bool,
}

impl Machine {
    pub(crate) const fn new(system_stops: bool) -> Self {
        Self {
            kind: SessionKind::Game,
            policy: InterruptionPolicy {
                pause: true,
                resume: true,
                duck: 0.25,
                pause_when_unplugged: None,
            },
            system_stops,
            outputs: 0,
            background: false,
            hold: Hold::None,
            ducked: false,
            focus: false,
            paused: false,
        }
    }

    pub(crate) fn kind(&self) -> SessionKind {
        self.kind
    }

    pub(crate) fn policy(&self) -> InterruptionPolicy {
        self.policy
    }

    /// Whether the outputs are (to be) stopped: a newly opened one starts
    /// that way.
    pub(crate) fn paused(&self) -> bool {
        self.paused
    }

    pub(crate) fn interrupted(&self) -> bool {
        self.hold != Hold::None
    }

    pub(crate) fn ducked(&self) -> bool {
        self.ducked
    }

    /// Take `input` in; what to do about it.
    pub(crate) fn step(&mut self, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Opened => self.outputs += 1,
            Input::Closed => self.outputs = self.outputs.saturating_sub(1),
            Input::Background(true) => self.background = true,
            Input::Background(false) => {
                if self.background {
                    self.background = false;
                    // Whatever interrupted, the user chose this app again.
                    // (An interruption still going on, a call say, refuses
                    // the focus or interrupts again.)
                    if matches!(self.hold, Hold::Waiting | Hold::Lost) {
                        self.end(true, &mut out);
                    }
                }
            }
            Input::Resume => {
                if self.hold != Hold::None {
                    self.hold = Hold::None;
                    // Ask again: what was asked for may be someone else's
                    // by now.
                    self.drop_focus(&mut out);
                }
            }
            Input::Kind(kind) => {
                if kind != self.kind {
                    let usage = self.kind.usage();
                    self.kind = kind;
                    if self.outputs > 0 {
                        out.push(Action::Configure(kind));
                        // The streams first, then the focus: when the
                        // focus is asked for as the new kind, what plays is
                        // of that kind already. (An output opened from now
                        // on reads the kind itself.)
                        if kind.usage() != usage {
                            out.push(Action::Reopen(kind.usage()));
                        }
                    }
                    // Asked for again below, as the new kind does.
                    self.drop_focus(&mut out);
                }
            }
            Input::Policy(policy) => {
                self.policy = policy;
                if self.ducked {
                    out.push(Action::Duck(policy.duck));
                }
            }
            Input::Signal(signal) => self.signal(signal, &mut out),
        }
        self.sync(&mut out);
        out
    }

    fn signal(&mut self, signal: Signal, out: &mut Vec<Action>) {
        match signal {
            Signal::Began => {
                if self.hold == Hold::None {
                    self.hold = Hold::Waiting;
                    out.push(Action::Notify(Interruption::Began));
                }
            }
            Signal::Lost => {
                // (A refusal that comes after the app left: nothing was
                // being asked for any more.)
                if self.background && !self.focus {
                    return;
                }
                if self.hold == Hold::None {
                    out.push(Action::Notify(Interruption::Began));
                }
                self.hold = Hold::Lost;
            }
            Signal::Ended { should_resume } => {
                if self.hold == Hold::Waiting {
                    self.end(should_resume, out);
                }
            }
            Signal::Duck(duck) => self.set_ducked(duck, out),
            Signal::OutputRemoved => {
                out.push(Action::Notify(Interruption::OutputRemoved));
                let pause = self
                    .policy
                    .pause_when_unplugged
                    .unwrap_or(self.kind == SessionKind::Media);
                if pause {
                    out.push(Action::PauseMixers);
                }
            }
            Signal::Reset => {
                out.push(Action::Configure(self.kind));
                out.push(Action::Rebuild);
                // The interruption, if any, died with the server.
                if matches!(self.hold, Hold::Waiting | Hold::Lost) {
                    self.end(true, out);
                }
                self.drop_focus(out);
            }
        }
    }

    /// The interruption ended: tell the app, and play again or wait for it.
    fn end(&mut self, should_resume: bool, out: &mut Vec<Action>) {
        out.push(Action::Notify(Interruption::Ended { should_resume }));
        self.hold = if should_resume && self.policy.resume {
            Hold::None
        } else {
            Hold::Ready
        };
    }

    fn set_ducked(&mut self, duck: bool, out: &mut Vec<Action>) {
        if duck == self.ducked {
            return;
        }
        self.ducked = duck;
        out.push(Action::Duck(if duck { self.policy.duck } else { 1.0 }));
        out.push(Action::Notify(if duck {
            Interruption::Ducked
        } else {
            Interruption::Unducked
        }));
    }

    /// Give the focus back, if it's asked for.
    fn drop_focus(&mut self, out: &mut Vec<Action>) {
        if self.focus {
            self.focus = false;
            out.push(Action::AbandonFocus);
            // Nobody will say when to turn back up.
            self.set_ducked(false, out);
        }
    }

    /// Bring the focus and the outputs in line with the state.
    fn sync(&mut self, out: &mut Vec<Action>) {
        let playing = self.outputs > 0 && !self.background;
        let want_focus = playing && self.kind.takes_focus() && self.hold != Hold::Lost;
        if !want_focus {
            self.drop_focus(out);
        } else if !self.focus {
            self.focus = true;
            out.push(Action::RequestFocus(self.kind));
        }
        let held = self.hold != Hold::None && (self.policy.pause || self.system_stops);
        let paused = self.background || held;
        if paused != self.paused {
            self.paused = paused;
            out.push(Action::Pause(paused));
        }
    }
}

// ---- The process's session -------------------------------------------------------

static MACHINE: Mutex<Machine> = Mutex::new(Machine::new(cfg!(target_os = "ios")));

/// Held while an input's actions are carried out, so two inputs' actions
/// don't interleave.
static EXEC: Mutex<()> = Mutex::new(());

/// Identifies a handler [`on_interruption`] registered, to
/// [`remove_handler`] it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandlerId(u64);

type Callback = Box<dyn FnMut(Interruption) + Send>;

/// The handlers of [`on_interruption`], and the changes on their way to
/// them.
struct Handlers(Mutex<HandlerList>);

struct HandlerList {
    next_id: u64,
    list: Vec<(HandlerId, Callback)>,
    /// Changes not yet told, in order.
    queue: VecDeque<Interruption>,
    /// A thread is telling the handlers, with `list` taken out while they
    /// run. It tells what joins `queue` meanwhile too (a handler calling
    /// back into the session, another thread's change), so every handler
    /// hears every change, in order.
    telling: bool,
    /// Handlers removed while `list` was out.
    removed: Vec<HandlerId>,
}

impl HandlerList {
    /// Put back the handlers taken out to run, less those removed
    /// meanwhile; those added meanwhile come after.
    fn give_back(&mut self, out: &mut Vec<(HandlerId, Callback)>) {
        let removed = std::mem::take(&mut self.removed);
        out.retain(|(id, _)| !removed.contains(id));
        out.append(&mut self.list);
        self.list = std::mem::take(out);
    }
}

/// The handlers out being told; puts them back should one panic.
struct Telling<'a> {
    handlers: &'a Handlers,
    out: Vec<(HandlerId, Callback)>,
    done: bool,
}

impl Drop for Telling<'_> {
    fn drop(&mut self) {
        if !self.done {
            let mut h = lock(&self.handlers.0);
            h.give_back(&mut self.out);
            h.telling = false;
        }
    }
}

impl Handlers {
    const fn new() -> Self {
        Self(Mutex::new(HandlerList {
            next_id: 0,
            list: Vec::new(),
            queue: VecDeque::new(),
            telling: false,
            removed: Vec::new(),
        }))
    }

    fn add(&self, f: Callback) -> HandlerId {
        let mut h = lock(&self.0);
        let id = HandlerId(h.next_id);
        h.next_id += 1;
        h.list.push((id, f));
        id
    }

    /// Whether `id` was registered (and not removed yet).
    fn remove(&self, id: HandlerId) -> bool {
        let mut h = lock(&self.0);
        let before = h.list.len();
        h.list.retain(|(i, _)| *i != id);
        if h.list.len() != before {
            return true;
        }
        // Not in the list: out being told, unless it's gone already. It
        // isn't called again, and is dropped when the list comes back.
        if h.telling && id.0 < h.next_id && !h.removed.contains(&id) {
            h.removed.push(id);
            return true;
        }
        false
    }

    /// Tell every handler `events`, with nothing locked while one runs: it
    /// may call back into the session, or add and remove handlers.
    fn tell(&self, events: Vec<Interruption>) {
        {
            let mut h = lock(&self.0);
            h.queue.extend(events);
            if h.telling || h.queue.is_empty() {
                // Whoever is telling tells these too.
                return;
            }
            h.telling = true;
        }
        let mut telling = Telling {
            handlers: self,
            out: Vec::new(),
            done: false,
        };
        loop {
            let event = {
                let mut h = lock(&self.0);
                h.give_back(&mut telling.out);
                let Some(event) = h.queue.pop_front() else {
                    // Under the lock the queue was read with: a change
                    // queued after this finds nobody telling, and tells.
                    h.telling = false;
                    telling.done = true;
                    return;
                };
                telling.out = std::mem::take(&mut h.list);
                event
            };
            for (id, f) in &mut telling.out {
                if lock(&self.0).removed.contains(id) {
                    continue;
                }
                f(event);
            }
        }
    }
}

static HANDLERS: Handlers = Handlers::new();

/// The mixers playing through a device, to duck and pause.
static MIXERS: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

fn mixers() -> Vec<std::sync::Arc<Shared>> {
    let mut list = lock(&MIXERS);
    list.retain(|w| w.strong_count() > 0);
    list.iter().filter_map(Weak::upgrade).collect()
}

/// Take `input` in and do what it asks.
pub(crate) fn feed(input: Input) {
    let mut events = Vec::new();
    {
        let _exec = lock(&EXEC);
        let actions = lock(&MACHINE).step(input);
        for action in actions {
            match action {
                Action::Notify(event) => events.push(event),
                other => perform(other),
            }
        }
    }
    // With nothing locked: a handler may call back into the session.
    for event in &events {
        log(&format!("stipple: audio session: {event:?}"));
    }
    HANDLERS.tell(events);
}

fn perform(action: Action) {
    match action {
        Action::Pause(paused) => {
            log(if paused {
                "stipple: audio session: output stopped"
            } else {
                "stipple: audio session: output started"
            });
            super::output::set_paused_all(paused);
        }
        Action::Duck(gain) => {
            for m in mixers() {
                m.set_duck(gain);
            }
        }
        Action::PauseMixers => {
            for m in mixers() {
                m.set_paused(true);
            }
        }
        Action::Rebuild => super::output::rebuild_all(),
        Action::Reopen(usage) => {
            log(&format!(
                "stipple: audio session: outputs reopened as {usage:?}"
            ));
            super::output::reopen_all(usage);
        }
        Action::RequestFocus(_kind) => {
            #[cfg(target_os = "android")]
            crate::platform::backend::android::audio_focus::request(_kind);
        }
        Action::AbandonFocus => {
            #[cfg(target_os = "android")]
            crate::platform::backend::android::audio_focus::abandon();
        }
        Action::Configure(_kind) => {
            #[cfg(target_os = "ios")]
            super::output::configure_session(_kind);
        }
        Action::Notify(_) => {}
    }
}

/// On the phones' logs (the desktops have no session to report on).
fn log(_msg: &str) {
    #[cfg(target_os = "android")]
    crate::platform::backend::android::log(_msg);
    #[cfg(target_os = "ios")]
    eprintln!("{_msg}");
}

/// An output opened, mixing `mixer`.
pub(crate) fn output_opened(mixer: &std::sync::Arc<Shared>) {
    let ducked = {
        let m = lock(&MACHINE);
        m.ducked().then(|| m.policy().duck)
    };
    if let Some(gain) = ducked {
        mixer.set_duck(gain);
    }
    lock(&MIXERS).push(std::sync::Arc::downgrade(mixer));
    feed(Input::Opened);
}

/// An output closed.
pub(crate) fn output_closed() {
    feed(Input::Closed);
}

/// Whether the outputs are stopped (the app is in the background, or
/// interrupted): a new output starts that way.
pub(crate) fn output_paused() -> bool {
    lock(&MACHINE).paused()
}

/// Say what the app's sound is. Best set before the first
/// [`Audio`](super::Audio) opens; set later, it applies from then on: iOS's
/// category changes, and on Android the focus is asked for again as the new
/// kind and, when the kind plays as another stream usage, the open outputs'
/// streams are opened again as it (a gap of a few milliseconds in the
/// sound, the mix carrying on from where it was).
pub fn set_kind(kind: SessionKind) {
    feed(Input::Kind(kind));
}

/// The session's kind.
pub fn kind() -> SessionKind {
    lock(&MACHINE).kind()
}

/// Say what happens by itself when the output is interrupted.
pub fn set_policy(policy: InterruptionPolicy) {
    feed(Input::Policy(policy));
}

/// The policy in force.
pub fn policy() -> InterruptionPolicy {
    lock(&MACHINE).policy()
}

/// Call `f` at every change in the session, for the life of the process or
/// until [`remove_handler`] is given the id this returns (which an app that
/// listens for good can ignore). It runs on a thread of the system's (the
/// main thread, most often), after the policy has acted; it may call
/// anything in [`audio`](super), this module included. Handlers hear the
/// changes one at a time, in the order they happened and the order they
/// were registered.
pub fn on_interruption(f: impl FnMut(Interruption) + Send + 'static) -> HandlerId {
    HANDLERS.add(Box::new(f))
}

/// Stop calling a handler [`on_interruption`] registered, and drop it.
/// Once this returns the handler isn't called again (a call running on
/// another thread at that moment finishes); a handler may remove itself.
/// Returns whether there was such a handler: `false` for one removed
/// already.
///
/// ```no_run
/// use stipple::audio::session;
///
/// let id = session::on_interruption(|change| println!("{change:?}"));
/// // Later, when whatever was listening goes away:
/// session::remove_handler(id);
/// ```
pub fn remove_handler(id: HandlerId) -> bool {
    HANDLERS.remove(id)
}

/// Whether the output is interrupted: taken by the system, or given back
/// and waiting for [`resume`].
pub fn is_interrupted() -> bool {
    lock(&MACHINE).interrupted()
}

/// Whether the mix is turned down at the system's request.
pub fn is_ducked() -> bool {
    lock(&MACHINE).ducked()
}

/// Ask for the output back and play again: after an interruption the policy
/// (or the system) left to the app, or one with no end, when the user
/// presses play. The system may refuse (a call is still going on), which
/// reports [`Interruption::Began`] again. Does nothing when not interrupted.
pub fn resume() {
    feed(Input::Resume);
}

/// Tell the session what the system would. See [`Signal`].
#[doc(hidden)]
pub fn simulate(signal: Signal) {
    feed(Input::Signal(signal));
}

/// From the platform's observers.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn system(signal: Signal) {
    feed(Input::Signal(signal));
}

#[cfg(test)]
mod tests {
    use super::Action::*;
    use super::*;

    /// A handler that records what it hears under `name`.
    fn recorder(
        log: &std::sync::Arc<Mutex<Vec<(&'static str, Interruption)>>>,
        name: &'static str,
    ) -> Callback {
        let log = log.clone();
        Box::new(move |e| lock(&log).push((name, e)))
    }

    #[test]
    fn a_removed_handler_hears_nothing_more_and_the_others_carry_on() {
        use Interruption::{Began, Ducked, Unducked};
        let h = Handlers::new();
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let a = h.add(recorder(&log, "a"));
        let b = h.add(recorder(&log, "b"));
        assert_ne!(a, b);
        h.tell(vec![Began]);
        assert!(h.remove(a));
        // Once: the id is spent.
        assert!(!h.remove(a));
        h.tell(vec![Ducked]);
        // One registered later comes after, with an id of its own.
        let c = h.add(recorder(&log, "c"));
        assert!(c != a && c != b);
        h.tell(vec![Unducked]);
        assert_eq!(
            *lock(&log),
            [
                ("a", Began),
                ("b", Began),
                ("b", Ducked),
                ("b", Unducked),
                ("c", Unducked)
            ]
        );
        // An id that was never given out.
        assert!(!h.remove(HandlerId(99)));
        assert!(h.remove(b) && h.remove(c));
        h.tell(vec![Began]);
        assert_eq!(lock(&log).len(), 5);
        assert!(lock(&h.0).queue.is_empty() && !lock(&h.0).telling);
    }

    /// From inside a handler: removing itself, removing one not yet called
    /// for this change, adding one, and causing another change, which every
    /// handler left hears after this one, in order.
    #[test]
    fn handlers_can_remove_add_and_cause_changes_while_being_told() {
        use Interruption::{Began, Ducked, OutputRemoved};
        static H: Handlers = Handlers::new();
        let log = std::sync::Arc::new(Mutex::new(Vec::new()));
        let ids = std::sync::Arc::new(Mutex::new(Vec::<HandlerId>::new()));
        let (l, i) = (log.clone(), ids.clone());
        let first = H.add(Box::new(move |e| {
            lock(&l).push(("first", e));
            if e == Began {
                let ids = lock(&i).clone();
                // Itself, and the one after it, which hasn't heard `Began`.
                assert!(H.remove(ids[0]));
                assert!(H.remove(ids[1]));
                assert!(!H.remove(ids[1]));
                H.add(recorder(&l, "added"));
                // As `session::resume()` in a handler would.
                H.tell(vec![Ducked]);
                assert_eq!(lock(&l).len(), 1, "told after this change, not inside it");
            }
        }));
        let second = H.add(recorder(&log, "second"));
        H.add(recorder(&log, "third"));
        *lock(&ids) = vec![first, second];
        H.tell(vec![Began, OutputRemoved]);
        assert_eq!(
            *lock(&log),
            [
                ("first", Began),
                ("third", Began),
                ("third", OutputRemoved),
                ("added", OutputRemoved),
                ("third", Ducked),
                ("added", Ducked),
            ]
        );
        let h = lock(&H.0);
        assert_eq!(h.list.len(), 2);
        assert!(h.removed.is_empty() && !h.telling);
    }

    /// The public pair, on the process's session: an unplugged output is
    /// reported whatever state other tests leave the session in.
    #[test]
    fn on_interruption_gives_an_id_that_remove_handler_takes() {
        // The process's interruption tests share both the policy and the
        // handlers. An OutputRemoved here mustn't reach their listeners.
        let _lock = lock(&crate::platform::frame::SUSPEND_TEST_LOCK);
        let heard = std::sync::Arc::new(Mutex::new(0));
        let h = heard.clone();
        let id = on_interruption(move |e| {
            if e == Interruption::OutputRemoved {
                *lock(&h) += 1;
            }
        });
        // (The policy is told not to pause the mixers of other tests.)
        let kept = policy();
        set_policy(kept.pause_when_unplugged(false));
        simulate(Signal::OutputRemoved);
        let once = *lock(&heard);
        assert!(once >= 1);
        assert!(remove_handler(id));
        simulate(Signal::OutputRemoved);
        assert_eq!(*lock(&heard), once);
        assert!(!remove_handler(id));
        set_policy(kept);
    }

    fn sig(m: &mut Machine, s: Signal) -> Vec<Action> {
        m.step(Input::Signal(s))
    }

    /// A machine with one output open, in the foreground, focus asked for.
    fn playing(system_stops: bool) -> Machine {
        let mut m = Machine::new(system_stops);
        assert_eq!(m.step(Input::Opened), [RequestFocus(SessionKind::Game)]);
        m
    }

    const ENDED: Action = Notify(Interruption::Ended {
        should_resume: true,
    });

    #[test]
    fn an_interruption_stops_the_output_and_its_end_restarts_it() {
        let mut m = playing(false);
        assert_eq!(
            sig(&mut m, Signal::Began),
            [Notify(Interruption::Began), Pause(true)]
        );
        assert!(m.interrupted() && m.paused());
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED, Pause(false)]
        );
        assert!(!m.interrupted() && !m.paused());
        // An end with nothing begun says nothing.
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            []
        );
    }

    #[test]
    fn an_end_that_says_not_to_resume_waits_for_the_app() {
        let mut m = playing(true);
        sig(&mut m, Signal::Began);
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: false
                }
            ),
            [Notify(Interruption::Ended {
                should_resume: false
            })]
        );
        assert!(m.interrupted() && m.paused());
        // The focus was kept (the system gave it back), so resuming only
        // asks again and starts.
        assert_eq!(
            m.step(Input::Resume),
            [AbandonFocus, RequestFocus(SessionKind::Game), Pause(false)]
        );
        assert!(!m.interrupted());
        assert_eq!(m.step(Input::Resume), [], "nothing to resume");
    }

    #[test]
    fn nested_interruptions_are_one() {
        let mut m = playing(false);
        // A transient loss, then a loss for good on top of it.
        assert_eq!(
            sig(&mut m, Signal::Began),
            [Notify(Interruption::Began), Pause(true)]
        );
        assert_eq!(sig(&mut m, Signal::Began), []);
        assert_eq!(sig(&mut m, Signal::Lost), [AbandonFocus]);
        assert_eq!(sig(&mut m, Signal::Lost), []);
        // The end of the first one doesn't undo the second.
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            []
        );
        assert!(m.paused());
        assert_eq!(
            m.step(Input::Resume),
            [RequestFocus(SessionKind::Game), Pause(false)]
        );
        // Refused (the call goes on): interrupted again, for good.
        assert_eq!(
            sig(&mut m, Signal::Lost),
            [Notify(Interruption::Began), AbandonFocus, Pause(true)]
        );
    }

    #[test]
    fn ducking_turns_down_and_back_up() {
        let mut m = playing(false);
        assert_eq!(
            sig(&mut m, Signal::Duck(true)),
            [Duck(0.25), Notify(Interruption::Ducked)]
        );
        assert!(m.ducked() && !m.paused() && !m.interrupted());
        assert_eq!(sig(&mut m, Signal::Duck(true)), []);
        assert_eq!(
            m.step(Input::Policy(InterruptionPolicy::default().duck(0.5))),
            [Duck(0.5)]
        );
        assert_eq!(
            sig(&mut m, Signal::Duck(false)),
            [Duck(1.0), Notify(Interruption::Unducked)]
        );
        assert_eq!(sig(&mut m, Signal::Duck(false)), []);
    }

    #[test]
    fn a_duck_then_a_loss_then_the_gain() {
        let mut m = playing(false);
        sig(&mut m, Signal::Duck(true));
        assert_eq!(
            sig(&mut m, Signal::Began),
            [Notify(Interruption::Began), Pause(true)]
        );
        // Android's GAIN: both at once.
        assert_eq!(
            sig(&mut m, Signal::Duck(false)),
            [Duck(1.0), Notify(Interruption::Unducked)]
        );
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED, Pause(false)]
        );
    }

    #[test]
    fn giving_the_focus_up_while_ducked_turns_back_up() {
        let mut m = playing(false);
        sig(&mut m, Signal::Duck(true));
        assert_eq!(
            m.step(Input::Background(true)),
            [
                AbandonFocus,
                Duck(1.0),
                Notify(Interruption::Unducked),
                Pause(true)
            ]
        );
        assert!(!m.ducked());
    }

    #[test]
    fn the_background_stops_the_output_and_gives_the_focus_back() {
        let mut m = playing(false);
        assert_eq!(m.step(Input::Background(true)), [AbandonFocus, Pause(true)]);
        assert_eq!(m.step(Input::Background(true)), []);
        assert_eq!(
            m.step(Input::Background(false)),
            [RequestFocus(SessionKind::Game), Pause(false)]
        );
        assert_eq!(m.step(Input::Background(false)), []);
    }

    #[test]
    fn an_interruption_that_ends_in_the_background_starts_nothing_until_the_app_returns() {
        let mut m = playing(true);
        sig(&mut m, Signal::Began);
        assert_eq!(m.step(Input::Background(true)), [AbandonFocus]);
        assert!(m.paused());
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED]
        );
        assert!(m.paused() && !m.interrupted());
        assert_eq!(
            m.step(Input::Background(false)),
            [RequestFocus(SessionKind::Game), Pause(false)]
        );
    }

    #[test]
    fn an_interruption_begun_in_the_background_is_told_and_held() {
        let mut m = playing(true);
        m.step(Input::Background(true));
        assert_eq!(sig(&mut m, Signal::Began), [Notify(Interruption::Began)]);
        assert!(m.interrupted());
        // Still interrupted coming back (no end came: iOS doesn't promise
        // one): the return ends it.
        assert_eq!(
            m.step(Input::Background(false)),
            [ENDED, RequestFocus(SessionKind::Game), Pause(false)]
        );
        assert!(!m.interrupted());
    }

    #[test]
    fn coming_back_takes_the_output_again_after_a_loss_for_good() {
        let mut m = playing(false);
        assert_eq!(
            sig(&mut m, Signal::Lost),
            [Notify(Interruption::Began), AbandonFocus, Pause(true)]
        );
        assert_eq!(m.step(Input::Background(true)), []);
        assert_eq!(
            m.step(Input::Background(false)),
            [ENDED, RequestFocus(SessionKind::Game), Pause(false)]
        );
    }

    #[test]
    fn a_refusal_after_the_app_left_is_dropped() {
        let mut m = playing(false);
        m.step(Input::Background(true));
        assert_eq!(sig(&mut m, Signal::Lost), []);
        assert!(!m.interrupted());
    }

    #[test]
    fn a_policy_that_leaves_resuming_to_the_app() {
        let mut m = playing(false);
        m.step(Input::Policy(InterruptionPolicy::default().resume(false)));
        sig(&mut m, Signal::Began);
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED]
        );
        assert!(m.paused() && m.interrupted());
        // Nor does a trip to the background and back start it.
        m.step(Input::Background(true));
        assert_eq!(
            m.step(Input::Background(false)),
            [RequestFocus(SessionKind::Game)]
        );
        assert!(m.paused());
        assert_eq!(
            m.step(Input::Resume),
            [AbandonFocus, RequestFocus(SessionKind::Game), Pause(false)]
        );
        // Interrupted in the background and never told the end: the return
        // tells it, and still waits.
        sig(&mut m, Signal::Began);
        m.step(Input::Background(true));
        assert_eq!(
            m.step(Input::Background(false)),
            [ENDED, RequestFocus(SessionKind::Game)]
        );
        assert!(m.paused());
    }

    #[test]
    fn a_manual_policy_plays_on_where_the_system_lets_it() {
        // Android: the output keeps running through a loss of focus.
        let mut m = playing(false);
        m.step(Input::Policy(InterruptionPolicy::manual()));
        assert_eq!(sig(&mut m, Signal::Began), [Notify(Interruption::Began)]);
        assert!(m.interrupted() && !m.paused());
        assert_eq!(
            sig(&mut m, Signal::Duck(true)),
            [Duck(1.0), Notify(Interruption::Ducked)]
        );
        // iOS: the system stopped it, so it counts as stopped, and only
        // `resume` starts it.
        let mut m = playing(true);
        m.step(Input::Policy(InterruptionPolicy::manual()));
        assert_eq!(
            sig(&mut m, Signal::Began),
            [Notify(Interruption::Began), Pause(true)]
        );
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED]
        );
        assert!(m.paused());
        assert_eq!(
            m.step(Input::Resume),
            [AbandonFocus, RequestFocus(SessionKind::Game), Pause(false)]
        );
    }

    #[test]
    fn turning_the_pause_policy_off_mid_interruption_starts_the_output() {
        let mut m = playing(false);
        sig(&mut m, Signal::Began);
        assert_eq!(
            m.step(Input::Policy(InterruptionPolicy::default().pause(false))),
            [Pause(false)]
        );
    }

    #[test]
    fn unplugging_pauses_media_and_only_tells_a_game() {
        let mut m = playing(false);
        assert_eq!(
            sig(&mut m, Signal::OutputRemoved),
            [Notify(Interruption::OutputRemoved)]
        );
        m.step(Input::Kind(SessionKind::Media));
        assert_eq!(
            sig(&mut m, Signal::OutputRemoved),
            [Notify(Interruption::OutputRemoved), PauseMixers]
        );
        m.step(Input::Policy(
            InterruptionPolicy::default().pause_when_unplugged(false),
        ));
        assert_eq!(
            sig(&mut m, Signal::OutputRemoved),
            [Notify(Interruption::OutputRemoved)]
        );
        assert!(!m.paused(), "the output itself plays on");
    }

    #[test]
    fn the_kind_decides_the_focus() {
        let mut m = Machine::new(false);
        // Before any output: remembered, nothing to do.
        assert_eq!(m.step(Input::Kind(SessionKind::Ambient)), []);
        assert_eq!(m.step(Input::Opened), [], "ambient asks for no focus");
        assert_eq!(
            m.step(Input::Kind(SessionKind::Media)),
            [
                Configure(SessionKind::Media),
                Reopen(Usage::Media),
                RequestFocus(SessionKind::Media)
            ]
        );
        assert_eq!(
            m.step(Input::Kind(SessionKind::Transient)),
            [
                Configure(SessionKind::Transient),
                Reopen(Usage::Sonification),
                AbandonFocus,
                RequestFocus(SessionKind::Transient)
            ]
        );
        assert_eq!(m.step(Input::Kind(SessionKind::Transient)), []);
        assert_eq!(m.kind(), SessionKind::Transient);
    }

    /// A kind set while an output is open reaches the output: its stream
    /// is opened again when the new kind plays as another usage, before
    /// the focus is asked for as the new kind.
    #[test]
    fn a_kind_change_reopens_the_outputs_as_the_new_usage() {
        use SessionKind::{Ambient, Game, Media, Transient};
        let mut m = playing(false);
        assert_eq!(
            m.step(Input::Kind(Media)),
            [
                Configure(Media),
                Reopen(Usage::Media),
                AbandonFocus,
                RequestFocus(Media)
            ]
        );
        assert!(!m.paused(), "playing on");
        assert_eq!(
            m.step(Input::Kind(Transient)),
            [
                Configure(Transient),
                Reopen(Usage::Sonification),
                AbandonFocus,
                RequestFocus(Transient)
            ]
        );
        // Game and ambient sound are the same stream: only the focus
        // differs.
        assert_eq!(
            m.step(Input::Kind(Game)),
            [
                Configure(Game),
                Reopen(Usage::Game),
                AbandonFocus,
                RequestFocus(Game)
            ]
        );
        assert_eq!(
            m.step(Input::Kind(Ambient)),
            [Configure(Ambient), AbandonFocus]
        );
        assert_eq!(
            m.step(Input::Kind(Game)),
            [Configure(Game), RequestFocus(Game)]
        );
        // The same kind again: nothing.
        assert_eq!(m.step(Input::Kind(Game)), []);

        // While interrupted the streams are reopened too (stopped, as the
        // outputs are: no `Pause` comes of it), and the new kind's focus is
        // what is waited for; the end starts the output as ever.
        sig(&mut m, Signal::Began);
        assert!(m.paused());
        assert_eq!(
            m.step(Input::Kind(Media)),
            [
                Configure(Media),
                Reopen(Usage::Media),
                AbandonFocus,
                RequestFocus(Media)
            ]
        );
        assert!(m.paused() && m.interrupted());
        assert_eq!(
            sig(
                &mut m,
                Signal::Ended {
                    should_resume: true
                }
            ),
            [ENDED, Pause(false)]
        );

        // Ducked for the old kind's focus: back up, since that focus is
        // given back and nobody would say when.
        sig(&mut m, Signal::Duck(true));
        assert_eq!(
            m.step(Input::Kind(Game)),
            [
                Configure(Game),
                Reopen(Usage::Game),
                AbandonFocus,
                Duck(1.0),
                Notify(Interruption::Unducked),
                RequestFocus(Game)
            ]
        );

        // In the background the streams change (stopped) and no focus is
        // asked for until the app is back.
        m.step(Input::Background(true));
        assert_eq!(
            m.step(Input::Kind(Media)),
            [Configure(Media), Reopen(Usage::Media)]
        );
        assert_eq!(
            m.step(Input::Background(false)),
            [RequestFocus(Media), Pause(false)]
        );

        // With no output open there is nothing to reopen: the next one
        // opens as the kind.
        m.step(Input::Closed);
        assert_eq!(m.step(Input::Kind(Transient)), []);
        assert_eq!(m.kind().usage(), Usage::Sonification);
        assert_eq!(m.step(Input::Opened), [RequestFocus(Transient)]);
    }

    #[test]
    fn the_focus_follows_the_outputs() {
        let mut m = playing(false);
        assert_eq!(m.step(Input::Opened), [], "one focus for all of them");
        assert_eq!(m.step(Input::Closed), []);
        assert_eq!(m.step(Input::Closed), [AbandonFocus]);
        assert_eq!(m.step(Input::Closed), []);
        // An output opened while interrupted or in the background starts
        // stopped (`paused`), and asks for nothing in the background.
        m.step(Input::Background(true));
        assert_eq!(m.step(Input::Opened), []);
        assert!(m.paused());
    }

    #[test]
    fn a_reset_rebuilds_and_ends_the_interruption() {
        let mut m = playing(true);
        assert_eq!(
            sig(&mut m, Signal::Reset),
            [
                Configure(SessionKind::Game),
                Rebuild,
                AbandonFocus,
                RequestFocus(SessionKind::Game)
            ]
        );
        sig(&mut m, Signal::Began);
        assert_eq!(
            sig(&mut m, Signal::Reset),
            [
                Configure(SessionKind::Game),
                Rebuild,
                ENDED,
                AbandonFocus,
                RequestFocus(SessionKind::Game),
                Pause(false)
            ]
        );
    }
}

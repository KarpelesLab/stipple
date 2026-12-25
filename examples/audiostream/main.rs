//! `Audio::play_stream`: sound the app makes or decodes itself, written into
//! a stream as room comes free, played through the mixer like any voice. A
//! tune is made here a chunk at a time, at 44.1 kHz (so the mixer converts
//! it to the output's rate), as a decoder would hand over what it decoded.
//! The window shows the stream's clock, what of it is heard (the clock less
//! the output's latency) and the note being heard, which follows the sound;
//! Back and Forward seek (a flush, and the tune written again from there),
//! End lets what's written play out.
//!
//! `--selftest` plays it on the real output (with no sound device, the null
//! output) and checks, printing `audiostream selftest: ok` (CI runs it):
//! that a stream started paused holds, that the clock then keeps time with
//! the writer kept ahead on another thread and nothing runs dry, that a
//! flush moves the clock at once and it goes on from there, that pausing
//! holds the clock, that an ended stream plays out to its last frame, and
//! that a stopped voice closes its writer. `--expect-backend alsa` (or
//! `coreaudio`, `null`, ...) also fails unless that output opened.

use std::time::{Duration, Instant};
use stipple::audio::{Audio, Group, PlayParams, StreamClock, StreamWriter, Voice, note_frequency};
use stipple::prelude::*;

/// The stream's rate: not the output's (48 kHz on most), so the mixer
/// converts it as it plays.
const RATE: u32 = 44_100;

/// Frames made at a time, as a decoder hands them over.
const CHUNK: usize = 1024;

/// The tune: eighth notes at 120 bpm, sixteen of them, round and round.
const NOTES: [u8; 16] = [
    60, 64, 67, 72, 76, 72, 67, 64, 57, 60, 64, 69, 72, 69, 64, 60,
];
const NOTE_SECONDS: f64 = 0.25;

/// Which of the tune's notes plays at `t` seconds, and how far into it.
fn note_at(t: f64) -> (usize, f64) {
    let n = (t / NOTE_SECONDS).floor();
    (
        (n as u64 % NOTES.len() as u64) as usize,
        t - n * NOTE_SECONDS,
    )
}

/// Frame `frame` of the tune (stereo). Any frame can be made on its own,
/// so a seek is only a matter of where to start.
fn tune_frame(frame: u64) -> [f32; 2] {
    let (i, into) = note_at(frame as f64 / f64::from(RATE));
    let f = f64::from(note_frequency(NOTES[i]));
    // A 3 ms rise and a fall to nothing at the note's end: no click
    // between notes.
    let rest = 1.0 - into / NOTE_SECONDS;
    let env = (into / 0.003).min(1.0) * rest * rest;
    let s = (std::f64::consts::TAU * f * into).sin() * env * 0.3;
    // Every other note a little to the left, the others to the right.
    let (l, r) = if i % 2 == 0 { (1.0, 0.7) } else { (0.7, 1.0) };
    [(s * l) as f32, (s * r) as f32]
}

/// The tune playing: its voice, the writer it's made into, and where it
/// has got to.
struct Player {
    audio: Audio,
    voice: Voice,
    /// `None` once ended.
    writer: Option<StreamWriter>,
    clock: StreamClock,
    /// The next frame of the tune to write.
    next: u64,
    chunk: Vec<f32>,
}

impl Player {
    fn start(audio: &Audio, paused: bool) -> Player {
        let params = PlayParams::default().group(Group::MUSIC).paused(paused);
        let (voice, writer) = audio.play_stream(RATE, 2, params);
        Player {
            audio: audio.clone(),
            voice,
            clock: writer.clock(),
            writer: Some(writer),
            next: 0,
            chunk: Vec::with_capacity(CHUNK * 2),
        }
    }

    /// Make and write the tune a chunk at a time while there's room for a
    /// chunk; how many frames went in.
    fn pump(&mut self) -> usize {
        let Some(writer) = &mut self.writer else {
            return 0;
        };
        let mut written = 0;
        while writer.free_frames() >= CHUNK {
            self.chunk.clear();
            for k in 0..CHUNK as u64 {
                self.chunk.extend(tune_frame(self.next + k));
            }
            let frames = writer.write(&self.chunk) / 2;
            self.next += frames as u64;
            written += frames;
        }
        written
    }

    /// Go to `to` in the tune: drop what's written, and write from there.
    fn seek(&mut self, to: Duration) {
        self.flush(to);
        self.pump();
    }

    /// Drop what's written: the tune goes on from `to`.
    fn flush(&mut self, to: Duration) {
        if let Some(writer) = &mut self.writer {
            writer.flush(to);
            self.next = (to.as_secs_f64() * f64::from(RATE)).round() as u64;
        }
    }

    /// No more: what's written plays out, then the voice ends.
    fn end(&mut self) {
        if let Some(writer) = self.writer.take() {
            writer.end();
        }
    }

    /// What the output has taken of the tune.
    fn played(&self) -> Duration {
        self.clock.played()
    }

    /// What of it is being heard: the clock, less the output's latency.
    fn heard(&self) -> Duration {
        self.played().saturating_sub(self.audio.output_latency())
    }

    fn buffered(&self) -> Duration {
        self.writer
            .as_ref()
            .map_or(Duration::ZERO, StreamWriter::buffered)
    }
}

struct Demo {
    audio: Audio,
    player: Option<Player>,
}

impl Demo {
    fn new(audio: Audio) -> Self {
        let player = Player::start(&audio, false);
        let mut demo = Demo {
            audio,
            player: Some(player),
        };
        demo.tick();
        demo
    }

    /// Keep the stream written ahead (every 20 ms, from a timer: on the
    /// web there are no threads, so this is how it's fed there too).
    fn tick(&mut self) {
        if let Some(p) = &mut self.player {
            p.pump();
        }
    }

    fn toggle_pause(&mut self) {
        if let Some(p) = &self.player {
            if p.voice.is_paused() {
                p.voice.resume();
            } else {
                p.voice.pause();
            }
        }
    }

    fn skip(&mut self, seconds: f64) {
        if let Some(p) = &mut self.player {
            let to = (p.played().as_secs_f64() + seconds).max(0.0);
            p.seek(Duration::from_secs_f64(to));
        }
    }
}

fn view(state: &Demo, cx: &mut Cx<Demo>) -> Element {
    let theme = *cx.theme();
    let latency = state.audio.output_latency();
    let mut children = vec![
        heading(cx, "Audio stream"),
        label(
            cx,
            format!(
                "Output: {} at {} Hz, {:.0} ms of latency",
                state.audio.backend(),
                state.audio.rate(),
                latency.as_secs_f64() * 1000.0
            ),
        ),
        label(
            cx,
            format!(
                "A tune made at {RATE} Hz, written {CHUNK} frames at a time as room comes free"
            ),
        ),
    ];
    let playing = state.player.as_ref().filter(|p| p.voice.is_playing());
    match playing {
        Some(p) => {
            let (note, _) = note_at(p.heard().as_secs_f64());
            let keys: String = (0..NOTES.len())
                .map(|i| if i == note { '●' } else { '○' })
                .collect();
            children.push(label(
                cx,
                format!(
                    "Played {:.2} s · heard {:.2} s · {:.2} s written ahead · {} underruns",
                    p.played().as_secs_f64(),
                    p.heard().as_secs_f64(),
                    p.buffered().as_secs_f64(),
                    state.audio.stats().underruns
                ),
            ));
            let room = p.buffered().as_secs_f64() / 1.5;
            children.push(progress_bar(cx, room.min(1.0)));
            children.push(label(cx, format!("Heard now: {keys}")));
            children.push(
                row(vec![
                    button(
                        cx,
                        if p.voice.is_paused() {
                            "Resume"
                        } else {
                            "Pause"
                        },
                    )
                    .on_tap(cx, Demo::toggle_pause),
                    button(cx, "Back 2 s").on_tap(cx, |s| s.skip(-2.0)),
                    button(cx, "Forward 2 s").on_tap(cx, |s| s.skip(2.0)),
                    button(cx, "End").on_tap(cx, |s| {
                        if let Some(p) = &mut s.player {
                            p.end();
                        }
                    }),
                ])
                .gap(theme.spacing.sm),
            );
        }
        None => {
            children.push(label(cx, "Ended."));
            children.push(button(cx, "Play again").on_tap(cx, |s| {
                s.player = Some(Player::start(&s.audio, false));
                s.tick();
            }));
        }
    }
    panel(cx).children(children)
}

/// Check what a stream does on the real output.
fn selftest(expect_backend: Option<&str>) -> Result<String, String> {
    let audio = Audio::new();
    if let Some(want) = expect_backend
        && audio.backend() != want
    {
        return Err(format!("the output is {}, not {want}", audio.backend()));
    }
    let ms = Duration::from_millis;
    let frames = |d: Duration| (d.as_secs_f64() * f64::from(RATE)).round() as u64;
    let underruns = audio.stats().underruns;

    // Started paused and written ahead: nothing plays until it's resumed.
    let mut player = Player::start(&audio, true);
    let ahead = player.pump();
    if ahead < RATE as usize / 2 {
        return Err(format!("only {ahead} frames went in ahead"));
    }
    std::thread::sleep(ms(150));
    if player.played() != Duration::ZERO || player.pump() != 0 {
        return Err(format!("it played while held: {:?}", player.played()));
    }

    // Resumed, with the writer kept ahead on a thread of its own while
    // this one reads the clock.
    player.voice.resume();
    let start = Instant::now();
    let clock = player.clock.clone();
    let mut last = Duration::ZERO;
    let mut went_back = None;
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            while start.elapsed() < ms(1000) {
                player.pump();
                std::thread::sleep(ms(5));
            }
        });
        while !writer.is_finished() {
            let now = clock.played();
            if now < last {
                went_back = Some((last, now));
            }
            last = now;
            std::thread::sleep(ms(20));
        }
    });
    let elapsed = start.elapsed();
    let played = player.played();
    if let Some((was, now)) = went_back {
        return Err(format!("the clock went back from {was:?} to {now:?}"));
    }
    // Devices take a buffer ahead (the clock goes as far as it went), and
    // a loaded machine starts late: generous either way.
    if played < elapsed.mul_f64(0.5).saturating_sub(ms(100)) || played > elapsed + ms(500) {
        return Err(format!("{played:?} played in {elapsed:?}"));
    }
    let line = format!(
        "backend={} rate={} latency={:?}; {played:?} played in {elapsed:?}",
        audio.backend(),
        audio.rate(),
        audio.output_latency()
    );

    // A seek: the clock says where at once (nothing after the flush can
    // have played before it's written), and goes on from there.
    player.flush(Duration::from_secs(30));
    if player.played() != Duration::from_secs(30) {
        return Err(format!(
            "{line}; after a flush to 30 s the clock says {:?}",
            player.played()
        ));
    }
    let seeked = Instant::now();
    while seeked.elapsed() < ms(500) {
        player.pump();
        std::thread::sleep(ms(5));
    }
    let after = player.played();
    if after <= Duration::from_secs(30) || after > Duration::from_secs(31) {
        return Err(format!(
            "{line}; 0.5 s after the flush to 30 s the clock says {after:?}"
        ));
    }

    // Paused, the clock holds (once the buffer under way has played).
    player.voice.pause();
    std::thread::sleep(ms(200));
    let held = player.played();
    std::thread::sleep(ms(200));
    if player.played() != held {
        return Err(format!(
            "{line}; paused, the clock moved from {held:?} to {:?}",
            player.played()
        ));
    }
    player.voice.resume();

    // Ended: what was written plays out, to its last frame.
    player.pump();
    player.end();
    let ended = Instant::now();
    while player.voice.is_playing() && ended.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(ms(10));
    }
    if player.voice.is_playing() {
        return Err(format!("{line}; the stream didn't end"));
    }
    std::thread::sleep(ms(100));
    if frames(player.played()) != player.next {
        return Err(format!(
            "{line}; it ended at frame {}, not at the last one written, {}",
            frames(player.played()),
            player.next
        ));
    }
    let dry = audio.stats().underruns - underruns;
    if dry > 0 {
        return Err(format!("{line}; {dry} frames ran dry"));
    }

    // Stopped: the writer is closed and takes nothing.
    let mut other = Player::start(&audio, false);
    other.pump();
    other.voice.stop();
    let stopped = Instant::now();
    while other.voice.is_playing() && stopped.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(ms(10));
    }
    let writer = other.writer.as_mut().expect("not ended");
    if other.voice.is_playing() || !writer.is_closed() || writer.write(&[0.0; 2]) != 0 {
        return Err(format!("{line}; a stopped stream's writer is still open"));
    }
    Ok(format!(
        "{line}; flushed to 30 s and on to {after:?}; ended at frame {} of the tune",
        player.next
    ))
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        let expect = args
            .iter()
            .position(|a| a == "--expect-backend")
            .and_then(|i| args.get(i + 1))
            .cloned();
        match selftest(expect.as_deref()) {
            Ok(line) => println!("audiostream selftest: ok: {line}"),
            Err(line) => {
                println!("audiostream selftest: FAILED: {line}");
                std::process::exit(1);
            }
        }
        return;
    }
    let app = App::new(Demo::new(Audio::shared()), view)
        .title("Stipple Audio Stream")
        .logical_size(Size::new(620.0, 300.0));
    app.handle().every(Duration::from_millis(20), Demo::tick);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tune_has_no_step_between_notes() {
        let edge = (NOTE_SECONDS * f64::from(RATE)) as u64;
        for n in 1..20u64 {
            let at = n * edge;
            for f in at - 3..at + 3 {
                let (a, b) = (tune_frame(f), tune_frame(f + 1));
                assert!((a[0] - b[0]).abs() < 0.05, "frame {f}: {a:?} then {b:?}");
            }
        }
    }

    #[test]
    fn the_player_keeps_the_stream_written_ahead_offline() {
        let audio = Audio::offline(48_000);
        let mut player = Player::start(&audio, false);
        let first = player.pump();
        // The ring holds a power of two frames, about a second and a half.
        assert_eq!(first, 64 * CHUNK);
        assert_eq!(player.pump(), 0, "full");
        let mut out = vec![0.0; 2 * 48_000];
        audio.render(&mut out);
        assert!(out.iter().any(|x| x.abs() > 0.05), "it plays");
        // A second of the output is a second of the tune, near enough (the
        // mixer reads a few frames ahead).
        let played = player.played().as_secs_f64();
        assert!((played - 1.0).abs() < 0.001, "{played}");
        assert!(player.pump() >= 43 * CHUNK);
        player.seek(Duration::from_secs(10));
        // Nothing of the new place has played: the clock says where it is.
        assert_eq!(player.played(), Duration::from_secs(10));
        assert_eq!(player.next, 10 * u64::from(RATE) + 64 * CHUNK as u64);
        audio.render(&mut out);
        let played = player.played().as_secs_f64();
        assert!((played - 11.0).abs() < 0.001, "{played}");
        assert_eq!(audio.stats().underruns, 0);
    }

    #[test]
    fn the_window_renders() {
        let mut app =
            App::new(Demo::new(Audio::offline(48_000)), view).logical_size(Size::new(620.0, 300.0));
        let frame = app.render_once();
        assert_eq!(frame.size().width, 620);
    }
}

// In the browser, `web.rs` builds this file as a library and the page
// runs `main`'s app (on the web, `App::run` hands it to the page).
stipple::web_app!(main);

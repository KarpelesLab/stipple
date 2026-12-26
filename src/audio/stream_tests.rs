//! Streams the app writes ([`Audio::play_stream`]): the ring and its
//! back-pressure, the end, flushes, the clock, starting held, and that no
//! break clicks. All on an offline mixer, exactly.

use super::feed::FedConsumer;
use super::stream::{Ring, StreamClock};
use super::*;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

const RATE: u32 = 48_000;

/// Render `frames` frames from an offline mixer.
fn render(audio: &Audio, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; frames * 2];
    assert!(audio.render(&mut out));
    out
}

/// Interleaved stereo, each frame its own value (left positive, right
/// negative, exact in `f32` and well inside full scale), from frame `from`.
fn ramp(from: usize, frames: usize) -> Vec<f32> {
    (from..from + frames)
        .flat_map(|i| {
            let x = (i + 1) as f32 / 1_048_576.0;
            [x, -x]
        })
        .collect()
}

/// A stereo sine at `freq`, `amp`, from frame `from`.
fn sine(from: usize, frames: usize, freq: f32, amp: f32) -> Vec<f32> {
    (from..from + frames)
        .flat_map(|i| {
            let s = (i as f32 * freq / RATE as f32 * std::f32::consts::TAU).sin() * amp;
            [s, s]
        })
        .collect()
}

fn left(out: &[f32]) -> Vec<f32> {
    out.chunks(2).map(|f| f[0]).collect()
}

/// The largest step between neighbouring samples of the left channel.
fn largest_step(out: &[f32]) -> f32 {
    left(out)
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

fn frames(d: Duration, rate: u32) -> u64 {
    (d.as_secs_f64() * f64::from(rate)).round() as u64
}

#[test]
fn a_written_stream_plays_exactly_and_ends_after_it_ends() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let samples = ramp(0, 1000);
    assert_eq!(writer.write(&samples), 2000);
    assert_eq!(
        writer.buffered(),
        Duration::from_secs_f64(1000.0 / 48_000.0)
    );
    let out = render(&audio, 600);
    assert_eq!(out, samples[..1200], "the samples as written");
    assert!(voice.is_playing(), "not ended: more may come");
    writer.end();
    let out = render(&audio, 600);
    assert_eq!(out[..800], samples[1200..]);
    assert!(out[800..].iter().all(|&x| x == 0.0));
    assert!(!voice.is_playing(), "it ends once what was written played");
    assert_eq!(voice.position(), Duration::from_secs_f64(1000.0 / 48_000.0));
    assert_eq!(audio.stats().underruns, 0);
    assert_eq!(audio.stats().voices, 0);
}

#[test]
fn dropping_the_writer_ends_the_stream_too() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 1, PlayParams::default());
    writer.write(&[0.5; 300]);
    drop(writer);
    let out = render(&audio, 400);
    assert!(out[..600].iter().all(|&x| x != 0.0));
    assert!(out[600..].iter().all(|&x| x == 0.0));
    assert!(!voice.is_playing());
}

#[test]
fn channels_play_as_a_sounds_do() {
    // Mono pans as a mono sound: at the centre, -3 dB each side.
    let audio = Audio::offline(RATE);
    let (_v, mut writer) = audio.play_stream(RATE, 1, PlayParams::default());
    writer.write(&[1.0; 16]);
    let out = render(&audio, 1);
    assert!((out[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    assert!((out[1] - out[0]).abs() < 1e-6);
    // Six channels are 5.1 (L R C LFE Ls Rs), folded down to stereo: the
    // centre and the surrounds at -3 dB into their side, the LFE dropped,
    // scaled by 1 + √2. A NaN plays as silence.
    let audio = Audio::offline(RATE);
    let (_v, mut writer) = audio.play_stream(RATE, 6, PlayParams::default());
    let six = [
        0.25,
        -0.5,
        0.3,
        0.9,
        0.2,
        0.1,
        f32::NAN,
        f32::INFINITY,
        0.0,
        0.9,
        0.0,
        0.0,
    ];
    assert_eq!(writer.write(&six), 12);
    assert_eq!(writer.write(&six[..5]), 0, "no whole frame");
    let out = render(&audio, 2);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let k = 1.0 / (1.0 + 2.0 * h);
    let want = [
        k * (0.25 + h * 0.3 + h * 0.2),
        k * (-0.5 + h * 0.3 + h * 0.1),
    ];
    assert!(
        (out[0] - want[0]).abs() < 1e-6 && (out[1] - want[1]).abs() < 1e-6,
        "{out:?}, not {want:?}"
    );
    assert_eq!(&out[2..], [0.0, 0.0]);
}

#[test]
fn the_writer_takes_what_there_is_room_for() {
    let audio = Audio::offline(RATE);
    let (_voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let room = writer.free_frames();
    // About a second, whatever the rate.
    assert!((RATE as usize..2 * RATE as usize).contains(&room), "{room}");
    let lots = ramp(0, room + 500);
    let taken = writer.write(&lots);
    assert_eq!(taken, 2 * room, "as much as fits, in whole frames");
    assert_eq!(writer.free_frames(), 0);
    assert_eq!(writer.write(&lots[taken..]), 0);
    // The output takes 1000, and the three the mixer reads ahead.
    let out = render(&audio, 1000);
    assert_eq!(out, lots[..2000]);
    assert_eq!(writer.free_frames(), 1003);
    // The 500 left over fit now.
    assert_eq!(writer.write(&lots[taken..]), 1000);
    assert_eq!(writer.free_frames(), 503);
    // They play on from where the first write stopped: all of it, short of
    // the three the mixer reads ahead (which would run dry).
    let played = room + 500 - 1000 - 3;
    let out = render(&audio, played);
    assert_eq!(out[..], lots[2000..2000 + 2 * played]);
    assert_eq!(audio.stats().underruns, 0);

    // At another rate the room is still about a second.
    let (_v, writer) = audio.play_stream(8_000, 1, PlayParams::default());
    assert!((8_000..16_000).contains(&writer.free_frames()));
}

#[test]
fn a_stopped_voice_closes_its_writer() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    writer.write(&ramp(0, 100));
    assert!(!writer.is_closed());
    voice.stop();
    render(&audio, 512);
    assert!(!voice.is_playing());
    assert!(writer.is_closed());
    assert_eq!(writer.write(&ramp(0, 100)), 0, "takes nothing");
    assert_eq!(writer.free_frames(), 0);
}

#[test]
fn started_paused_it_holds_its_first_frame_until_resumed() {
    let audio = Audio::offline(RATE);
    let params = PlayParams::default().paused(true);
    assert!(params.paused);
    let (voice, mut writer) = audio.play_stream(RATE, 2, params);
    assert!(voice.is_paused());
    let samples = ramp(0, 4800);
    writer.write(&samples);
    let clock = writer.clock();
    let out = render(&audio, 2400);
    assert!(out.iter().all(|&x| x == 0.0), "held");
    assert_eq!(clock.played(), Duration::ZERO);
    assert_eq!(
        writer.buffered(),
        Duration::from_millis(100),
        "nothing taken"
    );
    voice.resume();
    let out = render(&audio, 2400);
    assert_eq!(out, samples[..4800], "from its first frame");
    // A paused sound in memory starts held the same way.
    let s = Sound::from_samples(RATE, 2, ramp(0, 10));
    let v = audio.play(&s, PlayParams::default().paused(true));
    assert!(v.is_paused());
    let out = render(&audio, 10);
    assert_eq!(out, samples[4800..4820], "the stream alone");
}

#[test]
fn the_clock_counts_the_streams_frames_the_output_took() {
    let audio = Audio::offline(RATE);
    // At half the output's rate.
    let (voice, mut writer) = audio.play_stream(RATE / 2, 2, PlayParams::default());
    let clock = writer.clock();
    assert_eq!(clock.played(), Duration::ZERO);
    // Nothing written yet: silence, not counted, and no underrun.
    render(&audio, 480);
    assert_eq!(clock.played(), Duration::ZERO);
    assert_eq!(audio.stats().underruns, 0);
    writer.write(&ramp(0, 1200));
    render(&audio, 2000);
    // 1000 frames at half the rate (the frames the mixer read ahead are the
    // silence from before anything was written).
    assert_eq!(frames(clock.played(), RATE / 2), 1000);
    assert_eq!(voice.position(), clock.played());
    // Run dry: what plays is silence, not counted, and an underrun.
    render(&audio, 4800);
    assert_eq!(frames(clock.played(), RATE / 2), 1200);
    assert!(audio.stats().underruns > 0);
    // Paused, its group paused, the mixer paused: nothing taken.
    writer.write(&ramp(0, 1200));
    voice.pause();
    render(&audio, 480);
    voice.resume();
    audio.pause_group(Group::EFFECTS);
    render(&audio, 480);
    audio.resume_group(Group::EFFECTS);
    audio.pause_all();
    render(&audio, 480);
    audio.resume_all();
    assert_eq!(frames(clock.played(), RATE / 2), 1200);
    render(&audio, 480);
    assert_eq!(frames(clock.played(), RATE / 2), 1200 + 240);
}

#[test]
fn a_flush_drops_whats_written_and_moves_the_clock_without_a_click() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let clock = writer.clock();
    // Half a second of a 440 Hz sine, a fifth of it played.
    writer.write(&sine(0, 24_000, 440.0, 0.5));
    let before = render(&audio, 4800);
    let calm = largest_step(&before);
    assert!(calm > 0.02 && calm < 0.03, "{calm}");
    // A seek: to 10 s, and the stream there written at once (a sine in
    // another phase, so it doesn't follow on).
    writer.flush(Duration::from_secs(10));
    assert_eq!(clock.played(), Duration::from_secs(10), "at once");
    assert_eq!(voice.position(), Duration::from_secs(10));
    let room = writer.free_frames();
    assert_eq!(room, writer.ring().capacity_frames(), "all of it free");
    writer.write(&sine(1234, 9600, 440.0, 0.5));
    let mut out = before[before.len() - 2..].to_vec();
    out.extend(render(&audio, 4800));
    // No jump: the frame before fades out as the new ones fade in.
    assert!(
        largest_step(&out) < calm * 1.5,
        "{} vs {calm}",
        largest_step(&out)
    );
    // Past the fade, the new frames as written: the 4800 rendered are
    // three the mixer had read ahead, then the new ones from their first.
    let new = sine(1234, 9600, 440.0, 0.5);
    let tail = &out[out.len() - 2000..];
    let want = &new[2 * (4797 - 1000)..2 * 4797];
    assert!(tail.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6));
    // The clock goes on from 10 s.
    assert_eq!(frames(clock.played(), RATE), 10 * 48_000 + 4800);
    assert_eq!(audio.stats().underruns, 0, "the seek isn't an underrun");

    // A flush with nothing written after it: the sound fades out, then
    // silence, which isn't an underrun either; the next frames fade in.
    writer.flush(Duration::from_secs(3));
    let mut out = render(&audio, 2400);
    assert!(out[out.len() - 1000..].iter().all(|&x| x == 0.0));
    assert_eq!(clock.played(), Duration::from_secs(3));
    assert_eq!(audio.stats().underruns, 0);
    writer.write(&sine(0, 4800, 440.0, 0.5));
    out.extend(render(&audio, 2400));
    assert!(largest_step(&out) < calm * 1.5, "{}", largest_step(&out));
    assert_eq!(frames(clock.played(), RATE), 3 * 48_000 + 2400);
}

#[test]
fn running_dry_fades_out_and_in_again() {
    let audio = Audio::offline(RATE);
    let (_voice, mut writer) = audio.play_stream(RATE, 1, PlayParams::default().pan(-1.0));
    writer.write(&[0.5; 1000]);
    let out = render(&audio, 2000);
    let l = left(&out);
    assert!((l[996] - 0.5).abs() < 1e-6);
    // Then a line down to silence over 5 ms (240 frames), not a step.
    assert!(largest_step(&out) < 0.5 / 200.0, "{}", largest_step(&out));
    assert!(l[1000..1240].iter().any(|&x| x > 0.1));
    assert!(l[1300..].iter().all(|&x| x == 0.0));
    let dry = audio.stats().underruns;
    assert!(dry >= 900, "{dry}");
    // More comes: it rises over as long.
    writer.write(&[0.5; 1000]);
    let out = render(&audio, 600);
    assert!(largest_step(&out) < 0.5 / 200.0, "{}", largest_step(&out));
    assert!((left(&out)[500] - 0.5).abs() < 1e-6);
}

#[test]
fn a_flush_while_held_starts_exactly_on_the_new_frames() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let clock = writer.clock();
    writer.write(&ramp(0, 9600));
    render(&audio, 2400);
    voice.pause();
    render(&audio, 256);
    let held = clock.played();
    // Seek while held: the clock says where at once, and the room is free
    // to write the new place before it carries on.
    writer.flush(Duration::from_secs(5));
    assert_eq!(clock.played(), Duration::from_secs(5));
    let new = ramp(100_000, 4800);
    assert_eq!(writer.write(&new), 9600);
    render(&audio, 256);
    assert_eq!(clock.played(), Duration::from_secs(5));
    voice.resume();
    let out = render(&audio, 2400);
    assert_eq!(out, new[..4800], "no frame from before, no fade");
    assert_eq!(frames(clock.played(), RATE), 5 * 48_000 + 2403);
    assert!(held < Duration::from_secs(1));

    // Held and resumed again before the output came by: the same.
    voice.pause();
    render(&audio, 256);
    writer.flush(Duration::from_secs(7));
    let new = ramp(200_000, 4800);
    writer.write(&new);
    voice.resume();
    let out = render(&audio, 2400);
    assert_eq!(out, new[..4800]);
}

#[test]
fn a_flush_before_the_first_frame_sets_where_the_stream_starts() {
    let audio = Audio::offline(RATE);
    let (_voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let clock = writer.clock();
    writer.flush(Duration::from_secs(60));
    assert_eq!(clock.played(), Duration::from_secs(60));
    let samples = ramp(0, 1000);
    writer.write(&samples);
    let out = render(&audio, 500);
    assert_eq!(out, samples[..1000], "no fade: nothing played before");
    assert_eq!(frames(clock.played(), RATE), 60 * 48_000 + 503);
}

/// The reader on its own: which of the stream's frames each frame read is,
/// across flushes made before, after and while it reads.
#[test]
fn the_reader_follows_each_flush_to_the_frame() {
    let ring = Ring::new(4096);
    let mut c = FedConsumer::new(ring.clone(), RATE);
    let underruns = AtomicU64::new(0);
    let clock = StreamClock::new(ring.clone(), RATE);
    let at = |c: &mut FedConsumer| {
        c.publish(0, 1);
        frames(clock.played(), RATE)
    };
    ring.push(&ramp(0, 100));
    for _ in 0..10 {
        c.next(&underruns).unwrap();
    }
    assert_eq!(at(&mut c), 10);
    // Flushed with 90 unread: they go, and the next written is frame 500.
    ring.flush(500);
    assert!(c.flushed());
    assert_eq!(ring.len_frames(), 0);
    ring.push(&ramp(0, 5));
    c.next(&underruns).unwrap();
    assert!(!c.flushed());
    assert_eq!(at(&mut c), 501);
    // Flushed with nothing unread: the next written is frame 0.
    for _ in 0..4 {
        c.next(&underruns).unwrap();
    }
    ring.flush(0);
    ring.push(&ramp(0, 5));
    c.next(&underruns).unwrap();
    assert_eq!(at(&mut c), 1);
    // Two flushes before it reads: the last counts.
    ring.push(&ramp(0, 5));
    ring.flush(1000);
    ring.push(&ramp(0, 5));
    ring.flush(2000);
    ring.push(&ramp(0, 5));
    c.next(&underruns).unwrap();
    assert_eq!(at(&mut c), 2001);
    assert_eq!(underruns.load(std::sync::atomic::Ordering::Relaxed), 0);
}

/// The frequency of `x`, from its rising zero crossings between the first
/// and the last.
fn pitch(x: &[f32], rate: u32) -> f64 {
    let rising: Vec<f64> = x
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f64 + f64::from(-w[0] / (w[1] - w[0])))
        .collect();
    assert!(rising.len() > 10, "a tone, not silence");
    let span = rising[rising.len() - 1] - rising[0];
    (rising.len() - 1) as f64 / span * f64::from(rate)
}

/// A stream at tempo 2 plays twice as fast at its pitch, its clock moving
/// on at twice the output's pace; a change of tempo carries on from there.
#[test]
fn a_stream_at_a_tempo_keeps_its_pitch_and_its_clock_follows_the_tempo() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default().tempo(2.0));
    let clock = writer.clock();
    let tone = sine(0, 2 * RATE as usize, 440.0, 0.5);
    assert_eq!(writer.write(&tone[..RATE as usize * 2]), RATE as usize * 2);
    let out = render(&audio, 12_000);
    // A quarter of a second heard is half a second of the stream (and the
    // three frames the interpolation reads ahead, at the tempo).
    let heard = clock.played().as_secs_f64();
    let want = (12_000.0 + 3.0) * 2.0 / f64::from(RATE);
    assert!((heard - want).abs() < 1e-4, "{heard} s, not {want}");
    let f = pitch(&left(&out)[2400..], RATE);
    assert!((f - 440.0).abs() < 440.0 * 0.01, "{f} Hz");
    // Slower: the sequence playing finishes at 2 (30 ms at most), then 0.5.
    voice.set_tempo(0.5);
    let before = clock.played();
    render(&audio, 4800);
    let moved = (clock.played() - before).as_secs_f64();
    assert!(
        (0.05 - 1e-4..=0.05 + 0.03 * 1.5 + 1e-3).contains(&moved),
        "0.1 s heard moved it {moved} s"
    );
    let before = clock.played();
    let out = render(&audio, 4800);
    let moved = (clock.played() - before).as_secs_f64();
    assert!(
        (moved - 0.05).abs() < 1e-4,
        "0.1 s at 0.5 moved it {moved} s"
    );
    let f = pitch(&left(&out), RATE);
    assert!((f - 440.0).abs() < 440.0 * 0.01, "{f} Hz at 0.5");
    assert_eq!(audio.stats().underruns, 0);
}

/// A voice started at tempo 1 plays through exactly until a tempo is
/// asked for; from then on its stretcher plays it.
#[test]
fn a_tempo_asked_for_later_takes_over_from_where_the_stream_is() {
    let audio = Audio::offline(RATE);
    let (voice, mut writer) = audio.play_stream(RATE, 2, PlayParams::default());
    let clock = writer.clock();
    let samples = sine(0, RATE as usize, 440.0, 0.5);
    writer.write(&samples);
    let out = render(&audio, 4800);
    assert_eq!(out, samples[..9600], "through, exactly");
    voice.set_tempo(1.5);
    let before = clock.played();
    let out = render(&audio, 9600);
    let moved = (clock.played() - before).as_secs_f64();
    assert!(
        (moved - 0.3).abs() < 1e-4,
        "0.2 s at 1.5 moved it {moved} s"
    );
    // No click where it took over: no step steeper than the tone's own.
    let steepest = 0.5 * 440.0 / RATE as f32 * std::f32::consts::TAU;
    let mut joined = left(&samples[..9600]);
    joined.extend(left(&out));
    let worst = joined
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < steepest * 1.5, "a step of {worst}");
    // Back to 1: through again, the clock at the output's pace.
    voice.set_tempo(1.0);
    render(&audio, 4800);
    let before = clock.played();
    render(&audio, 4800);
    let moved = (clock.played() - before).as_secs_f64();
    assert!((moved - 0.1).abs() < 1e-4, "{moved} s");
}

/// A sound in memory at a tempo: its position is its own time, and it ends
/// when it has all been heard.
#[test]
fn a_sound_at_a_tempo_ends_in_its_time_over_the_tempo() {
    let audio = Audio::offline(RATE);
    let tone = Sound::tone(Waveform::Sine, 440.0, Duration::from_secs(1));
    let voice = audio.play(&tone, PlayParams::default().tempo(2.0));
    render(&audio, 12_000);
    let at = voice.position().as_secs_f64();
    assert!((at - 0.5).abs() < 1e-3, "at {at} s after 0.25 s heard");
    render(&audio, 11_000);
    assert!(voice.is_playing(), "not over before 0.5 s heard");
    render(&audio, 2_400);
    assert!(!voice.is_playing(), "over by 0.55 s heard");
}

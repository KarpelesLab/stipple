//! A video's sound: the committed clips' audio tracks decoded, and the
//! picture following the sound's clock.
//!
//! The `tones-*` clips are the `bars-*` ones (a second at 10 frames per
//! second) with a mono audio track: 440 Hz for half a second, then 880 Hz,
//! so what is heard says where in the clip it comes from. The Matroska
//! ones carry the MPEG-2 picture, which decodes in software everywhere; the
//! MP4 ones the H.264 picture, so only their audio track is read here.
//!
//! The AAC ones: `tones-aac.mkv` and `tones-aac.mp4` (ffmpeg's AAC-LC, the
//! MP4's edit list putting its priming before zero), `tones-aac-frag.mp4`
//! (the same track alone in fragmented MP4, without an edit list), and two from fdkaac
//! at 32 kHz: `tones-heaac.mp4` (HE-AAC, its configuration signalling SBR)
//! and `tones-heaacv2.mp4` (HE-AAC v2, its configuration and its sample
//! entry rewritten to say what an implicitly signalled stream's say: AAC-LC
//! at 16 kHz, one channel).
//!
//! The AC-3 ones, ffmpeg's encoders at 32 kHz (the lowest AC-3 has), the
//! MPEG-2 picture with the one, the H.264 one with the other:
//!
//! ```text
//! ffmpeg -i tones-pcm.mkv -c:v copy -c:a ac3 -ar 32000 -b:a 32k -bitexact tones-ac3.mkv
//! ffmpeg -i tones-aac.mp4 -i tones-pcm.mkv -map 0:v -map 1:a -c:v copy \
//!     -c:a eac3 -ar 32000 -b:a 32k -bitexact tones-eac3.mp4
//! ```
//!
//! Nothing here plays through a device or waits for the clock: each video
//! plays through an offline mixer the test renders, and the frames shown
//! are checked against how much sound was rendered.

use super::sound::{Sound, TrackStream};
use super::*;
use crate::audio::{Audio, Group, Order, PcmStream, Speakers};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const PCM: &[u8] = include_bytes!("testdata/tones-pcm.mkv");
const AAC: &[u8] = include_bytes!("testdata/tones-aac.mkv");

/// The offline mixer's rate.
const RATE: u32 = 48_000;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The pitch of `samples` (one channel), from its zero crossings.
fn pitch(samples: &[f32], rate: u32) -> f64 {
    let crossings = samples
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    crossings as f64 / 2.0 / (samples.len() as f64 / f64::from(rate))
}

fn assert_pitch(samples: &[f32], rate: u32, want: f64, what: &str) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.1, "{what}: silent (peak {peak})");
    let got = pitch(samples, rate);
    assert!(
        (got - want).abs() < want * 0.06,
        "{what}: {got:.0} Hz, not about {want} Hz"
    );
}

/// A clip's audio track from `at`, decoded whole: (one channel, its rate).
fn decode(clip: &'static [u8], at: Duration) -> (Vec<f32>, u32) {
    let mut s = TrackStream::open(&Source::Bytes(clip.into()), at).unwrap();
    let mut out = Vec::new();
    while let Some(chunk) = s.next_chunk().unwrap() {
        // Each chunk's channels, as the mixer reads them: HE-AAC v2 joined
        // mid-way is mono until the decoder reads its parametric stereo.
        let ch = usize::from(s.channels());
        out.extend(chunk.chunks(ch).map(|f| f[0]));
    }
    (out, s.rate())
}

/// The track is the clip's second of sound, the right pitch in each half,
/// and from a time on it starts there.
fn check_track(clip: &'static [u8], name: &str) {
    let (all, rate) = decode(clip, Duration::ZERO);
    let secs = all.len() as f64 / f64::from(rate);
    // (An MP3 or Opus encoder pads its last frame.)
    assert!((secs - 1.0).abs() < 0.15, "{name}: {secs} s of sound");
    let at = |t: f64| (t * f64::from(rate)) as usize;
    assert_pitch(
        &all[at(0.1)..at(0.4)],
        rate,
        440.0,
        &format!("{name}, early"),
    );
    assert_pitch(
        &all[at(0.6)..at(0.9)],
        rate,
        880.0,
        &format!("{name}, late"),
    );

    let (tail, rate) = decode(clip, ms(700));
    let secs = tail.len() as f64 / f64::from(rate);
    assert!((secs - 0.3).abs() < 0.15, "{name} from 0.7 s: {secs} s");
    assert_pitch(
        &tail[at(0.05)..at(0.2)],
        rate,
        880.0,
        &format!("{name}, sought"),
    );
    // Across the change of pitch: 0.2 s of the first tone, then the second.
    let (mid, rate) = decode(clip, ms(300));
    assert_pitch(
        &mid[at(0.03)..at(0.15)],
        rate,
        440.0,
        &format!("{name}, mid"),
    );
    assert_pitch(&mid[at(0.3)..at(0.5)], rate, 880.0, &format!("{name}, mid"));
}

#[test]
fn a_pcm_track_decodes_from_any_time() {
    check_track(PCM, "PCM in Matroska");
    check_track(include_bytes!("testdata/tones-pcm.mp4"), "PCM in MP4");
}

#[cfg(feature = "audio")]
#[test]
fn compressed_tracks_decode_from_any_time() {
    check_track(include_bytes!("testdata/tones-ac3.mkv"), "AC-3 in Matroska");
    check_track(include_bytes!("testdata/tones-eac3.mp4"), "E-AC-3 in MP4");
    check_track(
        include_bytes!("testdata/tones-opus.mkv"),
        "Opus in Matroska",
    );
    check_track(
        include_bytes!("testdata/tones-vorbis.mkv"),
        "Vorbis in Matroska",
    );
    check_track(
        include_bytes!("testdata/tones-flac.mkv"),
        "FLAC in Matroska",
    );
    check_track(include_bytes!("testdata/tones-mp3.mkv"), "MP3 in Matroska");
    check_track(include_bytes!("testdata/tones-mp3.mp4"), "MP3 in MP4");
    check_track(include_bytes!("testdata/tones-opus.mp4"), "Opus in MP4");
    check_track(include_bytes!("testdata/tones-flac.mp4"), "FLAC in MP4");
    check_track(AAC, "AAC in Matroska");
    check_track(include_bytes!("testdata/tones-aac.mp4"), "AAC in MP4");
    check_track(
        include_bytes!("testdata/tones-aac-frag.mp4"),
        "AAC in fragmented MP4",
    );
    check_track(include_bytes!("testdata/tones-heaac.mp4"), "HE-AAC in MP4");
    check_track(
        include_bytes!("testdata/tones-heaacv2.mp4"),
        "HE-AAC v2 in MP4",
    );
}

/// A 5.1 clip: a sine in each channel (L R C LFE Ls Rs) at 0.1 to 0.6.
struct FiveOne {
    /// Its rate, and how long it lasts.
    rate: u32,
    secs: f64,
    /// Each channel's pitch.
    pitch: [f64; 6],
    /// How far the peaks decoded may be from the sines'.
    within: f32,
}

/// `surround-pcm.mkv` and `surround-flac.mkv`: a quarter of a second of
/// 5.1 at 8 kHz alone in Matroska, a 440 Hz sine in each channel at 0.1
/// to 0.6:
///
/// ```text
/// ffmpeg -f lavfi -i "aevalsrc=exprs=0.1*sin(2*PI*440*t)|0.2*sin(2*PI*440*t)|\
///   0.3*sin(2*PI*440*t)|0.4*sin(2*PI*440*t)|0.5*sin(2*PI*440*t)|\
///   0.6*sin(2*PI*440*t):c=5.1:s=8000:d=0.25" -c:a pcm_s16le -bitexact surround-pcm.mkv
/// ```
///
/// (and `-c:a flac` for the other).
const LOSSLESS: FiveOne = FiveOne {
    rate: 8_000,
    secs: 0.25,
    pitch: [440.0; 6],
    within: 0.002,
};

/// `surround-ac3.mkv` and `surround-eac3.mp4`: half a second of 5.1 at
/// 48 kHz, AC-3 alone in Matroska and E-AC-3 in MP4, the LFE's sine at
/// 110 Hz (AC-3 codes the LFE to about 120 Hz):
///
/// ```text
/// ffmpeg -f lavfi -i "aevalsrc=exprs=0.1*sin(2*PI*440*t)|0.2*sin(2*PI*440*t)|\
///   0.3*sin(2*PI*440*t)|0.4*sin(2*PI*110*t)|0.5*sin(2*PI*440*t)|\
///   0.6*sin(2*PI*440*t):c=5.1:s=48000:d=0.5" -c:a ac3 -b:a 256k -bitexact surround-ac3.mkv
/// ```
///
/// (and `-c:a eac3` into `surround-eac3.mp4`). The decoder gives them in
/// the bitstream's order (L C R Ls Rs LFE) and reorders them; they must
/// come out where they stand.
#[cfg(feature = "audio")]
const DOLBY: FiveOne = FiveOne {
    rate: 48_000,
    secs: 0.5,
    pitch: [440.0, 440.0, 440.0, 110.0, 440.0, 440.0],
    within: 0.01,
};

/// The track keeps its six channels, where they stand; on a 5.1 output
/// each plays on its own, and on a stereo one they fold down: L + C/√2 +
/// Ls/√2 on the left, the LFE dropped, not scaled down.
fn check_surround(clip: &'static [u8], name: &str, c: FiveOne) {
    let five_one = Speakers::new(&Order::Wave.positions(6)).unwrap();
    let mut s = TrackStream::open(&Source::Bytes(clip.into()), Duration::ZERO).unwrap();
    assert_eq!((s.rate(), s.channels()), (c.rate, 6), "{name}");
    assert_eq!(s.speakers(), five_one, "{name}");
    let mut out = Vec::new();
    while let Some(chunk) = s.next_chunk().unwrap() {
        assert_eq!(s.channels(), 6, "{name}");
        out.extend(chunk);
    }
    let frames = out.len() / 6;
    let secs = frames as f64 / f64::from(c.rate);
    assert!((secs - c.secs).abs() < c.secs / 20.0, "{name}: {secs} s");
    let peaks = |out: &[f32], channels: usize, rate: u32, pitch: &[f64]| -> Vec<f32> {
        let frames = out.len() / channels;
        (0..channels)
            .map(|ch| {
                let side: Vec<f32> = out.iter().skip(ch).step_by(channels).copied().collect();
                let mid = &side[frames / 5..frames * 4 / 5];
                assert_pitch(mid, rate, pitch[ch], &format!("{name}, channel {ch}"));
                mid.iter().fold(0.0f32, |m, x| m.max(x.abs()))
            })
            .collect()
    };
    let as_is = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
    for (ch, (peak, want)) in peaks(&out, 6, c.rate, &c.pitch)
        .into_iter()
        .zip(as_is)
        .enumerate()
    {
        assert!(
            (peak - want).abs() < c.within,
            "{name}, channel {ch}: peak {peak}, not about {want}"
        );
    }
    // Played: on 5.1, as it is; on stereo, folded down.
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let folded = [0.1 + h * 0.3 + h * 0.5, 0.2 + h * 0.3 + h * 0.6];
    let outputs = [
        (five_one, &as_is[..], &c.pitch[..]),
        (Speakers::STEREO, &folded[..], &[440.0; 2][..]),
    ];
    for (speakers, want, pitch) in outputs {
        let audio = Audio::offline_on(RATE, speakers);
        let mut sound = sound_of(clip, &audio);
        sound.start(Duration::ZERO, true);
        let channels = speakers.len();
        let mut mix = vec![0.0; channels * RATE as usize / 5];
        assert!(audio.render(&mut mix));
        for (ch, (peak, want)) in peaks(&mix, channels, RATE, pitch)
            .into_iter()
            .zip(want)
            .enumerate()
        {
            assert!(
                (peak - want).abs() < c.within + 0.01,
                "{name} on {channels} channels, channel {ch}: peak {peak}, not about {want}"
            );
        }
    }
}

#[test]
fn a_surround_pcm_track_plays_on_its_own_channels_or_folded_down() {
    check_surround(
        include_bytes!("testdata/surround-pcm.mkv"),
        "5.1 PCM",
        LOSSLESS,
    );
}

#[cfg(feature = "audio")]
#[test]
fn a_surround_flac_track_plays_on_its_own_channels_or_folded_down() {
    check_surround(
        include_bytes!("testdata/surround-flac.mkv"),
        "5.1 FLAC",
        LOSSLESS,
    );
}

#[cfg(feature = "audio")]
#[test]
fn a_surround_ac3_track_plays_on_its_own_channels_or_folded_down() {
    check_surround(
        include_bytes!("testdata/surround-ac3.mkv"),
        "5.1 AC-3",
        DOLBY,
    );
    check_surround(
        include_bytes!("testdata/surround-eac3.mp4"),
        "5.1 E-AC-3",
        DOLBY,
    );
}

/// HE-AAC comes out at twice its core's rate (SBR), and parametric stereo
/// makes two channels of a mono core: the track plays at the decoder's
/// rate and channels, whatever the container says.
#[cfg(feature = "audio")]
#[test]
fn he_aac_plays_at_the_decoders_rate_and_channels() {
    let heaac: &'static [u8] = include_bytes!("testdata/tones-heaac.mp4");
    let s = TrackStream::open(&Source::Bytes(heaac.into()), Duration::ZERO).unwrap();
    assert_eq!((s.rate(), s.channels()), (32_000, 1), "HE-AAC");

    let v2: &'static [u8] = include_bytes!("testdata/tones-heaacv2.mp4");
    let (demuxer, _) = super::player::open_demuxer(&Source::Bytes(v2.into())).unwrap();
    let said = super::sound::audio_params(&*demuxer).unwrap();
    eprintln!(
        "HE-AAC v2: the container says {:?} Hz, {:?} channels",
        said.sample_rate, said.channels
    );
    let mut s = TrackStream::open(&Source::Bytes(v2.into()), Duration::ZERO).unwrap();
    assert_eq!((s.rate(), s.channels()), (32_000, 2), "HE-AAC v2");
    // Both channels carry the tone.
    let mut right = Vec::new();
    while let Some(chunk) = s.next_chunk().unwrap() {
        right.extend(chunk.chunks(2).map(|f| f[1]));
    }
    assert_pitch(&right[3_200..12_800], 32_000, 440.0, "HE-AAC v2, right");
}

/// MP4's `dOps` behind the `OpusHead` magic becomes the header, once: a
/// header (from Matroska, or from a demuxer that makes one itself) is left
/// as it is.
#[test]
fn an_mp4_opus_config_becomes_an_opus_head_once() {
    use super::sound::opus_head_from_dops;
    // Version 0, mono, a pre-skip of 312, 48 kHz, a gain of -2 (Q7.8),
    // family 0: big-endian, as `dOps` is.
    let dops = [0, 1, 0x01, 0x38, 0x00, 0x00, 0xBB, 0x80, 0xFF, 0xFE, 0];
    let head = [1, 1, 0x38, 0x01, 0x80, 0xBB, 0x00, 0x00, 0xFE, 0xFF, 0];
    let behind_magic = |body: &[u8]| [b"OpusHead".as_slice(), body].concat();

    let mut e = behind_magic(&dops);
    assert!(opus_head_from_dops(&mut e));
    assert_eq!(e, behind_magic(&head));
    assert_eq!(u16::from_le_bytes([e[10], e[11]]), 312);
    assert_eq!(u32::from_le_bytes([e[12], e[13], e[14], e[15]]), 48_000);
    // Already a header: not swapped back.
    assert!(!opus_head_from_dops(&mut e));
    assert_eq!(e, behind_magic(&head));
    // The bare box, something shorter, nothing at all: not ours to change.
    for other in [dops.to_vec(), behind_magic(&dops[..10]), Vec::new()] {
        let mut e = other.clone();
        assert!(!opus_head_from_dops(&mut e));
        assert_eq!(e, other);
    }
}

/// What the committed MP4 clip's Opus track gives its decoder is a header
/// with the encoder's pre-skip, whichever of the demuxer and this module
/// made it one.
#[cfg(feature = "audio")]
#[test]
fn the_mp4_clips_opus_track_has_a_sane_pre_skip() {
    let clip: &'static [u8] = include_bytes!("testdata/tones-opus.mp4");
    let (demuxer, _) = super::player::open_demuxer(&Source::Bytes(clip.into())).unwrap();
    let e = super::sound::audio_params(&*demuxer).unwrap().extradata;
    assert!(e.starts_with(b"OpusHead") && e.len() >= 19, "{e:?}");
    assert_eq!(e[8], 1, "the header's version");
    let pre_skip = u16::from_le_bytes([e[10], e[11]]);
    // (Encoders use 312, or 3.5 ms more; 80 ms is the most that's sane.)
    assert!((1..=3840).contains(&pre_skip), "a pre-skip of {pre_skip}");
    assert_eq!(u32::from_le_bytes([e[12], e[13], e[14], e[15]]), 48_000);
}

/// A video on an offline mixer, with what the test rendered of it.
struct Rig {
    audio: Audio,
    video: Video,
    /// The latest media time the sound rendered so far allows, in
    /// microseconds.
    limit: Arc<AtomicU64>,
    /// Frames shown: (their time, the limit then).
    shown: Arc<Mutex<Vec<(Duration, Duration)>>>,
}

impl Rig {
    fn new(clip: &'static [u8], options: VideoOptions) -> Rig {
        let audio = Audio::offline(RATE);
        let video = Video::open_with_audio(clip, options, &audio).unwrap();
        let limit = Arc::new(AtomicU64::new(0));
        let shown = Arc::new(Mutex::new(Vec::new()));
        let (l, s) = (limit.clone(), shown.clone());
        video.on_frame(move |f| {
            let limit = Duration::from_micros(l.load(Ordering::SeqCst));
            s.lock().unwrap().push((f.timestamp, limit));
        });
        Rig {
            audio,
            video,
            limit,
            shown,
        }
    }

    /// Render `time` of the mix: its left channel.
    fn render(&self, time: Duration) -> Vec<f32> {
        self.limit
            .fetch_add(time.as_micros() as u64, Ordering::SeqCst);
        let frames = (time.as_secs_f64() * f64::from(RATE)).round() as usize;
        let mut out = vec![0.0; frames * 2];
        assert!(self.audio.render(&mut out));
        out.chunks(2).map(|f| f[0]).collect()
    }

    /// The sound starts again at `at` (a seek, a loop).
    fn restart(&self, at: Duration) {
        self.limit.store(at.as_micros() as u64, Ordering::SeqCst);
    }

    fn wait_status(&self, status: VideoStatus) {
        wait_until(&format!("{status:?}"), || self.video.status() == status);
    }

    fn wait_position(&self, at: Duration) {
        wait_until(&format!("the frame at {at:?}"), || {
            self.video.position() == at
        });
    }

    /// No frame was shown before the sound got to it (the mixer reads a
    /// few frames ahead to interpolate: a millisecond's grace).
    fn assert_never_ahead(&self) {
        for (time, limit) in self.shown.lock().unwrap().iter() {
            assert!(
                *time <= *limit + ms(1),
                "the frame at {time:?} was shown with {limit:?} of sound rendered"
            );
        }
    }
}

fn silent(samples: &[f32]) -> bool {
    samples.iter().all(|s| *s == 0.0)
}

/// `n` samples from `from` seconds into a render.
fn part(samples: &[f32], from: f64, to: f64) -> &[f32] {
    let at = |t: f64| (t * f64::from(RATE)) as usize;
    &samples[at(from)..at(to).min(samples.len())]
}

#[test]
fn the_picture_follows_the_sound_through_pause_seek_and_the_end() {
    let rig = Rig::new(PCM, VideoOptions::new());
    let video = &rig.video;
    assert_eq!(
        video.sound(),
        VideoSound::Plays {
            codec: "pcm_s16le".into()
        }
    );
    // (The player shows the frame, then says it's paused.)
    wait_until("the first frame", || {
        video.frame().is_some() && video.status() == VideoStatus::Paused
    });
    // Paused: nothing is heard, and the mix going by moves nothing.
    assert!(silent(&rig.render(ms(250))));
    assert_eq!(video.position(), Duration::ZERO);
    rig.restart(Duration::ZERO);

    // Playing: the frames come as the sound is rendered, no sooner.
    video.play();
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.35), RATE, 440.0, "the start");
    rig.wait_position(ms(300));

    // Paused again: the sound holds, and so does the picture.
    video.pause();
    rig.wait_status(VideoStatus::Paused);
    assert!(silent(&rig.render(ms(300))));
    assert_eq!(video.position(), ms(300));
    rig.limit.fetch_sub(300_000, Ordering::SeqCst);

    // On from where it was: 0.35 s to 0.65 s, across the change of pitch.
    video.play();
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(300));
    assert_pitch(part(&out, 0.02, 0.13), RATE, 440.0, "after the pause");
    assert_pitch(part(&out, 0.17, 0.3), RATE, 880.0, "after the pause");
    rig.wait_position(ms(600));
    rig.assert_never_ahead();

    // A seek back while playing: the frame there at once, the sound from
    // there.
    rig.restart(ms(200));
    video.seek(ms(200));
    rig.wait_position(ms(200));
    let out = rig.render(ms(150));
    assert_pitch(part(&out, 0.03, 0.15), RATE, 440.0, "after the seek");
    rig.wait_position(ms(300));
    rig.assert_never_ahead();

    // To the end: the last frame, and the sound runs out.
    let out = rig.render(ms(1000));
    assert_pitch(part(&out, 0.3, 0.6), RATE, 880.0, "the end");
    assert!(silent(part(&out, 0.7, 1.0)), "sound after the track's end");
    rig.wait_status(VideoStatus::Ended);
    assert_eq!(video.position(), ms(900));
    rig.assert_never_ahead();

    // Played again from the end: from the top, sound and picture.
    rig.restart(Duration::ZERO);
    video.play();
    wait_until("the restart", || {
        video.status() == VideoStatus::Playing && video.position() == Duration::ZERO
    });
    let out = rig.render(ms(150));
    assert_pitch(part(&out, 0.03, 0.15), RATE, 440.0, "played again");
    rig.wait_position(ms(100));
    rig.assert_never_ahead();
}

/// Dropping the video stops the sound's worker too, and waits for it: the
/// file it read the track from is let go of.
#[test]
fn dropping_a_video_waits_for_its_sound() {
    let bytes: Arc<[u8]> = PCM.into();
    let audio = Audio::offline(RATE);
    let options = VideoOptions::new().autoplay(true);
    let video = Video::open_with_audio(bytes.clone(), options, &audio).unwrap();
    let shared = video.shared().clone();
    // Playing: a voice plays the track, a thread decoding it ahead.
    wait_until("the sound", || video.status() == VideoStatus::Playing);
    assert!(Arc::strong_count(&bytes) > 2);
    drop(video);
    assert_eq!(Arc::strong_count(&shared), 1, "the player is still there");
    assert_eq!(Arc::strong_count(&bytes), 1, "the file is still held");
    // The voice ends with what was decoded, without waiting for more.
    let mut out = vec![0.0; RATE as usize * 2];
    assert!(audio.render(&mut out));
    assert_eq!(audio.stats().voices, 0);
}

#[test]
fn a_seek_while_paused_starts_the_sound_there() {
    let rig = Rig::new(PCM, VideoOptions::new());
    let video = &rig.video;
    wait_until("the first frame", || video.frame().is_some());
    rig.restart(ms(700));
    video.seek(ms(700));
    rig.wait_position(ms(700));
    assert_eq!(video.status(), VideoStatus::Paused);
    assert!(silent(&rig.render(ms(100))));
    rig.restart(ms(700));
    video.play();
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(150));
    assert_pitch(part(&out, 0.02, 0.15), RATE, 880.0, "from 0.7 s");
    rig.wait_position(ms(800));
    rig.assert_never_ahead();
}

/// Milliseconds of `samples` (a render's left channel) with nothing heard
/// in them.
fn silent_ms(samples: &[f32]) -> usize {
    samples
        .chunks(RATE as usize / 1000)
        .filter(|ms| ms.iter().all(|s| s.abs() < 0.01))
        .count()
}

/// A looping video's sound goes on into its next pass in the same voice:
/// no gap where the end joins the start, and the picture loops with it,
/// its first frame as the join is heard and the next ones as the next
/// pass's sound reaches them (not an output's latency later).
#[test]
fn a_looping_video_plays_its_sound_on_across_the_loop() {
    let rig = Rig::new(PCM, VideoOptions::new().autoplay(true).looping(true));
    let video = &rig.video;
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(950));
    assert_pitch(part(&out, 0.6, 0.9), RATE, 880.0, "the first time through");
    rig.wait_position(ms(900));
    rig.assert_never_ahead();
    let seen = rig.shown.lock().unwrap().len();
    // Across the join, in one render: the end's tone, then the start's,
    // and no silence between.
    let join = rig.render(ms(100));
    assert_eq!(silent_ms(&join), 0, "silent milliseconds at the join");
    assert_pitch(part(&join, 0.0, 0.045), RATE, 880.0, "the end");
    assert_pitch(part(&join, 0.055, 0.1), RATE, 440.0, "the start again");
    // The picture went back to its first frame as the join was heard: 50 ms
    // into the next pass.
    wait_until("the loop", || {
        rig.shown.lock().unwrap()[seen..]
            .iter()
            .any(|(time, _)| time.is_zero())
    });
    rig.restart(ms(50));
    assert!(video.is_playing());
    let out = rig.render(ms(300));
    assert_pitch(
        part(&out, 0.02, 0.3),
        RATE,
        440.0,
        "the second time through",
    );
    rig.wait_position(ms(300));
    rig.assert_never_ahead();
    assert_eq!(rig.audio.stats().voices, 1, "one voice");
}

/// The clip's sound as a video's player has it, on `audio`.
fn sound_of(clip: &'static [u8], audio: &Audio) -> Sound {
    let source = Source::Bytes(clip.into());
    let (demuxer, container) = super::player::open_demuxer(&source).unwrap();
    let tracks = super::sound::audio_tracks(&source, &*demuxer, container)
        .iter()
        .map(|l| l.index)
        .collect();
    Sound::new(source, audio.clone(), Group::MUSIC, tracks, Some(0))
}

/// Render `time` of `audio`'s mix: its left channel.
fn render_left(audio: &Audio, time: Duration) -> Vec<f32> {
    let frames = (time.as_secs_f64() * f64::from(RATE)).round() as usize;
    let mut out = vec![0.0; frames * 2];
    assert!(audio.render(&mut out));
    out.chunks(2).map(|f| f[0]).collect()
}

fn secs(t: Option<Duration>) -> f64 {
    t.expect("a time heard").as_secs_f64()
}

/// While the video loops, one voice plays the track pass after pass (each
/// the video's duration long): the sound goes on across the join, and the
/// voice's position runs on. The time heard runs on past the pass's end
/// until the picture loops, then from the next pass's start.
#[test]
fn a_looping_tracks_voice_goes_on_into_its_next_pass() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.set_looping(true);
    sound.start(Duration::ZERO, true);
    let voice = sound.voice().expect("a voice");
    let first = render_left(&audio, ms(950));
    assert_pitch(part(&first, 0.6, 0.9), RATE, 880.0, "the first pass");
    // Across the join, at 1 s: the end's tone, then the start's, no gap.
    let join = render_left(&audio, ms(100));
    assert_eq!(silent_ms(&join), 0, "silent milliseconds at the join");
    assert_pitch(part(&join, 0.0, 0.045), RATE, 880.0, "before the join");
    assert_pitch(part(&join, 0.055, 0.1), RATE, 440.0, "after the join");
    assert!(voice.is_playing(), "the voice plays on");
    let position = voice.position().as_secs_f64();
    assert!(
        (position - 1.05).abs() < 0.005,
        "its position: {position} s"
    );
    assert_eq!(audio.stats().voices, 1);
    // (The clock counts the few frames the mixer reads ahead too.)
    let t = secs(sound.now());
    assert!((t - 1.05).abs() < 0.005, "past the end: {t} s");
    sound.loop_back();
    let t = secs(sound.now());
    assert!((t - 0.05).abs() < 0.005, "{t} s into the next pass");
    let _ = render_left(&audio, ms(100));
    let t = secs(sound.now());
    assert!((t - 0.15).abs() < 0.005, "{t} s into the next pass");
    assert!(voice.is_playing());
}

/// At a playback rate, the stretched sound goes on across the join too,
/// and the time heard with it at the rate.
#[test]
fn a_loop_at_a_playback_rate_goes_on_without_a_gap() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.set_looping(true);
    sound.set_rate(2.0);
    sound.start(Duration::ZERO, true);
    let voice = sound.voice().expect("a voice");
    // 0.45 s heard: about 0.9 s of the clip.
    let _ = render_left(&audio, ms(450));
    let before = secs(sound.now());
    // 0.1 s heard across the join: 0.2 s more of the clip, no silence.
    let join = render_left(&audio, ms(100));
    assert_eq!(silent_ms(&join), 0, "silent milliseconds at the join");
    let after = secs(sound.now());
    assert!(
        (after - before - 0.2).abs() < 0.02,
        "from {before} s to {after} s"
    );
    assert!(after > 1.0, "past the end: {after} s");
    assert!(voice.is_playing(), "the voice plays on");
    sound.loop_back();
    let t = secs(sound.now());
    assert!(
        (t - (after - 1.0)).abs() < 0.005,
        "{t} s into the next pass"
    );
}

/// A seek keeps the voice: the thread decoding the track goes on from the
/// new time, what it had decoded ahead dropped. The sound from there is
/// heard at once (what played fading out over 5 ms as it fades in, no new
/// voice to start up), and the time heard reads the new time at once and
/// goes on from it.
#[test]
fn a_seek_keeps_the_voice_and_goes_on_from_the_new_time() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.start(Duration::ZERO, true);
    let voice = sound.voice().expect("a voice");
    let before = render_left(&audio, ms(300));
    assert_pitch(part(&before, 0.05, 0.3), RATE, 440.0, "before the seek");
    sound.hold();
    assert!(sound.stopped(), "held: the player starts it again");
    sound.start(ms(700), true);
    assert!(!sound.stopped());
    assert_eq!(secs(sound.now()), 0.7, "the new time, at once");
    assert_eq!(
        sound.voice().expect("a voice").id(),
        voice.id(),
        "the same voice"
    );
    let after = render_left(&audio, ms(150));
    let silence = silent_ms(&after[..RATE as usize / 20]);
    assert!(silence <= 5, "{silence} silent milliseconds after the seek");
    assert_pitch(part(&after, 0.01, 0.15), RATE, 880.0, "after the seek");
    let t = secs(sound.now());
    assert!((t - 0.85).abs() < 0.005, "{t} s heard");
    assert_eq!(audio.stats().voices, 1, "one voice");
    assert!(voice.is_playing());
    // Back again, held (a seek while paused): it goes on from there once
    // it runs.
    sound.set_running(false);
    sound.hold();
    sound.start(ms(100), false);
    assert_eq!(secs(sound.now()), 0.1);
    assert!(silent(&render_left(&audio, ms(50))), "held");
    sound.set_running(true);
    let out = render_left(&audio, ms(150));
    assert_pitch(part(&out, 0.01, 0.15), RATE, 440.0, "from 0.1 s");
    let t = secs(sound.now());
    assert!((t - 0.25).abs() < 0.005, "{t} s heard");
    assert_eq!(sound.voice().expect("a voice").id(), voice.id());
}

/// At a playback rate the sound goes on from a seek in the same voice
/// too, its stretcher started over there, and the time heard moves on
/// from the new time at the rate.
#[test]
fn a_seek_at_a_playback_rate_keeps_the_voice_and_the_clock_at_the_rate() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.set_rate(1.5);
    sound.start(Duration::ZERO, true);
    let voice = sound.voice().expect("a voice");
    let _ = render_left(&audio, ms(200));
    sound.hold();
    sound.start(ms(200), true);
    assert_eq!(secs(sound.now()), 0.2);
    let out = render_left(&audio, ms(200));
    let silence = silent_ms(&out[..RATE as usize / 20]);
    assert!(silence <= 5, "{silence} silent milliseconds after the seek");
    // 0.2 s heard at 1.5: 0.3 s of the clip (give or take the 15 ms a
    // stretched sequence may be taken from off its place).
    let t = secs(sound.now());
    assert!((t - 0.5).abs() < 0.02, "{t} s heard");
    assert_eq!(sound.voice().expect("a voice").id(), voice.id());
    assert_eq!(audio.stats().voices, 1);
}

/// A seek in a looping video keeps its voice, and the voice still goes on
/// into the next pass at the end without a gap, the picture looping with
/// it.
#[test]
fn a_seek_keeps_a_looping_voice_going_on_into_its_next_pass() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.set_looping(true);
    sound.start(Duration::ZERO, true);
    let voice = sound.voice().expect("a voice");
    let _ = render_left(&audio, ms(200));
    sound.hold();
    sound.start(ms(800), true);
    // 0.15 s, then across the join at 1 s.
    let first = render_left(&audio, ms(150));
    assert_pitch(part(&first, 0.01, 0.15), RATE, 880.0, "after the seek");
    let join = render_left(&audio, ms(100));
    assert_eq!(silent_ms(&join), 0, "silent milliseconds at the join");
    assert_pitch(part(&join, 0.0, 0.045), RATE, 880.0, "before the join");
    assert_pitch(part(&join, 0.055, 0.1), RATE, 440.0, "after the join");
    let t = secs(sound.now());
    assert!((t - 1.05).abs() < 0.005, "past the end: {t} s");
    sound.loop_back();
    let t = secs(sound.now());
    assert!((t - 0.05).abs() < 0.005, "{t} s into the next pass");
    assert_eq!(sound.voice().expect("a voice").id(), voice.id());
    assert_eq!(audio.stats().voices, 1);
}

/// Turned off while the decoder is in the next pass already, the voice
/// starts again where it is and ends with the track; turned off before,
/// the voice goes on and ends with the track.
#[test]
fn a_loop_turned_off_ends_with_the_track() {
    let audio = Audio::offline(RATE);
    let mut sound = sound_of(PCM, &audio);
    sound.set_looping(true);
    sound.start(Duration::ZERO, true);
    // (The decoder is seconds ahead of a 4 kHz track: in its next pass.)
    let _ = render_left(&audio, ms(500));
    sound.set_looping(false);
    let t = secs(sound.now());
    assert!((t - 0.5).abs() < 0.01, "from where it was: {t} s");
    let out = render_left(&audio, ms(700));
    assert_pitch(part(&out, 0.1, 0.45), RATE, 880.0, "the rest of the pass");
    assert!(silent(part(&out, 0.55, 0.7)), "sound after the track's end");
    assert_eq!(sound.now(), None, "the voice ended");
}

/// The pass the picture loops into: the one whose start was heard last,
/// else the next to start (which it waits for), so a picture a little
/// longer or shorter than its sound never drifts from it.
#[test]
fn the_picture_loops_into_the_pass_heard_last_or_the_next() {
    use super::sound::Passes;
    // (At 1000 frames a second: a frame a millisecond.)
    let rate = 1000;
    let mut p = Passes::default();
    assert_eq!(p.media(ms(950), rate), ms(950));
    // The decoder starts the next pass at 1 s, and the one after at 2 s.
    p.started(1000);
    p.started(2000);
    assert!(!p.beyond(999) && p.beyond(1000));
    // Past the end, the time runs on until the picture loops.
    assert_eq!(p.media(ms(1030), rate), ms(1030));
    p.picture_looped(1030);
    assert_eq!(p.media(ms(1030), rate), ms(30));
    assert!(!p.beyond(1999));
    // A picture a little shorter than its sound loops before the next
    // start is heard: it waits for it.
    p.picture_looped(1990);
    assert_eq!(p.media(ms(1990), rate), Duration::ZERO);
    assert_eq!(p.media(ms(2010), rate), ms(10));
    // One that loops before the decoder started the pass (a sound much
    // longer than the picture) waits for it to start, then to be heard.
    p.picture_looped(2500);
    assert!(p.beyond(2500));
    assert_eq!(p.media(ms(2600), rate), Duration::ZERO);
    p.started(3000);
    assert_eq!(p.media(ms(2600), rate), Duration::ZERO);
    assert_eq!(p.media(ms(3100), rate), ms(100));
    // One far longer than the passes loops into the last one heard.
    p.started(4000);
    p.started(5000);
    p.started(6000);
    p.picture_looped(5500);
    assert_eq!(p.media(ms(5500), rate), ms(500));
    assert!(!p.beyond(5999) && p.beyond(6000));
}

#[test]
fn muting_and_the_volume_change_what_is_heard_not_the_clock() {
    let rig = Rig::new(PCM, VideoOptions::new().autoplay(true).muted(true));
    let video = &rig.video;
    assert!(video.is_muted());
    rig.wait_status(VideoStatus::Playing);
    // Muted: silence, and the picture follows the sound all the same.
    assert!(silent(&rig.render(ms(250))));
    rig.wait_position(ms(200));

    // (A pause around the change, so the player has it before the next
    // render.)
    let change = |f: &dyn Fn()| {
        video.pause();
        rig.wait_status(VideoStatus::Paused);
        f();
        video.play();
        rig.wait_status(VideoStatus::Playing);
    };
    change(&|| video.set_muted(false));
    let out = rig.render(ms(200));
    let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let full = peak(part(&out, 0.05, 0.2));
    assert!((full - 0.5).abs() < 0.03, "unmuted peak {full}");
    rig.wait_position(ms(400));

    change(&|| video.set_volume(0.5));
    assert_eq!(video.volume(), 0.5);
    let out = rig.render(ms(200));
    let half = peak(part(&out, 0.05, 0.2));
    assert!((half - 0.25).abs() < 0.02, "at half volume, peak {half}");
    rig.wait_position(ms(600));
    rig.assert_never_ahead();
}

#[test]
fn the_picture_stops_while_its_mixer_group_is_paused() {
    let audio = Audio::offline(RATE);
    let group = audio.group("films").unwrap();
    drop(audio);
    let mut rig = Rig::new(PCM, VideoOptions::new().autoplay(true).group(group));
    // (The rig's mixer is its own: the same group, made first there too.)
    assert_eq!(rig.audio.group("films"), Some(group));
    rig.wait_status(VideoStatus::Playing);
    let _ = rig.render(ms(250));
    rig.wait_position(ms(200));

    // The group's volume is the video's sound's.
    rig.audio.set_volume(group, 0.0);
    assert!(silent(part(&rig.render(ms(100)), 0.02, 0.1)));
    rig.audio.set_volume(group, 1.0);

    // Paused (a game's pause menu, or the output stopped by a phone call):
    // nothing is played, so the picture waits, still "playing".
    rig.audio.pause_group(group);
    assert!(silent(&rig.render(ms(400))));
    rig.limit.fetch_sub(400_000, Ordering::SeqCst);
    assert!(rig.video.is_playing());
    rig.audio.resume_group(group);
    // On from 0.35 s: had the picture gone by the clock or by the mix
    // rendered, it would be past this.
    let _ = rig.render(ms(100));
    rig.wait_position(ms(400));
    rig.assert_never_ahead();
    rig.shown = Arc::new(Mutex::new(Vec::new()));
}

/// Without the `audio` feature an AAC track is silent, says what it
/// needs, and the picture plays by the clock.
#[cfg(not(feature = "audio"))]
#[test]
fn an_aac_track_is_left_silent_and_the_picture_plays_by_the_clock() {
    let audio = Audio::offline(RATE);
    let video = Video::open_with_audio(AAC, VideoOptions::new(), &audio).unwrap();
    match video.sound() {
        VideoSound::Silent { reason } => {
            assert!(
                reason.contains("AAC") && reason.contains("`audio` feature"),
                "{reason}"
            )
        }
        other => panic!("{other:?}"),
    }
    wait_until("the first frame", || video.frame().is_some());
    video.play();
    // No sound is rendered: the frames come by the clock.
    wait_until("the end", || video.status() == VideoStatus::Ended);
    assert_eq!(video.position(), ms(900));
    assert_eq!(audio.stats().voices, 0);
}

#[test]
fn a_file_without_sound_says_so() {
    let plain = Video::open(
        &include_bytes!("testdata/bars-mpeg2.mkv")[..],
        VideoOptions::new(),
    );
    assert_eq!(plain.unwrap().sound(), VideoSound::None);
}

/// Without the `audio` feature's decoders a compressed track is silent,
/// and says what it needs.
#[cfg(not(feature = "audio"))]
#[test]
fn compressed_tracks_need_the_audio_feature() {
    let clip: &[u8] = include_bytes!("testdata/tones-opus.mkv");
    let video = Video::open(clip, VideoOptions::new()).unwrap();
    match video.sound() {
        VideoSound::Silent { reason } => assert!(reason.contains("`audio` feature"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

/// With them, a compressed track plays and the picture follows it.
#[cfg(feature = "audio")]
#[test]
fn an_opus_track_plays_with_the_picture() {
    plays_with_the_picture(include_bytes!("testdata/tones-opus.mkv"), "opus");
}

#[cfg(feature = "audio")]
#[test]
fn an_aac_track_plays_with_the_picture() {
    plays_with_the_picture(AAC, "aac");
}

#[cfg(feature = "audio")]
#[test]
fn an_ac3_track_plays_with_the_picture() {
    plays_with_the_picture(include_bytes!("testdata/tones-ac3.mkv"), "ac3");
}

#[cfg(feature = "audio")]
fn plays_with_the_picture(clip: &'static [u8], codec: &str) {
    let rig = Rig::new(clip, VideoOptions::new().autoplay(true));
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: codec.into()
        }
    );
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.35), RATE, 440.0, "the start");
    rig.wait_position(ms(300));
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.2, 0.4), RATE, 880.0, "the second half");
    rig.wait_position(ms(700));
    rig.assert_never_ahead();
}

/// At a playback rate the sound plays at it, at its pitch, and the picture
/// follows it; a change of rate goes on from where it is.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn the_picture_follows_the_sound_at_a_playback_rate() {
    let rig = Rig::new(PCM, VideoOptions::new().autoplay(true).playback_rate(2.0));
    let video = &rig.video;
    assert_eq!(video.playback_rate(), 2.0);
    rig.wait_status(VideoStatus::Playing);
    // Render `time` heard: `time` times the rate of the clip, which the
    // frames are checked against (set first: it's the most the render
    // gets to).
    let render_at = |time: Duration, rate: f64| -> Vec<f32> {
        let clip = time.mul_f64(rate).as_micros() as u64;
        rig.limit.fetch_add(clip, Ordering::SeqCst);
        let frames = (time.as_secs_f64() * f64::from(RATE)).round() as usize;
        let mut out = vec![0.0; frames * 2];
        assert!(rig.audio.render(&mut out));
        out.chunks(2).map(|f| f[0]).collect()
    };
    // 0.15 s heard is 0.3 s of the clip, at 440 Hz still.
    let out = render_at(ms(150), 2.0);
    assert_pitch(part(&out, 0.03, 0.14), RATE, 440.0, "at 2");
    rig.wait_position(ms(300));
    // On to 0.56 s, across the change of pitch at 0.5 s.
    let out = render_at(ms(130), 2.0);
    assert_pitch(part(&out, 0.11, 0.13), RATE, 880.0, "at 2, later");
    rig.wait_position(ms(500));
    rig.assert_never_ahead();

    // Slower, around a pause (so the player has it before the next
    // render): from where it was, at half the speed.
    video.pause();
    rig.wait_status(VideoStatus::Paused);
    video.set_playback_rate(0.5);
    assert_eq!(video.playback_rate(), 0.5);
    video.play();
    rig.wait_status(VideoStatus::Playing);
    // The 40 ms sequence playing when the rate changed ends at 2 (at most
    // 30 ms heard: 45 ms more of the clip than at 0.5).
    rig.limit.fetch_add(45_000, Ordering::SeqCst);
    // Rendered a little at a time, as a device takes it, until the
    // picture shows `at`: the player drops a frame it finds more than
    // 60 ms late (in real time: 30 ms of the clip at 0.5), so a render
    // that moved the clock that far past a frame at once would have it
    // dropped. 5 ms heard moves it 10 ms at most (while the sequence at
    // 2 plays out), and the player looks at least every 10 ms.
    let play_to = |at: Duration| {
        let mut heard = Duration::ZERO;
        while video.position() < at {
            assert!(
                heard < ms(600),
                "the picture is at {:?}, {heard:?} heard at 0.5",
                video.position()
            );
            let _ = render_at(ms(5), 0.5);
            heard += ms(5);
            std::thread::sleep(ms(20));
        }
    };
    play_to(ms(600));
    // On from there, 0.12 s heard: 0.06 s of the clip (and what's left of
    // the sequence at 2), to about 0.7 s.
    let out = render_at(ms(120), 0.5);
    assert_pitch(part(&out, 0.02, 0.12), RATE, 880.0, "at 0.5");
    play_to(ms(700));
    rig.assert_never_ahead();
}

/// Right after a change of rate, what the output's latency holds was
/// handed over at the old rate: the time heard goes on from where it was.
#[test]
fn the_latency_is_counted_at_the_rate_it_was_played_at() {
    use super::sound::Tempo;
    let start = Instant::now();
    let latency = ms(100);
    let mut t = Tempo::new(1.0);
    assert_eq!(t.latency(latency, start), ms(100));
    assert!(t.set_at(2.0, start));
    assert!(!t.set_at(2.0, start), "the same rate: no change");
    // At the change, all of it at 1; halfway, half at each; then at 2.
    assert_eq!(t.latency(latency, start), ms(100));
    assert_eq!(t.latency(latency, start + ms(50)), ms(150));
    assert_eq!(t.latency(latency, start + ms(100)), ms(200));
    assert_eq!(t.latency(latency, start + ms(500)), ms(200));
    // The clock behind it moves on at 2: what's heard, at the rate, all
    // along.
    // (The clock was at 1 s at the change.)
    let played = |at: Duration| ms(1000) + at.mul_f64(2.0);
    let heard = |at: Duration| played(at).saturating_sub(t.latency(latency, start + at));
    let mut last = heard(Duration::ZERO);
    for i in 1..=40 {
        let now = heard(ms(5 * i));
        let step = now.as_secs_f64() - last.as_secs_f64();
        assert!(
            (step - 0.005).abs() < 1e-6 || (step - 0.01).abs() < 1e-6,
            "a step of {step} s at {} ms",
            5 * i
        );
        last = now;
    }
}

/// `tracks-pcm.mkv`: half a second of the picture (MPEG-2) with two PCM
/// audio tracks at 4 kHz: 440 Hz tagged `eng` and named "English" (the
/// default), and 660 Hz tagged `fre` and named "Français" (not).
const TRACKS: &[u8] = include_bytes!("testdata/tracks-pcm.mkv");

/// `tracks-aac.mp4`: two AAC tracks alone, at 16 kHz: mono, `eng`, the
/// handler named "English", enabled; stereo, `fra`, named "Commentary" in
/// `udta`, not enabled.
const TRACKS_MP4: &[u8] = include_bytes!("testdata/tracks-aac.mp4");

fn listed(clip: &'static [u8]) -> Vec<AudioTrack> {
    let source = Source::Bytes(clip.into());
    let (demuxer, container) = super::player::open_demuxer(&source).unwrap();
    super::sound::audio_tracks(&source, &*demuxer, container)
        .into_iter()
        .map(|l| l.track)
        .collect()
}

#[test]
fn a_files_audio_tracks_are_listed_as_its_container_says() {
    let mkv = listed(TRACKS);
    assert_eq!(mkv.len(), 2, "{mkv:?}");
    let (a, b) = (&mkv[0], &mkv[1]);
    assert_eq!(a.language.as_deref(), Some("eng"));
    assert_eq!(a.label.as_deref(), Some("English"));
    assert_eq!(a.codec.as_deref(), Some("pcm_s16le"));
    assert_eq!((a.channels, a.sample_rate), (Some(1), Some(4000)));
    assert!(a.default && a.playable);
    assert_eq!(b.language.as_deref(), Some("fre"));
    assert_eq!(b.label.as_deref(), Some("Français"));
    assert!(!b.default && b.playable);

    let mp4 = listed(TRACKS_MP4);
    assert_eq!(mp4.len(), 2, "{mp4:?}");
    let (a, b) = (&mp4[0], &mp4[1]);
    assert_eq!(a.language.as_deref(), Some("eng"));
    assert_eq!(a.label.as_deref(), Some("English"), "the handler's name");
    assert_eq!(a.codec.as_deref(), Some("aac"));
    assert_eq!((a.channels, a.sample_rate), (Some(1), Some(16_000)));
    assert!(a.default);
    assert_eq!(b.language.as_deref(), Some("fra"));
    assert_eq!(b.label.as_deref(), Some("Commentary"), "udta's name");
    assert_eq!(b.channels, Some(2));
    assert!(!b.default, "not enabled");
    // AAC plays with the `audio` feature's decoder.
    assert_eq!(a.playable, cfg!(feature = "audio"));
    assert_eq!(b.playable, cfg!(feature = "audio"));

    // A file without sound has none; a clip's single track, untagged.
    assert!(listed(include_bytes!("testdata/bars-mpeg2.mkv")).is_empty());
    let one = listed(PCM);
    assert_eq!(one.len(), 1);
    assert_eq!(
        (one[0].language.as_deref(), one[0].label.as_deref()),
        (None, None)
    );
}

#[test]
fn the_track_played_is_the_default_or_the_language_asked_for() {
    let audio = Audio::offline(RATE);
    let video = Video::open_with_audio(TRACKS, VideoOptions::new(), &audio).unwrap();
    assert_eq!(video.audio_tracks().len(), 2);
    assert_eq!(video.audio_track(), Some(0));
    assert_eq!(
        video.sound(),
        VideoSound::Plays {
            codec: "pcm_s16le".into()
        }
    );
    for (wanted, index) in [("fr", 1), ("fra", 1), ("fr-BE", 1), ("en", 0), ("ja", 0)] {
        let options = VideoOptions::new().audio_language(wanted);
        let video = Video::open_with_audio(TRACKS, options, &audio).unwrap();
        assert_eq!(video.audio_track(), Some(index), "{wanted}");
    }
    // What can't be chosen: nothing changes.
    assert!(matches!(
        video.set_audio_track(2),
        Err(VideoError::Unsupported(_))
    ));
    assert_eq!(video.set_audio_track(0), Ok(()), "the one playing");
    assert_eq!(video.audio_track(), Some(0));
}

/// Switching while playing: the other track from where the sound is, the
/// picture following it all along; switching while paused: from where it
/// was, once played.
#[test]
fn switching_the_audio_track_goes_on_from_where_the_sound_is() {
    let rig = Rig::new(TRACKS, VideoOptions::new().autoplay(true));
    let video = &rig.video;
    rig.wait_status(VideoStatus::Playing);
    let switched = || {
        wait_until("the switch", || {
            video.shared().lock().audio_select.is_none()
        });
    };
    let out = rig.render(ms(150));
    assert_pitch(part(&out, 0.03, 0.15), RATE, 440.0, "English");
    rig.wait_position(ms(100));

    // Playing: the French track crossfades in over 30 ms.
    assert_eq!(video.set_audio_track(1), Ok(()));
    assert_eq!(video.audio_track(), Some(1));
    switched();
    let out = rig.render(ms(150));
    assert_pitch(part(&out, 0.05, 0.15), RATE, 660.0, "French");
    // No silence where it switched: the old one fades as the new one rises.
    let quiet = part(&out, 0.0, 0.05)
        .chunks(RATE as usize / 1000)
        .filter(|ms| ms.iter().all(|s| s.abs() < 0.01))
        .count();
    assert_eq!(quiet, 0, "{quiet} silent milliseconds at the switch");
    rig.wait_position(ms(300));
    rig.assert_never_ahead();

    // Paused: back to English, from where it was once it plays.
    video.pause();
    rig.wait_status(VideoStatus::Paused);
    assert_eq!(video.set_audio_track(0), Ok(()));
    switched();
    assert!(silent(&rig.render(ms(50))));
    rig.limit.fetch_sub(50_000, Ordering::SeqCst);
    video.play();
    rig.wait_status(VideoStatus::Playing);
    let out = rig.render(ms(100));
    assert_pitch(part(&out, 0.02, 0.1), RATE, 440.0, "English again");
    rig.wait_position(ms(400));
    rig.assert_never_ahead();
}

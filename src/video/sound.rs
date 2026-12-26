//! A video's sound: the file's audio track, demuxed by a demuxer of its
//! own (so neither the picture nor the sound waits for the other's
//! packets), decoded ahead on a worker thread and played through
//! [`stipple::audio`](crate::audio)'s mixer as streamed music is. What the
//! output has played of it is the clock the player shows its frames against.
//!
//! PCM is read here. Vorbis, Opus, MP3, FLAC, AAC, AC-3 and E-AC-3 go
//! through the `audio` feature's decoders; without it (or for a codec
//! there's no decoder for: DTS, MPEG audio Layer II) the track is left
//! silent and [`Video::sound`](super::Video::sound) says why.
//!
//! The rate and the channels are the decoder's, as its first frame has
//! them, not the container's: HE-AAC's sample entry may state its core's
//! rate (half the one decoded, SBR doubling it) and one channel where
//! parametric stereo makes two. More than two channels ([`Downmix`]: where
//! the decoder says they stand, else where the codec's order puts them)
//! play on the output's own where it has them, folded down to stereo
//! where it hasn't, a file's sound and a stream's (decoded a packet at a
//! time by [`AudioDec`]) alike.
//!
//! A seek keeps the voice: the thread decoding the track is handed the
//! track opened at the new time, drops what it had decoded ahead, and
//! goes on from there, the voice silent meanwhile and the clock going on
//! from the new time (see [`Sound::hold`]).

use super::player::{open_demuxer, open_input, to_duration, to_ticks};
use super::tracks::{self, AudioTrack};
use super::{Source, VideoSound, mp4box};
use crate::audio::{
    Audio, AudioError, Downmix, Group, Order, PcmStream, PlayParams, Speakers, StreamClock, Voice,
};
use oxideav_core::{CodecParameters, Demuxer, Error, MediaType, Packet, StreamInfo, TimeBase};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Frames of silence in one chunk, before a track that starts late.
const SILENCE_CHUNK: u64 = 4096;

/// A track that starts later than this after the time asked for is taken
/// as mistimed rather than waited for.
const MAX_LEAD: Duration = Duration::from_secs(60);

/// How PCM samples are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pcm {
    bytes: usize,
    float: bool,
    big_endian: bool,
    /// 8-bit samples are unsigned unless this says so.
    signed8: bool,
}

impl Pcm {
    /// From a codec id such as `pcm_s16le`.
    fn parse(codec: &str) -> Option<Pcm> {
        let kind = codec.strip_prefix("pcm_")?;
        let (kind, big_endian) = match kind.strip_suffix("be") {
            Some(k) => (k, true),
            None => (kind.strip_suffix("le").unwrap_or(kind), false),
        };
        let (bytes, float, signed8) = match kind {
            "u8" => (1, false, false),
            "s8" => (1, false, true),
            "s16" => (2, false, false),
            "s24" => (3, false, false),
            "s32" => (4, false, false),
            "f32" => (4, true, false),
            "f64" => (8, true, false),
            _ => return None,
        };
        Some(Pcm {
            bytes,
            float,
            big_endian,
            signed8,
        })
    }

    fn sample(&self, b: &[u8]) -> f32 {
        let mut le = [0u8; 8];
        let n = self.bytes;
        le[..n].copy_from_slice(&b[..n]);
        if self.big_endian {
            le[..n].reverse();
        }
        match (n, self.float) {
            (1, _) if self.signed8 => f32::from(le[0] as i8) / 128.0,
            (1, _) => (f32::from(le[0]) - 128.0) / 128.0,
            (2, _) => f32::from(i16::from_le_bytes([le[0], le[1]])) / 32768.0,
            (3, _) => (i32::from_le_bytes([0, le[0], le[1], le[2]]) >> 8) as f32 / 8_388_608.0,
            (4, true) => f32::from_le_bytes([le[0], le[1], le[2], le[3]]),
            (4, false) => i32::from_le_bytes([le[0], le[1], le[2], le[3]]) as f32 / 2_147_483_648.0,
            _ => f64::from_le_bytes(le) as f32,
        }
    }

    /// A packet's samples, interleaved, its channels as `mix` has them.
    fn decode(&self, data: &[u8], mix: &Downmix) -> Vec<f32> {
        let frame = self.bytes * mix.channels();
        let mut out = Vec::with_capacity(data.len() / frame * mix.out_channels());
        for f in data.chunks_exact(frame) {
            mix.fold(|c| self.sample(&f[c * self.bytes..]), &mut out);
        }
        out
    }
}

/// What turns the track's packets into samples.
enum Dec {
    Pcm(Pcm),
    #[cfg(feature = "audio")]
    Codec {
        decoder: Box<dyn oxideav_core::Decoder>,
        format: oxideav_core::SampleFormat,
        /// Whether a frame has come out: the shape the decoder states
        /// from then on is its frames'.
        started: bool,
        /// The order the codec gives its channels in, where the decoder
        /// states no layout.
        order: Order,
        /// Where AC-3's channels stand, which its decoder doesn't say.
        ac3: Option<crate::audio::Ac3Channels>,
    },
}

/// What [`Dec::Codec`]'s decoder is sent: `packet`. A packet that won't
/// decode is skipped, as players do.
#[cfg(feature = "audio")]
fn send(
    decoder: &mut dyn oxideav_core::Decoder,
    ac3: &mut Option<crate::audio::Ac3Channels>,
    packet: &Packet,
) {
    if let Some(ac3) = ac3 {
        ac3.sent(&packet.data);
    }
    let _ = decoder.send_packet(packet);
}

/// The track's parameters as its decoder wants them.
fn decoder_params(info: &StreamInfo) -> CodecParameters {
    decoder_params_of(&info.params)
}

/// An audio track's parameters (a stream's, from its init segment) as its
/// decoder wants them.
pub(super) fn decoder_params_of(params: &CodecParameters) -> CodecParameters {
    let mut params = params.clone();
    if params.codec_id.as_str() == "opus" {
        // Opus always decodes at 48 kHz; the header's rate is only the
        // original input's.
        params.sample_rate = Some(48_000);
        opus_head_from_dops(&mut params.extradata);
    }
    params
}

/// Make an Opus track's extradata from MP4 the Ogg `OpusHead` its decoder
/// reads; whether anything was changed.
///
/// A workaround for `oxideav-mp4` (seen in 0.0.11, `demux.rs`, the `dOps`
/// arm of the sample entry's child boxes): it hands over the `dOps` box's
/// body as it is behind the 8-byte `OpusHead` magic. But `dOps`
/// (Opus in ISOBMFF, 4.3.2) is not `OpusHead` (RFC 7845, 5.1) without its
/// magic: its `Version` is 0 where the header's is 1, and its `PreSkip`
/// (16 bits), `InputSampleRate` (32) and `OutputGain` (16) are big-endian
/// where the header's are little-endian. `oxideav-opus` (0.0.17) reads the
/// result as a header, so a pre-skip of 312 samples (`01 38`) is taken for
/// 14 337 and the first 0.3 s of the track is dropped. The fix belongs in
/// the demuxer: write version 1 and swap those three fields when it
/// prepends the magic.
///
/// Only extradata that still looks like `dOps` is touched (the magic, then
/// version 0, which no `OpusHead` has): once the demuxer hands a real
/// header over (version 1), or the bare `dOps` body (no magic), this leaves
/// it alone, and so does a second call. Matroska's `CodecPrivate` is an
/// `OpusHead` already.
pub(super) fn opus_head_from_dops(extradata: &mut [u8]) -> bool {
    let e = extradata;
    // The magic (8), version, channels, pre-skip (2), rate (4), gain (2),
    // mapping family.
    if e.len() < 19 || !e.starts_with(b"OpusHead") || e[8] != 0 {
        return false;
    }
    e[8] = 1;
    e[10..12].reverse();
    e[12..16].reverse();
    e[16..18].reverse();
    true
}

/// The decoder for a track, or why there's none.
fn decoder(params: &CodecParameters) -> Result<Dec, String> {
    let codec = params.codec_id.as_str();
    if let Some(pcm) = Pcm::parse(codec) {
        return Ok(Dec::Pcm(pcm));
    }
    #[cfg(feature = "audio")]
    if matches!(
        codec,
        "vorbis" | "opus" | "mp3" | "flac" | "aac" | "ac3" | "eac3"
    ) {
        return match crate::audio::decoder_for(params) {
            Ok(decoder) => Ok(Dec::Codec {
                decoder,
                format: crate::audio::emitted_format(params),
                started: false,
                order: Order::of_codec(codec),
                ac3: crate::audio::Ac3Channels::of_codec(codec),
            }),
            Err(e) => Err(format!("{codec} audio: {e}")),
        };
    }
    Err(match codec {
        "vorbis" | "opus" | "mp3" | "flac" | "ac3" | "eac3" => {
            format!("{codec} audio needs stipple's `audio` feature")
        }
        "aac" => "AAC audio needs stipple's `audio` feature".into(),
        other => format!("{other} audio: no decoder for it"),
    })
}

/// The file's audio track `track` (by its stream index; the first one
/// without), if it has it.
fn audio_stream(demuxer: &dyn Demuxer, track: Option<u32>) -> Option<&StreamInfo> {
    demuxer
        .streams()
        .iter()
        .filter(|s| s.params.media_type == MediaType::Audio)
        .find(|s| track.is_none_or(|t| s.index == t))
}

/// An audio track of a file: its stream index, what's said of it, and what
/// [`Video::sound`](super::Video::sound) would say playing it.
pub(super) struct Listed {
    pub(super) index: u32,
    pub(super) track: AudioTrack,
    pub(super) says: VideoSound,
}

/// What a container says of a track beyond its codec's parameters.
#[derive(Clone, Debug, Default)]
struct Labels {
    language: Option<String>,
    name: Option<String>,
    default: Option<bool>,
}

/// The file's audio tracks, in order.
pub(super) fn audio_tracks(source: &Source, demuxer: &dyn Demuxer, container: &str) -> Vec<Listed> {
    let streams = demuxer.streams();
    if !streams
        .iter()
        .any(|s| s.params.media_type == MediaType::Audio)
    {
        return Vec::new();
    }
    let labels = labels(source, container, streams);
    streams
        .iter()
        .filter(|s| s.params.media_type == MediaType::Audio)
        .map(|info| {
            let says = probe_params(&decoder_params(info));
            let said = labels.get(info.index as usize).cloned().unwrap_or_default();
            let p = &info.params;
            let mut track = AudioTrack::new(Some(p.codec_id.as_str().to_owned()));
            track.language = tracks::tagged(said.language.as_deref().or(p.language.as_deref()));
            track.label = said.name.as_deref().and_then(tracks::label);
            track.channels = p.channels.filter(|&c| c > 0);
            track.sample_rate = p.sample_rate.filter(|&r| r > 0);
            track.default = said.default.unwrap_or(true);
            track.playable = matches!(says, VideoSound::Plays { .. });
            Listed {
                index: info.index,
                track,
                says,
            }
        })
        .collect()
}

/// What the container says of each of `streams` (by stream index) that
/// the demuxer doesn't: MP4's languages, names and enabled tracks, read
/// from its `moov`; Matroska's names and default flags, from its own
/// demuxer's track entries.
fn labels(source: &Source, container: &str, streams: &[StreamInfo]) -> Vec<Labels> {
    match container {
        "mp4" => {
            let traks = match source {
                Source::Bytes(b) => mp4box::child(b, b"moov").map(|m| mp4box::moov_tracks(m.body)),
                Source::File(p) => file_moov(p).map(|m| mp4box::moov_tracks(&m)),
            }
            .unwrap_or_default();
            // (The demuxer numbers the tracks in order: said only where
            // the kinds agree.)
            streams
                .iter()
                .map(|s| match traks.get(s.index as usize) {
                    Some(t)
                        if (t.kind == mp4box::Kind::Audio)
                            == (s.params.media_type == MediaType::Audio) =>
                    {
                        Labels {
                            language: t.language.clone(),
                            name: t.name.clone(),
                            default: Some(t.enabled),
                        }
                    }
                    _ => Labels::default(),
                })
                .collect()
        }
        "matroska" | "webm" => {
            let ctx = super::player::context();
            let Ok(mkv) = open_input(source)
                .ok()
                .map(|input| oxideav_mkv::demux::open_typed(input, &ctx.codecs))
                .ok_or(())
                .and_then(|r| r.map_err(|_| ()))
            else {
                return Vec::new();
            };
            streams
                .iter()
                .map(|s| match mkv.track_identity(s.index) {
                    Some(t) => Labels {
                        language: t.language().map(str::to_owned),
                        name: t.name().map(str::to_owned),
                        default: Some(t.default() && t.enabled()),
                    },
                    None => Labels::default(),
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The body of an MP4 file's `moov` box, read from the file (64 MB at
/// most).
pub(super) fn file_moov(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut at = 0u64;
    while at + 8 <= len {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0u8; 16];
        f.read_exact(&mut head[..8]).ok()?;
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let (size, header) = match size32 {
            0 => (len - at, 8),
            1 => {
                f.read_exact(&mut head[8..]).ok()?;
                (u64::from_be_bytes(head[8..].try_into().ok()?), 16)
            }
            s => (u64::from(s), 8),
        };
        if size < header {
            return None;
        }
        if &head[4..8] == b"moov" {
            let body = size - header;
            if body > 64 << 20 {
                return None;
            }
            let mut out = vec![0; body as usize];
            f.read_exact(&mut out).ok()?;
            return Some(out);
        }
        at = at.checked_add(size)?;
    }
    None
}

/// The audio track's parameters as its decoder gets them.
#[cfg(all(test, feature = "audio"))]
pub(super) fn audio_params(demuxer: &dyn Demuxer) -> Option<CodecParameters> {
    audio_stream(demuxer, None).map(decoder_params)
}

/// Whether this build decodes an audio track of `params` (as
/// [`decoder_params_of`] gives them).
pub(super) fn probe_params(params: &CodecParameters) -> VideoSound {
    let codec = params.codec_id.as_str().to_owned();
    if params.sample_rate.is_none_or(|r| r == 0) {
        return VideoSound::Silent {
            reason: format!("{codec} audio: no sample rate"),
        };
    }
    match decoder(params) {
        Ok(_) => VideoSound::Plays { codec },
        Err(reason) => VideoSound::Silent { reason },
    }
}

/// One pass through the audio track: from a time on to its end.
struct Pass {
    demuxer: Box<dyn Demuxer>,
    index: u32,
    dec: Dec,
    /// The decoder's rate (the container's until its first frame).
    rate: u32,
    /// How the channels decoded (the decoder's, as `rate`) fold down to
    /// the one or two that play.
    mix: Downmix,
    /// Where the stream starts.
    at: Duration,
    /// The first packet, read to learn its time.
    first: Option<Packet>,
    /// The first samples, decoded at the open to learn the rate.
    ready: Option<Vec<f32>>,
    /// A first packet before zero (as an MP4 edit list puts it) holds the
    /// encoder's priming, which is cut. Only AAC's and AC-3's: an Opus
    /// decoder drops its header's pre-skip itself, and the others are
    /// taken from zero as they were before.
    cut_priming: bool,
    /// Frames to drop (the packet at the seek point starts before `at`).
    skip: u64,
    /// Frames of silence to play first (the track starts after `at`).
    lead: u64,
    flushed: bool,
    /// The video's duration, as the player says it: where a pass ends
    /// while the video loops.
    duration: Option<Duration>,
}

/// `ticks` of `tb` in nanoseconds, negative ones too (an MP4 edit list
/// puts an AAC encoder's priming before zero).
fn signed_nanos(ticks: i64, tb: TimeBase) -> i128 {
    let (num, den) = (tb.0.num as i128, tb.0.den as i128);
    if den <= 0 || num <= 0 {
        return 0;
    }
    ticks as i128 * num * 1_000_000_000 / den
}

/// The video's duration as the player says it: the container's, else the
/// picture track's.
fn video_duration(demuxer: &dyn Demuxer) -> Option<Duration> {
    demuxer
        .duration_micros()
        .filter(|&d| d > 0)
        .map(|d| Duration::from_micros(d as u64))
        .or_else(|| {
            let video = demuxer
                .streams()
                .iter()
                .find(|s| s.params.media_type == MediaType::Video)?;
            video.duration.map(|d| to_duration(d, video.time_base))
        })
        .filter(|d| !d.is_zero())
}

impl Pass {
    /// Open `source` again for its audio track `track` (by its stream
    /// index; the first without), at `at`: its first packet read and
    /// decoded, which says the rate and the channels.
    fn open(source: &Source, track: Option<u32>, at: Duration) -> Result<Self, String> {
        let (mut demuxer, _) = open_demuxer(source).map_err(|e| e.to_string())?;
        let duration = video_duration(&*demuxer);
        let info = audio_stream(&*demuxer, track)
            .ok_or_else(|| "no audio track".to_owned())?
            .clone();
        let params = decoder_params(&info);
        let dec = decoder(&params)?;
        let rate = params
            .sample_rate
            .filter(|&r| r > 0)
            .ok_or_else(|| "no sample rate".to_owned())?;
        demuxer.set_active_streams(&[info.index]);
        let time_base: TimeBase = info.time_base;
        if !at.is_zero()
            && demuxer
                .seek_to(info.index, to_ticks(at, time_base))
                .is_err()
        {
            // No index: read from the start, dropping what comes before.
            demuxer = open_demuxer(source).map_err(|e| e.to_string())?.0;
            demuxer.set_active_streams(&[info.index]);
        }
        let mut me = Self {
            demuxer,
            index: info.index,
            dec,
            rate,
            mix: mix_of(&params),
            at,
            first: None,
            ready: None,
            cut_priming: crate::audio::cuts_priming(params.codec_id.as_str()),
            skip: 0,
            lead: 0,
            flushed: false,
            duration,
        };
        me.align().map_err(|e| e.to_string())?;
        Ok(me)
    }

    /// Start `by` later than it was opened at: what's between is dropped
    /// (or the silence before the track shortened).
    fn start_later(&mut self, by: Duration) {
        let mut frames = (by.as_secs_f64() * f64::from(self.rate)).round() as u64;
        let lead = self.lead.min(frames);
        self.lead -= lead;
        frames -= lead;
        self.skip += frames;
        self.at += by;
    }

    /// The track's next packet; `None` at the end.
    fn packet(&mut self) -> Result<Option<Packet>, AudioError> {
        if let Some(p) = self.first.take() {
            return Ok(Some(p));
        }
        loop {
            match self.demuxer.next_packet() {
                Ok(p) if p.stream_index == self.index => return Ok(Some(p)),
                Ok(_) => {}
                Err(Error::Eof) => return Ok(None),
                Err(e) => return Err(AudioError::Decode(e.to_string())),
            }
        }
    }

    /// Read the first packet and decode up to its samples (the decoder's
    /// rate and channels are then known), and line the stream up with
    /// `at`: what the packet holds before it is dropped, a track that
    /// starts after it waits in silence.
    fn align(&mut self) -> Result<(), AudioError> {
        let Some(p) = self.packet()? else {
            return Ok(());
        };
        let time = p
            .pts
            .map(|pts| signed_nanos(pts, p.time_base))
            .map(|t| if self.cut_priming { t } else { t.max(0) });
        self.first = Some(p);
        self.ready = self.decode()?;
        if let Some(time) = time {
            let at = self.at.as_nanos() as i128;
            let frames = |ns: i128| (ns as f64 / 1e9 * f64::from(self.rate)).round() as u64;
            if time < at {
                self.skip = frames(at - time);
            } else if time - at <= MAX_LEAD.as_nanos() as i128 {
                self.lead = frames(time - at);
            }
        }
        Ok(())
    }

    /// The next decoded samples; `None` at the end.
    fn decode(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
        loop {
            #[cfg(feature = "audio")]
            if let Dec::Codec {
                decoder,
                format,
                started,
                order,
                ac3,
            } = &mut self.dec
            {
                match decoder.receive_frame() {
                    Ok(oxideav_core::Frame::Audio(a)) => {
                        if !*started {
                            *started = true;
                            // The first frame's shape, as the decoder states
                            // it once it has one (the older decoders state
                            // none: the container's stands).
                            if let Some(p) = decoder.output_params() {
                                if let Some(rate) = p.sample_rate.filter(|&r| r > 0) {
                                    self.rate = rate;
                                }
                                crate::audio::reshape_frames(&p, &mut self.mix, format, *order);
                            }
                        }
                        if let Some(ac3) = ac3 {
                            ac3.fit(&a, *format, &mut self.mix);
                        }
                        let out = crate::audio::convert_frame(
                            *format,
                            &self.mix,
                            &a.data,
                            a.samples as usize,
                        );
                        if out.is_empty() {
                            continue;
                        }
                        return Ok(Some(out));
                    }
                    // A new shape from here on (a stream spliced from
                    // others). The channels follow; the rate stays the
                    // first one's, the voice's.
                    Ok(oxideav_core::Frame::StreamParams(p)) => {
                        crate::audio::reshape_frames(&p, &mut self.mix, format, *order);
                        continue;
                    }
                    Ok(_) => continue,
                    Err(Error::NeedMore) => {}
                    Err(Error::Eof) => return Ok(None),
                    Err(e) => return Err(AudioError::Decode(e.to_string())),
                }
            }
            if self.flushed {
                return Ok(None);
            }
            let packet = self.packet()?;
            match (&mut self.dec, packet) {
                (Dec::Pcm(pcm), Some(p)) => {
                    let out = pcm.decode(&p.data, &self.mix);
                    if !out.is_empty() {
                        return Ok(Some(out));
                    }
                }
                (Dec::Pcm(_), None) => return Ok(None),
                #[cfg(feature = "audio")]
                (Dec::Codec { decoder, ac3, .. }, Some(p)) => send(&mut **decoder, ac3, &p),
                #[cfg(feature = "audio")]
                (Dec::Codec { decoder, .. }, None) => {
                    self.flushed = true;
                    decoder
                        .flush()
                        .map_err(|e| AudioError::Decode(e.to_string()))?;
                }
            }
        }
    }
}

/// Samples decoded from a stream's packet: interleaved, of the channels
/// `speakers` names (one to eight, where they stand).
pub(super) struct Chunk {
    pub(super) samples: Vec<f32>,
    pub(super) speakers: Speakers,
}

/// An audio track's packets decoded one at a time, as a stream's are fed.
pub(super) struct AudioDec {
    dec: Dec,
    /// The decoder's rate (the container's until its first frame).
    rate: u32,
    /// How the channels decoded come out.
    mix: Downmix,
}

/// `samples` of `mix`'s channels, where they stand.
fn chunk_of(mix: &Downmix, samples: Vec<f32>) -> Chunk {
    Chunk {
        samples,
        speakers: mix.speakers(),
    }
}

impl AudioDec {
    /// A decoder for a track of `params` (as [`decoder_params_of`] gives
    /// them), or why there's none.
    pub(super) fn new(params: &CodecParameters) -> Result<Self, String> {
        let dec = decoder(params)?;
        let rate = params
            .sample_rate
            .filter(|&r| r > 0)
            .ok_or_else(|| "no sample rate".to_owned())?;
        Ok(Self {
            dec,
            rate,
            mix: mix_of(params),
        })
    }

    /// Its rate: the decoder's once a frame has come out.
    pub(super) fn rate(&self) -> u32 {
        self.rate
    }

    /// Decode `packet`; what it gave goes to `out`. A packet that won't
    /// decode is skipped, as players do.
    pub(super) fn decode(&mut self, packet: &Packet, out: &mut Vec<Chunk>) {
        match &mut self.dec {
            Dec::Pcm(pcm) => {
                let samples = pcm.decode(&packet.data, &self.mix);
                if !samples.is_empty() {
                    out.push(chunk_of(&self.mix, samples));
                }
            }
            #[cfg(feature = "audio")]
            Dec::Codec { decoder, ac3, .. } => {
                send(&mut **decoder, ac3, packet);
                self.receive(out);
            }
        }
    }

    /// No more packets (the track ends, or another rendition's follow):
    /// what the decoder holds goes to `out`.
    pub(super) fn flush(&mut self, out: &mut Vec<Chunk>) {
        #[cfg(feature = "audio")]
        if let Dec::Codec { decoder, .. } = &mut self.dec {
            let _ = decoder.flush();
            self.receive(out);
        }
        let _ = out;
    }

    #[cfg(feature = "audio")]
    fn receive(&mut self, out: &mut Vec<Chunk>) {
        let Dec::Codec {
            decoder,
            format,
            started,
            order,
            ac3,
        } = &mut self.dec
        else {
            return;
        };
        loop {
            match decoder.receive_frame() {
                Ok(oxideav_core::Frame::Audio(a)) => {
                    if !*started {
                        *started = true;
                        if let Some(p) = decoder.output_params() {
                            if let Some(rate) = p.sample_rate.filter(|&r| r > 0) {
                                self.rate = rate;
                            }
                            crate::audio::reshape_frames(&p, &mut self.mix, format, *order);
                        }
                    }
                    if let Some(ac3) = ac3 {
                        ac3.fit(&a, *format, &mut self.mix);
                    }
                    let samples = crate::audio::convert_frame(
                        *format,
                        &self.mix,
                        &a.data,
                        a.samples as usize,
                    );
                    if !samples.is_empty() {
                        out.push(chunk_of(&self.mix, samples));
                    }
                }
                Ok(oxideav_core::Frame::StreamParams(p)) => {
                    crate::audio::reshape_frames(&p, &mut self.mix, format, *order);
                }
                Ok(_) => {}
                // NeedMore, the end, or a frame that won't decode.
                Err(_) => return,
            }
        }
    }
}

/// How a track of `params` folds its channels down, before its decoder
/// says (the container's channels and layout, the codec's order).
fn mix_of(params: &CodecParameters) -> Downmix {
    Downmix::new(
        usize::from(params.channels.unwrap_or(2).max(1)),
        params.channel_layout,
        Order::of_codec(params.codec_id.as_str()),
    )
}

impl Pass {
    /// The next samples, interleaved, of the channels `mix` has; `None` at
    /// the track's end.
    fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
        let out_ch = self.mix.out_channels();
        if self.lead > 0 {
            let n = self.lead.min(SILENCE_CHUNK);
            self.lead -= n;
            return Ok(Some(vec![0.0; n as usize * out_ch]));
        }
        loop {
            let next = match self.ready.take() {
                Some(chunk) => Some(chunk),
                None => self.decode()?,
            };
            let Some(mut chunk) = next else {
                return Ok(None);
            };
            // (The channels the chunk was decoded with.)
            let out_ch = self.mix.out_channels();
            if self.skip > 0 {
                let n = self.skip.min((chunk.len() / out_ch) as u64);
                self.skip -= n;
                chunk.drain(..n as usize * out_ch);
                if chunk.is_empty() {
                    continue;
                }
            }
            return Ok(Some(chunk));
        }
    }
}

/// The audio track from a time on, as the mixer's streams are read: to its
/// end, or while the video loops, pass after pass, each as long as the
/// video (the track cut there, or padded with silence to it) and the next
/// from the top, so one voice plays across the loop without a gap. Given
/// a pass opened elsewhere (a seek's), it goes on from that one.
pub(super) struct TrackStream {
    pass: Pass,
    source: Source,
    /// Shared with the player, for a voice of a video that may loop.
    looping: Option<Arc<Looping>>,
    /// Frames given out: since the stream opened, and in this pass.
    written: u64,
    in_pass: u64,
    /// Passes started after the first.
    wraps: u64,
    /// The track ran out in this pass.
    drained: bool,
    /// The stream's frame a seek's pass starts at, until the reader has
    /// been told.
    jump: Option<u64>,
}

impl TrackStream {
    /// Open `source` again for its first audio track, at `at`.
    #[cfg(test)]
    pub(super) fn open(source: &Source, at: Duration) -> Result<Self, String> {
        Self::open_track(source, None, at)
    }

    /// Open `source` again for its audio track `track` (by its stream
    /// index; the first without), at `at`: its first packet read and
    /// decoded, which says the rate and the channels. It plays to the
    /// track's end unless given a loop to follow.
    pub(super) fn open_track(
        source: &Source,
        track: Option<u32>,
        at: Duration,
    ) -> Result<Self, String> {
        Ok(Self {
            pass: Pass::open(source, track, at)?,
            source: source.clone(),
            looping: None,
            written: 0,
            in_pass: 0,
            wraps: 0,
            drained: false,
            jump: None,
        })
    }

    /// Go on into a next pass at a pass's end while `looping` says so.
    fn with_loop(mut self, looping: Arc<Looping>) -> Self {
        self.looping = Some(looping);
        self
    }

    /// Start `by` later than it was opened at: what's between is dropped
    /// (or the silence before the track shortened).
    pub(super) fn start_later(&mut self, by: Duration) {
        self.pass.start_later(by);
    }

    /// The frames this pass plays while looping: from where it starts to
    /// the video's end. `None` where the video's duration isn't known (the
    /// track's end ends it).
    fn pass_frames(&self) -> Option<u64> {
        let end = self.pass.duration?;
        let frames = |t: Duration| (t.as_secs_f64() * f64::from(self.pass.rate)).round() as u64;
        Some(frames(end).saturating_sub(frames(self.pass.at)))
    }

    /// Start the next pass, from the top; whether it could. It can't for
    /// a stream that doesn't loop, a track that won't open again (or opens
    /// at another rate than the voice's), or after a pass with nothing in
    /// it (which would go round without end).
    fn wrap(&mut self) -> bool {
        let Some(looping) = &self.looping else {
            return false;
        };
        if self.in_pass == 0 && self.wraps > 0 {
            return false;
        }
        let Ok(pass) = Pass::open(&self.source, Some(self.pass.index), Duration::ZERO) else {
            return false;
        };
        if pass.rate != self.pass.rate {
            return false;
        }
        self.pass = pass;
        self.in_pass = 0;
        self.wraps += 1;
        self.drained = false;
        lock(&looping.passes).starts.push_back(self.written);
        true
    }

    /// Go on from `pass` (a seek's): the next frame given out is its first,
    /// the stream's frame [`written`](Self::written), and the picture is
    /// in it.
    fn restart(&mut self, pass: Pass) {
        let at = pass.at;
        self.pass = pass;
        self.in_pass = 0;
        self.wraps = 0;
        self.drained = false;
        if let Some(looping) = &self.looping {
            lock(&looping.passes).restart(at, self.written);
            // (Passes come again, the track having ended or not.)
            looping.ended.store(false, Ordering::Release);
        }
        self.jump = Some(self.written);
    }

    /// Take a pass a seek has handed over, if one is waiting.
    fn take_seek(&mut self) {
        let pass = self.looping.as_ref().and_then(|l| lock(&l.seek).take());
        if let Some(pass) = pass {
            self.restart(pass);
        }
    }

    fn next(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
        loop {
            let looping = self
                .looping
                .as_ref()
                .is_some_and(|l| l.on.load(Ordering::Acquire));
            // While looping, what's left of the pass (where its end is
            // known).
            let room = if looping {
                self.pass_frames().map(|f| f.saturating_sub(self.in_pass))
            } else {
                None
            };
            if room == Some(0) {
                if self.wrap() {
                    continue;
                }
                return Ok(None);
            }
            let chunk = if self.drained {
                None
            } else {
                self.pass.next_chunk()?
            };
            // (The channels the chunk was decoded with.)
            let ch = self.pass.mix.out_channels();
            let mut chunk = match chunk {
                Some(chunk) => chunk,
                None => {
                    self.drained = true;
                    match room {
                        // Silence to the end of the pass.
                        Some(room) => vec![0.0; room.min(SILENCE_CHUNK) as usize * ch],
                        None if looping && self.wrap() => continue,
                        None => return Ok(None),
                    }
                }
            };
            if let Some(room) = room {
                chunk.truncate((room as usize).saturating_mul(ch));
            }
            let n = (chunk.len() / ch) as u64;
            self.in_pass += n;
            self.written += n;
            return Ok(Some(chunk));
        }
    }
}

impl PcmStream for TrackStream {
    fn rate(&self) -> u32 {
        self.pass.rate
    }

    fn channels(&self) -> u16 {
        self.pass.mix.out_channels() as u16
    }

    fn speakers(&self) -> Speakers {
        self.pass.mix.speakers()
    }

    fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
        self.take_seek();
        loop {
            let next = self.next();
            if matches!(next, Ok(Some(_))) {
                return next;
            }
            let Some(looping) = &self.looping else {
                return next;
            };
            // At the end, unless a seek has come meanwhile: on from there.
            // (One that comes after, the thread waits for.)
            let seek = lock(&looping.seek).take();
            match seek {
                Some(pass) => self.restart(pass),
                None => {
                    // No more passes come.
                    looping.ended.store(true, Ordering::Release);
                    return next;
                }
            }
        }
    }

    /// It plays once, from `at` to the end of the track or of the passes
    /// it loops: a seek hands it a pass to go on from instead.
    fn rewind(&mut self) -> Result<(), AudioError> {
        Ok(())
    }

    fn take_jump(&mut self) -> Option<u64> {
        self.jump.take()
    }

    fn poll_jump(&mut self) {
        self.take_seek();
    }

    fn may_jump(&self) -> bool {
        self.looping.is_some()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A looping voice's passes through the track, shared by the thread
/// decoding it (which starts them) and the player (whose picture loops
/// with them).
struct Looping {
    /// Go on into a next pass at the end of one: the video's looping,
    /// which the app may change as it plays.
    on: AtomicBool,
    /// The stream ended: no more passes come (unless a seek's).
    ended: AtomicBool,
    passes: Mutex<Passes>,
    /// The track opened where a seek went to, for the decoding thread to
    /// go on from.
    seek: Mutex<Option<Pass>>,
}

impl Looping {
    /// For a voice starting at media time `at`.
    fn new(on: bool, at: Duration) -> Self {
        Self {
            on: AtomicBool::new(on),
            ended: AtomicBool::new(false),
            passes: Mutex::new(Passes {
                base: at,
                ..Passes::default()
            }),
            seek: Mutex::new(None),
        }
    }
}

/// Where a looping stream's passes start, and which of them the picture
/// is in.
#[derive(Debug, Default)]
pub(super) struct Passes {
    /// The stream's frames before each pass the decoder started that the
    /// picture hasn't looped into, in order.
    starts: VecDeque<u64>,
    /// The pass the picture is in: the media time it starts at, and the
    /// stream's frames before it.
    base: Duration,
    before: u64,
    /// Loops the picture made before the decoder started their passes (a
    /// picture shorter than its sound): the passes started next are
    /// theirs.
    owed: u32,
}

impl Passes {
    /// The picture looped back to the start with `heard` of the stream's
    /// frames heard: it is in the pass whose start was heard last, else in
    /// the next one to start (which it waits for). A picture a little
    /// longer or shorter than the pass so loops with the sound, never
    /// drifting from it.
    pub(super) fn picture_looped(&mut self, heard: u64) {
        let mut last = None;
        while self.starts.front().is_some_and(|&s| s <= heard) {
            last = self.starts.pop_front();
        }
        match last.or_else(|| self.starts.pop_front()) {
            Some(start) => self.enter(start),
            None => self.owed += 1,
        }
    }

    /// The stream goes on from media time `at` at its frame `start` (a
    /// seek), and the picture with it: the passes started before are
    /// forgotten.
    fn restart(&mut self, at: Duration, start: u64) {
        self.starts.clear();
        self.owed = 0;
        self.base = at;
        self.before = start;
    }

    /// The picture is in the pass that starts at the stream's frame
    /// `start`, from the top.
    fn enter(&mut self, start: u64) {
        self.base = Duration::ZERO;
        self.before = start;
    }

    /// The media time of `t` into the stream (at `rate`), in the pass the
    /// picture is in: past the pass's end where the stream has gone on
    /// into the next and the picture hasn't, the next pass's start while
    /// the picture waits for it.
    pub(super) fn media(&mut self, t: Duration, rate: u32) -> Duration {
        while self.owed > 0
            && let Some(start) = self.starts.pop_front()
        {
            self.owed -= 1;
            self.enter(start);
        }
        if self.owed > 0 {
            return Duration::ZERO;
        }
        let before = Duration::from_secs_f64(self.before as f64 / f64::from(rate.max(1)));
        self.base + t.saturating_sub(before)
    }

    /// Whether the stream, played to its frame `played`, has gone on past
    /// the pass the picture is in.
    pub(super) fn beyond(&self, played: u64) -> bool {
        self.owed > 0 || self.starts.front().is_some_and(|&s| s <= played)
    }

    /// Whether the decoder has gone on into a pass the picture hasn't.
    fn ahead(&self) -> bool {
        self.owed > 0 || !self.starts.is_empty()
    }

    /// The decoder started a pass at the stream's frame `start`.
    #[cfg(test)]
    pub(super) fn started(&mut self, start: u64) {
        self.starts.push_back(start);
    }
}

/// The tempo a video's sound plays at (its playback rate), and when that
/// last changed: how much of the sound the output's latency holds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tempo {
    rate: f32,
    before: f32,
    since: Option<Instant>,
}

impl Tempo {
    pub(super) fn new(rate: f32) -> Self {
        Self {
            rate,
            before: rate,
            since: None,
        }
    }

    pub(super) fn rate(&self) -> f32 {
        self.rate
    }

    /// Play at `rate` from now on; whether that's a change.
    pub(super) fn set(&mut self, rate: f32) -> bool {
        self.set_at(rate, Instant::now())
    }

    pub(super) fn set_at(&mut self, rate: f32, now: Instant) -> bool {
        if rate == self.rate {
            return false;
        }
        self.before = self.rate;
        self.rate = rate;
        self.since = Some(now);
        true
    }

    /// The sound's own time the output's `latency` holds at `now`: what
    /// was handed to the output over the last `latency`, at the tempo it
    /// played at then. Right after a change of tempo the sound heard was
    /// handed over at the old one, so the time being heard doesn't jump.
    pub(super) fn latency(&self, latency: Duration, now: Instant) -> Duration {
        let rate = f64::from(self.rate);
        match self.since.map(|s| now.saturating_duration_since(s)) {
            Some(e) if e < latency => {
                e.mul_f64(rate) + (latency - e).mul_f64(f64::from(self.before))
            }
            _ => latency.mul_f64(rate),
        }
    }
}

/// A voice playing the track.
struct Live {
    voice: Voice,
    /// What the output played of the stream, which runs on across passes.
    clock: StreamClock,
    /// The stream's rate.
    rate: u32,
    /// Its passes, and the video's looping.
    looping: Arc<Looping>,
    running: bool,
    /// A seek handed over that the decoding thread hasn't made yet: the
    /// flush it makes, and the media time it goes on from.
    seek: Option<(u64, Duration)>,
}

impl Live {
    /// The media time a seek went to, while the thread decoding the track
    /// hasn't gone there yet (the clock still counts from before).
    fn seeking(&self) -> Option<Duration> {
        self.seek
            .filter(|(flush, _)| self.clock.flushes() < *flush)
            .map(|(_, at)| at)
    }

    /// Where the output has got to in the stream (`beyond` the pass the
    /// picture is in, and the media time): what's being played, not yet
    /// heard. A seek not made yet is where it went to.
    fn played(&self) -> (bool, Duration) {
        if let Some(at) = self.seeking() {
            return (false, at);
        }
        let played = self.clock.played();
        (self.beyond(played), self.media(played))
    }

    /// Stop the voice, and the thread decoding it, waited for: it holds
    /// the file.
    fn stop(self) {
        self.voice.stop();
        self.clock.close();
    }

    /// The stream's frames in `t` of it.
    fn frames(&self, t: Duration) -> u64 {
        (t.as_secs_f64() * f64::from(self.rate)).round() as u64
    }

    /// The media time of `t` into the stream (what its clock counts), in
    /// the pass the picture is in.
    fn media(&self, t: Duration) -> Duration {
        lock(&self.looping.passes).media(t, self.rate)
    }

    /// Whether the stream played to `t` has gone on past the pass the
    /// picture is in.
    fn beyond(&self, t: Duration) -> bool {
        lock(&self.looping.passes).beyond(self.frames(t))
    }
}

enum Playing {
    /// No voice: none started yet, or stopped for a loop of a voice that
    /// doesn't go on into the next pass.
    Stopped,
    Live(Live),
    /// Held silent for a seek: the voice goes on from where the next start
    /// says.
    Seeking(Live),
    /// Silent until the next seek: the track couldn't be opened again, or
    /// had gone on past the end when the video stopped looping.
    Dead,
}

/// How long a switch of audio track crossfades: the last track fading
/// out as the new one fades in.
const SWITCH_FADE: Duration = Duration::from_millis(30);

/// What [`Sound::select`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selected {
    /// Switched (or will play the track when it starts).
    Done,
    /// The sound had stopped for good (its last track couldn't be
    /// opened), or had gone on into a loop's next pass the picture hasn't
    /// reached: it plays again once started, where the picture is.
    Start,
    /// The track couldn't be opened: silent, for this reason.
    Failed(String),
}

/// The player's end of a video's sound.
pub(super) struct Sound {
    source: Source,
    audio: Audio,
    group: Group,
    gain: f32,
    tempo: Tempo,
    /// The audio tracks' stream indices, in the video's list, and the one
    /// playing.
    tracks: Vec<u32>,
    track: Option<u32>,
    playing: Playing,
    /// Whether the video loops: a voice then goes on into the track's next
    /// pass at the end of one.
    looping: bool,
}

impl Sound {
    /// The sound of `source`'s audio tracks (`tracks`, stream indices),
    /// track `chosen` of them playing.
    pub(super) fn new(
        source: Source,
        audio: Audio,
        group: Group,
        tracks: Vec<u32>,
        chosen: Option<usize>,
    ) -> Self {
        let track = chosen.and_then(|i| tracks.get(i).copied());
        Self {
            source,
            audio,
            group,
            gain: 1.0,
            tempo: Tempo::new(1.0),
            tracks,
            track,
            playing: if track.is_some() {
                Playing::Stopped
            } else {
                Playing::Dead
            },
            looping: false,
        }
    }

    fn params(&self) -> PlayParams {
        PlayParams::default()
            .volume(self.gain)
            .group(self.group)
            .tempo(self.tempo.rate())
    }

    /// How much of the sound the output's latency holds now, at the tempo.
    fn latency(&self) -> Duration {
        // (Asked each time: the output measures it as it plays.)
        self.tempo
            .latency(self.audio.output_latency(), Instant::now())
    }

    /// A voice playing `stream`, opened at media time `at`: held unless
    /// `running`, rising from silence over `fade`.
    fn play(&self, stream: TrackStream, at: Duration, running: bool, fade: Duration) -> Live {
        let looping = Arc::new(Looping::new(self.looping, at));
        let stream = stream.with_loop(looping.clone());
        let rate = stream.rate();
        let params = self.params().fade_in(fade);
        let (voice, clock) = self.audio.play_decoded(Box::new(stream), params, !running);
        Live {
            voice,
            clock,
            rate,
            looping,
            running,
            seek: None,
        }
    }

    /// The live voice, playing or held for a seek.
    fn live(&self) -> Option<&Live> {
        match &self.playing {
            Playing::Live(live) | Playing::Seeking(live) => Some(live),
            _ => None,
        }
    }

    /// Hold the voice silent for a seek: what it plays fades out at once,
    /// and the next [`start`](Self::start) has it go on from there, its
    /// thread handed the track opened there, so no new voice has to start
    /// up (and the picture waits for nothing but the sound to be heard).
    /// A voice that has played out its track is stopped: the start makes
    /// another. (One whose thread has decoded to the end goes on: the
    /// thread waits for a seek until the voice ends.)
    pub(super) fn hold(&mut self) {
        match std::mem::replace(&mut self.playing, Playing::Stopped) {
            Playing::Live(live) if live.voice.is_playing() => {
                live.clock.fence();
                self.playing = Playing::Seeking(live);
            }
            Playing::Live(live) => live.stop(),
            Playing::Seeking(live) => self.playing = Playing::Seeking(live),
            // (A seek plays again a sound that had stopped for good.)
            Playing::Stopped | Playing::Dead => {}
        }
    }

    /// Have `live`, held for a seek, go on from media time `at`: its
    /// thread is handed the track opened there. `false` if it can't (the
    /// track won't open there, or at another rate, or the voice ended
    /// before it was held): the voice is to be stopped.
    fn go_on(&self, live: &mut Live, at: Duration) -> bool {
        let Some(track) = self.track else {
            return false;
        };
        let Ok(pass) = Pass::open(&self.source, Some(track), at) else {
            return false;
        };
        if pass.rate != live.rate {
            return false;
        }
        // The flush the thread makes for it: the fence raised at the hold
        // waits for the same one.
        let flush = live.clock.flushes() + 1;
        // (Held, the voice doesn't end: if it plays now, its thread takes
        // the pass.)
        if !live.voice.is_playing() {
            return false;
        }
        *lock(&live.looping.seek) = Some(pass);
        live.seek = Some((flush, at));
        live.clock.wake();
        true
    }

    /// Play the track at `index` of the list from where the sound is:
    /// opened again there and crossfaded in (over [`SWITCH_FADE`]) as the
    /// last one fades out, the clock carrying on from the last one's.
    pub(super) fn select(&mut self, index: usize) -> Selected {
        let Some(&track) = self.tracks.get(index) else {
            return Selected::Done;
        };
        if self.track == Some(track) {
            return Selected::Done;
        }
        self.track = Some(track);
        let live = match std::mem::replace(&mut self.playing, Playing::Stopped) {
            Playing::Live(live) => live,
            // The next start plays it (a seek's: the held voice is the
            // last track's).
            Playing::Seeking(live) => {
                live.stop();
                return Selected::Done;
            }
            Playing::Stopped => return Selected::Done,
            Playing::Dead => return Selected::Start,
        };
        // Where the output has got to in the last track (what's being
        // played, not yet heard: the new one goes on from there).
        let (beyond, from) = live.played();
        if beyond {
            // Around a loop, it went on into the pass the picture hasn't
            // reached: the new one starts where the picture shows next.
            live.stop();
            return Selected::Start;
        }
        if !(live.running && live.voice.is_playing()) {
            // Held (or played out): the new one held where it was.
            let running = live.running;
            live.stop();
            self.start(from, running);
            return match self.playing {
                Playing::Dead => Selected::Failed("its audio track couldn't be opened".into()),
                _ => Selected::Done,
            };
        }
        match TrackStream::open_track(&self.source, Some(track), from) {
            Ok(mut stream) => {
                // The last one played on while this one opened.
                let now = live.played().1.max(from);
                stream.start_later(now - from);
                let next = self.play(stream, now, true, SWITCH_FADE);
                live.voice.fade_out(SWITCH_FADE);
                live.clock.close();
                self.playing = Playing::Live(next);
                Selected::Done
            }
            Err(e) => {
                live.stop();
                self.playing = Playing::Dead;
                Selected::Failed(format!("its audio track couldn't be opened: {e}"))
            }
        }
    }

    /// Whether there's no voice playing (one has to be started, or the
    /// voice held for a seek told where to go on from).
    pub(super) fn stopped(&self) -> bool {
        matches!(self.playing, Playing::Stopped | Playing::Seeking(_))
    }

    /// Play from media time `at`, running or held: the voice held for a
    /// seek goes on from there where it can, else a new one starts.
    pub(super) fn start(&mut self, at: Duration, running: bool) {
        match std::mem::replace(&mut self.playing, Playing::Stopped) {
            Playing::Seeking(mut live) => {
                if self.go_on(&mut live, at) {
                    self.playing = Playing::Live(live);
                    self.set_running(running);
                    return;
                }
                live.stop();
            }
            // A voice playing is stopped, its thread waited for, not let
            // go of still playing (a loop turned off mid-pass starts again
            // here).
            Playing::Live(live) => live.stop(),
            Playing::Stopped | Playing::Dead => {}
        }
        let Some(track) = self.track else {
            self.playing = Playing::Dead;
            return;
        };
        self.playing = match TrackStream::open_track(&self.source, Some(track), at) {
            Ok(stream) => Playing::Live(self.play(stream, at, running, Duration::ZERO)),
            Err(e) => {
                eprintln!("stipple: video: its sound stopped: {e}");
                Playing::Dead
            }
        };
    }

    /// Stop the voice (the video closing, a seek where the sound can't
    /// go on in it).
    pub(super) fn stop(&mut self) {
        if let Playing::Live(live) | Playing::Seeking(live) =
            std::mem::replace(&mut self.playing, Playing::Stopped)
        {
            live.stop();
        }
    }

    /// Hold the voice where it is, or carry on.
    pub(super) fn set_running(&mut self, running: bool) {
        if let Playing::Live(live) | Playing::Seeking(live) = &mut self.playing
            && live.running != running
        {
            live.running = running;
            if running {
                live.voice.resume();
            } else {
                live.voice.pause();
            }
        }
    }

    /// The voice's volume (the video's, zero while muted).
    pub(super) fn set_gain(&mut self, gain: f32) {
        if gain != self.gain {
            self.gain = gain;
            if let Some(live) = self.live() {
                live.voice.set_volume(gain);
            }
        }
    }

    /// The playback rate: the voice's tempo.
    pub(super) fn set_rate(&mut self, rate: f32) {
        if self.tempo.set(rate)
            && let Some(live) = self.live()
        {
            live.voice.set_tempo(rate);
        }
    }

    /// Whether the video loops: a voice goes on into the track's next pass
    /// at the end of one (from now on, for the one playing). Turned off
    /// once the voice's decoder has started the next pass, the voice starts
    /// again where it is, to end with the track; or, if that pass is being
    /// played already, stops until the next seek.
    pub(super) fn set_looping(&mut self, looping: bool) {
        if self.looping == looping {
            return;
        }
        self.looping = looping;
        let Some(live) = self.live() else {
            return;
        };
        live.looping.on.store(looping, Ordering::Release);
        if looping
            || matches!(self.playing, Playing::Seeking(_))
            || !lock(&live.looping.passes).ahead()
        {
            return;
        }
        let ((beyond, at), running) = (live.played(), live.running);
        if beyond {
            self.stop();
            self.playing = Playing::Dead;
        } else {
            self.start(at, running);
        }
    }

    /// The picture looped back to the start. A voice that loops goes on
    /// into the track's next pass, without a gap, the time heard going on
    /// from that pass's start; any other stops (the next start plays the
    /// track from the top).
    pub(super) fn loop_back(&mut self) {
        if let Playing::Live(live) = &self.playing
            && self.looping
            && live.voice.is_playing()
            && live.seeking().is_none()
        {
            let heard = live.frames(live.clock.played().saturating_sub(self.latency()));
            let mut passes = lock(&live.looping.passes);
            // (A stream that ended has no next pass to go on into.)
            if !live.looping.ended.load(Ordering::Acquire) || passes.ahead() {
                passes.picture_looped(heard);
                return;
            }
        }
        self.stop();
    }

    /// The media time being heard, while a voice plays the track: where it
    /// started plus what the output played of it, less what the output's
    /// latency holds (at the tempo), in the pass the picture is in (past
    /// its end until the picture loops into the next). `None` without a
    /// voice, or once the track has played out (the player then keeps time
    /// by the clock).
    pub(super) fn now(&self) -> Option<Duration> {
        match &self.playing {
            Playing::Live(live) if live.voice.is_playing() => Some(
                // (Where a seek went to, until it's made.)
                live.seeking().unwrap_or_else(|| {
                    live.media(live.clock.played().saturating_sub(self.latency()))
                }),
            ),
            _ => None,
        }
    }

    /// The voice playing (or held for a seek), if any.
    #[cfg(test)]
    pub(super) fn voice(&self) -> Option<Voice> {
        self.live().map(|live| live.voice.clone())
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.stop();
    }
}

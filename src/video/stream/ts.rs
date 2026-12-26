//! MPEG-TS media segments (HLS's before fragmented MP4) and HLS's packed
//! audio as fragmented MP4: a segment demuxed by oxideav-mpegts (packed
//! audio's frames cut by its splitter), its picture (H.264 or HEVC in
//! Annex B, its parameter sets among its own bytes; MPEG-2, its sequence
//! header there) and its sound (AAC, MP3, AC-3 or E-AC-3: `audio.rs`)
//! written out as an init segment and a media segment, which then go where
//! a stream's fragmented MP4 goes: the native player's reader, or the
//! browser's Media Source Extensions, which take neither.
//!
//! The init segment holds the segment's codec settings: its parameter sets
//! as an `avcC` or `hvcC` record, an MPEG-2 sequence header as its `esds`'s
//! decoder configuration, the sound's as its sample entry has them. A
//! segment that has no picture settings of its own (one that doesn't start
//! a GOP) is written with the last segment's. While the settings stay the
//! same, so does the init segment, which is fed once; settings that change
//! (another variant's segments) feed another: a rendition switch where
//! that segment begins. Where the backend refuses a picture's init segment
//! that has sound (a browser that doesn't play AC-3), the picture goes on
//! without it.
//!
//! Times stay the transport stream's: the picture's on its 90 kHz clock,
//! the sound's at its sample rate, each fragment's `tfdt` where its first
//! sample decodes (packed audio's first frame where its ID3 timestamp
//! says, on the same clock), so the segments go on the timeline as
//! fragmented MP4's do. The picture's samples are its access units: H.264's
//! and HEVC's with their units each after its length (4 bytes), less the
//! access unit delimiters, filler and the parameter sets the record holds;
//! MPEG-2's as they are.

use super::audio::{self, AudioConfig, Syntax};
use super::{FeedBackend, StreamTrack};
use crate::video::VideoError;
use oxideav_core::{Demuxer, Error, MediaType, Packet};
use oxideav_mpegts::MpegTsDemuxer;
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The clock of a transport stream's times.
const CLOCK: i64 = 90_000;

/// A frame's time where nothing says (1/30 s).
const FRAME: u32 = 3_000;

/// What a stream's backend keeps of the MPEG-TS segments fed, per track.
#[derive(Default)]
pub(crate) struct TsFeed {
    tracks: Mutex<[TsTrack; 2]>,
}

#[derive(Default)]
struct TsTrack {
    /// The codec settings the last segment was written with.
    video: Option<VideoConfig>,
    audio: Option<AudioConfig>,
    /// The init segment fed for them (`None` once the app fed one of its
    /// own).
    init: Option<Vec<u8>>,
    /// The last media segment's `mfhd` sequence number.
    sequence: u32,
    /// Sound the backend refused with the picture: left out of it.
    refused: Option<AudioConfig>,
}

impl TsFeed {
    /// Feed `bytes`, an MPEG-TS segment (or packed audio) of `track`
    /// starting at `at`, to `backend` as fragmented MP4: an init segment
    /// where its codec settings are new, then a media segment. The
    /// picture's segments carry their sound unless it comes `separate`ly.
    pub(crate) fn feed(
        &self,
        backend: &dyn FeedBackend,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
        separate: bool,
    ) -> Result<(), VideoError> {
        let mut want = match track {
            StreamTrack::Video => Want {
                video: true,
                audio: !separate,
            },
            StreamTrack::Audio => Want {
                video: false,
                audio: true,
            },
        };
        let i = track.index();
        let (video, audio, sequence, refused) = {
            let tracks = self.lock();
            let t = &tracks[i];
            (
                t.video.clone(),
                t.audio.clone(),
                t.sequence.wrapping_add(1),
                t.refused.clone(),
            )
        };
        let last = Last {
            video: video.as_ref(),
            audio: audio.as_ref(),
            refused: refused.as_ref(),
        };
        let mut r = remux_with(bytes.clone(), want, last, sequence)?;
        let fresh = |r: &Remuxed| self.lock()[i].init.as_deref() != Some(&r.init[..]);
        // (Not with the lock held: the backend's init forgets the last.)
        if fresh(&r) {
            match backend.init(track, r.init.clone().into()) {
                Err(VideoError::Unsupported(_)) if want.video && r.audio.is_some() => {
                    // The picture alone, which may play (a browser that
                    // doesn't take this sound); else what it says.
                    let sound = r.audio.take();
                    want.audio = false;
                    r = remux_with(bytes, want, last, sequence)?;
                    if fresh(&r) {
                        backend.init(track, r.init.clone().into())?;
                    }
                    self.lock()[i].refused = sound;
                }
                result => result?,
            }
        }
        {
            let mut tracks = self.lock();
            let t = &mut tracks[i];
            t.init = Some(r.init);
            t.video = r.video;
            t.audio = r.audio;
            t.sequence = t.sequence.wrapping_add(1);
        }
        backend.segment(track, at, r.segment.into())
    }

    /// The app fed `track` an init segment: the next MPEG-TS segment feeds
    /// its own again.
    pub(crate) fn forget(&self, track: StreamTrack) {
        self.lock()[track.index()].init = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, [TsTrack; 2]> {
        self.tracks.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Which of a segment's streams a track takes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Want {
    pub(crate) video: bool,
    pub(crate) audio: bool,
}

/// What a segment is written with besides its own bytes: the last
/// segment's settings, and sound the backend refused.
#[derive(Clone, Copy, Default)]
struct Last<'a> {
    video: Option<&'a VideoConfig>,
    audio: Option<&'a AudioConfig>,
    refused: Option<&'a AudioConfig>,
}

/// An MPEG-TS segment (or packed audio) as fragmented MP4.
pub(crate) struct Remuxed {
    /// `ftyp` and `moov`.
    pub(crate) init: Vec<u8>,
    /// `moof` and `mdat`.
    pub(crate) segment: Vec<u8>,
    /// The codec settings they were written with.
    pub(crate) video: Option<VideoConfig>,
    pub(crate) audio: Option<AudioConfig>,
}

/// Remux `bytes` (an MPEG-TS segment, or packed audio), the picture's
/// settings `video` and the sound's `audio` where it has none of its own
/// (those of the segment before).
#[cfg(all(test, not(target_arch = "wasm32")))] // (stream_tests.rs's)
pub(crate) fn remux(
    bytes: Arc<[u8]>,
    want: Want,
    video: Option<&VideoConfig>,
    audio: Option<&AudioConfig>,
    sequence: u32,
) -> Result<Remuxed, VideoError> {
    let last = Last {
        video,
        audio,
        refused: None,
    };
    remux_with(bytes, want, last, sequence)
}

fn remux_with(
    bytes: Arc<[u8]>,
    want: Want,
    last: Last<'_>,
    sequence: u32,
) -> Result<Remuxed, VideoError> {
    if oxideav_mpegts::detect_packet_layout(&bytes).is_none() {
        return remux_packed(&bytes, want, last.audio, sequence);
    }
    let ts_err = |e: Error| VideoError::Decode(format!("MPEG-TS: {e}"));
    let mut demuxer = MpegTsDemuxer::new(Box::new(Cursor::new(bytes))).map_err(ts_err)?;
    let streams = demuxer.streams().to_vec();
    let mut packets = Vec::new();
    loop {
        match demuxer.next_packet() {
            Ok(p) => packets.push(p),
            Err(Error::Eof) => break,
            Err(e) => return Err(ts_err(e)),
        }
    }
    let of = |index: u32| packets.iter().filter(move |p| p.stream_index == index);
    let mut tracks = Vec::new();

    let mut video_config = None;
    if want.video {
        let s = streams
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .ok_or_else(|| VideoError::Decode("no picture in this MPEG-TS segment".into()))?;
        let (config, samples) = match s.params.codec_id.as_str() {
            "h264" => video_samples(
                of(s.index),
                false,
                last.video.filter(|c| c.is(Picture::Avc)),
            )?,
            "h265" => video_samples(
                of(s.index),
                true,
                last.video.filter(|c| c.is(Picture::Hevc)),
            )?,
            "mpeg1video" | "mpeg2video" => {
                mpeg_samples(of(s.index), last.video.filter(|c| c.is(Picture::Mpeg)))?
            }
            other => {
                return Err(VideoError::Unsupported(format!(
                    "{other} in an MPEG-TS segment (H.264, HEVC and MPEG-2 play)"
                )));
            }
        };
        if samples.is_empty() {
            return Err(VideoError::Decode(
                "no picture in this MPEG-TS segment".into(),
            ));
        }
        tracks.push(Run::video(samples));
        video_config = Some(config);
    }

    let mut audio_config = None;
    if want.audio {
        let sound = streams
            .iter()
            .filter(|s| s.params.media_type == MediaType::Audio)
            .find_map(|s| Some((s, Syntax::of_codec(s.params.codec_id.as_str())?)));
        match sound {
            Some((s, syntax)) => {
                let language = s
                    .params
                    .language
                    .as_deref()
                    .and_then(|l| <[u8; 3]>::try_from(l.as_bytes()).ok())
                    .filter(|l| l.iter().all(u8::is_ascii_lowercase))
                    .unwrap_or(*b"und");
                let frames = of(s.index).map(|p| (&p.data[..], p.pts.or(p.dts)));
                let (config, run) = audio::samples(frames, syntax, language, last.audio);
                // Without frames of its own, the last one's settings keep
                // the init segment as it was.
                let config =
                    config.or_else(|| last.audio.cloned().filter(|a| a.language() == language));
                if want.video && config.is_some() && config.as_ref() == last.refused {
                    // The picture goes on without it.
                } else {
                    audio_config = config;
                    tracks.extend(run.filter(|_| audio_config.is_some()));
                }
            }
            None if !want.video => {
                let other = streams
                    .iter()
                    .find(|s| s.params.media_type == MediaType::Audio);
                return Err(match other {
                    Some(s) => VideoError::Unsupported(format!(
                        "{} sound in an MPEG-TS segment (AAC, MP3, AC-3 and E-AC-3 play)",
                        s.params.codec_id.as_str()
                    )),
                    None => VideoError::Decode("no sound in this MPEG-TS segment".into()),
                });
            }
            None => {}
        }
        if !want.video && audio_config.is_none() {
            return Err(VideoError::Decode(
                "no sound in this MPEG-TS segment".into(),
            ));
        }
    }
    write(video_config, audio_config, tracks, sequence)
}

/// Remux HLS's packed audio: the sound's segments alone.
fn remux_packed(
    bytes: &[u8],
    want: Want,
    last: Option<&AudioConfig>,
    sequence: u32,
) -> Result<Remuxed, VideoError> {
    let neither = || VideoError::Decode("not an MPEG-TS segment, nor packed audio".into());
    let (time, es) = audio::packed(bytes);
    // Its first frame at the start, or (after an ID3 tag) a little after.
    let near = if bytes.starts_with(b"ID3") { 4096 } else { 1 };
    let start = (0..es.len().min(near))
        .find(|&i| Syntax::sniff(&es[i..]).is_some())
        .ok_or_else(neither)?;
    let es = &es[start..];
    let syntax = Syntax::sniff(es).ok_or_else(neither)?;
    if want.video {
        return Err(VideoError::Decode(
            "packed audio has no picture: it's the sound's segments \
             (StreamOptions::separate_audio)"
                .into(),
        ));
    }
    let time = time.ok_or_else(|| {
        VideoError::Decode(
            "packed audio without the ID3 timestamp that places it \
             (com.apple.streaming.transportStreamTimestamp)"
                .into(),
        )
    })?;
    if audio::other_layer(es) {
        return Err(VideoError::Unsupported(
            "MPEG audio Layer I or II in packed audio (AAC, MP3, AC-3 and E-AC-3 play)".into(),
        ));
    }
    let frames = audio::split(es, syntax, time);
    let frames = frames.iter().map(|f| (&f.data[..], f.pts));
    let (config, run) = audio::samples(frames, syntax, *b"und", last);
    let (Some(config), Some(run)) = (config, run) else {
        return Err(VideoError::Decode(
            "no sound in this packed audio segment".into(),
        ));
    };
    write(None, Some(config), vec![run], sequence)
}

/// An init segment for `video` and `audio`, and a media segment of
/// `tracks` (their runs).
fn write(
    video: Option<VideoConfig>,
    audio: Option<AudioConfig>,
    mut tracks: Vec<Run>,
    sequence: u32,
) -> Result<Remuxed, VideoError> {
    let init = init_segment(video.as_ref(), audio.as_ref());
    // The tracks' ids: the picture's first.
    for run in &mut tracks {
        run.track = match run.kind {
            Kind::Video => 1,
            Kind::Audio => 1 + u32::from(video.is_some()),
        };
        if let (Kind::Audio, Some(a)) = (run.kind, audio.as_ref()) {
            run.base = rescale(run.base, i64::from(a.rate()));
        }
    }
    let segment = media_segment(sequence, &tracks)?;
    Ok(Remuxed {
        init,
        segment,
        video,
        audio,
    })
}

/// `t` of the 90 kHz clock at `rate` (to the nearest tick; before zero:
/// zero).
fn rescale(t: i64, rate: i64) -> i64 {
    ((i128::from(t.max(0)) * i128::from(rate) + i128::from(CLOCK) / 2) / i128::from(CLOCK))
        .min(i128::from(i64::MAX)) as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Video,
    Audio,
}

/// A track's samples in a media segment.
pub(super) struct Run {
    pub(super) kind: Kind,
    pub(super) track: u32,
    /// Its first sample's decode time, in its timescale (the sound's: on
    /// the 90 kHz clock until its rate is known).
    pub(super) base: i64,
    pub(super) samples: Vec<Sample>,
}

impl Run {
    fn video(samples: Vec<Sample>) -> Run {
        Run {
            kind: Kind::Video,
            track: 1,
            base: samples.first().map_or(0, |s| s.dts),
            samples,
        }
    }

    fn bytes(&self) -> usize {
        self.samples.iter().map(|s| s.data.len()).sum()
    }
}

pub(super) struct Sample {
    pub(super) data: Vec<u8>,
    pub(super) dts: i64,
    pub(super) duration: u32,
    /// Presentation less decode time.
    pub(super) offset: i32,
    pub(super) sync: bool,
}

// --- The picture ------------------------------------------------------------

/// A picture's codec, as this writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Picture {
    Avc,
    Hevc,
    /// MPEG-1 or MPEG-2 video.
    Mpeg,
}

/// A picture's codec settings: its parameter sets (or sequence header) and
/// what they say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoConfig {
    picture: Picture,
    /// MPEG's object type indication: 0x60 to 0x65 MPEG-2's profiles, 0x6A
    /// MPEG-1.
    oti: u8,
    /// The parameter sets the record holds (HEVC's VPS first, then the
    /// SPS, then the PPS).
    sets: Vec<Vec<u8>>,
    /// The `avcC` or `hvcC` record (its body), or MPEG's sequence header
    /// with its extensions.
    record: Vec<u8>,
    width: u16,
    height: u16,
}

impl VideoConfig {
    fn is(&self, picture: Picture) -> bool {
        self.picture == picture
    }
}

/// What a NAL unit is, as this cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Vps,
    Sps,
    Pps,
    /// An access unit delimiter or filler: not written.
    Dropped,
    /// An IDR (H.264) or IRAP (HEVC) picture's slice.
    Key,
    Slice,
    Other,
}

fn unit_kind(unit: &[u8], hevc: bool) -> Unit {
    let Some(&b) = unit.first() else {
        return Unit::Other;
    };
    if hevc {
        match (b >> 1) & 0x3f {
            32 => Unit::Vps,
            33 => Unit::Sps,
            34 => Unit::Pps,
            35 | 38 => Unit::Dropped,
            16..=21 => Unit::Key,
            0..=9 => Unit::Slice,
            _ => Unit::Other,
        }
    } else {
        match b & 0x1f {
            7 => Unit::Sps,
            8 => Unit::Pps,
            9 | 12 => Unit::Dropped,
            5 => Unit::Key,
            1 => Unit::Slice,
            _ => Unit::Other,
        }
    }
}

/// The NAL units of an Annex B access unit: what follows each start code
/// (`00 00 01`), less the zeros before the next.
pub(crate) fn units(es: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= es.len() {
        if es[i + 2] > 1 {
            i += 3;
        } else if es[i] == 0 && es[i + 1] == 0 && es[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(es.len(), |&n| n - 3);
        let mut unit = &es[s..end];
        while let [rest @ .., 0] = unit {
            unit = rest;
        }
        if !unit.is_empty() {
            out.push(unit);
        }
    }
    out
}

/// The picture's samples, from its access units (in decode order), and the
/// settings they're written with: those of the first parameter sets they
/// have, else `last`'s.
fn video_samples<'a>(
    packets: impl Iterator<Item = &'a Packet>,
    hevc: bool,
    last: Option<&VideoConfig>,
) -> Result<(VideoConfig, Vec<Sample>), VideoError> {
    struct Au<'a> {
        units: Vec<&'a [u8]>,
        pts: Option<i64>,
        dts: Option<i64>,
        flagged: bool,
    }
    let aus: Vec<Au<'a>> = packets
        .map(|p| Au {
            units: units(&p.data),
            pts: p.pts,
            dts: p.dts.or(p.pts),
            flagged: p.flags.keyframe,
        })
        .collect();
    // The segment's own settings: its parameter sets, up to the access
    // unit that has all the kinds a record needs.
    let mut sets: Vec<Vec<u8>> = Vec::new();
    let mut own = None;
    for au in &aus {
        for u in &au.units {
            if matches!(unit_kind(u, hevc), Unit::Vps | Unit::Sps | Unit::Pps)
                && !sets.iter().any(|s| s == u)
            {
                sets.push(u.to_vec());
            }
        }
        if let Some(c) = video_config(hevc, &sets) {
            own = Some(c);
            break;
        }
    }
    let config = match (own, last) {
        (Some(c), _) => c,
        (None, Some(l)) => l.clone(),
        (None, None) => {
            return Err(VideoError::Decode(
                "no parameter sets in this MPEG-TS segment or the ones before it".into(),
            ));
        }
    };
    let mut samples: Vec<Sample> = Vec::with_capacity(aus.len());
    // Once a parameter set the record doesn't hold comes, the ones that
    // follow stay in the samples, whatever they are.
    let mut in_band = false;
    let mut next_dts = None;
    for au in &aus {
        let Some(dts) = au.dts.or(next_dts) else {
            continue;
        };
        let mut data = Vec::new();
        let mut key = false;
        let mut intra = false;
        for u in &au.units {
            let kind = unit_kind(u, hevc);
            match kind {
                Unit::Dropped => continue,
                Unit::Vps | Unit::Sps | Unit::Pps => {
                    if !in_band && config.sets.iter().any(|s| s == u) {
                        continue;
                    }
                    in_band = true;
                }
                Unit::Key => key = true,
                Unit::Slice if !hevc && au.flagged => intra |= is_intra(u),
                _ => {}
            }
            let Ok(len) = u32::try_from(u.len()) else {
                continue;
            };
            data.extend_from_slice(&len.to_be_bytes());
            data.extend_from_slice(u);
        }
        if data.is_empty() {
            continue;
        }
        let pts = au.pts.unwrap_or(dts);
        samples.push(Sample {
            data,
            dts,
            duration: 0,
            offset: pts
                .saturating_sub(dts)
                .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            // (A random access point the stream marks on an H.264 I
            // picture that isn't an IDR one, as an encoder with recovery
            // points has them, is one too.)
            sync: key || intra,
        });
        next_dts = Some(dts);
    }
    time(&mut samples);
    Ok((config, samples))
}

/// Each sample lasts until the next decodes; the last as the one before
/// it.
fn time(samples: &mut [Sample]) {
    let mut last_duration = FRAME;
    for i in 0..samples.len() {
        if let Some(next) = samples.get(i + 1).map(|s| s.dts) {
            let d = next - samples[i].dts;
            if d > 0 {
                last_duration = u32::try_from(d).unwrap_or(u32::MAX);
            }
        }
        samples[i].duration = last_duration;
    }
}

/// Whether an H.264 slice is of an I (or SI) picture.
fn is_intra(unit: &[u8]) -> bool {
    let head = rbsp(&unit[1.min(unit.len())..unit.len().min(16)]);
    let mut b = Bits::new(&head);
    // first_mb_in_slice, then slice_type.
    b.ue().is_some() && matches!(b.ue().map(|t| t % 5), Some(2 | 4))
}

/// The settings of `sets` (VPS, SPS and PPS as they came): `None` until
/// each kind a record needs is there and its SPS reads.
fn video_config(hevc: bool, sets: &[Vec<u8>]) -> Option<VideoConfig> {
    let of = |kind: Unit| -> Vec<Vec<u8>> {
        sets.iter()
            .filter(|s| unit_kind(s, hevc) == kind && s.len() <= usize::from(u16::MAX))
            .cloned()
            .collect()
    };
    let (vps, sps, pps) = (of(Unit::Vps), of(Unit::Sps), of(Unit::Pps));
    if sps.is_empty() || pps.is_empty() || (hevc && vps.is_empty()) {
        return None;
    }
    let (record, width, height) = if hevc {
        let s = hevc_sps(&sps[0])?;
        let record = hvcc(&s, [(32, &vps), (33, &sps), (34, &pps)]);
        (record, s.width, s.height)
    } else {
        let s = avc_sps(&sps[0])?;
        (avcc(&s, &sps, &pps), s.width, s.height)
    };
    let sets = vps.into_iter().chain(sps).chain(pps).collect();
    Some(VideoConfig {
        picture: if hevc { Picture::Hevc } else { Picture::Avc },
        oti: 0,
        sets,
        record,
        width: u16::try_from(width).unwrap_or(0),
        height: u16::try_from(height).unwrap_or(0),
    })
}

/// A NAL unit's payload without its emulation prevention bytes (the `03`
/// of each `00 00 03`).
fn rbsp(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut zeros = 0;
    for &x in b {
        if zeros >= 2 && x == 3 {
            zeros = 0;
            continue;
        }
        zeros = if x == 0 { zeros + 1 } else { 0 };
        out.push(x);
    }
    out
}

/// Reads bits, the first the highest.
pub(super) struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(super) fn new(b: &'a [u8]) -> Self {
        Self { b, at: 0 }
    }

    pub(super) fn u(&mut self, n: u32) -> Option<u64> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = (v << 1) | u64::from((byte >> (7 - self.at % 8)) & 1);
            self.at += 1;
        }
        Some(v)
    }

    pub(super) fn skip(&mut self, n: usize) -> Option<()> {
        self.at += n;
        (self.at <= self.b.len() * 8).then_some(())
    }

    /// To the next byte (from the start).
    pub(super) fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }

    /// How many bits were read.
    pub(super) fn position(&self) -> usize {
        self.at
    }

    /// An unsigned Exp-Golomb code.
    fn ue(&mut self) -> Option<u64> {
        let mut zeros = 0;
        while self.u(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u64 << zeros) - 1 + self.u(zeros)?)
    }

    /// A signed Exp-Golomb code (its value skipped).
    fn se(&mut self) -> Option<()> {
        self.ue().map(drop)
    }
}

/// What an H.264 SPS says that its record and its picture's size need.
struct AvcSps {
    profile: u8,
    compatibility: u8,
    level: u8,
    chroma: u64,
    luma_depth: u64,
    chroma_depth: u64,
    width: u64,
    height: u64,
}

/// Read an H.264 SPS (ITU-T H.264, 7.3.2.1.1) as far as its cropping.
fn avc_sps(unit: &[u8]) -> Option<AvcSps> {
    let r = rbsp(unit.get(1..)?);
    let mut b = Bits::new(&r);
    let profile = b.u(8)? as u8;
    let compatibility = b.u(8)? as u8;
    let level = b.u(8)? as u8;
    b.ue()?; // seq_parameter_set_id
    let (mut chroma, mut separate, mut luma_depth, mut chroma_depth) = (1, false, 8, 8);
    if matches!(
        profile,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma = b.ue()?;
        if chroma > 3 {
            return None;
        }
        if chroma == 3 {
            separate = b.u(1)? == 1;
        }
        luma_depth = 8 + b.ue()?.min(8);
        chroma_depth = 8 + b.ue()?.min(8);
        b.u(1)?; // qpprime_y_zero_transform_bypass_flag
        if b.u(1)? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.u(1)? == 1 {
                    // scaling_list(): its deltas until one ends it.
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            let k = b.ue()? as i64;
                            let delta = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
                            next = (last + delta).rem_euclid(256);
                        }
                        if next != 0 {
                            last = next;
                        }
                    }
                }
            }
        }
    }
    b.ue()?; // log2_max_frame_num_minus4
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.u(1)?;
            b.se()?;
            b.se()?;
            let n = b.ue()?;
            if n > 255 {
                return None;
            }
            for _ in 0..n {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // max_num_ref_frames
    b.u(1)?; // gaps_in_frame_num_value_allowed_flag
    let mbs_wide = b.ue()?.checked_add(1)?;
    let map_units_high = b.ue()?.checked_add(1)?;
    let frames_only = b.u(1)?;
    if frames_only == 0 {
        b.u(1)?; // mb_adaptive_frame_field_flag
    }
    b.u(1)?; // direct_8x8_inference_flag
    let crop = if b.u(1)? == 1 {
        [b.ue()?, b.ue()?, b.ue()?, b.ue()?]
    } else {
        [0; 4]
    };
    let (sub_w, sub_h) = match chroma {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let flat = chroma == 0 || separate;
    let unit_x = if flat { 1 } else { sub_w };
    let unit_y = if flat { 1 } else { sub_h } * (2 - frames_only);
    let width = (mbs_wide * 16).checked_sub(unit_x * (crop[0] + crop[1]))?;
    let height =
        ((2 - frames_only) * map_units_high * 16).checked_sub(unit_y * (crop[2] + crop[3]))?;
    Some(AvcSps {
        profile,
        compatibility,
        level,
        chroma,
        luma_depth,
        chroma_depth,
        width,
        height,
    })
}

/// An `avcC` record (ISO/IEC 14496-15, 5.3.3.1): 4-byte lengths.
fn avcc(s: &AvcSps, sps: &[Vec<u8>], pps: &[Vec<u8>]) -> Vec<u8> {
    let (sps, pps) = (&sps[..sps.len().min(31)], &pps[..pps.len().min(255)]);
    let mut c = vec![
        1,
        s.profile,
        s.compatibility,
        s.level,
        0xff,
        0xe0 | sps.len() as u8,
    ];
    for set in sps {
        c.extend_from_slice(&(set.len() as u16).to_be_bytes());
        c.extend_from_slice(set);
    }
    c.push(pps.len() as u8);
    for set in pps {
        c.extend_from_slice(&(set.len() as u16).to_be_bytes());
        c.extend_from_slice(set);
    }
    if matches!(s.profile, 100 | 110 | 122 | 144) {
        c.push(0xfc | s.chroma as u8);
        c.push(0xf8 | (s.luma_depth - 8) as u8);
        c.push(0xf8 | (s.chroma_depth - 8) as u8);
        c.push(0); // numOfSequenceParameterSetExt
    }
    c
}

/// What an HEVC SPS says that its record and its picture's size need.
struct HevcSps {
    /// `profile_tier_level`'s general part: space, tier and profile, the
    /// compatibility flags, the constraint flags, the level.
    general: [u8; 12],
    sub_layers: u8,
    nested: bool,
    chroma: u64,
    luma_depth: u64,
    chroma_depth: u64,
    width: u64,
    height: u64,
}

/// Read an HEVC SPS (ITU-T H.265, 7.3.2.2.1) as far as its bit depths.
fn hevc_sps(unit: &[u8]) -> Option<HevcSps> {
    let r = rbsp(unit.get(2..)?);
    let general: [u8; 12] = r.get(1..13)?.try_into().ok()?;
    let mut b = Bits::new(&r);
    b.u(4)?; // sps_video_parameter_set_id
    let sub_layers = b.u(3)? as u8;
    let nested = b.u(1)? == 1;
    b.skip(96)?; // the general profile, tier and level
    let mut present = [(false, false); 8];
    for p in present.iter_mut().take(usize::from(sub_layers)) {
        *p = (b.u(1)? == 1, b.u(1)? == 1);
    }
    if sub_layers > 0 {
        b.skip(2 * (8 - usize::from(sub_layers)))?;
    }
    for &(profile, level) in present.iter().take(usize::from(sub_layers)) {
        if profile {
            b.skip(88)?;
        }
        if level {
            b.skip(8)?;
        }
    }
    b.ue()?; // sps_seq_parameter_set_id
    let chroma = b.ue()?;
    if chroma > 3 {
        return None;
    }
    if chroma == 3 {
        b.u(1)?; // separate_colour_plane_flag
    }
    let (w, h) = (b.ue()?, b.ue()?);
    let crop = if b.u(1)? == 1 {
        [b.ue()?, b.ue()?, b.ue()?, b.ue()?]
    } else {
        [0; 4]
    };
    let luma_depth = 8 + b.ue()?.min(8);
    let chroma_depth = 8 + b.ue()?.min(8);
    let (sub_w, sub_h) = match chroma {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    Some(HevcSps {
        general,
        sub_layers,
        nested,
        chroma,
        luma_depth,
        chroma_depth,
        width: w.checked_sub(sub_w * (crop[0] + crop[1]))?,
        height: h.checked_sub(sub_h * (crop[2] + crop[3]))?,
    })
}

/// An `hvcC` record (ISO/IEC 14496-15, 8.3.3.1): 4-byte lengths, each
/// array of `(type, sets)` complete.
fn hvcc(s: &HevcSps, arrays: [(u8, &Vec<Vec<u8>>); 3]) -> Vec<u8> {
    let mut c = vec![1];
    c.extend_from_slice(&s.general);
    c.extend_from_slice(&[
        0xf0, // min_spatial_segmentation_idc: 0
        0x00,
        0xfc, // parallelismType: 0
        0xfc | s.chroma as u8,
        0xf8 | (s.luma_depth - 8) as u8,
        0xf8 | (s.chroma_depth - 8) as u8,
        0, // avgFrameRate: unknown
        0,
        ((s.sub_layers.min(6) + 1) << 3) | (u8::from(s.nested) << 2) | 3,
        3,
    ]);
    for (kind, sets) in arrays {
        c.push(0x80 | kind);
        c.extend_from_slice(&(sets.len().min(usize::from(u16::MAX)) as u16).to_be_bytes());
        for set in sets.iter().take(usize::from(u16::MAX)) {
            c.extend_from_slice(&(set.len() as u16).to_be_bytes());
            c.extend_from_slice(set);
        }
    }
    c
}

/// MPEG-1 and MPEG-2 video's start codes this reads: a picture's, the
/// sequence header's, an extension's, user data's.
const PICTURE: u8 = 0x00;
const SEQUENCE: u8 = 0xb3;
const EXTENSION: u8 = 0xb5;
const USER_DATA: u8 = 0xb2;

/// Where each start code (`00 00 01`) of `es` is, and its value.
fn start_codes(es: &[u8]) -> impl Iterator<Item = (usize, u8)> + '_ {
    es.windows(4)
        .enumerate()
        .filter(|(_, w)| w[..3] == [0, 0, 1])
        .map(|(i, w)| (i, w[3]))
}

/// MPEG video's samples, from its pictures (each PES packet's payload, in
/// decode order), and the settings they're written with: those of the
/// first sequence header they have, else `last`'s.
fn mpeg_samples<'a>(
    packets: impl Iterator<Item = &'a Packet>,
    last: Option<&VideoConfig>,
) -> Result<(VideoConfig, Vec<Sample>), VideoError> {
    let packets: Vec<&Packet> = packets.collect();
    let config = match (packets.iter().find_map(|p| mpeg_config(&p.data)), last) {
        (Some(c), _) => c,
        (None, Some(l)) => l.clone(),
        (None, None) => {
            return Err(VideoError::Decode(
                "no sequence header in this MPEG-TS segment or the ones before it".into(),
            ));
        }
    };
    let mut samples: Vec<Sample> = Vec::with_capacity(packets.len());
    let mut next_dts = None;
    for p in packets {
        let Some(dts) = p.dts.or(p.pts).or(next_dts) else {
            continue;
        };
        if p.data.is_empty() {
            continue;
        }
        // An I picture: picture_coding_type 1, after the 10 bits of
        // temporal_reference.
        let sync = start_codes(&p.data)
            .find(|&(_, code)| code == PICTURE)
            .and_then(|(at, _)| p.data.get(at + 5))
            .is_some_and(|b| (b >> 3) & 7 == 1);
        samples.push(Sample {
            data: p.data.clone(),
            dts,
            duration: 0,
            offset: p
                .pts
                .unwrap_or(dts)
                .saturating_sub(dts)
                .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            sync,
        });
        next_dts = Some(dts);
    }
    time(&mut samples);
    Ok((config, samples))
}

/// The settings of the sequence header in `es`, if it has one (ISO/IEC
/// 13818-2, 6.2.2.1 and 6.2.2.3): the header and its extensions (and user
/// data) up to what follows them, as MP4's decoder configuration; its
/// picture's size; MPEG-2's profile (MPEG-1 without a sequence extension).
fn mpeg_config(es: &[u8]) -> Option<VideoConfig> {
    let mut codes = start_codes(es).skip_while(|&(_, code)| code != SEQUENCE);
    let (start, _) = codes.next()?;
    let end = codes
        .find(|&(_, code)| !matches!(code, EXTENSION | USER_DATA))
        .map_or(es.len(), |(at, _)| at);
    let record = es[start..end].to_vec();
    let h = record.get(4..7)?;
    let mut width = (u16::from(h[0]) << 4) | u16::from(h[1] >> 4);
    let mut height = (u16::from(h[1] & 0x0f) << 8) | u16::from(h[2]);
    // The sequence extension (its identifier 1).
    let extension = start_codes(&record)
        .filter(|&(_, code)| code == EXTENSION)
        .find_map(|(at, _)| record.get(at + 4..at + 7).filter(|e| e[0] >> 4 == 1));
    let oti = match extension {
        Some(e) => {
            // profile_and_level_indication, then progressive_sequence,
            // chroma_format and the sizes' top bits.
            let profile_level = ((e[0] & 0x0f) << 4) | (e[1] >> 4);
            width |= u16::from(((e[1] & 1) << 1) | (e[2] >> 7)) << 12;
            height |= u16::from((e[2] >> 5) & 3) << 12;
            match (profile_level >> 7, (profile_level >> 4) & 7) {
                (0, 5) => 0x60, // Simple
                (0, 3) => 0x62, // SNR
                (0, 2) => 0x63, // Spatial
                (0, 1) => 0x64, // High
                // 4:2:2 (its escaped codes)
                (1, _) if matches!(profile_level, 0x82 | 0x85) => 0x65,
                _ => 0x61, // Main
            }
        }
        None => 0x6a,
    };
    Some(VideoConfig {
        picture: Picture::Mpeg,
        oti,
        sets: Vec::new(),
        record,
        width,
        height,
    })
}

// --- Writing fragmented MP4 ---------------------------------------------------

pub(super) fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len() + 8);
    b.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    b.extend_from_slice(kind);
    b.extend_from_slice(body);
    b
}

/// A full box: its version and flags, then `body`.
pub(super) fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let head = ((u32::from(version) << 24) | flags).to_be_bytes();
    bx(kind, &[&head[..], body].concat())
}

/// The unity matrix (16.16, the last row 2.30).
fn matrix() -> Vec<u8> {
    [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

/// `ftyp` and a `moov` with a track for each of `video` and `audio` (ids 1
/// and 2, or 1 for the one there is), no samples, and `mvex`.
fn init_segment(video: Option<&VideoConfig>, audio: Option<&AudioConfig>) -> Vec<u8> {
    let ftyp = bx(
        b"ftyp",
        &[&b"isom"[..], &0x200u32.to_be_bytes(), b"isomiso6mp41"].concat(),
    );
    let mut traks = Vec::new();
    let mut trexs = Vec::new();
    let mut id = 0u32;
    if let Some(v) = video {
        id += 1;
        let (kind, config) = match v.picture {
            Picture::Avc => (b"avc1", bx(b"avcC", &v.record)),
            Picture::Hevc => (b"hvc1", bx(b"hvcC", &v.record)),
            // A visual stream (4), not upstream.
            Picture::Mpeg => (
                b"mp4v",
                full(b"esds", 0, 0, &es_descriptor(v.oti, 0x11, Some(&v.record))),
            ),
        };
        let entry = bx(
            kind,
            &[
                &[0u8; 6][..],
                &1u16.to_be_bytes(), // data_reference_index
                &[0; 16],
                &v.width.to_be_bytes(),
                &v.height.to_be_bytes(),
                &0x0048_0000u32.to_be_bytes(), // 72 dpi
                &0x0048_0000u32.to_be_bytes(),
                &[0; 4],
                &1u16.to_be_bytes(), // frame_count
                &[0; 32],            // compressorname
                &0x0018u16.to_be_bytes(),
                &(-1i16).to_be_bytes(),
                &config,
            ]
            .concat(),
        );
        let size = (u32::from(v.width) << 16, u32::from(v.height) << 16);
        traks.push(trak(id, CLOCK as u32, *b"und", entry, Some(size)));
        trexs.push(trex(id));
    }
    if let Some(a) = audio {
        id += 1;
        traks.push(trak(id, a.rate(), a.language(), a.sample_entry(), None));
        trexs.push(trex(id));
    }
    let mvhd = full(
        b"mvhd",
        0,
        0,
        &[
            &[0u8; 8][..],                 // creation and modification times
            &1000u32.to_be_bytes(),        // timescale
            &[0; 4],                       // duration
            &0x0001_0000u32.to_be_bytes(), // rate
            &0x0100u16.to_be_bytes(),      // volume
            &[0; 10],
            &matrix(),
            &[0; 24],
            &(id + 1).to_be_bytes(), // next_track_ID
        ]
        .concat(),
    );
    let mvex = bx(b"mvex", &trexs.concat());
    let moov = bx(b"moov", &[mvhd, traks.concat(), mvex].concat());
    [ftyp, moov].concat()
}

/// A track's `trak`: `size` (16.16) for a picture, `None` for sound.
fn trak(
    id: u32,
    timescale: u32,
    language: [u8; 3],
    entry: Vec<u8>,
    size: Option<(u32, u32)>,
) -> Vec<u8> {
    let (width, height) = size.unwrap_or((0, 0));
    let tkhd = full(
        b"tkhd",
        0,
        3, // enabled, in the movie
        &[
            &[0u8; 8][..], // creation and modification times
            &id.to_be_bytes(),
            &[0; 4],
            &[0; 4], // duration
            &[0; 8],
            &[0; 4], // layer, alternate_group
            &(if size.is_some() { 0u16 } else { 0x0100 }).to_be_bytes(), // volume
            &[0; 2],
            &matrix(),
            &width.to_be_bytes(),
            &height.to_be_bytes(),
        ]
        .concat(),
    );
    let packed = language.iter().fold(0u16, |p, &c| {
        (p << 5) | u16::from(c.saturating_sub(0x60) & 0x1f)
    });
    let mdhd = full(
        b"mdhd",
        0,
        0,
        &[
            &[0u8; 8][..],
            &timescale.to_be_bytes(),
            &[0; 4], // duration
            &packed.to_be_bytes(),
            &[0; 2],
        ]
        .concat(),
    );
    let (handler, name, header) = match size {
        Some(_) => (
            b"vide",
            &b"VideoHandler\0"[..],
            full(b"vmhd", 0, 1, &[0; 8]),
        ),
        None => (
            b"soun",
            &b"SoundHandler\0"[..],
            full(b"smhd", 0, 0, &[0; 4]),
        ),
    };
    let hdlr = full(
        b"hdlr",
        0,
        0,
        &[&[0u8; 4][..], handler, &[0; 12], name].concat(),
    );
    let dinf = bx(
        b"dinf",
        &full(
            b"dref",
            0,
            0,
            &[&1u32.to_be_bytes()[..], &full(b"url ", 0, 1, &[])].concat(),
        ),
    );
    let stbl = bx(
        b"stbl",
        &[
            full(b"stsd", 0, 0, &[&1u32.to_be_bytes()[..], &entry].concat()),
            full(b"stts", 0, 0, &[0; 4]),
            full(b"stsc", 0, 0, &[0; 4]),
            full(b"stsz", 0, 0, &[0; 8]),
            full(b"stco", 0, 0, &[0; 4]),
        ]
        .concat(),
    );
    let minf = bx(b"minf", &[header, dinf, stbl].concat());
    let mdia = bx(b"mdia", &[mdhd, hdlr, minf].concat());
    bx(b"trak", &[tkhd, mdia].concat())
}

fn trex(id: u32) -> Vec<u8> {
    full(
        b"trex",
        0,
        0,
        &[&id.to_be_bytes()[..], &1u32.to_be_bytes(), &[0; 12]].concat(),
    )
}

/// An MPEG-4 descriptor (ISO/IEC 14496-1, 8.3.3): its tag, its length in
/// 7-bit groups (each but the last flagged), its body.
fn descriptor(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut groups = vec![(body.len() & 0x7f) as u8];
    let mut rest = body.len() >> 7;
    while rest > 0 {
        groups.push(0x80 | (rest & 0x7f) as u8);
        rest >>= 7;
    }
    let mut out = vec![tag];
    out.extend(groups.iter().rev());
    out.extend_from_slice(body);
    out
}

/// An `esds` body's ES_Descriptor (ISO/IEC 14496-1, 7.2.6.5) for a stream
/// of object type `oti` and `kind` (its streamType and upStream bits, then
/// a reserved 1), with its decoder's configuration `dsi`, if it has one
/// (AAC's AudioSpecificConfig, MPEG-2's sequence header).
pub(super) fn es_descriptor(oti: u8, kind: u8, dsi: Option<&[u8]>) -> Vec<u8> {
    let config = descriptor(
        0x04,
        &[
            &[oti, kind][..],
            &[0; 3], // bufferSizeDB
            &[0; 8], // max and average bit rates
            &dsi.map(|d| descriptor(0x05, d)).unwrap_or_default(),
        ]
        .concat(),
    );
    descriptor(
        0x03,
        &[&[0u8, 0, 0][..], &config, &descriptor(0x06, &[0x02])].concat(),
    )
}

/// A media segment: a `moof` with a `traf` for each run (its samples'
/// data at the moof's offsets, `default-base-is-moof`), then the `mdat`.
fn media_segment(sequence: u32, runs: &[Run]) -> Result<Vec<u8>, VideoError> {
    let total: usize = runs.iter().map(Run::bytes).sum();
    let Ok(mdat_size) = u32::try_from(total + 8) else {
        return Err(VideoError::Decode("an MPEG-TS segment over 4 GB".into()));
    };
    // Written once to know its size, then with the data's offsets.
    let probe = moof(sequence, runs, &vec![0; runs.len()]);
    let mut offsets = Vec::with_capacity(runs.len());
    let mut at = probe.len() + 8;
    for run in runs {
        offsets.push(i32::try_from(at).unwrap_or(i32::MAX));
        at += run.bytes();
    }
    let mut out = moof(sequence, runs, &offsets);
    out.reserve(total + 8);
    out.extend_from_slice(&mdat_size.to_be_bytes());
    out.extend_from_slice(b"mdat");
    for s in runs.iter().flat_map(|r| &r.samples) {
        out.extend_from_slice(&s.data);
    }
    Ok(out)
}

fn moof(sequence: u32, runs: &[Run], offsets: &[i32]) -> Vec<u8> {
    let mfhd = full(b"mfhd", 0, 0, &sequence.to_be_bytes());
    let trafs: Vec<Vec<u8>> = runs
        .iter()
        .zip(offsets)
        .map(|(run, &offset)| {
            // default-base-is-moof
            let tfhd = full(b"tfhd", 0, 0x02_0000, &run.track.to_be_bytes());
            let tfdt = full(b"tfdt", 1, 0, &(run.base.max(0) as u64).to_be_bytes());
            let video = run.kind == Kind::Video;
            // The data offset, each sample's duration and size, and the
            // picture's flags and composition offsets.
            let flags = if video { 0xf01 } else { 0x301 };
            let mut body = Vec::with_capacity(8 + run.samples.len() * 16);
            body.extend_from_slice(&(run.samples.len() as u32).to_be_bytes());
            body.extend_from_slice(&offset.to_be_bytes());
            for s in &run.samples {
                body.extend_from_slice(&s.duration.to_be_bytes());
                body.extend_from_slice(&(s.data.len() as u32).to_be_bytes());
                if video {
                    // Depends on no other / depends on others, not a sync
                    // sample.
                    let f: u32 = if s.sync { 0x0200_0000 } else { 0x0101_0000 };
                    body.extend_from_slice(&f.to_be_bytes());
                    body.extend_from_slice(&s.offset.to_be_bytes());
                }
            }
            let trun = full(b"trun", u8::from(video), flags, &body);
            bx(b"traf", &[tfhd, tfdt, trun].concat())
        })
        .collect();
    bx(b"moof", &[mfhd, trafs.concat()].concat())
}

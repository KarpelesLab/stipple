//! A stream the app feeds, natively: the segments fed, demuxed as they come
//! ([`fragment`]) and kept as packets placed on the
//! stream's timeline, per track; what reads them in order (the picture's
//! decoder here, the sound's thread in [`fed_sound`](super::fed_sound));
//! and the picture's side of the player ([`FedVideo`]), which opens a
//! decoder for each rendition where its segments begin.
//!
//! The segments are chained by their decode times: the next segment read
//! is the one that starts where the last one ended (a segment fed over
//! others took their place when it was fed). Their presentation spans
//! say what is fed (`Video::buffered`) and what is missing (`on_need`).

use super::fragment::{self, SegmentReader};
use super::light::Light;
use super::player::{Coded, Decoded, FrameDecoder, Frames, Next, can_decode, make_decoder};
use super::sound;
use super::stream::ts::TsFeed;
use super::stream::{
    Asking, FeedBackend, JOIN, NeedFn, Span, StreamOptions, StreamTrack, Timeline, covered, dur,
    intersect, merge, ns, ranges, resume, wanted,
};
use super::tracks::{self, AudioTrack};
use super::{Shared, VideoError, VideoSound, mp4box};
use crate::audio::Audio;
use crate::geometry::PhysicalSize;
use crate::render::ExternalImage;
use oxideav_core::{CodecParameters, MediaType, Packet, TimeBase};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// How far a segment may start before the end of the one read last and
/// still follow it (timelines rounded differently). Less than any
/// segment: one fed over the segment being read starts a whole segment
/// earlier.
const SLACK: i64 = 100_000_000;

/// One rendition of a track: what its init segment said.
pub(super) struct Rendition {
    /// Distinct per init segment fed: a new one opens a new decoder.
    pub(super) id: u64,
    /// The track's parameters (the audio's as its decoder wants them).
    pub(super) params: CodecParameters,
    /// The track's stream, among the reader's.
    stream: u32,
    reader: Arc<dyn SegmentReader>,
    /// What the init segment says of the video's light (its sample entry's
    /// `clli` and `mdcv`): its pictures' tone mapping starts from it.
    pub(super) light: Light,
}

/// A packet fed, with its times on the timeline (nanoseconds).
pub(super) struct FedPacket {
    pub(super) packet: Packet,
    pub(super) pts: i64,
    pub(super) dts: i64,
    pub(super) dur: i64,
}

/// One track's part of a media segment.
pub(super) struct Segment {
    pub(super) rendition: Arc<Rendition>,
    /// In decode order.
    pub(super) packets: Vec<FedPacket>,
    /// What it shows: the first presentation time to the end of the last.
    pub(super) start: i64,
    pub(super) end: i64,
    /// Its decode times: the first, and the end of the last.
    dts_start: i64,
    pub(super) dts_end: i64,
}

/// `ticks` of `tb` in nanoseconds, before zero too.
fn ticks_ns(ticks: i64, tb: TimeBase) -> i64 {
    let (num, den) = (i128::from(tb.0.num), i128::from(tb.0.den));
    if num <= 0 || den <= 0 {
        return 0;
    }
    (i128::from(ticks) * num * 1_000_000_000 / den).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// A packet's decode time, in its own time (nanoseconds).
fn decode_time(p: &Packet) -> Option<i64> {
    p.dts.or(p.pts).map(|t| ticks_ns(t, p.time_base))
}

impl Segment {
    /// `packets` (of one track, in decode order) placed `offset` from
    /// their own times.
    fn new(rendition: Arc<Rendition>, packets: Vec<Packet>, offset: i64) -> Option<Segment> {
        let n = packets.len();
        if n == 0 {
            return None;
        }
        let dts: Vec<Option<i64>> = packets.iter().map(decode_time).collect();
        let mut out: Vec<FedPacket> = Vec::with_capacity(n);
        // A frame's time where nothing says (1/30 s), else the last known.
        let mut last_dur = 33_333_333i64;
        for (i, p) in packets.into_iter().enumerate() {
            let own_dur = p
                .duration
                .filter(|&d| d > 0)
                .map(|d| ticks_ns(d, p.time_base))
                .or_else(|| match (dts[i], dts.get(i + 1).copied().flatten()) {
                    (Some(a), Some(b)) if b > a => Some(b - a),
                    _ => None,
                });
            let d = own_dur.unwrap_or(last_dur);
            last_dur = d;
            let prev_end = out.last().map(|q| q.dts + q.dur);
            let decode = dts[i]
                .map(|t| t.saturating_add(offset))
                .or(prev_end)
                .unwrap_or(offset);
            let present = p
                .pts
                .map(|t| ticks_ns(t, p.time_base).saturating_add(offset))
                .unwrap_or(decode);
            out.push(FedPacket {
                packet: p,
                pts: present,
                dts: decode,
                dur: d,
            });
        }
        let start = out.iter().map(|p| p.pts).min()?;
        let end = out.iter().map(|p| p.pts.saturating_add(p.dur)).max()?;
        let dts_start = out.first()?.dts;
        let last = out.last()?;
        let dts_end = last.dts.saturating_add(last.dur);
        Some(Segment {
            rendition,
            packets: out,
            start,
            end,
            dts_start,
            dts_end,
        })
    }
}

/// What's fed of one track.
#[derive(Default)]
pub(super) struct TrackStore {
    /// The last init segment's: the segments fed now are of it.
    pub(super) rendition: Option<Arc<Rendition>>,
    /// By decode time.
    pub(super) segments: Vec<Arc<Segment>>,
    /// The discontinuity the segments fed now are of.
    epoch: u64,
    /// The furthest presentation and decode ends fed (`None`: nothing yet).
    reach: Option<(i64, i64)>,
    /// [`VideoFeed::end`](super::VideoFeed::end) was called: the track
    /// ends at its reach.
    ended: bool,
    /// The sound: whether its codec decodes here (`None` before its init).
    decodes: Option<bool>,
}

impl TrackStore {
    /// Where it ends, once the app said it does: the presentation and
    /// decode ends of the furthest segment fed.
    fn end(&self) -> Option<(i64, i64)> {
        self.ended
            .then(|| self.reach.unwrap_or((i64::MIN, i64::MIN)))
    }

    /// Put `seg` in its place, in place of those it overlaps.
    fn insert(&mut self, seg: Segment) {
        let (pts, dts) = self.reach.unwrap_or((i64::MIN, i64::MIN));
        self.reach = Some((pts.max(seg.end), dts.max(seg.dts_end)));
        let overlaps =
            |s: &Arc<Segment>| s.dts_end.min(seg.dts_end) - s.dts_start.max(seg.dts_start) > SLACK;
        self.segments.retain(|s| !overlaps(s));
        let at = self
            .segments
            .partition_point(|s| s.dts_start < seg.dts_start);
        self.segments.insert(at, Arc::new(seg));
    }

    /// What it shows, merged.
    pub(super) fn spans(&self) -> Vec<Span> {
        merge(self.segments.iter().map(|s| (s.start, s.end)).collect())
    }
}

pub(super) struct StoreState {
    pub(super) tracks: [TrackStore; 2],
    timeline: Timeline,
    next_id: u64,
}

/// A stream's segments, shared by the app's [`VideoFeed`](super::VideoFeed),
/// the player's thread and the sound's.
pub(super) struct Store {
    st: Mutex<StoreState>,
    /// Told of every segment fed: the sound's thread waits on it.
    pub(super) changed: Condvar,
    shared: Arc<Shared>,
    pub(super) options: StreamOptions,
    hardware: bool,
    asking: Asking,
    /// The mixer the test gave (else the process's).
    given: Option<Audio>,
    /// The output the sound plays through, once looked at; `None`: none
    /// (the null output), and the sound isn't waited for.
    output: OnceLock<Option<Audio>>,
    /// The MPEG-TS segments fed, remuxed into fragmented MP4.
    ts: TsFeed,
}

impl Store {
    pub(super) fn new(
        shared: Arc<Shared>,
        options: StreamOptions,
        hardware: bool,
        audio: Option<Audio>,
    ) -> Arc<Store> {
        {
            let mut st = shared.lock();
            st.stream = true;
            st.duration = options.duration;
        }
        let store = Arc::new(Store {
            st: Mutex::new(StoreState {
                tracks: Default::default(),
                timeline: Timeline::default(),
                next_id: 1,
            }),
            changed: Condvar::new(),
            shared,
            options,
            hardware,
            asking: Asking::default(),
            given: audio,
            output: OnceLock::new(),
            ts: TsFeed::default(),
        });
        if options.separate_audio {
            // The sound will come: the output opens now, as a file's does.
            store.output();
        }
        store
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, StoreState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The output the sound plays through, `None` where nothing would be
    /// heard (the null output: then the picture keeps its own time).
    pub(super) fn output(&self) -> Option<&Audio> {
        self.output
            .get_or_init(|| {
                let audio = self.given.clone().unwrap_or_else(Audio::shared);
                (audio.backend() != "null").then_some(audio)
            })
            .as_ref()
    }

    /// Whether playback waits for sound: there's one coming that would
    /// be heard and that decodes (or whose codec isn't known yet).
    pub(super) fn sound_expected(&self, st: &StoreState) -> bool {
        let a = &st.tracks[1];
        (self.options.separate_audio || a.rendition.is_some())
            && a.decodes != Some(false)
            && self.output.get().is_some_and(Option::is_some)
    }

    /// Where `track` ends: what [`VideoFeed::end`](super::VideoFeed::end)
    /// said, or the duration.
    fn end_of(&self, st: &StoreState, track: usize) -> Option<i64> {
        let said = st.tracks[track].end().map(|e| e.0);
        let duration = self.options.duration.map(ns);
        match (said, duration) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Whether a reader of `track` that reached decode time `next` is at
    /// the end.
    fn ended_at(&self, st: &StoreState, track: usize, next: i64) -> bool {
        let said = st.tracks[track]
            .end()
            .is_some_and(|(_, dts_end)| next >= dts_end.saturating_sub(JOIN));
        let duration = self
            .options
            .duration
            .is_some_and(|d| next >= ns(d).saturating_sub(JOIN));
        said || duration
    }

    /// Wake the player and the sound's thread.
    fn wake(&self) {
        self.changed.notify_all();
        self.shared.update(|_| {});
    }

    /// Tell the video what's fed: where both picture and sound are.
    fn publish(&self, st: &StoreState) {
        let video = st.tracks[0].spans();
        let spans = if self.sound_expected(st) {
            intersect(&video, &st.tracks[1].spans())
        } else {
            video
        };
        self.shared.lock().buffered = ranges(&spans);
    }

    /// What the track's sound is, as the video says it.
    fn sound_of(&self, params: &CodecParameters) -> (VideoSound, bool) {
        match sound::probe_params(params) {
            VideoSound::Plays { .. } if self.output().is_none() => (
                VideoSound::Silent {
                    reason: "no audio output".into(),
                },
                true,
            ),
            s @ VideoSound::Plays { .. } => (s, true),
            other => (other, false),
        }
    }

    /// Say the stream's sound is the audio track of `params` that the init
    /// segment `bytes` carries: [`Video::audio_tracks`](super::Video::audio_tracks)
    /// lists it, the one there is.
    fn describe(&self, bytes: &[u8], params: &CodecParameters, said: &VideoSound, decodes: bool) {
        let track = describe(bytes, params, decodes);
        let mut st = self.shared.lock();
        st.audio_tracks = vec![track];
        st.track_sounds = vec![said.clone()];
        st.audio_track = Some(0);
    }

    fn rendition(
        &self,
        st: &mut StoreState,
        params: CodecParameters,
        stream: u32,
        reader: &Arc<dyn SegmentReader>,
        light: Light,
    ) -> Arc<Rendition> {
        let id = st.next_id;
        st.next_id += 1;
        Arc::new(Rendition {
            id,
            params,
            stream,
            reader: reader.clone(),
            light,
        })
    }

    /// Ask the app for what's missing around `at` (a seek's target, the
    /// position), each track that needs it.
    pub(super) fn ask_around(&self, at: i64) {
        let asks: Vec<(StreamTrack, i64)> = {
            let st = self.lock();
            let ahead = ns(self.options.ahead);
            let mut asks = Vec::new();
            for track in [StreamTrack::Video, StreamTrack::Audio] {
                let i = track.index();
                if i == 1 && !self.sound_expected(&st) {
                    continue;
                }
                if let Some(from) = wanted(&st.tracks[i].spans(), at, ahead, self.end_of(&st, i)) {
                    asks.push((track, from));
                }
            }
            asks
        };
        for (track, from) in asks {
            self.asking.ask(track, from);
        }
    }

    /// Ask the app now for what `track` is missing at `at` (playback waits
    /// for it): the end of what's fed there, or `at` itself, whatever
    /// [`StreamOptions::ahead`] says.
    fn ask_now(&self, track: StreamTrack, at: i64) {
        let from = {
            let st = self.lock();
            let i = track.index();
            if i == 1 && !self.sound_expected(&st) {
                return;
            }
            wanted(&st.tracks[i].spans(), at, i64::MAX, self.end_of(&st, i))
        };
        if let Some(from) = from {
            self.asking.ask(track, from);
        }
    }

    /// Let go of what ended more than [`StreamOptions::behind`] before `at`.
    fn evict(&self, at: i64) {
        let cut = at.saturating_sub(ns(self.options.behind));
        let mut st = self.lock();
        let mut changed = false;
        for t in &mut st.tracks {
            let before = t.segments.len();
            t.segments.retain(|s| s.end >= cut);
            changed |= t.segments.len() != before;
        }
        if changed {
            self.publish(&st);
        }
    }
}

impl FeedBackend for Store {
    fn init(&self, track: StreamTrack, bytes: Arc<[u8]>) -> Result<(), VideoError> {
        self.ts.forget(track);
        let reader = fragment::open(bytes.clone())?;
        let streams = reader.streams().to_vec();
        let find = |kind: MediaType| streams.iter().find(|s| s.params.media_type == kind);
        match track {
            StreamTrack::Video => {
                let v = find(MediaType::Video).ok_or_else(|| {
                    VideoError::Decode("no video track in this init segment".into())
                })?;
                can_decode(&v.params, self.hardware)?;
                let a = find(MediaType::Audio).filter(|_| !self.options.separate_audio);
                let sound = a.map(|a| {
                    let params = sound::decoder_params_of(&a.params);
                    let (said, decodes) = self.sound_of(&params);
                    self.describe(&bytes, &a.params, &said, decodes);
                    (params, a.index, said, decodes)
                });
                let mut st = self.lock();
                // (The reader numbers the tracks as the `moov` has them.)
                let light = mp4box::init_tracks(&bytes)
                    .and_then(|t| t.get(v.index as usize).map(Light::of_mp4))
                    .unwrap_or_default();
                let r = self.rendition(&mut st, v.params.clone(), v.index, &reader, light);
                st.tracks[0].rendition = Some(r);
                let said = sound.map(|(params, index, said, decodes)| {
                    let r = self.rendition(&mut st, params, index, &reader, Light::default());
                    st.tracks[1].rendition = Some(r);
                    st.tracks[1].decodes = Some(decodes);
                    said
                });
                let mut shared = self.shared.lock();
                if shared.size.width == 0 {
                    shared.size = PhysicalSize::new(
                        v.params.width.unwrap_or(0),
                        v.params.height.unwrap_or(0),
                    );
                }
                if let Some(said) = said {
                    shared.sound = said;
                }
            }
            StreamTrack::Audio => {
                if !self.options.separate_audio {
                    return Err(VideoError::Unsupported(
                        "this stream's sound is in its video segments \
                         (StreamOptions::separate_audio is off)"
                            .into(),
                    ));
                }
                let a = find(MediaType::Audio).ok_or_else(|| {
                    VideoError::Decode("no audio track in this init segment".into())
                })?;
                let params = sound::decoder_params_of(&a.params);
                let (said, decodes) = self.sound_of(&params);
                let mut st = self.lock();
                if !decodes {
                    // Another rendition may decode; until one does, the
                    // picture doesn't wait for this one.
                    if st.tracks[1].rendition.is_none() {
                        st.tracks[1].decodes = Some(false);
                        self.shared.lock().sound = said.clone();
                        self.describe(&bytes, &a.params, &said, false);
                    }
                    drop(st);
                    self.wake();
                    return Err(match said {
                        VideoSound::Silent { reason } => VideoError::Unsupported(reason),
                        _ => VideoError::Unsupported("no sound output".into()),
                    });
                }
                self.describe(&bytes, &a.params, &said, true);
                let r = self.rendition(&mut st, params, a.index, &reader, Light::default());
                st.tracks[1].rendition = Some(r);
                st.tracks[1].decodes = Some(true);
                self.shared.lock().sound = said;
            }
        }
        let st = self.lock();
        self.publish(&st);
        drop(st);
        self.wake();
        Ok(())
    }

    fn segment(
        &self,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
    ) -> Result<(), VideoError> {
        let i = track.index();
        let (rendition, muxed) = {
            let st = self.lock();
            let r = st.tracks[i].rendition.clone().ok_or_else(|| {
                VideoError::Decode("a segment fed before its track's init segment".into())
            })?;
            // The sound read from the same files as the picture.
            let muxed = (i == 0)
                .then(|| st.tracks[1].rendition.clone())
                .flatten()
                .filter(|a| Arc::ptr_eq(&a.reader, &r.reader));
            (r, muxed)
        };
        let packets = rendition.reader.read(&bytes)?;
        let (main, rest): (Vec<Packet>, Vec<Packet>) = packets
            .into_iter()
            .partition(|p| p.stream_index == rendition.stream);
        let first = main
            .first()
            .and_then(decode_time)
            .ok_or_else(|| VideoError::Decode("no samples of the track in this segment".into()))?;
        let mut st = self.lock();
        let epoch = st.tracks[i].epoch;
        let offset = st.timeline.place(epoch, ns(at), first);
        if let Some(seg) = Segment::new(rendition, main, offset) {
            st.tracks[i].insert(seg);
        }
        if let Some(a) = muxed {
            let audio: Vec<Packet> = rest
                .into_iter()
                .filter(|p| p.stream_index == a.stream)
                .collect();
            if let Some(seg) = Segment::new(a, audio, offset) {
                st.tracks[1].insert(seg);
            }
        }
        self.publish(&st);
        drop(st);
        self.wake();
        Ok(())
    }

    fn ts_segment(
        &self,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
    ) -> Result<(), VideoError> {
        self.ts
            .feed(self, track, at, bytes, self.options.separate_audio)
    }

    fn discontinuity(&self, track: StreamTrack, sequence: u64) {
        let mut st = self.lock();
        let t = &mut st.tracks[track.index()];
        if t.epoch != sequence
            && let Some(r) = &t.rendition
        {
            r.reader.discontinuity();
        }
        t.epoch = sequence;
    }

    fn end(&self) {
        let mut st = self.lock();
        for t in &mut st.tracks {
            t.ended = true;
        }
        drop(st);
        self.wake();
    }

    fn on_need(&self, f: NeedFn) {
        self.asking.set(f);
        self.wake();
    }
}

/// The audio track of `params` an init segment (`bytes`) carries, as
/// [`Video::audio_tracks`](super::Video::audio_tracks) lists it: its
/// language and name from the segment's `moov`.
fn describe(bytes: &[u8], params: &CodecParameters, decodes: bool) -> AudioTrack {
    let said = mp4box::init_tracks(bytes)
        .and_then(|t| t.into_iter().find(|t| t.kind == mp4box::Kind::Audio));
    let mut track = AudioTrack::new(Some(params.codec_id.as_str().to_owned()));
    track.language = tracks::tagged(
        said.as_ref()
            .and_then(|s| s.language.as_deref())
            .or(params.language.as_deref()),
    );
    track.label = said
        .as_ref()
        .and_then(|s| s.name.as_deref())
        .and_then(tracks::label);
    track.channels = params
        .channels
        .filter(|&c| c > 0)
        .or(said.as_ref().and_then(|s| s.channels));
    track.sample_rate = params
        .sample_rate
        .filter(|&r| r > 0)
        .or(said.as_ref().and_then(|s| s.sample_rate));
    track.default = true;
    track.playable = decodes;
    track
}

/// What a reader gets.
pub(super) enum Pull {
    /// The next packet: `.packets[i]` of the segment.
    Packet(Arc<Segment>, usize),
    /// What follows isn't fed yet.
    Wait,
    /// The track's end.
    End,
}

/// The segment of `track` that follows one ending at decode time `next`.
fn follows(st: &StoreState, track: usize, next: i64) -> Option<&Arc<Segment>> {
    st.tracks[track].segments.iter().find(|s| {
        s.dts_start >= next.saturating_sub(SLACK) && s.dts_start <= next.saturating_add(JOIN)
    })
}

/// Reads one track's packets in decode order, segment after segment.
pub(super) struct Reader {
    track: usize,
    seg: Option<Arc<Segment>>,
    index: usize,
    /// Where the next segment starts (decode time): where the last one
    /// read ended. `None` before [`locate`](Self::locate).
    next: Option<i64>,
}

impl Reader {
    pub(super) fn new(track: StreamTrack) -> Self {
        Self {
            track: track.index(),
            seg: None,
            index: 0,
            next: None,
        }
    }

    /// The next packet.
    pub(super) fn pull(&mut self, store: &Store) -> Pull {
        loop {
            if let Some(seg) = &self.seg {
                if self.index < seg.packets.len() {
                    self.index += 1;
                    return Pull::Packet(seg.clone(), self.index - 1);
                }
                self.next = Some(seg.dts_end);
                self.seg = None;
            }
            let Some(next) = self.next else {
                return Pull::Wait;
            };
            let st = store.lock();
            if let Some(s) = follows(&st, self.track, next) {
                self.seg = Some(s.clone());
                self.index = 0;
                continue;
            }
            return if store.ended_at(&st, self.track, next) {
                Pull::End
            } else {
                Pull::Wait
            };
        }
    }

    /// Whether [`pull`](Self::pull) would give something now (a packet, or
    /// the end) rather than wait.
    pub(super) fn can_pull(&self, store: &Store) -> bool {
        let next = match &self.seg {
            Some(seg) if self.index < seg.packets.len() => return true,
            Some(seg) => seg.dts_end,
            None => match self.next {
                Some(n) => n,
                None => return false,
            },
        };
        let st = store.lock();
        follows(&st, self.track, next).is_some() || store.ended_at(&st, self.track, next)
    }

    /// Go to what's shown at `at`: the segment that holds it, from its last
    /// keyframe presented at or before `at` (`key`: the picture; else the
    /// last packet that starts by then). `false` where nothing fed holds it.
    pub(super) fn locate(&mut self, store: &Store, at: i64, key: bool) -> bool {
        let st = store.lock();
        let Some(seg) = st.tracks[self.track]
            .segments
            .iter()
            .rev()
            .find(|s| s.start.saturating_sub(JOIN) <= at && at < s.end)
            .cloned()
        else {
            return false;
        };
        let index = if key {
            let keys = || {
                seg.packets
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.packet.flags.keyframe)
            };
            keys()
                .rfind(|(_, p)| p.pts <= at)
                .or_else(|| keys().next())
                .map_or(0, |(i, _)| i)
        } else {
            seg.packets.iter().rposition(|p| p.pts <= at).unwrap_or(0)
        };
        self.seg = Some(seg);
        self.index = index;
        self.next = None;
        true
    }
}

/// The picture of a stream the app feeds: the packets read in order and
/// decoded, a decoder per rendition, the frames put in presentation order.
pub(super) struct FedVideo {
    store: Arc<Store>,
    shared: Arc<Shared>,
    hardware: bool,
    reader: Reader,
    /// The decoder, and the rendition it decodes.
    decoder: Option<(u64, Box<dyn FrameDecoder>)>,
    /// A new decoder (or one reset) starts at a keyframe.
    need_key: bool,
    /// Decoded frames waiting for their turn, by time (and arrival).
    held: BTreeMap<(Duration, u64), Arc<ExternalImage>>,
    arrivals: u64,
    /// The end was read; the decoder was flushed.
    drained: bool,
    /// The reader has been put somewhere (the start, or a seek).
    placed: bool,
    frame_time: Duration,
}

impl FedVideo {
    pub(super) fn new(store: Arc<Store>, shared: Arc<Shared>, hardware: bool) -> Self {
        Self {
            store,
            shared,
            hardware,
            reader: Reader::new(StreamTrack::Video),
            decoder: None,
            need_key: true,
            held: BTreeMap::new(),
            arrivals: 0,
            drained: false,
            placed: false,
            frame_time: Duration::from_secs_f64(1.0 / 30.0),
        }
    }

    fn take_frames(&mut self) {
        if let Some((_, d)) = &mut self.decoder {
            for f in d.receive() {
                self.arrivals += 1;
                self.held.insert((f.time, self.arrivals), f.image);
            }
        }
    }

    /// Open the decoder for `seg`'s rendition, after the last one's frames
    /// (it is flushed: they all come out, in order with the new ones).
    fn switch(&mut self, seg: &Segment) -> Result<(), VideoError> {
        if let Some((_, old)) = &mut self.decoder {
            // What it can't finish is lost, not the video.
            let _ = old.flush();
        }
        self.take_frames();
        self.decoder = None;
        let params = &seg.rendition.params;
        let fps = params
            .frame_rate
            .filter(|r| r.num > 0 && r.den > 0)
            .map(|r| r.num as f64 / r.den as f64)
            .filter(|f| (1.0..=480.0).contains(f));
        self.frame_time = match fps {
            Some(f) => Duration::from_secs_f64(1.0 / f),
            None => seg
                .packets
                .first()
                .map(|p| dur(p.dur))
                .filter(|d| (Duration::from_millis(2)..=Duration::from_secs(1)).contains(d))
                .unwrap_or(Duration::from_secs_f64(1.0 / 30.0)),
        };
        let d = make_decoder(params, self.hardware, self.frame_time, seg.rendition.light)?;
        {
            let mut st = self.shared.lock();
            st.decoder = d.name();
            if let (Some(w), Some(h)) = (params.width, params.height)
                && w > 0
                && h > 0
            {
                st.size = PhysicalSize::new(w, h);
            }
        }
        self.decoder = Some((seg.rendition.id, d));
        self.need_key = true;
        Ok(())
    }
}

impl Drop for FedVideo {
    fn drop(&mut self) {
        // The video is closed: nobody will be asked again, and the app's
        // callback (which may hold the feed, which holds the store) goes.
        self.store.asking.clear();
    }
}

impl Frames for FedVideo {
    fn next(&mut self) -> Result<Next, VideoError> {
        if !self.placed {
            // Playback starts at the start (an app starting elsewhere
            // seeks there first).
            if !self.reader.locate(&self.store, 0, true) {
                return Ok(Next::Wait);
            }
            self.placed = true;
        }
        loop {
            self.take_frames();
            let depth = self.decoder.as_ref().map_or(0, |(_, d)| d.reorder_depth());
            if self.held.len() > depth || (self.drained && !self.held.is_empty()) {
                let ((time, _), image) = self.held.pop_first().expect("a held frame");
                return Ok(Next::Frame(Decoded { time, image }));
            }
            if self.drained {
                return Ok(Next::End);
            }
            match self.reader.pull(&self.store) {
                Pull::Packet(seg, i) => {
                    if self
                        .decoder
                        .as_ref()
                        .is_none_or(|(id, _)| *id != seg.rendition.id)
                    {
                        self.switch(&seg)?;
                    }
                    let p = &seg.packets[i];
                    if self.need_key {
                        if !p.packet.flags.keyframe {
                            continue;
                        }
                        self.need_key = false;
                    }
                    let (_, d) = self.decoder.as_mut().expect("a decoder");
                    d.send(Coded {
                        data: &p.packet.data,
                        pts: Some(dur(p.pts)),
                        key: p.packet.flags.keyframe,
                    })?;
                }
                Pull::Wait => return Ok(Next::Wait),
                Pull::End => {
                    self.drained = true;
                    if let Some((_, d)) = &mut self.decoder {
                        d.flush()?;
                    }
                }
            }
        }
    }

    fn seek(&mut self, at: Duration) -> Result<Next, VideoError> {
        self.held.clear();
        self.drained = false;
        // Past the end: the last frame.
        let end = self.store.end_of(&self.store.lock(), 0);
        let place = match end {
            Some(e) if ns(at) >= e => e.saturating_sub(ns(self.frame_time)).max(0),
            _ => ns(at),
        };
        if !self.reader.locate(&self.store, place, true) {
            self.store.ask_around(place);
            return Ok(Next::Wait);
        }
        self.placed = true;
        let rendition = self.reader.seg.as_ref().map(|s| s.rendition.id);
        match &mut self.decoder {
            Some((id, d)) if Some(*id) == rendition => d.reset()?,
            // Another rendition's: the next packet opens its own.
            _ => self.decoder = None,
        }
        self.need_key = true;
        // Within half a frame counts as there.
        let target = at.saturating_sub(self.frame_time / 2);
        let mut last = None;
        loop {
            match self.next()? {
                Next::Frame(d) if d.time >= target => return Ok(Next::Frame(d)),
                Next::Frame(d) => last = Some(d),
                Next::End => return Ok(last.map_or(Next::End, Next::Frame)),
                // The frame asked for isn't fed: the seek is tried again
                // from the start once more is.
                Next::Wait => {
                    self.placed = false;
                    self.store.ask_around(place);
                    return Ok(Next::Wait);
                }
            }
        }
    }

    fn frame_time(&self) -> Duration {
        self.frame_time
    }

    fn decoder(&self) -> Option<&'static str> {
        self.decoder.as_ref().map(|(_, d)| d.name())
    }

    fn ready(&mut self, at: Duration) -> bool {
        // What the picture waits for is where its reader stands (a frame
        // held back by the decoder may need the next segment however much
        // is fed before it).
        if self.placed && !self.reader.can_pull(&self.store) {
            return false;
        }
        let at = ns(at);
        let st = self.store.lock();
        let ahead = resume(&self.store.options);
        let ok = |i: usize| {
            let to = at.saturating_add(ahead);
            let to = self.store.end_of(&st, i).map_or(to, |e| to.min(e));
            covered(&st.tracks[i].spans(), at, to)
        };
        ok(0) && (!self.store.sound_expected(&st) || ok(1))
    }

    fn look_ahead(&mut self, at: Duration) {
        let at = ns(at);
        self.store.evict(at);
        self.store.ask_around(at);
    }

    fn ask_now(&mut self, at: Duration, sound: Option<Duration>) {
        let at = ns(at);
        let resume = resume(&self.store.options);
        // Whether a track isn't fed far enough from `from` to go on.
        let short = |i: usize, from: i64| {
            let st = self.store.lock();
            let to = from.saturating_add(resume);
            let to = self.store.end_of(&st, i).map_or(to, |e| to.min(e));
            !covered(&st.tracks[i].spans(), from, to)
        };
        // The picture: its reader at the end of what's fed (the decoder may
        // hold a frame back until the next segment's come, however much is
        // fed before the position), or the position not fed far enough.
        let stuck = self.placed && !self.reader.can_pull(&self.store);
        if stuck || short(0, at) {
            self.store.ask_now(StreamTrack::Video, at);
        }
        // The sound: from where it is (it may have run ahead of the
        // picture), when that isn't fed far enough.
        let heard = sound.map_or(at, |t| ns(t).max(at));
        if short(1, heard) {
            self.store.ask_now(StreamTrack::Audio, heard);
        }
    }
}

//! Decoding encoded audio into `f32` frames.
//!
//! Plain PCM and float WAV files are read here, always. With the `audio`
//! feature everything else (Ogg Vorbis, MP3, FLAC, Opus, AAC in ADTS or
//! MP4, AC-3 and E-AC-3 in their elementary streams or MP4, and WAV in
//! other encodings) goes through oxideav: a container demuxer finds the
//! audio stream and the codec's decoder turns its packets into samples.
//! The rate and channels are the decoder's, as its first frame has them
//! (HE-AAC's are not what its container says; AC-3's are counted from
//! the frame, where its syncframes' headers say they stand).
//!
//! A stream comes out as it was recorded, up to eight channels, each
//! where the decoder or the file says it stands, else where the codec's
//! order puts it ([`downmix`](super::downmix)); more are folded into 7.1.
//! A sound decoded whole ([`decode_all`]) is folded down to stereo.

use super::AudioError;
use super::downmix::{Downmix, Speakers, fold_to_stereo};
use std::sync::Arc;

/// Frames per chunk read from a WAV file.
const WAV_CHUNK: usize = 4096;

/// A source of decoded audio, read chunk by chunk.
pub(crate) trait PcmStream: Send {
    /// Frames per second.
    fn rate(&self) -> u32;
    /// Samples in a frame: 1 to 8.
    fn channels(&self) -> u16;
    /// Where the channels stand (as many as [`channels`](Self::channels)
    /// says).
    fn speakers(&self) -> Speakers;
    /// The next interleaved samples (a whole number of frames), or `None` at
    /// the end.
    fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, AudioError>;
    /// Go back to the start.
    fn rewind(&mut self) -> Result<(), AudioError>;
    /// Where the stream went on from, if it jumped since it was last asked
    /// (a seek its owner gave it, taken in [`next_chunk`](Self::next_chunk)
    /// or [`poll_jump`](Self::poll_jump)): the stream's frame the chunk
    /// after the jump starts at. What was read of it before is dropped.
    fn take_jump(&mut self) -> Option<u64> {
        None
    }
    /// Take a seek its owner gave it, if one is waiting, between chunks:
    /// [`take_jump`](Self::take_jump) then says so.
    fn poll_jump(&mut self) {}
    /// Whether the stream may still be told to go on from elsewhere once
    /// it has ended (a video's sound, for a seek): the thread decoding it
    /// waits for that, or for its voice to end.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn may_jump(&self) -> bool {
        false
    }
}

/// Open `data` for decoding.
pub(crate) fn open(data: Arc<[u8]>) -> Result<Box<dyn PcmStream>, AudioError> {
    if let Some(wav) = Wav::parse(data.clone())? {
        return Ok(Box::new(wav));
    }
    #[cfg(feature = "audio")]
    {
        oxide::OxideStream::open(data).map(|s| Box::new(s) as Box<dyn PcmStream>)
    }
    #[cfg(not(feature = "audio"))]
    {
        Err(AudioError::Unsupported(if data.starts_with(b"RIFF") {
            "a WAV encoding other than PCM or float".into()
        } else {
            "formats other than WAV need stipple's `audio` feature".into()
        }))
    }
}

/// Decode all of `data`: (interleaved samples, channels, rate), mono or
/// stereo; more channels are folded down to stereo.
///
/// The channels are each chunk's, as the stream says after it: a stream
/// whose channels change (HE-AAC v2 is mono until its decoder has read the
/// parametric stereo) comes out in stereo, its mono stretches in both.
pub(crate) fn decode_all(data: Arc<[u8]>) -> Result<(Vec<f32>, u16, u32), AudioError> {
    let mut s = open(data)?;
    let mut out = Vec::new();
    // Where each stretch of one channel count starts in `out`.
    let mut stretches: Vec<(usize, u16)> = Vec::new();
    while let Some(chunk) = s.next_chunk()? {
        let ch = s.channels().min(2);
        let chunk = fold_to_stereo(&s.speakers(), chunk);
        if stretches.last().is_none_or(|&(_, c)| c != ch) {
            stretches.push((out.len(), ch));
        }
        out.extend_from_slice(&chunk);
    }
    if stretches.len() < 2 {
        let ch = stretches
            .first()
            .map_or_else(|| s.channels().min(2), |&(_, c)| c);
        return Ok((out, ch, s.rate()));
    }
    let mut stereo = Vec::with_capacity(out.len() * 2);
    for (i, &(start, ch)) in stretches.iter().enumerate() {
        let end = stretches.get(i + 1).map_or(out.len(), |&(next, _)| next);
        let part = &out[start..end];
        if ch == 1 {
            stereo.extend(part.iter().flat_map(|&x| [x, x]));
        } else {
            stereo.extend_from_slice(part);
        }
    }
    Ok((stereo, 2, s.rate()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WavFormat {
    /// Signed integers (unsigned for 8 bits), of this many bytes.
    Int(usize),
    /// IEEE floats, of this many bytes.
    Float(usize),
}

/// A PCM or float WAV file.
struct Wav {
    data: Arc<[u8]>,
    format: WavFormat,
    /// Channels in the file, and how they fold down to what plays.
    file_channels: usize,
    mix: Downmix,
    rate: u32,
    /// The sample data's byte range, and the read position in it.
    start: usize,
    end: usize,
    pos: usize,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

impl Wav {
    /// `Ok(None)` when `data` isn't a WAV file this reader handles (another
    /// format, or a WAV encoding other than PCM and float).
    fn parse(data: Arc<[u8]>) -> Result<Option<Self>, AudioError> {
        let b = &*data;
        if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
            return Ok(None);
        }
        let bad = |what: &str| AudioError::Decode(format!("WAV: {what}"));
        let mut at = 12;
        let mut fmt = None;
        let mut body = None;
        while at + 8 <= b.len() {
            let id = &b[at..at + 4];
            let size = u32_at(b, at + 4).ok_or_else(|| bad("truncated chunk"))? as usize;
            let start = at + 8;
            let end = start.saturating_add(size).min(b.len());
            match id {
                b"fmt " => {
                    let c = &b[start..end];
                    let mut tag = u16_at(c, 0).ok_or_else(|| bad("short fmt chunk"))?;
                    let channels = u16_at(c, 2).ok_or_else(|| bad("short fmt chunk"))?;
                    let rate = u32_at(c, 4).ok_or_else(|| bad("short fmt chunk"))?;
                    let bits = u16_at(c, 14).ok_or_else(|| bad("short fmt chunk"))?;
                    let mut mask = 0;
                    if tag == 0xFFFE {
                        // WAVE_FORMAT_EXTENSIBLE: the speakers' mask, then
                        // the real tag opening the sub-format GUID.
                        mask = u32_at(c, 20).unwrap_or(0);
                        tag = u16_at(c, 24).unwrap_or(0);
                    }
                    fmt = Some((tag, channels, rate, bits, mask));
                }
                b"data" => {
                    body = Some((start, end));
                    if fmt.is_some() {
                        break;
                    }
                }
                _ => {}
            }
            // Chunks are padded to an even size.
            at = start.saturating_add(size).saturating_add(size & 1);
        }
        let (tag, channels, rate, bits, mask) = fmt.ok_or_else(|| bad("no fmt chunk"))?;
        let (start, end) = body.ok_or_else(|| bad("no data chunk"))?;
        let format = match (tag, bits) {
            (1, 8 | 16 | 24 | 32) => WavFormat::Int(usize::from(bits / 8)),
            (3, 32 | 64) => WavFormat::Float(usize::from(bits / 8)),
            _ => return Ok(None),
        };
        if channels == 0 || rate == 0 {
            return Err(bad("no channels, or a rate of 0"));
        }
        Ok(Some(Self {
            data,
            format,
            file_channels: usize::from(channels),
            mix: Downmix::of_wave_mask(usize::from(channels), mask),
            rate,
            start,
            end,
            pos: start,
        }))
    }

    fn sample(&self, at: usize) -> f32 {
        let b = &self.data[at..];
        match self.format {
            WavFormat::Int(1) => (f32::from(b[0]) - 128.0) / 128.0,
            WavFormat::Int(2) => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
            WavFormat::Int(3) => {
                (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0
            }
            WavFormat::Int(_) => {
                i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
            }
            WavFormat::Float(4) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            WavFormat::Float(_) => {
                f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
            }
        }
    }
}

impl PcmStream for Wav {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> u16 {
        self.mix.out_channels() as u16
    }

    fn speakers(&self) -> Speakers {
        self.mix.speakers()
    }

    fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
        let bytes = match self.format {
            WavFormat::Int(n) | WavFormat::Float(n) => n,
        };
        let frame = bytes * self.file_channels;
        let frames = ((self.end - self.pos) / frame).min(WAV_CHUNK);
        if frames == 0 {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(frames * self.mix.out_channels());
        for f in 0..frames {
            let at = self.pos + f * frame;
            self.mix.fold(|c| self.sample(at + c * bytes), &mut out);
        }
        self.pos += frames * frame;
        Ok(Some(out))
    }

    fn rewind(&mut self) -> Result<(), AudioError> {
        self.pos = self.start;
        Ok(())
    }
}

/// Whether `codec`'s encoders put a priming before the sound, which an MP4
/// edit list (or Matroska's negative times) puts before zero and its
/// decoder gives as it is: AAC's, AC-3's and E-AC-3's. (Opus drops its
/// header's pre-skip itself.)
#[cfg_attr(
    not(any(feature = "audio", all(feature = "video", not(target_arch = "wasm32")))),
    allow(dead_code)
)]
pub(crate) fn cuts_priming(codec: &str) -> bool {
    matches!(codec, "aac" | "ac3" | "eac3")
}

/// Write `samples` (interleaved, `channels` of them per frame) as a 16-bit
/// PCM WAV file.
pub(crate) fn encode_wav(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(feature = "audio")]
pub(crate) mod oxide {
    //! Everything else, through oxideav's demuxers and decoders.

    use super::{AudioError, Downmix, PcmStream, Speakers, cuts_priming};
    use crate::audio::ac3::Ac3Channels;
    use crate::audio::downmix::Order;
    use oxideav_core::{
        CodecParameters, Decoder, Demuxer, Error, Frame, MediaType, Packet, RuntimeContext,
        SampleFormat,
    };
    use std::io::Cursor;
    use std::sync::{Arc, OnceLock};

    /// The registry of the formats Stipple decodes.
    fn context() -> &'static RuntimeContext {
        static CTX: OnceLock<RuntimeContext> = OnceLock::new();
        CTX.get_or_init(|| {
            let mut ctx = RuntimeContext::new();
            oxideav_basic::register(&mut ctx);
            oxideav_ogg::register(&mut ctx);
            oxideav_vorbis::register(&mut ctx);
            oxideav_mp3::register(&mut ctx);
            oxideav_flac::register(&mut ctx);
            oxideav_opus::register(&mut ctx);
            // The decoder and the ADTS container (`.aac`).
            oxideav_aac::register(&mut ctx);
            // AC-3 and E-AC-3, and their elementary streams (`.ac3`,
            // `.ec3`).
            oxideav_ac3::register(&mut ctx);
            // `.m4a`, and a video's file when its sound is decoded here.
            oxideav_mp4::register(&mut ctx);
            ctx
        })
    }

    fn err(e: Error) -> AudioError {
        match e {
            Error::Unsupported(m) | Error::FormatNotFound(m) | Error::CodecNotFound(m) => {
                AudioError::Unsupported(m)
            }
            e => AudioError::Decode(e.to_string()),
        }
    }

    /// `Arc<[u8]>` as a `Cursor`'s buffer.
    struct Bytes(Arc<[u8]>);

    impl AsRef<[u8]> for Bytes {
        fn as_ref(&self) -> &[u8] {
            &self.0
        }
    }

    pub(super) struct OxideStream {
        data: Arc<[u8]>,
        demuxer: Box<dyn Demuxer>,
        decoder: Box<dyn Decoder>,
        stream: u32,
        format: SampleFormat,
        /// How the channels decoded (the decoder's, as `rate`) fold down
        /// to what plays, and the order the codec gives them in where the
        /// decoder states no layout.
        mix: Downmix,
        order: Order,
        /// Where AC-3's channels stand, which its decoder doesn't say.
        ac3: Option<Ac3Channels>,
        /// The decoder's rate (the container's until its first frame).
        rate: u32,
        flushed: bool,
        /// The first packet, read at the open.
        first: Option<Packet>,
        /// The first samples, decoded at the open to learn the rate.
        ready: Option<Vec<f32>>,
        /// Frames to drop at the start: an MP4 edit list puts an AAC or
        /// AC-3 encoder's priming before zero.
        skip: u64,
        started: bool,
    }

    impl OxideStream {
        pub(super) fn open(data: Arc<[u8]>) -> Result<Self, AudioError> {
            let ctx = context();
            let mut input = Cursor::new(Bytes(data.clone()));
            let name = ctx
                .containers
                .probe_input(&mut input, None)
                .map_err(|_| AudioError::Unsupported("not a format Stipple can decode".into()))?;
            let demuxer = ctx
                .containers
                .open_demuxer(&name, Box::new(input), &ctx.codecs)
                .map_err(err)?;
            let info = demuxer
                .streams()
                .iter()
                .find(|s| s.params.media_type == MediaType::Audio)
                .ok_or_else(|| AudioError::Decode(format!("no audio in this {name} file")))?;
            let stream = info.index;
            let mut params: CodecParameters = info.params.clone();
            let codec = params.codec_id.as_str().to_owned();
            if codec == "opus" {
                // Opus always decodes at 48 kHz; the header's rate is only
                // the original input's.
                params.sample_rate = Some(48_000);
            }
            let rate = params
                .sample_rate
                .filter(|&r| r > 0)
                .ok_or_else(|| AudioError::Decode("no sample rate".into()))?;
            let order = Order::of_codec(&codec);
            let mix = Downmix::new(
                usize::from(params.channels.unwrap_or(2).max(1)),
                params.channel_layout,
                order,
            );
            let format = emitted_format(&params);
            let decoder = decoder_for(&params)?;
            let mut me = Self {
                data,
                demuxer,
                decoder,
                stream,
                format,
                mix,
                order,
                ac3: Ac3Channels::of_codec(&codec),
                rate,
                flushed: false,
                first: None,
                ready: None,
                skip: 0,
                started: false,
            };
            // The first packet's time, and its samples: the rate and the
            // channels are known from them.
            let start = me.packet()?.map(|p| {
                let (pts, tb) = (p.pts.unwrap_or(0), p.time_base.0);
                me.first = Some(p);
                (pts, tb)
            });
            me.ready = me.decode()?;
            // An AAC or AC-3 decoder gives the encoder's priming as it is:
            // what an edit list puts before zero is cut. (Opus drops its
            // header's pre-skip itself; the others are left as they were
            // read.)
            if let Some((pts, tb)) = start
                && pts < 0
                && cuts_priming(&codec)
                && tb.num > 0
                && tb.den > 0
            {
                let secs = -(pts as f64) * tb.num as f64 / tb.den as f64;
                me.skip = (secs * f64::from(me.rate)).round() as u64;
            }
            Ok(me)
        }

        /// The stream's next packet; `None` at the end.
        fn packet(&mut self) -> Result<Option<Packet>, AudioError> {
            if let Some(p) = self.first.take() {
                return Ok(Some(p));
            }
            loop {
                match self.demuxer.next_packet() {
                    Ok(p) if p.stream_index == self.stream => return Ok(Some(p)),
                    Ok(_) => {}
                    Err(Error::Eof) => return Ok(None),
                    Err(e) => return Err(err(e)),
                }
            }
        }

        /// The next decoded samples; `None` at the end.
        fn decode(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
            loop {
                match self.decoder.receive_frame() {
                    Ok(Frame::Audio(a)) => {
                        if !self.started {
                            self.started = true;
                            // The first frame's shape, as the decoder states
                            // it once it has one (the older decoders state
                            // none: the container's stands).
                            if let Some(p) = self.decoder.output_params() {
                                if let Some(rate) = p.sample_rate.filter(|&r| r > 0) {
                                    self.rate = rate;
                                }
                                self.shape(&p);
                            }
                        }
                        if let Some(ac3) = &mut self.ac3 {
                            ac3.fit(&a, self.format, &mut self.mix);
                        }
                        let out = convert(self.format, &self.mix, &a.data, a.samples as usize);
                        if out.is_empty() {
                            continue;
                        }
                        return Ok(Some(out));
                    }
                    // A new shape from here on (a stream spliced from
                    // others): the channels follow, the rate stays the
                    // first one's.
                    Ok(Frame::StreamParams(p)) => {
                        self.shape(&p);
                        continue;
                    }
                    Ok(_) => continue,
                    Err(Error::NeedMore) => {}
                    Err(Error::Eof) => return Ok(None),
                    Err(e) => return Err(err(e)),
                }
                if self.flushed {
                    return Ok(None);
                }
                match self.packet()? {
                    // A packet that won't decode is skipped, as players do.
                    Some(p) => {
                        if let Some(ac3) = &mut self.ac3 {
                            ac3.sent(&p.data);
                        }
                        let _ = self.decoder.send_packet(&p);
                    }
                    None => {
                        self.flushed = true;
                        self.decoder.flush().map_err(err)?;
                    }
                }
            }
        }

        /// The channels (and their layout) and the sample format the
        /// decoder states.
        fn shape(&mut self, p: &CodecParameters) {
            reshape(p, &mut self.mix, &mut self.format, self.order);
        }
    }

    /// The decoder for `params`, of those Stipple has.
    ///
    /// AC-3 and E-AC-3 go to theirs without the container's channels, in
    /// `f32`: given a count of six or fewer, `oxideav-ac3` mixes the program
    /// down to it, and leaves out the dependent substreams (7.1's back
    /// pair) as A/52 says a decoder that plays no more does. Without one,
    /// it gives every channel of the program, which the mixer places
    /// ([`Ac3Channels`]) and folds down where the device hasn't them.
    ///
    /// An AAC track with its `AudioSpecificConfig` goes to the decoder
    /// without the container's rate and channels. Given a rate equal to
    /// the configuration's, `oxideav-aac` (0.2) takes an implicitly
    /// signalled HE-AAC stream (its configuration says AAC-LC at the
    /// core's rate; the SBR data is in the stream) for one whose output
    /// was set up at that rate before it decoded, and decodes it at that
    /// rate (downsampled SBR), without the band above the core's. Stipple
    /// takes the rate from the decoder's first frame, so it gets the whole
    /// band, at twice the core's rate. (Without a configuration, the rate
    /// and channels are what the decoder makes one of.)
    pub(crate) fn decoder_for(params: &CodecParameters) -> Result<Box<dyn Decoder>, AudioError> {
        if matches!(params.codec_id.as_str(), "ac3" | "eac3") {
            let mut bare = params.clone();
            bare.channels = None;
            bare.channel_layout = None;
            bare.sample_format = Some(SampleFormat::F32);
            return context().codecs.first_decoder(&bare).map_err(err);
        }
        if params.codec_id.as_str() == "aac" && !params.extradata.is_empty() {
            let mut bare = params.clone();
            bare.sample_rate = None;
            bare.channels = None;
            return context().codecs.first_decoder(&bare).map_err(err);
        }
        context().codecs.first_decoder(params).map_err(err)
    }

    /// What a decoder states of its frames (`p`, its output parameters or
    /// a change of them) applied: the channels and their layout to `mix`,
    /// the sample format to `format`. A layout it doesn't state is the
    /// codec's `order`.
    pub(crate) fn reshape(
        p: &CodecParameters,
        mix: &mut Downmix,
        format: &mut SampleFormat,
        order: Order,
    ) {
        let channels = p
            .channels
            .filter(|&c| c > 0)
            .map_or(mix.channels(), usize::from);
        *mix = Downmix::new(channels, p.channel_layout, order);
        if let Some(f) = p.sample_format {
            *format = f;
        }
    }

    /// The sample format the decoder for `params` emits.
    pub(crate) fn emitted_format(params: &CodecParameters) -> SampleFormat {
        match params.codec_id.as_str() {
            "vorbis" => SampleFormat::F32P,
            "mp3" => SampleFormat::S16P,
            "opus" | "aac" => SampleFormat::S16,
            "ac3" | "eac3" => SampleFormat::F32,
            _ => params.sample_format.unwrap_or(SampleFormat::S16),
        }
    }

    /// Convert one decoded frame (of a stream whose channels `mix` keeps
    /// or folds, in `format`) to interleaved `f32`, as `mix` has them.
    pub(crate) fn convert(
        format: SampleFormat,
        mix: &Downmix,
        planes: &[Vec<u8>],
        samples: usize,
    ) -> Vec<f32> {
        let ch = mix.channels();
        let planar = planes.len() > 1 || (format.is_planar() && ch == 1);
        // Trust the sizes over the declared format where they disagree.
        let per_plane = if planar { samples } else { samples * ch };
        let width = planes
            .first()
            .and_then(|p| p.len().checked_div(per_plane))
            .unwrap_or(0);
        let float = matches!(
            format,
            SampleFormat::F32 | SampleFormat::F32P | SampleFormat::F64 | SampleFormat::F64P
        );
        let read = |b: &[u8]| -> f32 {
            match (width, float) {
                (1, _) => match format {
                    SampleFormat::S8 => f32::from(b[0] as i8) / 128.0,
                    _ => (f32::from(b[0]) - 128.0) / 128.0,
                },
                (2, _) => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
                (3, _) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
                (4, true) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                (4, false) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
                (8, _) => {
                    f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
                }
                _ => 0.0,
            }
        };
        if width == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(samples * mix.out_channels());
        for i in 0..samples {
            let sample = |c: usize| {
                let (plane, at) = if planar {
                    (planes.get(c).or(planes.first()), i * width)
                } else {
                    (planes.first(), (i * ch + c.min(ch - 1)) * width)
                };
                plane.and_then(|p| p.get(at..at + width)).map_or(0.0, read)
            };
            mix.fold(sample, &mut out);
        }
        out
    }

    impl PcmStream for OxideStream {
        fn rate(&self) -> u32 {
            self.rate
        }

        fn channels(&self) -> u16 {
            self.mix.out_channels() as u16
        }

        fn speakers(&self) -> Speakers {
            self.mix.speakers()
        }

        fn next_chunk(&mut self) -> Result<Option<Vec<f32>>, AudioError> {
            loop {
                let next = match self.ready.take() {
                    Some(chunk) => Some(chunk),
                    None => self.decode()?,
                };
                let Some(mut chunk) = next else {
                    return Ok(None);
                };
                if self.skip > 0 {
                    let ch = self.mix.out_channels();
                    let n = self.skip.min((chunk.len() / ch) as u64);
                    self.skip -= n;
                    chunk.drain(..n as usize * ch);
                    if chunk.is_empty() {
                        continue;
                    }
                }
                return Ok(Some(chunk));
            }
        }

        fn rewind(&mut self) -> Result<(), AudioError> {
            *self = Self::open(self.data.clone())?;
            Ok(())
        }
    }
}

/// AAC through `Sound::decode` and `Audio::play_music`: a 440 Hz sine at
/// -9 dB, stereo, 44.1 kHz. `sine440.m4a` (ffmpeg's AAC-LC in MP4, 0.25 s,
/// its edit list putting the priming before zero), `sine440.aac` (the same
/// in ADTS, priming and all) and `sine440-he.m4a` (fdkaac's HE-AAC v2,
/// 0.5 s: a mono core at 22.05 kHz that comes out stereo at 44.1 kHz).
#[cfg(all(test, feature = "audio"))]
mod aac_tests {
    use crate::audio::{Audio, MusicParams, Sound};

    #[test]
    fn aac_decodes_from_mp4_and_adts() {
        // (name, bytes, seconds, peak)
        let files: [(&str, &[u8], f64, f32); 3] = [
            ("m4a", include_bytes!("testdata/sine440.m4a"), 0.25, 0.35),
            ("adts", include_bytes!("testdata/sine440.aac"), 0.25, 0.35),
            (
                "he-aac v2",
                include_bytes!("testdata/sine440-he.m4a"),
                0.5,
                0.35,
            ),
        ];
        for (name, bytes, secs, want) in files {
            let s = Sound::decode(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((s.rate(), s.channels()), (44_100, 2), "{name}");
            let d = s.duration().as_secs_f64();
            // The start's priming is cut where an edit list says (not in
            // ADTS); the last frame is padded.
            assert!(d >= secs - 0.001 && d < secs + 0.08, "{name}: {d} s");
            for ch in 0..2 {
                let samples: Vec<f32> = s.samples().iter().skip(ch).step_by(2).copied().collect();
                let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(
                    (peak - want).abs() < 0.06,
                    "{name}, channel {ch}: peak {peak}"
                );
                let mid = &samples[samples.len() / 4..samples.len() * 3 / 4];
                let ups = mid.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
                let hz = ups as f64 / (mid.len() as f64 / 44_100.0);
                assert!((hz - 440.0).abs() < 15.0, "{name}, channel {ch}: {hz} Hz");
            }
        }
    }

    /// `sine440-4.0.m4a`: ffmpeg's AAC-LC in 4.0 (L R C and a back
    /// centre: `channelConfiguration` 4), half a second at 48 kHz, a
    /// 440 Hz sine in each channel at 0.1, 0.2, 0.3 and 0.4:
    ///
    /// ```text
    /// ffmpeg -f lavfi -i "aevalsrc=exprs=0.1*sin(2*PI*440*t)|0.2*sin(2*PI*440*t)|\
    ///   0.3*sin(2*PI*440*t)|0.4*sin(2*PI*440*t):c=4.0:s=48000:d=0.5" \
    ///   -c:a aac -aac_coder fast -b:a 256k -bitexact sine440-4.0.m4a
    /// ```
    ///
    /// The decoder states the layout, and the channels fold down by it:
    /// the centre at -3 dB and the back centre at -6 dB into both sides,
    /// not as WAVE's four channels (quad, L R Ls Rs) would.
    #[test]
    fn a_layout_the_decoder_states_folds_its_channels_down() {
        let s = Sound::decode(include_bytes!("testdata/sine440-4.0.m4a")).unwrap();
        assert_eq!((s.rate(), s.channels()), (48_000, 2));
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let want = [0.1 + h * 0.3 + 0.5 * 0.4, 0.2 + h * 0.3 + 0.5 * 0.4];
        for (ch, want) in want.into_iter().enumerate() {
            let side: Vec<f32> = s.samples().iter().skip(ch).step_by(2).copied().collect();
            let mid = &side[side.len() / 5..side.len() * 4 / 5];
            let peak = mid.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(
                (peak - want).abs() < 0.01,
                "channel {ch}: peak {peak}, not about {want}"
            );
        }
    }

    #[test]
    fn aac_streams_as_music() {
        for bytes in [
            &include_bytes!("testdata/sine440.m4a")[..],
            &include_bytes!("testdata/sine440.aac")[..],
            &include_bytes!("testdata/sine440-he.m4a")[..],
        ] {
            let audio = Audio::offline(48_000);
            let _voice = audio.play_music(bytes, MusicParams::default()).unwrap();
            let mut out = vec![0.0; 2 * 9_600];
            assert!(audio.render(&mut out));
            let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.2, "peak {peak}");
        }
    }
}

/// AC-3 and E-AC-3 in their elementary streams, through `Sound::decode` and
/// `Audio::play_music`. `sine440.ac3` is ffmpeg's AC-3 of a 440 Hz sine at
/// -9 dB, stereo, 44.1 kHz, a quarter of a second: eight frames of 1536
/// samples, the encoder's 256 of priming among them (an elementary stream
/// has nothing to say they're to be cut). `sine440-5.1.ec3` is its E-AC-3
/// of 5.1 at 48 kHz, half a second (sixteen frames), a sine in each
/// channel (L R C LFE Ls Rs) at 0.1 to 0.6, the LFE's at 110 Hz (AC-3
/// codes the LFE to about 120 Hz):
///
/// ```text
/// ffmpeg -f lavfi -i "aevalsrc=exprs=0.355*sin(2*PI*440*t)|0.355*sin(2*PI*440*t):c=stereo:\
///   s=44100:d=0.25" -c:a ac3 -b:a 96k -bitexact -f ac3 sine440.ac3
/// ffmpeg -f lavfi -i "aevalsrc=exprs=0.1*sin(2*PI*440*t)|0.2*sin(2*PI*440*t)|\
///   0.3*sin(2*PI*440*t)|0.4*sin(2*PI*110*t)|0.5*sin(2*PI*440*t)|0.6*sin(2*PI*440*t):c=5.1:\
///   s=48000:d=0.5" -c:a eac3 -b:a 128k -bitexact -f eac3 sine440-5.1.ec3
/// ```
///
/// The decoder gives the 5.1 in WAVE's order, L R C LFE Ls Rs, though it
/// says nothing of where its channels stand (the frames' headers do), and
/// the bitstream codes them L C R Ls Rs LFE.
#[cfg(all(test, feature = "audio"))]
mod ac3_tests {
    use crate::audio::{Audio, MusicParams, Order, Sound, Speakers};

    const STEREO: &[u8] = include_bytes!("testdata/sine440.ac3");
    const FIVE_ONE: &[u8] = include_bytes!("testdata/sine440-5.1.ec3");

    /// The peak of channel `ch` of `channels` in `samples`, in its middle
    /// three fifths, and its pitch there at `rate`.
    fn peak_and_pitch(samples: &[f32], ch: usize, channels: usize, rate: u32) -> (f32, f64) {
        let side: Vec<f32> = samples.iter().skip(ch).step_by(channels).copied().collect();
        let mid = &side[side.len() / 5..side.len() * 4 / 5];
        let peak = mid.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let ups = mid.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        (peak, ups as f64 / (mid.len() as f64 / f64::from(rate)))
    }

    #[test]
    fn ac3_decodes_from_its_elementary_stream() {
        let s = Sound::decode(STEREO).unwrap();
        assert_eq!((s.rate(), s.channels()), (44_100, 2));
        let d = s.duration().as_secs_f64();
        assert!((d - 8.0 * 1536.0 / 44_100.0).abs() < 0.001, "{d} s");
        for ch in 0..2 {
            let (peak, hz) = peak_and_pitch(s.samples(), ch, 2, 44_100);
            assert!((peak - 0.355).abs() < 0.02, "channel {ch}: peak {peak}");
            assert!((hz - 440.0).abs() < 15.0, "channel {ch}: {hz} Hz");
        }
    }

    /// A `Sound` is stereo: the 5.1 folds down by where its channels
    /// stand, L + C/√2 + Ls/√2 on the left, the LFE dropped.
    #[test]
    fn eac3_five_one_folds_down_by_where_its_channels_stand() {
        let s = Sound::decode(FIVE_ONE).unwrap();
        assert_eq!((s.rate(), s.channels()), (48_000, 2));
        let d = s.duration().as_secs_f64();
        assert!((d - 16.0 * 1536.0 / 48_000.0).abs() < 0.001, "{d} s");
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let want = [0.1 + h * 0.3 + h * 0.5, 0.2 + h * 0.3 + h * 0.6];
        for (ch, want) in want.into_iter().enumerate() {
            let (peak, hz) = peak_and_pitch(s.samples(), ch, 2, 48_000);
            assert!(
                (peak - want).abs() < 0.015,
                "channel {ch}: peak {peak}, not about {want}"
            );
            assert!((hz - 440.0).abs() < 15.0, "channel {ch}: {hz} Hz");
        }
    }

    /// As music, the stereo plays, and the 5.1 on a 5.1 output plays each
    /// channel on its own speaker.
    #[test]
    fn ac3_streams_as_music() {
        let audio = Audio::offline(48_000);
        let _voice = audio.play_music(STEREO, MusicParams::default()).unwrap();
        let mut out = vec![0.0; 2 * 9_600];
        assert!(audio.render(&mut out));
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.2, "peak {peak}");

        let five_one = Speakers::new(&Order::Wave.positions(6)).unwrap();
        let audio = Audio::offline_on(48_000, five_one);
        let _voice = audio.play_music(FIVE_ONE, MusicParams::default()).unwrap();
        // (Long enough to count the LFE's pitch.)
        let mut out = vec![0.0; 6 * 12_000];
        assert!(audio.render(&mut out));
        let pitch = [440.0, 440.0, 440.0, 110.0, 440.0, 440.0];
        for (ch, want) in [0.1, 0.2, 0.3, 0.4, 0.5, 0.6].into_iter().enumerate() {
            let (peak, hz) = peak_and_pitch(&out, ch, 6, 48_000);
            assert!(
                (peak - want).abs() < 0.015,
                "channel {ch}: peak {peak}, not about {want}"
            );
            assert!(
                (hz - pitch[ch]).abs() < pitch[ch] * 0.06,
                "channel {ch}: {hz} Hz, not about {}",
                pitch[ch]
            );
        }
    }
}

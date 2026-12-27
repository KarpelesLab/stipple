//! A video file's own subtitle tracks: listed from its header (MP4's
//! `tx3g`, `text` and `wvtt` tracks; Matroska's `S_TEXT/UTF8`,
//! `S_TEXT/WEBVTT`, `S_TEXT/ASS` and `S_TEXT/SSA`), and read on a thread of
//! their own once one is chosen: an MP4's samples where its sample table
//! says they are, a Matroska file's blocks as its clusters are read
//! through (an ASS or SSA track's in the styles of its `CodecPrivate`),
//! the cues shown as they come. With the `ass` feature an ASS or SSA
//! track is typeset instead (see `typeset::track`): its blocks made the
//! events of a script whose header is its `CodecPrivate`, shown as they
//! come, in the fonts attached to the file (read once).

use super::super::player::{context, decode_err, open_demuxer, to_duration};
use super::super::{Shared, Source, VideoError};
use super::{Cue, SubtitleTrack, Subtitles, ass, parse, repaint};
use crate::render::{SpanStyle, UnderlineStyle};
use oxideav_core::{Demuxer, Error, MediaType, ReadSeek, TimeBase};
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// How a track's samples hold their cues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// MP4 timed text (`tx3g`, QuickTime's `text`): a length, the text,
    /// style boxes.
    Tx3g,
    /// MP4 WebVTT (`wvtt`): a `vttc` box per cue, its `payl` and `sttg`.
    Wvtt,
    /// Matroska SRT: a cue's text with SRT's tags.
    Srt,
    /// Matroska WebVTT: a cue's text with WebVTT's tags.
    Vtt,
    /// Matroska ASS or SSA: an event's fields, the text last, in the
    /// styles of the track's header (its `CodecPrivate`).
    Ass,
}

/// One of the file's subtitle tracks Stipple reads.
#[derive(Clone, Debug)]
pub(crate) struct FileTrack {
    pub(super) info: SubtitleTrack,
    stream: u32,
    kind: Kind,
    time_base: TimeBase,
}

/// How long the cues read are gathered before they're shown.
const BATCH: Duration = Duration::from_millis(250);

/// How long a Matroska block with no duration shows, at most (until the
/// next one otherwise).
const NO_DURATION: Duration = Duration::from_secs(5);

/// `Arc<[u8]>` as a `Cursor`'s buffer.
struct Bytes(Arc<[u8]>);

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

fn io(e: std::io::Error) -> VideoError {
    VideoError::Io(e.to_string())
}

fn input(source: &Source) -> Result<Box<dyn ReadSeek>, VideoError> {
    Ok(match source {
        Source::Bytes(b) => Box::new(Cursor::new(Bytes(b.clone()))),
        Source::File(p) => Box::new(BufReader::new(
            std::fs::File::open(p).map_err(|e| VideoError::Io(format!("{}: {e}", p.display())))?,
        )),
    })
}

/// The file's demuxer, as its own type (for what the trait doesn't say).
enum Opened {
    Mp4(Box<oxideav_mp4::demux::Mp4Demuxer>),
    Mkv(Box<oxideav_mkv::demux::MkvDemuxer>),
}

fn open(source: &Source) -> Result<Opened, VideoError> {
    let ctx = context();
    let mut input = input(source)?;
    let name = ctx
        .containers
        .probe_input(&mut *input, None)
        .map_err(|_| VideoError::Unsupported("not a container Stipple can read".into()))?;
    input.seek(SeekFrom::Start(0)).map_err(io)?;
    match name.as_str() {
        "mp4" => oxideav_mp4::demux::open_typed(input, &ctx.codecs)
            .map(|d| Opened::Mp4(Box::new(d)))
            .map_err(decode_err),
        "matroska" | "webm" => oxideav_mkv::demux::open_typed(input, &ctx.codecs)
            .map(|d| Opened::Mkv(Box::new(d)))
            .map_err(decode_err),
        other => Err(VideoError::Unsupported(format!("{other} files"))),
    }
}

/// MP4's packed ISO 639-2/T language (three 5-bit letters); `None` for
/// `und` or nothing.
fn mp4_language(packed: u16) -> Option<String> {
    let code: String = [10, 5, 0]
        .iter()
        .map(|shift| char::from(((packed >> shift) & 0x1f) as u8 + 0x60))
        .collect();
    (code.chars().all(|c| c.is_ascii_lowercase()) && code != "und").then_some(code)
}

/// The subtitle tracks of `source` Stipple reads.
fn list(source: &Source) -> Result<Vec<FileTrack>, VideoError> {
    let opened = open(source)?;
    let demuxer: &dyn Demuxer = match &opened {
        Opened::Mp4(d) => &**d,
        Opened::Mkv(d) => &**d,
    };
    let mut out = Vec::new();
    for s in demuxer.streams() {
        if s.params.media_type != MediaType::Subtitle {
            continue;
        }
        let codec = s.params.codec_id.as_str();
        let kind = match (&opened, codec) {
            (Opened::Mp4(_), "mov_text" | "text") => Kind::Tx3g,
            (Opened::Mp4(_), "webvtt") => Kind::Wvtt,
            (Opened::Mkv(_), "subrip") => Kind::Srt,
            (Opened::Mkv(_), "webvtt") => Kind::Vtt,
            (Opened::Mkv(_), "ass" | "ssa") => Kind::Ass,
            // Bitmaps (PGS, VobSub, DVB) and the rest.
            _ => continue,
        };
        let (language, name) = match &opened {
            Opened::Mp4(d) => (
                d.track_header(s.index)
                    .and_then(|h| mp4_language(h.language)),
                None,
            ),
            Opened::Mkv(d) => d.track_identity(s.index).map_or((None, None), |t| {
                (
                    t.language()
                        .filter(|l| !l.is_empty() && *l != "und")
                        .map(str::to_owned),
                    t.name().filter(|n| !n.is_empty()).map(str::to_owned),
                )
            }),
        };
        let codec = if codec == "text" { "mov_text" } else { codec };
        out.push(FileTrack {
            info: SubtitleTrack {
                codec: codec.to_owned(),
                language,
                name,
                typeset: cfg!(feature = "ass") && kind == Kind::Ass,
            },
            stream: s.index,
            kind,
            time_base: s.time_base,
        });
    }
    Ok(out)
}

/// The video's file's subtitle tracks, listed on the first call.
pub(super) fn tracks(shared: &Shared) -> Vec<FileTrack> {
    let source = {
        let slot = shared.subtitles.lock();
        if let Some(tracks) = &slot.tracks {
            return tracks.clone();
        }
        slot.source.clone()
    };
    let tracks = match source {
        Some(source) => list(&source).unwrap_or_else(|e| {
            eprintln!("stipple: video: reading its subtitle tracks: {e}");
            Vec::new()
        }),
        None => Vec::new(),
    };
    shared.subtitles.lock().tracks = Some(tracks.clone());
    tracks
}

/// Show the file's track `index`, in place of the subtitles shown before
/// (a script typeset too): kept from before, or read on a thread.
pub(super) fn select(shared: &Arc<Shared>, index: usize) -> Result<(), VideoError> {
    let all = tracks(shared);
    let Some(track) = all.get(index).cloned() else {
        return Err(VideoError::Unsupported(format!(
            "no subtitle track {index}: the file has {} Stipple reads",
            all.len()
        )));
    };
    #[cfg(feature = "ass")]
    if track.info.typeset && shared.typeset.typesets_tracks() {
        return select_typeset(shared, track, index);
    }
    let mut slot = shared.subtitles.lock();
    let stop = Arc::new(AtomicBool::new(false));
    if let Some((_, subs)) = slot.loaded.iter().find(|(i, _)| *i == index) {
        let subs = subs.clone();
        slot.show(Some(subs), Some((index, stop)));
        drop(slot);
        #[cfg(feature = "ass")]
        shared.typeset.show(None);
        return Ok(());
    }
    let Some(source) = slot.source.clone() else {
        return Err(VideoError::Unsupported("no file to read".into()));
    };
    slot.show(None, Some((index, stop.clone())));
    drop(slot);
    #[cfg(feature = "ass")]
    shared.typeset.show(None);
    let weak = Arc::downgrade(shared);
    std::thread::Builder::new()
        .name("stipple-subtitles".into())
        .spawn(move || read(source, track, index, weak, stop))
        .map(drop)
        .map_err(io)
}

/// Typeset the file's ASS or SSA track `index`, in place of the subtitles
/// shown before: kept from before, or read on a thread.
#[cfg(feature = "ass")]
fn select_typeset(shared: &Arc<Shared>, track: FileTrack, index: usize) -> Result<(), VideoError> {
    let stop = Arc::new(AtomicBool::new(false));
    let source = {
        let mut slot = shared.subtitles.lock();
        // No cues: the script in their place. This stops the reading of
        // the track shown before, read as cues or typeset (the typeset
        // slot holds the same flag).
        slot.show(None, Some((index, stop.clone())));
        slot.source.clone()
    };
    if shared.typeset.feed(index, stop.clone()) {
        return Ok(());
    }
    let Some(source) = source else {
        return Err(VideoError::Unsupported("no file to read".into()));
    };
    let weak = Arc::downgrade(shared);
    std::thread::Builder::new()
        .name("stipple-subtitles".into())
        .spawn(move || read_typeset(source, track, index, weak, stop))
        .map(drop)
        .map_err(io)
}

/// Whether the video is still there and this track still chosen.
fn wanted(shared: &Weak<Shared>, stop: &AtomicBool) -> bool {
    !stop.load(Ordering::Relaxed) && shared.upgrade().is_some_and(|s| !s.lock().quit)
}

/// The reading thread: read `track`, showing its cues as they come.
fn read(
    source: Source,
    track: FileTrack,
    index: usize,
    shared: Weak<Shared>,
    stop: Arc<AtomicBool>,
) {
    let mut cues: Vec<Cue> = Vec::new();
    let mut shown = 0;
    let mut since = Instant::now();
    let mut calls = 0u32;
    let result = load(&source, &track, &mut |cue: Option<Cue>| {
        calls = calls.wrapping_add(1);
        if stop.load(Ordering::Relaxed) || (calls % 64 == 0 && !wanted(&shared, &stop)) {
            return false;
        }
        cues.extend(cue);
        if cues.len() > shown && since.elapsed() >= BATCH {
            if !publish(&shared, &stop, index, &cues, false) {
                return false;
            }
            shown = cues.len();
            since = Instant::now();
        }
        true
    });
    if let Err(e) = &result {
        eprintln!("stipple: video: reading subtitle track {index}: {e}");
    }
    publish(&shared, &stop, index, &cues, result.is_ok());
}

/// Show `cues` as the track's (kept as it, read `whole`), unless the video
/// went or another track was chosen.
fn publish(
    shared: &Weak<Shared>,
    stop: &AtomicBool,
    index: usize,
    cues: &[Cue],
    whole: bool,
) -> bool {
    let Some(shared) = shared.upgrade() else {
        return false;
    };
    if shared.lock().quit {
        return false;
    }
    let subs = Subtitles::from_cues(cues.to_vec());
    {
        let mut slot = shared.subtitles.lock();
        // Under the lock: choosing another track sets `stop` there.
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        slot.shown = Some(subs.clone());
        if whole {
            slot.loaded.push((index, subs));
        }
    }
    repaint(&shared);
    true
}

/// Read `track`'s cues, handing each to `sink`, and `None` now and then
/// while there's none; `sink` says `false` to stop.
fn load(
    source: &Source,
    track: &FileTrack,
    sink: &mut dyn FnMut(Option<Cue>) -> bool,
) -> Result<(), VideoError> {
    match track.kind {
        Kind::Tx3g | Kind::Wvtt => load_mp4(source, track, sink),
        Kind::Srt | Kind::Vtt | Kind::Ass => load_mkv(source, track, sink),
    }
}

/// An MP4 track's samples, each read where the sample table says.
fn load_mp4(
    source: &Source,
    track: &FileTrack,
    sink: &mut dyn FnMut(Option<Cue>) -> bool,
) -> Result<(), VideoError> {
    let samples = match open(source)? {
        Opened::Mp4(d) => d.samples(track.stream),
        Opened::Mkv(_) => return Err(VideoError::Decode("the file changed".into())),
    };
    let mut input = input(source)?;
    let mut buf = Vec::new();
    for s in samples {
        // A cue is a few bytes; more than a megabyte isn't one.
        if s.size > 0 && s.size <= 1 << 20 {
            buf.resize(s.size as usize, 0);
            input.seek(SeekFrom::Start(s.offset)).map_err(io)?;
            input.read_exact(&mut buf).map_err(io)?;
            let start = to_duration(s.composition_time, track.time_base);
            let end = to_duration(
                s.composition_time.saturating_add(s.duration),
                track.time_base,
            );
            if end > start {
                let cues = match track.kind {
                    Kind::Tx3g => tx3g(&buf, start, end).into_iter().collect(),
                    _ => wvtt(&buf, start, end),
                };
                for cue in cues {
                    if !sink(Some(cue)) {
                        return Ok(());
                    }
                }
            }
        }
        if !sink(None) {
            return Ok(());
        }
    }
    Ok(())
}

/// A Matroska track's blocks, as the file is read through.
fn load_mkv(
    source: &Source,
    track: &FileTrack,
    sink: &mut dyn FnMut(Option<Cue>) -> bool,
) -> Result<(), VideoError> {
    let (mut demuxer, _) = open_demuxer(source)?;
    demuxer.set_active_streams(&[track.stream]);
    // An ASS or SSA track's script header: its styles.
    let header = match track.kind {
        Kind::Ass => ass::Header::parse(&codec_private(&*demuxer, track)),
        _ => ass::Header::default(),
    };
    mkv_blocks(&mut *demuxer, track.stream, &mut |block| match block {
        Some((start, end, data)) => {
            block_cue(track.kind, &header, data, start, end).is_none_or(|cue| sink(Some(cue)))
        }
        None => sink(None),
    })
}

/// `track`'s `CodecPrivate` (empty when it has none).
fn codec_private(demuxer: &dyn Demuxer, track: &FileTrack) -> Vec<u8> {
    demuxer
        .streams()
        .iter()
        .find(|s| s.index == track.stream)
        .map(|s| s.params.extradata.clone())
        .unwrap_or_default()
}

/// A Matroska block: when it shows, when it goes, and its bytes.
type Block<'a> = (Duration, Duration, &'a [u8]);

/// Read the blocks of the file's track `stream` as the demuxer reads the
/// file through, handing each to `sink` (ending as its duration says, else
/// at the next one's start, [`NO_DURATION`] after its own at most), and
/// `None` for a packet of another track; `sink` says `false` to stop.
fn mkv_blocks(
    demuxer: &mut dyn Demuxer,
    stream: u32,
    sink: &mut dyn FnMut(Option<Block<'_>>) -> bool,
) -> Result<(), VideoError> {
    // A block without a duration, until the next one says when it ends.
    let mut open_block: Option<(Duration, Vec<u8>)> = None;
    loop {
        match demuxer.next_packet() {
            Ok(p) if p.stream_index == stream => {
                let Some(pts) = p.pts else { continue };
                let start = to_duration(pts, p.time_base);
                if let Some((at, data)) = open_block.take()
                    && !sink(Some((at, start.min(at + NO_DURATION), &data)))
                {
                    return Ok(());
                }
                match p.duration.filter(|d| *d > 0) {
                    Some(d) => {
                        let end = to_duration(pts.saturating_add(d), p.time_base);
                        if !sink(Some((start, end, &p.data))) {
                            return Ok(());
                        }
                    }
                    None => open_block = Some((start, p.data)),
                }
            }
            Ok(_) => {
                if !sink(None) {
                    return Ok(());
                }
            }
            Err(Error::Eof) => break,
            Err(e) => return Err(decode_err(e)),
        }
    }
    if let Some((at, data)) = open_block {
        sink(Some((at, at + NO_DURATION, &data)));
    }
    Ok(())
}

/// The reading thread of an ASS or SSA track typeset: its blocks made the
/// events of its script, shown as they come.
#[cfg(feature = "ass")]
fn read_typeset(
    source: Source,
    track: FileTrack,
    index: usize,
    shared: Weak<Shared>,
    stop: Arc<AtomicBool>,
) {
    if let Err(e) = load_typeset(&source, &track, index, &shared, &stop) {
        eprintln!("stipple: video: reading subtitle track {index}: {e}");
    }
}

/// Read the ASS or SSA track `track` (the file's `index`th) typeset: its
/// header, the fonts attached to the file (read once per file), then its
/// blocks, the script read so far shown every [`BATCH`].
#[cfg(feature = "ass")]
fn load_typeset(
    source: &Source,
    track: &FileTrack,
    index: usize,
    shared: &Weak<Shared>,
    stop: &AtomicBool,
) -> Result<(), VideoError> {
    use super::super::typeset::TrackScript;
    let Opened::Mkv(mut demuxer) = open(source)? else {
        return Err(VideoError::Decode("the file changed".into()));
    };
    demuxer.set_active_streams(&[track.stream]);
    let mut script = TrackScript::new(&codec_private(&*demuxer, track));
    match shared.upgrade() {
        Some(s) => s.typeset.attach(|| attached_fonts(&mut demuxer)),
        None => return Ok(()),
    }
    // The script read so far shown (`whole`: all of it), unless the track
    // isn't shown any more.
    let show = |script: &mut TrackScript, whole: bool| {
        let Some(shared) = shared.upgrade() else {
            return false;
        };
        if shared.lock().quit || !shared.typeset.grow(stop, index, script, whole) {
            return false;
        }
        repaint(&shared);
        true
    };
    // Its header, no events yet: the track's script while it's read.
    if !show(&mut script, false) {
        return Ok(());
    }
    let mut since = Instant::now();
    let mut calls = 0u32;
    let result = mkv_blocks(&mut *demuxer, track.stream, &mut |block| {
        calls = calls.wrapping_add(1);
        if stop.load(Ordering::Relaxed) || (calls % 64 == 0 && !wanted(shared, stop)) {
            return false;
        }
        if let Some((start, end, data)) = block {
            script.block(data, start, end);
        }
        if script.has_added() && since.elapsed() >= BATCH {
            if !show(&mut script, false) {
                return false;
            }
            since = Instant::now();
        }
        true
    });
    show(&mut script, result.is_ok());
    result
}

/// The fonts attached to a Matroska file (by their MIME type, or their
/// name's extension), read.
#[cfg(feature = "ass")]
fn attached_fonts(demuxer: &mut oxideav_mkv::demux::MkvDemuxer) -> Vec<Vec<u8>> {
    // A font is a few megabytes at most; a CJK one, some tens.
    const LARGEST: u64 = 64 << 20;
    let fonts: Vec<u32> = demuxer
        .attachments()
        .iter()
        .filter(|a| {
            a.data_size <= LARGEST
                && super::super::typeset::attached_font(&a.mime_type, &a.filename)
        })
        .map(|a| a.index)
        .collect();
    fonts
        .into_iter()
        .filter_map(|i| match demuxer.attachment_data(i) {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                eprintln!("stipple: video: reading the font attached as {i}: {e}");
                None
            }
        })
        .collect()
}

/// The cue of a Matroska block (an ASS or SSA one in the styles of its
/// track's `header`).
fn block_cue(
    kind: Kind,
    header: &ass::Header,
    data: &[u8],
    start: Duration,
    end: Duration,
) -> Option<Cue> {
    if end <= start {
        return None;
    }
    let text = String::from_utf8_lossy(data);
    match kind {
        Kind::Srt => parse::srt_cue(&text, start, end),
        Kind::Vtt => parse::webvtt_cue(&text, "", start, end),
        Kind::Ass => ass::block_cue(header, &text, start, end),
        Kind::Tx3g | Kind::Wvtt => None,
    }
}

/// The ISO BMFF boxes in `data`: each one's type and payload.
fn boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut rest = data;
    while rest.len() >= 8 {
        let size = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        if size < 8 || size > rest.len() {
            break;
        }
        out.push(([rest[4], rest[5], rest[6], rest[7]], &rest[8..size]));
        rest = &rest[size..];
    }
    out
}

/// The cues of a `wvtt` sample (ISO/IEC 14496-30): a `vttc` box each, its
/// text in `payl` and its settings in `sttg`; a `vtte` is a gap.
fn wvtt(data: &[u8], start: Duration, end: Duration) -> Vec<Cue> {
    boxes(data)
        .into_iter()
        .filter(|(kind, _)| kind == b"vttc")
        .filter_map(|(_, body)| {
            let (mut text, mut settings) = (String::new(), String::new());
            for (kind, payload) in boxes(body) {
                match &kind {
                    b"payl" => text = String::from_utf8_lossy(payload).into_owned(),
                    b"sttg" => settings = String::from_utf8_lossy(payload).into_owned(),
                    _ => {}
                }
            }
            parse::webvtt_cue(&text, &settings, start, end)
        })
        .collect()
}

/// The cue of a `tx3g` sample (3GPP TS 26.245): the text's length (none: a
/// gap), the text (UTF-8, or UTF-16 after a byte order mark), then boxes,
/// of which `styl`'s records make the bold, italic and underlined spans.
pub(super) fn tx3g(data: &[u8], start: Duration, end: Duration) -> Option<Cue> {
    let len = u16::from_be_bytes([*data.first()?, *data.get(1)?]) as usize;
    let raw = data.get(2..2 + len)?;
    let decoded = match raw {
        [0xFE, 0xFF, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_be_bytes(c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(raw).into_owned(),
    };
    // The text with its line ends made `\n`, and where each character of
    // the sample's went in it (style records count characters).
    let mut text = String::with_capacity(decoded.len());
    let mut at = Vec::with_capacity(decoded.len() + 1);
    let mut chars = decoded.chars().peekable();
    while let Some(c) = chars.next() {
        at.push(text.len());
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => text.push('\n'),
            c => text.push(c),
        }
    }
    at.push(text.len());
    let byte = |chars: usize| at.get(chars).copied().unwrap_or(text.len());
    let mut spans = Vec::new();
    for (kind, body) in boxes(&data[2 + len..]) {
        if &kind != b"styl" || body.len() < 2 {
            continue;
        }
        let count = u16::from_be_bytes([body[0], body[1]]) as usize;
        for rec in body[2..].as_chunks::<12>().0.iter().take(count) {
            let first = u16::from_be_bytes([rec[0], rec[1]]) as usize;
            let last = u16::from_be_bytes([rec[2], rec[3]]) as usize;
            let face = rec[6];
            let mut style = SpanStyle::new();
            if face & 1 != 0 {
                style = style.bold();
            }
            if face & 2 != 0 {
                style = style.italic();
            }
            if face & 4 != 0 {
                style = style.underline(UnderlineStyle::Single);
            }
            let range = byte(first)..byte(last);
            if face & 7 != 0 && range.start < range.end {
                spans.push((range, style));
            }
        }
    }
    let len = text.trim_end().len();
    text.truncate(len);
    if text.trim().is_empty() {
        return None;
    }
    spans.retain_mut(|(r, _)| {
        r.end = r.end.min(len);
        r.start < r.end
    });
    spans.sort_by_key(|(r, _)| r.start);
    let mut cue = Cue::new(start, end, text);
    cue.spans = spans;
    Some(cue)
}

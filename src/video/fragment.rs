//! Reading a rendition's media segments after its init segment: the one
//! place that knows how they are demuxed.
//!
//! A rendition's reader is oxideav-mp4's `FragmentDemuxer`, made from its
//! init segment once (`from_init`), each media segment pushed to it as it
//! is fed and read out to its end. One per init segment fed: a segment is
//! read with the init that was in force when it was fed, whatever another
//! thread of the app's feeds meanwhile, so a rendition switch is a reader of
//! its own rather than the demuxer's `set_init`. A discontinuity the app
//! marks is the reader's too: a fragment without a `tfdt` after it is timed
//! afresh rather than from the end of the one before.

use super::VideoError;
use super::mp4box;
use super::player::{context, decode_err};
use oxideav_core::{Error, Packet, StreamInfo};
use oxideav_mp4::{FragmentDemuxer, FragmentEvent};
use std::sync::{Arc, Mutex};

/// What reads a rendition's media segments.
pub(super) trait SegmentReader: Send + Sync {
    /// The init segment's streams (their parameters, time bases and
    /// indices, which the packets read name).
    fn streams(&self) -> &[StreamInfo];
    /// A media segment's packets, in file order (each stream's in decode
    /// order), timed as the segment says (its `tfdt`, in each track's time
    /// base, an edit list applied).
    fn read(&self, segment: &[u8]) -> Result<Vec<Packet>, VideoError>;
    /// The segments read after this don't follow the ones before (the
    /// app's [`discontinuity`](super::TrackFeed::discontinuity)).
    fn discontinuity(&self);
}

/// The reader for a rendition whose init segment is `init`.
pub(super) fn open(init: Arc<[u8]>) -> Result<Arc<dyn SegmentReader>, VideoError> {
    Ok(Arc::new(Fragments::new(&init)?))
}

/// A rendition's movie fragments, read as they are fed.
struct Fragments {
    demuxer: Mutex<FragmentDemuxer>,
    streams: Vec<StreamInfo>,
}

impl Fragments {
    fn new(init: &[u8]) -> Result<Self, VideoError> {
        if mp4box::child(init, b"moov").is_none() {
            return Err(VideoError::Decode(
                "not an init segment (no `moov` box)".into(),
            ));
        }
        let demuxer = FragmentDemuxer::from_init(init, &context().codecs).map_err(decode_err)?;
        let streams = demuxer.streams().to_vec();
        if streams.is_empty() {
            return Err(VideoError::Decode("an init segment without tracks".into()));
        }
        Ok(Self {
            demuxer: Mutex::new(demuxer),
            streams,
        })
    }
}

impl SegmentReader for Fragments {
    fn streams(&self) -> &[StreamInfo] {
        &self.streams
    }

    fn read(&self, segment: &[u8]) -> Result<Vec<Packet>, VideoError> {
        if mp4box::child(segment, b"moof").is_none() {
            return Err(VideoError::Decode(
                "not a media segment (no `moof` box)".into(),
            ));
        }
        // (A `moov` in it would put other streams in force under this
        // rendition's.)
        if mp4box::child(segment, b"moov").is_some() {
            return Err(VideoError::Decode(
                "an init segment where a media segment should be".into(),
            ));
        }
        // Offsets a `tfhd` states are where the segment was cut from: they
        // are made its `moof`'s place in the segment, which is read as a
        // resource of its own.
        let mut bytes = segment.to_vec();
        mp4box::rebase(&mut bytes, 0);
        let mut d = self.demuxer.lock().unwrap_or_else(|e| e.into_inner());
        d.push_segment_at(0, &bytes).map_err(decode_err)?;
        // All of it is there: what's cut short is dropped, not waited for.
        d.end();
        let mut out = Vec::new();
        loop {
            match d.poll_event() {
                Ok(Some(FragmentEvent::Packet(p))) => out.push(p),
                Ok(Some(_)) => {}
                Ok(None) | Err(Error::Eof) => break,
                Err(e) => {
                    // What's left of it isn't read with the next one.
                    d.flush();
                    return Err(decode_err(e));
                }
            }
        }
        // (Bytes after the last sample that make no box don't matter.)
        if out.len() < declared(segment) {
            return Err(VideoError::Decode("a media segment cut short".into()));
        }
        Ok(out)
    }

    fn discontinuity(&self) {
        self.demuxer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .discontinuity();
    }
}

/// The samples a media segment's track runs (`trun`) list.
fn declared(segment: &[u8]) -> usize {
    let mut n = 0usize;
    for moof in mp4box::boxes(segment).filter(|b| &b.kind == b"moof") {
        for traf in mp4box::boxes(moof.body).filter(|b| &b.kind == b"traf") {
            for trun in mp4box::boxes(traf.body).filter(|b| &b.kind == b"trun") {
                // Its version and flags, then the count.
                if let Some(c) = trun.body.get(4..8) {
                    let count = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
                    n = n.saturating_add(count as usize);
                }
            }
        }
    }
    n
}

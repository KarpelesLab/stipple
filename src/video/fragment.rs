//! Reading a rendition's media segments after its init segment: the one
//! place that knows how they are demuxed.
//!
//! oxideav-mp4 0.0.12, the release Stipple depends on, reads a complete
//! file only. So [`Reopen`] reads each segment as a small file of its own:
//! the init segment, then the segment, opened with that demuxer and read to
//! its end. Its `FragmentDemuxer` (OxideAV/oxideav-mp4#23: the init once,
//! then each `moof`+`mdat` as it arrives) is on oxideav-mp4's master but
//! not released; once it is, a [`SegmentReader`] over it replaces
//! [`Reopen`] in [`open`] and nothing else changes.

use super::VideoError;
use super::mp4box;
use super::player::{context, decode_err};
use oxideav_core::{Demuxer, Error, Packet, StreamInfo};
use std::io::Cursor;
use std::sync::Arc;

/// What reads a rendition's media segments.
pub(super) trait SegmentReader: Send + Sync {
    /// The init segment's streams (their parameters, time bases and
    /// indices, which the packets read name).
    fn streams(&self) -> &[StreamInfo];
    /// A media segment's packets, in file order (each stream's in decode
    /// order), timed as the segment says (its `tfdt`, in each track's time
    /// base, an edit list applied).
    fn read(&self, segment: &[u8]) -> Result<Vec<Packet>, VideoError>;
}

/// The reader for a rendition whose init segment is `init`.
pub(super) fn open(init: Arc<[u8]>) -> Result<Arc<dyn SegmentReader>, VideoError> {
    Ok(Arc::new(Reopen::new(init)?))
}

/// Each segment read as a file: the init segment followed by it.
pub(super) struct Reopen {
    init: Arc<[u8]>,
    streams: Vec<StreamInfo>,
}

impl Reopen {
    fn new(init: Arc<[u8]>) -> Result<Self, VideoError> {
        if mp4box::child(&init, b"moov").is_none() {
            return Err(VideoError::Decode(
                "not an init segment (no `moov` box)".into(),
            ));
        }
        // The init alone: its tracks, no samples.
        let demuxer = demuxer(init.to_vec())?;
        let streams = demuxer.streams().to_vec();
        if streams.is_empty() {
            return Err(VideoError::Decode("an init segment without tracks".into()));
        }
        Ok(Self { init, streams })
    }
}

impl SegmentReader for Reopen {
    fn streams(&self) -> &[StreamInfo] {
        &self.streams
    }

    fn read(&self, segment: &[u8]) -> Result<Vec<Packet>, VideoError> {
        if mp4box::child(segment, b"moof").is_none() {
            return Err(VideoError::Decode(
                "not a media segment (no `moof` box)".into(),
            ));
        }
        let mut file = Vec::with_capacity(self.init.len() + segment.len());
        file.extend_from_slice(&self.init);
        let at = file.len();
        file.extend_from_slice(segment);
        // Offsets a `tfhd` states are where the segment was cut from.
        mp4box::rebase(&mut file[at..], at);
        let mut demuxer = demuxer(file)?;
        let mut out = Vec::new();
        loop {
            match demuxer.next_packet() {
                Ok(p) => out.push(p),
                Err(Error::Eof) => return Ok(out),
                Err(e) => return Err(decode_err(e)),
            }
        }
    }
}

fn demuxer(file: Vec<u8>) -> Result<Box<dyn Demuxer>, VideoError> {
    let ctx = context();
    ctx.containers
        .open_demuxer("mp4", Box::new(Cursor::new(file)), &ctx.codecs)
        .map_err(decode_err)
}

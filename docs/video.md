# Video

`stipple::video` plays a video file, or a stream the app feeds segment by
segment ([Streams](#streams-the-app-feeds)): its frames are decoded (in hardware
where the platform has a decoder Stipple drives), put back in presentation
order, shown each at its time, and drawn by the renderer. Its sound plays
through `stipple::audio`, and while it does the picture follows it. Where the
decoder's buffers can be imported by the GPU renderer, they reach the
screen without a copy: on macOS and iOS, VideoToolbox's `CVPixelBuffer`s are
`IOSurface`s that Metal binds as textures and converts in its shader; on
Android, `MediaCodec`'s pictures are `AHardwareBuffer`s the GPU renderer
samples; on Windows, Media Foundation's pictures become shared NV12 (or, for
a 10-bit stream, P010) textures Direct3D 11 samples. A picture decoded into
memory (by oxideav's software decoders, or read back from VA-API) goes to
the GPU as its YUV planes and is converted in the shader too.

```sh
cargo run --example videoplayer --features video
cargo run --example videoplayer --features video,audio      # with the clip's sound
cargo run --example videoplayer --features video -- clip.mp4
cargo run --example videoplayer --release --features video,audio,h264,hevc,av1,vp9 -- clip.mp4
cargo run --example videostream --features video            # a stream fed as it asks
```

<!-- live: videoplayer -->

## Playing a video

```rust,no_run
use stipple::prelude::*;
use stipple::video::{Video, VideoOptions, video_view};

struct State {
    video: Video,
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let video = state.video.clone();
    column(vec![
        video_view(cx, &state.video),
        button(cx, "Play / pause").on_tap(cx, move |_| {
            if video.is_playing() { video.pause() } else { video.play() }
        }),
    ])
}

let video = Video::open_file("clip.mp4", VideoOptions::new().autoplay(true)).unwrap();
let app = App::new(State { video }, view);
```

- `Video::open(bytes, options)` and `Video::open_file(path, options)` open a
  video. Natively the container and the codec are checked at once: a file
  this build can't play is `VideoError::Unsupported` there and then. The
  first frame is decoded and shown, paused unless `autoplay`.
- `play`, `pause`, `seek(Duration)` and `set_looping` work from any thread
  (a `Video` is a cheap handle; clones share it, and it stops when the last
  one is dropped: that drop waits for the player's thread, see
  [Closing](#closing)). `seek` shows the frame at that time (the first at or
  after it, within half a frame), paused or not; `play` after the end starts
  again.
- `position`, `duration`, `size`, `status` (`Loading`, `Paused`, `Playing`,
  `Buffering` for a stream waiting for data, `Ended`, `Failed`) and
  `decoder` say where it stands; `buffered` and `buffered_ranges` how far
  a stream is fed (a file: all of it).
- `set_volume`, `set_muted` and `sound` are its sound's: see
  [Sound](#sound).
- `set_playback_rate` plays it faster or slower, its sound at its pitch:
  see [Playback rate](#playback-rate). `audio_tracks`, `audio_track` and
  `set_audio_track` list its audio tracks and switch between them: see
  [Audio tracks](#audio-tracks).
- `video_view(cx, &video)` is the element: the current frame letterboxed in
  its box (black bars around it), black until the first frame, and over it
  the video's [subtitles](#subtitles). It grows to fill its parent; size it
  like any element. It repaints by itself as frames come, without the view
  being rebuilt (it's a canvas the player invalidates, as the camera's
  preview is).
- `Video::frame()` is the current `VideoFrame`: its `timestamp` and its
  `image`, an `ExternalImage` to draw with `Scene::draw_external` (in a
  canvas of your own, rotated, faded, under other things) or to show in a
  viewport with `App::set_viewport_external`. `Video::on_frame` hears each
  frame as it's shown, on the player's thread: to update a time label
  through an `AppHandle`, as the example does.

Each video decodes on a thread of its own, a few frames ahead of the one
shown. Frames come out of a decoder in decode order (B-frames before the
reference they're shown after); the player holds a few back and sorts them
by presentation time. It shows each when its time comes (by the sound's
clock while the audio track plays, else against the clock from where
playback started), and drops a frame that's more than 60 ms late rather
than falling further behind.

## Sound

A file's audio track (of several, the one [chosen](#audio-tracks): by
default the one the container marks, else the first) plays through
`stipple::audio`'s mixer, as streamed music does: a second demuxer reads
the track's packets, a worker thread decodes them about 0.7 s ahead, and
the mixer plays them in a voice of its own. Nothing is asked of the app:
a video with a track this build decodes opens `Audio::shared()` and plays.

| Audio codec | `video` | `video` and `audio` | Containers run |
|---|---|---|---|
| PCM (16-bit run; 8 to 32-bit integers and floats are read too) | ✅ | ✅ | Matroska, MP4 |
| AAC: AAC-LC, HE-AAC (SBR), HE-AAC v2 (SBR and PS) | silent | ✅ | Matroska, MP4, fragmented MP4 |
| Opus | silent | ✅ | Matroska, MP4 |
| Vorbis | silent | ✅ | Matroska |
| MP3 | silent | ✅ | Matroska, MP4 |
| FLAC | silent | ✅ | Matroska, MP4 |
| AC-3, E-AC-3 | silent | ✅ | Matroska, MP4, MPEG-TS (and its packed audio) |
| DTS and the rest | silent | silent | |
| Web | whatever the browser plays | | |

The compressed codecs are the `audio` feature's oxideav decoders
(`oxideav-aac` 0.2 takes the bare access units MP4 and Matroska carry, its
configuration from the track's `AudioSpecificConfig`; `oxideav-ac3`
decodes every channel of AC-3's and E-AC-3's first program, E-AC-3's
dependent substreams included, where they stand read from the
syncframes' headers, since its frames don't say); PCM is read here.
Mono and stereo play as they are. More channels (up to eight) play on
the device's own where it has them, a 5.1 track on a 5.1 receiver as it
is, and fold down where it hasn't: on a stereo device as ITU-R BS.775 has
it (the centre and the surrounds at −3 dB into their side, the LFE
dropped, not scaled down), by the layout the decoder states (AAC's), else
the codec's order: Vorbis's for Vorbis and Opus, WAVE's for PCM, FLAC
and the rest (see [audio.md](audio.md#channels)). A stream's sound (the
app feeds it, [below](#streams-the-app-feeds)) plays the same way: its
voice takes the first rendition's channels (mono as stereo), and a later
rendition's are placed among them where they stand. The
rate and the channels are the decoder's, from the first frame it decodes
when the track opens, not the container's: HE-AAC comes out at twice its
core's rate, and HE-AAC v2 in stereo from a mono core, which is all an
implicitly signalled file says. (Opened mid-way, HE-AAC v2 is mono until
the decoder reads the stereo with the stream's next SBR header; the sound
follows.) AAC's priming (the encoder's first frame,
which an MP4 edit list puts before zero) is cut, so the sound starts with
the picture; Matroska's `CodecDelay` isn't read, so there it is heard,
a frame late (64 ms at 16 kHz). AC-3's (256 samples) is cut where an
edit list or Matroska's negative times put it before zero. A track that can't be decoded doesn't stop the
video: it plays silently, and `Video::sound()` says why
(`VideoSound::Silent { reason }`; `Plays { codec }` when it plays, `None`
without a track).

- `Video::set_volume(v)` (linear, 1 as recorded) and `set_muted(bool)`
  (and `VideoOptions::muted`) turn it down or off.
- It plays in a mixer group named `"video"`, made in `Audio::shared()` when
  the first video with sound opens: `Audio::shared().group("video")` is
  the group, for a settings screen's slider or a pause. `VideoOptions::group`
  puts it in another (`Group::MUSIC`, one of the app's).

**The picture follows the sound.** While the track plays, the time a frame
is shown against is what the output has played of the track: the track's
own frames the mixer handed to the device, moving on between two of the
device's buffers with the clock (as far as the last buffer went), less the
output's latency: how long after the output asks for a buffer its start is
heard, which each output measures as it plays or asks the system for (see
[audio.md](audio.md#latency); ALSA's has been run, and AAudio's on the
emulator; none has been checked by ear). So:

- **Pause and resume** hold and release the voice with the picture. A
  **seek** keeps the voice: what it plays fades out at once (5 ms), the
  track is opened again at the frame the seek shows (the packet before it
  decoded, the samples before the frame's time dropped) and handed to the
  thread decoding it, which drops what it had decoded ahead and goes on
  from there; the voice fades in on the first frame of it, when playing
  resumes if it was paused. The time heard reads the frame's time at
  once and moves on as the new sound is heard, so the picture goes on as
  soon as it is, with no new voice to start up (no first stretch decoded
  on the player's thread, no thread to start). What the device has queued
  already is the old place's (the output's latency of it, the mix of
  every voice), which is heard out: the frame a seek shows stays up that
  long. A voice that had ended (the sound played out at the end) is
  started anew. At **the end** what's left of the sound plays out, and
  the thread waits for a seek until the voice ends.
- A **loop** keeps its voice. While the video loops, the track is decoded
  pass after pass into the one voice, each pass the video's duration long
  (`Video::duration()`: the track cut there, or padded with silence to it)
  and the next from the top, so the start follows the end without a gap,
  and a playback rate's time-stretch runs on across the join. The last
  frame shows for its time and the picture goes back to the first as the
  join is heard, then follows the next pass's sound, with no wait for a
  new voice to be heard. A picture a little shorter than the duration
  (an encoder's padding in the track, Matroska's AAC priming) waits on its
  first frame for the join; one a little longer catches up. Turned off
  while the voice's decoder is already in the next pass (it decodes up to
  about 0.7 s ahead at 48 kHz), the voice starts again where it is, to end
  with the track; turned on, the voice playing goes on into a next pass
  if its decoder hasn't reached the track's end, else the loop starts a
  new one, as a seek does.
- Whatever stops the sound stops the picture: its group or the whole mixer
  paused (`Audio::pause_group`, `pause_all`), the output stopped while the
  app is in the background or [interrupted](audio.md#the-audio-session) (a
  phone call), the decoder falling behind. The video still says `Playing`,
  and carries on with the sound, by the session's policy, without the app
  doing anything. Muted, it plays on: the voice is silent, not stopped.
- With no clock to follow, the player keeps its own: a file without an
  audio track, one that's silent (above), no audio output (the null one,
  `STIPPLE_AUDIO=null`), and from where the track ends if it's shorter
  than the picture.

A debug build decodes Opus only a few times faster than it plays (see
[audio.md](audio.md#formats)); a track that underruns holds the picture
with it. The same goes for the software video decoders: build an app that
plays H.264, HEVC or AV1 in software in release.

### Closing

Dropping the last handle of a `Video` tells its player's thread to stop
and waits for it. The thread closes the decoder (VA-API's context, the
`VTDecompressionSession`, the Media Foundation transform, the
`AMediaCodec`) and stops the sound on its way out, waiting in turn for the
thread that decodes the audio track: when the drop returns, nothing of the
video runs and its file is closed. The wait is what the thread was doing:
a frame being decoded, a seek's frames, a frame callback (`on_frame`) in
progress. So a callback must not wait for a lock that is held where the
video is dropped. A callback that drops the last handle itself is on the
player's thread, which isn't waited for: it stops as it returns. The wait
gives up after 5 s (a decoder hung in its driver, such a callback), says so
on stderr and leaves the thread to end by itself (tested with a callback
that holds the player, and a limit of no time at all in place of the 5 s).

This matters at exit. A driver's library may free its state in the
process's exit handlers (libnvcuvid, behind `nvidia-vaapi-driver`, does),
and a decoder still being closed on another thread then crashes the
process on its way out. Where `App::run` returns (Linux, Windows, macOS),
the app's state is dropped with it, a video in it is closed there, and
`main` returns with no player left. A `Video` kept somewhere that is
never dropped (a `static`, a leaked box) or a process that leaves through
`std::process::exit` gets no such wait; neither does an app on iOS or
Android, where the system ends the process without `run` returning (no
crash has been seen there, and none was looked for).

Run on Linux with VA-API on an NVIDIA GPU, the machine busy: a test
process that plays the H.264 clip, drops the video and leaves crashed on
its way out 7 times in 300 before the drop waited (`free(): invalid
pointer`, or a fault in the driver on the player's thread), and not once
in 300 since. The example closed by its window while playing left cleanly
40 times out of 40 both before and after: the crash wasn't reproduced in
an app, though nothing kept it from happening there. The other
platforms' decoders are closed by the same thread and the same wait,
compile-checked only.

On the web the browser plays the `<video>`'s sound and keeps the two
together itself; `set_volume` and `set_muted` set the element's. A browser
doesn't let a page start sound before the user has interacted with it: a
video that would start with sound (an unmuted `autoplay`, `play` or
`set_muted(false)` outside a tap's handler) plays muted instead, and
`is_muted()` says so. Open it muted and unmute from a tap, as the example
does.

## Playback rate

```rust,no_run
use stipple::video::{Video, VideoOptions};

let video = Video::open_file("talk.mp4", VideoOptions::new().playback_rate(1.5)).unwrap();
video.set_playback_rate(2.0); // on from where it is
assert_eq!(video.playback_rate(), 2.0);
```

- `Video::set_playback_rate(rate)` (and `VideoOptions::playback_rate` to
  start with) plays it from 0.25 to 4 times as fast (1.25 to 2 are a video
  client's usual choices); `playback_rate()` says what it is. The frames
  are shown by their time in the video, on a clock that moves on at the
  rate: a change goes on from where it is, playing or paused.
- **The sound** plays at the rate at its own pitch: natively through the
  mixer's time-stretch (`PlayParams::tempo`, see
  [audio.md](audio.md#tempo)), a file's track and a stream's alike, and
  the picture follows its clock as it does at 1. That clock counts the
  video's own time. What the output's latency holds was handed over at the
  rate it played at then, so right after a change the time being heard
  moves on at the old rate for as long as the latency, then at the new
  one: it doesn't jump. A change is heard within 30 ms (the stretch's
  sequence playing ends at the old rate). What is heard is up to 15 ms off
  the clock (where each sequence of the stretch was taken), and the clock
  steps forward by that much where the rate goes back to 1, from where
  the sound plays through as it was recorded.
- **Muted, or without sound** (no track, one that doesn't decode, the null
  output), the picture follows the player's own clock at the rate. Muted,
  the voice plays on silently, and its clock is still the one.
- **Frames.** At 2 the decoder has to deliver twice the frames a second.
  The player decodes every frame (they reference each other) and shows
  each when its time comes, dropping one more than 60 ms late by the real
  clock (unless nothing was shown for 250 ms), as at 1. A decoder that
  can't keep up falls behind; once the picture is more than a second late
  it's caught up with: the frames are sought to where the clock will be
  half a second on (at the rate), decoding from the keyframe before there
  rather than every frame between, while the sound plays on. A decoder far
  too slow for the rate shows a picture at each catch-up, the sound going
  on at the rate. A stream not fed that far yet waits there, as for a seek.
- **On the web** the `<video>`'s `playbackRate` (and `defaultPlaybackRate`,
  which a reload goes back to) with `preservesPitch`: the browser
  stretches the sound and keeps picture and sound together. (Firefox
  mutes the sound outside 0.25 to 4, the range here anyway.)

## Audio tracks

```rust,no_run
use stipple::video::{Video, VideoOptions};

let video = Video::open_file("film.mkv", VideoOptions::new().audio_language("fr")).unwrap();
for (i, track) in video.audio_tracks().iter().enumerate() {
    let name = track.label.as_deref().or(track.language.as_deref()).unwrap_or("Unknown");
    let playing = video.audio_track() == Some(i);
    println!("{i}: {name} ({:?}, {:?} channels){}", track.codec, track.channels,
        if playing { ", playing" } else { "" });
}
video.set_audio_track(1).unwrap(); // the second, crossfaded in
```

- `Video::audio_tracks()` lists a file's audio tracks in the container's
  order, an `AudioTrack` each: its `language` as the container tags it
  (Matroska's `LanguageBCP47` or `Language`, MP4's `elng` or `mdhd`;
  `None` for `und`), its `label` (Matroska's track `Name`; MP4's `udta`
  `name`, else its handler's name unless it's a muxer's generic one,
  `SoundHandler` and the like), `codec`, `channels` and `sample_rate`,
  whether the container marks it as the `default` (Matroska's
  `FlagDefault` with `FlagEnabled`, MP4's enabled track) and whether this
  build plays it (`playable`). `audio_track()` is the one playing.
- **The one played** at first is the one in the language
  `VideoOptions::audio_language` asks for (a BCP 47 tag or an ISO 639
  code: `"fr"`, `"fra"`, `"fre"` and `"fr-CA"` all match a track tagged
  `fre`; a region or script the track has too wins), else the default,
  else the first. Tracks this build can't decode are passed over: a file
  whose first track is DTS and second AAC plays the AAC. `Video::sound()`
  says what the one playing does.
- **Switching** with `set_audio_track(index)` while playing opens the file
  again for that track at the position the output has got to (being
  played, not yet heard: the new track takes over where the last one
  leaves off) and crossfades: the last one fades out over 30 ms while the
  new one fades in, so there's no gap, both heard for 30 ms. The picture
  follows the new voice's clock, which goes on from the last one's.
  Paused, the new track waits where the video is. An index past the list,
  or a track this build can't decode, is `VideoError::Unsupported` (saying
  why), and nothing changes. With the null output the choice is kept,
  silently.
- **A stream's** sound is the rendition the app feeds: an HLS or DASH
  client chooses the audio rendition (its language) from its playlist,
  and feeds that one's init segment and segments; feeding another
  rendition's init segment switches, as for a bitrate (see [Another
  rendition](#streams-the-app-feeds)). `audio_tracks()` describes what's
  fed: one track, from the last init segment (the language from `elng`
  or `mdhd`, the name, the codec, channels and rate), natively and on the
  web; `audio_track()` is `Some(0)`, and `set_audio_track` of another
  index says how to switch.
- **On the web** a file's tracks are the browser's `audioTracks`: Safari
  lists and switches them; Chrome and Firefox have them only behind a
  flag, so there a file's list is empty and it plays the track the
  browser picks (its default). `VideoOptions::audio_language` picks among
  them once the browser has listed them.

## Streams the app feeds

A streaming service's video isn't a file: HLS and DASH give each
rendition (a bitrate, a codec) as an init segment and media segments
fetched as playback goes, often with the sound as a rendition of its own
(or, in older HLS, as MPEG-TS segments and packed audio, which need no
init segment).
`Video::open_stream` plays that, the network staying the app's: the app
fetches the segments (with its own HTTP client, from the playlist it read)
and feeds them; the video demuxes and decodes them, keeps picture and
sound together as it does a file's, says what's fed and asks for what's
missing.

```rust,no_run
use std::time::Duration;
use stipple::video::{StreamOptions, StreamTrack, Video, VideoOptions};

# fn fetch(_: StreamTrack, _: Duration) -> Option<(Duration, Vec<u8>)> { None }
# let (video_init, audio_init, first_video, first_audio): (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) = Default::default();
let (video, feed) = Video::open_stream(
    StreamOptions::new()
        .duration(Duration::from_secs_f64(228.345)) // the playlist knows it, a fragment doesn't
        .separate_audio(true),                      // the sound is a rendition of its own
    VideoOptions::new().autoplay(true),
)
.unwrap();
feed.video().init(video_init).unwrap();                    // ftyp + moov
feed.video().segment(Duration::ZERO, first_video).unwrap(); // moof + mdat, where it starts
feed.audio().init(audio_init).unwrap();
feed.audio().segment(Duration::ZERO, first_audio).unwrap();
let f = feed.clone();
feed.on_need(move |track, from| {
    // Near the end of what's fed, or a seek where nothing is: fetch the
    // segment that holds `from` (on a thread of the app's, in a real app).
    if let Some((at, bytes)) = fetch(track, from) {
        let _ = f.track(track).segment(at, bytes);
    }
});
// ... and once the last segment is in: feed.end();
# drop(video);
```

- **The feed.** `feed.video()` and (with `StreamOptions::separate_audio`)
  `feed.audio()` are each a track's end. `init(bytes)` takes its init
  segment (fragmented MP4: `ftyp` and `moov`), `segment(at, bytes)` a media
  segment (`moof` and `mdat`, a `styp` or `sidx` before them or not) and
  where it starts on the stream's timeline: the playlist's time of its
  first frame. Without `separate_audio` the sound is the video segments'
  audio track, if they have one. `on_need(track, from)` hears what's
  needed: when playback is nearer the end of what's fed than
  `StreamOptions::ahead` (10 s by default), from that end; when a seek lands
  where nothing is fed, from there; and while playback waits for data
  (`Buffering`), at once whatever `ahead` says, for what each track it
  waits for is missing: from the end of what's fed where the picture's
  decoder has run out (it may hold a frame back until the next segment's
  come), from where the sound has run out. Each place is asked for once (a failed
  fetch is the app's to try again), nothing at or past the end, and only
  once the callback is set: the first segment is the app's to feed. `end()`
  says the last segment is in (playback ends where the segments end; the
  `duration` says the same). A `VideoFeed` is a cheap handle, usable from
  any thread; its calls don't wait for playback (natively a segment is
  demuxed on the thread that feeds it).
- **MPEG-TS segments and packed audio.** `ts_segment(at, bytes)` takes a
  segment of an HLS playlist without `EXT-X-MAP` where `segment` takes
  fragmented MP4's: MPEG-TS (H.264, HEVC or MPEG-2, and AAC, MP3, AC-3 or
  E-AC-3), or the sound's packed audio (an `.aac`, `.mp3`, `.ac3` or
  `.ec3` segment: the codec's frames after an ID3 tag whose `PRIV` frame
  `com.apple.streaming.transportStreamTimestamp` says when the first one
  plays, on the transport stream's 90 kHz clock). It needs no `init`: its
  codec settings are its own, its parameter sets (SPS, PPS, HEVC's VPS) or
  MPEG-2 sequence header and its sound's frame headers. A segment without
  parameter sets (one that doesn't start a GOP) has the last segment's;
  settings unlike the last segment's (another variant's) switch rendition
  where it begins, as another init segment would. The video's segments
  carry their sound unless it's separate; then the sound's segments may be
  MPEG-TS (the sound in them alone) or packed audio. Sound in another
  codec (MPEG audio Layer I or II, DTS, LPCM) is left out of the video's.
- **Errors at once.** An init segment of a codec this build can't play
  (natively: the codecs and features of [What plays where](#what-plays-where);
  on the web, what `MediaSource.isTypeSupported` refuses) is
  `VideoError::Unsupported` and changes nothing: feed another rendition's.
  What isn't an init or a media segment, a segment before its track's
  init, or one cut short, is `VideoError::Decode`. An MPEG-TS segment or
  packed audio of a codec that can't play is `Unsupported` the same way
  (natively without the `audio` feature the sound's own segments of AC-3
  or E-AC-3: nothing decodes them; in the video's segments the picture
  plays without them, `VideoSound::Silent` saying why); one that's neither, has no picture
  (the video's) or no sound (the sound's), has no parameter sets with none
  fed before, or is packed audio without its timestamp or fed as the
  video's, is `Decode`.
- **The timeline.** The first segment fed (of either track) places the
  segments' own times (their `tfdt`, an MPEG-TS segment's first decode
  time on its 90 kHz clock, packed audio's ID3 timestamp): the times of
  the others follow from
  there, so picture and sound stay as they were muxed whatever the
  playlist's rounding (and a live stream's times in hours start where the
  app says). `TrackFeed::discontinuity(n)` (HLS's discontinuity sequence,
  a DASH period) says the segments fed after it start their times afresh,
  placed by the first of them; a segment whose own time is more than 10 s
  from its `at` goes where `at` says (a discontinuity the app didn't mark).
- **What's fed.** `Video::buffered()` is how far the fed data (picture and
  sound) runs on from the position, a seek bar's buffered mark;
  `buffered_ranges()` all of it. What ended more than
  `StreamOptions::behind` before the position (30 s by default) is let go
  of; a seek back there asks for it again.
- **Waiting.** Where the picture or the sound runs out of what's fed,
  both hold and the video says `VideoStatus::Buffering` (still playing:
  `is_playing()`); they go on by themselves once a second (or `ahead`, if
  less) is fed past the position. A `seek` to where nothing is fed asks for
  it, says `Buffering` (paused or not) with `position()` the time asked
  for, and shows the frame there when it comes. Playback starts at 0: to
  start elsewhere (a live edge, where the user left off), `seek` there
  first.
- **Another rendition.** Another init segment for the same timeline
  switches rendition: the segments fed after it are of it. The player
  opens a decoder for it where its segments begin (the last one's frames
  all shown first), so a quality menu or a bandwidth estimate switches at a
  segment boundary; the frames' size follows. A segment fed over others of
  its track (a better rendition fed again ahead of playback) takes their
  place, unless playback is in them already. The sound's renditions switch
  the same way, its new decoder taking over where its segments begin
  without a gap (the voice keeps the first rendition's rate; another rate
  is converted).

Natively each segment is demuxed as it's fed (on the feeding thread) into
packets kept by track, and the player's thread reads them in order: the
segment that starts where the last one ended, by decode time. The picture
goes to the decoders a file's would (the platform's, or oxideav's in
software); the sound is decoded on a thread of its own and written into an
`Audio::play_stream` voice in the video's mixer group, whose clock the
picture follows as it does a file's sound's. Where that voice runs dry its
clock stops, which holds the picture: that's how a sound that ran out
holds both. With no audio output (the null one) or a sound that doesn't
decode, the picture keeps its own time and doesn't wait for the sound.

**The demuxer.** Each init segment fed makes an `oxideav-mp4`
`FragmentDemuxer` (0.1: movie fragments read as they arrive), behind the
one seam that reads segments (`src/video/fragment.rs`'s `SegmentReader`):
the init segment is read once, and each media segment is pushed to it as
it's fed and read out to its end (a `tfhd` that states its base offset,
where the segment was cut from, gets its `moof`'s place in the segment).
A segment cut short is refused rather than played in part, and one with a
`moov` in it is refused rather than taken for other streams.
`discontinuity` reaches the demuxer: a fragment without a `tfdt` after it
is timed from zero rather than from the end of the one before. A
rendition switch is a demuxer of its own (`from_init` again, not
`set_init`): a segment is read with the init segment in force when it was
fed, whatever another of the app's threads feeds meanwhile.

**MPEG-TS** segments are remuxed into fragmented MP4 in Rust and fed as
that (`src/video/stream/ts.rs`, the sound's part in `audio.rs`), natively
and on the web alike: each is demuxed by `oxideav-mpegts` (its PES
packets, its sound's frames), and its settings go into an init segment
that is fed once while they stay the same:

- H.264's and HEVC's parameter sets as an `avcC` or `hvcC` record (the SPS
  read for the picture's size, profile and bit depth). The samples are
  the access units with each unit after its 4-byte length, less the
  access unit delimiters, filler and the parameter sets the record holds
  (a set the record doesn't hold stays where it came); a sample is a sync
  sample when it has an IDR (H.264) or IRAP (HEVC) picture, or an H.264 I
  picture the stream marks as a random access point.
- MPEG-1 and MPEG-2 in an `mp4v` entry: the sequence header with its
  extensions as the `esds`'s decoder configuration, its object type from
  the profile (0x61 for Main; 0x6A for MPEG-1), as ffmpeg's MP4 muxer
  writes them. The samples are the pictures as they came, the I pictures
  sync samples.
- AAC: its first ADTS header as an AudioSpecificConfig; the samples are
  the raw data blocks. A frame of several blocks is split where its CRC
  part says they start (without a CRC nothing says, and it's left out). A
  program config element that gives the channels (channel configuration
  0, the element first in the frame) goes into the AudioSpecificConfig
  and out of the sample, as ffmpeg's MP4 muxer does; the frames after it
  without one (ffmpeg's ADTS writes it in the first frame only), and the
  next segments', keep those settings.
- MP3 (MPEG audio Layer III) in an `mp4a` entry of object type 0x6B
  (MPEG-1), or 0x69 for MPEG-2's lower rates; each frame a sample, 1152
  or 576 samples long.
- AC-3 in an `ac-3` entry, its `dac3` from the first sync frame's header;
  each sync frame a sample of 1536.
- E-AC-3 in an `ec-3` entry, its `dec3` from the first access unit's
  frames (the data rate, each independent substream with its dependent
  ones and their channel locations, `bsmod` read past the mixing
  metadata); a sample is an access unit of six blocks: the frames of
  independent substream 0 until six blocks have come, the other
  substreams' frames with them.

The times stay the transport stream's: the picture on its 90 kHz clock
(each sample lasting until the next decodes, the last as the one before),
the sound at its sample rate (from the first frame's time, each frame as
long as its codec says), each fragment's `tfdt` where its first sample
decodes, without an edit list. Natively the decoders then get what a
fragmented MP4 gives them: the record or sequence header as their
configuration, length-prefixed units, raw AAC with its
AudioSpecificConfig, MP3's frames, AC-3's syncframes and E-AC-3's access
units (`oxideav-ac3`, with the `audio` feature; on the web, where the
browser has them).

**Packed audio** goes the same way: what isn't MPEG-TS is read for ID3
tags (v2.3 and v2.4) at its start, whose `PRIV` frame
`com.apple.streaming.transportStreamTimestamp` gives the first frame's
time (33 bits of the 90 kHz clock, on the timeline of the playlist's
MPEG-TS segments), then its frames (ADTS, MPEG audio, AC-3 or E-AC-3, told
by the first one's sync) are cut by `oxideav-mpegts`'s splitter, as a
transport stream's are, and written as above. An ID3v1 tag at the end is
left out.

**On the web** the segments go to the browser through Media Source
Extensions (`ManagedMediaSource` where that's all there is, as on iOS):
the `<video>`'s source is a `MediaSource`, with a `SourceBuffer` per track
(the video's, and the sound's when it's separate, made once every track's
first init segment is in). The codecs are named from each init segment
(RFC 6381: `avc1.64001F`, `hvc1.1.6.L93.B0`, `av01.0.08M.08`, `vp09.00.31.08`,
`mp4a.40.2`, `opus`, `flac`, `ac-3`, `ec-3`) and `MediaSource.isTypeSupported`
says what plays; another codec in a later init segment goes through
`SourceBuffer.changeType`. Each media segment is appended at the
`timestampOffset` the timeline above gives it, the appends queued while a
buffer is busy; what ended `behind` before the position is removed, and a
full buffer (`QuotaExceededError`) drops what's behind and tries again.
What the buffers hold is told back after each append and as the `<video>`
plays, and the asking above goes by it. The `<video>`'s `waiting` is
`Buffering`. `end()` is `endOfStream()` once everything is appended. No
`SourceBuffer` takes MPEG-TS or packed audio, so their segments go in
remuxed (above), the codecs named from the init segment made of them
(MP3 as `mp4a.6B` or `mp4a.69`); that needs the `video` feature on the web
too (it brings `oxideav-mpegts`), and without it `ts_segment` is
`VideoError::Unsupported`. A video segment whose sound the browser
refuses (AC-3 where it has no decoder for it) has its picture fed alone,
and that sound is left out of the segments after it. MPEG-2 has no name
a browser takes.

Not yet:

- **More of MPEG-TS.** An ADTS frame of several raw data blocks without
  a CRC is left out (nothing but its whole syntax says where its blocks
  start), as is one whose channels a program config element gives that
  isn't its first element (with no element before it to go by). MPEG
  audio Layer I and II, DTS, LPCM and AAC in LATM aren't taken. A PES
  packet is taken for one access unit (as HLS's segmenters write them).
  Timed ID3 metadata is left out (in the transport stream, and an ID3 tag
  amid packed audio's frames), and captions in the picture's SEI aren't
  shown. E-AC-3's dependent substreams' channel locations come from their
  channel maps as the specification says them (in the `dec3`, and where
  the decoded channels stand), but no clip here has one: ffmpeg's encoder
  writes none, so only made-up headers test them.
  A stream whose 33-bit clock wraps (after 26.5 hours) goes on where `at`
  says, as a discontinuity the app didn't mark.
- **Demuxed packets fed directly**, with their codec parameters, for an
  app that demuxes itself: it would expose oxideav's types, which the API
  doesn't.
- **HLS itself.** Reading a playlist (OxideAV/oxideav-workspace#11) is
  the app's: Stipple takes the segments.
- **Encrypted segments** (CENC: `encv`, `enca`).
- **A decoder held across renditions of one codec.** Each init segment
  opens a decoder of its own where its segments begin, even one with the
  same parameters.

`examples/videostream` is such a client, with a server in memory: a
clip's two renditions and its sound cut into segments (as a CDN serves
them), played 30 times over as one 30 s stream (each pass a
discontinuity), fetched by a thread of the app's after a network delay as
the video asks, a quality switch and a slow network at a tick. Natively the
MPEG-2 renditions and PCM sound; in the browser (on the site) H.264 and AV1
renditions and AAC sound through Media Source Extensions. With `--ts`
(natively) the renditions are MPEG-TS segments, as a playlist without
`EXT-X-MAP` has them: the MPEG-2 clips with their AAC in them, fed with
`ts_segment` and no init segment.

## Subtitles

```rust,no_run
use stipple::prelude::*;
use stipple::video::{SubtitleLook, Subtitles, Video, VideoOptions, VideoView};

struct State {
    video: Video,
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let video = state.video.clone();
    column(vec![
        VideoView::new(&state.video)
            .subtitle_look(SubtitleLook::new().size(0.06))
            .view(cx),
        button(cx, "Subtitles off").on_tap(cx, move |_| video.set_subtitles(None)),
    ])
}

let video = Video::open_file("clip.mp4", VideoOptions::new().autoplay(true)).unwrap();
let srt = std::fs::read("clip.en.srt").unwrap();
video.set_subtitles(Some(Subtitles::parse(&srt).unwrap()));
let app = App::new(State { video }, view);
```

- `Subtitles::parse(bytes)` reads an ASS or SSA file (one that starts
  `[Script Info]`), a WebVTT file (one that starts `WEBVTT`) or else an
  SRT one; `parse_ass`, `parse_srt` and `parse_webvtt` read one format.
  UTF-8 with or without a byte order mark, UTF-16 with one, lines ending
  in LF, CRLF or CR. It needs the **`subtitles` feature**, which `video`
  turns on (on the web, where video plays without `video`, add
  `subtitles` alone); without it, `SubtitleError::Unsupported`.
- A `Cue` is its `start` and `end` (the end not shown), its `text` without
  markup (lines separated by `\n`), its `spans` (byte ranges of the text,
  each a `SpanStyle`) and its `placement`. The tags come through as spans:
  `<b>`, `<i>`, `<u>`, SRT's `<s>` and `<font color>`, WebVTT's
  `<c.yellow>` and the other color classes (and `bg_` backgrounds);
  WebVTT's `<v>`, `<lang>` and `<ruby>` keep their text, entities are
  decoded. WebVTT's `line` (a percentage or a line number), `position`,
  `size` and `align` cue settings are the `CuePlacement`, as is SRT's
  `{\an8}` (and the other ASS `\an` positions; other ASS override blocks
  are left out). Not read: WebVTT's `STYLE` and `REGION` blocks, its
  `vertical` text and the alignment suffixes of `line` and `position`.
- An ASS or SSA file (Advanced SubStation Alpha, and SubStation Alpha v4
  before it) is read as plain cues: its `[Events]`' `Dialogue` lines,
  their columns as its `Format` line orders them (`Comment` lines left
  out), in order of their start. oxideav-ass's script reader splits the
  file (its renderer isn't built); Stipple reads each line's text:
  - its style's bold, italic, underline, strikeout and primary color are
    spans (`&HAABBGGRR`, or SSA's decimal numbers; alpha 00 is opaque;
    opaque white, every script's usual color, is left to the
    `SubtitleLook`'s), and so are the overrides `\b` (`\b1`, `\b0` or a
    weight), `\i`, `\u`, `\s`, `\c` and `\1c` (`&HBBGGRR&`), each
    back to the style's when left empty; `\r` goes back to the line's
    style, `\rName` to the style `Name`;
  - its style's `Alignment`, or the line's first `\an` (or SSA's `\a`),
    is the placement: as a numeric keypad's keys sit (SSA's
    `[V4 Styles]`: 1 to 3, plus 4 at the top, plus 8 in the middle), the
    bottom, the middle or the top line, aligned left, centred or right,
    as SRT's `{\an8}` is;
  - `\N` breaks the line (`\n` too in a script whose `WrapStyle` is 2, a
    space otherwise), `\h` is a no-break space, a comment in braces is
    left out, and so are drawings (`\p1` and up, until `\p0`): a line
    that's only a drawing gives no cue;
  - a line typeset onto the picture gives none either: placed with
    `\pos` or `\move`, turned (`\frz`, `\fr`, `\frx` or `\fry` other
    than 0, in a `\t` too, or its style's `Angle`), or moved by its
    `Effect` (`Banner`, `Scroll up`, `Scroll down`). A cue can't be drawn
    where it goes, and at the bottom a sign's translation would cover the
    line being spoken. `Subtitles::parse_ass_with(bytes,
    AssOptions::new().keep_typeset(true))` keeps them as plain cues,
    placed by their style. A `\org` alone only moves the centre of a
    turn, so it doesn't make a line typeset.

  Not read: fonts and sizes, outlines and shadows, fades, karaoke,
  transparency overrides (`\alpha`, `\1a`), the margins, the script's
  `PlayResX` and `PlayResY`, and the `[Fonts]` it embeds.
- `Subtitles::from_cues` makes them from the app's own `Cue`s (in any
  order); `cues()` lists them, `active_at(t)` gives those showing at `t`.
  A stream's subtitles (HLS's WebVTT segments) are the app's to fetch and
  parse: join the segments' cues with `from_cues` and set the result again.
- `Video::set_subtitles(Some(subs))` shows them over every view of the
  video, `set_subtitles(None)` turns them off; `subtitles()` is what's
  shown and `active_cues()` the cues showing at the position, for an app
  that draws them itself.

**Drawing.** Each `video_view` draws the cues active at the frame it
shows (at the position a stream's seek is waiting at), in the same paint
as the frame, so they follow a pause, a seek and the playback rate, and a
frame and its cue are on screen together. They're drawn by Stipple's text
stack (shaping, bidi, font fallbacks), over the picture: the area the frame
fills in the view, its letterboxing left out (the whole view before the
first frame). The default `SubtitleLook`: white text on a translucent
black box behind each line, a twentieth of the picture's height (at least
10 logical pixels), wrapping within 80 % of its width, centred, the
bottom cue a twentieth of its height above its bottom edge and the cues
showing together stacked up from there in order of their start. A cue's
placement moves it: `line` down the picture (a percentage, or a line
number from the top or, negative, from the bottom), `position` and `size`
across, `align` its lines within its box (start and end following each
line's direction). Overlapping placed cues aren't moved apart.
`VideoView::new(&video).subtitle_look(look).view(cx)` draws them in
another look: its font, size, text color, box (or none), an outline (or
none), wrap width and margin; `video_view(cx, &video)` is
`VideoView::new(&video).view(cx)`. A span's own color or background wins
over the look's.

**Screen readers.** The cues showing are in the accessibility tree as an
alert, a node over the view named by their text (the cues on lines of
their own), which platforms announce as a polite live region each time
its text changes (see [accessibility.md](accessibility.md#toasts)). The
view's paint notices when the cues it draws aren't those the tree was
built with and asks the app for a rebuild once, which builds the tree
again; with no cue showing there's no node.

**A video file's own tracks.** `Video::subtitle_tracks()` lists the text
subtitle tracks in the video's file (a `SubtitleTrack`: its `codec`, its
`language` and its `name` where the file gives them, and whether it can
be `typeset`), and `Video::set_subtitle_track(Some(i))` shows one
(`None`: none), in place of subtitles set otherwise; `subtitle_track()`
is the one shown.

| Container | Track | Read as |
|---|---|---|
| MP4 | `tx3g` (3GPP timed text, QuickTime's `text`): `"mov_text"` | the text (UTF-8, or UTF-16), its `styl` box's bold, italic and underline |
| MP4 | `wvtt` (WebVTT in ISO BMFF): `"webvtt"` | each `vttc`'s `payl` and `sttg`, as a WebVTT cue |
| Matroska | `S_TEXT/UTF8`: `"subrip"` | an SRT cue's text, its tags |
| Matroska | `S_TEXT/WEBVTT`: `"webvtt"` | a WebVTT cue's text (its settings, in block additions, aren't read) |
| Matroska | `S_TEXT/ASS`, `S_TEXT/SSA`: `"ass"`, `"ssa"` | with the `ass` feature, typeset over the picture (see [below](#ass-typeset-over-the-picture)); else, or with `set_typeset_tracks(false)`, each block's event as `parse_ass` reads a line, in the styles of the track's `CodecPrivate` (its script header), lines typeset onto the picture left out |

oxideav-mp4 0.1 and oxideav-mkv 0.0.12 list these tracks (their
language from MP4's `mdhd` and Matroska's `Language` or
`LanguageBCP47`, Matroska's track name) and their samples; bitmap tracks
(PGS, VobSub, DVB) aren't listed. The first `subtitle_tracks()` call
opens the file's header again on the calling thread (as `open_file` did)
and the list is kept. A chosen track is read on a thread of its own and
its cues shown as they come: an MP4's samples are read where its sample
table says, at once; a Matroska file's blocks are spread through its
clusters, so it's read from the start, through the picture and the sound
(oxideav-mkv 0.0.12 reads every block: a large file takes as long as
reading it from the disk), the cues shown every quarter of a second. A
track read whole is kept, and shows at once when chosen again. The edit
list of an MP4 isn't applied to its subtitle track's times. None of this
for a stream (its subtitles are the app's, above) or on the web.

**On the web** the cues are drawn the same way, by the same code: the
browser plays the file in a hidden `<video>` whose pictures the renderer
draws into the page's canvas, so a `<track>` the browser rendered would
show nowhere, and the cues would be out of the app's tree for screen
readers. A video file's own tracks aren't listed there (`subtitle_tracks()`
is empty): parse the file's subtitles in the app and `set_subtitles`.

`src/video/subtitles/tests.rs` checks SRT (a byte order mark, CRLF, `<i>`,
`<b>`, `<u>`, `<font color>`, a line break, `{\an8}`, two cues
overlapping, and the same file in UTF-16) and WebVTT (a header, a `NOTE`,
a cue identifier, `<v>`, `<c.yellow>`, `&amp;`, two lines, the `line`,
`position`, `size` and `align` settings, overlapping cues, CRLF with a
byte order mark, `align` left out), what isn't subtitles refused, the
cues showing at times around their starts and ends (a long cue over short
ones, given out of order), the cue bodies a file's tracks carry (an MP4
`tx3g` sample with style records over a two-byte character, Matroska's
SRT and WebVTT with settings), and the MPEG-2 clip in
a `video_view` drawn in software at 320×240: a cue showing changes pixels
in its lower third and none in its upper half, another look draws
otherwise, the alert is named by the cue, and with the subtitles off the
frame is the bare picture again with no alert; the paint asks for a
rebuild once per change of the cues showing. `ass_tests.rs` beside it
checks ASS and SSA with small scripts: styles' italic, bold, underline,
strikeout, colors (one half transparent) and alignments 1, 4, 5, 7 to 9,
a style the script doesn't have, each override (`\b` with a weight, `\c`
and `\1c`, an empty one back to the style's, tags that start like them),
`\r` and `\rName`, `\an` and `\a` (the first one winning), `\N`, `\n`,
`\h`, a comment in braces, drawings and `Comment` lines left out, time
order, a `Format` line in another order, UTF-16 both ways, a byte order
mark and CRLF, typeset lines left out and kept, SSA v4 (decimal colors,
legacy alignment, `Marked`), and Matroska blocks in the styles of a
`CodecPrivate` (and with none). `bars-mpeg2-ass.mkv`, the MPEG-2 clip
with an ASS track (see the typeset tests below), lists its track and
reads it as cues: the line of dialogue, its two signs placed with `\pos`
left out (with the `ass` feature, after `set_typeset_tracks(false)`).
They run with the rest of `video::` (`cargo test --features video
video::`); not run yet when this was written.

### ASS, typeset over the picture

Read as cues, an ASS script loses what it's mostly used for beyond
dialogue: signs set onto the picture, in the script's own fonts. With the
**`ass` feature** (which turns on `subtitles`) a script can be drawn as
it's written instead:

```rust,no_run
use stipple::video::{AssSubtitles, Video, VideoOptions};

let video = Video::open_file("episode.mkv", VideoOptions::new().autoplay(true)).unwrap();
let script = AssSubtitles::parse(&std::fs::read("episode.en.ass").unwrap())
    .unwrap()
    .font(std::fs::read("Roboto-Medium.ttf").unwrap())
    .font(std::fs::read("arial.ttf").unwrap());
video.set_ass_subtitles(Some(script));
```

- `AssSubtitles::parse(bytes)` reads the script (UTF-8 with or without a
  byte order mark, UTF-16 with one): its `Dialogue` events, its styles,
  and its `[Script Info]`'s `PlayResX` and `PlayResY` (384×288 when it
  gives neither, the other derived when it gives one, as VSFilter and
  libass do), `WrapStyle` and `ScaledBorderAndShadow` (`yes` when it's
  missing). Bytes without a `[Script Info]` or `[Events]` section are
  `SubtitleError::Invalid`. `len()` counts its events.
- `.font(bytes)` gives it a font file (TrueType or OpenType, or a
  collection), as a streaming service sends a script's fonts beside it;
  give a family's bold or italic as files of their own. A file that isn't
  a font is left out.
- `Video::set_ass_subtitles(Some(script))` shows it over every view of
  the video, `None` none; `ass_subtitles()` is the one shown. **A video
  shows one kind of subtitles at a time**: `set_ass_subtitles` lets go of
  cues set with `set_subtitles` and of a track chosen with
  `set_subtitle_track`, and each of those lets go of a script (`None`
  included: `set_subtitles(None)` turns every kind off).

**Where and how.** Each view lays out the events showing at the frame it
shows (as cues, so they follow a pause, a seek and the playback rate) in
the script's `PlayResX` × `PlayResY`, stretched over the picture's box
(the frame's area, its letterboxing left out), and draws each into an
image at the screen's device pixels, so text is as sharp as any other.
An event is placed by its style's alignment (as a numeric keypad's keys
sit) and margins, or by the event's own margins, `\an` or `\a`, `\pos` or
`\move`; its lines wrap within the margins as `WrapStyle` or `\q` says
(smart, the top or the bottom line wider, at the end of the line, or
only at `\N`), and broken where Stipple breaks text (UAX #14). Its text is
drawn by Stipple's text stack (shaping, bidi, fallbacks) in its style's
font, size (a font's ascent and descent together, as ASS measures it),
colors and transparency, bold, italic, underline and strikeout, scale,
spacing, angle, border (or `BorderStyle` 3's box) and shadow, as the
override tags change them along the line: `\fn`, `\fs`, `\b`, `\i`,
`\u`, `\s`, `\c` and `\1c` to `\4c`, `\alpha` and `\1a` to `\4a`,
`\bord`, `\xbord`, `\ybord`, `\shad`, `\xshad`, `\yshad`, `\fscx`,
`\fscy`, `\fsp` and `\r`. It's turned and sheared about its alignment
point or `\org` (`\frz`, `\frx`, `\fry`, `\fax`, `\fay`), faded (`\fad`,
`\fade`), animated (`\t`, with its acceleration), sung (`\k`, `\K`,
`\kf`, `\ko`), clipped (`\clip` and `\iclip`, a rectangle or a drawing)
and blurred (`\blur`, `\be`: the border and shadow when there's a border,
the text when there's none). Drawings (`\p`) are filled, bordered and
shadowed like text. The tags are read and sampled at the frame by
oxideav-ass's reader and animation model, a run's tags starting from its
style's values, so a `\t` ramps from the style's color, size or border.
Events are drawn by their layer, then in the file's order; lines that
aren't placed (no `\pos` or `\move`) and would cover one showing before
them on their layer are moved up past it (down, at the top).

**Fonts** are looked for in this order: the files given with `.font`,
by any of their names (family, full or PostScript name, in any language
the file has them in, case aside); then the system's family of that name
(`Font::from_family`, see [fonts.md](fonts.md): on Linux, fontconfig's
substitutes, Liberation Sans for Arial); then the default font. Each is
found once per script, weight and slant, and keeps the system's
fallbacks for the characters it lacks. The first look-up of a system
family may read the system's font list, as any text's first draw does.

**Drawn again only when it changes.** An event's image is kept while it
shows: one without animation (no fade, move, `\t` or karaoke) is drawn
once, and one with is drawn again only when its tags sampled at the frame
differ from the last time (a fade's middle, or a syllable not yet reached,
draws nothing new). A kept image is the same `Pixmap`, so a GPU renderer
uploads it once; each is as small as what its event covers. The images
are kept per picture size; a view's paint draws them over the frame, no
repaint of its own needed: the frames wake the view, and the overlay is
timed by them.

**Screen readers** hear the events' text as they hear cues (an alert
named by the text showing): an event's lines joined by spaces, a
drawing's commands left out, and the same text twice (a sign drawn in
layers) once.

**Approximated, or not done.** `\frx` and `\fry` foreshorten the text
rather than turn it in perspective. `\blur` and `\be` apply to the whole
event (the strongest of its runs'). A line's first `\pos` or `\move`,
`\an` or `\a`, `\org` and `\fad` or `\fade` count, as in libass. Lines are
moved apart by the events showing together at the frame (libass
also keeps where earlier frames put them). The script's aspect is
stretched to the picture's, as VSFilter does. Not done: `Effect`
(`Banner`, `Scroll up`, `Scroll down`), vertical fonts (an `@` name is
drawn horizontally), `\fe`, `\kt`, and the `[Fonts]` a script embeds.

**A Matroska file's ASS track.** With the `ass` feature a Matroska
file's `S_TEXT/ASS` or `S_TEXT/SSA` track is typeset the same way when
it's chosen:

```rust,no_run
use stipple::video::{Video, VideoOptions};

let video = Video::open_file("episode.mkv", VideoOptions::new().autoplay(true)).unwrap();
// The English track, typeset in the fonts attached to the file.
let english = video
    .subtitle_tracks()
    .iter()
    .position(|t| t.language.as_deref() == Some("eng"));
video.set_subtitle_track(english).unwrap();
// A font the script names that the file doesn't carry, given by the app.
video.set_subtitle_fonts([std::fs::read("arial.ttf").unwrap()]);
```

- `subtitle_tracks()` says which tracks can be typeset
  (`SubtitleTrack::typeset`: an ASS or SSA track, with the `ass`
  feature). `set_subtitle_track(Some(i))` typesets one by default;
  `Video::set_typeset_tracks(false)` reads such tracks as cues instead
  (as above, in their header's styles, the lines placed on the picture
  left out), `true` typesets them again, and a track shown is chosen again
  the other way at once; `typesets_tracks()` is the setting. Without the
  `ass` feature the tracks are read as cues, as before.
- The script is the track's `CodecPrivate` (its header: `[Script Info]`
  and the styles, as `AssSubtitles::parse` reads them; the defaults where
  there's none) and its blocks: each block (`ReadOrder, Layer, Style,
  Name, MarginL, MarginR, MarginV, Effect, Text`) is an event from the
  block's time to its end (its duration, else the next block's start, 5
  seconds at most), drawn in the order of its `ReadOrder` among those of
  its layer. The blocks are read on the subtitles' thread, from the start
  of the file as for cues (a Matroska file's blocks are spread through
  its clusters, and a seek doesn't move where they're read), and the
  events read are shown every quarter of a second: each time a script of
  its own, made on that thread, which shares the events of the one before.
  The views' images are kept by event, so those drawn before are drawn
  again only where they change (an event read later moves a line it
  would cover), and a view's paint waits only for the script to be
  swapped. A track read whole is kept, and shows at once when chosen
  again.
- `ass_subtitles()` is the track's script while it's shown, as far as
  it's read (none until its reading starts: its header first, then its
  events as they come); `subtitles()` is `None` then (no cues), and
  `subtitle_track()` is the track. `set_subtitles`, `set_ass_subtitles`,
  `set_subtitle_track` and the last handle's drop stop its reading, as
  they do a track read as cues.
- **Its fonts**, in this order: the files attached to the Matroska file
  that are fonts, by their MIME type (`application/x-truetype-font`,
  `application/x-font-ttf`, `application/vnd.ms-opentype`,
  `application/font-sfnt`, `font/ttf`, `font/otf`, `font/sfnt`,
  `font/collection`) or else their name's extension (`.ttf`, `.otf`,
  `.ttc`), every one of them, as players take them (not only those a
  track's `AttachmentLink` names; those over 64 MB left out); then those
  the app gives with `Video::set_subtitle_fonts` (in place of those given
  before; a track shown is drawn in them from the next frame); then the
  system's family of the name, then the default font, as for a script
  given with `set_ass_subtitles`. The attachments are read once per file,
  by the first of its tracks typeset, on its reading thread
  (oxideav-mkv 0.0.12's `MkvDemuxer::attachments` and
  `attachment_data`); a file whose tracks are read as cues never reads
  them.
- Screen readers hear its events' text as they hear any script's.

**Not oxideav-ass's renderer.** Its `AnimatedRenderedDecoder` draws one
cue at a time into a canvas of a size it's given, in the script's
coordinates, with one face for every line; drawing at the screen's pixels
would mean rewriting every coordinate of every tag. The `ass` feature
builds oxideav-ass without it (`default-features = false`, as
`subtitles` does). With oxideav-ass, oxideav-subtitle's text renderer is
built too (oxideav-ass asks for oxideav-subtitle's default features),
and with it a second oxideav-scribe: oxideav-subtitle asks for
`>=0.1.10, <0.3`, which resolves to 0.2, beside Stipple's 0.1.

**On the web** it's the same: the view and the typesetting are Stipple's.
Only the system's fonts are missing there (none on the web): give the
script's fonts with `.font`, else the page's default font draws it.

`src/video/typeset/tests.rs` checks a script read (time order, an end
not shown, a `Comment` left out, the default resolution, UTF-16, an SRT
file refused, ASS times), and, in a font built for the tests whose
glyph is a square of known size, pixel by pixel: an event where `\pos`
puts it, the same scaled from a `PlayRes` half the picture's, a `\move`
at its start and halfway, a `\fad`'s opacity at its start, halfway in, in
its middle and halfway out, a border and a shadow in their colors, `\frz`
turning counterclockwise about its alignment point, and two lines moved
apart and back; that a static event, and a faded one between its fades,
aren't drawn again and a moving one is; the font order (given, case
aside, then the system's, then the default); the text for screen readers;
and the MPEG-2 clip in a `video_view` with a script as large as its
frame: a square drawn in the picture's top left, the alert named by it,
cues replacing the script and the script replacing cues. For Matroska
tracks: a block read as an event in the styles of a `CodecPrivate`
(its `ReadOrder`, layer, style, margins and text with its commas; one
without a `ReadOrder`, with a style the header hasn't, too few fields,
or no time; no `CodecPrivate`); blocks read later, one starting before
those read already, drawn while the images of those drawn before are
kept (the same `Pixmap`s) and each where its `\pos` puts it; a track's
script shown as its reader grows it, the views' images kept, a reader
not the track's or stopped refused, and a track read whole shown at once
when chosen again; attachments told to be fonts by their MIME types and
extensions; and the file's fonts before the app's, read once. A clip,
`bars-mpeg2-ass.mkv` (the MPEG-2 clip with an ASS track of two signs and
a line of dialogue, and the tests' font attached as "Typeset Clip"; how
it was made is in the tests), is listed with its track typeset, read
whole on its thread, its header, styles and attached font found, its
signs drawn in that font where their `\pos` puts them at 0.25 and 0.75 s,
their text given to screen readers and shown by a `video_view`, the
app's fonts put after the file's, and read as cues (the dialogue alone)
and typeset again with `set_typeset_tracks`; with the `video` feature
alone, `src/video/subtitles/tests.rs` reads it as cues. They run on CI
(`cargo test --lib --features video,ass video::typeset`, on trial); not
run yet when this was written. No real script or font of a release has
been drawn yet.

## What plays where

| | Containers | Codecs | Decoder | Frames |
|---|---|---|---|---|
| macOS, iOS | MP4, Matroska | H.264, HEVC; AV1 where the media engine has it (Apple's M3, A17 Pro and later); VP9 through the system's decoder (macOS 11, iOS 26.2) | VideoToolbox (the media engine) | `IOSurface`-backed NV12 `CVPixelBuffer`s (a stream of more than 8 bits at 10: `x420`/`xf20`, P010's layout): drawn by Metal without a copy, locked and converted by the software renderer |
| Linux | MP4, Matroska | H.264, HEVC (Main, Main 10), AV1 (profile 0, 8 and 10 bits), VP9 (profiles 0 and 2: 4:2:0, 8 and 10 bits) | VA-API (the GPU), through `oxideav-vaapi` | read back from the surface once (NV12, or P010) into a `YuvImage`: its planes uploaded and converted in the GPU renderer's shader, converted once by the software renderer |
| Windows | MP4, Matroska | H.264, HEVC (where the HEVC Video Extensions are installed; Main 10 too), VP9 (the system's VP9 decoder), AV1 (where the AV1 Video Extension is installed) | Media Foundation: the system's decoder, on the GPU (DXVA) where there's a hardware Direct3D 11 device, else in software | NV12; a stream of more than 8 bits P010, where the decoder offers it. While Direct3D 11 draws (and, for P010, samples it): a shared texture of that format (copied on the GPU from DXVA's, or uploaded once from the software decoder's memory) sampled through two plane views (`R8`/`R8G8`, P010's `R16`/`R16G16` at 10 bits); else read once into an NV12 or P010 `YuvImage`, its planes uploaded and converted in the shader |
| Android | MP4, Matroska | H.264, HEVC, AV1, VP9, as the device has them | `MediaCodec`: the device's decoder (the emulator's is software) | while the GPU renderer imports YUV buffers: the `AImageReader`'s `AHardwareBuffer` (a picture smaller than its buffer as its crop), sampled by GLES as an external texture (Vulkan through a sampler YCbCr conversion); else its planes copied once into a `YuvImage` (I420 where they're planar, NV12 where Cb and Cr are interleaved), uploaded and converted in the shader. A stream of more than 8 bits is asked for P010 (`COLOR_FormatYUVP010`): copied once from the decoder's own buffers into a P010 `YuvImage`, or, an SDR one while the renderer imports P010 buffers, a `YCBCR_P010` reader's `AHardwareBuffer` (Android 12) |
| all of the above | MP4 (fragmented too), Matroska | MPEG-1/2; with their features H.264 (`h264`), HEVC (`hevc`), AV1 (`av1`), VP9 (`vp9`) | oxideav (software, pure Rust), where the platform's decoder is missing, can't be opened or refuses the stream (at the start, or partway: [below](#software-decoding)), and for everything with `hardware(false)` | 8- and 10-bit 4:2:0 in BT.601, BT.709 or BT.2020: the decoder's planes, moved into a `YuvImage` (not copied), uploaded and converted in the GPU renderer's shader; anything else (4:2:2, 4:4:4, 12 bits, gray, SMPTE 240M, FCC, GBR) RGBA pixels converted on the player's thread (an HDR one tone mapped as the renderers do), uploaded |
| Web | what the browser plays | what the browser plays | the browser, in a `<video>` | the `<video>` itself: imported each frame by WebGPU (`importExternalTexture`), handed to WebGL2's `texImage2D`, drawn into a 2D canvas and read back by the software renderer |

Natively everything needs the **`video` feature**: oxideav's MP4 and
Matroska demuxers (`oxideav-mp4`, `oxideav-mkv`), its pure-Rust MPEG-1/2
decoder (`oxideav-mpeg12video`) and, on Linux, its VA-API bridge
(`oxideav-vaapi`: its H.264, HEVC, AV1 and VP9 front ends and the run-time
libva loader). VideoToolbox, Media Foundation (`mfplat.dll`, `d3d11.dll`) and
`MediaCodec` (`libmediandk.so`) are reached directly, loaded at run time
like the camera's AVFoundation and Camera2. Without the feature,
`Video::open` says `Unsupported` everywhere but the web, which needs
nothing.

### Software decoding

The **`h264`**, **`hevc`**, **`av1`** and **`vp9`** features (each implies
`video`) add oxideav's pure-Rust decoders for those codecs: `oxideav-h264`
(every profile from Baseline to High 4:4:4, 8 to 14 bits), `oxideav-h265`
(Main, Main 10 and the range extensions), `oxideav-av1` (its decoder half:
8, 10 and 12 bits, film grain) and `oxideav-vp9` (every profile, 8 to 12
bits, 4:2:0 to 4:4:4: superframes with hidden alternate references,
frames shown again, reference scaling, tiles on threads; byte-exact on its
own corpus of libvpx streams). They are features of their own because
each is a large crate to compile; an app that only needs what the
platforms decode in hardware leaves them out. With one:

```sh
cargo add stipple --features video,h264,hevc,av1,vp9
```

- `make_decoder` tries the platform's decoder first (with
  `VideoOptions::hardware`, the default) and takes the software one when
  there's none for the codec (AV1 on a Mac without it in its media engine,
  on a Windows without the AV1 Video Extension, on a device without an
  `av01` decoder; VP9 on an older macOS or iOS; anything on a Linux
  machine without VA-API, in a VM, in a static fullrust build), when it
  can't be opened (no device, a busy driver) or when it refuses the
  stream's profile at the start. `hardware(false)` goes straight to
  software. Without the feature, such a stream is `VideoError::Unsupported`,
  saying which feature would play it. `Video::decoder()` says
  `"software"`.
- A platform decoder that takes the stream and **refuses it partway** (a
  profile, a size change or a feature it turns out not to do, a device
  lost, a failing seek) hands it over to the software decoder, where the
  feature is there: the player keeps the packets of the last two groups
  of pictures (up to 64 MB; past that the older group goes, then the last
  one until the next sync sample, a failure meanwhile failing the video),
  and when the platform's decoder fails on a packet, at the end or at a
  seek, opens the software decoder, feeds it those packets again and
  plays on. It feeds them from the last sync sample, or from the one
  before where no frame of the last group has come out yet: the platform's
  decoder may still have held the end of the group before (a B-frame
  decoder's last reference frame, given once the next one comes). Frames
  the platform's decoder gave already aren't shown twice.
  `Video::decoder()` says `"software"` from the next frame shown, and the
  reason is written to stderr, as a failure's is. To refuse, the platform
  decoders that skip what they can't decode (as players skip bad data)
  say so where a software decoder would take over: VideoToolbox after
  eight packets in a row that don't decode, or a session that has
  malfunctioned or isn't available now (an iOS app in the background);
  Media Foundation after eight packets in a row it won't take; VA-API at
  a picture the bridge can't decode (H.264 field coding, a VP9 frame at a
  size of its own). `MediaCodec` says its failures as they come. Without
  the software decoder, they skip as before, and a failure fails the
  video.
- Each decoder gets a thread budget (`ExecutionContext`) of the machine's
  cores, at most 8: H.264 decodes several frames at once, HEVC and AV1
  split a picture across threads. One thread isn't enough for 1080p AV1:
  oxideav's own CLI, on a 64-thread x86-64 machine (not measured here),
  decoded 1080p AV1 at 26 frames a second on one thread and 113 on all,
  1080p HEVC at 45 and 177. The CI job under [Checking it](#checking-it)
  prints how fast its runner goes.
- Frames come out in presentation order with their packet's time, and the
  decoder describes them (`Decoder::output_params`): the visible size, the
  layout and the color signal, where a new sequence changes them. A frame
  in 8- or 10-bit 4:2:0 (planar or NV12) whose matrix is BT.601, BT.709 or
  BT.2020 is handed over as its planes: the decoder's buffers are moved
  into a `YuvImage` (`ExternalImage::yuv_image` on the frame) with the
  stream's matrix and range, transfer and primaries, nothing copied or
  converted on the player's thread. The GPU renderers upload the planes
  (packed on the way where the decoder pads its rows; 10-bit samples as
  half floats holding their codes, at full precision) and convert them in
  their YUV shaders, a PQ or HLG stream tone mapped ([HDR](#hdr)); the
  software renderer converts each frame once (the same matrix, in 16.16
  fixed point at the samples' depth, and the same tone mapping through
  tables). Any other frame
  (4:2:2, 4:4:4, 12 bits, gray, FCC's or SMPTE 240M's matrix, G, B, R) is
  converted to RGBA on the player's thread (fixed point, a row at a time:
  the plane layouts above directly, anything else through oxideav's pixel
  conversion) and handed over as pixels, which the renderers upload. An
  HDR or wide-gamut one of those layouts, in BT.601's, BT.709's or
  BT.2020's matrix, is converted at its full depth and through the same
  tone mapping as the software renderer gives a `YuvImage`, so it looks
  as the 4:2:0 frames do.

Not yet:

- **The handover, seen on a platform's decoder.** It is tested with a
  stand-in that decodes in software and refuses the stream after a given
  number of frames (every point of the MPEG-2 clip, a seek after it, the
  player playing on to the end); no real VideoToolbox, Media Foundation,
  VA-API or `MediaCodec` decoder has been seen refusing a stream partway,
  and the runs of eight that make VideoToolbox and Media Foundation say so
  are a guess, not a measure.
- **AV1 and VP9 on the platforms' decoders, run.** VideoToolbox (AV1 from
  the `av1C` record, VP9 from the `vpcC` one, made from the track where
  Matroska has none), Media Foundation (`MFVideoFormat_AV1`,
  `MFVideoFormat_VP90`), `MediaCodec` (`video/av01` with its `av1C` as
  `csd-0`, `video/x-vnd.on2.vp9`) and VA-API's VP9 are wired as H.264's
  are, and go to software where they can't be opened, but they have been
  compile-checked only: CI's Macs (M1) have no AV1 in their media engine,
  its Windows has neither extension, its Linux no VA-API, and the tests
  that open AV1 and VP9 with `hardware` on only check which decoder took
  them. VideoToolbox gets VP9's superframes whole, as Safari's WebM
  playback gives them. VVC doesn't play at all.
- **VA-API's HEVC and AV1, run.** Their front ends are wired as H.264's
  is, and fall back to software where the driver refuses the stream, but
  they have been compile-checked only (CI's runners have no VA-API).
- **HDR, everywhere.** PQ and HLG are tone mapped ([HDR](#hdr)) where a
  frame is a `YuvImage`, an NV12 or P010 image the renderers convert, or
  a software decoder's frame converted on the player's thread, but: an
  `AHardwareBuffer` (`MediaCodec` while GLES or Vulkan import YUV
  buffers) is converted by the driver as SDR, so an HDR stream's frames
  are copied into a `YuvImage` instead. Media Foundation's and
  `MediaCodec`'s 10-bit output (P010, [below](#media-foundation-and-mediacodec))
  has been compile-checked only: the only 10-bit clip committed is HEVC
  Main 10, which CI's Windows (no HEVC Video Extensions) and the
  emulator's HEVC decoder (8-bit only) don't decode, and no DXVA device,
  phone decoder or P010 `AHardwareBuffer` import has run it. A decoder
  that won't give P010 there still gives 8 bits, tone mapped from those.
  A stream's peak
  (MaxCLL, the mastering display's) is read from the SEI messages, AV1's
  metadata OBUs and the containers' boxes as far as [HDR](#hdr) says, not
  from a VP9 stream's own bitstream (it has none) nor an MPEG-TS stream's
  descriptors; a stream that changes its light levels partway is taken at
  its key frames, pictures already decoded keep theirs. Dolby Vision's
  and HDR10+'s dynamic metadata aren't read. A GLES 2 context (no
  half-float textures) draws 10-bit planes narrowed to 8 bits.
  VideoToolbox's 10-bit surfaces have been compile-checked only (CI's
  Macs decode the clips in their tests at 8 bits), and none of it has been
  seen on a real HDR stream yet (the tests are made-up pictures and a
  64×48 clip).
- **HDR output elsewhere, and seen.** [HDR output](#hdr-output) is
  Metal's (macOS, and iOS 16 and later), Direct3D 11's (Windows),
  Vulkan's and OpenGL ES's on Android, and WebGPU's in a browser, and it
  hasn't been seen on an HDR display: CI has none, so the tests hold the
  tone curve at a headroom, the option's way to the renderer, an extended
  Metal frame's layer and the values in it, a Direct3D 11 frame decoded
  into scRGB on WARP off screen, the headroom worked out from made-up
  DXGI output descriptions, and elsewhere the choices (the display's
  headroom by Android release, the swapchain format and the EGL
  extensions, what the page says of the canvas) as plain functions;
  Android's and the web's output sides are compile-checked only. Whether
  Android's compositor shows a `NativeActivity` window's extended-range
  buffer past SDR white, and raises the display's HDR/SDR ratio for it,
  takes an HDR phone to see. Elsewhere a window that asks gets SDR
  frames, as before: its backend reports an SDR display
  (`Window::headroom`), and every executor's YUV shader already takes a
  headroom (1 there). Wayland would take the color-management protocol
  (`wp_color_manager_v1`, with its parametric image descriptions): the
  window's surface given a description in sRGB's primaries with the
  extended sRGB transfer (`ext_srgb`, the frame's encoded values as they
  are) or extended linear (`ext_linear`, decoded at the end as Vulkan
  does for a linear swapchain), its reference luminance SDR white
  (`wp_color_management_surface_v1.set_image_description`), the frames
  handed over as half-float `dma-buf`s (`DRM_FORMAT_ABGR16161616F`, where
  the compositor's `linux-dmabuf` feedback offers it, which both
  renderers' exports would have to make), and the headroom read from the
  surface's preferred description (`wp_color_management_surface_feedback_v1`:
  its target luminance's peak over its reference luminance), a
  `preferred_changed` redrawing the frame. X11 has no way to show light
  past SDR white, and neither has WebGL2 (above).
- **The output's latency, checked.** What the outputs say is subtracted
  as it is. Nobody has compared it with what is heard (ears, or a
  loopback), on any platform, and Core Audio's and WASAPI's have never
  run at all (AAudio's only on the emulator). What a Bluetooth device
  adds is in it only as far as the system counts it.
- **A seek without the output's latency.** A seek keeps its voice
  (above), but what the device has queued of the mix, the output's
  latency of it, is heard out first, and the frame a seek shows stays up
  that long (about 0.17 s on the Android emulator; a few tens of
  milliseconds through ALSA). Dropping it would cut every voice's sound
  for that long, and needs the stream stopped and started again on most
  outputs (AAudio flushes only a paused stream, WASAPI resets only a
  stopped one; ALSA's `snd_pcm_rewind` would also need the other voices
  mixed again); not done.
- **Surround, run.** The outputs ask their devices for their channels
  ([audio.md](audio.md#channels)), iOS its session's route, and the mixer
  fills them, but nothing has played on a surround device (nor through an
  iOS route of more than two channels).
- **The stretch, heard.** The playback rate's time-stretch is tested on
  sines (length, pitch, joins); nobody has listened to speech or music
  through it, nor compared it with a browser's.
- **`audioTracks` outside Safari**: a file's tracks on the web in Chrome
  and Firefox (above).
- **Windows without a copy.** A DXVA picture is copied once on the GPU into
  a texture of its own (the decoder's are an array it reuses, not shared),
  and a software-decoded one uploaded; a pool of shared textures opened
  once by the renderer would spare the opening of a new one per frame.
- **Crops, seen on a phone.** A picture smaller than its
  `AHardwareBuffer` (a decoder that aligns its rows and lines: 1088 for
  1080) is drawn from the buffer with its crop
  ([gpu.md](gpu.md#external-images-without-a-copy)), which every
  renderer's tests draw from made-up buffers. No phone's hardware decoder
  has been seen through it, nor Vulkan drawing a cropped hardware buffer
  (the emulator's video tests draw with GLES), and whether the emulator's
  decoder pads the test clip's 120 lines hasn't been looked at.
  VideoToolbox's clean aperture isn't read as a crop.
- **MPEG-1.** A pure MPEG-1 stream (no MPEG-2 extensions) doesn't decode
  yet. (MPEG-2 in MP4 plays: `oxideav-mp4` 0.1 reads an `mp4v` track of an
  MPEG-2 object type as MPEG-2; `bars-mpeg2.mp4` in the stream tests.)
- **VA-API without the copy.** Exporting the decoded surface as a `dma-buf`
  (`vaExportSurfaceHandle`, NV12, which the GLES and Vulkan renderers
  already import) would skip the read-back, but `oxideav-vaapi` reuses a
  picture's surface as soon as the next picture is decoded unless it's a
  reference, while the player holds frames ahead and the renderer holds the
  last few. That needs surfaces the player can keep (a pool the bridge
  decodes into, or a GPU copy).

Candidates looked at and left out: `oxideav-videotoolbox` decodes through
the same VideoToolbox API but copies each `CVPixelBuffer` into its own
planes, which is the copy this module avoids.

## Media Foundation and MediaCodec

Both take H.264 and HEVC as Annex B: the demuxer's length-prefixed units
get start codes, and the `avcC`/`hvcC` record's parameter sets go first
(in-band to Media Foundation, as `csd-0`/`csd-1` to `MediaCodec`), and
in-band again after a seek. AV1's temporal units go to Media Foundation in
the low-overhead format (each led by a temporal delimiter, which MP4 and
Matroska leave out; the `av1C` record's sequence header before the first
and after a seek), to `MediaCodec` as they are with the record as
`csd-0`. VP9's frames (superframes, with their hidden alternate
references) go to both as they are. Both give pictures in presentation order with the times they were
given. A stream that changes size mid-way (`MF_E_TRANSFORM_STREAM_CHANGE`,
`INFO_OUTPUT_FORMAT_CHANGED`) is followed; the end of the stream drains
what they hold (`MFT_MESSAGE_COMMAND_DRAIN`, `BUFFER_FLAG_END_OF_STREAM`)
and a seek flushes them.

- **Media Foundation.** `CLSID_MSH264DecoderMFT` (HEVC:
  `CLSID_MSH265DecoderMFT`; VP9: `CLSID_MSVPxDecoder`; else, and for AV1,
  the first synchronous decoder `MFTEnumEx` lists for the subtype) driven
  as an `IMFTransform` through its vtable. It's made on a
  thread of its own in the multithreaded apartment, so the caller's thread
  (the UI's, single-threaded for OLE) is left alone; the player's thread
  joins the MTA. Where a hardware Direct3D 11 device with video support
  comes up and the decoder is `MF_SA_D3D11_AWARE`, it gets the device
  through an `IMFDXGIDeviceManager` and decodes on the GPU into textures;
  otherwise in software into memory. Its output is NV12; for a stream of
  more than 8 bits (its pixel format, else its `hvcC`, `av1C` or `vpcC`
  says so) P010 (`MFVideoFormat_P010`) where the decoder offers it (the
  HEVC decoder does for Main 10), else NV12 as before (and P010 for any
  stream from a decoder that offers no NV12). Each picture is handed over
  by what the renderer is doing at the time: while Direct3D 11 imports the
  output's format (it drew in the last
  half second; P010 only where its device samples P010 textures,
  `CheckFormatSupport`), a shared texture of it (`DXGI_FORMAT_NV12` or
  `DXGI_FORMAT_P010`, `D3D11_RESOURCE_MISC_SHARED`, its legacy handle an
  `ExternalImage::dxgi_shared_handle`), which Direct3D 11 samples through
  two plane views (P010's `R16_UNORM` and `R16G16_UNORM`, at its 10 bits);
  otherwise read once (a staging texture for DXVA's) into an NV12 or P010
  `YuvImage`, converted as it's drawn. The output type's color
  (`MF_MT_YUV_MATRIX`, `MF_MT_VIDEO_NOMINAL_RANGE`,
  `MF_MT_TRANSFER_FUNCTION`, `MF_MT_VIDEO_PRIMARIES`) goes on each
  picture, what it leaves unsaid the container's. A Windows without
  Media Foundation (the N editions without the Media Feature Pack, a Server
  without the feature) says `Unsupported`. `STIPPLE_VIDEO_NO_DXVA` keeps it
  in software.
- **MediaCodec.** `AMediaCodec_createDecoderByType` (`video/avc`,
  `video/hevc`, `video/av01`, `video/x-vnd.on2.vp9`) in synchronous mode, rendering into an `AImageReader` of
  `YUV_420_888` images the GPU can sample and the CPU read
  (`AImageReader_newWithUsage`, Android 8). Each picture is acquired before
  the next is rendered (the decoder's surface drops a queued picture for a
  newer one). While the renderer imports `ExternalFormat::Yuv420` (as for
  the camera), the image's `AHardwareBuffer` is the frame and the `AImage`
  stays out of the reader until the frame goes: a picture smaller than the
  buffer (`AImage_getCropRect`) is the buffer with that part as its crop
  (`ExternalImage::crop`), which the renderers sample within.
  Otherwise (and for an HDR stream) its planes are copied at once into a
  `YuvImage` (converted as it's drawn): I420 where they're planar (the
  emulator's buffers), NV12 where Cb and Cr are interleaved (row by row as
  they are; NV21's gathered into pairs), and the image given back. Without
  a reader (older systems, a decoder that won't render into one;
  `STIPPLE_VIDEO_NO_SURFACE` forces it) the decoder writes into its own
  buffers, planar or semi-planar as its output format's keys say, or for
  flexible YUV its `image-data` (a `MediaImage2`: each plane's offset and
  strides), copied the same way: planar output once into I420, not
  interleaved first. A stream of more than 8 bits asks the decoder for
  `COLOR_FormatYUVP010` (Android 10) and goes to its own buffers, each
  picture copied once into a P010 `YuvImage` (its keys' layout, stride in
  bytes, or a `MediaImage2` of 10 bits in 16 with Cb and Cr interleaved);
  where its pictures could be handed over as they are (SDR in BT.709's
  primaries, as the container signals it, while GLES or Vulkan import P010
  `AHardwareBuffer`s: the system makes them for the GPU,
  `AHardwareBuffer_isSupported`, and Vulkan's device converts
  `VK_FORMAT_G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16`) it renders into a
  reader of `YCBCR_P010` images instead (Android 12), each picture's
  buffer an `ExternalFormat::P010` image the driver converts, an HDR
  one's planes copied at 10 bits. Should that reader get no picture
  within half a second of the first one rendered (a decoder rendering a
  format the reader won't take), the decoder is opened again into its
  own buffers and given the packets since the start or the last seek,
  kept until then. An image a flexible reader gets with 16-bit luma (a
  decoder that rendered P010 into it) is copied into P010 too. A decoder
  that won't take P010 is opened as for an 8-bit stream. Pictures are in
  the container's color until the output format says the decoder's. A
  native executable
  has no binder threads for the media service to call back on:
  `ABinderProcess_startThreadPool` starts them (a no-op in an app).

## VA-API

- **H.264, HEVC and AV1.** H.264 (the front end that has run, below),
  HEVC Main and Main 10 (`hvcC`'s parameter sets fed first; a picture is
  finished when the next one starts, and takes the time of the packet that
  brought it) and AV1 profile 0 at 8 and 10 bits (a temporal unit a packet,
  showing at most one frame; the sequence header from the `av1C` record).
  Pictures are read as NV12 (10-bit ones as P010) into buffers that
  become the frame's `YuvImage` planes, nothing converted. A stream the
  bridge or the driver won't take (another profile, a size above the
  driver's, no such decoder on the GPU) goes to software where the
  feature is there. After a seek HEVC is given an end of sequence, so the
  IRAP picture it lands on starts afresh with its RASL pictures skipped.
- **VP9.** Profiles 0 and 2 (4:2:0 at 8 and 10 bits), a frame or a
  superframe a packet, showing at most one frame (a frame shown again
  included); the session is made for the size and layout the track says
  (its pixel format, which the demuxers read from the first key frame),
  and again at a key frame that changes them. A frame at a size of its own
  between key frames (reference scaling) is a picture the bridge doesn't
  decode: the stream goes on in software from its last key frame, with the
  `vp9` feature.
- **One display per video.** The decoder opens a display on the first
  render node libva initializes on (`vaInitialize`), makes a context and
  its surfaces for the stream, and keeps them until the video is closed.
  A seek, and so each loop of a looping video, finishes the picture in
  progress and carries on with the same context: the IDR picture the seek
  lands on empties the reference pictures as any does. Only a decoder that
  can't finish its picture is closed and opened again (the old display
  first, so a video never has two). On `nvidia-vaapi-driver` a display is
  a CUDA context: about a quarter of a second to make on an idle GPU
  (the driver makes them one at a time, whatever the number of threads
  asking: 16 threads opening decoders got four a second between them, each
  waiting about four seconds), where a seek within the open one takes
  about 13 ms (a debug build, the test clip).
- **A decoder that can't be opened** is `VideoError::Unsupported`, with
  what libva said: no render node, `vaInitialize` failing (no driver; a
  driver that refuses another instance, as `nvidia-vaapi-driver` does
  above `NVD_MAX_INSTANCES`), or the driver listing the profile and then
  refusing the configuration, the surfaces or the context. `Video::open`
  says so at once; on the rare seek that opens the decoder again the
  video goes `Failed` with it.
- **Threads.** Each video's display is used by one thread at a time (the
  one that opens the file, then its player's). Several videos have a
  display each, opened and closed from their own threads at any time. No
  lock was put around that: 760 decoders opened, used and closed by 4 and
  by 16 threads at once (`nvidia-vaapi-driver` 0.0.18, NVIDIA 595.99)
  all decoded right and none crashed, and with a lock around opening and
  closing nothing failed either.
- **Read in the driver's source, not seen happen.** `nvidia-vaapi-driver`
  destroys a context by setting a flag and signalling its resolve thread
  without holding the thread's mutex, then waiting 5 s for it
  (`destroyContext`, `pthread_timedjoin_np`): a thread that has just
  checked the flag and not yet begun to wait misses the signal, the 5 s
  run out, and the context is freed under it. That would look like a
  close that takes 5 s and, later, memory used after it was freed. Its
  log (`NVD_LOG`) says how each wait ended: 1 700 of them here all ended
  with the thread joined. A context per seek made this many times more
  likely than a context per video does.

## The color space

Video is limited range YUV. VideoToolbox's frames carry their matrix (a
`CVPixelBuffer` attachment): BT.709 for HD, BT.2020 for UHD and HDR, else
BT.601, and the image says
so (`ExternalImage::color_space`), which every converter (Metal's shader,
the CPU) uses. Software-decoded frames are converted by the matrix and
range their bitstream signals (H.264's and HEVC's VUI, AV1's sequence
header; else the container's `colr` or `Colour`): BT.601, BT.709, BT.2020,
SMPTE 240M, FCC, or G, B, R as they are. Where nothing says, they are taken
as BT.601 up to 576 lines and BT.709 above, as MPEG-2 streams nearly always
are; VA-API's pictures take the container's (`colr`, `Colour`), else the
same. A frame handed over as a `YuvImage` carries its matrix and range
(`YuvColorSpace`: BT.601, BT.709 or BT.2020, full or limited) to the
renderer that converts it; SMPTE 240M, FCC and G, B, R, which
`YuvColorSpace` doesn't have, are converted on the player's thread.

### HDR

A frame also carries the stream's transfer (`YuvTransfer`: SDR, PQ or HLG,
H.273's transfer characteristics 16 and 18) and primaries (`YuvPrimaries`:
BT.709 or BT.2020), from the same signals: the software decoders' and
VA-API's as above, VideoToolbox's `CVPixelBuffer` attachments, Media
Foundation's `MF_MT_TRANSFER_FUNCTION` and `MF_MT_VIDEO_PRIMARIES`,
`MediaCodec`'s output format (`color-transfer`, `color-standard`). An HDR
stream that doesn't say its primaries is taken as BT.2020 (HDR always is);
an SDR one as BT.709, as before. Every renderer (each GPU one's YUV
shader, and the software renderer through tables) then takes the matrix's
R′G′B′ through the same steps (`src/platform/external/yuv/hdr.rs`):

1. Linear light, 1 being SDR white at BT.2408's HDR reference white (203
   cd/m²): PQ through its EOTF; HLG through its inverse OETF and its OOTF
   for a nominal 1000 cd/m² display (γ 1.2), which puts HLG's 75% at SDR
   white.
2. Tone mapping: BT.2390's EETF, in PQ space, on the brightest of R, G and
   B (all three scaled by what it does to that one, so hue and saturation
   hold), from the stream's peak down to SDR white (or, in a window showing
   [HDR output](#hdr-output), to the display's headroom). A PQ stream's peak is
   its MaxCLL, else its mastering display's peak luminance (below), else
   a nominal 1000 cd/m²; an HLG stream's is its nominal display's 1000
   cd/m². From 1000 cd/m², light below the knee (about 88 cd/m²) is as it
   was, 203 cd/m² comes to 78% of white, 1000 cd/m² and anything brighter
   to white; from 400 cd/m² the knee is at about 143 cd/m² and SDR white
   comes to 90%, from 4000 at about 40 cd/m² and 63%. A peak at or under
   SDR white leaves light as it is.
3. BT.2020's primaries to BT.709's, in linear light (BT.2087's matrix).
4. Gamut clipping, each channel to `0..=1` (to the headroom in a window
   showing HDR output).
5. The sRGB transfer, which the renderers' targets hold.

An SDR stream in BT.2020's primaries takes steps 3 to 5 (linearized by the
sRGB EOTF, so BT.709's colors come back as they were); an SDR stream in
BT.709's takes none, drawn exactly as before.

The peak goes on each picture (`YuvImage::peak_luminance`,
`ExternalImage::peak_luminance`), from what the stream says of its light.
The oxideav decoders don't hand that on (their `output_params` describe
the color signal only; `oxideav-h265` and `oxideav-h264` parse the SEI
messages without passing them out; `oxideav-mp4` leaves `mdcv` and `clli`
unread), so the player reads it itself, wrapping whichever decoder plays
the stream:

- HEVC's and H.264's `mastering_display_colour_volume` (payload 137) and
  `content_light_level_info` (144) SEI messages: in an `hvcC`'s SEI
  arrays (x265 puts them there) and in each key frame's packet;
- AV1's `METADATA_TYPE_HDR_CLL` and `HDR_MDCV` metadata OBUs: in an
  `av1C`'s configuration OBUs and in each key frame's temporal unit;
- MP4's `clli` and `mdcv` sample entry boxes (VP9's `CoLL` and `SmDm`):
  from the `moov`, or a fed stream's init segment;
- Matroska's `MaxCLL`, `MaxFALL` and `MasteringMetadata`, through
  `oxideav-mkv`'s typed demuxer (`MkvDemuxer::video_colour`).

The container is read again for these only where they matter: a stream of
more than 8 bits, or one the container says is PQ or HLG. What a key
frame says replaces what was said before it; the software decoder (for
the frames it converts itself) and each picture given out without a peak
take the latest.

VideoToolbox gives a stream of more than 8 bits (its pixel format, else
its `hvcC`, `av1C`, `vpcC` or `avcC` says so) as 10-bit `x420` surfaces
(`xf20` for a full-range stream; `420v` should the decoder refuse them):
Metal draws them from their 10 bits (`R16Unorm` and `RG16Unorm` planes),
the software renderer locks and converts them at 10 bits, so an HDR
stream's tone mapping starts from its own samples. Media Foundation gives
such a stream as P010 (shared `DXGI_FORMAT_P010` textures Direct3D 11
samples at 10 bits, else P010 `YuvImage`s) and `MediaCodec` too (P010
`YuvImage`s copied from its buffers, or an SDR stream's P010
`AHardwareBuffer`s), where their decoders do
([above](#media-foundation-and-mediacodec)); the transfer, primaries and
peak ride on those pictures as on the others.

### HDR output

Every window is SDR unless it asks otherwise: an HDR stream is tone mapped
to SDR white as above, on any display. A window can ask to show HDR video
as HDR where its display can:

```rust,no_run
use stipple::prelude::*;
use stipple::render::Renderer;

let app = App::new((), |_: &(), cx: &mut Cx<()>| label(cx, "Hello"))
    .renderer(Renderer::Gpu)
    .hdr(true); // `WindowAttributes::hdr` for a window opened later
```

On a display that shows light past SDR white (Apple's extended dynamic
range, EDR: a MacBook Pro's or an iPhone's XDR display, an HDR monitor on
a Mac; on Windows, a display with HDR turned on; an Android phone's HDR
display; a browser's on an HDR display) and with the GPU renderer (Metal
on macOS and iOS, Direct3D 11 on Windows, Vulkan or OpenGL ES on Android,
WebGPU in a browser), the window's frames then go to an
extended-range target, and a PQ or HLG picture is tone mapped to the
display's headroom, how many times SDR white it shows now, rather than to
SDR white: step 2 takes the stream's peak to `headroom × SDR white` (in
PQ, as for SDR white), step 4 clips there, and step 5 carries the sRGB
transfer on past 1. Below the knee, which climbs with the headroom, light
is shown as it is: from a 1000 cd/m² peak at a headroom of 4, the knee is
at about 730 cd/m², so SDR white is SDR white (an SDR window has it at
78%) and the peak is four times as bright. A stream whose peak the display
shows (600 cd/m² at a headroom of 4, 812 cd/m²) isn't compressed at all.
HLG's reference white stays SDR white. Everything else (the app's UI,
images, SDR video, the CPU's frames) is drawn as in an SDR window: the
UI's white is SDR white. At a headroom of 1 the steps are exactly the SDR
ones.

On Metal (macOS and iOS 16 and later), the window's `CAMetalLayer` is
then `RGBA16Float`, in extended sRGB (`kCGColorSpaceExtendedSRGB`), with
`wantsExtendedDynamicRangeContent`; the frame and its layers are drawn
into `RGBA16Float` targets that hold the same sRGB-encoded values an SDR
frame's targets hold, blended the same way (on the encoded values, as the
software renderer blends), so the UI comes out as it does in SDR, and only
the YUV shader writes values past 1, which extended sRGB shows past SDR
white. (An extended *linear* layer would have needed every color decoded
at the end of the frame, or blending moved to linear light, which changes
how the UI's translucent colors come out.) The frame is copied into the
drawable as an SDR frame is.

On Direct3D 11 (Windows 10 and later), the window's swap chain is then
`R16G16B16A16_FLOAT` in scRGB (`DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709`):
linear light in BT.709's primaries, 1 being 80 cd/m², which is what
Windows composes HDR in. The frame is drawn as on Metal, into a
half-float target the swap chain keeps (and half-float layers), holding
the same encoded sRGB values; a last pass decodes it into the swap
chain's buffer, the sRGB curve carried on past 1, times the display's
SDR white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`, set by Settings' *SDR
content brightness*) over 80 cd/m². So the UI shows at the brightness the
user gave SDR content, as an SDR window's does on that display, and a
picture's highlights at up to the headroom times that. An SDR frame (the
window went to a display without HDR) puts the swap chain back to
`B8G8R8A8_UNORM` in sRGB; should the swap chain refuse half floats or
scRGB, the window is drawn SDR from then on
([gpu.md](gpu.md#hdr-output-in-scrgb)).

On Android the window's color mode is set to HDR
(`Window.setColorMode(ActivityInfo.COLOR_MODE_HDR)`, Android 8 and later)
on a display that says it is HDR (`Display.isHdr()`), and the frames are
drawn the same way, into half-float targets holding the encoded values,
then presented in extended sRGB (scRGB, where 1 is SDR white). Vulkan
makes the window's swapchain `R16G16B16A16_SFLOAT` in
`VK_COLOR_SPACE_EXTENDED_SRGB_NONLINEAR_EXT` (`VK_EXT_swapchain_colorspace`),
which takes the frame as it is; where the surface offers only
`EXTENDED_SRGB_LINEAR` (older Android releases), one more pass decodes the
frame (the sRGB transfer undone, carried on past 1) before it is copied
in. OpenGL ES makes the window surface with a half-float config
(`EGL_EXT_pixel_format_float`) in `EGL_GL_COLORSPACE_SCRGB_EXT`, else
`SCRGB_LINEAR_EXT` with the same decode in its last pass, its context
made without a config (`EGL_KHR_no_config_context`) where the display has
it so it draws into that surface. Should any piece be missing (the
extension, a format or config the surface takes, pipelines or targets of
half floats), the window's frames are drawn SDR, as without the option. A
translucent window's always are.

In a browser, WebGPU draws such frames into `rgba16float` targets and
configures the canvas `rgba16float` with
`toneMapping: { mode: "extended" }`, the canvas's color space staying
`srgb`: the values are the encoded ones, carried on past 1, as on Metal.
It does so where the display matches `(dynamic-range: high)` and the
browser confirms the extended tone mapping (`getConfiguration()`; one
that doesn't is taken as not having it). WebGL2 frames stay SDR: no
shipped API shows a WebGL drawing buffer past SDR white
(`drawingBufferStorage` takes `RGBA16F`, but the canvas is tone mapped
to SDR white; the color group's proposed
`drawingBufferToneMapping({ mode: "extended" })` would lift that, the
WebGL2 renderer then drawing into an `RGBA16F` buffer and layers as
WebGPU does).

The headroom is the window's screen's: on macOS `NSScreen`'s
`maximumPotentialExtendedDynamicRangeColorComponentValue` (whether it can
show more than SDR white at all) and
`maximumExtendedDynamicRangeColorComponentValue` (what it shows now:
1 until a window on it asks for EDR, then rising with the brightness), on
iOS `UIScreen`'s `potentialEDRHeadroom` and `currentEDRHeadroom`. On
Android it is, at most, the display's desired peak
(`HdrCapabilities.getDesiredMaxLuminance()`) over BT.2408's 203 cd/m²
SDR white, or twice SDR white where the display says no peak; now, on
Android 14 and later, the display's HDR/SDR ratio
(`Display.getHdrSdrRatio()`, 1 until HDR content shows, then rising),
followed with `registerHdrSdrRatioChangedListener`, and before (or where
the ratio isn't available) that most. The display is read when a window
comes and when the configuration changes. The web has no exact headroom:
it is the screen's where the page may read it without asking
(`ScreenDetailed.headroom`, a base-2 logarithm, behind the
window-management permission: read once it was granted, never asked for),
else twice SDR white, which every display matching `(dynamic-range: high)`
shows; a change of that query (the window moved to another display) or of
the screen's headroom redraws the frame. It is read before each of the
window's frames and taken in 64ths of SDR white (the
display's small moves, its brightness following the room's light, aren't
each a new frame); a change redraws the frame whole, and
asks for one more frame to read it again, until it holds still (a display
brightening for the range it was just given). A Mac window also redraws
when it moves to another screen and when the screens' parameters change
(`NSApplicationDidChangeScreenParametersNotification`); on iOS a change of
the screen's brightness redraws it. Without the option nothing is read or
observed, and every frame is drawn as it always was.

On Windows the headroom is the window's monitor's DXGI output's: in HDR
mode (`IDXGIOutput6::GetDesc1` saying it sends
`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`), the display's peak
(`MaxLuminance`, as the display says it) over the SDR white level (80
cd/m² where that can't be read, before Windows 10 1709), what it shows
both at most and now (Windows doesn't move it with the brightness); SDR
outside HDR mode, or where the peak isn't past SDR white. At an SDR white
of 200 cd/m², a 1000 cd/m² display has a headroom of 5. What a monitor
shows is read once, and again when the displays change (`WM_DISPLAYCHANGE`,
HDR turned on or off among them; `WM_SETTINGCHANGE`; or the DXGI factory
it was read through no longer current, `IDXGIFactory1::IsCurrent`, asked
before each frame); the window redraws then, and when it moves to another
monitor (`WM_WINDOWPOSCHANGED`, `WM_DPICHANGED`).

The option changes nothing on an SDR display, on the CPU renderer
(`Renderer::Software`, or `Renderer::Auto` drawing on the CPU), on iOS
before 16 (the layer can't want EDR there: it shows within SDR white), on
Windows before 10 1703 (no `IDXGIOutput6`: every display reads as SDR),
on Android before 8, in a browser on WebGL2, or on the other platforms
yet (*HDR output elsewhere, and seen* under
[What plays where](#what-plays-where)'s *Not yet*).

## Checking it

`src/video/tests.rs` plays clips committed beside it, a second each at
10 frames per second, 160×120, red and blue halves for half a second, then
lime and yellow (the sound's tests follow):

- `bars-mpeg2.mkv` (MPEG-2, closed GOPs, B-frames) decodes in software,
  every frame in presentation order with the right colors and times;
  seeking lands on the frame asked for; a `Video` shows its first frame,
  plays to the end in about the clip's time, seeks while ended, and loops.
- `bars-h264.mp4` (H.264 Main with B-frames) through VideoToolbox: every
  frame an NV12 `IOSurface`, in order, the right colors on the software
  renderer, and seeking. With the `mtl` feature, Metal draws two of its
  frames straight from the surfaces (no texture uploaded, against one upload
  for the same frame as pixels) within a mean of 3 of 255 of the software
  renderer.
- Elsewhere the H.264 clip plays through the platform's decoder (VA-API,
  Media Foundation, `MediaCodec`): every frame in presentation order at its
  time with the right colors, seeking (to a frame, between two, past the
  end), and a `Video` played to its last frame. A decoder that can't be
  opened (there's none; the driver won't start one just now) says
  `Unsupported` and the test skips, at the start or at a seek that has to
  open it again (and so does one where the software decoder took the
  clip instead); a decoder that opens and gives a wrong frame, a wrong
  time or any other error fails. With `STIPPLE_REQUIRE_VIDEO` set it must
  open (CI's Windows and Android runs; CI's Linux runners have no VA-API,
  so there these tests skip).
- In software, with the `h264`, `hevc`, `av1` and `vp9` features: the
  H.264 clip, `bars-hevc.mp4` (x265, Main with B-frames, `hvc1`),
  `bars-av1.mp4` (SVT-AV1 in fragmented MP4, as CMAF segments are),
  `bars-vp9.webm` (libvpx-vp9 in two passes: key frames at 0 and 0.5 s,
  a hidden alternate reference in a superframe; the commands are in
  `tests.rs`) and `bars-vp9.mp4` (the same in MP4, with its `vpcC`
  record), each checked as above, and a `Video` of each played to the end
  with `hardware(false)`; AV1 and VP9 opened with `hardware` on go to
  software where the platform's decoder can't take them. Without a
  feature, its codec with `hardware(false)` is `Unsupported`, naming the
  feature.
- A platform decoder refusing the stream partway (`src/video/handover.rs`:
  a stand-in, the software MPEG-2 decoder failing every packet once it has
  given a number of frames, from none to all ten; at three and seven it
  fails at a key frame while holding the group before's last reference
  frame) hands the clip over: every frame once, in order, its right
  picture, from whichever point; a seek after it; and a `Video` played on
  in software to its last frame, saying `"software"`. `src/video/records.rs` checks the AV1 and VP9 records:
  `av1C` and its OBUs, AV1 units framed with one temporal delimiter, VP9's
  layout from the pixel format, a `vpcC` taken from MP4 or made from a
  track (Matroska's features, the level from the size, the colors).
- The last handle's drop waits for the player (nothing of it left, the
  file closed), gives up on one held in its frame callback once its limit
  is over and leaves it to end by itself, and still joins one that has
  stopped when there's no time left.
- These tests wait for other threads (the player's, the sound's) by
  condition, up to two minutes, and assert no upper bound on how long
  playing took: a loaded machine makes them slower, not red.
- On Windows, while Direct3D 11 imports NV12, every frame is a shared NV12
  texture, and with the `d3d` feature Direct3D 11 draws them (nothing
  uploaded) with the right colors. `src/video/mf.rs`'s tests check that a
  10-bit stream takes P010 where the decoder offers it and NV12 where not
  (an 8-bit one NV12 first), a picture's color from the output type and
  else the container, and the shared and staging textures' descriptions;
  `src/gpu/d3d/scene/external.rs`'s draw a shared P010 texture made on
  another device (WARP on CI), and a cropped HDR10 one with its peak,
  against the CPU's conversion of the same samples, nothing uploaded.
- `an_hdr10_clip_is_tone_mapped_whichever_decoder_takes_it` plays
  `gray-pq-hevc10-cll.mp4` through whichever decoder takes it (the
  platform's where it decodes HEVC Main 10, else the software one; it
  skips where none does): every picture says PQ, BT.2020 and 1000 cd/m²,
  and is drawn tone mapped as the software decoder's are.
- On Android, while the renderer imports YUV buffers, every frame is an
  `AHardwareBuffer` with the right colors when its planes are read, and
  with the `gl` feature GLES draws them (nothing uploaded); every frame
  shows 160×120, a buffer the decoder aligned past it drawn as its crop.
- `src/video/soft.rs`'s tests: every frame of the committed clips the
  software decoders take (MPEG-2; H.264, HEVC and AV1 with their features)
  is a `YuvImage` (I420, BT.601 limited range: 160×120, nothing signaled),
  and the software renderer draws it within 2 of 255 of the RGBA the
  player converted its planes to before. Made-up frames: 8- and 10-bit
  4:2:0, planar and NV12, described or not, arrive as `YuvImage`s in the
  stream's matrix and range, their planes the very buffers the decoder
  gave; 4:2:2, 4:4:4, 12 bits, gray, FCC's, SMPTE 240M's and the identity
  matrix, and chroma cropped short, are converted to RGBA as before; each
  color space converts as the player's own matrix did, within 1 of 255. A
  stream's transfer and primaries (PQ, HLG, BT.2020; an HDR one's unsaid
  primaries BT.2020's) ride on its pictures, from the decoder's description
  and the container's. `src/video/nv12.rs`'s: NV12 lent by a platform
  decoder is copied packed into a `YuvImage` that converts within 1 of 255
  of the CPU conversion it replaced, and planes handed over whole are taken
  without a copy; a decoder's planar planes are copied once into I420 and
  its interleaved ones into NV12 (an `AImage`'s, a `ByteBuffer`'s cropped,
  laid out by a made-up `MediaImage2` too); 10-bit ones into P010, their
  samples as they are (Media Foundation's padded rows; a `ByteBuffer` of
  `COLOR_FormatYUVP010` by its keys, its stride in bytes or in samples, and
  by a `MediaImage2` of 10 bits in 16, cropped; an `AImage`'s pairs, Cr
  first, or planar, gathered); a container's and an Android
  output format's color signals give the matrix, range, transfer and
  primaries. `src/video/mediacodec.rs`'s check where a stream's pictures
  go (a 10-bit one's to P010 buffers, or a P010 reader where they can be
  handed over as they are). With the `hevc`
  feature, `gray-pq-hevc10.mp4` (HEVC Main 10, 64×48, three frames of PQ
  grays at 100, 203 and 1000 cd/m², tagged BT.2020 and PQ in its VUI and
  `colr`; the ffmpeg command is in `soft.rs`) decodes into I010 pictures
  that say PQ and BT.2020 and draw tone mapped. Flat HDR frames in 4:4:4,
  4:2:2 and 12 bits, converted on the player's thread, come to the pixels
  their 10-bit 4:2:0 twins are drawn as, whatever the peak. The tone
  mapping itself is tested in `src/platform/external/yuv/hdr.rs` (PQ's and
  HLG's known values, the EETF and how the peak moves it, the tables
  against the steps computed, every shader carrying the same constants)
  and `src/render/yuv.rs` (PQ and HLG grays drawn by the software renderer,
  from the nominal peak and from 400 and 4000 cd/m²), and the GPU
  renderers against the software one in the GPU corpus (`yuv-p010-pq`,
  `yuv-i010-hlg`, `yuv-nv12-pq`, `yuv-i010-wide`, `yuv-p010-pq-400`,
  `yuv-i010-pq-4000`). `src/video/light.rs`'s tests read the light levels
  from SEI messages (escaped), AV1 metadata OBUs, MP4's four boxes and a
  Matroska file made by `oxideav-mkv`'s muxer; `gray-pq-hevc10-cll.mp4`
  (the same grays, x265 told of a 4000 cd/m² mastering display and a
  MaxCLL of 1000; the command is in `light.rs`) says them in its `hvcC`
  and its key frame, and with the `hevc` feature plays into pictures
  that say a peak of 1000 cd/m². `src/video/vt.rs` checks which pixel
  format a stream is asked for (`x420` for 10 bits), `src/video/records.rs`
  how its depth is read, and the Metal executor's tests how a P010
  surface's planes are bound. Not run yet when this was written (CI runs
  them with the rest of the tests).

`src/video/sound_tests.rs` plays the `tones-*` clips: the same pictures
with a mono audio track, 440 Hz for half a second then 880 Hz, so what is
heard says where in the clip it comes from. No device is opened and no
test waits for time to pass: each video plays through an offline mixer
(`Audio::offline`) that the test renders, and what is shown is checked
against how much sound was rendered.

- The tracks decode whole and from 0.3 s and 0.7 s, with the right length
  and pitch on each side of the change: PCM in Matroska and MP4, and with
  the `audio` feature Opus, MP3 and FLAC in both, Vorbis in Matroska, and
  AAC: AAC-LC in Matroska, MP4 and fragmented MP4, HE-AAC and HE-AAC v2 in
  MP4 (from fdkaac at 32 kHz; the v2 clip's configuration and sample entry
  rewritten to say AAC-LC at 16 kHz in one channel, as an implicitly
  signalled file's do), AC-3 in Matroska and E-AC-3 in MP4 (ffmpeg's, at
  32 kHz). HE-AAC opens at 32 kHz and HE-AAC v2 in stereo, the tone in
  both channels.
- Paused, nothing is heard and the mix going by moves nothing. Playing,
  no frame is ever shown before the sound rendered has reached it, and the
  frame at the sound's time shows once it has: through a pause (the sound
  holds, then carries on from where it was), a seek while playing and
  while paused (the sound from there), the end (the last frame, the track
  run out), playing again from the end, and a loop.
- A loop keeps its voice: rendered across the join in one go, the end's
  tone, then the start's, without a silent millisecond, at rate 1 and at
  2 (the time heard moving on twice as fast across it); the voice's
  position runs on, the time heard runs on past the end until the picture
  loops, which it does as the join is heard, its next frames following the
  next pass's sound, one voice all along. Looping turned off while the
  decoder is in the next pass starts the voice again from where it is, to
  end with the track. `sound::Passes` maps a loop of the picture onto the
  sound's passes: the pass heard last, the next one when the picture is a
  little shorter, one not started yet waited for, the last heard when the
  picture is far longer.
- `surround-pcm.mkv` and `surround-flac.mkv` (5.1 alone in Matroska, a
  440 Hz sine at a different level in each channel), and
  `surround-ac3.mkv` and `surround-eac3.mp4` (the same at 48 kHz, its LFE
  at 110 Hz, through ffmpeg's AC-3 and E-AC-3 encoders, whose bitstream
  codes them L C R Ls Rs LFE) keep their six channels where they stand;
  through a 5.1 mixer each plays on its own, through a stereo one they
  fold down with BS.775's gains, the LFE dropped. An AC-3 track plays
  with its picture.
- A seek keeps the voice: the sound from the new time heard at once
  (a 5 ms crossfade, no silence), the time heard reading the new time at
  once and moving on from it, held and resumed (a seek while paused), at
  a playback rate (the stretcher started over there, the time moving on
  at the rate), and in a looping video, whose voice still goes on into
  its next pass without a gap after it.
- Muted, the mix is silent and the picture follows all the same; unmuted
  and at half volume the tone's level is the track's and half of it.
- With its mixer group paused, the picture waits and carries on with it.
- Without the `audio` feature an AAC track leaves the video silent, saying
  it needs it, and playing by the clock (an Opus track says so too); with
  it, an AAC track plays and the picture follows it.
- At playback rate 2 the sound plays twice as fast at its pitch and the
  picture follows it; slowed to 0.5 around a pause it goes on from where it
  was at half the speed, no frame shown before the sound got to it. (The
  sound is rendered a little at a time there, as a device takes it: a
  render that moved the clock more than 60 ms of real time past a frame
  at once, 30 ms of the clip at 0.5, would have the player drop the frame
  as late.) What
  the latency holds is counted at the rate it was handed over at, so the
  time heard doesn't jump at a change (`sound::Tempo`); the player's own
  clock moves on at the rate and goes on from where it is at a change
  (`player::Anchor`, in `player.rs`).
- `tracks-pcm.mkv` (half a second of the picture with two PCM tracks:
  440 Hz tagged `eng` and named, the default; 660 Hz tagged `fre`) and
  `tracks-aac.mp4` (two AAC tracks: mono `eng` with its handler named,
  enabled; stereo `fra` named in `udta`, not): listed with their
  languages, names, codecs, channels, rates and defaults; the default
  played, or the language asked for (`fr`, `fra`, `fr-BE`); a switch while
  playing gives the other track's tone within 30 ms, without a silent
  millisecond, the picture following; one while paused, once played.
  `src/video/tracks.rs` checks the language matching (ISO 639-1 and both
  -2 forms, regions and scripts) and the choice.

```sh
cargo test --features video video::
cargo test --features video,audio video::    # the compressed audio tracks too
cargo test --features video,audio,h264,hevc,av1,vp9 video::   # and the software decoders
STIPPLE_VIDEO_CLIPS=DIR cargo test --release --features video,audio,h264,hevc,av1,vp9 \
  clips_made_by_ffmpeg_decode -- --ignored --nocapture   # after .github/scripts/video-clips.sh DIR
cargo test --features video,mtl video::      # with Metal, on a Mac
cargo test --features video,d3d video::      # with Direct3D 11, on Windows
tools/gpu-mobile.sh android video gl         # on an Android device or emulator
cargo run --example videoplayer --features video -- --selftest [DIR]
cargo run --example videoplayer --features video,audio -- --log
STIPPLE_APK_EXAMPLE=videoplayer_android STIPPLE_APK_FEATURES=video,audio \
  STIPPLE_APK_MANIFEST=examples/videoplayer/AndroidManifest.xml \
  bash examples/androiddemo/build-apk.sh x86_64 videoplayer.apk
```

`videoplayer --log` (always on in the Android app, in logcat under the
`stipple` tag) prints what decodes the clip, then a line as each second of
it starts and at each pause, mute or change of volume: the frame's time,
how long the app has run, how much sound the output has asked the mixer
for and the frames it underran.

`videoplayer --selftest` opens each bundled clip this platform plays (the
MPEG-2 one everywhere) in the app's window off screen, muted, checks the
picture in it, plays half a second and checks again, and reports what each
has for sound.

`src/video/stream_tests.rs` feeds streams: the committed fragmented clips
cut into init and media segments in the test (each `moof` with its
`mdat`, starting at its `tfdt`): `bars-mpeg2-frag.mp4` (the MPEG-2 clip
remuxed into fragmented MP4 a fragment per GOP: segments from 0, 0.4 and
0.8 s, frames shown from 0.1 s), `bars-mpeg2-small-frag.mp4` (the same at
80×60: another rendition), `tones-pcm-frag.mp4` (the PCM sound alone, from
0, 0.508 and 0.996 s), `bars-h264-frag.mp4`, and `bars-av1.mp4` and
`tones-aac-frag.mp4` as they are:

- the cuts, the codec strings and MIME types the web would name, a
  segment's decode time, a stated base offset moved with its segment; the
  spans fed, what's asked for and where segments go on the timeline;
- a stream fed whole plays its frames in order with the right colors, at
  the init segment's size, its buffered span the segments'; fed one
  segment, it asks for the start before anything is fed, plays what's fed,
  asks for what follows, says `Buffering` with `buffered()` at the fed end,
  and plays to the end once fed (nothing past the end asked for);
- a seek where nothing is fed: `Buffering`, the position the one asked
  for, that place asked for, the frame shown once its segment is fed, and
  a seek back within what's fed at once;
- another rendition from a segment on: the frames in order across, each
  at its rendition's size; a segment fed over the next ones takes their
  place;
- what isn't a stream refused: a segment before its init, an init that
  isn't one, a media segment for an init and the other way round, a sound
  init without `separate_audio`, a video init without video;
- the separate sound on an offline mixer: the picture following it, the
  right tone on each side of the change; run out, the picture held
  (`Buffering`, the sound asked for) and both going on once fed; an audio
  rendition switch at each segment without a moment of silence;
- with the `av1` and `h264` features an AV1 rendition followed by an H.264
  one, and with `audio` AAC as the separate sound;
- the sound's rendition as `audio_tracks()` describes it (its language
  from `mdhd`, rewritten to `deu`, its codec, channels and rate), another
  index refused, and a new rendition's init segment taking its place;
- MPEG-TS segments cut by ffmpeg's HLS muxer (the commands in the file)
  and packed audio built from elementary streams (an ID3 tag put before
  them), remuxed: the init segments against what ffmpeg's MP4 muxer
  writes for the same streams (`avcC`, `hvcC`, MPEG-2's sequence header,
  the AudioSpecificConfig with a program config element, `dac3`, `dec3`,
  MP3's object type) and the samples against the MP4 files' (H.264, HEVC,
  AAC, MP3, MPEG-2's fragmented clip); a segment without parameter sets
  given the last one's; ADTS frames of two blocks with their CRC part,
  E-AC-3 frames of two blocks with a dependent substream; ID3v2.3 and
  v2.4 tags; what isn't to be taken refused; a backend that refuses AC-3
  given the picture alone;
- MPEG-2 in MPEG-TS played across a rendition switch, H.264 with its AAC
  and with its MP3 heard on the offline mixer (the `h264` and `audio`
  features), HEVC played; with `audio`, AC-3 heard with its picture and
  the sound's own E-AC-3 segments beside the MPEG-2 picture's, and 5.1
  E-AC-3 as packed audio keeping its channels where they stand on a 5.1
  offline mixer and folded down on a stereo one; without it, AC-3's
  picture played alone, its sound saying why, and the sound's E-AC-3
  segments refused; MPEG-2 in a whole MP4 file (`bars-mpeg2.mp4`) played
  from 0 to its last frame.

They're on trial (`#[ignore]`d, so the steps that run all of `video::`
skip them): CI's `check` job runs them with `--ignored` (the `video`
feature, then the codecs and AAC), then `videostream --selftest`, which
plays its 30 s stream off screen and muted: the first frame in the window,
across a discontinuity, the small rendition's frames, a seek to 12.3 s
where nothing was fed, a network stall waited through; then its MPEG-TS
stream: the first frame, across a discontinuity, the small rendition's
frames. The `visual-site`
job opens `videostream` in headless Chrome and checks its `<video>`'s
`MediaSource` is fed from the start, has the stream's duration, plays past
1.5 s and on from a seek to 12.3 s (`.github/scripts/video-stream-web.py`).

CI's first run of them (the `video` feature, then the codecs and AAC) had
the segments in order, a segment fed over others, the base offset, a
rendition switch of the picture's decoder, the codec names, the separate
PCM sound, the timeline's unit test, the refused input and a rendition of
another codec pass, and five fail; what was changed for each, not run
again when this was written:

- a seek to 0.85 s of a 1 s stream wasn't asked for: nothing within 200 ms
  of the end was, the slack meant for a last segment that ends a little
  short of the duration. A position not fed is now asked for up to the
  end.
- the picture waiting short of where the test said (at least 0.3 s; the
  message didn't say where). Its decoder may hold a frame or two back
  until the next segment's come, so the position can be short of the end
  of what's fed by more than `ahead`, and then what follows was never
  asked for. Playback that waits now asks at once for what each track it
  waits for is missing (from where the picture's reader ran out, from
  where the sound did), and the test takes any position before the end of
  what's fed, saying which frames were shown.
- the separate sound run out with more never asked for (why isn't known
  for sure: the asking went by the picture's position only, which the
  sound may have run ahead of): now it's asked at once, from where the
  sound is.
- a rendition switch of the sound waiting for the frame at 0.8 s after
  0.8 s of sound from 0.1 s: the frame due then is the one at 0.9 s.
- the separate AAC sound mostly silent at the start: an offline render in
  the tests outran the thread decoding it (AAC decodes slowly in a debug
  build), and the voice played silence where nothing was written yet. As
  music's decoder already is, the stream sound's thread is now waited for
  by an offline render while it says it has more to write.

The failure messages now say the status, the position, what's fed and
what was asked for.

```sh
cargo test --features video video::stream_tests -- --ignored
cargo test --features video,audio,h264,hevc,av1,vp9 video::stream_tests -- --ignored
cargo run --example videostream --features video -- --selftest
```

`.github/scripts/video-clips.sh` makes bigger clips with ffmpeg (testsrc2's
moving colors, tagged BT.709, and a 440 Hz tone): H.264 High at 720p in
MP4 and fragmented MP4, HEVC Main at 1080p and Main 10 at 720p, AV1 at
1080p in fragmented MP4, VP9 at 720p in WebM and MP4 (libvpx-vp9 in two
passes, with hidden alternate references; no sound), AAC-LC in the others
and on its own in ADTS and M4A,
and, where fdkaac installs, HE-AAC and HE-AAC v2 in M4A, in ADTS, and
remuxed from ADTS into MP4 and fragmented MP4 (implicitly signalled). The
ignored test `clips_made_by_ffmpeg_decode` decodes every frame in software
(the count, the size, the times), compares the first and the middle frame
with ffmpeg's own decode (a mean difference of at most 6 of 255, at most
2 % of pixels off by more than 48: chroma is upsampled differently), and
checks each sound's rate, channels, length and pitch as a video plays it
and as `Sound::decode` reads it. It prints each decoder's speed.

Run so far: all of the above on an Apple M5 Max (macOS: VideoToolbox, the
software decoder, Metal and the software renderer), before the H.264, HEVC
and AV1 software decoders and AAC, the playback rate and the audio tracks
(their tests compile-checked only when this was written: CI's to run, the
stream's among the on-trial ones), the VP9 software decoder and the
handover from a platform decoder that refuses the stream (compile-checked
only, likewise); those, and the ffmpeg clips, are CI's
alone (the `check` job's "on trial" steps and the `video-codecs` job, on
trial until they have passed there; not yet run when this was written). CI runs the MPEG-2 tests
and the self-test on Linux; on its Windows runner (required, the
`visual-windows` job) Media Foundation decodes the H.264 clip in software
(the runner has only WARP) and Direct3D 11 on WARP draws its shared
textures; on the API 34 emulator (required, `gpu-android`, through
`tools/gpu-mobile.sh android video gl`) `MediaCodec`'s software decoder
renders into the image reader, GLES draws the hardware buffers, and the
`ByteBuffer` fallback decodes the clip too. VA-API's H.264 ran on an NVIDIA
GPU through `nvidia-vaapi-driver` (all frames, colors, seeking). Not run
yet: DXVA (a Windows machine with a GPU), `MediaCodec` on a phone's
hardware decoder, HEVC on Windows and Android, and iOS (compile-checked).

The `video::` tests in a loop on that Linux machine (NVIDIA RTX 5080,
driver 595.99, `nvidia-vaapi-driver` 0.0.18, four test processes at a
time, the machine's load between 50 and 115, its GPU nearly idle), before
and after the decoder kept its display across seeks and the tests skipped
on a decoder that won't open:

| | Before | After |
|---|---|---|
| 300 runs | 300 passed, 4.0 to 13.0 s each (median 7.5) | 300 passed, 1.7 to 3.5 s each (median 2.0) |
| 100 runs with `NVD_MAX_INSTANCES=2` (the driver refuses a third decoder, as a busy one refuses one) | 100 failed: `vaInitialize failed (status 34): HW busy now`, at a seek | 100 passed (a run never has three open) |
| 100 runs with `NVD_MAX_INSTANCES=1` | | 100 passed, one of the two H.264 tests skipping in each (seen in 30 more runs with the tests' output shown) |

No run crashed and none timed out, before or after: the failures and the
one crash seen earlier on a busy GPU (`vaInitialize failed`, waits over
their 10 s, a fault in `malloc` on an H.264 test's thread) didn't happen
again with the GPU idle, and the crash is unexplained (see
[VA-API](#va-api) for what the driver's source suggests). Before, each
seek opened a display, so a run opened 7 and a slow or refused one failed
the test; now a run opens 2.

The Android app (`videoplayer_android`, above) ran on the API 34 x86_64
emulator (`google_apis`, headless, SwiftShader, `-audio none`: the guest
has its output device and nothing reaches the host), built for the CPU
renderer and for GLES: the H.264 clip decoded by `MediaCodec` (the
emulator's own `c2.goldfish.h264.decoder`) and looping, the picture advancing between
screenshots a second apart and its timecode the position shown; its Opus
track playing through AAudio (`dumpsys media.audio_flinger`: one track
active, 48 kHz stereo, no underrun in the track or the mixer, a latency
of 170 to 181 ms; the app's own count of underrun frames 0). With `adb`'s
taps: pause (the picture and the log stop, two screenshots identical) and
play, mute and unmute (the picture goes on), the volume slider (0.50),
seeks while paused (to 3.0 s and 0.5 s: that frame shown) and while
playing (the log goes from second 2 to 0.5 and on). By the app's log the
frame of each second came 0.99 to 1.02 s after the last while playing,
the output having asked for 1.00 to 1.02 s of sound meanwhile; after a
start, a seek or a loop the next second's frame came about 0.17 s later
than that, the new voice not heard yet (see "Not yet"; a loop has kept
its voice since, which hasn't been run there). `videoplayer
--selftest` run from `adb shell` passed there too: the MPEG-2 clip in
software and the H.264 one through `MediaCodec`. Nothing was heard (no
host audio), and nothing ran on a phone. The GLES build left playing for
12 minutes (180 loops) was still in step, with no underrun.

Sound, run so far: the tests above on Linux, with and without the `audio`
feature. The example's clip (Opus) muted through ALSA on PipeWire, when
the latency subtracted was still the size of ALSA's buffer: its frames
came at their times against the device's clock, steady within 3 ms over
the clip, through a pause and a seek (the first second or two after the
device opens ran about 10 ms fast while the sound server settled). The
latency ALSA now gives (`snd_pcm_delay`), read while the output played
silence on the same machine: 51 ms where the buffer is 40, within half a
millisecond from half a second after the device starts. Nobody has
listened to it: whether the latency subtracted is the one heard needs
ears or a loopback. The web in headless Chrome 151
with its output muted: the clip plays muted, an unmute without a gesture
falls back to muted and plays on (the app told), and with the autoplay
policy lifted unmute, volume, mute, pause and play reach the `<video>`,
which decodes the Opus track. Android: on the emulator, as above (AAudio
and its latency ran; unheard). macOS, iOS and Windows: the same
code over Core Audio and WASAPI, compile-checked only (their
latency included), as are audio interruptions with a video playing.

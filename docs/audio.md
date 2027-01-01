# Sound

`stipple::audio` plays sound effects and music on every platform, through
each operating system's own audio API: a mixer of any number of voices, each
with its own volume, pan and speed, in volume groups a settings screen can
turn up and down, and sound the app decodes itself, written into a stream
as it comes. `examples/audiodemo` plays synthesized effects and a
generated tune, with a slider per group; `examples/audiostream` writes a
tune into a stream a chunk at a time and follows its clock.

<!-- live: audiodemo -->

To run this example, enable the `audio` feature and put `jump.wav` and
`theme.ogg` in the working directory. Both files are read at runtime.

```rust,no_run
use std::time::Duration;
use stipple::audio::{Audio, Group, MusicParams, PlayParams, Sound};

let audio = Audio::shared(); // the process's output, opened on first use

// Effects: decode once, play as often as you like (they overlap).
let jump = audio.load(&std::fs::read("jump.wav").unwrap()).unwrap();
audio.play(&jump, PlayParams::default().volume(0.8).pan(-0.3));

// Music: streamed from its encoded bytes, decoded as it plays.
let theme = audio
    .play_music(
        std::fs::read("theme.ogg").unwrap(), // needs the `audio` feature
        MusicParams::default()
            .loop_points(Duration::from_secs(8), None) // an intro, then a loop
            .fade_in(Duration::from_secs(1)),
    )
    .unwrap();

// A settings screen's sliders.
audio.set_volume(Group::MASTER, 0.8);
audio.set_volume(Group::MUSIC, 0.5);

// Later: fade the music out, pause everything for a pause menu.
theme.fade_out(Duration::from_secs(2));
audio.pause_all();
```

The bytes can come from files the app was packaged with rather than the
executable: `audio.load(&assets().read("sfx/jump.wav")?)` or
`assets().sound("sfx/jump.wav")`, and
`audio.play_music(assets().read("music/theme.ogg")?, params)`, which keeps
only the encoded file in memory (see
[Packaged assets](os-integration.md#packaged-assets)).

## The pieces

- **`Audio`** is the mixer and the output device it plays through. Clones
  share both, and every method can be called from any thread; a game calls
  it from its frame update. Calls return at once: the audio thread picks the
  change up at its next buffer, and moves volume, pan and group changes in a
  straight line over 256 frames (about 5 ms) so nothing clicks.
  - `Audio::shared()` opens the default output once per process and hands
    out clones; `Audio::new()` opens another, and
    `Audio::with_options(AudioOptions::default().stereo(true))` one that
    plays in stereo whatever the device has (see [Channels](#channels)).
  - `Audio::offline(rate)` has no device: `render(&mut buf)` pulls the mix,
    to write it to a file or in tests.
  - `rate()` is the output's sample rate (48 000 on most devices),
    `channels()` its channels (2, or up to 8 on a surround device), and
    `backend()` names the output (`"coreaudio"`, `"wasapi"`, `"alsa"`,
    `"aaudio"`, `"webaudio"`, `"null"`).
  - `stats()` counts the frames the output pulled, its callbacks, the voices
    playing and any music underruns.
- **`Sound`** is decoded audio in memory, mono or stereo `f32`, shared by
  every voice playing it (cloning is cheap). Make one with:
  - `Sound::decode(bytes)`, at the file's own rate, or `Audio::load(bytes)`,
    converted to the output's rate with a windowed-sinc filter so it plays
    without per-sample conversion;
  - `Sound::from_samples(rate, channels, samples)`;
  - the synthesizer: `Tone::new(Waveform::Square, 880.0, duration)` with a
    pitch slide (`sweep_to`), attack, release and volume, rendered with
    `render(rate)`; `Sound::tone` for a plain note; `note_frequency(midi)`.
    Waveforms: sine, square, triangle, sawtooth, and noise (random values
    held for half a period, so a falling sweep is an explosion).
  - `Sound::concat`, `Sound::mix`, `gain`, `resampled`, `to_stereo`, and
    `to_wav` (16-bit PCM) to build longer sounds out of short ones.
- **`Audio::play(&sound, PlayParams)`** starts a **`Voice`**. `PlayParams`
  has a `volume` (linear: 1 as recorded), a `pan` (-1 left to 1 right), a
  `speed` (2 is twice as fast and an octave up), a `tempo` (2 is twice as
  fast at the same pitch: see [Tempo](#tempo)), `looping`, the `group`, and
  a `fade_in`. The voice handle can `stop()` (over 5 ms), `fade_out(d)`,
  `fade_to(volume, d)`, `set_volume`, `set_pan`, `set_speed`, `set_tempo`,
  `pause()`, `resume()`, and tell whether it `is_playing()` or
  `is_paused()`.
  `PlayParams::paused(true)` starts it held at its first frame until
  `resume()`, to start it with something else.
  `position()` says where in its sound it is (as of the output's last
  buffer; for streamed music, the time played since it started), and
  `seek(at)` jumps there, for a player's elapsed time and seek bar (sounds
  played from memory only; streamed music ignores it). Dropping the handle
  leaves the sound playing to its end.
- **`Audio::play_music(bytes, MusicParams)`** streams: a worker thread
  decodes a little ahead of what plays (about 0.7 s) into a lock-free ring,
  so a long track never sits decoded in memory. `loop_points(start, end)`
  loops between two times: the first pass plays from the top, so an intro
  can come before the loop. Music plays in `Group::MUSIC` unless told
  otherwise, and returns a `Voice` like any sound.
- **`Audio::play_stream(rate, channels, PlayParams)`** plays sound the app
  decodes itself, written into a `StreamWriter` as it comes: see
  [below](#sound-the-app-decodes).
- **Groups.** Every voice plays in one. `Group::MASTER` scales all of them;
  `Group::MUSIC` and `Group::EFFECTS` (the default for `play`) are built in;
  `audio.group("voices")` makes another (up to 32 in all). Each has a
  volume (`set_volume`, `volume`) and can be held on its own
  (`pause_group`, `resume_group`), say the effects under a pause menu while
  its music plays on. `pause_all` and `resume_all` hold everything;
  `stop_all(fade)` ends every voice.

**Pan.** A mono sound pans at constant power: each side at −3 dB (0.707) in
the centre, all on one side at the edge. A stereo sound pans as a balance:
both sides at full in the centre, the far side fading out as it moves. On
a surround device both play in the front left and right (a mono sound
isn't moved to the centre speaker); a stream of more channels plays them
where they stand and isn't panned.

**Rate and speed.** A sound at another rate than the output's, or at a speed
other than 1, is converted as it plays with cubic (Catmull-Rom)
interpolation; at matching rates and speed 1 the output is the sound's
samples exactly. For the best quality load effects with `Audio::load`.

### Tempo

`PlayParams::tempo` and `Voice::set_tempo` play a voice faster or slower
at its own pitch, from 0.25 to 4: a podcast at 1.5, a video at 2 (its
player's playback rate, see [video.md](video.md#playback-rate)), music
slowed down to practise along. Any voice takes it: a sound, streamed
music, a stream the app writes.

It's a time-stretch (WSOLA, as SoundTouch's `TDStretch`), in the voice on
the audio thread, before the rate conversion: the sound is cut into
sequences of 40 ms laid end to end with a 10 ms crossfade, each taken
from where the tempo puts it give or take 15 ms, at the offset where its
start looks most like the continuation of the last one (the highest
normalized cross-correlation, found coarsely and then to the frame), so
the waveforms line up across the joins. At 2 each 30 ms heard skips 30 ms
of the sound; at 0.5 each 15 ms of it is heard twice. Its samples are never
resampled, so the pitch stays. A change of tempo takes effect at the next
sequence (within 30 ms), and a voice that never had one asked for plays
exactly as before (it gets a stretcher, made on the thread that asks,
the first time it does). Back at 1 it plays the sound through again,
exactly, from where the last sequence was taken.

The voice's `position()` and a stream's clock count the sound's own time,
which moves on at the tempo, smoothly through each sequence: what is
heard is up to 15 ms off it (the offset each sequence was taken at), and
it steps forward by that much where the tempo goes back to 1. The clock
moves on between two of the device's buffers at the tempo too.

It costs about 3 million multiply-adds a second of sound at 48 kHz (the
cross-correlations: every fourth offset of the window over every other
frame of the crossfade, then seven offsets over all of it, each 30 ms),
on the audio thread; not measured. Nobody has listened to it yet: its
tests check the length, the pitch and the joins, not how speech and music
sound through it (WSOLA smears transients a little at the joins, and
echoes far from 1).

### The limiter

Voices add up, and where the mix would go past full scale
(many loud voices at once, surround folded down to stereo) a limiter turns
every channel down together rather than clipping: to full scale at the
loudest frame, in a straight line over the millisecond before it (the
mixer has the whole 256-frame block before it hands it over, so it looks
that far ahead), and back up over about a tenth of a second. A mix that
stays within full scale passes exactly as it is. An over in the first
millisecond of a block after a quiet one comes down at once, and the
output is clamped to full scale after it all. It still squashes a mix
that's always too loud: keep effect volumes below 1 when a lot plays
together.

## Sound the app decodes

An app whose sound arrives as a stream (AAC from a video service's
segments, a call, an emulator's or a synthesizer's output, speech) decodes
it itself and writes the samples into a stream the mixer plays, a voice
like any other: in its group, at its volume, held with the app in the
background, converted to the output's rate as it plays.

```rust,no_run
use std::time::Duration;
use stipple::audio::{Audio, Group, PlayParams};

# fn decode_next() -> Option<Vec<f32>> { None }
let audio = Audio::shared();
// Held until the first picture is ready, so both start together.
let params = PlayParams::default().group(Group::MUSIC).paused(true);
let (voice, mut writer) = audio.play_stream(48_000, 2, params);
let clock = writer.clock(); // for the code that draws

std::thread::spawn(move || {
    while let Some(chunk) = decode_next() {
        let mut rest = &chunk[..]; // interleaved, two samples a frame
        while !rest.is_empty() && !writer.is_closed() {
            let taken = writer.write(rest); // what there's room for
            rest = &rest[taken..];
            if !rest.is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    writer.end(); // what's written plays out, then the voice ends
});

voice.resume();
// Each frame: the time being heard, which the picture follows.
let heard = clock.played().saturating_sub(audio.output_latency());
```

- **Writing.** `write(&samples)` takes interleaved `f32`, `channels` a
  frame, as many whole frames as there's room for, and returns how many
  samples it took; it never waits. The stream holds about a second
  (a power of two of frames: 65 536 at 44.1 and 48 kHz), and
  `free_frames()` says how much of it is free: that's the back-pressure,
  and a decoder that waits for room decodes as the sound plays rather
  than ahead of it. `buffered()` is what's written and not yet taken. A
  mono stream pans as a mono sound does (−3 dB each side in the centre);
  more than two channels are taken in WAVE's order (L R C LFE Ls Rs Lb Rb;
  3.0, quad, 5.0 and 6.1 for those counts) and play on the device's own
  where it has them, folded down to stereo where it hasn't
  ([Channels](#channels)). Samples that aren't numbers play as silence.
- **The end.** `end()`, or dropping the writer, lets what's written play
  out; then the voice ends. A voice that's stopped (`Voice::stop`,
  `stop_all`) closes its writer: `is_closed()` turns true and `write`
  takes nothing.
- **Running dry.** While the writer is behind, the voice plays silence and
  goes on when frames come. Once something has played, that's an underrun
  (counted in `Audio::stats()`); the silence before the first frame, or
  after a flush, isn't.
- **The clock.** `writer.clock()` gives a `StreamClock` (cheap to clone,
  read from any thread): `played()` is the time into the stream the output
  has taken, the stream's own frames, so silence (running dry, a pause of
  the voice, its group or the mixer, a stopped output) doesn't count.
  Between two of the device's buffers it moves on with the time, as far as
  the last buffer went. Less `Audio::output_latency()`, it's what is being
  heard ([below](#latency)). `Voice::position()` says the same.
- **A flush** (`flush(position)`: a seek, a change of channel) drops what's
  written and not yet taken, and its room is free at once, even while the
  voice is held. It doesn't click: the last frame heard fades to silence
  over 5 ms while the frames written next rise from silence over as long (the
  same happens where the stream ran dry). `position` is where the stream now
  stands: the clock reads it at once and goes on from there as the new
  frames play. A voice held while it's flushed starts exactly on the first
  new frame, with no fade.
- **Starting held.** `PlayParams::paused(true)` holds the voice at its first
  frame: write some, and `resume()` it when the first picture shows.
  `looping` doesn't apply (a stream has no end to go back from); the other
  `PlayParams` do, `speed` and `tempo` included (the stream is then taken
  faster or slower than real time, and its clock with it).

On the web, which has no threads, the app writes from a timer or its
frame, on the page's main thread, as `audiostream` does (every 20 ms; the
script processor takes 1024 frames at a time).

## Formats

| Format | Without features | With `audio` |
|---|---|---|
| WAV: 8/16/24/32-bit PCM, 32/64-bit float | ✅ | ✅ |
| Ogg Vorbis | ❌ | ✅ |
| MP3 | ❌ | ✅ |
| FLAC | ❌ | ✅ |
| Ogg Opus | ❌ | ✅ (always 48 kHz) |
| AAC: ADTS (`.aac`), MP4 (`.m4a`); AAC-LC, HE-AAC, HE-AAC v2 | ❌ | ✅ |
| AC-3 and E-AC-3: their elementary streams (`.ac3`, `.ec3`), MP4 | ❌ | ✅ |

The `audio` Cargo feature brings oxideav's pure-Rust decoders
(`oxideav-basic`, `-ogg`, `-vorbis`, `-mp3`, `-flac`, `-opus`, `-aac`,
`-ac3`) and its MP4 demuxer (`oxideav-mp4`, for `.m4a`, which may hold the
others' codecs too). It's off by
default since they add compile time; the output, the mixer, the synthesizer
and plain WAV need nothing (with the feature, a WAV file the built-in reader
turns down goes to oxideav-basic's). Compressed WAV encodings (ADPCM, µ-law)
aren't decoded. The format is recognized from the bytes, not a file name. The rate and the channels are the decoder's, from its first frame:
HE-AAC comes out at twice the rate of its core, which is what an
implicitly signalled file's header says, and HE-AAC v2 in stereo from a
mono core (a stream whose channels change partway is decoded in stereo).
An M4A's edit list cuts the AAC or AC-3 encoder's priming from the start
(ADTS and AC-3's elementary streams have none to say how much). AC-3 and
E-AC-3 decode every channel of the stream's first program, E-AC-3's
dependent substreams included (7.1's back pair), to `f32`: their decoder
mixes nothing down (Stipple folds them down as it does the others'
channels, below), and applies the stream's dynamic range words (A/52's
line mode, as ffmpeg's decoder does by default), not its dialogue
normalization. Decoding a format the build can't is an
`AudioError::Unsupported`, damaged data an `AudioError::Decode`.

**More than two channels** keep their places: streamed music (and a
video's sound, and a stream the app writes) plays each on the device's
speaker of the same place where it has one, and folds the rest down
([Channels](#channels)). A `Sound` is mono or stereo, so `Sound::decode`
folds them down to stereo as it decodes. Where the channels stand is the
decoder's word where it gives one (AAC's layout, from its configuration
or its program config element), the stream's own (AC-3's: its
syncframes' headers, the coding mode and the LFE, and E-AC-3's dependent
substreams' channel maps, read as the decoder is sent them; its frames
don't say), a WAVE file's channel mask (`WAVE_FORMAT_EXTENSIBLE`), else
the order the codec puts them in:
Vorbis's for Vorbis and Opus (L C R, then the surrounds, the LFE last),
WAVE's for the rest (L R C LFE Ls Rs Lb Rb; 3.0, quad, 5.0 and 6.1 for
three, four, five and seven channels). Up to eight are kept; more are
folded into 7.1 as they're decoded (the heights into the ear-level
speakers below them), and of more than eight in no layout anyone states,
the first two play as the left and the right.

Decode speed matters for streamed music in debug builds: Vorbis, MP3 and
FLAC decode many times faster than real time; Opus only a few times faster
in a release build, so prefer Vorbis for long music.

## Channels

The mixer fills as many channels as the device has, up to eight, where it
says where they stand and a front left and right are among them: a 5.1
receiver's six, a 7.1 one's eight. Each output asks its own way:

| Output | Asks | Where it says nothing |
|---|---|---|
| Core Audio, macOS | the device's `kAudioDevicePropertyPreferredChannelLayout` (its channel descriptions, a channel bitmap or an MPEG layout tag), in the device's channel order; unused channels after the last known one dropped | stereo |
| Core Audio, iOS | where the `AVAudioSession`'s route takes more than two (`maximumOutputNumberOfChannels`: HDMI, AirPlay to a receiver), the session asked for as many, up to eight (`setPreferredOutputNumberOfChannels:error:`), then the channels it gives (`outputNumberOfChannels`) as the route's outputs label them (their channel descriptions' `channelLabel`), in order; unlabelled channels after the last labelled one dropped | stereo, the preference given back |
| WASAPI | the mix format's channel mask (`WAVEFORMATEXTENSIBLE`), the stream then opened with it | stereo |
| ALSA | `snd_pcm_query_chmaps`: the map with the most speakers known; the PCM opened with that many channels must then say it has them (`snd_pcm_get_chmap`), else it's opened again in stereo (a plugin between, `plug` into a stereo `dmix`, would mix them down its own way). Not in a static fullrust build | stereo |
| AAudio | a stream opened without a channel count (AAudio picks the device's), its count and, from API 32, its channel mask (Android's 5.1 or 7.1 with back surrounds before); the stream is opened with them and must say it has them | stereo |
| Web Audio | the destination's `maxChannelCount`: 6 or more plays 5.1 (L R C LFE SL SR), 4 or 5 quad, which `stipple.js` has the destination take with the "speakers" interpretation (an older `stipple.js` asks for nothing) | stereo |
| null, offline | — | stereo |

`AudioOptions::stereo` (or `STIPPLE_AUDIO=stereo` in the environment)
keeps it to stereo whatever the device says.

On a surround device a stereo sound plays in the front left and right and
a mono one centred between them, as on a stereo device (nothing is spread
to the other speakers); a surround stream plays each channel on the
speaker of its place. A channel whose speaker the device hasn't goes to
the nearest it has: a side pair into a back pair, or the other way round,
as it is; a centre at −3 dB into the front left and right; a back centre
at −3 dB into a back or side pair, else at −6 dB into the fronts; the
inner fronts and the wides into their front side; a height channel at
−3 dB into the ear-level speaker below it; a second LFE into the LFE, and
the LFE, where there's none, dropped. On a stereo device that is ITU-R
BS.775's fold-down of 5.1: `L + 0.707 C + 0.707 Ls` on the left.

**The fold-down's level.** It isn't scaled down so that a frame of every
channel at full scale stays within it (which would make it `0.414 L +
0.293 C + 0.293 Ls`, and a film's front-only sound 7.7 dB quieter than a
stereo source next to it). That's what the Web Audio specification's
"speakers" down-mix does (`L + 0.7071 (C + SL)`, clipping left to what
plays it), and ffmpeg's resampler for float output (it normalizes the
matrix only where the output or its working format is integer, which
can't go past full scale); Apple's and Windows' system down-mixes aren't
documented as a matrix. For an app that mixes its interface's sounds with
a video's, a film's dialogue in the centre comes out as loud as it would
from a stereo track, and the [limiter](#the-limiter) takes the rare frame
where every channel peaks at once. A `Sound::decode`d surround file is
folded the same way, so its samples can go past ±1 (`to_wav` clamps).

**Changing device.** The channels are the device's as the output opens.
WASAPI keeps them when the default device changes, and the audio engine
maps them onto the new one's by their mask (folding down where it has
fewer); AAudio opens its stream again with them; macOS's output unit
follows the system's default output, handing it the channels in order,
so while that is a device without the same speakers the mix is folded
into its first two channels, a stereo device's left and right (a
listener on the default output says when). iOS's RemoteIO unit is
handed them in order the same way whatever the route becomes, so while
the route lacks those speakers (the receiver unplugged) the mix is folded
into the first two; the route change notification says when, and asks
the session for the channels again where a new device takes as many (a
reset of the media services asks again too). None of this has run on a
surround device: it compiles for every target, and what each API's
answer is read into is tested (`src/audio/output/layout.rs`).

## Platforms

| Platform | Output | Rate | Buffer |
|---|---|---|---|
| macOS | AudioToolbox: the default output `AudioUnit`, render callback | the device's | the unit's (512 frames, ~11 ms, usually) |
| iOS | AudioToolbox: the RemoteIO `AudioUnit`; the `AVAudioSession` in the [session kind](#the-audio-session)'s category (ambient for a game) | the session's | the session's |
| Windows | WASAPI, shared mode, event-driven, on a thread of ours (MMCSS "Pro Audio") | the mix format's | 20 ms |
| Linux | ALSA's `default` PCM through `libasound.so.2`, loaded at run time; a thread writes with `snd_pcm_writei` | 48 kHz (ALSA or the sound server converts) | 40 ms |
| Android | AAudio from `libaaudio.so`, loaded at run time (Android 8+), low-latency shared stream, the [session kind](#the-audio-session)'s usage ("game") | the device's | AAudio's burst |
| Web | Web Audio: a `ScriptProcessorNode` in `stipple.js` pulls the mix from the module | the `AudioContext`'s | 1024 frames (~21 ms) plus the browser's |
| none | the null output: a thread pulls the mix in real time and drops it | 48 kHz | — |

On Linux, PulseAudio and PipeWire both provide ALSA's `default` device, so
the ALSA output reaches them. The Linux and Android libraries are loaded when
audio is first opened (through the `dlsym` crate): a program without them
still starts, and plays through the null output. A static, libc-free
[fullrust](platforms/linux.md#static-builds) build plays through ALSA too,
loading the system's libasound through its `ld.so` (except through
PulseAudio, see [there](platforms/linux.md#static-builds)); a static musl build
can't load it, and plays through the null output.

**No device.** When no output opens (no sound card, no `libasound`, Android
before 8, a browser without Web Audio), or `STIPPLE_AUDIO=null` is set in the
environment, the null output plays instead: voices still advance and end on
time, so the game works the same without sound. On the web, with no threads,
nothing advances without an audio context.

**Losing the device.** WASAPI reopens the new default device when the old one
goes (unplugged, the default changed); AAudio reopens its stream when it's
disconnected; ALSA, if it can't recover, carries on like the null output.

**Phones in the background.** Output stops when the app goes to the
background (`Lifecycle::Background`) and starts again when it comes back:
`AudioOutputUnitStop` and the session made inactive on iOS,
`AAudioStream_requestPause` on Android (and the audio focus given back).
Voices hold where they were. Interruptions stop it the same way: see
[the audio session](#the-audio-session).

## The audio session

On a phone the output is shared with the rest of the system, which takes it
away at times: a call comes in, an alarm rings, another app starts playing,
the headphones come out. `stipple::audio::session` says what the app's sound
is, follows those changes, and tells the app. It is the process's, like the
OS's own (`AVAudioSession` on iOS, audio focus on Android), and covers every
`Audio` playing through a device.

With no settings, a game does the right thing: its sound stops while it's
interrupted and starts again by itself when the interruption ends, and it
turns down when the system asks for quieter sound.

```rust,no_run
use stipple::audio::session::{self, Interruption, InterruptionPolicy, SessionKind};

// A music player: other apps' playback stops for ours. Before the first
// `Audio` opens.
session::set_kind(SessionKind::Media);
// After a call, wait for the listener to press play.
session::set_policy(InterruptionPolicy::default().resume(false));
session::on_interruption(|change| match change {
    Interruption::Began => { /* show the play button */ }
    Interruption::Ended { should_resume } => { /* offer to carry on */ }
    Interruption::OutputRemoved => { /* headphones out: the mixers are paused */ }
    _ => {}
});
// The play button:
session::resume();
```

**The kind** (`set_kind`, `kind`) decides how the sound shares the output:

| `SessionKind` | iOS (`AVAudioSession` category) | Android (stream usage, focus asked for) |
|---|---|---|
| `Game` (the default) | ambient: mixes with other apps, follows the silent switch | "game", `AUDIOFOCUS_GAIN`: other players pause, as for games there |
| `Ambient` | ambient | "game", no focus: plays alongside whatever plays |
| `Media` | playback: others stop, the silent switch doesn't mute it | "media", `AUDIOFOCUS_GAIN` |
| `Transient` | playback, ducking others | "assistance sonification", `AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK`: others turn down meanwhile |

Set it before the first `Audio` opens. Set later, the iOS category and the
Android focus follow at once (the focus is given back and asked for again
with the new kind's attributes). An AAudio stream keeps the usage it was
opened with, so when the new kind plays as another usage (`Game` and
`Ambient` share one) the open outputs' streams are opened again as it: the
new stream is opened while the old one plays and started as soon as the old
one is closed, a gap of a few milliseconds, and the mix carries on from
where it was (stopped, if the output is). Should the new stream not open,
the old one plays on. An app whose only sounds are clicks and chimes should be
`Ambient`, or on Android the user's music stops when it opens its output.

**What it reports** (`on_interruption(|change| …)`, for the life of the
process; the callback runs on a thread of the system's, usually the main
one, after the policy has acted, and may call back into the session).
`on_interruption` returns a `HandlerId`, as timers return a `TimerId`: an
app that listens for good ignores it, and a screen or a player that goes
away gives it to `session::remove_handler(id)`, after which its callback
isn't called again and is dropped (a handler can remove itself from inside
its callback). Handlers hear each change in turn, in the order they were
registered; a change one of them causes reaches all of them after the one
being reported.

- `Interruption::Began`: the system took the output. iOS's interruption
  "began"; Android's `AUDIOFOCUS_LOSS_TRANSIENT`, `AUDIOFOCUS_LOSS`, or a
  refused request (a call is going on).
- `Interruption::Ended { should_resume }`: it's over. iOS's "ended", with
  its `ShouldResume` option; Android's `AUDIOFOCUS_GAIN`. Also reported when
  the app comes back to the foreground still interrupted: neither system
  promises an end to every interruption, and the user chose the app again.
  A loss for good (`AUDIOFOCUS_LOSS`: another app started playing) ends only
  that way, or with `session::resume()`.
- `Interruption::Ducked` / `Unducked`: Android's
  `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` and the gain after it. (iOS turns
  other apps down itself and has nothing to report.)
- `Interruption::OutputRemoved`: the output the sound played on is gone and
  it now comes out of another, often the speaker. iOS's route change with
  reason "old device unavailable"; Android's `ACTION_AUDIO_BECOMING_NOISY`.

`is_interrupted()` and `is_ducked()` say where things stand, for a game loop
that would rather ask.

**What it does by itself** is the `InterruptionPolicy` (`set_policy`):

| Field | Default | |
|---|---|---|
| `pause` | `true` | Stop the output while interrupted; voices hold where they were. Off, an Android app plays on without the focus (iOS stops the output itself either way). |
| `resume` | `true` | Start again when an interruption ends with `should_resume`, and on coming back to the foreground. Off, the output waits for `session::resume()`. |
| `duck` | `0.25` | The gain over the master volume while ducked (`Group::MASTER`'s own volume isn't touched); 1 plays on at full volume. |
| `pause_when_unplugged` | `None` | Call `pause_all` on every mixer when the output is removed, which the app undoes with `resume_all`. `None` follows the platforms' convention: pause for `Media`, play on for the others. |

`InterruptionPolicy::manual()` turns all of it off and leaves the app with
the events. `session::resume()` asks for the output back and plays: after
an end the policy or the system left to the app, or a loss for good. Call
it from a play button; it does nothing when nothing is interrupted, and if
the system refuses (the call is still going on) `Began` is reported again.

The output stopping for an interruption is apart from the mixer's own
pauses: a `pause_all` or `pause_group` made meanwhile is still in force when
the output starts again. An interruption that ends while the app is in the
background starts nothing until it comes back.

A kind set while an output is open goes the same way: the machine has the
outputs reopened as the new usage, then the focus asked for as the new kind.

**iOS** also hears `AVAudioSessionMediaServicesWereResetNotification` (the
audio server restarted): the category is set again and the output unit made
anew, at the mixer's rate.

**Elsewhere** (the desktops, the web) there is no session: the settings are
kept and nothing interrupts.

**What was run.** The policy is a state machine apart from any platform
(`audio::session::Machine`), unit-tested on the host: interruptions begun
and ended, nested, with and without resume, ducking, the background before,
during and after, each kind's focus, and a kind changed while an output is
open (playing, interrupted, ducked, in the background). On Android, on an API 34 emulator,
`examples/audiodemo/test-on-device.sh` checks the focus is granted, an
incoming call (`adb emu gsm call`) is a transient loss that pauses the
AAudio stream and resumes it on hanging up, and going home gives the focus
back and returning asks again; a loss for good, a duck (another process
asking for the focus through `AudioManager`) and the "becoming noisy"
broadcast were tried by hand on the same emulator. The request below
Android 8 (the stream form) wasn't run. A kind changed while the output is
open was tried by hand on the same emulator (audiodemo with a thread setting
`Media`, `Transient`, `Ambient` and `Game` in turn, which isn't in the
example): `dumpsys audio` showed the app's AAudio player change to
`USAGE_MEDIA`, `USAGE_ASSISTANCE_SONIFICATION` and `USAGE_GAME`, started
each time (or left unstarted while the output was stopped), and the focus
stack's entry take the new kind's attributes and gain; `set_kind` returned
3 to 6 ms later, the reopen included. Nobody listened to the gap.

On iOS the [simulator test](#ios-interruptions) posts synthetic notifications.
An incoming call and audible playback after it still need a device check.

## Latency

A sound starts at the output's next buffer: within about 10 ms on macOS and
iOS, 20 ms on Windows, 40 ms on Linux (plus the sound server's own
buffering), a few milliseconds on Android with a low-latency path, and
roughly 30–60 ms on the web (the script processor's buffer and the
browser's). Streamed music starts at once: a first stretch is decoded on the
calling thread before `play_music` returns.

A video's sound ([video.md](video.md#sound)) is one more streamed voice, in
a group named `"video"`. The video shows its frames against what the
output has played of that voice, less the output's latency, so the picture
waits whenever the output does: a paused group, the app in the background,
an interruption.

**The output's latency** (`Audio::output_latency()`) is how long after the
output asks the mixer for a buffer that buffer's start is heard, as far as
the output can tell: a video's clock, and the app's own picture shown with
a [stream it writes](#sound-the-app-decodes), subtract it from what the
output has taken. Each output works it out as it plays, so it follows a
change of device (ask each time; it's cheap):

| Output | Latency |
|---|---|
| ALSA | `snd_pcm_delay` as each period is asked for (while the device runs), smoothed over the last periods; the buffer's size until then. Through PipeWire's or PulseAudio's `default` it counts what the server holds: 51 ms on the machine it was run on, where the buffer is 40 ms |
| WASAPI | the frames still queued in the client's buffer as each buffer is filled, plus `IAudioClient::GetStreamLatency`, smoothed |
| AAudio | from the stream's timestamps (`AAudioStream_getTimestamp`: a frame and when it was played, against the frames written), taken in the data callback four times a second and smoothed; the buffer's size until the stream has a timestamp |
| Core Audio, macOS | the output device's buffer, safety offset and latency and its first stream's latency (the HAL's properties), at the device's rate; asked again after a second |
| Core Audio, iOS | the `AVAudioSession`'s `outputLatency` plus its `IOBufferDuration`; asked again after a second |
| Web Audio | from each callback to its buffer's `playbackTime`, plus the context's `baseLatency` and `outputLatency` where the browser has them (`stipple.js` hands it to the module before each buffer; an older `stipple.js` gives none) |
| null, offline | none |

ALSA's was run (muted), and AAudio's on the API 34 emulator with no host
audio (`videoplayer_android`: after each start of its voice the picture
ran about 0.17 s behind the frames the output had asked for, where
`dumpsys media.audio_flinger` gives the track a latency of 170 to 181 ms;
the figure itself wasn't printed). WASAPI's and Core Audio's compile
for their targets and have never run: a call that fails, or a value that
can't be one (above two seconds), leaves the latency at what it was, zero
at first. The web's hasn't run either. None has been checked against what
is heard.

## Threads at exit

The mixer's own threads (ALSA's and WASAPI's writers, the null output's)
are joined when the last `Audio` is dropped; `Audio::shared()` is never
dropped, and its thread ends with the process. A streamed voice's decoder
thread is told to stop when the voice ends or is stopped and ends within
10 ms; it isn't waited for, and it runs nothing but Stipple's decoders
over the track's bytes, so a process may leave while it is still there. A
video's is waited for ([video.md](video.md#closing)), since it reads the
video's file. A stream the app writes has no thread of Stipple's: the
app's own threads write it.

## The web and autoplay

Browsers keep audio silent until the user interacts with the page. The first
`Audio::new` (or `Audio::shared`) makes the page's `AudioContext`, which
starts suspended; `stipple.js` resumes it on the first click, tap or key
press anywhere on the page. Sounds played before that are mixed but not
heard, so start music from a "press to start" screen or a button. The
module has no threads, so streamed music is decoded on the page's main
thread as the browser asks for audio.

## Testing

`Audio::offline(rate)` and `render` give a mixer with no device, rendered
on demand: the mixer's tests use it to check mixing, the pan law, group
volumes, looping, fades, rate conversion, streaming with loop points and
voices ending, exactly; surround folds down with BS.775's gains, not
scaled (5.1, 7.1, 3.0, quad, a stated 4.0, Vorbis's order, a WAVE file's
channel mask), through a WAVE file, a stream the app writes and ffmpeg's
4.0 AAC (whose stated layout isn't WAVE's quad). A 5.1 offline mixer (the
crate's own, as a 5.1 device's) plays a mono and a stereo sound in the
fronts, 5.1 streams and music on their own channels and 7.1's back pair
in the sides, exactly; the routes onto quad, 5.1 and 7.1 and what each
output API's answer is read into (Core Audio's layouts, an iOS route's
labels, a Windows mix format, ALSA's channel maps, AAudio's count and
mask, Web Audio's channel count) are checked on their own, and so is the limiter (a mix within full
scale exactly as it was, an over brought to full scale smoothly and the
gain back, the channels together). AC-3 and E-AC-3 (ffmpeg's encoders,
the commands beside the tests): their headers read into places (5.1, 3/1,
2/0 with an LFE, 7.1 by a dependent substream's channel map, substreams
that replace channels and that extend the program, a map that doesn't
fit), a frame fitted by its channel count, an AC-3 stream decoded at its
level and pitch, 5.1 E-AC-3 folded down by where its channels stand and
played as music on a 5.1 mixer, each channel on its own (the LFE at its
own pitch). Streams the app writes are tested the
same way:
exact playback, back-pressure, the end, starting held, the clock across
rates and pauses, flushes while playing, while held and before the first
frame, and no step at a flush or where it ran dry larger than a 440 Hz
sine's own. The tempo's tests (`src/audio/stretch.rs`, and through the
mixer in `stream_tests.rs`) stretch a sine at 0.25 to 4: its length scales
by the tempo (within what's left at the end, which plays as it is), its
pitch from its zero crossings stays within 1 % (a 440 Hz and a 2.5 kHz
tone), no join steps more than the sine itself does, the position moves
on at the tempo frame by frame and through changes of tempo without
going back, and a stream's clock and a sound's position follow it. `audiostream --selftest` plays one on the real output: held,
then its clock against real time with the writer on another thread, a
flush, a pause, the end to the last frame and a stop (CI runs it on the
null output and through ALSA).
`audiodemo --selftest` opens the real output, plays
for half a second and checks the output pulled about as many frames as that
takes (`--expect-backend alsa` also checks which output opened), then
interrupts the session in the system's place (`session::simulate`, hidden
from the docs) and checks the output stops, starts again and reports both.

### iOS interruptions

With an iPhone simulator booted, the library test sends interruption,
route-change and media-services-reset notifications through Foundation to
the same observers that listen to `AVAudioSession` on a phone. A silent
output lets it check the pause and resume decisions, the mixer's separate
pause and the app callbacks without a sound device.

```sh
CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUNNER="xcrun simctl spawn booted" \
  cargo test --lib --target aarch64-apple-ios-sim -- \
  audio::output::coreaudio::ios::tests::session_notifications --exact
```

To check system delivery and RemoteIO on an iPhone, set up
[development signing](packaging.md#ios) for the bundle ID in
[`package.toml`](../examples/audiodemo/package.toml). Set `DEVICE` to the
phone's identifier from `xcrun devicectl list devices`.

```sh
tools/package/cargo-stipple ios --example audiodemo --config examples/audiodemo/package.toml
xcrun devicectl device install app --device "$DEVICE" "target/stipple-package/ios/Stipple Audio.app"
xcrun devicectl device process launch --device "$DEVICE" --console com.karpeleslab.stipple.audio
```

1. Turn off silent mode. Check the output line says `coreaudio` and the tune plays.
2. Call the phone while the demo is in the foreground. Check the sound stops
   and the console prints `audiodemo: session Began`.
3. Decline the call and look for `audiodemo: session Ended`. With
   `should_resume: true` the tune should continue from where it stopped.
   With `false` it should stay silent until you tap **Resume music**.

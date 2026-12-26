#!/usr/bin/env bash
# Clips for stipple::video's software decoders and AAC sound, made with the
# runner's ffmpeg (and fdkaac, for HE-AAC, where it installs), and the
# manifest the ignored test `video::tests::clips_made_by_ffmpeg_decode`
# reads (STIPPLE_VIDEO_CLIPS=DIR):
#
#   video FILE WIDTH HEIGHT FRAMES FPS SPAN
#                                        every frame decoded in software, its
#                                        size and time (the last SPAN seconds
#                                        after the first, as ffprobe reads the
#                                        file's times); frames 0 and FRAMES/2
#                                        against ffmpeg's (FILE.ref0.rgb,
#                                        FILE.refmid.rgb: rgb24)
#   audio FILE RATE CHANNELS SECONDS TOL its audio track as a video plays it
#   music FILE RATE CHANNELS SECONDS TOL as Sound::decode (play_music) reads it
#
# The picture is testsrc2 (colors, moving), tagged and converted as BT.709
# limited range so both decoders' pictures mean the same colors; the sound a
# 440 Hz sine. Usage: video-clips.sh DIR
set -euo pipefail
out=${1:?usage: video-clips.sh DIR}
mkdir -p "$out"
cd "$out"
: > clips.txt
ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }

encoders=$(ffmpeg -hide_banner -encoders 2>/dev/null)
has() { grep -q " $1 " <<<"$encoders"; }

# The picture's source: 720p and 1080p, two seconds at 30 fps, and one.
p720=(-f lavfi -i "testsrc2=size=1280x720:rate=30:duration=2")
p720short=(-f lavfi -i "testsrc2=size=1280x720:rate=30:duration=1")
p1080=(-f lavfi -i "testsrc2=size=1920x1080:rate=30:duration=2")
bt709=(-vf "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"
  -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv)
sine=(-f lavfi -i "sine=frequency=440:sample_rate=48000:duration=2")
frag=(-movflags +frag_keyframe+empty_moov+default_base_moof)

# FILE W H FRAMES FPS: the manifest line and ffmpeg's frames 0 and FRAMES/2.
video() {
  local f=$1 w=$2 h=$3 n=$4 fps=$5 span
  # The frames' own times, not N/FPS: an encoder may make one frame longer
  # (SVT-AV1's first lasts 840 of 15360ths in fragmented MP4, not 512).
  span=$(ffprobe -v error -select_streams v -show_entries packet=pts_time -of csv=p=0 "$f" |
    grep -v N/A | sort -g | awk 'NR == 1 { a = $1 } { b = $1 } END { if (NR) printf "%.4f", b - a }')
  echo "video $f $w $h $n $fps $span" >> clips.txt
  local conv="scale=in_color_matrix=bt709:in_range=tv,format=rgb24"
  ff -i "$f" -vf "select=eq(n\,0),$conv" -frames:v 1 -f rawvideo "$f.ref0.rgb"
  ff -i "$f" -vf "select=eq(n\,$((n / 2))),$conv" -frames:v 1 -f rawvideo "$f.refmid.rgb"
  echo "made $f: $(ffprobe -v error -select_streams v -show_entries stream=codec_name,profile,pix_fmt,width,height -of csv=p=0 "$f")"
}

# H.264 High, B-frames, 720p: MP4 (with AAC-LC) and fragmented MP4.
x264=(-c:v libx264 -preset veryfast -profile:v high -bf 3 -g 30)
ff "${p720[@]}" "${sine[@]}" "${bt709[@]}" "${x264[@]}" -c:a aac -b:a 128k -ac 2 h264-720p.mp4
video h264-720p.mp4 1280 720 60 30
echo "audio h264-720p.mp4 48000 2 2.0 0.05" >> clips.txt
ff "${p720[@]}" "${sine[@]}" "${bt709[@]}" "${x264[@]}" -c:a aac -b:a 128k -ac 2 "${frag[@]}" h264-720p-frag.mp4
video h264-720p-frag.mp4 1280 720 60 30
echo "audio h264-720p-frag.mp4 48000 2 2.0 0.08" >> clips.txt

# HEVC Main 1080p (hvc1, with AAC-LC), and Main 10 720p (hev1, fragmented).
if has libx265; then
  x265=(-c:v libx265 -preset ultrafast -x265-params "keyint=30:bframes=3:log-level=error")
  ff "${p1080[@]}" "${sine[@]}" "${bt709[@]}" "${x265[@]}" -tag:v hvc1 -c:a aac -ac 2 hevc-1080p.mp4
  video hevc-1080p.mp4 1920 1080 60 30
  echo "audio hevc-1080p.mp4 48000 2 2.0 0.05" >> clips.txt
  if ff "${p720short[@]}" -vf "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p10le" \
    -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv \
    "${x265[@]}" -profile:v main10 "${frag[@]}" hevc-720p-main10-frag.mp4; then
    video hevc-720p-main10-frag.mp4 1280 720 30 30
  else
    echo "::warning title=video clips::this libx265 makes no Main 10"
  fi
else
  echo "::warning title=video clips::no libx265 in this ffmpeg: no HEVC clips"
fi

# AV1 1080p in fragmented MP4 (as CMAF segments are), with AAC-LC.
if has libsvtav1; then
  av1=(-c:v libsvtav1 -preset 10 -g 30)
elif has libaom-av1; then
  av1=(-c:v libaom-av1 -cpu-used 8 -row-mt 1 -g 30)
else
  av1=()
  echo "::warning title=video clips::no AV1 encoder in this ffmpeg: no AV1 clips"
fi
if ((${#av1[@]})); then
  ff "${p1080[@]}" "${sine[@]}" "${bt709[@]}" "${av1[@]}" -c:a aac -ac 2 "${frag[@]}" av1-1080p-frag.mp4
  video av1-1080p-frag.mp4 1920 1080 60 30
  echo "audio av1-1080p-frag.mp4 48000 2 2.0 0.08" >> clips.txt
fi

# VP9 (libvpx-vp9) 720p in WebM, two-pass so it has hidden alternate
# reference frames in superframes, and the same remuxed into MP4 (`vp09`
# with its `vpcC` record). No sound: the picture is what's checked.
if has libvpx-vp9; then
  vp9=(-c:v libvpx-vp9 -b:v 1M -g 30 -auto-alt-ref 1 -lag-in-frames 16 -deadline good -cpu-used 4 -row-mt 1)
  ff "${p720[@]}" "${bt709[@]}" "${vp9[@]}" -pass 1 -passlogfile vp9-pass -an -f null -
  ff "${p720[@]}" "${bt709[@]}" "${vp9[@]}" -pass 2 -passlogfile vp9-pass -an vp9-720p.webm
  rm -f vp9-pass*.log
  video vp9-720p.webm 1280 720 60 30
  ff -i vp9-720p.webm -c copy vp9-720p.mp4
  video vp9-720p.mp4 1280 720 60 30
else
  echo "::warning title=video clips::no libvpx-vp9 in this ffmpeg: no VP9 clips"
fi

# AAC on its own: ADTS and M4A, as play_music reads them.
ff "${sine[@]}" -c:a aac -ac 2 -f adts aac-lc.aac
echo "music aac-lc.aac 48000 2 2.0 0.08" >> clips.txt
ff "${sine[@]}" -c:a aac -ac 1 aac-lc.m4a
echo "music aac-lc.m4a 48000 1 2.0 0.05" >> clips.txt

# HE-AAC (SBR) and HE-AAC v2 (SBR and PS) from fdkaac: in M4A, whose
# configuration signals them, and from ADTS into MP4 (the configuration
# made from ADTS's header says AAC-LC at the core's rate: SBR and PS found
# in the stream). Twice the core's rate; v2 stereo from a mono core.
#
# A libfdk-aac built without SBR and PS (as the patent-free fdk-aac-free
# is) turns those profiles down ("ERROR: unsupported profile"): each that
# won't encode is left out with a warning.
if command -v fdkaac >/dev/null; then
  ff "${sine[@]}" -ac 2 -c:a pcm_s16le sine.wav
  if fdkaac -S -p 5 -b 48000 -G 1 -o he-aac.m4a sine.wav; then
    echo "music he-aac.m4a 48000 2 2.0 0.1" >> clips.txt
    echo "audio he-aac.m4a 48000 2 2.0 0.1" >> clips.txt
  else
    echo "::warning title=video clips::this fdkaac makes no HE-AAC (no SBR in its libfdk-aac)"
  fi
  if fdkaac -S -p 29 -b 32000 -G 1 -o he-aac-v2.m4a sine.wav &&
    fdkaac -S -p 29 -b 32000 -f 2 -o he-aac-v2.aac sine.wav; then
    echo "music he-aac-v2.m4a 48000 2 2.0 0.1" >> clips.txt
    echo "music he-aac-v2.aac 48000 2 2.0 0.25" >> clips.txt
    ff -i he-aac-v2.aac -c copy -bsf:a aac_adtstoasc he-aac-v2-implicit.mp4
    echo "audio he-aac-v2-implicit.mp4 48000 2 2.0 0.25" >> clips.txt
    ff -i he-aac-v2-implicit.mp4 -c copy "${frag[@]}" he-aac-v2-implicit-frag.mp4
    echo "audio he-aac-v2-implicit-frag.mp4 48000 2 2.0 0.25" >> clips.txt
  else
    echo "::warning title=video clips::this fdkaac makes no HE-AAC v2 (no PS in its libfdk-aac)"
  fi
else
  echo "::warning title=video clips::no fdkaac: no HE-AAC clips"
fi

echo "--- clips.txt"
cat clips.txt

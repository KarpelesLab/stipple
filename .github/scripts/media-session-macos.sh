#!/usr/bin/env bash
# mediasession in macOS's Now Playing, as MediaRemote (Control Center's
# source) reports it, and commands sent through it (the Swift helper,
# .github/scripts/media-session-macos.swift):
#
#   bash .github/scripts/media-session-macos.sh target/release/examples/mediasession
#
# The app plays for 40 seconds. Checks: the now-playing info has its title,
# artist, album and duration; a toggle and a next sent through MediaRemote
# reach the app (MPRemoteCommandCenter) as Toggle and Next, and the info then
# shows the second title. Since macOS 15.4 MediaRemote answers only entitled
# processes: an empty answer there is reported as such (an ::error:: too, the
# step being on trial until a runner shows what it can see).
#
# Then the media keys: a second run posts Play/Pause into the app's own event
# queue as the keyboard's NSEventTypeSystemDefined events
# (STIPPLE_COCOA_MEDIA_KEYS, 2 and 6 seconds in; nothing outside the app sees
# them) and drops its session 4 seconds in: the first press goes to the
# session, the second, with no session, to the app as a key.
set -uo pipefail

app=$(realpath "$1")
out=${OUT_DIR:-visual_output}
mkdir -p "$out"
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
log="$out/mediasession-macos.log"
failed=0

check() {
  local what=$1
  shift
  if "$@"; then
    echo "ok: $what"
  else
    echo "::error::media session (macOS): $what"
    failed=$((failed + 1))
  fi
}
until_true() {
  local n=$(( ${2:-5} * 10 ))
  for _ in $(seq "$n"); do
    eval "$1" && return 0
    sleep 0.1
  done
  return 1
}
heard() { until_true "grep -qF 'mediasession: $1' '$log'"; }

sw_vers
swiftc -o "$work/nowplaying" "$here/media-session-macos.swift" || { echo "::error::the Swift helper didn't build"; exit 1; }
STIPPLE_DEBUG_MEDIA=1 perl -e 'alarm 90; exec @ARGV' "$app" --seconds 40 --play > "$log" 2>&1 &
APP=$!
trap 'kill $APP 2>/dev/null || true' EXIT
check "the session starts" until_true "grep -qF 'mediasession: session started' '$log'" 20
sleep 2
"$work/nowplaying" info | tee "$out/nowplaying-1.txt"
check "Now Playing shows the title" grep -qx "Title=Stipple Overture" "$out/nowplaying-1.txt"
check "the artist" grep -qx "Artist=The Example Ensemble" "$out/nowplaying-1.txt"
check "the album" grep -qx "Album=Pretend Music" "$out/nowplaying-1.txt"
check "the duration" grep -qx "Duration=228" "$out/nowplaying-1.txt"
"$work/nowplaying" send toggle
check "a toggle reaches the app" heard "command Toggle"
"$work/nowplaying" send next
check "next reaches the app" heard "command Next"
sleep 1
"$work/nowplaying" info | tee "$out/nowplaying-2.txt"
check "Now Playing shows the next title" grep -qx "Title=Second Movement" "$out/nowplaying-2.txt"
kill $APP 2>/dev/null || true
wait $APP 2>/dev/null || true
echo "----- mediasession log"
cat "$log"

keys="$out/mediasession-macos-keys.log"
STIPPLE_COCOA_MEDIA_KEYS=2,6 perl -e 'alarm 60; exec @ARGV' "$app" --seconds 9 --drop 4 > "$keys" 2>&1 &
APP=$!
check "the media keys' run ends" until_true "grep -qF 'mediasession: done' '$keys'" 30
pressed() { grep -qF "Cocoa media key: MediaPlayPause $1 repeat=false to $2" "$keys"; }
check "with a session, Play/Pause goes to the session" pressed Pressed "the session"
check "without one, Play/Pause goes to the app as a key" pressed Pressed "the app"
check "and so does its release" pressed Released "the app"
echo "----- mediasession media keys log"
cat "$keys"
if [ "$failed" -gt 0 ]; then
  echo "media session (macOS): $failed checks failed"
  exit 1
fi
echo "media session (macOS): all checks passed"

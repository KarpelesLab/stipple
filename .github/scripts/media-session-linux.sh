#!/usr/bin/env bash
# mediasession's MPRIS player on a private session bus. Run inside
# `dbus-run-session`, with DISPLAY pointing at an X server (Xvfb), gdbus,
# dbus-monitor and playerctl installed:
#
#   dbus-run-session -- bash .github/scripts/media-session-linux.sh target/release/examples/mediasession
#
# The app runs for 40 seconds and drops its session 30 seconds in. Checks:
# - org.mpris.MediaPlayer2.mediasession appears on the bus, with its
#   Identity, and the player's Metadata (title, artist, album, length, a
#   trackid, an artUrl naming a PNG file), PlaybackStatus and Can*;
# - PlayPause, Next, Seek and SetPosition called with gdbus come back to the
#   app as Toggle, Next, SeekForward(5s) and SeekTo(30s) (its log), and the
#   player's properties follow what the app then says;
# - playerctl lists the player, reads its title, and its pause, previous
#   and position commands reach the app;
# - PropertiesChanged and Seeked went out (dbus-monitor);
# - dropping the session takes the name off the bus while the app runs.
#
# Each failed check is an ::error:: line; exits 1 if any failed.
set -uo pipefail

app=$(realpath "$1")
out=${OUT_DIR:-.}
mkdir -p "$out"
log="$out/mediasession-linux.log"
signals="$out/mediasession-signals.log"
name=org.mpris.MediaPlayer2.mediasession
path=/org/mpris/MediaPlayer2
player=org.mpris.MediaPlayer2.Player
failed=0

check() {
  local what=$1
  shift
  if "$@"; then
    echo "ok: $what"
  else
    echo "::error::media session (Linux): $what"
    failed=$((failed + 1))
  fi
}

# Wait up to $2 seconds (default 5) for the shell condition $1.
until_true() {
  local n=$(( ${2:-5} * 10 ))
  for _ in $(seq "$n"); do
    eval "$1" && return 0
    sleep 0.1
  done
  return 1
}

get() {
  gdbus call --session --dest "$name" --object-path "$path" \
    --method org.freedesktop.DBus.Properties.Get "$1" "$2" 2>&1
}
call() {
  local member=$1
  shift
  gdbus call --session --dest "$name" --object-path "$path" --method "$player.$member" "$@"
}
on_bus() {
  gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.ListNames | grep -q "'$name'"
}
heard() { until_true "grep -qF 'mediasession: $1' '$log'"; }
says() { get "$1" "$2" | grep -qF -- "$3"; }

dbus-monitor --session "type='signal',path='$path'" > "$signals" 2>&1 &
MONITOR=$!
STIPPLE_DEBUG_MEDIA=1 timeout 70 "$app" --seconds 40 --drop 30 > "$log" 2>&1 &
APP=$!
cleanup() {
  kill "$MONITOR" 2>/dev/null || true
  kill "$APP" 2>/dev/null || true
}
trap cleanup EXIT

check "the player is on the bus" until_true on_bus 15
check "Identity" says org.mpris.MediaPlayer2 Identity "'mediasession'"
meta=$(get "$player" Metadata)
echo "Metadata: $meta"
check "the title" grep -qF "'xesam:title': <'Stipple Overture'>" <<< "$meta"
check "the artist" grep -qF "'xesam:artist': <['The Example Ensemble']>" <<< "$meta"
check "the album" grep -qF "'xesam:album': <'Pretend Music'>" <<< "$meta"
check "the length" grep -qF "'mpris:length': <int64 228000000>" <<< "$meta"
check "a trackid" grep -qE "'mpris:trackid': <objectpath '/org/stipple/MediaSession/Track[0-9]+'>" <<< "$meta"
art=$(grep -oE "'mpris:artUrl': <'file://[^']+'>" <<< "$meta" | sed -E "s/.*<'file:\/\/([^']+)'>/\1/")
echo "artwork: $art"
check "the artwork is a PNG file" bash -c '[ -n "$1" ] && head -c 8 "$1" | od -An -tx1 | grep -q "89 50 4e 47"' _ "$art"
check "paused at first" says "$player" PlaybackStatus "'Paused'"
check "CanGoNext" says "$player" CanGoNext "<true>"
check "CanSeek" says "$player" CanSeek "<true>"
check "CanControl" says "$player" CanControl "<true>"

call PlayPause > /dev/null
check "PlayPause reaches the app as Toggle" heard "command Toggle"
check "and it plays" until_true "says $player PlaybackStatus \"'Playing'\""
call Next > /dev/null
check "Next reaches the app" heard "command Next"
check "the next title" until_true "get $player Metadata | grep -qF \"'xesam:title': <'Second Movement'>\""
call Seek "int64 5000000" > /dev/null
check "Seek reaches the app as SeekForward(5s)" heard "command SeekForward(5s)"
track=$(get "$player" Metadata | grep -oE "/org/stipple/MediaSession/Track[0-9]+" | head -1)
call SetPosition "objectpath '$track'" "int64 30000000" > /dev/null
check "SetPosition reaches the app as SeekTo(30s)" heard "command SeekTo(30s)"
# (The number after `int64`, not the 64 of its name.)
position() { get "$player" Position | sed -nE 's/.*int64 ([0-9]+).*/\1/p' | head -1; }
check "the position follows" until_true '[ "$(position)" -ge 30000000 ]'

echo "playerctl -l: $(playerctl -l 2>&1 | tr '\n' ' ')"
check "playerctl lists the player" bash -c 'playerctl -l 2>/dev/null | grep -qx mediasession'
check "playerctl reads the title" bash -c '[ "$(playerctl -p mediasession metadata title 2>/dev/null)" = "Second Movement" ]'
playerctl -p mediasession pause
check "playerctl's pause reaches the app" heard "command Pause"
playerctl -p mediasession position 10+
check "playerctl's position 10+ reaches the app" heard "command SeekForward(10s)"
playerctl -p mediasession previous
check "playerctl's previous reaches the app" heard "command Previous"

check "PropertiesChanged went out" grep -q "member=PropertiesChanged" "$signals"
check "Seeked went out" grep -q "member=Seeked" "$signals"

check "the session is dropped" until_true "grep -qF 'mediasession: session dropped' '$log'" 40
check "which takes the player off the bus" until_true "! on_bus" 5
check "while the app runs" kill -0 "$APP"
wait "$APP"
check "the app ends" grep -qF "mediasession: done" "$log"

echo "----- mediasession log"
cat "$log"
echo "----- signals (first 40 lines)"
head -40 "$signals"
if [ "$failed" -gt 0 ]; then
  echo "media session (Linux): $failed checks failed"
  exit 1
fi
echo "media session (Linux): all checks passed"

#!/usr/bin/env bash
# Install audiodemo on an emulator (the one adb talks to; ANDROID_SERIAL picks
# one), start it, and check its audio session follows the audio focus:
#
#   examples/audiodemo/test-on-device.sh audiodemo.apk [log-dir]
#
# The app starts its music and asks for the focus. An incoming call (the
# emulator console's `gsm call`, so this needs an emulator) takes the focus
# for a while: the log must show the transient loss, the output stopping and
# `audiodemo: session Began`, and `dumpsys audio` the AAudio player paused;
# hanging up, the gain, the output starting and `session Ended`. Going home
# gives the focus back (abandoned), and coming back asks for it again.
set -euo pipefail

apk="${1:-audiodemo.apk}"
out="${2:-visual_output}"
pkg=com.karpeleslab.stipple.audio
log="$out/audiodemo-session.log"
mkdir -p "$out"

# Wait until the log has a line matching $1.
logged() {
  for _ in $(seq 1 40); do
    adb logcat -d -s stipple:I > "$log" || true
    grep -qE "$1" "$log" && return 0
    sleep 0.5
  done
  echo "audiodemo: no '$1' in the log" >&2
  tail -20 "$log" >&2
  return 1
}
# The state of the app's player, as the audio service sees it.
player() {
  local pid
  pid="$(adb shell pidof "$pkg" | tr -d '\r')"
  adb shell dumpsys audio | grep "u/pid:[0-9]*/$pid " | grep -o "state:[a-z]*" | head -1
}
expect_player() {
  for _ in $(seq 1 20); do
    [ "$(player)" = "state:$1" ] && return 0
    sleep 0.5
  done
  echo "audiodemo: the player is $(player), not $1" >&2
  return 1
}

adb wait-for-device
adb install -r "$apk" >/dev/null
adb shell am force-stop "$pkg"
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
logged "audio focus granted \(Game\)"
expect_player started
adb shell dumpsys audio | grep -A2 "Audio Focus stack" | grep -q "pack: $pkg"

adb logcat -c
adb emu gsm call 5551234 >/dev/null
logged "audio focus change -2 \(transient loss\)"
logged "audio session: output stopped"
logged "audiodemo: session Began"
expect_player paused
adb emu gsm cancel 5551234 >/dev/null
logged "audio focus change 1 \(gain\)"
logged "audio session: output started"
logged "audiodemo: session Ended \{ should_resume: true \}"
expect_player started

adb logcat -c
adb shell input keyevent KEYCODE_HOME
logged "audio focus abandoned"
expect_player paused
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
logged "audio focus granted \(Game\)"
expect_player started
adb shell am force-stop "$pkg"
echo "audiodemo: the session follows the audio focus"

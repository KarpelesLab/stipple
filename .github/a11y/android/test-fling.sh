#!/usr/bin/env bash
# A row of androiddemo's list (already installed, as
# examples/androiddemo/test-on-device.sh leaves it) activated through the
# accessibility framework while the list glides from a flick is the row the
# app taps:
#
#   .github/a11y/android/test-fling.sh a11yprobe.apk [screenshot-dir] [tries]
#
# The probe's Menu service (build-probe.sh) flicks the list with a gesture of
# its own, towards the middle of its rows, and the moment the gesture ends
# clicks the row the drag brought to the list's middle (ACTION_CLICK, as
# TalkBack's double tap), while the list glides on. Each try must tap the
# row it clicked: the press lands where the row is when the app takes it,
# not where it was a frame or two earlier, when the click came in. Every try
# is reported; a row other than the one clicked fails the check.
#
# A list glides only with animations on (reduced motion has none, and CI's
# emulators run with animator_duration_scale at 0): the scale is set to 1
# for the check, which the app reads as it comes back from Home, and put
# back at the end (the app sent Home and back again to read it), the
# service turned off again.
set -euo pipefail

probe="${1:?usage: test-fling.sh a11yprobe.apk [screenshot-dir] [tries]}"
shots="${2:-visual_output}"
tries="${3:-10}"
pkg=com.karpeleslab.stipple
service=org.stipple.a11yprobe/org.stipple.a11yprobe.Menu
mkdir -p "$shots"

plog() { adb logcat -d -s a11yprobe:I 2>/dev/null || true; }
applog() { adb logcat -d -s stipple:I 2>/dev/null || true; }
# Wait up to $3 seconds for a line of `$1` (plog or applog) matching $2, and
# print it.
wait_for() {
  local source="$1" pattern="$2" timeout="${3:-30}" i
  for ((i = 0; i < timeout * 4; i++)); do
    if "$source" | grep -qE "$pattern"; then
      "$source" | grep -E "$pattern" | tail -1
      return 0
    fi
    sleep 0.25
  done
  echo "timed out waiting for: $pattern" >&2
  return 1
}
scale="$(adb shell settings get global animator_duration_scale | tr -d '\r')"
disable() {
  adb shell settings put secure enabled_accessibility_services '""' >/dev/null 2>&1 || true
  adb shell settings put secure accessibility_enabled 0 >/dev/null 2>&1 || true
  if [ -n "$scale" ] && [ "$scale" != null ]; then
    adb shell settings put global animator_duration_scale "$scale" >/dev/null 2>&1 || true
  else
    adb shell settings delete global animator_duration_scale >/dev/null 2>&1 || true
  fi
  # The app reads it again as it comes back from Home, for the scripts after.
  adb shell input keyevent KEYCODE_HOME >/dev/null 2>&1 || true
  sleep 2
  adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null 2>&1 || true
}
trap disable EXIT

adb install -r "$probe" >/dev/null || { adb uninstall org.stipple.a11yprobe >/dev/null && adb install "$probe" >/dev/null; }
adb shell settings put global animator_duration_scale 1
adb shell input keyevent KEYCODE_HOME
sleep 2
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
sleep 2
adb logcat -c
adb shell settings put secure enabled_accessibility_services "$service"
adb shell settings put secure accessibility_enabled 1
wait_for plog "menu connected" 30 >/dev/null || { echo "a11y fling: the Menu service didn't connect" >&2; exit 1; }
sleep 1

missed=0
for ((i = 1; i <= tries; i++)); do
  adb logcat -c
  adb shell am broadcast -a org.stipple.a11yprobe.FLING_CLICK -p org.stipple.a11yprobe \
    --es prefix Row >/dev/null
  clicked="$(wait_for plog 'menu fling click .* -> ' 20 || true)"
  if [ -z "$clicked" ]; then
    plog | sed 's/.*a11yprobe: //' | grep -E "menu fling" >&2 || true
    echo "a11y fling: try $i: no row clicked" >&2
    exit 1
  fi
  clicked="${clicked#*a11yprobe: }"
  row="$(sed -n 's/^menu fling click "Row \([0-9]*\)".* -> true$/\1/p' <<< "$clicked")"
  [ -n "$row" ] || { echo "a11y fling: try $i: $clicked" >&2; exit 1; }
  tapped="$(wait_for applog "androiddemo: row [0-9]+ tapped" 10 | sed -n 's/.*androiddemo: row \([0-9]*\) tapped.*/\1/p' || true)"
  if [ "$tapped" = "$row" ]; then
    echo "a11y fling: try $i: $clicked; the app tapped row $tapped"
  else
    echo "a11y fling: try $i: $clicked; the app tapped ${tapped:+row }${tapped:-nothing}" >&2
    missed=$((missed + 1))
    adb exec-out screencap -p > "$shots/android-a11y-fling-$i.png" || true
  fi
  # The glide ends before the next flick.
  sleep 3
done
if ((missed > 0)); then
  echo "a11y fling: $missed of $tries clicks right after a flick tapped another row (or none)" >&2
  exit 1
fi
echo "a11y fling: each of $tries clicks right after a flick tapped the row clicked"

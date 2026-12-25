#!/usr/bin/env bash
# androiddemo's list scroll bar (installed, as examples/androiddemo/
# test-on-device.sh leaves it) set and stepped through the accessibility
# framework, from another process, as TalkBack sets and steps a SeekBar:
#
#   .github/a11y/android/test-scrollbar.sh a11yprobe.apk [screenshot-dir]
#
# The probe's Menu service (build-probe.sh) finds the vertical scroll bar
# beside the list's "Row N" nodes (a child of the list with a RangeInfo,
# from 0 to the list's largest offset) and sets it to the start where the
# list isn't there (the scripts before may have scrolled it), then to the
# end and to the middle (ACTION_SET_PROGRESS), then steps it a page back
# and forward (ACTION_SCROLL_BACKWARD, ACTION_SCROLL_FORWARD). After each,
# the app must log the list's offset there ("androiddemo: scrolled to N"),
# the bar's RangeInfo must read it back, and the rows must have moved on
# screen by as much ("Row 0"'s top: up by the whole range, then back down
# by half of it). The bar offers each action only where it can go: no
# scroll forward at the end, no scroll backward at the start. The service
# is turned off again at the end.
set -euo pipefail

probe="${1:?usage: test-scrollbar.sh a11yprobe.apk [screenshot-dir]}"
shots="${2:-visual_output}"
pkg=com.karpeleslab.stipple
service=org.stipple.a11yprobe/org.stipple.a11yprobe.Menu
mkdir -p "$shots"
log="$shots/a11y-scrollbar.log"
: > "$log"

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
fail() {
  echo "a11y scroll bar: $*" >&2
  plog | sed 's/.*a11yprobe: //' | grep -E '^menu bar' | tail -6 >&2 || true
  adb exec-out screencap -p > "$shots/android-a11y-scrollbar.png" || true
  exit 1
}
disable() {
  adb shell settings put secure enabled_accessibility_services '""' >/dev/null 2>&1 || true
  adb shell settings put secure accessibility_enabled 0 >/dev/null 2>&1 || true
}
trap disable EXIT

adb install -r "$probe" >/dev/null || { adb uninstall org.stipple.a11yprobe >/dev/null && adb install "$probe" >/dev/null; }
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
sleep 2
adb logcat -c
adb shell settings put secure enabled_accessibility_services "$service"
adb shell settings put secure accessibility_enabled 1
wait_for plog "menu connected" 30 >/dev/null || fail "the Menu service didn't connect"
sleep 1

# The list's offset the app logged last (-1: none since the log was cleared).
offset() {
  applog | sed -n 's/.*androiddemo: scrolled to \(-\{0,1\}[0-9]*\).*/\1/p' | tail -1 | grep . || echo -1
}
# Wait for the app to log an offset within a pixel of $1.
await_offset() {
  local want="$1" i got
  for ((i = 0; i < 40; i++)); do
    got="$(offset)"
    if awk -v a="$got" -v b="$want" 'BEGIN { d = a - b; exit !(d <= 1 && d >= -1) }'; then
      return 0
    fi
    sleep 0.25
  done
  return 1
}
# The fields of a "menu bar ..." line: the RangeInfo's maximum and current
# value, the actions, Row 0's top.
range_max() { sed -n 's/.* range=[-0-9.E]*\.\.\([-0-9.E]*\)@.*/\1/p' <<< "$1"; }
range_now() { sed -n 's/.* range=[-0-9.E]*\.\.[-0-9.E]*@\([-0-9.E]*\).*/\1/p' <<< "$1"; }
actions() { sed -n 's/.* actions=\[\([^]]*\)\].*/\1/p' <<< "$1"; }
top0() { sed -n 's/.* top0=\(-\{0,1\}[0-9]*\).*/\1/p' <<< "$1"; }
near() { awk -v a="$1" -v b="$2" -v t="${3:-1}" 'BEGIN { d = a - b; exit !(d <= t && d >= -t) }'; }

# One action on the bar ($1: progress, forward or backward; $2: the
# fraction of its range, for progress). Sets $before and $after to the
# probe's lines about the bar before and a moment after.
act() {
  adb logcat -c
  adb shell am broadcast -a org.stipple.a11yprobe.SCROLL_BAR -p org.stipple.a11yprobe \
    --es how "$1" --ef fraction "${2:-0}" >/dev/null
  after="$(wait_for plog 'menu bar now ' 20)" || fail "no reading of the bar after $1 ${2:-}"
  after="${after#*a11yprobe: }"
  before="$(plog | grep -E 'menu bar class=' | tail -1)"
  before="${before#*a11yprobe: }"
  done_line="$(plog | grep -E 'menu bar (set progress|scroll) ' | tail -1)"
  done_line="${done_line#*a11yprobe: }"
  { echo "$before"; echo "$done_line"; echo "$after"; } | tee -a "$log"
}

# 0. The bar as it is, and at the start.
adb logcat -c
adb shell am broadcast -a org.stipple.a11yprobe.SCROLL_BAR -p org.stipple.a11yprobe \
  --es how read >/dev/null
start="$(wait_for plog 'menu bar( now |: )' 20)" || fail "no reading of the bar"
start="${start#*a11yprobe: }"
echo "$start" | tee -a "$log"
max="$(range_max "$start")"
[ -n "$max" ] && awk -v m="$max" 'BEGIN { exit !(m > 0) }' || fail "no bar with a range: $start"
grep -q 'set_progress' <<< "$(actions "$start")" || fail "the bar offers no ACTION_SET_PROGRESS: $start"
if ! near "$(range_now "$start")" 0; then
  act progress 0.0
  grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the start was refused: $done_line"
  await_offset 0 || fail "the app didn't scroll the list back to 0 (last logged $(offset))"
  near "$(range_now "$after")" 0 || fail "the bar doesn't read 0: $after"
  echo "a11y scroll bar: set back to its start from $(range_now "$before")"
  start="$after"
fi
grep -q 'scroll_forward' <<< "$(actions "$start")" || fail "the bar at the start offers no scroll forward: $start"
! grep -q 'scroll_backward' <<< "$(actions "$start")" || fail "the bar at the start offers scroll backward: $start"

# 1. To the end.
act progress 1.0
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the end was refused: $done_line"
await_offset "$max" || fail "the app didn't scroll the list to $max (last logged $(offset))"
near "$(range_now "$after")" "$max" || fail "the bar doesn't read the end ($max): $after"
! grep -q 'scroll_forward' <<< "$(actions "$after")" || fail "the bar at the end still offers scroll forward: $after"
grep -q 'scroll_backward' <<< "$(actions "$after")" || fail "the bar at the end offers no scroll backward: $after"
top_start="$(top0 "$before")"
top_end="$(top0 "$after")"
up=$((top_start - top_end))
[ "$up" -gt 0 ] || fail "Row 0 didn't move up ($top_start to $top_end)"
echo "a11y scroll bar: set to its end ($max): the list scrolled there, Row 0 moved up ${up}px"

# 2. To the middle.
act progress 0.5
mid="$(awk -v m="$max" 'BEGIN { print m / 2 }')"
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the middle was refused: $done_line"
await_offset "$mid" || fail "the app didn't scroll the list to $mid (last logged $(offset))"
near "$(range_now "$after")" "$mid" || fail "the bar doesn't read the middle ($mid): $after"
down=$(($(top0 "$after") - top_end))
awk -v d="$down" -v u="$up" 'BEGIN { r = d / u; exit !(r > 0.45 && r < 0.55) }' \
  || fail "Row 0 moved back down ${down}px, not half of ${up}px"
echo "a11y scroll bar: set to the middle ($mid): the list scrolled there, Row 0 moved back down ${down}px"

# 3. A page back, then forward again.
act backward
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_BACKWARD on the bar was refused: $done_line"
back="$(range_now "$after")"
awk -v b="$back" -v m="$mid" 'BEGIN { exit !(b < m - 1) }' || fail "a scroll backward didn't move the bar back from $mid: $after"
await_offset "$back" || fail "the app's offset ($(offset)) isn't the bar's ($back) after a scroll backward"
act forward
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_FORWARD on the bar was refused: $done_line"
ahead="$(range_now "$after")"
awk -v a="$ahead" -v b="$back" 'BEGIN { exit !(a > b + 1) }' || fail "a scroll forward didn't move the bar on from $back: $after"
await_offset "$ahead" || fail "the app's offset ($(offset)) isn't the bar's ($ahead) after a scroll forward"
echo "a11y scroll bar: a page back ($back) and forward again ($ahead), the list with it"
echo "a11y scroll bar: all checks passed"

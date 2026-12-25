#!/usr/bin/env bash
# androiddemo's scroll bars (installed, as examples/androiddemo/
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
# scroll forward at the end, no scroll backward at the start.
#
# Each move is announced as Android's own widgets announce theirs (the
# Menu service logs the events): the list sends TYPE_VIEW_SCROLLED, as a
# ScrollView does, saying where it is (its scroll y at its largest at the
# end, half of it in the middle) and, from API 28, how far it moved; the
# bar sends what a SeekBar does as its progress moves:
# TYPE_WINDOW_CONTENT_CHANGED with CONTENT_CHANGE_TYPE_STATE_DESCRIPTION
# from API 30 (its source's range at the new value, its state description
# "100%", then "50%"), TYPE_VIEW_SELECTED before.
#
# Then the strip of chips' sideways bar (wider than tall, beside the "Chip
# N" nodes) the same way: set to its start where it isn't there, to its
# end and to the middle; each time the app logs the strip's offset there
# ("androiddemo: strip scrolled to N"), the bar reads it back, "Chip 1"
# moves left by the whole range and back right by half of it, the strip's
# TYPE_VIEW_SCROLLED says its scroll x, and the bar announces its value.
# The strip offers the directional scroll actions it can go (scroll right
# at its start, left at its end, both in the middle; the list scroll down
# at its start), and ACTION_SCROLL_RIGHT, then ACTION_SCROLL_LEFT, on it
# scroll it a page on and back, its bar with it. The service is turned off
# again at the end.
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
  plog | sed 's/.*a11yprobe: //' | grep -E '^menu (bar|event)' | tail -8 >&2 || true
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
sdk="$(adb shell getprop ro.build.version.sdk | tr -d '\r')"

# The bar the steps below act on: the list's vertical one (its items "Row
# N", its offset logged as "scrolled to N"), or the strip's sideways one.
axis=vertical
prefix=Row
said="scrolled to"
what="the list"
use_axis() {
  axis="$1"
  if [ "$axis" = horizontal ]; then
    prefix=Chip said="strip scrolled to" what="the strip"
  else
    prefix=Row said="scrolled to" what="the list"
  fi
}

# The offset the app logged last for the bar's container (-1: none since
# the log was cleared).
offset() {
  applog | sed -n "s/.*androiddemo: $said \(-\{0,1\}[0-9]*\).*/\1/p" | tail -1 | grep . || echo -1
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
# value, the actions, the state description, Row 0's top, and where the
# lowest-numbered item is (its left, then its top).
range_max() { sed -n 's/.* range=[-0-9.E]*\.\.\([-0-9.E]*\)@.*/\1/p' <<< "$1"; }
range_now() { sed -n 's/.* range=[-0-9.E]*\.\.[-0-9.E]*@\([-0-9.E]*\).*/\1/p' <<< "$1"; }
actions() { sed -n 's/.* actions=\[\([^]]*\)\] range=.*/\1/p' <<< "$1"; }
list_actions() { sed -n 's/.* list_actions=\[\([^]]*\)\].*/\1/p' <<< "$1"; }
state_of() { sed -n 's/.* state="\([^"]*\)".*/\1/p' <<< "$1"; }
top0() { sed -n 's/.* top0=\(-\{0,1\}[0-9]*\).*/\1/p' <<< "$1"; }
lead_left() { sed -n 's/.* lead=[0-9]*:\(-\{0,1\}[0-9]*\),.*/\1/p' <<< "$1"; }
# Where the items are along the bar's axis: Row 0's top, Chip 1's left.
lead() { if [ "$axis" = horizontal ]; then lead_left "$1"; else top0 "$1"; fi; }
near() { awk -v a="$1" -v b="$2" -v t="${3:-1}" 'BEGIN { d = a - b; exit !(d <= t && d >= -t) }'; }

broadcast() {
  adb shell am broadcast -a org.stipple.a11yprobe.SCROLL_BAR -p org.stipple.a11yprobe \
    --es how "$1" --ef fraction "${2:-0}" --es axis "$axis" --es prefix "$prefix" >/dev/null
}

# One action on the bar ($1: progress, forward or backward; $2: the
# fraction of its range, for progress). Sets $before and $after to the
# probe's lines about the bar before and a moment after, and $events to the
# events it logged since the action.
act() {
  adb logcat -c
  broadcast "$1" "${2:-0}"
  after="$(wait_for plog 'menu bar now ' 20)" || fail "no reading of the $axis bar after $1 ${2:-}"
  after="${after#*a11yprobe: }"
  before="$(plog | grep -E 'menu bar class=' | tail -1)"
  before="${before#*a11yprobe: }"
  done_line="$(plog | grep -E 'menu bar (set progress|scroll) ' | tail -1)"
  done_line="${done_line#*a11yprobe: }"
  events="$(plog | sed 's/.*a11yprobe: //' | grep -E '^menu event ' || true)"
  { echo "$before"; echo "$done_line"; echo "$after"; echo "$events"; } | tee -a "$log"
}

# The bar announced its move to $1 (its RangeInfo's value then) as a
# SeekBar does: from API 30 its state description changed (to "$2%", when
# given), before that it was selected.
announced() {
  local want="$1" percent="${2:-}" kind=state line
  [ "$sdk" -ge 30 ] || kind=selected
  line="$(grep -E "^menu event $kind " <<< "$events" | tail -1)"
  [ -n "$line" ] || fail "the $axis bar sent no $kind event moving to $want (events: $(tr '\n' '|' <<< "$events"))"
  near "$(range_now "$line")" "$want" || fail "the $axis bar's $kind event reads $(range_now "$line"), not $want: $line"
  if [ "$sdk" -ge 30 ] && [ -n "$percent" ]; then
    [ "$(state_of "$line")" = "$percent%" ] || fail "the $axis bar's state description is \"$(state_of "$line")\", not $percent%: $line"
  fi
  echo "a11y scroll bar: the $axis bar announced its move ($kind$([ "$sdk" -ge 30 ] && echo ", \"$(state_of "$line")\""))"
}

# The bar's container sent TYPE_VIEW_SCROLLED as it moved: its scroll (y,
# or x sideways) at its largest ($1 "end") or half of it ("middle"), or
# anywhere ("any"), having moved towards its end ($2 "+") or back ("-")
# (the deltas, from API 28).
scrolled() {
  local where="$1" sign="$2" k=y line at max d
  [ "$axis" = horizontal ] && k=x
  line="$(grep -E '^menu event scrolled ' <<< "$events" | tail -1)"
  [ -n "$line" ] || fail "$what sent no TYPE_VIEW_SCROLLED (events: $(tr '\n' '|' <<< "$events"))"
  grep -q 'scrollable=true' <<< "$line" || fail "$what's TYPE_VIEW_SCROLLED isn't scrollable: $line"
  at="$(sed -n "s/.* $k=\(-\{0,1\}[0-9]*\).*/\1/p" <<< "$line")"
  max="$(sed -n "s/.* max_$k=\([0-9]*\).*/\1/p" <<< "$line")"
  [ -n "$max" ] && [ "$max" -gt 0 ] || fail "$what's TYPE_VIEW_SCROLLED has no range sideways or down: $line"
  case "$where" in
    end) near "$at" "$max" 1 || fail "$what's TYPE_VIEW_SCROLLED says $k=$at, not its largest ($max): $line" ;;
    middle) near "$at" "$(awk -v m="$max" 'BEGIN { print m / 2 }')" 2 \
      || fail "$what's TYPE_VIEW_SCROLLED says $k=$at, not half of $max: $line" ;;
  esac
  if [ "$sdk" -ge 28 ]; then
    d="$(sed -n "s/.* d$k=\(-\{0,1\}[0-9]*\).*/\1/p" <<< "$line")"
    if [ "$sign" = + ]; then
      [ "${d:-0}" -gt 0 ] || fail "$what's TYPE_VIEW_SCROLLED says it moved $d, not on: $line"
    else
      [ "${d:-0}" -lt 0 ] || fail "$what's TYPE_VIEW_SCROLLED says it moved $d, not back: $line"
    fi
  fi
  echo "a11y scroll bar: $what said it scrolled ($k=$at of $max${d:+, d$k=$d})"
}

# The bar as it is, set back to its start when it isn't there, then to its
# end and to the middle: each time its container scrolls there, the bar
# reads it back and announces it, the container says where it is, and the
# items move on screen by as much (towards the start, then back by half).
# Sets $max, $mid, and $lead_end (where the items were at the end).
ends_and_middle() {
  adb logcat -c
  broadcast read
  start="$(wait_for plog 'menu bar( now |: )' 20)" || fail "no reading of the $axis bar"
  start="${start#*a11yprobe: }"
  echo "$start" | tee -a "$log"
  max="$(range_max "$start")"
  [ -n "$max" ] && awk -v m="$max" 'BEGIN { exit !(m > 0) }' || fail "no $axis bar with a range: $start"
  grep -q 'set_progress' <<< "$(actions "$start")" || fail "the $axis bar offers no ACTION_SET_PROGRESS: $start"
  if ! near "$(range_now "$start")" 0; then
    act progress 0.0
    grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the start was refused: $done_line"
    await_offset 0 || fail "the app didn't scroll $what back to 0 (last logged $(offset))"
    near "$(range_now "$after")" 0 || fail "the $axis bar doesn't read 0: $after"
    echo "a11y scroll bar: the $axis bar set back to its start from $(range_now "$before")"
    start="$after"
  fi
  grep -q 'scroll_forward' <<< "$(actions "$start")" || fail "the $axis bar at the start offers no scroll forward: $start"
  ! grep -q 'scroll_backward' <<< "$(actions "$start")" || fail "the $axis bar at the start offers scroll backward: $start"
  # Its container's directional actions: on, not back.
  local on=scroll_down off=scroll_up
  [ "$axis" = horizontal ] && on=scroll_right off=scroll_left
  grep -q "$on" <<< "$(list_actions "$start")" || fail "$what at its start offers no $on: $start"
  ! grep -q "$off" <<< "$(list_actions "$start")" || fail "$what at its start offers $off: $start"

  # To the end.
  act progress 1.0
  grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the end was refused: $done_line"
  await_offset "$max" || fail "the app didn't scroll $what to $max (last logged $(offset))"
  near "$(range_now "$after")" "$max" || fail "the $axis bar doesn't read the end ($max): $after"
  ! grep -q 'scroll_forward' <<< "$(actions "$after")" || fail "the $axis bar at the end still offers scroll forward: $after"
  grep -q 'scroll_backward' <<< "$(actions "$after")" || fail "the $axis bar at the end offers no scroll backward: $after"
  grep -q "$off" <<< "$(list_actions "$after")" || fail "$what at its end offers no $off: $after"
  ! grep -q "$on" <<< "$(list_actions "$after")" || fail "$what at its end offers $on: $after"
  local lead_start
  lead_start="$(lead "$before")"
  lead_end="$(lead "$after")"
  moved=$((lead_start - lead_end))
  [ "$moved" -gt 0 ] || fail "$prefix's items didn't move towards the start ($lead_start to $lead_end)"
  echo "a11y scroll bar: the $axis bar set to its end ($max): $what scrolled there, its items moved ${moved}px"
  scrolled end +
  announced "$max" 100

  # To the middle.
  act progress 0.5
  mid="$(awk -v m="$max" 'BEGIN { print m / 2 }')"
  grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SET_PROGRESS to the middle was refused: $done_line"
  await_offset "$mid" || fail "the app didn't scroll $what to $mid (last logged $(offset))"
  near "$(range_now "$after")" "$mid" || fail "the $axis bar doesn't read the middle ($mid): $after"
  local returned
  returned=$(($(lead "$after") - lead_end))
  awk -v d="$returned" -v u="$moved" 'BEGIN { r = d / u; exit !(r > 0.45 && r < 0.55) }' \
    || fail "$prefix's items moved back ${returned}px, not half of ${moved}px"
  echo "a11y scroll bar: the $axis bar set to the middle ($mid): $what scrolled there, its items moved back ${returned}px"
  scrolled middle -
  announced "$mid" 50
}

# 1, 2. The list's vertical bar: its start, its end, the middle.
use_axis vertical
ends_and_middle

# 3. A page back, then forward again.
act backward
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_BACKWARD on the bar was refused: $done_line"
back="$(range_now "$after")"
awk -v b="$back" -v m="$mid" 'BEGIN { exit !(b < m - 1) }' || fail "a scroll backward didn't move the bar back from $mid: $after"
await_offset "$back" || fail "the app's offset ($(offset)) isn't the bar's ($back) after a scroll backward"
scrolled any -
announced "$back"
act forward
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_FORWARD on the bar was refused: $done_line"
ahead="$(range_now "$after")"
awk -v a="$ahead" -v b="$back" 'BEGIN { exit !(a > b + 1) }' || fail "a scroll forward didn't move the bar on from $back: $after"
await_offset "$ahead" || fail "the app's offset ($(offset)) isn't the bar's ($ahead) after a scroll forward"
scrolled any +
announced "$ahead"
echo "a11y scroll bar: a page back ($back) and forward again ($ahead), the list with it"

# 4. The strip's sideways bar: its start, its end, the middle.
use_axis horizontal
ends_and_middle

# 5. The strip scrolled right a page, then left again (ACTION_SCROLL_RIGHT
# and _LEFT on it): its bar follows.
grep -q 'scroll_left' <<< "$(list_actions "$after")" && grep -q 'scroll_right' <<< "$(list_actions "$after")" \
  || fail "the strip in its middle doesn't offer scroll left and right: $after"
act right
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_RIGHT on the strip was refused: $done_line"
right="$(range_now "$after")"
awk -v r="$right" -v m="$mid" 'BEGIN { exit !(r > m + 1) }' || fail "a scroll right didn't move the strip on from $mid: $after"
await_offset "$right" || fail "the app's offset ($(offset)) isn't the bar's ($right) after a scroll right"
scrolled any +
act left
grep -q -- '-> true' <<< "$done_line" || fail "ACTION_SCROLL_LEFT on the strip was refused: $done_line"
left="$(range_now "$after")"
awk -v l="$left" -v r="$right" 'BEGIN { exit !(l < r - 1) }' || fail "a scroll left didn't move the strip back from $right: $after"
await_offset "$left" || fail "the app's offset ($(offset)) isn't the bar's ($left) after a scroll left"
scrolled any -
echo "a11y scroll bar: the strip scrolled right a page ($right) and left again ($left), its bar with it"
echo "a11y scroll bar: all checks passed"

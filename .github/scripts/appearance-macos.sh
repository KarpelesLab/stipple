#!/usr/bin/env bash
# The system's appearance (light or dark) switched while a Stipple app runs,
# on macOS:
#
#   bash .github/scripts/appearance-macos.sh target/release/examples/textinput [out dir]
#
# Only for a machine nobody is using (a CI runner): it switches the whole
# system's appearance, and puts it back at the end.
#
# textinput runs under Theme::native() (STIPPLE_TEXTINPUT_NATIVE) and logs
# its look (STIPPLE_TEXTINPUT_THEME). The backend's view observes the
# distributed AppleInterfaceThemeChangedNotification (and AppKit's
# NSSystemColorsDidChangeNotification), and the native theme reads dark mode
# from the AppleInterfaceStyle user default. Each switch tries what System
# Settings does first, through System Events (`tell appearance preferences
# to set dark mode`), which needs TCC's Automation grant for System Events;
# where that's refused or AppleInterfaceStyle doesn't follow, it does what
# the backend listens to by hand: `defaults write -g AppleInterfaceStyle
# Dark` (or deletes it for light), then posts the notification
# (deliverImmediately, from JXA). The log says which way it went.
#
# Light to start with, then dark, then light again. Each time the app must
# log the new look (`textinput: theme dark|light`), and a screenshot of its
# window (screencapture -l, the number STIPPLE_COCOA_A11Y prints) must turn
# dark and light with it: the luma of its left edge, the window's background,
# below 100 in the dark and above 150 in the light (appearance-luma.py).
# Screenshots land in the out dir as macos-appearance-*.png. Exits 1 with
# what failed (as ::error:: lines on GitHub).
set -uo pipefail

app="${1:?usage: appearance-macos.sh <textinput binary> [out dir]}"
out="${2:-visual_output}"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"
applog="$out/macos-appearance.log"

# osascript with a deadline (macOS has no `timeout`; perl's alarm stands
# in): an Automation prompt nobody answers must not hold the job.
osa() { perl -e 'alarm 20; exec @ARGV' osascript "$@"; }
style() { defaults read -g AppleInterfaceStyle 2>/dev/null || echo Light; }
# The notification, delivered at once even to apps in the background. In
# JXA `$()` is nil (`null` would be NSNull, and nothing receives that).
announce() {
  osa -l JavaScript -e 'ObjC.import("Foundation");
    $.NSDistributedNotificationCenter.defaultCenter
      .postNotificationNameObjectUserInfoDeliverImmediately(
        "AppleInterfaceThemeChangedNotification", $(), $(), true);
    "posted"'
}

# How the switches are made: System Events until it fails once, then the
# user default and the notification by hand from there on.
method=system-events
switch_to() {
  local want="$1" flag expect
  if [ "$want" = dark ]; then flag=true expect=Dark; else flag=false expect=Light; fi
  if [ "$method" = system-events ]; then
    if osa -e "tell application \"System Events\" to tell appearance preferences to set dark mode to $flag" 2>&1; then
      for _ in $(seq 1 20); do
        if [ "$(style)" = "$expect" ]; then
          echo "== $want: through System Events (AppleInterfaceStyle reads $(style))"
          return 0
        fi
        sleep 0.25
      done
      echo "note: System Events answered, but AppleInterfaceStyle reads $(style), not $expect"
    else
      echo "note: System Events couldn't set dark mode (no Automation grant?)"
    fi
    method=by-hand
  fi
  if [ "$want" = dark ]; then
    defaults write -g AppleInterfaceStyle -string Dark
  else
    defaults delete -g AppleInterfaceStyle 2>/dev/null || true
  fi
  # Let the preferences daemon settle before telling the apps.
  sleep 1
  echo "== $want: by hand: AppleInterfaceStyle reads $(style), notification $(announce 2>&1)"
}

failures=()
fail() {
  failures+=("$1")
  echo "FAILED: $1" >&2
}

# Wait up to $2 seconds for the $3th (default 1st) app log line matching $1.
wait_for() {
  local pattern="$1" timeout="${2:-20}" nth="${3:-1}" i
  for ((i = 0; i < timeout * 4; i++)); do
    if [ "$(grep -cE "$pattern" "$applog" 2>/dev/null)" -ge "$nth" ]; then
      return 0
    fi
    sleep 0.25
  done
  echo "timed out waiting for: $pattern" >&2
  return 1
}

# Screenshot the window to macos-appearance-$1.png and print its edge luma.
shot() {
  local png="$out/macos-appearance-$1.png" luma
  screencapture -x -o -l "$win" "$png" || { echo "screencapture failed" >&2; return 1; }
  luma="$(python3 "$here/appearance-luma.py" "$png")" || return 1
  echo "$1: $luma" >&2
  echo "$luma" | sed -n 's/.*edge=\([0-9]*\).*/\1/p'
}

before="$(style)"
echo "appearance before: $before"
switch_to light

STIPPLE_TEXTINPUT_NATIVE=1 STIPPLE_TEXTINPUT_THEME=1 STIPPLE_COCOA_A11Y=1 "$app" > "$applog" 2>&1 &
app_pid=$!
if wait_for "^textinput: theme light" 30; then
  win=""
  for _ in $(seq 1 40); do
    win="$(sed -n 's/^Cocoa window number: //p' "$applog" | head -n 1)"
    [ -n "$win" ] && break
    sleep 0.25
  done
  if [ -z "$win" ]; then
    fail "the app printed no window number"
  else
    sleep 1
    light="$(shot light)" || light=""
    [ -n "$light" ] && [ "$light" -gt 150 ] || fail "the light window's edge luma is ${light:-unknown}, not above 150"

    switch_to dark
    if wait_for "^textinput: theme dark" 20; then
      sleep 1
      dark="$(shot dark)" || dark=""
      [ -n "$dark" ] && [ "$dark" -lt 100 ] || fail "the dark window's edge luma is ${dark:-unknown}, not below 100"
    else
      fail "no 'textinput: theme dark' after switching to dark ($method)"
    fi

    switch_to light
    if wait_for "^textinput: theme light" 20 2; then
      sleep 1
      back="$(shot light-again)" || back=""
      [ -n "$back" ] && [ "$back" -gt 150 ] || fail "the window back in light has edge luma ${back:-unknown}, not above 150"
    else
      fail "no second 'textinput: theme light' after switching back to light ($method)"
    fi
    kill -0 "$app_pid" 2>/dev/null || fail "the app exited during the checks"
  fi
else
  fail "the app didn't log 'textinput: theme light' at start"
fi

kill "$app_pid" 2>/dev/null || true
# Leave the appearance as it was.
if [ "$before" = Dark ]; then switch_to dark; else switch_to light; fi
echo "=== app log ==="
grep -E '^(textinput|stipple):' "$applog" || true

if [ "${#failures[@]}" -gt 0 ]; then
  for f in "${failures[@]}"; do
    [ -n "${GITHUB_ACTIONS:-}" ] && echo "::error title=macOS appearance::$f"
  done
  echo "appearance checks failed (switched $method)" >&2
  exit 1
fi
echo "appearance checks passed (switched $method): the system's appearance followed live, dark and back to light"

#!/usr/bin/env bash
# The system's night mode switched while androiddemo runs, on a device or
# emulator (the one adb talks to; set ANDROID_SERIAL to pick one):
#
#   bash .github/scripts/appearance-android.sh stipple.apk [log-dir]
#
# androiddemo runs under Theme::native(). Its manifest's configChanges
# carries uiMode, so a night mode switch reaches the running activity as
# onConfigurationChanged (no restart); the backend reads the configuration
# again (Configuration.uiMode over JNI) and the App delivers ThemeChanged.
#
# Light to start with (`cmd uimode night no`), then `cmd uimode night yes`,
# then back. Each time the app must log the new look (`androiddemo: theme
# dark|light background=#rrggbb`), and a screenshot must turn dark and light
# with it: the luma of the screen's left edge, the app's background there
# (appearance-luma.py), below 100 in the dark and above 150 in the light. The
# process must be the same one throughout (followed live, not restarted).
# Screenshots land in the log directory as android-appearance-*.png.
# Exits 1 with what failed (as ::error:: lines on GitHub).
set -uo pipefail

apk="${1:?usage: appearance-android.sh app.apk [log-dir]}"
logs="${2:-visual_output}"
pkg=com.karpeleslab.stipple
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$logs"

log() { adb logcat -d -s stipple:I 2>/dev/null || true; }

# Wait up to $2 seconds for the $3th (default 1st) logcat line matching $1.
wait_for() {
  local pattern="$1" timeout="${2:-30}" nth="${3:-1}" i
  for ((i = 0; i < timeout; i++)); do
    if [ "$(log | grep -cE "$pattern")" -ge "$nth" ]; then
      log | grep -E "$pattern" | tail -1
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for: $pattern" >&2
  return 1
}

failures=()
fail() {
  failures+=("$1")
  echo "FAILED: $1" >&2
}

# Screenshot to android-appearance-$1.png and print its edge luma.
shot() {
  local png="$logs/android-appearance-$1.png" out
  adb exec-out screencap -p > "$png" || { echo "screencap failed" >&2; return 1; }
  out="$(python3 "$here/appearance-luma.py" "$png")" || return 1
  echo "$1: $out" >&2
  echo "$out" | sed -n 's/.*edge=\([0-9]*\).*/\1/p'
}

before="$(adb shell cmd uimode night | tr -d '\r')"
echo "night mode before: $before"
adb shell cmd uimode night no >/dev/null
adb install -r "$apk" >/dev/null || { adb uninstall "$pkg" >/dev/null 2>&1; adb install "$apk" >/dev/null; }
adb shell am force-stop "$pkg"
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null

if wait_for "androiddemo: theme light" 60 >/dev/null; then
  # A few frames in, so the first one is on screen.
  wait_for "androiddemo: tick 2 " 30 >/dev/null || true
  pid="$(adb shell pidof "$pkg" | tr -d '\r')"
  echo "app running as pid $pid"
  light="$(shot light)" || light=""
  [ -n "$light" ] && [ "$light" -gt 150 ] || fail "the light screen's edge luma is ${light:-unknown}, not above 150"

  echo "== cmd uimode night yes"
  adb shell cmd uimode night yes
  if wait_for "androiddemo: theme dark" 30; then
    sleep 1
    dark="$(shot dark)" || dark=""
    [ -n "$dark" ] && [ "$dark" -lt 100 ] || fail "the dark screen's edge luma is ${dark:-unknown}, not below 100"
  else
    fail "no 'androiddemo: theme dark' after cmd uimode night yes"
  fi

  echo "== cmd uimode night no"
  adb shell cmd uimode night no
  if wait_for "androiddemo: theme light" 30 2; then
    sleep 1
    back="$(shot light-again)" || back=""
    [ -n "$back" ] && [ "$back" -gt 150 ] || fail "the screen back in light mode has edge luma ${back:-unknown}, not above 150"
  else
    fail "no second 'androiddemo: theme light' after cmd uimode night no"
  fi

  now="$(adb shell pidof "$pkg" | tr -d '\r')"
  [ "$now" = "$pid" ] || fail "the app's process changed ($pid, then ${now:-none}): restarted, not followed live"
  [ "$(log | grep -c 'androiddemo: starting')" -eq 1 ] || fail "the app started more than once"
else
  fail "the app didn't log 'androiddemo: theme light' at start"
fi

log | grep -E "androiddemo: (starting|theme)|uimode|AndroidRuntime" > "$logs/android-appearance.log"
cat "$logs/android-appearance.log"
adb shell am force-stop "$pkg" || true
# Leave night mode as it was.
case "$before" in
  *yes*) adb shell cmd uimode night yes >/dev/null ;;
  *auto*) adb shell cmd uimode night auto >/dev/null ;;
  *) adb shell cmd uimode night no >/dev/null ;;
esac

if [ "${#failures[@]}" -gt 0 ]; then
  for f in "${failures[@]}"; do
    [ -n "${GITHUB_ACTIONS:-}" ] && echo "::error title=Android appearance::$f"
  done
  echo "appearance checks failed" >&2
  exit 1
fi
echo "appearance checks passed: night mode followed live, dark and back to light"

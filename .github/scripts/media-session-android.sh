#!/usr/bin/env bash
# examples/mediasession's media session on an Android emulator (the one adb
# talks to; ANDROID_SERIAL picks one), as the system sees it:
#
#   bash .github/scripts/media-session-android.sh mediasession.apk [log-dir]
#
# The app (built as mediasession_android with
# examples/mediasession/AndroidManifest.xml, which declares Stipple's
# media playback service) starts playing and drops its session 75 seconds
# in (the debug.stipple.mediasession property: play,drop,75). Checks:
#
# - `dumpsys media_session` lists its session, active, with the title,
#   artist and album and the playing state;
# - `dumpsys notification` has its MediaStyle notification (on the
#   stipple-media channel, public, with its buttons), posted without
#   POST_NOTIFICATIONS, and the shade shows the title (uiautomator);
# - while it plays, the media playback service is in the foreground
#   (`dumpsys activity services`); paused, it isn't, and the notification
#   stays;
# - `cmd media_session dispatch play-pause` and `next` (the media keys, as
#   the system routes them) reach the app (`mediasession: command Pause`,
#   `command Next` in logcat), and the session and the notification then
#   show the next title;
# - the same once the app is in the background (Home): Play brings the
#   service back to the foreground;
# - before Android 13, the notification's own buttons' broadcasts reach the
#   app too;
# - once the app drops the session, it's gone from `dumpsys media_session`,
#   and its notification and service with it.
#
# Dumps and the log land in the log directory (mediasession-android-*).
# Failures are ::error:: lines; exits 1 if any check failed.
set -uo pipefail

apk="${1:?usage: media-session-android.sh mediasession.apk [log-dir]}"
out="${2:-visual_output}"
pkg=com.karpeleslab.stipple.mediasession
log="$out/mediasession-android.log"
mkdir -p "$out"
failed=0

check() {
  local what=$1
  shift
  if "$@"; then
    echo "ok: $what"
  else
    echo "::error::media session (Android): $what"
    failed=$((failed + 1))
  fi
}
# Run $1 (a command line) until it succeeds, for up to $2 seconds (10).
until_true() {
  local n=$(( ${2:-10} * 2 ))
  for _ in $(seq "$n"); do
    eval "$1" && return 0
    sleep 0.5
  done
  return 1
}
logcat() { adb logcat -d -s stipple:I > "$log" 2>/dev/null || true; }
# Whether the app logged `mediasession: $1` (within $2 seconds).
heard() { until_true "logcat; grep -qF 'mediasession: $1' '$log'" "${2:-10}"; }
# Whether Stipple logged `stipple: $1`.
stipple_said() { until_true "logcat; grep -qF 'stipple: $1' '$log'" "${2:-10}"; }

# A media key, as the system dispatches it to the media button session.
dispatch() {
  local said
  said=$(adb shell cmd media_session dispatch "$1" 2>&1 | tr -d '\r')
  if echo "$said" | grep -qiE "can't find service|no shell command|unknown command"; then
    said=$(adb shell media dispatch "$1" 2>&1 | tr -d '\r')
  fi
  [ -n "$said" ] && echo "dispatch $1: $said"
  return 0
}

# The app's session in `dumpsys media_session` (its record: the package
# line and what follows, the state and the metadata among it); the whole dump
# goes to $out/mediasession-android-sessions-$1.log.
session_dump() {
  local all="$out/mediasession-android-sessions-$1.log"
  adb shell dumpsys media_session | tr -d '\r' > "$all"
  grep -F -A14 "package=$pkg" "$all"
}
session_has() { session_dump "$1" | grep -qE "$2"; }
session_listed() { [ -n "$(session_dump "$1")" ]; }

# The app's notifications in `dumpsys notification --noredact`: each of its
# records (indented four spaces, their details further) up to the next record
# or section.
notification_dump() {
  local all="$out/mediasession-android-notifications-$1.log"
  adb shell dumpsys notification --noredact | tr -d '\r' > "$all"
  awk -v pkg="pkg=$pkg " '
    /^[^ ]|^ [^ ]|^  [^ ]|^   [^ ]/ { on = 0 }
    /NotificationRecord\(/ { on = index($0, pkg) > 0 }
    on
  ' "$all"
}
notification_has() { notification_dump "$1" | grep -qF -- "$2"; }
notification_gone() { ! notification_dump "$1" | grep -qF 'NotificationRecord('; }

# Whether the app's media playback service is in the foreground.
foreground() {
  adb shell dumpsys activity services "$pkg" | tr -d '\r' > "$out/mediasession-android-services-$1.log"
  grep -q "isForeground=true" "$out/mediasession-android-services-$1.log"
}

sdk=$(adb shell getprop ro.build.version.sdk | tr -d '\r')
echo "API level $sdk"

adb wait-for-device
adb install -r "$apk" >/dev/null || { echo "::error::media session (Android): the APK didn't install"; exit 1; }
adb shell am force-stop "$pkg"
adb shell setprop debug.stipple.mediasession play,drop,75
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
check "the session starts" heard "session started" 30
check "the app plays" heard "playing at 0.0"
sleep 2

check "dumpsys media_session lists the app's session" session_listed start
check "the session is active" session_has start "active=true"
check "it shows the title, artist and album" \
  session_has start "description=Stipple Overture, The Example Ensemble, Pretend Music"
check "it plays" session_has start "state=PlaybackState \{state=(PLAYING|3)"
check "the notification is posted (without POST_NOTIFICATIONS)" \
  until_true "notification_has start 'android.template=String (android.app.Notification\$MediaStyle)'"
check "on its own channel" notification_has start "channel=stipple-media"
check "public on the lock screen" notification_has start "vis=PUBLIC"
check "with the title" notification_has start "android.title=String (Stipple Overture)"
check "and the artist" notification_has start "android.text=String (The Example Ensemble)"
check "with the session's token" notification_has start "android.mediaSession="
check "the media playback service is in the foreground" until_true "foreground playing"
check "Stipple put it there" stipple_said "media playback service in the foreground"

# The media keys, through the system's media button routing.
dispatch play-pause
check "Play/Pause reaches the app (playing: Pause)" heard "command Pause"
check "the session is paused" until_true "session_has paused 'state=PlaybackState \{state=(PAUSED|2)'"
check "paused, the service leaves the foreground" until_true "! foreground paused"
check "and the notification stays" notification_has paused "android.title=String (Stipple Overture)"

# The shade, as uiautomator reads it (paused: nothing moves in it, so
# uiautomator finds it idle).
adb shell cmd statusbar expand-notifications >/dev/null 2>&1 || true
sleep 2
adb exec-out screencap -p > "$out/mediasession-android-shade.png" 2>/dev/null || true
shade() {
  adb shell uiautomator dump /sdcard/mediasession-shade.xml >/dev/null 2>&1 &&
    adb shell cat /sdcard/mediasession-shade.xml | tr -d '\r' > "$out/mediasession-android-shade.xml" &&
    grep -qF 'Stipple Overture' "$out/mediasession-android-shade.xml"
}
check "the shade shows the title" until_true shade 15
adb shell cmd statusbar collapse >/dev/null 2>&1 || true

dispatch next
check "Next reaches the app" heard "command Next"
check "which goes to the second track" heard "track 2 Second Movement"
check "the session shows it" until_true "session_has next 'description=Second Movement'"
check "the notification too" until_true "notification_has next 'android.title=String (Second Movement)'"

# In the background.
adb shell input keyevent KEYCODE_HOME
sleep 2
dispatch play-pause
check "in the background, Play/Pause reaches the app (paused: Play)" heard "command Play"
check "and the service is in the foreground again" until_true "foreground background"
dispatch next
check "in the background, Next reaches the app" heard "track 3 Finale (Live)"

# Before Android 13 the notification's buttons are its own broadcasts.
if [ "$sdk" -lt 33 ]; then
  adb shell am broadcast -a org.stipple.media.PREVIOUS -p "$pkg" >/dev/null
  check "the notification's Previous button reaches the app" heard "command Previous"
fi

# The session dropped (75 seconds in).
check "the app drops its session" heard "session dropped" 90
check "Stipple released it" stipple_said "media session released"
check "dumpsys media_session no longer lists it" until_true "! session_listed dropped"
check "its notification is gone" until_true "notification_gone dropped"
check "and its service isn't in the foreground" until_true "! foreground dropped"

adb shell setprop debug.stipple.mediasession none
adb shell am force-stop "$pkg"
logcat
echo "----- mediasession log"
cat "$log"
if [ "$failed" -gt 0 ]; then
  echo "media session (Android): $failed checks failed"
  exit 1
fi
echo "media session (Android): all checks passed"

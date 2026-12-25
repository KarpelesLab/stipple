#!/usr/bin/env bash
# androidservice on a device or emulator (the one adb talks to; set
# ANDROID_SERIAL to pick one), from the universal APK cargo-stipple writes:
#
#   tools/package/cargo-stipple android --example androidservice \
#       --config examples/androidservice/package.toml
#   examples/androidservice/test-on-device.sh \
#       "target/stipple-package/android/Stipple-service-1.0.0-universal.apk" [log-dir]
#
# or, with Android libraries:
#
#   examples/androidservice/package-libraries.sh target/androidservice-libraries
#   LIBRARIES=1 examples/androidservice/test-on-device.sh \
#       target/androidservice-libraries/Stipple-service-1.0.0-universal.apk [log-dir]
#
# 1. The manifest has the fragment's components next to
#    Stipple's activity (`cmd package query-services`, `dumpsys package`).
# 2. A service with no activity: the process isn't running, `am startservice`
#    starts it for the app's Java PingService alone, whose static initializer
#    loads the library; the library's JNI_OnLoad binds the service's native
#    method with RegisterNatives, and the Rust side logs the call, with
#    ANativeActivity_onCreate never run. JNI_OnLoad hands Stipple the JavaVM
#    (platform::android::set_java_vm), so Stipple's own JNI works there: the
#    service writes a secret to platform::secure_store() and reads it back on
#    a worker thread, and runs a closure on Android's main thread. Before
#    Android 12 Stipple doesn't find the VM by itself in that process
#    ("before=false").
# 3. A receiver: `am broadcast` to PingReceiver, whose native method is found
#    by name; the Rust side logs it and its reply comes back as the
#    broadcast's result data.
# 4. An app widget whose layout, label and provider info are the app's own
#    resources (res/, compiled by cargo-stipple): the system parsed its
#    provider info (`dumpsys appwidget`), and its update reads the label and
#    the layout's text through the R class and hands them to Rust.
# 5. With LIBRARIES=1 (an APK from package-libraries.sh): androidx.startup's
#    InitializationProvider, merged from the library's manifest, ran the app's
#    initializer as the process started, which read the library's own string
#    resource through its R class.
# 6. The activity still starts in the same process (a Stipple app), and the
#    service then sees it.
#
# Fails if one of them didn't pass.
set -uo pipefail

apk="${1:?usage: test-on-device.sh app-universal.apk [log-dir]}"
out="${2:-visual_output}"
pkg=org.stipple.servicedemo
mkdir -p "$out"
fail=0

# The device's clock (seconds.milliseconds, logcat -T's form).
device_now() {
  local t
  t="$(adb shell date +%s.%N 2>/dev/null | tr -d '\r')"
  if [[ "$t" =~ ^([0-9]+)\.([0-9]{3}) ]]; then
    echo "${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
  else
    echo "$(adb shell date +%s | tr -d '\r').000"
  fi
}
# This run's lines: those since $start. (`logcat -c` doesn't always clear
# the buffer: on an API 30 emulator a run's lines can still be there for
# the next one.)
start=0
log() { adb logcat -d -T "$start" -s androidservice:I stipple:I 2>/dev/null | grep -v '^-' || true; }

wait_for() {
  local pattern="$1" timeout="${2:-30}" i
  for ((i = 0; i < timeout; i++)); do
    if log | grep -qE "$pattern"; then
      log | grep -E "$pattern" | tail -1
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for: $pattern" >&2
  log | tail -30 >&2
  return 1
}

check() {
  local what="$1"
  shift
  if "$@"; then
    echo "ok: $what"
  else
    echo "FAILED: $what" >&2
    fail=1
  fi
}

adb install -r -t "$apk" >/dev/null || { echo "install failed" >&2; exit 1; }
adb shell am force-stop "$pkg"
adb logcat -c
start="$(device_now)"

# 1. The merged manifest, as the device parsed it.
adb shell dumpsys package "$pkg" > "$out/androidservice-package.txt"
check "the fragment's service is declared" \
  bash -c "adb shell cmd package query-services --components -n $pkg/.PingService | grep -q $pkg/.PingService"
check "the fragment's receiver is declared" \
  bash -c "adb shell cmd package query-receivers --components -n $pkg/.PingReceiver | grep -q $pkg/.PingReceiver"
check "Stipple's NativeActivity is still declared" grep -q "$pkg/android.app.NativeActivity" "$out/androidservice-package.txt"
# Android 12 and later list a provider as the package is installed with only
# its component (initialLayout=#0) and parse its provider info when a host
# first asks for it: the launcher, as it hears of the package, a moment
# later. Wait for the parsed one, bringing the launcher up (it reads every
# provider as it starts) if it hasn't come in 10 s.
widget_parsed() {
  local i
  for ((i = 0; i < "$1"; i++)); do
    adb shell dumpsys appwidget > "$out/androidservice-appwidget.txt"
    grep -A1 "cmp:ComponentInfo{$pkg/$pkg.PingWidget}" "$out/androidservice-appwidget.txt" \
      | grep -qE 'initialLayout=#7f[0-9a-f]{6}' && return 0
    sleep 1
  done
  return 1
}
if ! widget_parsed 10; then
  echo "the widget's provider info isn't parsed after 10 s: starting the launcher"
  adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.HOME >/dev/null
  widget_parsed 30 || echo "the widget's provider info wasn't parsed in 40 s" >&2
fi
check "the widget's provider is listed" \
  grep -qE "cmp:ComponentInfo\{$pkg/$pkg.PingWidget\}" "$out/androidservice-appwidget.txt"
check "the widget's provider info (an xml resource) was parsed: its initial layout is a resource" \
  bash -c "grep -A1 'cmp:ComponentInfo{$pkg/$pkg.PingWidget}' '$out/androidservice-appwidget.txt' | grep -qE 'initialLayout=#7f[0-9a-f]{6}'"

# 2. The service, in a process started for it alone. Android 8 and later
# don't start a background app's services: the temporary allowlist (what a
# high-priority push message gives an app) lets it.
adb shell cmd deviceidle tempwhitelist "$pkg" >/dev/null 2>&1 || true
adb shell am startservice -n "$pkg/.PingService" --es text boot | tee "$out/androidservice-startservice.txt"
check "JNI_OnLoad ran without the activity" \
  wait_for 'androidservice: JNI_OnLoad \(activity started: false\)' 30
check "the service's native method (RegisterNatives) ran without the activity" \
  wait_for 'androidservice: service started "boot" id=[0-9]+ \(activity started: false\)' 30
check "Stipple has the JavaVM the app handed it (set_java_vm)" \
  wait_for 'androidservice: java vm known before=(true|false) after=true' 30
check "the secure store works without the activity" \
  wait_for 'androidservice: secure store "boot" context=true \(activity started: false\)' 30
check "run_on_ui_thread works without the activity" \
  wait_for 'androidservice: ran on the main thread: true \(activity started: false\)' 30
no_activity() { ! log | grep -q "androidservice: ANativeActivity_onCreate"; }
check "no activity was created" no_activity

# 3. The receiver (an explicit broadcast; -f 0x20, FLAG_INCLUDE_STOPPED_PACKAGES,
# in case the app is in its stopped state).
adb shell am broadcast -f 0x20 -n "$pkg/.PingReceiver" --es text "hello" | tee "$out/androidservice-broadcast.txt"
check "the receiver's native method (by name) ran" \
  wait_for 'androidservice: receiver ping "hello" \(activity started: false\)' 30
check "the receiver's reply came back" grep -q 'data="pong hello"' "$out/androidservice-broadcast.txt"

# 4. The widget: its update reads its resources.
adb shell am broadcast -f 0x20 -a org.stipple.servicedemo.UPDATE_WIDGET -n "$pkg/.PingWidget" \
  | tee "$out/androidservice-widget.txt"
check "the widget read its label and layout (the app's own resources)" \
  wait_for 'androidservice: widget update label="Stipple ping" layout text="Not pinged yet"' 30

# 5. The libraries: androidx.startup ran the app's initializer at process
# start (the service's start above started the process).
if [ "${LIBRARIES:-0}" = 1 ]; then
  check "androidx.startup (an AAR) ran the app's initializer with its own resource" \
    wait_for "androidservice: startup initializer ran \(androidx.startup's R.string: \"androidx.startup\"\)" 30
  check "the library's provider is in the merged manifest" \
    grep -q "$pkg/androidx.startup.InitializationProvider" "$out/androidservice-package.txt"
fi

# 6. The activity, in the same process.
pid_before="$(adb shell pidof "$pkg" | tr -d '\r')"
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
check "the activity started" wait_for 'androidservice: activity running' 30
pid_after="$(adb shell pidof "$pkg" | tr -d '\r')"
echo "process before $pid_before, after $pid_after"
check "the activity runs in the service's process" test -n "$pid_before" -a "$pid_before" = "$pid_after"
adb shell am startservice -n "$pkg/.PingService" --es text "again" >/dev/null
check "the service sees the activity" \
  wait_for 'androidservice: service started "again" id=[0-9]+ \(activity started: true\)' 30
adb shell screencap -p "/sdcard/androidservice.png" && adb pull "/sdcard/androidservice.png" "$out/" >/dev/null

log > "$out/androidservice-logcat.log"
adb shell am force-stop "$pkg"
if [ "$fail" != 0 ]; then
  echo "androidservice: some checks failed" >&2
  exit 1
fi
echo "androidservice: all checks passed"

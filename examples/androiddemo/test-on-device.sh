#!/usr/bin/env bash
# Install androiddemo on a device or emulator (the one adb talks to; set
# ANDROID_SERIAL to pick one), drive it, and check what it logs:
#
#   examples/androiddemo/test-on-device.sh stipple.apk [screenshot-dir]
#
# 1. a frame reaches the window, and the app's timer ticks (loop wakeups);
# 2. a tap on the button in the middle of the screen registers (touch), and
#    two fingers pinch it, spreading then closing, without tapping it (a
#    virtual touch screen made with the shell's `uinput` command, which
#    Android 11 doesn't have yet: `adb shell input` has one finger);
# 3. a swipe over the list scrolls it without tapping a row, and a tap there
#    still taps one (touch scrolling);
# 4. a long press on a row (a swipe that stays put for 800 ms) opens its
#    context menu, whose item a tap picks, and a sideways swipe over the strip
#    of chips scrolls it;
# 5. the accessibility tree reaches the system: `uiautomator dump` lists the
#    button and the list's rows as virtual views (the node provider);
# 6. Back goes to the app first (it handles one by resetting the tap count),
#    on Android 13 and later through its OnBackInvokedCallback; with gesture
#    navigation (Android 10 and later), a swipe from the left edge goes back
#    too (on Android 14 the app hears its progress), and one the finger takes
#    back to the edge doesn't; Home and `am start` send it to the background
#    and back, and a memory trim reaches it (the lifecycle events);
# 7. Tab moves focus to the text field, the input method connects to it (an
#    InputConnection with a text inputType), and `input text` types into it
#    (keys); then the app drives the connection as a composing keyboard would
#    (compose, commit an emoji, delete around the caret, finish), and the
#    field must hold the result; Tab then moves to a barcode field, which the
#    input method restarts for as a number field with a Done key, digits
#    typed into it, and the action key pressed through the connection
#    submits it;
# 8. Notify asks for POST_NOTIFICATIONS (answered "Don't allow" in the system's
#    dialog, so the next one fails); once `pm grant`ed, the notification shows
#    in `dumpsys notification`;
# 9. Open brings up DocumentsUI's picker, where a file pushed to Downloads is
#    picked and the app reads it; Back cancels another; Save creates
#    stipple-saved.txt with the app's bytes; and the process killed under the
#    picker comes back cleanly (the results fragment isn't restored); Dir
#    picks a folder (ACTION_OPEN_DOCUMENT_TREE) and the app lists, reads and
#    writes it through the document tree;
# 10. a Back the app doesn't handle leaves it to the system: with predictive
#    back (Android 13 and later, the manifest's enableOnBackInvokedCallback),
#    Back reaches the app through its OnBackInvokedCallback while it would go
#    back (the tap count isn't 0), and goes straight to the system, which
#    sends the app to the background, while it wouldn't (before Android 13,
#    the app hears it and declines, and the activity's onBackPressed sends
#    it away);
# 11. process death: with two taps counted and the field typed in, Home has
#    the app save its state (onSaveInstanceState), `am kill` ends the
#    backgrounded process, and starting it again restores the count and the
#    text from the saved Bundle;
# 12. scheduled notifications: one posted with the process gone (the APK's
#    Alarm receiver), whose tap starts the app with its id; then one tapped
#    while the activity runs, its id reported too (the Tapped activity), the
#    process and the activity the same;
# 13. screenshots of each state land in the screenshot directory;
# 14. the screen: drawn edge to edge, the app reports a non-zero safe area,
#    and dumpsys shows its requested portrait orientation and the window's
#    FLAG_KEEP_SCREEN_ON (reported, fatal with
#    STIPPLE_ANDROID_SCREEN_STRICT=1, as CI sets);
# 15. text in every script: the app's self-test of the default font's
#    system fallbacks (Thai, Arabic, Hebrew, Devanagari, Bengali, Tamil,
#    Japanese, emoji: each letter a glyph, Thai marks on their consonant,
#    full-width punctuation an em wide, Japanese wrapped; see scripts.rs)
#    passes, and its Scripts page is screenshot (android-scripts.png).
#
# STIPPLE_ANDROID_QUICK=1 runs only what differs between Android releases
# (1, 2, 5, 6, 10 and 15, and the floating edit menu of 7, over "Stipple"
# typed into the name field), as CI does on its older emulators.
#
# The edge swipe needs a navigation bar: an emulator made without a device
# profile has hardware keys instead (`hw.mainKeys=yes` in its config.ini),
# so no back gesture, and the swipe is skipped. STIPPLE_ANDROID_STRICT=1 (CI,
# which sets `hw.mainKeys=no`) fails instead, and fails when the keyboard's
# inset doesn't reach the app or the input method service's dump doesn't
# show the number field's inputType (warnings without it).
set -euo pipefail

apk="${1:?usage: test-on-device.sh app.apk [screenshot-dir]}"
shots="${2:-visual_output}"
pkg=com.karpeleslab.stipple
quick="${STIPPLE_ANDROID_QUICK:-0}"
strict="${STIPPLE_ANDROID_STRICT:-0}"
mkdir -p "$shots"

log() { adb logcat -d -s stipple:I 2>/dev/null || true; }
# How many logcat lines match $1 so far.
count() { log | grep -cE "$1" || true; }

# Wait up to $2 seconds for a logcat line matching $1.
wait_for() {
  local pattern="$1" timeout="${2:-60}" i
  for ((i = 0; i < timeout; i++)); do
    if log | grep -qE "$pattern"; then
      log | grep -E "$pattern" | tail -1
      return 0
    fi
    sleep 1
  done
  echo "timed out waiting for: $pattern" >&2
  # The timer ticks every second: leave its lines out, so the rest shows.
  log | grep -v "androiddemo: tick" | tail -60 >&2
  adb exec-out screencap -p > "$shots/android-timeout.png" || true
  adb logcat -d | grep -E "onStartInput|ImeTracker" | tail -10 >&2 || true
  if [ -n "${verbose_waits:-}" ]; then
    # Unfiltered: crashes, the activities started, the notification's
    # PendingIntent (the stipple:I filter above hides them).
    echo "--- unfiltered logcat ($verbose_waits) ---" >&2
    adb logcat -d | grep -E "$verbose_waits" | tail -40 >&2 || true
    echo "--- the app's notifications ---" >&2
    adb shell dumpsys notification --noredact \
      | grep -E "NotificationRecord\(.*pkg=$pkg|groupKey=.*$pkg|android\.title=|contentIntent=" >&2 || true
  fi
  return 1
}

# Wait up to $2 seconds for the resumed activity to match $1. (Android 11
# and older name it mResumedActivity.)
resumed="topResumedActivity|mResumedActivity"
wait_top() {
  local i
  for ((i = 0; i < ${2:-20}; i++)); do
    adb shell dumpsys activity activities | grep -E "$resumed" | grep -qE "$1" && return 0
    sleep 1
  done
  echo "the top activity isn't $1:" >&2
  adb shell dumpsys activity activities | grep -E "$resumed" >&2 || true
  return 1
}

# Tap the first node in a fresh uiautomator dump matching the regex $1.
tap_node() {
  local b x1 y1 x2 y2
  adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null 2>&1 || true
  b="$(adb shell cat /sdcard/stipple-ui.xml | sed 's/<node/\n<node/g' | grep -E "$1" | head -1 \
    | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' || true)"
  [ -n "$b" ] || return 1
  read -r x1 y1 x2 y2 <<< "$b"
  adb shell input tap $(((x1 + x2) / 2)) $(((y1 + y2) / 2))
}
# Wait up to $2 seconds for node $1 and tap it.
tap_when() {
  local i
  for ((i = 0; i < ${2:-20}; i++)); do
    tap_node "$1" && return 0
    sleep 1
  done
  echo "no node matching $1 on screen:" >&2
  adb shell cat /sdcard/stipple-ui.xml | sed 's/<node/\n<node/g' | grep -oE '(text|resource-id|content-desc)="[^"]+"' >&2 || true
  adb exec-out screencap -p > "$shots/android-no-node.png" || true
  return 1
}

sdk="$(adb shell getprop ro.build.version.sdk | tr -d '\r')"
# On Android 7 a streamed install can hang while replacing the old
# APK. Ask adb to push the file before invoking the package manager.
install_apk() {
  if ((sdk < 26)); then
    adb install --no-streaming "$@"
  else
    adb install "$@"
  fi
}

# Each build signs with a fresh debug key, so an older install has to go first.
install_apk -r "$apk" || { adb uninstall "$pkg" && install_apk "$apk"; }
adb shell am force-stop "$pkg" || true
# Start without the notification permission, as a fresh install does, so the
# app asks for it.
if ((sdk >= 33)); then
  adb shell pm revoke "$pkg" android.permission.POST_NOTIFICATIONS 2>/dev/null || true
  adb shell pm clear-permission-flags "$pkg" android.permission.POST_NOTIFICATIONS \
    user-set user-fixed 2>/dev/null || true
fi
# ... nor Stipple's note of the prompts answered (an earlier run's).
adb shell run-as "$pkg" rm -f files/stipple-permissions-asked 2>/dev/null || true
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity"
echo "android: API $sdk"

wait_for "Stipple Android: window [0-9]+x[0-9]+ presented=true" 90
wait_for "androiddemo: tick 3 " 60
# platform::app_info from PackageManager (the manifest's label and versions),
# platform::dirs from the activity (getFilesDir, getCacheDir), created.
wait_for "androiddemo: app id=$pkg name=\"Stipple\" version=1\.2\.3 build=7" 5
# Japanese through the default font's system fallback (Noto Sans CJK, CFF
# outlines in a .ttc).
if log | grep -qE "androiddemo: cjk .* glyphs=true ink=[0-9]{3,}"; then
  log | grep "androiddemo: cjk"
else
  echo "android: Japanese didn't draw from the system CJK font:" >&2
  log | grep "androiddemo: cjk" >&2 || echo "android: no CJK line in the log" >&2
  exit 1
fi
# Text in every script through the default font, each script's letters
# from the family the system has for it (fonts.xml), which differ between
# releases: the app checks where the glyphs land as it starts, on a thread
# of its own (examples/androiddemo/scripts.rs), and the emoji sequences
# fontdemo --emoji checks on desktops, a line each. Required.
if ! wait_for "androiddemo: scripts self-test (ok|FAILED)" 60 >/dev/null \
  || ! log | grep -q "androiddemo: scripts self-test ok"; then
  echo "android: the scripts self-test failed:" >&2
  log | grep -E "androiddemo: (scripts self-test|emoji)" >&2 || true
  exit 1
fi
log | grep "androiddemo: emoji" || true
log | grep "androiddemo: scripts self-test" | tail -1
wait_for "androiddemo: dirs data=/data/(user/0|data)/$pkg/files cache=/data/(user/0|data)/$pkg/cache temp=/data/(user/0|data)/$pkg/cache/tmp exist=true" 5
# platform::assets from the APK's assets/ (AAssetManager): the whole file,
# its size and FNV-1a hash as on disk, listed, an SVG decoded, read after a
# seek, and a missing one reported.
asset_src="$(cd "$(dirname "$0")" && pwd)/assets/hello.txt"
asset_size="$(wc -c < "$asset_src" | tr -d ' ')"
asset_fnv="$(python3 -c 'import sys
h = 0x811C9DC5
for b in open(sys.argv[1], "rb").read():
    h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF
print(f"{h:08x}")' "$asset_src")"
wait_for "androiddemo: asset hello.txt bytes=$asset_size fnv1a=$asset_fnv text=\"Hello from a packaged asset\.\"" 5
wait_for 'androiddemo: assets list=\[[^]]*"hello\.txt"[^]]*\] img=\["dot\.svg"\] svg=Ok\("16x16"\) streamed=Ok\(\([0-9]+, "from a packaged asset\."\)\) exists=true missing=Some\("no asset \\"nope\.txt\\""\)' 5
# Assets::open_fd: an uncompressed asset as a range of the APK, read back
# through the descriptor; a compressed one refused.
dot_size="$(wc -c < "$(dirname "$asset_src")/media/dot.png" | tr -d ' ')"
wait_for "androiddemo: asset fd media/dot.png=Ok\\(\\(true, $dot_size, true\\)\\) img/dot.svg=Some\\(\"asset \\\\\"img/dot\\.svg\\\\\" is compressed" 5
# platform::store without the Play Billing Library in the APK: an error that
# says so, not a crash (.github/billing/android/test-billing.sh runs it with
# a stand-in for the library).
wait_for 'androiddemo: store error Unavailable\("the Play Billing Library isn.t in the APK' 20
adb exec-out screencap -p > "$shots/android.png"

# The screen: drawn edge to edge, the app reads the status bar's height as
# its safe area's top (Android 6 and later, which have getRootWindowInsets);
# it asked to stand upright (setRequestedOrientation) and to keep the screen
# on (FLAG_KEEP_SCREEN_ON). Reported, and fatal with
# STIPPLE_ANDROID_SCREEN_STRICT=1 (CI sets it).
screen_failed=""
if ! wait_for "androiddemo: safe area [1-9][0-9.]* [0-9.]+ [0-9.]+ [0-9.]+ Portrait" 10; then
  screen_failed="$screen_failed safe-area"
fi
log | grep -E "Stipple Android: safe area" | tail -3 || true
windows="$(adb shell dumpsys window windows | tr -d '\r')"
if ((sdk < 26)); then
  # Older dumpsys reports the foreground app's forced orientation
  # in WindowManager and prints window flags only as a number.
  orientation="$(grep 'mForcedAppOrientation=' <<< "$windows" || true)"
else
  orientation="$(adb shell dumpsys activity activities | tr -d '\r' | grep -iE "requestedOrientation|mOrientation=|orientation=" | head -5 || true)"
fi
echo "android: orientation: $orientation"
echo "$orientation" | grep -qiE "(requestedOrientation|mOrientation|orientation|mForcedAppOrientation)=(1|portrait|SCREEN_ORIENTATION_PORTRAIT)\b" \
  || screen_failed="$screen_failed orientation"
if ((sdk < 26)); then
  grep -E 'mHoldScreenWindow=Window\{.*com\.karpeleslab\.stipple/' <<< "$windows" \
    || screen_failed="$screen_failed keep-awake"
elif ! grep -m3 "KEEP_SCREEN_ON" <<< "$windows"; then
  screen_failed="$screen_failed keep-awake"
fi
if [ -n "$screen_failed" ]; then
  echo "android: screen checks FAILED:$screen_failed" >&2
  [ "${STIPPLE_ANDROID_SCREEN_STRICT:-0}" = 1 ] && exit 1
else
  echo "android: screen checks passed"
fi

size="$(adb shell wm size | sed -n 's/.*: \([0-9]*\)x\([0-9]*\).*/\1 \2/p' | tail -1)"
read -r width height <<< "$size"
# Where the "Tap me" button is, from its accessibility node: the layout
# depends on the screen (CI's emulator is 320x640, a Pixel 6 much larger).
wait_for "stipple: host view installed" 30
tap_me=""
for _ in $(seq 10); do
  adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null 2>&1 || true
  tap_me="$(adb shell cat /sdcard/stipple-ui.xml | sed 's/<node/\n<node/g' \
    | grep -E 'text="Tap me"' | head -1 \
    | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' \
    | awk '{ print int(($1 + $3) / 2), int(($2 + $4) / 2) }' || true)"
  # (`|| true`: a dump taken before the button is in the tree matches
  # nothing, and grep's failure would otherwise end the script here.)
  [ -n "$tap_me" ] && break
  sleep 1
done
if [ -z "$tap_me" ]; then
  echo "no \"Tap me\" node; tapping the middle of the screen" >&2
  tap_me="$((width / 2)) $((height / 2))"
fi
read -r tap_x tap_y <<< "$tap_me"
echo "android: \"Tap me\" at $tap_x,$tap_y"
adb shell input tap "$tap_x" "$tap_y"
wait_for "androiddemo: tapped 1" 30
if ((sdk >= 33)); then
  # The app now has something to go back from: predictive back's callback
  # goes up.
  wait_for "stipple: back callback registered" 20
fi

# Pinch: `adb shell input` has one finger, so a virtual touch screen (made
# with the shell's `uinput` command, which reads its device and events as
# JSON) puts two on the button, 60 px apart, spreads them to 180 px, lifts
# them, and then closes them from 180 px to 60 px. Its events go through the
# kernel and the system's input pipeline as a real screen's do.
# The uinput script for two fingers going from $1 to $2 px apart along a row
# through the button's center, by $3 px a step, 50 ms apart.
pinch_events() {
  local from="$1" to="$2" by="$3" d
  local move='{"id":1,"command":"inject","events":[3,47,0,3,53,%d,3,47,1,3,53,%d,0,0,0]}\n'
  local delay='{"id":1,"command":"delay","duration":%d}\n'
  printf '{"id":1,"command":"inject","events":[3,47,0,3,57,1,3,53,%d,3,54,%d,1,330,1,0,0,0]}\n' \
    $((tap_x - from / 2)) "$tap_y"
  printf "$delay" 100
  printf '{"id":1,"command":"inject","events":[3,47,1,3,57,2,3,53,%d,3,54,%d,0,0,0]}\n' \
    $((tap_x + from / 2)) "$tap_y"
  for ((d = from + by; (by > 0 && d <= to) || (by < 0 && d >= to); d += by)); do
    printf "$delay" 50
    printf "$move" $((tap_x - d / 2)) $((tap_x + d / 2))
  done
  printf "$delay" 100
  printf '{"id":1,"command":"inject","events":[3,47,1,3,57,-1,0,0,0]}\n'
  printf '{"id":1,"command":"inject","events":[3,47,0,3,57,-1,1,330,0,0,0,0]}\n'
  printf "$delay" 500
}

register_touch_screen() {
  local abs='"info":{"value":0,"minimum":0,"maximum":%d,"fuzz":0,"flat":0,"resolution":0}'
  # A direct touch screen (INPUT_PROP_DIRECT) with BTN_TOUCH and the
  # multi-touch slots, mapped onto the display's pixels.
  printf '{"id":1,"command":"register","name":"stipple-touch","vid":6353,"pid":43981,"bus":"usb",'
  printf '"configuration":[{"type":100,"data":[0,1,3]},{"type":101,"data":[330]},'
  printf '{"type":103,"data":[47,53,54,57]},{"type":110,"data":[1]}],"abs_info":['
  printf "{\"code\":47,$abs},{\"code\":53,$abs},{\"code\":54,$abs},{\"code\":57,$abs}]}\n" \
    9 $((width - 1)) $((height - 1)) 65535
  # The system picks up the new device.
  printf '{"id":1,"command":"delay","duration":1500}\n'
}

have_uinput=no
if adb shell command -v uinput >/dev/null 2>&1; then
  have_uinput=yes
  taps="$(count "androiddemo: tapped")"
  begun="$(count "androiddemo: pinch Began")"
  {
    register_touch_screen
    pinch_events 60 180 12
    pinch_events 180 60 -12
  } | adb shell uinput - >/dev/null
  for _ in $(seq 20); do
    (($(count "androiddemo: pinch Ended") >= 2)) && break
    sleep 1
  done
  log | grep -E "androiddemo: pinch (Began|Ended)" | tail -4 || true
  ends="$(log | { grep -oE "androiddemo: pinch Ended scale [0-9.]+" || true; } | tail -2 \
    | awk '{ print $NF }' | tr '\n' ' ')"
  read -r spread closed <<< "$ends"
  if (($(count "androiddemo: pinch Began") < begun + 2)) \
    || ! awk -v s="${spread:-0}" -v c="${closed:-9}" 'BEGIN { exit !(s > 2.5 && c < 0.4) }'; then
    echo "the pinch didn't reach the app (ended at scales: $ends):" >&2
    log | grep -v "androiddemo: tick" | tail -20 >&2
    exit 1
  fi
  if (($(count "androiddemo: tapped") != taps)); then
    echo "the pinch tapped the button" >&2
    exit 1
  fi
  echo "android: pinched to $spread and back to $closed"
else
  echo "android: no uinput command (Android 11 and older); skipping the pinch" >&2
fi

# Accessibility: the provider's virtual views show in the window's hierarchy.
wait_for "stipple: host view installed" 5
adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null
adb shell cat /sdcard/stipple-ui.xml > "$shots/android-ui.xml"
for node in 'text="Tap me"[^>]*class="android.widget.Button"' \
  'text="Row 0"[^>]*class="android.widget.Button"' \
  'class="android.widget.EditText"' 'text="Stipple on Android"'; do
  if ! grep -qE "$node" "$shots/android-ui.xml"; then
    echo "no accessibility node matching $node:" >&2
    sed 's/<node/\n<node/g' "$shots/android-ui.xml" | grep -o 'text="[^"]*"[^>]*class="[^"]*"' >&2
    exit 1
  fi
done
echo "accessibility: $(grep -o '<node' "$shots/android-ui.xml" | wc -l) nodes"

# Back: the app handles the first one (the tap count goes back to 0).
adb shell input keyevent KEYCODE_BACK
wait_for "androiddemo: back handled" 20
if ((sdk >= 33)); then
  # It came through the callback, not as a key event; with nothing left to
  # go back from, the callback goes away again.
  wait_for "stipple: back from OnBackInvokedCallback" 5
  wait_for "stipple: back callback unregistered" 20
  # Android 14's OnBackAnimationCallback hears a key press as a gesture too.
  log | grep "androiddemo: back gesture" || echo "android: no back gesture progress for the key"
fi

# The back gesture, with gesture navigation (Android 10 and later): a swipe
# from the left edge goes back (through the callback on Android 13, with its
# progress on Android 14, as the Back key before), and one the finger takes
# back to the edge goes nowhere. SystemUI's edge handler only runs with a
# navigation bar: a device with hardware keys has none.
gestures=no
if ((sdk >= 29)); then
  if [ "$(adb shell settings get secure navigation_mode | tr -d '\r')" != 2 ]; then
    # Switching the navigation mode recreates the activity: wait for it to
    # settle before going on.
    adb shell cmd overlay enable com.android.internal.systemui.navbar.gestural || true
    for _ in $(seq 20); do
      [ "$(adb shell settings get secure navigation_mode | tr -d '\r')" = 2 ] && break
      sleep 1
    done
    sleep 5
  fi
  for _ in $(seq 10); do
    if adb shell dumpsys activity service com.android.systemui 2>/dev/null \
      | grep -A1 "EdgeBackGestureHandler:" | grep -q "mIsEnabled=true"; then
      gestures=yes
      break
    fi
    sleep 1
  done
  if [ "$gestures" = no ]; then
    why="no back gesture: SystemUI's edge handler isn't on (navigation_mode $(adb shell settings get secure navigation_mode | tr -d '\r'), qemu.hw.mainkeys '$(adb shell getprop qemu.hw.mainkeys | tr -d '\r')': hardware keys leave no navigation bar)"
    if [ "$strict" = 1 ]; then
      echo "$why" >&2
      exit 1
    fi
    echo "android: $why; skipping the edge swipe" >&2
  fi
fi
# Tap the button (the app then has something to go back from), and wait for
# predictive back's callback where there is one.
tap_for_back() {
  local registered
  registered="$(count "stipple: back callback registered")"
  adb shell input tap "$tap_x" "$tap_y"
  if ((sdk >= 33)); then
    if ! wait_more "stipple: back callback registered" "$registered"; then
      echo "tapping the button didn't register a back callback" >&2
      exit 1
    fi
  else
    sleep 2
  fi
}
# Wait up to 20 s for more than $2 lines matching $1.
wait_more() {
  local i
  for ((i = 0; i < 20; i++)); do
    (($(count "$1") > $2)) && return 0
    sleep 1
  done
  return 1
}

# Schedule the swipe as one uinput sequence. Starting an Android shell
# command per MOVE can stall between DOWN and the first movement on a busy
# emulator. A plain `input swipe` can bunch all the moves into one frame,
# leaving Android 14 no chance to send back progress before the lift.
edge_swipe() {
  local kind="$1" y=$((height / 2)) i x
  local -a points=()
  for ((i = 1; i <= 10; i++)); do points+=("$((width * i / 15))"); done
  if [ "$kind" = cancel ]; then
    for i in 8 6 4 2; do points+=("$((width * i / 15))"); done
    points+=(3)
  fi
  if [ "$have_uinput" = yes ]; then
    {
      register_touch_screen
      printf '{"id":1,"command":"inject","events":[3,47,0,3,57,1,3,53,1,3,54,%d,1,330,1,0,0,0]}\n' "$y"
      for x in "${points[@]}"; do
        printf '{"id":1,"command":"delay","duration":60}\n'
        printf '{"id":1,"command":"inject","events":[3,47,0,3,53,%d,0,0,0]}\n' "$x"
      done
      printf '{"id":1,"command":"delay","duration":500}\n'
      printf '{"id":1,"command":"inject","events":[3,47,0,3,57,-1,1,330,0,0,0,0]}\n'
      printf '{"id":1,"command":"delay","duration":500}\n'
    } | adb shell uinput - >/dev/null
  else
    # Android 11 and older have no uinput command.
    adb shell "set -e; input motionevent DOWN 1 $y; for x in ${points[*]}; do input motionevent MOVE \$x $y; done; sleep 0.5; input motionevent UP \$x $y"
  fi
}

if [ "$gestures" = yes ]; then
  handled="$(count "androiddemo: back handled")"
  started="$(count "androiddemo: back gesture Started")"
  progress="$(count "androiddemo: back gesture progress")"
  callback="$(count "stipple: back from OnBackInvokedCallback")"
  tap_for_back
  edge_swipe commit
  if ! wait_more "androiddemo: back handled" "$handled"; then
    echo "the edge swipe didn't go back:" >&2
    log | grep -v "androiddemo: tick" | tail -20 >&2
    adb shell dumpsys activity service com.android.systemui 2>/dev/null \
      | grep -A45 -m1 'EdgeBackGestureHandler:' >&2 || true
    adb exec-out screencap -p > "$shots/android-edge-swipe.png" || true
    exit 1
  fi
  if ((sdk >= 33)) && (($(count "stipple: back from OnBackInvokedCallback") <= callback)); then
    echo "the edge swipe went back without the OnBackInvokedCallback" >&2
    exit 1
  fi
  if ((sdk >= 34)); then
    # Its start and progress reached the app first.
    if (($(count "androiddemo: back gesture Started") <= started)); then
      echo "the edge swipe's start didn't reach the app" >&2
      exit 1
    fi
    if ! wait_more "androiddemo: back gesture progress" "$progress"; then
      echo "the edge swipe didn't report back progress" >&2
      exit 1
    fi
    log | grep "androiddemo: back gesture progress" | tail -1
  fi
  echo "android: the edge swipe went back"
  # ...while one the finger takes back to the edge goes nowhere.
  handled="$(count "androiddemo: back handled")"
  tap_for_back
  edge_swipe cancel
  if ((sdk >= 34)); then
    wait_for "androiddemo: back gesture Cancelled" 20
  fi
  sleep 3
  if (($(count "androiddemo: back handled") > handled)); then
    echo "a cancelled back gesture went back" >&2
    exit 1
  fi
  # The count is 1 again: the Back key resets it.
  adb shell input keyevent KEYCODE_BACK
  wait_more "androiddemo: back handled" "$handled"
  echo "android: the cancelled edge swipe didn't go back"
fi
# Home sends the app to the background, and starting it brings it back.
adb shell input keyevent KEYCODE_HOME
wait_for "androiddemo: lifecycle Background" 20
adb shell am start -n "$pkg/android.app.NativeActivity" >/dev/null
wait_for "androiddemo: lifecycle Foreground" 30
# Right after coming back, the process can still be at the trim level it had
# in the background, and the system refuses a level below that ("Unable to
# set a higher trim level than current level"): retry while it settles.
for attempt in 1 2 3 4 5 6 7 8 9 10; do
  if adb shell am send-trim-memory "$pkg" RUNNING_LOW >/dev/null 2>&1; then
    break
  fi
  echo "android: send-trim-memory refused (attempt $attempt); retrying"
  sleep 1
done
wait_for "androiddemo: lifecycle LowMemory" 20
sleep 2

# Editing with a finger: a long press on the name field selects its word and
# the system's edit menu (a floating ActionMode) shows, with the system's own
# Cut / Copy / Paste / Select All; a click on its Copy reaches the app, and
# the word is on the clipboard. The menu is a window of its own, which
# `uiautomator dump` doesn't read (it reads the active window only): with
# STIPPLE_A11Y_PROBE (.github/a11y/android/build-probe.sh's APK), its Menu
# accessibility service finds Copy among every window's nodes and clicks it,
# and with STIPPLE_CLIP_PROBE (.github/clip/android/build-clip.sh's APK),
# another app reads the clipboard back; the check must pass then (CI sets
# both on every API level). Without the first, a tap on a Copy that
# uiautomator finds, and a warning if it can't (it doesn't on API 34: the
# toolbar's window isn't the active one).
a11y_probe="${STIPPLE_A11Y_PROBE:-}"
clip_probe="${STIPPLE_CLIP_PROBE:-}"
if [ -n "$a11y_probe" ]; then
  source "$(dirname "${BASH_SOURCE[0]}")/../../.github/a11y/android/service-settings.sh" || exit 1
  trap 'stipple_restore_services || exit 1' EXIT
fi
plog() { adb logcat -d -s a11yprobe:I 2>/dev/null || true; }
wait_quiet() {
  local i
  for ((i = 0; i < $2; i++)); do
    (($(count "$1") > 0)) && return 0
    sleep 1
  done
  return 1
}
# Wait up to $2 seconds for a probe line matching $1.
wait_probe() {
  local i
  for ((i = 0; i < $2; i++)); do
    plog | grep -qE "$1" && return 0
    sleep 1
  done
  return 1
}
menu_off() {
  if [ -n "$a11y_probe" ]; then
    stipple_restore_services || exit 1
  fi
}
# The word the long press selects in "Stipple日本!": a Latin word ends
# where the Han text after it begins (UAX #29), so the press, on the Latin
# letters, selects "Stipple".
edit_menu_word="Stipple"
edit_menu_check() {
  local b x1 y1 x2 y2
  if [ -n "$a11y_probe" ]; then
    install_apk -r "$a11y_probe" >/dev/null \
      || { adb uninstall org.stipple.a11yprobe >/dev/null; install_apk "$a11y_probe" >/dev/null; }
    stipple_enable_services org.stipple.a11yprobe/org.stipple.a11yprobe.Menu || return 1
    wait_probe "menu connected" 30 || { echo "the Menu accessibility service didn't connect" >&2; return 1; }
  fi
  adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null 2>&1 || return 1
  b="$(adb shell cat /sdcard/stipple-ui.xml | sed 's/<node/\n<node/g' \
    | grep -E 'class="android.widget.EditText"' | head -1 \
    | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' || true)"
  [ -n "$b" ] || { echo "no text field node" >&2; return 1; }
  read -r x1 y1 x2 y2 <<< "$b"
  # A quarter of the way in, on "Stipple".
  local x=$((x1 + (x2 - x1) / 4)) y=$(((y1 + y2) / 2))
  adb shell input swipe "$x" "$y" "$x" "$y" 800
  wait_quiet "stipple: edit menu shown: Cut,Copy,Paste" 15 || { echo "no edit menu shown" >&2; return 1; }
  sleep 2
  adb exec-out screencap -p > "$shots/android-edit-menu.png"
  adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null 2>&1 || true
  adb shell cat /sdcard/stipple-ui.xml > "$shots/android-edit-menu-ui.xml" || true
  if [ -n "$a11y_probe" ]; then
    adb shell am broadcast -a org.stipple.a11yprobe.CLICK -p org.stipple.a11yprobe --es text Copy >/dev/null
    wait_probe 'menu (click "Copy"|no "Copy")' 10 || true
    plog | grep -E "menu (looking|window|click|no )" | sed 's/.*a11yprobe: //' || true
    plog | grep -qE 'menu click "Copy" .* -> true' || { echo "the Menu service didn't click Copy" >&2; return 1; }
  else
    tap_node 'text="Copy"' || { echo "no Copy item on screen" >&2; return 1; }
  fi
  wait_quiet "stipple: edit menu picked Copy" 10 || { echo "Copy didn't reach the app" >&2; return 1; }
  wait_quiet "stipple: edit menu closed" 10 || { echo "the edit menu stayed" >&2; return 1; }
  menu_off
  [ -n "$clip_probe" ] || return 0
  # Another app, in front, reads the clipboard: the word the long press
  # selected.
  install_apk -r "$clip_probe" >/dev/null \
    || { adb uninstall org.stipple.clip >/dev/null; install_apk "$clip_probe" >/dev/null; }
  sleep 2
  # Read finishes from onWindowFocusChanged. On Android 7, am start
  # -W can wait forever for that short-lived window to be displayed.
  # Wait for the clipboard result itself below.
  adb shell am start -n org.stipple.clip/.Read >/dev/null
  local i read=""
  for ((i = 0; i < 15; i++)); do
    read="$(adb logcat -d -s stipple-clip:I 2>/dev/null | grep -E "stipple-clip: read" | tail -1 || true)"
    [ -n "$read" ] && break
    sleep 1
  done
  echo "android: after the edit menu's Copy, another app ${read#*stipple-clip: }"
  adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
  wait_top "$pkg" 20 || return 1
  sleep 1
  grep -qF "stipple-clip: read \"$edit_menu_word\"" <<< "$read" \
    || { echo "the clipboard doesn't hold \"$edit_menu_word\"" >&2; return 1; }
}
# Run the check: required with the probe, a warning without it (uiautomator
# can't reach the menu's window).
run_edit_menu_check() {
  if edit_menu_check; then
    echo "android: a long press selected a word, the floating edit menu's Copy reached the app${clip_probe:+, and another app read the word from the clipboard}"
  else
    menu_off
    log | grep -E "edit menu|androiddemo: text" | tail -10 || true
    if [ -n "$a11y_probe" ]; then
      echo "the floating edit menu check failed" >&2
      exit 1
    fi
    echo "::warning::the floating edit menu check didn't pass"
  fi
}

# The checks from here to the declined Back are the same on every release:
# not in quick mode. (The block isn't indented: it's most of the script.)
if [ "$quick" != 1 ]; then

# A finger drag over the list at the bottom of the screen scrolls it (and
# flings it on), and doesn't tap the row it started on. It runs before typing,
# while no soft keyboard covers the list. The swipe takes a second: an emulator
# renders slowly enough that a quicker one's moves get folded into its release.
adb exec-out screencap -p > "$shots/android-before-swipe.png"
adb shell input swipe $((width / 2)) $((height * 86 / 100)) $((width / 2)) $((height * 70 / 100)) 1000
if ! wait_for "androiddemo: scrolled to [1-9][0-9]*" 20; then
  echo "the swipe didn't scroll the list; the app's log:" >&2
  log | tail -20 >&2
  exit 1
fi
sleep 2
adb exec-out screencap -p > "$shots/android-swiped.png"
if log | grep -q "androiddemo: row [0-9]* tapped"; then
  echo "the swipe tapped a row:" >&2
  log | grep "androiddemo: row" >&2
  exit 1
fi
log | grep "androiddemo: scrolled to" | tail -3
# Fling distance varies. Aim both gestures at the centre of a visible
# row, since a fixed screen coordinate can land in the gap between rows.
adb shell uiautomator dump /sdcard/stipple-rows.xml >/dev/null
adb shell cat /sdcard/stipple-rows.xml > "$shots/android-rows.xml"
row="$(python3 - "$shots/android-rows.xml" <<'PY'
import re
import sys
import xml.etree.ElementTree as ET

def bounds(node):
    return tuple(map(int, re.findall(r"-?\d+", node.get("bounds"))))

for container in ET.parse(sys.argv[1]).iterfind(".//node[@class='android.widget.ListView']"):
    left, top, right, bottom = bounds(container)
    for child in container.iter("node"):
        if not re.fullmatch(r"Row \d+", child.get("text", "")):
            continue
        x0, y0, x1, y1 = bounds(child)
        if left <= x0 < x1 <= right and top <= y0 < y1 <= bottom:
            print((x0 + x1) // 2, (y0 + y1) // 2)
            sys.exit()
sys.exit("no visible row in the scrolled list")
PY
)"
read -r row_x row_y <<< "$row"
adb shell input tap "$row_x" "$row_y"
wait_for "androiddemo: row [0-9]+ tapped" 20

# A long press on a row (a swipe that stays put) opens its context menu and
# doesn't tap the row; the menu's item, found in the accessibility tree,
# picks it.
taps="$(log | grep -c "androiddemo: row [0-9]* tapped" || true)"
adb shell input swipe "$row_x" "$row_y" "$row_x" "$row_y" 800
sleep 2
adb exec-out screencap -p > "$shots/android-context-menu.png"
adb shell uiautomator dump /sdcard/stipple-menu.xml >/dev/null
adb shell cat /sdcard/stipple-menu.xml > "$shots/android-menu-ui.xml"
# The center of the first node whose text matches $1, from its bounds.
center_of() {
  sed 's/<node/\n<node/g' "$2" | grep -E "text=\"$1" | head -1 \
    | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' \
    | awk '{ print int(($1 + $3) / 2), int(($2 + $4) / 2) }' || true
}
item="$(center_of "Pin row [0-9]+" "$shots/android-menu-ui.xml")"
if [ -z "$item" ]; then
  echo "the long press opened no context menu:" >&2
  sed 's/<node/\n<node/g' "$shots/android-menu-ui.xml" | grep -o 'text="[^"]*"' >&2
  exit 1
fi
if [ "$(log | grep -c "androiddemo: row [0-9]* tapped" || true)" != "$taps" ]; then
  echo "the long press tapped the row" >&2
  exit 1
fi
read -r ix iy <<< "$item"
adb shell input tap "$ix" "$iy"
wait_for "androiddemo: row [0-9]+ pinned" 20

# A sideways swipe over the strip of chips scrolls it.
chip="$(center_of "Chip 1\"" "$shots/android-menu-ui.xml")"
if [ -z "$chip" ]; then
  echo "no chip in the accessibility tree" >&2
  exit 1
fi
read -r cx cy <<< "$chip"
adb shell input swipe $((cx + width / 4)) "$cy" $((cx - width / 4)) "$cy" 1000
wait_for "androiddemo: strip scrolled to [1-9][0-9]*" 20

adb shell input keyevent KEYCODE_TAB
sleep 1
adb shell input text "Stipple"
# Each key rebuilds the frame, which the emulator's software rendering makes slow.
wait_for 'androiddemo: text "Stipple"' 90
# The keyboard connected through the host view's InputConnection.
# A plain text field: capitalized sentences, corrected (0xc001).
wait_for "stipple: input connection created \(inputType 0xc001" 10
# Finish Gboard's mark on the typed word before starting an independent
# composition. Check the connection reads back the prefix at every step,
# including after replacing a joined emoji and deleting an accented letter.
wait_for 'stipple: input connection self-test: inputType .*composing "Stippleにほ", committed "Stipple日本🎉", deleted "Stipple日本", finished "Stipple日本!"' 30
wait_for 'androiddemo: text "Stipple日本!"' 60
sleep 2
adb exec-out screencap -p > "$shots/android-typed.png"

# The barcode field next to it asks for a number pad with a Done key: the
# input method starts over with TYPE_CLASS_NUMBER (0x2) and IME_ACTION_DONE
# (6, with no fullscreen or extract UI: 0x12000006).
adb shell input keyevent KEYCODE_TAB
wait_for "stipple: input connection created \(inputType 0x2, imeOptions 0x12000006" 20
# The system's input method service sees the same editor: required with
# STIPPLE_ANDROID_STRICT=1 (CI, where API 34 runs this; its dump's format
# varies between releases), a warning otherwise.
ime_seen=""
for _ in 1 2 3 4 5; do
  if adb shell dumpsys input_method | grep -qE "inputType=0x2( |$)"; then
    ime_seen=1
    break
  fi
  sleep 1
done
if [ -z "$ime_seen" ]; then
  adb shell dumpsys input_method | grep -E "inputType|imeOptions" | head -10 || true
  if [ "$strict" = 1 ]; then
    echo "dumpsys input_method doesn't show inputType=0x2" >&2
    exit 1
  fi
  echo "::warning::dumpsys input_method doesn't show inputType=0x2"
fi
adb shell input text "4006381333931"
wait_for 'androiddemo: code "4006381333931"' 60
# The app then presses the keyboard's action key through the connection
# (performEditorAction(IME_ACTION_DONE)), which submits the field.
wait_for "stipple: input connection self-test: inputType 0x2, imeOptions 0x12000006, action 6" 30
wait_for "androiddemo: code submitted 4006381333931" 20
# The keyboard's inset reaches the app while it shows: required with
# STIPPLE_ANDROID_STRICT=1 (CI), a warning otherwise (an emulator may show
# no keyboard).
if [ "$strict" = 1 ]; then
  wait_for "Stipple Android: keyboard inset [1-9]" 20 >/dev/null
elif ! log | grep -qE "Stipple Android: keyboard inset [1-9]"; then
  echo "::warning::no keyboard inset was reported"
fi
adb exec-out screencap -p > "$shots/android-number-field.png"

run_edit_menu_check

if ! adb shell pidof "$pkg" >/dev/null || log | grep -q "panicked"; then
  echo "the app crashed" >&2
  adb logcat -d | tail -60 >&2
  exit 1
fi

### Notifications and the document picker, through the buttons' accessibility
### nodes (their bounds come from a uiautomator dump).

# Notifications on Android 13+: the first asks for POST_NOTIFICATIONS (the
# permission was revoked before launch), through the results fragment. "Don't
# allow" drops it and makes the next one fail; once granted, one is posted.
tap_when 'text="Notify"'
# Never asked is NotDetermined (not Denied, though the system reports
# notifications off until the permission is granted), so
# permission::request asks...
wait_for "androiddemo: notifications NotDetermined" 20
wait_for "stipple: asking for .*android.permission.POST_NOTIFICATIONS" 20
wait_top "GrantPermissionsActivity" 20
adb exec-out screencap -p > "$shots/android-permission.png"
tap_when 'permission_deny_button'
wait_for "stipple: notification permission Some\(false\)" 20
# ... and its callback hears the answer.
wait_for "androiddemo: notifications answered Denied" 20
wait_for 'notification "Stipple test" not shown' 10
wait_top "$pkg" 20
tap_when 'text="Notify"'
wait_for "androiddemo: notify Err\(Os\(\"notifications aren't allowed\"\)\)" 20
adb shell pm grant "$pkg" android.permission.POST_NOTIFICATIONS
tap_when 'text="Notify"'
wait_for "androiddemo: notifications Granted" 20
wait_for "stipple: notification [0-9]+ posted" 20
sleep 1
# (Not just after "pkg=$pkg": with several notifications up, Android
# groups them and the group's summary comes first.)
if ! adb shell dumpsys notification --noredact | grep -q "android.title=String (Stipple test)"; then
  echo "the notification isn't in dumpsys notification:" >&2
  adb shell dumpsys notification --noredact | grep -A20 "pkg=$pkg" >&2 || true
  exit 1
fi
adb shell dumpsys notification --noredact | grep "pkg=$pkg" | head -1

# The document picker (DocumentsUI, through ACTION_OPEN_DOCUMENT): pick a file
# pushed to Downloads, and the app reads its name and contents.
printf 'Hello from the picker\n' > "$shots/stipple-pick.txt"
adb push "$shots/stipple-pick.txt" /sdcard/Download/stipple-pick.txt >/dev/null
adb shell rm -f /sdcard/Download/stipple-saved.txt
tap_when 'text="Open"'
wait_for "stipple: document picker started" 20
wait_top "documentsui" 30
sleep 2
adb exec-out screencap -p > "$shots/android-picker.png"
# It opens on Recent files (or where it was last); go to Downloads if needed.
if ! tap_node 'text="stipple-pick.txt"'; then
  tap_when 'content-desc="Show roots"'
  tap_when 'text="Downloads"'
  tap_when 'text="stipple-pick.txt"'
fi
wait_for 'androiddemo: opened "stipple-pick.txt" \(22 bytes\): "Hello from the picker"' 30
# Back out of the picker: the callback hears it was cancelled.
wait_top "$pkg" 20
tap_when 'text="Open"'
wait_top "documentsui" 30
sleep 1
adb shell input keyevent KEYCODE_BACK
wait_for "androiddemo: open cancelled" 20
# Saving (ACTION_CREATE_DOCUMENT): the picker suggests the file's name, and
# Save writes the bytes there.
wait_top "$pkg" 20
tap_when 'text="Save"'
wait_top "documentsui" 30
tap_when 'text="stipple-saved.txt"'
tap_when 'resource-id="android:id/button1"'
wait_for "androiddemo: saved true" 30
saved="$(adb shell cat /sdcard/Download/stipple-saved.txt)"
echo "saved: $saved"
case "$saved" in
  "Saved by androiddemo"*) ;;
  *) echo "stipple-saved.txt holds: $saved" >&2; exit 1 ;;
esac

# A folder (ACTION_OPEN_DOCUMENT_TREE, through dialog::pick_folder_then):
# Documents/stipple-folder, chosen in DocumentsUI and allowed; the app lists
# it, reads in.txt, writes out.txt twice and a file in a subfolder it makes,
# all through the document tree. Back cancels another.
folder_check() {
  adb shell rm -rf /sdcard/Documents/stipple-folder
  adb shell mkdir -p /sdcard/Documents/stipple-folder
  printf 'Hello from the folder\n' > "$shots/stipple-in.txt"
  adb push "$shots/stipple-in.txt" /sdcard/Documents/stipple-folder/in.txt >/dev/null
  wait_top "$pkg" 20 || return 1
  tap_when 'text="Dir"' || return 1
  wait_top "documentsui" 30 || return 1
  sleep 2
  # It opens where it was last, or on the device's storage: go there.
  if ! tap_node 'text="stipple-folder"'; then
    if ! tap_node 'text="Documents"'; then
      tap_when 'content-desc="Show roots"' || return 1
      # The device's storage, named after the device.
      tap_when 'text="(sdk_gphone[^"]*|Internal storage)"' || return 1
      tap_when 'text="Documents"' || return 1
    fi
    tap_when 'text="stipple-folder"' || return 1
  fi
  sleep 1
  tap_when 'text="(USE THIS FOLDER|Use this folder)"' || return 1
  tap_when 'resource-id="android:id/button1"' || return 1
  wait_for 'androiddemo: folder picked "stipple-folder" uri=true' 30 || return 1
  wait_for 'androiddemo: folder before=Ok\(\["in.txt"\]\) read=Ok\("Hello from the folder"\) wrote=Ok\(\(\)\) made=Ok\("deep"\) after=Ok\(\["in.txt", "made/", "out.txt"\]\)' 30 || return 1
  [ "$(adb shell cat /sdcard/Documents/stipple-folder/out.txt | tr -d '\r')" = replaced ] || return 1
  [ "$(adb shell cat /sdcard/Documents/stipple-folder/made/deep.txt | tr -d '\r')" = deep ] || return 1
  adb exec-out screencap -p > "$shots/android-folder.png" || true
  wait_top "$pkg" 20 || return 1
  tap_when 'text="Dir"' || return 1
  wait_top "documentsui" 30 || return 1
  sleep 1
  # Back goes up the folders the picker opened in first, then closes it.
  local i
  for ((i = 0; i < 6; i++)); do
    adb shell input keyevent KEYCODE_BACK
    sleep 2
    (($(count "androiddemo: folder cancelled") > 0)) && break
  done
  wait_for "androiddemo: folder cancelled" 10 || return 1
}
folder_ok=0
folder_check && folder_ok=1
# DocumentsUI now opens where the folder was picked, where Back goes up a
# folder instead of closing it: make it forget, for the checks below.
adb shell pm clear com.google.android.documentsui >/dev/null 2>&1 || true
if [ "$folder_ok" = 1 ]; then
  echo "android: a folder picked in DocumentsUI was listed, read and written through its document tree"
else
  echo "android: the folder picker check failed" >&2
  log | grep -E "androiddemo: folder|stipple: (folder|document)" | tail -10 >&2 || true
  exit 1
fi

# The share sheet (ACTION_SEND through the chooser), with a text, a URL and a
# file (through MediaStore on Android 10 and later): Back closes the chooser
# without picking a target, which the app hears as Cancelled. Then a haptic.
wait_top "$pkg" 20
files=0
((sdk >= 29)) && files=1
tap_when 'text="Share"'
wait_for "stipple: share chooser started \(request [0-9]+, $files files\)" 20
wait_top "ChooserActivity|ResolverActivity" 30
sleep 2
adb exec-out screencap -p > "$shots/android-share.png"
adb shell input keyevent KEYCODE_BACK
wait_for "androiddemo: share Cancelled" 20
wait_top "$pkg" 20
tap_when 'text="Buzz"'
wait_for "androiddemo: haptic" 10

# The process dies while the picker is up, and Android brings the activity
# back with its saved state: the results fragment was dropped from it, so the
# restore doesn't trip over a class only Stipple's loader knows.
wait_top "$pkg" 20
tap_when 'text="Open"'
wait_top "documentsui" 30
sleep 1
old_pid="$(adb shell pidof "$pkg" | tr -d '\r')"
adb shell am kill "$pkg"
sleep 1
if adb shell pidof "$pkg" >/dev/null; then
  # am kill only ends processes it deems safe to; a debuggable app's own
  # user can end it too.
  adb shell run-as "$pkg" kill -9 "$old_pid" || true
  sleep 1
fi
adb logcat -c
adb shell input keyevent KEYCODE_BACK
wait_for "Stipple Android: window [0-9]+x[0-9]+ presented=true" 60
new_pid="$(adb shell pidof "$pkg" | tr -d '\r')"
echo "restored after process death: pid $old_pid -> $new_pid"
if [ -z "$new_pid" ] || [ "$new_pid" = "$old_pid" ] || adb logcat -d | grep -qE "FATAL EXCEPTION|Unable to instantiate fragment"; then
  echo "the activity didn't come back cleanly after process death:" >&2
  adb logcat -d | grep -E "AndroidRuntime|FATAL|Fragment" | tail -30 >&2 || true
  exit 1
fi
sleep 2
fi
# Quick mode skipped the typing above: the floating edit menu, which differs
# between releases, gets a word typed into the name field to select.
if [ "$quick" = 1 ]; then
  adb shell input keyevent KEYCODE_TAB
  sleep 1
  adb shell input text "Stipple"
  wait_for 'androiddemo: text "Stipple"' 90
  sleep 2
  run_edit_menu_check
fi
# The checks below look for their own lines.
adb logcat -c

# A Back the app doesn't handle (the tap count is 0) goes to the system. The
# first Back may only close the soft keyboard.
if ((sdk >= 33)); then
  # Predictive back: the app said it wouldn't go back, so the system goes
  # back without asking it (a root activity moves to the background).
  backgrounds="$(count "androiddemo: lifecycle Background")"
  for _ in 1 2 3; do
    adb shell input keyevent KEYCODE_BACK
    sleep 3
    (($(count "androiddemo: lifecycle Background") > backgrounds)) && break
  done
  if (($(count "androiddemo: lifecycle Background") <= backgrounds)); then
    echo "Back didn't leave the app" >&2
    log | tail -20 >&2
    exit 1
  fi
  if log | grep -q "androiddemo: back not handled"; then
    echo "the app was asked about a Back it said it wouldn't take" >&2
    exit 1
  fi
  echo "android: Back went to the system (predictive back)"
else
  for _ in 1 2 3; do
    adb shell input keyevent KEYCODE_BACK
    sleep 3
    log | grep -q "androiddemo: back not handled" && break
  done
  wait_for "androiddemo: back not handled" 10
  # The activity's onBackPressed then finishes it (or, on Android 12, moves
  # it to the back).
  wait_for "androiddemo: lifecycle Background" 20
  echo "android: Back went to the system (onBackPressed)"
fi

# Process death (not in quick mode; not indented, like the block above).
# Back in the foreground (the activity Back finished starts again, or one
# moved to the back returns), two taps (the count is 0 again).
if [ "$quick" != 1 ]; then
frames="$(count "Stipple Android: window [0-9]+x[0-9]+ presented=true")"
adb shell am start -n "$pkg/android.app.NativeActivity" >/dev/null
for _ in $(seq 30); do
  (($(count "Stipple Android: window [0-9]+x[0-9]+ presented=true") > frames)) && break
  sleep 1
done
sleep 2
adb shell input tap "$tap_x" "$tap_y"
wait_for "androiddemo: tapped 1" 30
sleep 1
adb shell input tap "$tap_x" "$tap_y"
wait_for "androiddemo: tapped 2" 30
# Home: the app goes to the background and saves its state.
adb shell input keyevent KEYCODE_HOME
wait_for "androiddemo: saved taps=2" 30
wait_for "stipple: saved [0-9]+ bytes of state" 10
# End the backgrounded process, as the system would to free memory.
pid="$(adb shell pidof "$pkg" | tr -d '\r')"
adb shell am kill "$pkg"
sleep 2
if adb shell pidof "$pkg" >/dev/null; then
  # am kill only ends processes it deems safe to; a debuggable app's own
  # user can end it too.
  adb shell run-as "$pkg" kill -9 "$pid" || true
  sleep 2
fi
if adb shell pidof "$pkg" >/dev/null; then
  echo "the app's process didn't end" >&2
  exit 1
fi
echo "android: process $pid ended"
# Starting it again recreates the activity from the saved Bundle.
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
wait_for "stipple: restoring [0-9]+ bytes of saved state" 60
wait_for 'androiddemo: restored taps=2 ' 30
wait_for "Stipple Android: window [0-9]+x[0-9]+ presented=true" 60
sleep 3
adb exec-out screencap -p > "$shots/android-restored.png"
adb shell uiautomator dump /sdcard/stipple-ui.xml >/dev/null
adb shell cat /sdcard/stipple-ui.xml > "$shots/android-restored-ui.xml"
if ! grep -q "Tapped 2 times" "$shots/android-restored-ui.xml"; then
  echo "the restored app doesn't show the restored count:" >&2
  sed 's/<node/\n<node/g' "$shots/android-restored-ui.xml" | grep -o 'text="[^"]*"' >&2
  exit 1
fi
echo "android: state restored after process death"
fi

# Quick mode skipped the permission checks above, which grant it.
if ((sdk >= 33)); then
  adb shell pm grant "$pkg" android.permission.POST_NOTIFICATIONS
fi

# Scheduled notifications: Later schedules one ten seconds on. The app goes
# to the background and its process ends; the alarm starts it again for the
# APK's Alarm receiver (classes.dex), which posts the notification. A tap on
# it starts the activity, which hears which notification it was. (A timeout
# from here on also shows these unfiltered logcat lines.)
verbose_waits="AndroidRuntime|ActivityTaskManager|ActivityManager: (Start proc|Killing)|Tapped|NativeActivity|UnsatisfiedLink|FATAL"
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
wait_top "$pkg" 30
adb logcat -c
tap_when 'text="Later"' 30
wait_for 'stipple: notification "androiddemo-later" scheduled in' 20
wait_for 'androiddemo: pending \[.*"androiddemo-later".*\]' 10
adb shell input keyevent KEYCODE_HOME
sleep 2
pid="$(adb shell pidof "$pkg" | tr -d '\r')"
adb shell am kill "$pkg"
sleep 1
if [ -n "$pid" ] && adb shell pidof "$pkg" >/dev/null; then
  adb shell run-as "$pkg" kill -9 "$pid" || true
fi
wait_for 'stipple: scheduled notification "androiddemo-later" posted' 60
sleep 1
# (Not just after "pkg=$pkg": with several notifications up, Android
# groups them and the group's summary comes first.)
if ! adb shell dumpsys notification --noredact | grep -q "android.title=String (Scheduled from androiddemo)"; then
  echo "the scheduled notification isn't in dumpsys notification:" >&2
  adb shell dumpsys notification --noredact | grep -A20 "pkg=$pkg" >&2 || true
  exit 1
fi
adb shell cmd statusbar expand-notifications
sleep 2
adb exec-out screencap -p > "$shots/android-scheduled.png"
tap_when 'text="Scheduled from androiddemo"' 20
wait_for 'androiddemo: notification tapped "androiddemo-later"' 60
adb shell cmd statusbar collapse || true
echo "android: scheduled notification shown with the process gone, and its tap heard"

# A tap while the activity runs: NativeActivity doesn't pass onNewIntent on,
# so the notification opens the APK's Tapped activity, which reports the id
# and brings the app back. Same process, no new activity.
wait_top "$pkg" 30
pid="$(adb shell pidof "$pkg" | tr -d '\r')"
adb logcat -c
tap_when 'text="Later"' 30
wait_for 'stipple: scheduled notification "androiddemo-later" posted' 60
sleep 1
adb shell cmd statusbar expand-notifications
sleep 2
adb exec-out screencap -p > "$shots/android-scheduled-alive.png"
tap_when 'text="Scheduled from androiddemo"' 20
wait_for 'androiddemo: notification tapped "androiddemo-later"' 30
adb shell cmd statusbar collapse || true
wait_top "$pkg/android.app.NativeActivity" 20
if [ "$(adb shell pidof "$pkg" | tr -d '\r')" != "$pid" ]; then
  echo "the tap started the process again (pid $pid before)" >&2
  exit 1
fi
echo "android: scheduled notification tapped while the activity runs, its id heard"

# The text the scripts self-test checked, on screen: the Scripts chip
# opens a page of it, kept as a screenshot; Close goes back to the demo.
tap_when 'text="Scripts"' 30
wait_for "androiddemo: scripts shown" 20
sleep 3
adb exec-out screencap -p > "$shots/android-scripts.png"
tap_when 'text="Close"' 20
wait_for "androiddemo: scripts closed" 20
echo "android: the scripts page drew (android-scripts.png)"
echo "android: all checks passed"

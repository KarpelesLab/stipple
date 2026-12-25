#!/usr/bin/env bash
# Install cameraview on a device or emulator (the one adb talks to), grant it
# the camera, start it, and check frames arrive that aren't blank:
#
#   examples/cameraview/test-on-device.sh cameraview.apk [screenshot-dir]
#
# The app logs `cameraview: frame N WxH rotation R luma mean M spread S` every
# 30 frames (logcat, tag `stipple`); a spread above 8 is a picture with some
# contrast in it (the emulator's emulated camera shows a moving scene), not a
# black or flat frame. Before granting, the app must report the permission
# not determined, and the camera unopened.
#
# Then the camera service turns the app away as it starts, the way it does
# an app it doesn't count as active yet (`cmd media.camera set-uid-state
# idle`, lifted once it was turned away): the camera must open all the
# same, asked again (`stipple: camera opened on try N`). The camera
# service's own lines from each launch land in camera-service*.log, and are
# printed when a launch didn't open.
set -euo pipefail

apk="${1:-cameraview.apk}"
out="${2:-visual_output}"
pkg=com.karpeleslab.stipple.camera
mkdir -p "$out"

adb wait-for-device
adb install -r -g "$apk" >/dev/null 2>&1 || adb install -r "$apk"
# Start clean, without the permission, then with it.
adb shell pm revoke "$pkg" android.permission.CAMERA 2>/dev/null || true
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
sleep 5
adb logcat -d -s stipple:I > "$out/cameraview-denied.log" || true
grep -E "cameraview: lenses .* permission (NotDetermined|Denied)" "$out/cameraview-denied.log"
adb shell am force-stop "$pkg"

adb shell pm grant "$pkg" android.permission.CAMERA
adb logcat -c
adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
log="$out/cameraview.log"
for _ in $(seq 1 60); do
  adb logcat -d -s stipple:I > "$log" || true
  if grep -qE "cameraview: frame [0-9]+ .* spread (9|[1-9][0-9]+)$" "$log"; then
    break
  fi
  sleep 1
done
adb exec-out screencap -p > "$out/stipple-android-camera.png" || true
echo "=== cameraview log ==="
grep -E "cameraview|stipple: (asking|camera)" "$log" || true
# Why the camera service refused, if it did.
service_log() {
  adb logcat -d -v threadtime -b main -b system \
    | grep -aE " (CameraService|ACameraManager|Camera2ClientBase): " > "$1" || true
  if ! grep -q "cameraview: opened" "$2"; then
    echo "=== camera service ==="
    cat "$1"
  fi
}
service_log "$out/camera-service.log" "$log"
grep -q "cameraview: lenses .* permission Granted" "$log"
grep -q "cameraview: opened" "$log"
# Frames with a picture: a spread of 9 or more.
grep -qE "cameraview: frame [0-9]+ .* spread (9|[1-9][0-9]+)$" "$log"
echo "cameraview: frames arrive, not blank"

# Turned away as it starts: it opens once the camera service lets it.
adb shell am force-stop "$pkg"
trap 'adb shell cmd media.camera reset-uid-state "$pkg" >/dev/null 2>&1 || true' EXIT
adb shell cmd media.camera set-uid-state "$pkg" idle
adb logcat -c
adb shell am start -n "$pkg/android.app.NativeActivity" >/dev/null
log="$out/cameraview-refused.log"
# Let it in once it was turned away (or gave up waiting for that).
for _ in $(seq 1 80); do
  adb logcat -d -s stipple:I > "$log" || true
  grep -qE "stipple: camera .* refused|cameraview: open" "$log" && break
  sleep 0.25
done
adb shell cmd media.camera reset-uid-state "$pkg"
for _ in $(seq 1 30); do
  adb logcat -d -s stipple:I > "$log" || true
  grep -qE "cameraview: (opened|open failed)" "$log" && break
  sleep 1
done
echo "=== cameraview log, turned away as it starts ==="
grep -E "cameraview: (lenses|opened|open failed)|stipple: camera" "$log" || true
service_log "$out/camera-service-refused.log" "$log"
grep -q "stipple: camera .* refused (-10012), asking again" "$log"
grep -q "stipple: camera opened on try" "$log"
grep -q "cameraview: opened" "$log"
echo "cameraview: turned away as it starts, opens once let"

#!/usr/bin/env bash
# Stipple's examples built for x86_64 (an Intel Mac, or Rosetta 2 on Apple
# silicon), each through a self-test that exits on its own. On x86_64 a
# method returning a struct over 16 bytes (an NSRect) is sent through
# objc_msgSend_stret, which arm64 doesn't have (objc::msg_send in
# src/platform/native/objc.rs); a send cast wrongly crashes as the app
# starts. The checks are visual.yml's visual-macos ones:
#
# - asyncdemo and canvasdemo: a window, timers, the frame clock and drawing.
# - window: the accessibility tree (each element's frame converted to the
#   screen, convertRect:toView:) and the text input client.
# - dropdemo: a file dropped through the view's dragging methods.
# - menudemo: the menu bar and a context menu at a point of the view.
# - mediabrowser: the reference app's self-test, off screen and in a window.
# - sessionsdemo: an NSAlert sheet the self-test answers.
# - fontdemo --check: text through Core Text's fonts.
# - framepacing: CVDisplayLink frames; spritedemo on Metal where there is a
#   Metal device (built with --features mtl).
# - nativegallery: real AppKit controls (frames, clips, a press on Save, the
#   field typed into).
#
#   bash .github/scripts/intel-macos.sh <x86_64 examples directory>
#
# The apps take the keyboard focus and nativegallery's extras post a wheel
# through the window server: never run it on a desktop someone is using.
#
# EXPECT_ARCH (x86_64 by default; arm64 to run the same checks on an arm64
# build) is the architecture the examples must be built for. OUT_DIR as
# elsewhere. Exits 1, with ::error:: lines, if a check fails.
set -uo pipefail

bin=${1:?usage: intel-macos.sh <x86_64 examples directory>}
out=${OUT_DIR:-visual_output}/intel
mkdir -p "$out"

echo "machine: $(uname -m)"
arch=${EXPECT_ARCH:-x86_64}
if ! file "$bin/asyncdemo" | grep -q "$arch"; then
  echo "::error::Intel macOS: $bin/asyncdemo isn't an $arch build"
  file "$bin/asyncdemo"
  exit 1
fi

fail=0
# macOS has no `timeout`; perl's alarm stands in for it.
limit() { perl -e 'alarm shift; exec @ARGV' "$@"; }
# check <name> <log> <pattern>...: each pattern (grep -E) in the log.
check() {
  local name=$1 log=$2 missed=0
  shift 2
  for p in "$@"; do
    if ! grep -qE -- "$p" "$log"; then
      echo "::error::Intel macOS, $name: no '$p' in its log"
      missed=1
    fi
  done
  if [ "$missed" = 0 ]; then
    echo "ok: $name"
  else
    fail=1
    echo "=== $log ==="
    tail -n 60 "$log"
  fi
}
# A crash shows as the signal's exit status (128 + n).
status() {
  if [ "$2" -ge 128 ]; then
    echo "::error::Intel macOS, $1: exited with status $2 (signal $(($2 - 128)))"
    fail=1
  fi
}

limit 60 "$bin/asyncdemo" --selftest > "$out/async.log" 2>&1
status asyncdemo $?
check asyncdemo "$out/async.log" 'asyncdemo: ticks=10 result="10! = 3628800"' \
  'asyncdemo: spinner ok' 'asyncdemo: event loop exited'

limit 60 "$bin/canvasdemo" --selftest > "$out/canvas.log" 2>&1
status canvasdemo $?
check canvasdemo "$out/canvas.log" 'canvasdemo: selftest ok'

STIPPLE_COCOA_A11Y=1 "$bin/window" > "$out/window.log" 2>&1 &
pid=$!
sleep 6
if kill -0 "$pid" 2>/dev/null; then
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
else
  wait "$pid"
  status window $?
fi
check window "$out/window.log" '^Cocoa window number: ' \
  'Cocoa a11y: element=true role=AXGroup label=Stipple' 'Cocoa a11y: children=1' \
  'role=AXStaticText label=Welcome to Stipple' \
  'Cocoa ime: conforms=true context=true marked=true'

dropped="$(cd "$out" && pwd)/dropped.txt"
echo hello > "$dropped"
STIPPLE_COCOA_DROP="$dropped" limit 60 "$bin/dropdemo" --expect 1 --timeout 30 \
  > "$out/drop.log" 2>&1
status dropdemo $?
check dropdemo "$out/drop.log" \
  'Cocoa drop: wrote=true ops=\[1, 1, 1\] prepared=true performed=true' \
  'dropdemo: drop files \[".*dropped.txt"\]' 'dropdemo: selftest ok'

# No Cmd+C here (visual.yml's run has it): that would set the pasteboard.
STIPPLE_COCOA_MENU_SELFTEST='perform=Edit/Add Item;key=cmd+d;right=320,300' \
  limit 60 "$bin/menudemo" > "$out/menu.log" 2>&1
status menudemo $?
check menudemo "$out/menu.log" 'Cocoa menu selftest: done' \
  '^Cocoa menu: Edit: Add Item \[d\]' '^menudemo: Added item 1 ' '^menudemo: Added item 2 ' \
  '^Cocoa context menu: open: Add Item \[d\], Clear, -, Color >' '^menudemo: Added item 3 '

STIPPLE_COCOA_A11Y=1 limit 240 "$bin/mediabrowser" --selftest --hold 4 --out "$out" \
  > "$out/mediabrowser.log" 2>&1
status mediabrowser $?
check mediabrowser "$out/mediabrowser.log" 'mediabrowser: selftest ok' 'mediabrowser: window ok'

STIPPLE_DEBUG_DIALOG=1 "$bin/sessionsdemo" --alert-selftest > "$out/alert.log" 2>&1 &
pid=$!
for _ in $(seq 60); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$pid" 2>/dev/null; then
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
else
  wait "$pid"
  status sessionsdemo $?
fi
check sessionsdemo "$out/alert.log" 'message box: NSAlert sheet' \
  'NSAlert answered 1001 -> Some\(1\)' 'sessionsdemo: answered button=Some\(1\)' \
  'sessionsdemo: event loop exited'

limit 120 "$bin/fontdemo" --check > "$out/fonts.log" 2>&1
status fontdemo $?
check fontdemo "$out/fonts.log" 'fontdemo: ok'

limit 60 "$bin/framepacing" > "$out/framepacing.log" 2>&1
status framepacing $?
check framepacing "$out/framepacing.log" 'framepacing: ok'

STIPPLE_RENDERER=metal limit 120 "$bin/spritedemo" --selftest > "$out/sprite.log" 2>&1
status spritedemo $?
if grep -q 'stipple: drawing with Metal' "$out/sprite.log"; then
  check spritedemo "$out/sprite.log" \
    'spritedemo selftest: .* after the warm-up 0 textures and 0 canvas bytes uploaded'
else
  echo "note: spritedemo: no Metal device here, drawn on the CPU"
  check spritedemo "$out/sprite.log" 'spritedemo selftest: '
fi

NATIVEGALLERY_SELFTEST=1 STIPPLE_COCOA_A11Y=1 "$bin/nativegallery" > "$out/native.log" 2>&1 &
pid=$!
for _ in $(seq 120); do
  grep -q 'nativegallery selftest: ' "$out/native.log" && break
  kill -0 "$pid" 2>/dev/null || break
  sleep 1
done
if kill -0 "$pid" 2>/dev/null; then
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
else
  wait "$pid"
  status nativegallery $?
fi
check nativegallery "$out/native.log" 'nativegallery selftest: passed'

exit $fail

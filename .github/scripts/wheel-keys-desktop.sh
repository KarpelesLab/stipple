#!/usr/bin/env bash
# The wheel and modified keys under GNOME's Mutter and KDE's KWin, as a
# mouse, a touchpad and a keyboard give them, through each compositor's own
# way in for a remote desktop (wayland-desktop-input.py: Mutter's
# org.gnome.Mutter.RemoteDesktop, KWin's libei socket from
# org.kde.KWin.EIS.RemoteDesktop), into the examples the sway step drives
# (wheel-keys-wayland.sh), with its checks where the app's log tells:
#
# - pointerdemo: a notch down and up (one line each way), sideways both
#   ways, a finger scroll's pixels; on Mutter in phases (Started, Moved,
#   Ended). KWin passes on no scroll source for these, so its pixels come
#   with no phase and the fingers lifting ends no gesture. Then the devices
#   are removed and others made (a mouse unplugged and plugged back in): the
#   wheel must reach the app again.
# - rawkeys: Shift+Tab and Ctrl+Shift+T reach the element with their
#   modifiers and physical keys; the menu's Ctrl+T runs its command and
#   never reaches it.
# - clipboarddemo: Shift+Left twice selects two characters and Shift+Home to
#   the start, which typing replaces; Ctrl+A selects all, which typing
#   replaces. The app prints each change as "field: <text>".
#
#   bash .github/scripts/wheel-keys-desktop.sh mutter|kwin [examples directory]
#
# Runs under the compositor already up (WAYLAND_DISPLAY, and the session
# bus it is on: DBUS_SESSION_BUS_ADDRESS), headless on a 1280x800 output.
# Neither has a screenshot protocol a bare client can use, nor says where it
# put a window, so scrolldemo and tabledemo (checked by their frames) aren't
# driven, and the pointer finds pointerdemo's pad by moving until the app
# says it's hovered. Needs python3-gi, and libei1 for KWin. OUT_DIR as
# elsewhere. Exits 1, with ::error:: lines, if a check fails.
set -uo pipefail

comp=${1:?mutter or kwin}
bin=${2:-target/release/examples}
out=${OUT_DIR:-visual_output}
mkdir -p "$out"

fail=0
pass() { echo "ok: $1"; }
miss() { echo "::error::wheel and keys (Wayland, $comp): $1"; fail=1; }
check() { # test arguments... -- what: `[ ARGS ]`
  local what="${*: -1}"
  if [ "${@:1:$#-2}" ]; then pass "$what"; else miss "$what"; fi
}
expect() { # regex, what: a line of the app's log, within 3 s
  for _ in $(seq 30); do
    if grep -qE -- "$1" "$log"; then pass "$2"; return; fi
    sleep 0.1
  done
  miss "$2 (no line matching '$1' in $log)"
}
count() { grep -cE -- "$1" "$log" || true; }

# --- the input devices: commands through a FIFO on fd 7 --------------------
ilog="$out/wk-$comp-input.log"
in_pid=""
start_input() {
  local fifo="$out/input.fifo" made
  made=$(grep -c '^ok input' "$ilog" 2>/dev/null || true)
  rm -f "$fifo"
  mkfifo "$fifo"
  python3 .github/scripts/wayland-desktop-input.py "$comp" < "$fifo" >> "$ilog" 2>&1 &
  in_pid=$!
  exec 7> "$fifo"
  for _ in $(seq 100); do
    [ "$(grep -c '^ok input' "$ilog")" -gt "${made:-0}" ] && return 0
    kill -0 "$in_pid" 2>/dev/null || break
    sleep 0.1
  done
  miss "no input devices (see $ilog)"
  cat "$ilog"
  return 1
}
# Removes the devices (the seat loses them) and ends the client: `quit`, as
# the FIFO's end comes only once every process holding its write end closed
# it (the apps start without fd 7); a client still there after 5 s is killed.
stop_input() {
  [ -n "$in_pid" ] || return 0
  (echo quit >&7) 2>/dev/null
  exec 7>&-
  for _ in $(seq 50); do
    kill -0 "$in_pid" 2>/dev/null || break
    sleep 0.1
  done
  if kill -0 "$in_pid" 2>/dev/null; then
    miss "the input client didn't end on quit (see $ilog)"
    kill "$in_pid" 2>/dev/null
  fi
  wait "$in_pid" 2>/dev/null
  in_pid=""
}
inp() { # a command (see wayland-desktop-input.py), once the compositor took it
  local n
  n=$(grep -c '^ok ' "$ilog")
  # In a subshell: a client gone would SIGPIPE the script itself.
  (echo "$*" >&7) 2>/dev/null
  for _ in $(seq 100); do
    [ "$(grep -c '^ok ' "$ilog")" -gt "$n" ] && return 0
    kill -0 "$in_pid" 2>/dev/null || break
    sleep 0.05
  done
  miss "the compositor didn't take '$*' (see $ilog)"
  return 1
}

# --- the apps ---------------------------------------------------------------
pid=""
run_app() { # name, arguments...: up, configured and focused
  local name=$1
  shift
  log="$out/wk-$comp-$name.log"
  err="$out/wk-$comp-$name.err.log"
  # Without fd 7: an app holding the FIFO's write end would keep it open.
  STIPPLE_WAYLAND_DEBUG=1 "$bin/$name" "$@" > "$log" 2> "$err" 7>&- &
  pid=$!
  for _ in $(seq 100); do
    grep -q 'stipple wayland: focus true' "$err" && break
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  if ! grep -q 'stipple wayland: focus true' "$err"; then
    miss "$name opened no focused window (see $err)"
    tail -n 20 "$err"
    stop_app
    return 1
  fi
  sleep 1   # drawn
  echo "$name: up and focused"
}
stop_app() {
  [ -n "$pid" ] && kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  pid=""
  sleep 0.5
}
cleanup() {
  stop_app
  stop_input
}
trap cleanup EXIT

hovered() { [ "$(grep '^hovered: ' "$log" | tail -n 1)" = "hovered: true" ]; }

start_input || exit 1

# --- pointerdemo: wheel notches, a finger's pixels, devices coming back ----
if run_app pointerdemo; then
  # The compositor placed the window: the pad is all of it, so the first
  # spot (the output's middle, then a grid) where the app says it's hovered.
  spot=""
  for y in 400 $(seq 100 100 700); do
    for x in 640 $(seq 100 100 1200); do
      inp move "$x" "$y"
      sleep 0.2
      if hovered; then spot="$x $y"; break 2; fi
    done
  done
  if [ -z "$spot" ]; then
    miss "the pointer never hovered pointerdemo's pad"
  else
    read -r sx sy <<< "$spot"
    echo "pointerdemo's pad under ($sx, $sy)"
    inp move $((sx + 1)) "$sy"
    inp wheel v 1
    expect '^wheel dx=-?0 dy=1 unit=Lines' "a notch down is a line down"
    inp wheel v -1
    expect '^wheel dx=-?0 dy=-1 unit=Lines' "a notch up is a line up"
    inp wheel h 1
    expect '^wheel dx=1 dy=-?0 unit=Lines' "a notch right is a line right"
    inp wheel h -1
    expect '^wheel dx=-1 dy=-?0 unit=Lines' "a notch left is a line left"
    inp scroll v 7.5
    inp scroll v 5
    inp stop v
    if [ "$comp" = mutter ]; then
      expect '^wheel dx=-?0 dy=7.5 unit=Pixels phase=Started' "a finger scroll starts, in pixels"
      expect '^wheel dx=-?0 dy=5 unit=Pixels phase=Moved' "it moves"
      expect '^wheel .* unit=Pixels phase=Ended' "it ends when the fingers lift"
    else
      # KWin sends these with no axis_source: pixels, and no gesture.
      expect '^wheel dx=-?0 dy=7.5 unit=Pixels phase=None' "a scroll's pixels (KWin gives no source: no phase)"
      expect '^wheel dx=-?0 dy=5 unit=Pixels phase=None' "more pixels"
      sleep 0.5
      if grep -q 'phase=Ended' "$log"; then
        miss "the scroll stopping ended a gesture that never began"
      else
        pass "the scroll stopping ends no gesture (none began)"
      fi
    fi
    # Unplugged (the seat loses its devices), then plugged back in.
    wheels=$(count '^wheel dx=-?0 dy=1 unit=Lines')
    hovers=$(count '^hovered: true')
    stop_input
    sleep 1
    start_input
    sleep 1
    inp move "$sx" "$sy"
    inp move $((sx + 1)) "$sy"
    inp wheel v 1
    sleep 0.5
    n=$(count '^wheel dx=-?0 dy=1 unit=Lines')
    check "$n" -gt "$wheels" -- "the wheel reached the app from devices that came back ($n notches down)"
    n=$(count '^hovered: true')
    check "$n" -gt "$hovers" -- "the pad was hovered again ($n times)"
  fi
  grep 'pointer\|keyboard\|seat capabilities' "$err" | grep -v 'present' | tail -n 12
  echo "=== pointerdemo ==="; cat "$log"
  stop_app
fi

# --- rawkeys: modifiers, physical keys, and the menu's shortcut first ------
if run_app rawkeys; then
  inp key tab
  inp key shift tab
  inp key ctrl shift t
  inp key ctrl t
  sleep 1
  expect "^rawkeys: Pressed Tab phys=Tab mods=shift\+ " "Shift+Tab"
  expect "^rawkeys: Pressed Char\('[tT]'\) phys=KeyT mods=ctrl\+shift\+ " "Ctrl+Shift+T"
  expect "^rawkeys: menu new tab" "Ctrl+T runs the menu's command"
  if grep -qE "^rawkeys: Pressed Char\('t'\) phys=KeyT mods=ctrl\+ " "$log"; then
    miss "Ctrl+T reached the element"
  else
    pass "Ctrl+T never reached the element"
  fi
  echo "=== rawkeys ==="; grep -v 'repeat=true' "$log"
  stop_app
fi

# --- clipboarddemo: Shift-select, Ctrl+A -----------------------------------
if run_app clipboarddemo; then
  inp key tab
  inp key end
  inp down shift
  inp key left
  inp key left
  inp up shift
  inp type X
  expect '^field: ClX$' "Shift+Left twice selected two characters, which X replaced"
  inp key shift home
  inp type Z
  expect '^field: Z$' "Shift+Home selected to the start, which Z replaced"
  inp key end
  inp type ip
  expect '^field: Zip$' "End, then typing"
  inp key ctrl a
  inp type Yy
  expect '^field: Yy$' "Ctrl+A selected all, which Yy replaced"
  echo "=== clipboarddemo ==="; cat "$log"
  stop_app
fi

stop_input
echo "=== input ==="; cat "$ilog"
if [ "$fail" != 0 ]; then
  echo "wheel and keys (Wayland, $comp): FAILED"
  exit 1
fi
echo "wheel and keys (Wayland, $comp): ok"

#!/usr/bin/env bash
# The wheel and modified keys under sway, as a mouse, a touchpad and a
# keyboard give them: a virtual pointer (zwlr_virtual_pointer_v1, from
# wayland-pointer.py: wheel notches as axis_discrete, a finger's pixels with
# axis_source and axis_stop) and wtype's virtual keyboard with Shift or Ctrl
# held, into the examples the X11 jobs drive with xdotool, with those jobs'
# checks (.github/workflows/visual.yml: interaction-x11, visual-scroll,
# visual-table, visual-clipboard):
#
# - pointerdemo: a notch down and up (one line each way), sideways both
#   ways, a finger scroll's pixels in phases (Started, Moved, Ended); then
#   the virtual pointer is destroyed and another one made (a mouse unplugged
#   and plugged back in): the wheel must reach the app again.
# - scrolldemo: eight notches over the list scroll it (more than 2,000
#   pixels change); a mouse drag over it doesn't.
# - tabledemo: the wheel over the body scrolls the rows; a sideways wheel
#   scrolls the columns and their headers, the frozen "#" column and its
#   header staying put, and the bottom bar's thumb goes from its left end to
#   its right one.
# - rawkeys: Shift+Tab and Ctrl+Shift+T reach the element with their
#   modifiers; the menu's Ctrl+T runs its command and never reaches it.
#   (wtype numbers its own keycodes: physical keys say nothing here.)
# - clipboarddemo: Shift+Left twice selects two characters and Shift+Home to
#   the start, which typing replaces; Ctrl+A selects all, which typing
#   replaces. The app prints each change as "field: <text>".
#
#   bash .github/scripts/wheel-keys-wayland.sh [examples directory]
#
# Runs under a headless sway already up (WAYLAND_DISPLAY, SWAYSOCK) whose
# config floats every window at the top-left with no border (as the X11
# jobs' windows sit at the root's), on a 1024x768 output; a window sway
# configured at another size first is resized to the X11 jobs' size.
# Positions are the X11 jobs', from the window's content as sway's tree has
# it. Needs wtype,
# grim, ImageMagick and python3. OUT_DIR as elsewhere. Exits 1, with ::error::
# lines, if a check fails.
set -uo pipefail

bin=${1:-target/release/examples}
out=${OUT_DIR:-visual_output}
mkdir -p "$out"

fail=0
pass() { echo "ok: $1"; }
miss() { echo "::error::wheel and keys (Wayland): $1"; fail=1; }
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

# --- the virtual pointer: commands through a FIFO, alive while fd 7 is open
plog="$out/wk-pointer.log"
ptr_pid=""
start_pointer() {
  local fifo="$out/pointer.fifo" made
  made=$(grep -c '^ok virtual pointer' "$plog" 2>/dev/null || true)
  rm -f "$fifo"
  mkfifo "$fifo"
  python3 .github/scripts/wayland-pointer.py 1024 768 < "$fifo" >> "$plog" 2>&1 &
  ptr_pid=$!
  exec 7> "$fifo"
  for _ in $(seq 50); do
    [ "$(grep -c '^ok virtual pointer' "$plog")" -gt "${made:-0}" ] && return 0
    kill -0 "$ptr_pid" 2>/dev/null || break
    sleep 0.1
  done
  miss "no virtual pointer (see $plog)"
  cat "$plog"
  return 1
}
# Destroys the pointer (the seat loses it) and ends its client: `quit`, as
# the end of the FIFO comes only once every process holding its write end
# closed it (the apps are started without fd 7, but a client that doesn't
# end in 5 s is killed rather than waited for).
stop_pointer() {
  [ -n "$ptr_pid" ] || return 0
  (echo quit >&7) 2>/dev/null
  exec 7>&-
  for _ in $(seq 50); do
    kill -0 "$ptr_pid" 2>/dev/null || break
    sleep 0.1
  done
  if kill -0 "$ptr_pid" 2>/dev/null; then
    miss "the virtual pointer's client didn't end on quit (see $plog)"
    kill "$ptr_pid" 2>/dev/null
  fi
  wait "$ptr_pid" 2>/dev/null
  ptr_pid=""
}
ptr() { # a command (see wayland-pointer.py), once the compositor took it
  local n
  n=$(grep -c '^ok ' "$plog")
  # In a subshell: a client gone would SIGPIPE the script itself.
  (echo "$*" >&7) 2>/dev/null
  for _ in $(seq 50); do
    [ "$(grep -c '^ok ' "$plog")" -gt "$n" ] && return 0
    kill -0 "$ptr_pid" 2>/dev/null || break
    sleep 0.05
  done
  miss "the virtual pointer didn't take '$*' (see $plog)"
  return 1
}

# --- the apps ---------------------------------------------------------------
pid=""
# The content of the window of process $1, as sway's tree has it: "x y w h".
geometry() {
  swaymsg -t get_tree | python3 -c '
import json, sys
pid = int(sys.argv[1])
def walk(n):
    if n.get("pid") == pid:
        r, w = n["rect"], n["window_rect"]
        print(r["x"] + w["x"], r["y"] + w["y"], w["width"], w["height"])
        sys.exit(0)
    for k in n.get("nodes", []) + n.get("floating_nodes", []):
        walk(k)
walk(json.load(sys.stdin))
sys.exit(1)' "$1"
}
run_app() { # name, its content's width and height, arguments...
  local name=$1 want="$2 $3" geom=""
  shift 3
  log="$out/wk-$name.log"
  # Without fd 7: an app holding the FIFO's write end would keep it open.
  STIPPLE_WAYLAND_DEBUG=1 "$bin/$name" "$@" > "$log" 2> "$out/wk-$name.err.log" 7>&- &
  pid=$!
  for _ in $(seq 40); do
    geom=$(geometry "$pid" 2>/dev/null) && break
    sleep 0.25
  done
  if [ -z "$geom" ]; then
    miss "$name opened no window"
    return 1
  fi
  sleep 2   # floated and moved by the config's rule, drawn
  geom=$(geometry "$pid")
  read -r X Y W H <<< "$geom"
  if [ "$W $H" != "$want" ]; then
    # Configured at the tiled size before the rule floated it: the size the
    # X11 jobs' window has, at the top-left.
    echo "$name: ${W}x$H, resizing to ${want/ /x}"
    swaymsg "[pid=$pid] floating enable, resize set width ${want% *} px height ${want#* } px, move absolute position 0 0"
    sleep 1.5
    geom=$(geometry "$pid")
    read -r X Y W H <<< "$geom"
  fi
  echo "$name: content at ($X, $Y), ${W}x$H"
}
stop_app() {
  [ -n "$pid" ] && kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  pid=""
  sleep 0.5
}
cleanup() {
  stop_app
  stop_pointer
}
trap cleanup EXIT

at() { echo "$((X + $1)) $((Y + $2))"; }
shot() { grim -g "$X,$Y ${W}x$H" "$out/$1.png"; }
ae() { # a, b, [crop WxH+X+Y]: the pixels that differ
  local a="$out/$1.png" b="$out/$2.png"
  if [ $# -ge 3 ]; then
    convert "$a" -crop "$3" +repage "$out/crop-a.png"
    convert "$b" -crop "$3" +repage "$out/crop-b.png"
    a="$out/crop-a.png" b="$out/crop-b.png"
  fi
  compare -metric AE "$a" "$b" null: 2>&1 | awk '{printf "%d", $1}' || true
}
luma() { convert "$out/$1.png" -crop 1x1+"$2"+"$3" +repage -format '%[fx:int(255*luminance)]' info:; }
settle() { # until two shots half a second apart match
  shot "$1"
  for _ in $(seq 20); do
    sleep 0.5
    shot "$1-now"
    if [ "$(ae "$1" "$1-now")" = 0 ]; then break; fi
    mv "$out/$1-now.png" "$out/$1.png"
  done
  rm -f "$out/$1-now.png"
}

start_pointer || exit 1

# --- pointerdemo: wheel notches, a finger's pixels, a pointer coming back --
if run_app pointerdemo 400 300; then
  ptr move $(at 200 150)
  ptr move $(at 201 150)
  ptr wheel v 1
  expect '^wheel dx=-?0 dy=1 unit=Lines' "a notch down is a line down"
  ptr wheel v -1
  expect '^wheel dx=-?0 dy=-1 unit=Lines' "a notch up is a line up"
  ptr wheel h 1
  expect '^wheel dx=1 dy=-?0 unit=Lines' "a notch right is a line right"
  ptr wheel h -1
  expect '^wheel dx=-1 dy=-?0 unit=Lines' "a notch left is a line left"
  ptr scroll v 7.5
  expect '^wheel dx=-?0 dy=7.5 unit=Pixels phase=Started' "a finger scroll starts, in pixels"
  ptr scroll v 5
  expect '^wheel dx=-?0 dy=5 unit=Pixels phase=Moved' "it moves"
  ptr stop v
  expect '^wheel .* unit=Pixels phase=Ended' "it ends when the fingers lift"
  # Unplugged (the seat has no pointer), then plugged back in.
  stop_pointer
  sleep 1
  start_pointer
  sleep 1
  ptr move $(at 200 150)
  ptr move $(at 201 150)
  ptr wheel v 1
  sleep 0.5
  n=$(count '^wheel dx=-?0 dy=1 unit=Lines')
  check "$n" -ge 2 -- "the wheel reached the app from a pointer that came back ($n notches down)"
  n=$(count '^hovered: true')
  check "$n" -ge 2 -- "the pad was hovered again ($n times)"
  grep 'pointer\|seat capabilities' "$out/wk-pointerdemo.err.log" | grep -v 'present' | tail -n 12
  echo "=== pointerdemo ==="; cat "$log"
  stop_app
fi

# --- scrolldemo: the wheel over the list (visual-scroll) -------------------
if run_app scrolldemo 420 360; then
  shot wl-scroll-before
  ptr move $(at 210 200)
  sleep 0.5
  for _ in 1 2 3 4 5 6 7 8; do ptr wheel v 1; done
  sleep 1
  settle wl-scroll-after
  n=$(ae wl-scroll-before wl-scroll-after)
  check "$n" -gt 2000 -- "the wheel scrolled the list: $n pixels changed"
  ptr move $(at 210 300)
  ptr press
  for y in 280 260 240 220 200 180; do ptr move $(at 210 $y); done
  ptr release
  sleep 1
  shot wl-scroll-dragged
  n=$(ae wl-scroll-after wl-scroll-dragged)
  check "$n" -lt 200 -- "a mouse drag over the list didn't scroll it: $n pixels changed"
  stop_app
fi

# --- tabledemo: the wheel and the sideways wheel (visual-table) ------------
if run_app tabledemo 900 560; then
  shot wl-table
  ptr move $(at 250 300)
  sleep 0.5
  for _ in 1 2 3 4 5 6 7 8; do ptr wheel v 1; done
  ptr move $(at 252 302)
  sleep 1
  settle wl-table-scrolled
  n=$(ae wl-table wl-table-scrolled)
  check "$n" -gt 2000 -- "the wheel scrolled the table: $n pixels changed"
  ptr move $(at 250 300)
  for _ in $(seq 20); do ptr wheel h 1; done
  sleep 1
  settle wl-table-sideways
  b=wl-table-scrolled a=wl-table-sideways
  frozen=$(ae $b $a 60x370+20+100) frozen_head=$(ae $b $a 60x22+20+74)
  head=$(ae $b $a 380x22+90+74) body=$(ae $b $a 380x370+90+100)
  check "$frozen" -eq 0 -a "$frozen_head" -eq 0 -a "$head" -gt 300 -a "$body" -gt 5000 -- \
    "sideways: frozen column $frozen and its header $frozen_head unchanged, the other headers $head and the body $body changed"
  lb=$(luma $b 60 483) la=$(luma $a 60 483) rb=$(luma $b 440 483) ra=$(luma $a 440 483)
  check "$lb" -lt "$la" -a "$ra" -lt "$rb" -- "the sideways bar: left $lb -> $la, right $rb -> $ra"
  rm -f "$out/crop-a.png" "$out/crop-b.png"
  stop_app
fi

# --- rawkeys: modifiers, and the menu's shortcut first ---------------------
if run_app rawkeys 800 440; then
  wtype -s 500 -d 120 -k Tab -M shift -k Tab -m shift -M ctrl -M shift -k t -m shift -m ctrl \
    -M ctrl -k t -m ctrl 2>> "$out/wtype.log"
  sleep 1
  expect "^rawkeys: Pressed Tab phys=\? mods=shift\+ " "Shift+Tab"
  expect "^rawkeys: Pressed Char\('[tT]'\) phys=\? mods=ctrl\+shift\+ " "Ctrl+Shift+T"
  expect "^rawkeys: menu new tab" "Ctrl+T runs the menu's command"
  if grep -qE "^rawkeys: Pressed Char\('t'\) phys=\? mods=ctrl\+ " "$log"; then
    miss "Ctrl+T reached the element"
  else
    pass "Ctrl+T never reached the element"
  fi
  echo "=== rawkeys ==="; grep -v 'repeat=true' "$log"
  stop_app
fi

# --- clipboarddemo: Shift-select, Ctrl+A -----------------------------------
if run_app clipboarddemo 640 240; then
  wtype -s 500 -d 120 -k Tab -k End -M shift -k Left -k Left -m shift -- X 2>> "$out/wtype.log"
  expect '^field: ClX$' "Shift+Left twice selected two characters, which X replaced"
  wtype -s 500 -d 120 -M shift -k Home -m shift -- Z 2>> "$out/wtype.log"
  expect '^field: Z$' "Shift+Home selected to the start, which Z replaced"
  wtype -s 500 -d 120 -k End -- "ip" 2>> "$out/wtype.log"
  expect '^field: Zip$' "End, then typing"
  wtype -s 500 -d 120 -M ctrl -k a -m ctrl -- Yy 2>> "$out/wtype.log"
  expect '^field: Yy$' "Ctrl+A selected all, which Yy replaced"
  echo "=== clipboarddemo ==="; cat "$log"
  stop_app
fi

stop_pointer
if [ "$fail" != 0 ]; then
  echo "wheel and keys (Wayland): FAILED"
  exit 1
fi
echo "wheel and keys (Wayland): ok"

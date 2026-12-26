#!/usr/bin/env bash
# The wheel and modified keys on macOS, as a mouse, a trackpad and a
# keyboard give them: CGEvents posted at the HID tap by a small Swift helper
# (wheel-keys-macos.swift) into the examples the X11 jobs drive with
# xdotool, with those jobs' checks (.github/workflows/visual.yml:
# interaction-x11, visual-scroll, visual-table, visual-clipboard):
#
# - pointerdemo: a wheel notch down and up (kCGScrollEventUnitLine: one line
#   each way), sideways both ways, a trackpad's pixels (kCGScrollEventUnitPixel:
#   37 px are 37 px), a trackpad gesture's phases (began, changed, ended),
#   Shift+right click.
# - scrolldemo: eight notches over the list scroll it (more than 2,000
#   pixels change); a mouse drag over the list doesn't (its content, left of
#   the overlay scroll bar, which may show while the pointer moves).
# - tabledemo: the wheel over the body scrolls the rows; a sideways wheel
#   scrolls the columns and their headers, the frozen "#" column and its
#   header staying put.
# - rawkeys: the Control key, Ctrl+D, Cmd+K (Meta), Shift+A (with its text,
#   which the element takes: no text follows), Tab and Shift+Tab (the left
#   Shift's side) reach the element with their physical keys and modifiers;
#   the menu's Cmd+T runs its command and never reaches it.
# - clipboarddemo: Shift+Left twice selects two characters, which typing
#   replaces; Cmd+A selects all, which typing replaces; Cmd+A, Cmd+C puts the
#   field on the pasteboard (pbpaste reads it), Cmd+Right, Cmd+V doubles it
#   (End only scrolls on a Mac, as Cocoa's scrollToEndOfDocument:); the
#   layout's dead key (Option+E, then E) types é; Ctrl+A goes to the line's
#   start and Ctrl+E to its end (Cocoa's bindings; on trial: a miss is an
#   ::error:: line that doesn't fail the run). The app prints each change
#   as "field: <text>".
#
#   bash .github/scripts/wheel-keys-macos.sh [examples directory]
#
# Posting events needs the Accessibility permission (the helper says whether
# it has it). Positions are the X11 jobs' (the window's content area, in
# points); screenshots are `screencapture -R` of it, thresholds scaled to the
# display's pixels. OUT_DIR as elsewhere. Exits 1, with ::error:: lines, if a
# check fails. Never run it on a desktop someone is using: it moves the
# pointer and types.
set -uo pipefail

bin=${1:-target/release/examples}
out=${OUT_DIR:-visual_output}
mkdir -p "$out" target
helper=target/wheel-keys-macos
if ! swiftc -O -o "$helper" .github/scripts/wheel-keys-macos.swift; then
  echo "::error::wheel and keys (macOS): the helper doesn't compile"
  exit 1
fi
"$helper" trusted
echo "natural scrolling: $(defaults read -g com.apple.swipescrolldirection 2>/dev/null || echo unset)"

fail=0
pass() { echo "ok: $1"; }
told=""
miss() {
  echo "::error::wheel and keys (macOS): $1"
  fail=1
  # Once per app: who had the keyboard then (another app or a dialog in
  # front, secure event input on).
  if [ -z "$told" ]; then
    told=1
    "$helper" frontmost
    echo "secure event input: $(ioreg -l -w 0 | grep -o 'kCGSSessionSecureInputPID"=[0-9]*' | head -1 || true)"
  fi
}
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

# A check on trial: a miss is an ::error:: line, but doesn't fail the run.
trial_expect() { # regex, what
  for _ in $(seq 30); do
    if grep -qE -- "$1" "$log"; then pass "$2 (on trial)"; return; fi
    sleep 0.1
  done
  echo "::error::wheel and keys (macOS), on trial (not failing the run): $2 (no line matching '$1' in $log)"
}

pid=""
run_app() { # name, content width and height (points), arguments...
  local name=$1 cw=$2 ch=$3 geom=""
  shift 3
  log="$out/wk-$name.log"
  told=""
  "$bin/$name" "$@" > "$log" 2>&1 &
  pid=$!
  for _ in $(seq 40); do
    geom=$("$helper" window "$pid" "$cw" "$ch" 2>/dev/null) && break
    sleep 0.25
  done
  if [ -z "$geom" ]; then
    miss "$name opened no window"
    return 1
  fi
  read -r X Y W H <<< "$geom"
  "$helper" front "$pid"
  sleep 1.5
  echo "$name: content at ($X, $Y), ${W}x$H points"
}
stop_app() {
  [ -n "$pid" ] && kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  pid=""
  sleep 0.5
}
trap 'stop_app' EXIT

# A point of the content area, on the screen.
at() { echo "$((X + $1)) $((Y + $2))"; }
shot() { screencapture -x -R "$X,$Y,$W,$H" "$out/$1.png"; }
# The pixels that differ between two shots, in a crop (w h x y, points).
ae() { "$helper" ae "$out/$1.png" "$out/$2.png" "$W" "${@:3}"; }
# Pixels to the point, squared: thresholds in points² become pixels.
area() {
  local px
  px=$(sips -g pixelWidth "$out/$1.png" | awk '/pixelWidth/ {print $2}')
  echo $(( (px * px) / (W * W) ))
}
# Until three shots half a second apart match (a scroll animating to its
# place, an overlay scroll bar fading, are done).
settle() {
  local same=0
  shot "$1"
  for _ in $(seq 30); do
    sleep 0.5
    shot "$1-now"
    if [ "$(ae "$1" "$1-now")" = 0 ]; then
      same=$((same + 1))
      [ "$same" -ge 3 ] && break
    else
      same=0
      mv "$out/$1-now.png" "$out/$1.png"
    fi
  done
  rm -f "$out/$1-now.png"
}

# --- pointerdemo: the wheel's units and a trackpad's phases ----------------
if run_app pointerdemo 400 300; then
  "$helper" move $(at 200 150)
  "$helper" move $(at 201 150)
  "$helper" wheel line -1
  expect '^wheel dx=-?0 dy=1 unit=Lines phase=None' "a notch towards the user is a line down"
  "$helper" wheel line 1
  expect '^wheel dx=-?0 dy=-1 unit=Lines phase=None' "a notch away is a line up"
  "$helper" wheel line 0 -1
  expect '^wheel dx=1 dy=-?0 unit=Lines' "a notch sideways is a line right"
  "$helper" wheel line 0 1
  expect '^wheel dx=-1 dy=-?0 unit=Lines' "and a line left"
  "$helper" wheel pixel -37
  expect '^wheel dx=-?0 dy=37 unit=Pixels phase=None' "a trackpad's 37 px are 37 px"
  for p in "-5 0 began" "-10 0 changed" "-10 0 changed" "0 0 ended"; do
    "$helper" wheel pixel $p
  done
  expect '^wheel dx=-?0 dy=5 unit=Pixels phase=Started' "a trackpad gesture starts"
  expect '^wheel dx=-?0 dy=10 unit=Pixels phase=Moved' "it moves"
  expect '^wheel .* unit=Pixels phase=Ended' "it ends"
  "$helper" click $(at 200 150) right shift
  expect '^pointer Down button=Some\(Right\) .* shift=true' "Shift+right click"
  echo "=== pointerdemo ==="; cat "$log"
  stop_app
fi

# --- scrolldemo: the wheel over the list (visual-scroll) -------------------
if run_app scrolldemo 420 360; then
  shot mac-scroll-before
  "$helper" move $(at 210 200)
  for _ in 1 2 3 4 5 6 7 8; do "$helper" wheel line -1; done
  sleep 1
  settle mac-scroll-after
  n=$(ae mac-scroll-before mac-scroll-after)
  check "$n" -gt 2000 -- "the wheel scrolled the list: $n pixels changed"
  a=$(area mac-scroll-after)
  "$helper" drag $(at 210 300) $(at 210 180)
  sleep 1
  shot mac-scroll-dragged
  n=$(ae mac-scroll-after mac-scroll-dragged 320 240 30 80)
  check "$n" -lt $((200 * a)) -- "a mouse drag over the list didn't scroll it: $n pixels changed"
  stop_app
fi

# --- tabledemo: the wheel and the sideways wheel (visual-table) ------------
if run_app tabledemo 900 560; then
  shot mac-table
  a=$(area mac-table)
  "$helper" move $(at 250 300)
  for _ in 1 2 3 4 5 6 7 8; do "$helper" wheel line -1; done
  "$helper" move $(at 252 302)
  sleep 1
  settle mac-table-scrolled
  n=$(ae mac-table mac-table-scrolled)
  check "$n" -gt 2000 -- "the wheel scrolled the table: $n pixels changed"
  "$helper" move $(at 250 300)
  for _ in $(seq 20); do "$helper" wheel line 0 -1; done
  sleep 1
  settle mac-table-sideways
  frozen=$(ae mac-table-scrolled mac-table-sideways 60 370 20 100)
  frozen_head=$(ae mac-table-scrolled mac-table-sideways 60 22 20 74)
  head=$(ae mac-table-scrolled mac-table-sideways 380 22 90 74)
  body=$(ae mac-table-scrolled mac-table-sideways 380 370 90 100)
  check "$frozen" -eq 0 -a "$frozen_head" -eq 0 -a "$head" -gt $((300 * a)) -a "$body" -gt $((5000 * a)) -- \
    "sideways: frozen column $frozen and its header $frozen_head unchanged, the other headers $head and the body $body changed"
  stop_app
fi

# --- rawkeys: physical keys and modifiers (interaction-x11) ----------------
if run_app rawkeys 800 440; then
  "$helper" keys tab +300            # focus the element (no raw handler yet)
  # Never Control twice in a row: that's the runner's Dictation shortcut,
  # and Dictation takes the keys that follow (run 51852015275 lost Tab,
  # Shift+Tab and Cmd+T to it, with its window on screen until the end).
  "$helper" keys ctrl +600 cmd+k ctrl+d A tab shift+tab +300 cmd+t +800
  expect "^rawkeys: Pressed Control phys=ControlLeft .* loc=Left" "the Control key, the left one"
  expect "^rawkeys: Pressed Char\('d'\) phys=KeyD mods=ctrl\+ " "Ctrl+D"
  expect "^rawkeys: Pressed Char\('k'\) phys=KeyK mods=meta\+ " "Cmd+K, as Meta"
  expect "^rawkeys: Pressed Char\('A'\) phys=KeyA mods=shift\+ .*text=Some\(\"A\"\)" "Shift+A, with its text"
  expect "^rawkeys: Pressed Tab phys=Tab mods=- " "Tab"
  expect "^rawkeys: Pressed Tab phys=Tab mods=shift\+ sides=0x02" "Shift+Tab, the left Shift"
  expect "^rawkeys: menu new tab" "Cmd+T runs the menu's command"
  if grep -q "^rawkeys: Pressed Char('t')" "$log"; then
    miss "Cmd+T reached the element"
  else
    pass "Cmd+T never reached the element"
  fi
  # The element's raw handler took Shift+A: its text doesn't follow.
  if grep -q '^rawkeys: on_key Text("A")' "$log"; then
    miss "Shift+A's text followed the press the element took"
  else
    pass "the element took Shift+A, and no text followed"
  fi
  echo "=== rawkeys ==="; cat "$log"
  stop_app
fi

# --- clipboarddemo: Shift-select, Cmd+A, Cmd+C / Cmd+V ---------------------
printf 'before' | pbcopy
if run_app clipboarddemo 640 240; then
  "$helper" keys tab +300            # focus the field ("Clip")
  shot mac-clip-before
  a=$(area mac-clip-before)
  # Cmd+Right to the line's end (End, on a Mac, moves no caret).
  "$helper" keys cmd+right shift+left shift+left X
  expect '^field: ClX$' "Shift+Left twice selected two characters, which X replaced"
  "$helper" keys cmd+a Y y
  expect '^field: Yy$' "Cmd+A selected all, which Yy replaced"
  "$helper" keys cmd+a C o p y
  expect '^field: Copy$' "Cmd+A again, Copy"
  "$helper" keys cmd+a cmd+c +500
  clip=$(pbpaste)
  check "$clip" = "Copy" -- "Cmd+C put the field on the pasteboard: '$clip'"
  "$helper" keys cmd+right cmd+v
  expect '^field: CopyCopy$' "Cmd+Right, Cmd+V doubled the field"
  # The layout's dead key goes through the input method: Option+E marks ´,
  # E commits é.
  "$helper" keys alt+e e
  expect '^field: CopyCopyé$' "Option+E, E typed é through the dead key"
  # Cocoa's Control bindings, as a text field's: Ctrl+A to the line's
  # start, Ctrl+E to its end (with a key between the two Control presses).
  "$helper" keys ctrl+a W
  trial_expect '^field: WCopyCopyé$' "Ctrl+A went to the line's start, where W typed"
  "$helper" keys ctrl+e Z
  trial_expect '^field: WCopyCopyéZ$' "Ctrl+E went to the line's end, where Z typed"
  sleep 0.5
  shot mac-clip-after
  n=$(ae mac-clip-before mac-clip-after)
  check "$n" -gt $((60 * a)) -- "the paste changed the field: $n pixels"
  echo "=== clipboarddemo ==="; cat "$log"
  stop_app
fi

if [ "$fail" != 0 ]; then
  echo "wheel and keys (macOS): FAILED"
  exit 1
fi
echo "wheel and keys (macOS): ok"

#!/usr/bin/env bash
# Drive macOS's own open and save panels (NSOpenPanel / NSSavePanel, and
# the open panel choosing a folder) from outside examples/filedialog, as a
# user would, and check what the app got.
#
#   bash .github/scripts/filedialog-macos.sh <filedialog binary> [case...]
#
# The cases are open, save, cancel (the default: those three), folder and
# folder-cancel. For each, `filedialog <open|save|folder> --window` opens
# the panel from its window's event loop, and a Swift helper
# (filedialog-macos.swift) finds the panel through the AX API (among the
# app's windows or the open and save panel service's), goes to a path
# through the Go To sheet (Cmd+Shift+G), names the file for Save, and
# presses Open, Save or Cancel. Then the app must print the path (Open),
# the path and the file written there with the expected bytes (Save), the
# folder and the file in it (folder), or NONE (Cancel). Each failure is a
# "::error::" line; the exit status is 1 if there was one. OUT_DIR (default
# visual_output) gets the logs and the helper's screenshots.
set -uo pipefail

app="$1"
shift
cases=("$@")
[ ${#cases[@]} -gt 0 ] || cases=(open save cancel)
out=${OUT_DIR:-visual_output}
mkdir -p "$out" target
helper=target/filedialog-macos
fail=0
error() { echo "::error::filedialog-macos: $*"; fail=1; }

if ! swiftc -O -o "$helper" .github/scripts/filedialog-macos.swift; then
  error "the helper doesn't compile"
  exit 1
fi
sw_vers

# The AX API and posting keys need the accessibility permission. When the
# helper hasn't got it, add it to the system TCC database (GitHub's macOS
# runners run with SIP off), as the AX steps of visual-macos do for axprobe.
if ! "$helper" trusted; then
  db="/Library/Application Support/com.apple.TCC/TCC.db"
  sudo sqlite3 "$db" "INSERT OR REPLACE INTO access (service, client, client_type, auth_value, auth_reason, auth_version, flags) VALUES ('kTCCServiceAccessibility', '$PWD/$helper', 1, 2, 4, 1, 0);" \
    && echo "added $PWD/$helper to the system TCC database" \
    || echo "couldn't write the system TCC database"
  sleep 2
  "$helper" trusted || echo "filedialog-macos: still not trusted; trying anyway"
fi

# A folder of our own, by its real path (the panels hand back resolved ones).
base=${RUNNER_TEMP:-$PWD/target}
mkdir -p "$base/stipple-dialogs"
dir=$(cd "$base/stipple-dialogs" && pwd -P)
pick="$dir/pick-me.txt"
echo "a file to open" > "$pick"
save="$dir/saved-by-dialog.txt"
rm -f "$save"
# What examples/filedialog writes (SAVED there).
saved="Saved by stipple's filedialog example."
# The folder to choose, with a file in it that the app must list.
folder="$dir/a-folder"
mkdir -p "$folder"
echo "a file in the folder" > "$folder/in-the-folder.txt"
none="NONE: no file chosen (cancelled, or no dialog here)"

run_case() { # run_case <name> <mode> <helper action> [path]
  local name=$1 mode=$2
  shift 2
  local log="$out/filedialog-$name.log" status=0
  echo "=== $name ==="
  "$app" "$mode" --window > "$log" 2>&1 &
  local pid=$!
  SHOT_PREFIX="$out/stipple-macos-filedialog-$name" \
    perl -e 'alarm 120; exec @ARGV' "$helper" "$pid" "$@" || status=$?
  # The app prints what it got and exits once the panel has answered.
  for _ in $(seq 40); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
  if kill -0 "$pid" 2>/dev/null; then
    error "$name: the app didn't exit after the panel"
    kill "$pid" 2>/dev/null || true
  fi
  wait "$pid" 2>/dev/null || true
  echo "--- app output ($name) ---"
  cat "$log"
  case "$status" in
    0) ;;
    3) error "$name: the AX API was refused (no accessibility permission)" ;;
    4) error "$name: no open or save panel showed" ;;
    5) error "$name: the path couldn't be entered in the panel" ;;
    6) error "$name: the panel's button couldn't be pressed, or the panel stayed" ;;
    142) error "$name: the helper timed out" ;;
    *) error "$name: the helper failed (exit $status)" ;;
  esac
}
has() { grep -qxF -- "$2" "$1" || { error "missing from $(basename "$1"): $2"; }; }
cancelled() { # cancelled <name>: NONE, and no path
  has "$out/filedialog-$1.log" "$none"
  if grep -q '^PICKED:' "$out/filedialog-$1.log"; then
    error "$1: the app printed a path"
  fi
}

for c in "${cases[@]}"; do
  case "$c" in
    open)
      run_case open open open "$pick"
      has "$out/filedialog-open.log" "PICKED: $pick"
      has "$out/filedialog-open.log" "filedialog: event loop exited"
      ;;
    save)
      run_case save save save "$save"
      has "$out/filedialog-save.log" "PICKED: $save"
      has "$out/filedialog-save.log" "WROTE: $((${#saved} + 1)) bytes"
      if [ ! -f "$save" ]; then
        error "save: no file at $save"
      elif [ "$(cat "$save")" != "$saved" ] || [ "$(wc -c < "$save" | tr -d ' ')" != "$((${#saved} + 1))" ]; then
        error "save: $save holds \"$(cat "$save")\", not \"$saved\""
      else
        echo "ok: $save holds what the app wrote"
      fi
      ;;
    cancel)
      run_case cancel open cancel
      cancelled cancel
      ;;
    folder)
      run_case folder folder folder "$folder"
      has "$out/filedialog-folder.log" "PICKED: $folder"
      has "$out/filedialog-folder.log" "ENTRY: in-the-folder.txt"
      has "$out/filedialog-folder.log" "filedialog: event loop exited"
      ;;
    folder-cancel)
      run_case folder-cancel folder cancel
      cancelled folder-cancel
      ;;
    *) error "no case \"$c\" (open, save, cancel, folder, folder-cancel)" ;;
  esac
done

if [ "$fail" != 0 ]; then
  echo "filedialog-macos: FAILED"
  exit 1
fi
echo "filedialog-macos: passed (${cases[*]})"

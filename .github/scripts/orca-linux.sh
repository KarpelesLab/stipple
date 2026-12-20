#!/usr/bin/env bash
# Run Orca, the GNOME screen reader, against a running Stipple app (touchdemo)
# and check what it says: Orca logs every utterance ("SPEECH OUTPUT: '...'")
# to its debug file whether or not a speech synthesizer can be heard. Tab
# moves the focus into the app's text field and typing echoes into it; Orca
# must speak the window, the focused entry and two characters reached with
# Left (a combining accent and a joined emoji). Tab again focuses the button
# "Row 0", which Orca must speak, and Space (TAB_COMMAND with "space" for
# "Tab") presses it: the app logs the tap. Then two more Tabs and Space press
# "Row 2", whose toast the app announces (object:announcement): whether Orca
# speaks "Row 2 tapped" is reported, not required. Runs
# inside a private session bus (dbus-run-session); the display is the
# caller's.
#
# usage: orca-linux.sh APP OUT_DIR TAB_COMMAND TYPE_COMMAND
set -uo pipefail
APP=$1
OUT=$2
TAB=$3
TYPE=$4
mkdir -p "$OUT"
dbus-send --session --print-reply --dest=org.a11y.Bus /org/a11y/bus \
  org.a11y.Bus.GetAddress > /dev/null 2>&1 || true

"$APP" > "$OUT/orca-app.log" 2>&1 &
APP_PID=$!
sleep 3
orca --version || true
orca --replace --debug --debug-file="$OUT/orca-debug.out" > "$OUT/orca.log" 2>&1 &
ORCA_PID=$!
# Orca starts, finds the desktop's applications and the active window.
sleep 12
$TAB
sleep 4
$TYPE
sleep 4
# With Orca 48 the very first Tab can be processed after the entry
# already has focus. Approach it again from the button to hear its role.
if ! grep -ai "SPEECH OUTPUT" "$OUT/orca-debug.out" | grep -iE "entry|text" >/dev/null; then
  $TAB
  sleep 2
  ${TAB/Tab/shift+Tab}
  sleep 2
fi
# Use the field's EditableText interface since X keymaps needn't have the
# emoji. Only the real arrow presses that follow should yield utterances
# containing a single cluster, as opposed to an echo of the entire entry.
status=0
python3 - <<'PY' || status=1
import pyatspi
import time

field = pyatspi.findDescendant(
    pyatspi.Registry.getDesktop(0),
    lambda node: node.getRole() == pyatspi.ROLE_ENTRY and node.getState().contains(pyatspi.STATE_FOCUSED))
sample = "a👩‍🚒e\u0301z"
field.queryEditableText().setTextContents(sample)
for _ in range(40):
    if field.queryText().getText(0, -1) == sample and field.queryText().caretOffset == len(sample):
        break
    time.sleep(0.25)
else:
    raise RuntimeError("the focused field did not receive the sample text")
PY
for _ in 1 2 3; do
  sleep 1
  ${TAB/Tab/Left}
done
sleep 2
$TAB
sleep 4
${TAB/Tab/space}
sleep 3
# On to "Row 2" and press it: its toast is announced.
$TAB
sleep 2
$TAB
sleep 2
${TAB/Tab/space}
sleep 4
kill "$ORCA_PID" "$APP_PID" 2>/dev/null
wait 2>/dev/null

grep -a "SPEECH OUTPUT" "$OUT/orca-debug.out" > "$OUT/orca-speech.txt" 2>/dev/null
echo "=== what Orca said ==="
cat "$OUT/orca-speech.txt"
echo "=== orca stdout/stderr ==="
tail -n 30 "$OUT/orca.log"
# Orca read the app: the focused field (an entry, "text" in some Orca
# versions), named once the typed text is in it.
grep -qiE "entry|text" "$OUT/orca-speech.txt" || {
  echo "FAILED: Orca never spoke the focused entry"
  echo "=== the end of Orca's debug log ==="
  tail -n 80 "$OUT/orca-debug.out"
  exit 1
}
echo "ok: Orca spoke the focused entry"
for cluster in $'e\u0301' '👩‍🚒'; do
  if grep -Fq "SPEECH OUTPUT: '$cluster'" "$OUT/orca-speech.txt"; then
    echo "ok: Orca read '$cluster' as one character"
  else
    echo "FAILED: no whole character '$cluster' in Orca's speech"
    status=1
  fi
done
# Tab on to the button: Orca speaks it, and Space presses it.
if grep -q "Row 0" "$OUT/orca-speech.txt"; then
  echo "ok: Orca spoke the focused button 'Row 0'"
else
  echo "FAILED: Orca never spoke the button 'Row 0' after Tab"
  status=1
fi
if grep -q "^touchdemo: row 0 tapped" "$OUT/orca-app.log"; then
  echo "ok: Space on the focused button pressed it: the app logged the tap"
else
  echo "FAILED: Space on the focused button didn't press it"
  tail -n 20 "$OUT/orca-app.log"
  status=1
fi
# Reported only: the toast's announcement.
if grep -q "^touchdemo: toast" "$OUT/orca-app.log"; then
  if grep -q "Row 2 tapped" "$OUT/orca-speech.txt"; then
    echo "ok: Orca spoke the toast 'Row 2 tapped' (its announcement)"
  else
    echo "warning: the app raised its toast, but Orca didn't speak 'Row 2 tapped' (not required)"
  fi
else
  echo "warning: Space on 'Row 2' raised no toast (not required)"
fi
exit $status

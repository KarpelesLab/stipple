#!/usr/bin/env bash
# The desktop's color scheme switched while a Stipple app runs, on Linux
# (X11), through the real XDG desktop portal:
#
#   bash .github/scripts/appearance-linux.sh target/release/examples/textinput [out dir]
#
# Needs DISPLAY (Xvfb). It runs itself again under dbus-run-session, on a
# private session bus whose activated services (dconf's) share its
# environment, and starts there xdg-desktop-portal and its GTK backend,
# xdg-desktop-portal-gtk, whose Settings implementation serves
# org.freedesktop.appearance color-scheme from GSettings'
# org.gnome.desktop.interface color-scheme, stored by dconf (the packages
# xdg-desktop-portal, xdg-desktop-portal-gtk, gsettings-desktop-schemas,
# dconf-gsettings-backend, dconf-service, dconf-cli, libglib2.0-bin and
# xdotool, ImageMagick for `import`). A portals.conf in a private
# XDG_CONFIG_HOME picks the GTK backend: no desktop is running to name one,
# and the portal serves Settings only from the backends its configuration
# names.
#
# textinput runs under Theme::native() (STIPPLE_TEXTINPUT_NATIVE) and logs
# its look (STIPPLE_TEXTINPUT_THEME). It reads color-scheme from the portal
# at start (ReadOne) and, on a thread of its own, hears the portal's
# SettingChanged signal. Starting from prefer-light, `gsettings set ...
# color-scheme prefer-dark` and then back must each reach the running app:
# the log line `textinput: theme dark|light`, and a screenshot of its window
# whose left edge (its background) reads below 100 luma in the dark and
# above 150 in the light (appearance-luma.py). The portal's own logs and the
# SettingChanged signals it sent are kept in the out dir, with the
# screenshots (x11-appearance-*.png).
#
# Exits 1 with what failed (as ::error:: lines on GitHub).
set -uo pipefail

app="${1:?usage: appearance-linux.sh <textinput binary> [out dir]}"
out="${2:-visual_output}"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$out"
: "${DISPLAY:?needs an X display}"

# First, a configuration of our own (the portal's backend choice, dconf's
# database, a runtime directory), then the same script on a bus of its own
# that the services it activates inherit it from.
if [ -z "${APPEARANCE_LINUX_WORK:-}" ]; then
  work="$(mktemp -d)"
  export APPEARANCE_LINUX_WORK="$work" XDG_CONFIG_HOME="$work/config" \
    NO_AT_BRIDGE=1 GSETTINGS_BACKEND=dconf
  if [ -z "${XDG_RUNTIME_DIR:-}" ] || [ ! -w "${XDG_RUNTIME_DIR:-/nonexistent}" ]; then
    export XDG_RUNTIME_DIR="$work/runtime"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
  fi
  mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal"
  printf '[preferred]\ndefault=gtk\n' > "$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
  dbus-run-session -- bash "$0" "$@"
  status=$?
  rm -rf "$work"
  exit "$status"
fi
: "${DBUS_SESSION_BUS_ADDRESS:?no session bus from dbus-run-session}"

pids=()
cleanup() {
  for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
}
trap cleanup EXIT

failures=()
fail() {
  failures+=("$1")
  echo "FAILED: $1" >&2
}
finish() {
  echo "=== app log ==="; cat "$out/x11-appearance.log" 2>/dev/null || true
  echo "=== SettingChanged signals ==="; cat "$out/x11-appearance-signals.log" 2>/dev/null || true
  if [ "${#failures[@]}" -gt 0 ]; then
    echo "=== xdg-desktop-portal ==="; tail -40 "$out/x11-appearance-portal.log" 2>/dev/null || true
    echo "=== xdg-desktop-portal-gtk ==="; tail -40 "$out/x11-appearance-portal-gtk.log" 2>/dev/null || true
    for f in "${failures[@]}"; do
      [ -n "${GITHUB_ACTIONS:-}" ] && echo "::error title=Linux appearance::$f"
    done
    echo "appearance checks failed" >&2
    exit 1
  fi
  echo "appearance checks passed: the portal's color-scheme followed live, dark and back to light"
  exit 0
}

find_exe() {
  local d
  for d in /usr/libexec /usr/lib/xdg-desktop-portal /usr/lib; do
    [ -x "$d/$1" ] && { echo "$d/$1"; return 0; }
  done
  return 1
}

has_owner() {
  gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.NameHasOwner "$1" 2>/dev/null | grep -q true
}

read_scheme() {
  gdbus call --session --dest org.freedesktop.portal.Desktop \
    --object-path /org/freedesktop/portal/desktop \
    --method org.freedesktop.portal.Settings.ReadOne org.freedesktop.appearance color-scheme 2>&1
}

# Wait up to $2 seconds for the $3th (default 1st) app log line matching $1.
wait_for() {
  local pattern="$1" timeout="${2:-20}" nth="${3:-1}" i
  for ((i = 0; i < timeout * 4; i++)); do
    if [ "$(grep -cE "$pattern" "$out/x11-appearance.log" 2>/dev/null)" -ge "$nth" ]; then
      return 0
    fi
    sleep 0.25
  done
  echo "timed out waiting for: $pattern" >&2
  return 1
}

# Screenshot the app's window to x11-appearance-$1.png and print its edge luma.
shot() {
  local png="$out/x11-appearance-$1.png" luma
  import -window "$win" "$png" || { echo "import failed" >&2; return 1; }
  luma="$(python3 "$here/appearance-luma.py" "$png")" || return 1
  echo "$1: $luma" >&2
  echo "$luma" | sed -n 's/.*edge=\([0-9]*\).*/\1/p'
}

scheme() {
  echo "== gsettings set org.gnome.desktop.interface color-scheme $1"
  gsettings set org.gnome.desktop.interface color-scheme "$1"
}

portal="$(find_exe xdg-desktop-portal)" || { fail "no xdg-desktop-portal installed"; finish; }
portal_gtk="$(find_exe xdg-desktop-portal-gtk)" || { fail "no xdg-desktop-portal-gtk installed"; finish; }
echo "portal: $portal ($(dpkg-query -W -f '${Version}' xdg-desktop-portal 2>/dev/null)), backend: $portal_gtk ($(dpkg-query -W -f '${Version}' xdg-desktop-portal-gtk 2>/dev/null))"

scheme prefer-light
# GSettings must be dconf's (one store across processes), not a memory one.
stored="$(dconf read /org/gnome/desktop/interface/color-scheme)"
echo "dconf has color-scheme $stored"
[ "$stored" = "'prefer-light'" ] || fail "gsettings didn't store color-scheme in dconf (read back: ${stored:-nothing})"

"$portal_gtk" --verbose > "$out/x11-appearance-portal-gtk.log" 2>&1 &
pids+=($!)
for _ in $(seq 1 40); do has_owner org.freedesktop.impl.portal.desktop.gtk && break; sleep 0.25; done
has_owner org.freedesktop.impl.portal.desktop.gtk || fail "xdg-desktop-portal-gtk didn't take its bus name"
"$portal" --verbose > "$out/x11-appearance-portal.log" 2>&1 &
pids+=($!)
# Owned by this one before anything calls it (a call would start another).
for _ in $(seq 1 40); do has_owner org.freedesktop.portal.Desktop && break; sleep 0.25; done
has_owner org.freedesktop.portal.Desktop || fail "xdg-desktop-portal didn't take its bus name"
reply=""
for _ in $(seq 1 80); do
  reply="$(read_scheme)"
  echo "$reply" | grep -q 'uint32 2' && break
  sleep 0.25
done
echo "portal ReadOne org.freedesktop.appearance color-scheme: $reply"
echo "$reply" | grep -q 'uint32 2' || { fail "the portal doesn't read color-scheme as 2 (prefer light): $reply"; finish; }

dbus-monitor --session \
  "type='signal',interface='org.freedesktop.portal.Settings',member='SettingChanged'" \
  > "$out/x11-appearance-signals.log" 2>&1 &
pids+=($!)

STIPPLE_TEXTINPUT_NATIVE=1 STIPPLE_TEXTINPUT_THEME=1 "$app" > "$out/x11-appearance.log" 2>&1 &
app_pid=$!
pids+=("$app_pid")
wait_for "^textinput: theme light" 20 || { fail "the app didn't log 'textinput: theme light' at start"; finish; }
win=""
for _ in $(seq 1 40); do
  win="$(xdotool search --name '^Stipple Text Input$' 2>/dev/null | head -n 1)"
  [ -n "$win" ] && break
  sleep 0.25
done
[ -n "$win" ] || { fail "no window titled 'Stipple Text Input'"; finish; }
sleep 1
light="$(shot light)" || light=""
[ -n "$light" ] && [ "$light" -gt 150 ] || fail "the light window's edge luma is ${light:-unknown}, not above 150"

scheme prefer-dark
echo "portal ReadOne: $(read_scheme)"
if wait_for "^textinput: theme dark" 20; then
  sleep 1
  dark="$(shot dark)" || dark=""
  [ -n "$dark" ] && [ "$dark" -lt 100 ] || fail "the dark window's edge luma is ${dark:-unknown}, not below 100"
else
  fail "no 'textinput: theme dark' after color-scheme prefer-dark"
fi

scheme prefer-light
echo "portal ReadOne: $(read_scheme)"
if wait_for "^textinput: theme light" 20 2; then
  sleep 1
  back="$(shot light-again)" || back=""
  [ -n "$back" ] && [ "$back" -gt 150 ] || fail "the window back in light has edge luma ${back:-unknown}, not above 150"
else
  fail "no second 'textinput: theme light' after color-scheme prefer-light"
fi

kill -0 "$app_pid" 2>/dev/null || fail "the app exited during the checks"
grep -q 'org.freedesktop.appearance' "$out/x11-appearance-signals.log" \
  || fail "the portal sent no SettingChanged for org.freedesktop.appearance"
finish

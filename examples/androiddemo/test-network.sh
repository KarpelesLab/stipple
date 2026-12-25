#!/usr/bin/env bash
# The default network's changes on a device or emulator (the one adb talks
# to; set ANDROID_SERIAL to pick one), with androiddemo installed
# (test-on-device.sh installs it):
#
#   examples/androiddemo/test-network.sh [log-dir]
#
# androiddemo logs platform::network() at start and each change its
# App::on_network hook hears. With Wi-Fi and mobile data on (an emulator's
# default: Wi-Fi the default network, mobile data up behind it), the script
# waits for Android to have both validated, starts the app, and then:
#
# 1. Wi-Fi off (`svc wifi disable`): still online, over cellular, metered,
#    and a new generation: the change of default network that breaks open
#    sockets.
# 2. Data Saver on and off (`cmd netpolicy set restrict-background`):
#    constrained, then not.
# 3. Mobile data off too (`svc data disable`): offline.
# 4. Wi-Fi on again: online over Wi-Fi, a newer generation.
#
# Each step waits for the app's line. When it doesn't come, Android's own
# default network (`dumpsys connectivity`, `cmd netpolicy`) tells the two
# apart: Android made the change and the app didn't hear it (the script
# fails), or the emulator didn't make it (its Wi-Fi connected but not
# validated, its mobile data not back): then the steps start over, up to
# three times. Android's view is kept in log-dir (default visual_output) as
# android-network-*.log when a step doesn't pass.
#
# Mobile data and Wi-Fi are left on. The script fails if a step's line
# doesn't come where Android made the change, or the generations don't grow.
set -uo pipefail

pkg=com.karpeleslab.stipple
out="${1:-visual_output}"
mkdir -p "$out"
tries=3

# The app's lines since the mark, by logcat's own times (the device's clock,
# seconds.milliseconds): neither a log buffer that drops old lines meanwhile
# nor a `logcat -c` that leaves some throws the count off.
mark=0
mark() {
  local t
  t="$(adb shell date +%s.%N 2>/dev/null | tr -d '\r')"
  if [[ "$t" =~ ^([0-9]+)\.([0-9]{3}) ]]; then
    mark="${BASH_REMATCH[1]}.${BASH_REMATCH[2]}"
  else
    mark="$(adb shell date +%s | tr -d '\r').000"
  fi
}
since() { adb logcat -d -T "$mark" -s stipple:I 2>/dev/null | grep -v '^-' || true; }

# Wait up to $2 seconds for a line since the mark matching $1; print the
# first.
wait_for() {
  local pattern="$1" timeout="${2:-30}" i lines
  for ((i = 0; i < timeout; i++)); do
    lines="$(since)"
    if grep -qE "$pattern" <<<"$lines"; then
      grep -E "$pattern" <<<"$lines" | head -1
      return 0
    fi
    sleep 1
  done
  return 1
}

generation() { sed -n 's/.*generation=\([0-9]*\).*/\1/p' <<<"$1"; }

# Android's view: `dumpsys connectivity` in $dump.
dump=""
read_system() { dump="$(adb shell dumpsys connectivity 2>/dev/null | tr -d '\r')"; }
# The network agent line of network $1.
agent() { grep -E "^ *NetworkAgentInfo\{.*network\{$1\}" <<<"$dump" | head -1; }
transport_of() {
  case "$1" in
    *"Transports: WIFI"*) echo wifi ;;
    *"Transports: CELLULAR"*) echo cellular ;;
    *) echo other ;;
  esac
}
# Validated and not suspended (a cellular network whose data is cut off
# stays listed, suspended).
usable() { grep -qE '[ &]VALIDATED([& ]|$)' <<<"$1" && grep -q 'NOT_SUSPENDED' <<<"$1"; }
# The default network's transport (wifi, cellular, other) or none.
system_default() {
  local id
  read_system
  id="$(sed -n 's/^Active default network: \([0-9][0-9]*\).*/\1/p' <<<"$dump" | head -1)"
  if [ -z "$id" ]; then
    echo none
  else
    transport_of "$(agent "$id")"
  fi
}
saver_on() { adb shell cmd netpolicy get restrict-background 2>/dev/null | grep -q enabled; }

# Whether Android is in state $1: wifi, cellular, cellular-saver,
# cellular-no-saver, none.
system_is() {
  local d
  d="$(system_default)"
  case "$1" in
    cellular-saver) [ "$d" = cellular ] && saver_on ;;
    cellular-no-saver) [ "$d" = cellular ] && ! saver_on ;;
    *) [ "$d" = "$1" ] ;;
  esac
}

# Wi-Fi the default network, and a cellular network up behind it, both
# validated (and not suspended). (Cellular stays up behind Wi-Fi with
# "Mobile data always active", on in the emulator's images; with it off,
# only Wi-Fi is waited for.)
ready() {
  local id def cell=0 line
  read_system
  id="$(sed -n 's/^Active default network: \([0-9][0-9]*\).*/\1/p' <<<"$dump" | head -1)"
  [ -n "$id" ] || return 1
  def="$(agent "$id")"
  [ "$(transport_of "$def")" = wifi ] && usable "$def" || return 1
  [ "$(adb shell settings get global mobile_data_always_on 2>/dev/null | tr -d '\r')" = 0 ] && return 0
  while IFS= read -r line; do
    [ "$(transport_of "$line")" = cellular ] && usable "$line" && cell=1
  done < <(grep -E '^ *NetworkAgentInfo\{' <<<"$dump")
  [ "$cell" = 1 ]
}

restore() {
  adb shell svc wifi enable >/dev/null 2>&1 || true
  adb shell svc data enable >/dev/null 2>&1 || true
  adb shell cmd netpolicy set restrict-background false >/dev/null 2>&1 || true
}
trap restore EXIT
trap 'exit 130' INT TERM

# Radios on, then wait for ready(); past 30 s turn them off and on again (a
# Wi-Fi left unvalidated is validated anew as it connects).
prepare() {
  local i
  restore
  for ((i = 0; i < 90; i++)); do
    ready && return 0
    if [ "$i" = 30 ] || [ "$i" = 60 ]; then
      echo "test-network: Wi-Fi isn't the validated default network with mobile data behind it: turning both off and on"
      adb shell svc wifi disable >/dev/null 2>&1
      adb shell svc data disable >/dev/null 2>&1
      sleep 2
      restore
    fi
    sleep 1
  done
  return 1
}

# What Android and the app said, for a step that didn't pass.
keep() {
  {
    echo "== $1"
    echo "== the app's network lines"
    adb logcat -d -s stipple:I 2>/dev/null | grep -E "network" | tail -20
    echo "== cmd netpolicy get restrict-background"
    adb shell cmd netpolicy get restrict-background 2>/dev/null
    echo "== dumpsys connectivity"
    read_system
    echo "$dump"
  } > "$out/android-network-$try-${2// /-}.log" 2>&1
}

# step NAME PATTERN TIMEOUT STATE: wait for the app's line matching PATTERN
# (into $got). When it doesn't come, Android in STATE (system_is) means the
# app missed the change: after another 10 s, 1. Otherwise the emulator
# didn't make it: 2.
got=""
step() {
  local name="$1" pattern="$2" timeout="$3" state="$4"
  if got="$(wait_for "$pattern" "$timeout")"; then
    echo "$name: $got"
    return 0
  fi
  if system_is "$state"; then
    if got="$(wait_for "$pattern" 10)"; then
      echo "$name: $got"
      return 0
    fi
    echo "test-network: $name: Android's default network is $state, and the app logged no line matching: $pattern" >&2
    since | grep -E "network" >&2
    keep "$name: the app missed it" "$name"
    return 1
  fi
  echo "test-network: $name: no line matching \"$pattern\" in $timeout s, and Android's default network isn't $state (it's $(system_default))" >&2
  keep "$name: the emulator didn't make the change" "$name"
  return 2
}

# One run of the steps: 0 passed, 1 failed, 2 the emulator didn't make a
# change.
attempt() {
  local start cell off wifi g0 g1 g2 g3
  if ! prepare; then
    echo "test-network: Wi-Fi isn't the validated default network with mobile data behind it after 90 s" >&2
    keep "not ready" "not ready"
    return 2
  fi
  adb shell am force-stop "$pkg"
  mark
  adb shell am start -W -n "$pkg/android.app.NativeActivity" >/dev/null
  # The status at start, or (Wi-Fi taking over as it started) the change.
  step start "androiddemo: network (changed )?online=true transport=Wifi" 30 wifi || return $?
  start="$got"
  if ! wait_for "stipple: network callback registered" 10 >/dev/null; then
    echo "test-network: the network callback wasn't registered" >&2
    return 1
  fi

  mark
  adb shell svc wifi disable
  step "wifi off" "network changed online=true transport=Cellular metered=true" 40 cellular || return $?
  cell="$got"
  # Android reports Wi-Fi lost a moment before cellular takes over; the
  # backend waits a second for the replacement, so no offline comes between.
  if since | grep -q "network changed online=false"; then
    echo "test-network: warning: offline between Wi-Fi and cellular" >&2
  fi

  # Data Saver on, on the metered network: constrained. (Android 11 doesn't
  # exempt the app in front from Data Saver unless it holds
  # android.permission.INTERNET, which androiddemo doesn't: on API 30 it's
  # blocked, and the Data Saver receiver's offline comes first.)
  mark
  adb shell cmd netpolicy set restrict-background true
  step "data saver on" "network changed online=true transport=Cellular metered=true constrained=true" 30 cellular-saver \
    || return $?
  mark
  adb shell cmd netpolicy set restrict-background false
  step "data saver off" "network changed online=true transport=Cellular metered=true constrained=false" 30 cellular-no-saver \
    || return $?

  mark
  adb shell svc data disable
  step "data off" "network changed online=false" 40 none || return $?
  off="$got"

  mark
  adb shell svc wifi enable
  step "wifi on" "network changed online=true transport=Wifi" 60 wifi || return $?
  wifi="$got"

  g0=$(generation "$start") g1=$(generation "$cell") g2=$(generation "$off") g3=$(generation "$wifi")
  if ! { [ "$g1" -gt "$g0" ] && [ "$g2" -gt "$g1" ] && [ "$g3" -gt "$g2" ]; }; then
    echo "test-network: generations didn't grow: $g0 $g1 $g2 $g3" >&2
    return 1
  fi
  return 0
}

for ((try = 1; try <= tries; try++)); do
  attempt
  case $? in
    0)
      echo "test-network: ok"
      exit 0
      ;;
    1)
      echo "test-network: FAILED" >&2
      exit 1
      ;;
  esac
  echo "test-network: the emulator didn't make a change (try $try of $tries)" >&2
done
echo "test-network: FAILED: the emulator didn't make the changes in $tries tries" >&2
exit 1

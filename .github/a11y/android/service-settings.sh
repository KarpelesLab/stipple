# Sourced by the Android device tests. They temporarily replace the list of
# accessibility services. Keep the original list, including on failure.
stipple_services_saved=0

stipple_enable_services() {
  if [ "$stipple_services_saved" = 0 ]; then
    stipple_old_services=$(adb shell settings get secure enabled_accessibility_services | tr -d '\r') || return 1
    stipple_old_enabled=$(adb shell settings get secure accessibility_enabled | tr -d '\r') || return 1
    stipple_old_exploration=$(adb shell settings get secure touch_exploration_enabled | tr -d '\r') || return 1
    stipple_services_saved=1
  fi
  adb shell settings put secure enabled_accessibility_services "$1" || return 1
  adb shell settings put secure accessibility_enabled 1
}

stipple_restore_setting() {
  local key=$1 value=$2
  if [ "$value" = null ]; then
    adb shell settings delete secure "$key" >/dev/null
  else
    # adb joins the arguments before the device shell parses them.
    # Keep empty strings and component names containing '$' intact.
    adb shell settings put secure "$key" "'$value'"
  fi
}

stipple_restore_services() {
  [ "$stipple_services_saved" = 1 ] || return 0
  local failed=0 active
  stipple_restore_setting enabled_accessibility_services "$stipple_old_services" || failed=1
  stipple_restore_setting accessibility_enabled "$stipple_old_enabled" || failed=1
  stipple_restore_setting touch_exploration_enabled "$stipple_old_exploration" || failed=1
  # SettingsProvider persists changes asynchronously. Shutting an emulator
  # down at once can leave TalkBack intercepting the next run's pinches.
  sleep 3
  if [ "$stipple_old_exploration" != 1 ] &&
      { [ -z "$stipple_old_services" ] || [ "$stipple_old_services" = null ]; }; then
    active=$(adb shell dumpsys accessibility) || failed=1
    if grep -Eq 'touchExplorationEnabled=true|Enabled features of Display .*TouchExplorer' <<<"$active"; then
      echo "Android touch exploration is still active after the test" >&2
      failed=1
    fi
  fi
  if [ "$failed" != 0 ]; then
    echo "Could not restore the Android accessibility settings" >&2
    return 1
  fi
  stipple_services_saved=0
}

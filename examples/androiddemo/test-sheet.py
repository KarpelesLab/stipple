"""Check the sheet against the system IME frame on the API 34 Google APIs image.

Run after test-on-device.sh with androiddemo installed. Tap the actual Gboard
Backspace key twice. Injecting KEYCODE_DEL would bypass its recomposition of
the preceding word. Save the accessibility trees and screenshots on the host.
"""
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET
from pathlib import Path


pkg = "com.karpeleslab.stipple"
out = Path(sys.argv[1] if len(sys.argv) > 1 else "visual_output")
out.mkdir(parents=True, exist_ok=True)


def adb(*args):
    return subprocess.check_output(["adb", *map(str, args)], timeout=40)


def shell(*args):
    return adb("shell", *args).decode().strip()


def bounds(node):
    return tuple(map(int, re.findall(r"-?\d+", node.get("bounds"))))


def snapshot(name, expected, raised):
    deadline = time.monotonic() + 60
    last = "no tree"
    while time.monotonic() < deadline:
        time.sleep(0.5)
        xml = adb("exec-out", "uiautomator", "dump", "/dev/tty")
        xml = xml[:xml.rfind(b"</hierarchy>") + len(b"</hierarchy>")]
        try:
            root = ET.fromstring(xml)
        except ET.ParseError:
            continue
        (out / f"sheet-{name}.xml").write_bytes(xml)
        sheet = root.find(".//node[@content-desc='Edit note']")
        if sheet is None:
            continue
        field = sheet.find(".//node[@class='android.widget.EditText']")
        if field is None:
            continue
        left, top, right, bottom = bounds(sheet)
        x0, y0, x1, y1 = bounds(field)
        focused = field.get("focused") == "true"
        windows = shell("dumpsys", "window")
        # WindowManager reports physical pixels, as do the accessible nodes.
        ime = re.search(r"type=ime frame=\[0,(\d+)\]\[(\d+),(\d+)\].*? visible=true", windows)
        last = f"sheet={bounds(sheet)} field={bounds(field)} focused={focused} text={field.get('text')!r} ime={ime and ime.groups()}"
        if bool(ime) != raised or field.get("text") != expected:
            continue
        if raised and (not focused or abs(bottom - int(ime[1])) > 1):
            continue
        # On a cold start the IME first reports just the navigation bar.
        # Wait until there is room for the keyboard before tapping a key.
        if raised and int(ime[3]) - bottom < (right - left) // 3:
            continue
        if not (left <= x0 < x1 <= right and top <= y0 < y1 <= bottom):
            continue
        print(f"sheet {name}: {last}", flush=True)
        (out / f"sheet-{name}.png").write_bytes(adb("exec-out", "screencap", "-p"))
        return bounds(sheet), bounds(field), windows
    (out / "sheet-failed.png").write_bytes(adb("exec-out", "screencap", "-p"))
    raise RuntimeError(f"waiting for {name}, expected {expected!r}: {last}")


setting = "show_ime_with_hard_keyboard"
old = shell("settings", "get", "secure", setting)
try:
    shell("settings", "put", "secure", setting, 1)
    shell("am", "force-stop", pkg)
    shell("am", "start", "-W", "-a", "android.intent.action.VIEW", "-d", "stipple-demo://sheet", "-p", pkg)
    word = "Cafe\u0301"
    initial = word + "👩‍🚒"
    rest, field, _ = snapshot("rest", initial, False)
    x0, y0, x1, y1 = field
    shell("input", "tap", x0 + (x1 - x0) * 9 // 10, (y0 + y1) // 2)
    lift, _, windows = snapshot("lift", initial, True)
    # Half the full screen, capped at 48 dp below the status bar.
    scale = int(re.findall(r"density: (\d+)", shell("wm", "density"))[-1]) / 160
    status = re.search(r"type=statusBars frame=\[0,0\]\[\d+,(\d+)\]", windows)
    gap = int(status[1]) + 48 * scale
    if abs(rest[1] - rest[3] / 2) > 1 or abs(lift[1] - max(gap, lift[3] - rest[3] / 2)) > 1:
        raise RuntimeError(f"wrong half-sheet height, rest={rest} lift={lift} gap={gap}")

    # Portrait Gboard with the default English layout on the emulator.
    # Backspace is the last key in the third letter row.
    for name, expected in [("emoji", word), ("accent", "Caf")]:
        shell("input", "tap", round(lift[2] * 0.92), round(lift[3] + (rest[3] - lift[3]) * 0.57))
        snapshot(name, expected, True)
    shell("input", "keyevent", "KEYCODE_BACK")
    lowered, _, _ = snapshot("lowered", "Caf", False)
    if lowered != rest:
        raise RuntimeError(f"sheet did not return to {rest}: {lowered}")
finally:
    shell("am", "force-stop", pkg)
    if old == "null":
        shell("settings", "delete", "secure", setting)
    else:
        shell("settings", "put", "secure", setting, old)

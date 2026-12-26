#!/usr/bin/env python3
"""The wheel and modified keys on the web, as a browser delivers them.

    python3 .github/scripts/web-wheel-keys.py SITE [--chrome PATH] [--out DIR]

SITE is the generated site (tools/site/build.py site) with the scrolldemo,
tabledemo, rawkeys, clipboarddemo, textarea and menudemo modules. The script serves it, starts
headless Chrome with its DevTools port, and drives each example's page
(examples/NAME.html?embed, the viewport the example's size) through the
DevTools protocol: Input.dispatchMouseEvent (mouseWheel) and
Input.dispatchKeyEvent with modifiers. Those go through the browser's input
pipeline as a real wheel or keyboard's do (trusted events, the browser's own
default actions), unlike events a page script makes up. The checks are the
X11 jobs' own (.github/workflows/visual.yml, visual-scroll, visual-table,
interaction-x11, visual-clipboard), measured on the canvas's pixels where
those compare screenshots, and on the ARIA overlay (the scroll bars'
aria-valuenow, a field's value, what the raw-keys terminal shows) where they
read the app's log, which a wasm module has no stdout for:

- scrolldemo: the wheel over the list scrolls it (more than 2,000 pixels of
  the frame change, its bar's value off 0), by the wheel's pixels (Chrome's
  wheel says pixels, deltaMode 0: a 37 px wheel up moves the list 37 px
  back); a mouse drag over it doesn't scroll it; a press held on its scroll
  bar's track pages until the thumb reaches it.
- tabledemo: the wheel over the body scrolls the rows; a sideways wheel
  scrolls the columns and their headers, the frozen "#" column and its
  header staying put, and the bottom bar goes from its left end to its right
  one (its value: the bars here are thin ones over the content, not where
  the X11 job's classic bar is).
- rawkeys: the Control key itself, Ctrl+D, Shift+A, Meta+K, Alt+X, Shift+Tab
  and Ctrl+Shift+T reach the element with their modifiers; the menu's Ctrl+T
  shortcut runs its command and never reaches it.
- clipboarddemo: Shift+Left twice selects two characters, which typing
  replaces; Ctrl+A and Meta+A select all, which typing replaces; then Ctrl+A,
  Ctrl+C, End, Ctrl+V doubles the field through the browser's own clipboard
  commands (copy and paste events, the clipboard the headless browser keeps),
  which ride along with the keys as puppeteer sends them (see COMMANDS).
- altgr: AltGr+Q on a German Windows keyboard as Chrome reports it (Ctrl+Alt
  held, key "@", with its text) types one "@" into the field: the page
  keeps it from the hidden textarea, whose input event would type it again.
- textarea: in a text area of two lines, Ctrl+Home
  goes to the text's start and Ctrl+End to its end (Home and End, its
  lines'); Ctrl+Shift+Home selects back to the start.
- textarea-page (on trial): in a text area of 25 lines, PageDown moves the
  caret a page (more than three lines of the 200 px area, fewer than 25),
  PageUp back to the first line, the keypad's PageUp (Num Lock off: the key
  "PageUp" with the code "Numpad9") too, and Shift+PageDown selects a page.
- table-page (on trial): with the table focused (a row clicked), PageDown
  scrolls its rows a page (one vertical bar's value goes up by more than
  100 px) and PageUp back to the top.

Those run as on Linux, whatever the host: the browser says its platform is
Linux (Emulation.setUserAgentOverride). Then the same pages again as in a
browser on a Mac, with the user agent, navigator.platform ("MacIntel") and
the client hints' platform ("macOS") a Mac's Chrome gives, so web/stipple.js
tells the module its host is an Apple one and the keyboard follows macOS's
conventions:

- mac-rawkeys: the menu's Shortcut::cmd('t') is Cmd+T there, which never
  reaches the raw-keys element, while Ctrl+T, another key on a Mac, does.
- mac-menus: in menudemo, a lone Option
  neither underlines the menu bar's mnemonics nor focuses it (its pixels
  stay; Down and Enter then open no menu), and Option+F opens no File menu:
  on a Mac, Option types characters. Cmd+D runs Edit > Add Item (the status line, read from the
  overlay, says so) and Ctrl+D adds nothing. The overlay doesn't carry the
  menu's shortcut labels, so the Edit menu's ⌘D is in a screenshot
  (web-mac-menu.png), not checked.
- mac-clipboard: Cmd+A selects all, which typing replaces; Cmd+A, Cmd+C,
  Right, Cmd+V doubles the field (with the browser's selectAll, copy and paste
  commands, see MAC_COMMANDS); Option+Left moves back a word, Cmd+Right to
  the end of the line; Ctrl+A goes to the line's start and Ctrl+E to its
  end (Cocoa's bindings, where off a Mac Ctrl+A selects all).
- mac-textarea: in a text area of two lines, Cmd+Up goes to the text's
  start and Cmd+Down to its end; Ctrl+A and Ctrl+E to a line's ends; Ctrl+K
  deletes to the line's end, and at its end joins the next line;
  Cmd+Shift+Up selects back to the start. Then, in three lines (on trial):
  Option+Up goes to a paragraph's start, then the previous one's,
  Option+Down to its end, then the next one's, Shift+Option+Up selects so;
  Ctrl+V pages down (to the end, a page being more than three lines) and
  Ctrl+Shift+V selects a page, where off a Mac Ctrl+V pastes.
- mac-textarea-page (on trial): in 25 lines, PageDown scrolls the area's
  own lines (more than 500 pixels change) and leaves the caret at the
  start, where typing goes; Option+PageDown moves the caret a page and
  Shift+PageDown selects one (Cocoa's pageDown: and
  pageDownAndModifySelection:); End scrolls to the end and Home back, the
  caret staying (scrollToEndOfDocument:), and Shift+End selects to the
  text's end.
- mac-table-page (on trial): table-page in a Mac's browser, where PageDown
  scrolls (scrollPageDown:).

Screenshots go to OUT (default visual_output). Exits non-zero, printing
::error:: lines, when a check fails; a check on trial prints its ::error::
line but leaves the exit status alone. Standard library only.
"""

import argparse
import base64
import http.server
import json
import os
import shutil
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

# ---- A WebSocket client (RFC 6455), enough for the DevTools protocol ---------


class WebSocket:
    def __init__(self, url, timeout=60):
        u = urllib.parse.urlsplit(url)
        self.sock = socket.create_connection((u.hostname, u.port), timeout=timeout)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET {u.path} HTTP/1.1\r\nHost: {u.hostname}:{u.port}\r\n"
                "Upgrade: websocket\r\nConnection: Upgrade\r\n"
                f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        self.buf = bytearray()
        while b"\r\n\r\n" not in self.buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("the DevTools socket closed during the handshake")
            self.buf += chunk
        head, _, rest = bytes(self.buf).partition(b"\r\n\r\n")
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            raise RuntimeError(f"no WebSocket upgrade: {head[:200]!r}")
        self.buf = bytearray(rest)

    def _frame(self, opcode, data):
        head = bytearray([0x80 | opcode])
        n = len(data)
        if n < 126:
            head.append(0x80 | n)
        elif n < 1 << 16:
            head.append(0x80 | 126)
            head += struct.pack(">H", n)
        else:
            head.append(0x80 | 127)
            head += struct.pack(">Q", n)
        mask = os.urandom(4)
        head += mask
        body = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
        self.sock.sendall(bytes(head) + body)

    def send(self, text):
        self._frame(1, text.encode())

    def _read(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(1 << 16)
            if not chunk:
                raise EOFError("the DevTools socket closed")
            self.buf += chunk
        out = bytes(self.buf[:n])
        del self.buf[:n]
        return out

    def recv(self):
        message = bytearray()
        while True:
            b0, b1 = self._read(2)
            opcode, n = b0 & 0x0F, b1 & 0x7F
            if n == 126:
                n = struct.unpack(">H", self._read(2))[0]
            elif n == 127:
                n = struct.unpack(">Q", self._read(8))[0]
            mask = self._read(4) if b1 & 0x80 else None
            data = self._read(n)
            if mask:
                data = bytes(b ^ mask[i & 3] for i, b in enumerate(data))
            if opcode == 8:
                raise EOFError("the DevTools socket closed")
            if opcode == 9:
                self._frame(10, data)
                continue
            if opcode == 10:
                continue
            message += data
            if b0 & 0x80:
                return message.decode()


class DevTools:
    """One page's DevTools session: calls, and the console it logged."""

    def __init__(self, ws):
        self.ws = ws
        self.next = 0
        self.console = []

    def call(self, method, **params):
        self.next += 1
        self.ws.send(json.dumps({"id": self.next, "method": method, "params": params}))
        while True:
            m = json.loads(self.ws.recv())
            if m.get("id") == self.next:
                if "error" in m:
                    raise RuntimeError(f"{method}: {m['error']}")
                return m.get("result", {})
            if m.get("method") == "Runtime.consoleAPICalled":
                args = m["params"].get("args", [])
                self.console.append(" ".join(str(a.get("value", a.get("description", ""))) for a in args))
            elif m.get("method") == "Runtime.exceptionThrown":
                d = m["params"].get("exceptionDetails", {})
                self.console.append(f"exception: {d.get('exception', {}).get('description', d.get('text'))}")

    def eval(self, expr):
        r = self.call("Runtime.evaluate", expression=expr, returnByValue=True, awaitPromise=True)
        if "exceptionDetails" in r:
            raise RuntimeError(f"evaluating {expr[:80]!r}: {r['exceptionDetails']}")
        return r.get("result", {}).get("value")


# ---- Input, as a mouse and a keyboard give it -------------------------------

MOD_BITS = {"alt": 1, "ctrl": 2, "meta": 4, "shift": 8}
MOD_KEYS = {
    "alt": ("Alt", "AltLeft", 18),
    "ctrl": ("Control", "ControlLeft", 17),
    "meta": ("Meta", "MetaLeft", 91),
    "shift": ("Shift", "ShiftLeft", 16),
}
NAMED = {
    "Tab": ("Tab", 9),
    "Enter": ("Enter", 13),
    "ArrowLeft": ("ArrowLeft", 37),
    "ArrowRight": ("ArrowRight", 39),
    "ArrowUp": ("ArrowUp", 38),
    "ArrowDown": ("ArrowDown", 40),
    "Home": ("Home", 36),
    "End": ("End", 35),
    "PageUp": ("PageUp", 33),
    "PageDown": ("PageDown", 34),
    "Escape": ("Escape", 27),
}
# The editing commands that go with a key, as puppeteer sends them: a Mac's
# browser leaves Cmd+C / V to its menu, which a headless one hasn't, so its
# key bindings don't map them. Sent on every host, the browser runs the same
# commands everywhere (the commands replace the key bindings, they don't add
# to them).
COMMANDS = {("ctrl", "c"): "copy", ("ctrl", "v"): "paste"}
# And a Mac's: Cmd with A, C and V (a Mac's Ctrl+C is no copy).
MAC_COMMANDS = {("meta", "a"): "selectAll", ("meta", "c"): "copy", ("meta", "v"): "paste"}

# What the browser says it runs on (Emulation.setUserAgentOverride): the user
# agent, navigator.platform, and the client hints' platform
# (navigator.userAgentData.platform), which web/stipple.js reads. VERSION is
# the browser's major version.
HOSTS = {
    "linux": ("X11; Linux x86_64", "Linux x86_64", "Linux", "", "x86"),
    "mac": ("Macintosh; Intel Mac OS X 10_15_7", "MacIntel", "macOS", "14.0.0", "arm"),
}


class Page:
    def __init__(self, devtools, base):
        self.dt = devtools
        self.base = base
        self.commands = COMMANDS
        product = devtools.call("Browser.getVersion").get("product", "")
        self.version = product.split("/")[-1].split(".")[0] or "120"

    def host(self, name):
        """Browse as on `name` (see HOSTS) from the next page on, with its
        editing commands."""
        ua, platform, hint, hint_version, arch = HOSTS[name]
        v = self.version
        self.dt.call(
            "Emulation.setUserAgentOverride",
            userAgent=f"Mozilla/5.0 ({ua}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{v}.0.0.0 Safari/537.36",
            platform=platform,
            userAgentMetadata={
                "brands": [{"brand": "Chromium", "version": v}, {"brand": "Google Chrome", "version": v}],
                "platform": hint, "platformVersion": hint_version, "architecture": arch,
                "model": "", "mobile": False,
            },
        )
        self.commands = MAC_COMMANDS if name == "mac" else COMMANDS

    def open(self, name, size):
        w, h = size
        self.size = size
        self.dt.call("Emulation.setDeviceMetricsOverride", width=w, height=h, deviceScaleFactor=1, mobile=False)
        # The light scheme, as on the Linux runner (a host in dark mode
        # would give the apps that follow it their dark theme).
        self.dt.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": "light"}])
        self.dt.call("Page.navigate", url=f"{self.base}/examples/{name}.html?embed")
        t0 = time.time()
        while time.time() - t0 < 30:
            time.sleep(0.25)
            try:
                if self.dt.eval(READY):
                    break
            except RuntimeError:
                pass  # the page is still loading
        else:
            raise RuntimeError(f"{name} never drew (console: {self.dt.console[-5:]})")
        self.dt.eval(HELPERS)
        time.sleep(1.0)

    # The mouse.
    def move(self, x, y):
        self.dt.call("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y)

    def wheel(self, x, y, dx=0, dy=0):
        self.dt.call("Input.dispatchMouseEvent", type="mouseWheel", x=x, y=y, deltaX=dx, deltaY=dy)

    def press(self, x, y):
        self.dt.call("Input.dispatchMouseEvent", type="mousePressed", x=x, y=y, button="left", buttons=1, clickCount=1)

    def release(self, x, y):
        self.dt.call("Input.dispatchMouseEvent", type="mouseReleased", x=x, y=y, button="left", buttons=0, clickCount=1)

    def drag_to(self, x, y):
        self.dt.call("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y, button="left", buttons=1)

    def click(self, x, y):
        self.move(x, y)
        self.press(x, y)
        self.release(x, y)

    # The keyboard: the modifiers go down first and up last, as typed. No
    # nativeVirtualKeyCode, as puppeteer sends none: with one, DevTools makes
    # an OS key event of it and offers the key to the browser first. On Linux
    # that code is an X keycode (67, C's, is F1 there; 86, V's, the keypad's
    # +), and the browser kept Ctrl+C and Ctrl+V: the page never saw them.
    def key(self, name, *mods, press_modifiers=True):
        held = 0
        for m in mods:
            held |= MOD_BITS[m]
            key, code, vk = MOD_KEYS[m]
            if press_modifiers:
                self.dt.call("Input.dispatchKeyEvent", type="rawKeyDown", key=key, code=code,
                             windowsVirtualKeyCode=vk, modifiers=held, location=1)
        if name in NAMED:
            code, vk = NAMED[name]
            text = None
        else:
            code = f"Key{name.upper()}" if name.isalpha() else f"Digit{name}"
            vk = ord(name.upper())
            text = name if not {"ctrl", "meta", "alt"} & set(mods) else None
        down = {"type": "keyDown" if text else "rawKeyDown", "key": name, "code": code,
                "windowsVirtualKeyCode": vk, "modifiers": held}
        if text:
            down["text"] = down["unmodifiedText"] = text
        command = next((c for (m, k), c in self.commands.items() if m in mods and k == name), None)
        if command:
            down["commands"] = [command]
        self.dt.call("Input.dispatchKeyEvent", **down)
        self.dt.call("Input.dispatchKeyEvent", type="keyUp", key=name, code=code,
                     windowsVirtualKeyCode=vk, modifiers=held)
        for m in reversed(mods if press_modifiers else ()):
            held &= ~MOD_BITS[m]
            key, code, vk = MOD_KEYS[m]
            self.dt.call("Input.dispatchKeyEvent", type="keyUp", key=key, code=code,
                         windowsVirtualKeyCode=vk, modifiers=held, location=1)
        time.sleep(0.15)

    def type(self, text):
        for ch in text:
            self.key(ch, *(["shift"] if ch.isupper() else []))

    def keypad(self, name, code):
        """Named key `name` (see NAMED) from the keypad's key `code`, as a
        keypad with Num Lock off gives it: its `key` the main block's, its
        `code` the keypad's (Numpad9 for PageUp), on the keypad
        (location 3)."""
        _, vk = NAMED[name]
        for kind in ("rawKeyDown", "keyUp"):
            self.dt.call("Input.dispatchKeyEvent", type=kind, key=name, code=code,
                         windowsVirtualKeyCode=vk, modifiers=0, location=3)
        time.sleep(0.15)

    def modifier(self, name):
        """The modifier key `name` (see MOD_KEYS) pressed and let go alone."""
        key, code, vk = MOD_KEYS[name]
        self.dt.call("Input.dispatchKeyEvent", type="rawKeyDown", key=key, code=code,
                     windowsVirtualKeyCode=vk, modifiers=MOD_BITS[name], location=1)
        self.dt.call("Input.dispatchKeyEvent", type="keyUp", key=key, code=code,
                     windowsVirtualKeyCode=vk, modifiers=0, location=1)
        time.sleep(0.15)

    # What shows.
    def snap(self, name, out):
        """Keep the canvas's pixels as `name` (for ae/luma), and save the
        page as OUT/NAME.png."""
        self.dt.eval(f"__wk.snap({json.dumps(name)})")
        shot = self.dt.call("Page.captureScreenshot", format="png")
        (out / f"{name}.png").write_bytes(base64.b64decode(shot["data"]))

    def ae(self, a, b, crop=None):
        """How many pixels differ between snapshots `a` and `b` (in `crop`,
        [w, h, x, y] as ImageMagick's WxH+X+Y), as `compare -metric AE`."""
        return self.dt.eval(f"__wk.ae({json.dumps(a)}, {json.dumps(b)}, {json.dumps(crop)})")

    def luma(self, name, x, y):
        return self.dt.eval(f"__wk.luma({json.dumps(name)}, {x}, {y})")

    def settle(self, seconds=10):
        """Wait until two frames 0.5 s apart are the same (a scroll animating
        to its place is done)."""
        self.dt.eval("__wk.snap('__a')")
        for _ in range(int(seconds * 2)):
            time.sleep(0.5)
            self.dt.eval("__wk.snap('__b')")
            if self.ae("__a", "__b") == 0:
                return
            self.dt.eval("__wk.shots.__a = __wk.shots.__b")

    def overlay(self, query):
        return self.dt.eval(f"__wk.overlay({json.dumps(query)})")


READY = """(() => {
  const s = document.querySelector('.status');
  const c = document.querySelector('canvas');
  return !!(s && s.hidden && c && c.width > 0 && document.querySelector('.stipple-overlay'));
})()"""

# Reading the canvas: snapshots of its pixels, the pixels that differ between
# two (in a crop), a pixel's luminance (Rec. 709, as ImageMagick's
# `luminance`, 0-255), and the ARIA overlay.
HELPERS = """window.__wk = {
  shots: {},
  snap(name) {
    const c = document.querySelector('canvas');
    this.shots[name] = { w: c.width, h: c.height,
      d: c.getContext('2d').getImageData(0, 0, c.width, c.height).data };
  },
  ae(a, b, crop) {
    const A = this.shots[a], B = this.shots[b];
    const [w, h, x0, y0] = crop ?? [A.w, A.h, 0, 0];
    let n = 0;
    for (let y = y0; y < y0 + h; y++) for (let x = x0; x < x0 + w; x++) {
      const o = (y * A.w + x) * 4;
      if (A.d[o] !== B.d[o] || A.d[o + 1] !== B.d[o + 1] || A.d[o + 2] !== B.d[o + 2]) n++;
    }
    return n;
  },
  luma(name, x, y) {
    const S = this.shots[name], o = (y * S.w + x) * 4;
    return Math.floor(0.2126 * S.d[o] + 0.7152 * S.d[o + 1] + 0.0722 * S.d[o + 2]);
  },
  overlay(q) {
    const o = document.querySelector('.stipple-overlay');
    if (q === 'text') return [...o.querySelectorAll('*')]
      .filter((e) => e.childElementCount === 0 && e.tagName !== 'TEXTAREA')
      .map((e) => e.textContent).filter(Boolean);
    if (q === 'scrollbars') return [...o.querySelectorAll('[role=scrollbar]')].map((e) => ({
      orientation: e.getAttribute('aria-orientation'),
      now: Number(e.getAttribute('aria-valuenow')), max: Number(e.getAttribute('aria-valuemax')) }));
    if (q === 'textbox') return [...o.querySelectorAll('[role=textbox]')].map((e) => e.textContent);
    if (q === 'menus') return o.querySelectorAll('[role=menu]').length;
    return null;
  },
};"""


# ---- The checks ---------------------------------------------------------------


# Tests on trial: their failures are ::error:: lines that don't fail the
# run, until they have passed on CI (then they move out of here).
TRIAL: set[str] = {"textarea-page", "table-page", "mac-textarea-page", "mac-table-page"}


class Checks:
    def __init__(self):
        self.failed = []
        self.on_trial = []
        # The test running is on trial (see TRIAL).
        self.trial = False

    def check(self, name, ok, detail, trial=False):
        """Check `ok`; a failed check fails the run, unless it (`trial`) or
        its test is on trial."""
        trial = trial or self.trial
        print(f"{'ok    ' if ok else 'FAILED'} {name}{' (on trial)' if trial else ''}: {detail}", flush=True)
        if not ok and trial:
            print(f"::error::web wheel and keys, on trial (not failing the run): {name}: {detail}", flush=True)
            self.on_trial.append(name)
        elif not ok:
            print(f"::error::web wheel and keys: {name}: {detail}", flush=True)
            self.failed.append(name)
        return ok


def vertical(bars):
    return next((b for b in bars if b["orientation"] == "vertical"), None)


def horizontal(bars):
    return next((b for b in bars if b["orientation"] == "horizontal"), None)


def scroll(page, out, c):
    """visual-scroll: the list at (210, 200), its bar at x 368, 80-320."""
    page.open("scrolldemo", (420, 360))
    page.snap("web-scroll-before", out)
    page.move(210, 200)
    time.sleep(0.3)
    for _ in range(8):
        page.wheel(210, 200, dy=100)
        time.sleep(0.05)
    page.settle()
    page.snap("web-scroll-after", out)
    changed = page.ae("web-scroll-before", "web-scroll-after")
    bar = vertical(page.overlay("scrollbars"))
    c.check("scroll-wheel", changed > 2000 and bar and bar["now"] > 0,
            f"{changed} pixels changed, the bar's value {bar}")
    # Pixels as pixels: a wheel that says 37 px moves the list 37 px, up.
    before = bar["now"] if bar else 0
    page.wheel(210, 200, dy=-37)
    page.settle()
    bar = vertical(page.overlay("scrollbars"))
    c.check("scroll-pixels", bar and abs(before - bar["now"] - 37) < 0.5,
            f"offset {before} -> {bar and bar['now']} after a 37 px wheel up")
    # A mouse drag over the list doesn't scroll it (dragging is for fingers).
    page.snap("web-scroll-settled", out)
    page.move(210, 300)
    page.press(210, 300)
    for y in (280, 260, 240, 220, 200, 180):
        page.drag_to(210, y)
        time.sleep(0.05)
    page.release(210, 180)
    time.sleep(1)
    page.snap("web-scroll-dragged", out)
    changed = page.ae("web-scroll-settled", "web-scroll-dragged")
    c.check("scroll-mouse-drag", changed < 200, f"{changed} pixels changed by a mouse drag")
    # Back to the top with the wheel, then a press held on the track's top
    # end (the thumb there stays) and on its bottom end (it pages on until
    # the thumb reaches the pointer). The dark theme's thumb is lighter.
    for _ in range(20):
        page.wheel(210, 200, dy=-100)
    page.settle()
    page.move(368, 310)
    page.press(368, 310)
    time.sleep(1.5)
    page.release(368, 310)
    page.move(200, 30)
    time.sleep(1)
    page.snap("web-scroll-held-bottom", out)
    top, low = page.luma("web-scroll-held-bottom", 368, 100), page.luma("web-scroll-held-bottom", 368, 310)
    c.check("scroll-track-held", low > top, f"held at the bottom: track end {top}, thumb end {low}")


def table(page, out, c):
    """visual-table: the body at (250, 300), the frozen column x 20-80."""
    page.open("tabledemo", (900, 560))
    page.snap("web-table", out)
    page.move(250, 300)
    time.sleep(0.3)
    for _ in range(8):
        page.wheel(250, 300, dy=100)
        time.sleep(0.1)
    page.move(252, 302)
    page.settle()
    page.snap("web-table-scrolled", out)
    changed = page.ae("web-table", "web-table-scrolled")
    c.check("table-wheel", changed > 2000, f"{changed} pixels changed by the wheel")
    # Sideways: the columns and their headers move, the frozen ones don't,
    # and the bottom bar goes from its left end to its right one (its value;
    # the bars here are thin ones over the content, so not where the X11
    # job's classic bar is).
    page.snap("web-table-before-sideways", out)
    start = horizontal(page.overlay("scrollbars"))
    for _ in range(20):
        page.wheel(250, 300, dx=120)
        time.sleep(0.05)
    page.settle()
    page.snap("web-table-sideways", out)
    b, a = "web-table-before-sideways", "web-table-sideways"
    frozen, frozen_head = page.ae(b, a, [60, 370, 20, 100]), page.ae(b, a, [60, 22, 20, 74])
    head, body = page.ae(b, a, [380, 22, 90, 74]), page.ae(b, a, [380, 370, 90, 100])
    c.check("table-sideways", frozen == 0 and frozen_head == 0 and head > 300 and body > 5000,
            f"changed: frozen column {frozen}, its header {frozen_head}, the other headers {head}, the body {body}")
    end = horizontal(page.overlay("scrollbars"))
    c.check("table-sideways-bar", start and end and start["now"] == 0 and end["max"] > 0 and end["now"] == end["max"],
            f"the sideways bar's value: {start} -> {end}")


def rawkeys_line(page, key, mods, held_keys=False):
    """The raw-keys terminal's first line after `key` with `mods`, then q.
    The terminal keeps its last five presses (MODS+KEY: `ctrl+Char('d')`),
    and the overlay names it by the first: so each key goes to a freshly
    loaded page, after the Tab that focuses the element, with its modifiers
    held (as the key event's flags, or `held_keys`: pressed as keys too)."""
    page.open("rawkeys", (800, 440))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)
    page.key("Tab")  # focus the element (no raw handler yet)
    page.key(key, *mods, press_modifiers=held_keys)
    page.key("q")
    time.sleep(0.3)
    return (page.overlay("textbox") or [None])[0]


def rawkeys(page, out, c):
    """interaction-x11's raw keys (the modifier key's own press is checked
    once, first)."""

    def first_line(key, mods, held_keys):
        return rawkeys_line(page, key, mods, held_keys)

    line = first_line("d", ("ctrl",), True)
    c.check("rawkeys Control", line == "ctrl+Control", f"pressing Control first: {line!r}")
    for key, mods, want in (
        ("d", ("ctrl",), "ctrl+Char('d')"),
        ("A", ("shift",), "shift+Char('A')"),
        ("k", ("meta",), "meta+Char('k')"),
        ("x", ("alt",), "alt+Char('x')"),
        ("Tab", ("shift",), "shift+Tab"),
        ("T", ("ctrl", "shift"), "ctrl+shift+Char('T')"),
    ):
        line = first_line(key, mods, False)
        c.check(f"rawkeys {'+'.join(mods)}+{key}", line == want, f"the terminal's first line: {line!r}")
    # The menu's Ctrl+T comes before the element: it never shows there.
    line = first_line("t", ("ctrl",), False)
    c.check("rawkeys menu shortcut", line == "Char('q')", f"after Ctrl+T, q: {line!r}")
    page.snap("web-rawkeys", out)


def clipboard(page, out, c):
    """visual-clipboard's field ("Clip"), clicked into."""
    page.open("clipboarddemo", (640, 240))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)
    page.key("Tab")
    time.sleep(0.3)
    field = lambda: (page.overlay("textbox") or [None])[0]  # noqa: E731
    c.check("field-focus", field() == "Clip", f"the field holds {field()!r}")
    page.snap("web-clip-before", out)
    page.key("End")
    page.key("ArrowLeft", "shift")
    page.key("ArrowLeft", "shift")
    page.type("X")
    time.sleep(0.3)
    c.check("shift-select", field() == "ClX", f"Shift+Left twice, X: {field()!r}")
    page.key("a", "ctrl")
    page.type("Yy")
    time.sleep(0.3)
    c.check("ctrl-a", field() == "Yy", f"Ctrl+A, Yy: {field()!r}")
    page.key("a", "meta")
    page.type("Clip")
    time.sleep(0.3)
    c.check("meta-a", field() == "Clip", f"Meta+A, Clip: {field()!r}")
    page.key("a", "ctrl")
    page.key("c", "ctrl")
    time.sleep(0.3)
    page.key("End")
    page.key("v", "ctrl")
    time.sleep(0.5)
    page.snap("web-clip-after", out)
    c.check("copy-paste", field() == "ClipClip", f"Ctrl+A, Ctrl+C, End, Ctrl+V: {field()!r}")
    changed = page.ae("web-clip-before", "web-clip-after")
    c.check("copy-paste-frame", changed > 60, f"{changed} pixels changed by the paste")


def altgr(page, out, c):
    """clipboarddemo's field: AltGr's text, typed once."""
    page.open("clipboarddemo", (640, 240))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)
    page.key("Tab")
    time.sleep(0.3)
    page.key("End")
    call = page.dt.call
    call("Input.dispatchKeyEvent", type="rawKeyDown", key="Control", code="ControlLeft",
         windowsVirtualKeyCode=17, modifiers=2, location=1)
    call("Input.dispatchKeyEvent", type="rawKeyDown", key="Alt", code="AltRight",
         windowsVirtualKeyCode=18, modifiers=3, location=2)
    call("Input.dispatchKeyEvent", type="keyDown", key="@", code="KeyQ", windowsVirtualKeyCode=81,
         modifiers=3, text="@", unmodifiedText="q")
    call("Input.dispatchKeyEvent", type="keyUp", key="@", code="KeyQ", windowsVirtualKeyCode=81, modifiers=3)
    call("Input.dispatchKeyEvent", type="keyUp", key="Alt", code="AltRight",
         windowsVirtualKeyCode=18, modifiers=2, location=2)
    call("Input.dispatchKeyEvent", type="keyUp", key="Control", code="ControlLeft",
         windowsVirtualKeyCode=17, modifiers=0, location=1)
    time.sleep(0.5)
    field = (page.overlay("textbox") or [None])[0]
    c.check("altgr", field == "Clip@", f"End, AltGr+Q: {field!r}")


def textarea_lines(page):
    """examples/textarea, focused, holding "ab", a new line, "cd" (the caret
    at the end); returns a reader of its text."""
    page.open("textarea", (640, 320))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)
    page.key("Tab")
    time.sleep(0.3)
    page.type("ab")
    page.key("Enter")
    page.type("cd")
    time.sleep(0.3)
    return lambda: (page.overlay("textbox") or [None])[0]


def textarea(page, out, c):
    """Ctrl+Home and Ctrl+End: the text's ends, not the line's."""
    area = textarea_lines(page)
    c.check("textarea typed", area() == "ab\ncd", f"ab, Enter, cd: {area()!r}")
    page.key("Home", "ctrl")
    page.type("x")
    time.sleep(0.3)
    c.check("textarea ctrl-home", area() == "xab\ncd", f"Ctrl+Home, x: {area()!r}")
    page.key("End", "ctrl")
    page.type("y")
    time.sleep(0.3)
    c.check("textarea ctrl-end", area() == "xab\ncdy", f"Ctrl+End, y: {area()!r}")
    page.key("ArrowLeft")
    page.key("Home", "ctrl", "shift")
    page.type("z")
    time.sleep(0.3)
    c.check("textarea ctrl-shift-home", area() == "zy", f"Left, Ctrl+Shift+Home, z: {area()!r}")
    page.snap("web-textarea", out)


def textarea_long(page):
    """examples/textarea, focused, holding "ab", "cd" and 23 lines of
    "line" (25 lines, the caret at the end); returns a reader of its
    lines."""
    area = textarea_lines(page)
    for _ in range(23):
        page.key("Enter")
        page.type("line")
    time.sleep(0.3)
    return lambda: (area() or "").split("\n")


def first_line_with(lines, mark):
    """The index of the first of `lines` starting with `mark`, if any."""
    return next((i for i, line in enumerate(lines) if line.startswith(mark)), None)


def textarea_page(page, out, c):
    """PageUp and PageDown off a Mac: the caret moves a page."""
    lines = textarea_long(page)
    c.check("textarea 25 lines", len(lines()) == 25, f"{len(lines())} lines")
    page.key("Home", "ctrl")
    page.key("PageDown")
    page.type("x")
    time.sleep(0.3)
    at = first_line_with(lines(), "x")
    c.check("textarea pagedown", at is not None and 3 < at < 24,
            f"Ctrl+Home, PageDown, x: x on line {at} of {len(lines())}")
    page.key("PageUp")
    page.type("y")
    time.sleep(0.3)
    c.check("textarea pageup", lines()[0] == "ayb", f"PageUp, y: the first line {lines()[0]!r}")
    # The keypad's 9 with Num Lock off: PageUp, from a page down.
    page.key("PageDown")
    page.keypad("PageUp", "Numpad9")
    page.type("k")
    time.sleep(0.3)
    c.check("textarea keypad pageup", lines()[0] == "aykb",
            f"PageDown, the keypad's PageUp, k: the first line {lines()[0]!r}")
    # Shift+PageDown selects a page, which typing replaces: the lines it
    # spanned go.
    before = len(lines())
    page.key("PageDown", "shift")
    page.type("z")
    time.sleep(0.3)
    gone = before - len(lines())
    c.check("textarea shift-pagedown", at is not None and gone == at,
            f"Shift+PageDown, z: {gone} lines replaced, a page being {at}")
    page.snap("web-textarea-page", out)


def table_page(page, out, c, name="table-page"):
    """tabledemo's table, a row clicked: PageDown scrolls its rows a page,
    PageUp back."""
    page.open("tabledemo", (900, 560))
    page.click(250, 300)
    time.sleep(0.5)

    def bars():
        return [b for b in page.overlay("scrollbars") or [] if b["orientation"] == "vertical"]

    before = bars()
    page.key("PageDown")
    page.settle()
    after = bars()
    moved = [a["now"] - b["now"] for a, b in zip(after, before)]
    c.check(f"{name} down", len(after) == len(before) and sum(1 for m in moved if m > 100) == 1
            and all(m == 0 or m > 100 for m in moved),
            f"PageDown: the vertical bars {before} -> {after}")
    page.key("PageUp")
    page.settle()
    back = bars()
    c.check(f"{name} up", [b["now"] for b in back] == [b["now"] for b in before],
            f"PageUp: the vertical bars {after} -> {back}")
    page.snap(f"web-{name}", out)


def mac_table_page(page, out, c):
    """table-page in a Mac's browser."""
    table_page(page, out, c, name="mac-table-page")


def mac_textarea_page(page, out, c):
    """A Mac's page keys and Home and End in text: alone they scroll the
    area's lines and leave the caret; Option with the page keys moves it and
    Shift selects."""
    lines = textarea_long(page)
    c.check("mac textarea 25 lines", len(lines()) == 25, f"{len(lines())} lines")
    page.key("ArrowUp", "meta")
    page.settle()
    page.snap("web-mac-page-top", out)
    page.key("PageDown")
    page.settle()
    page.snap("web-mac-page-down", out)
    changed = page.ae("web-mac-page-top", "web-mac-page-down")
    page.type("x")
    time.sleep(0.3)
    c.check("mac pagedown scrolls", changed > 500 and lines()[0] == "xab",
            f"Cmd+Up, PageDown ({changed} pixels changed), x: the first line {lines()[0]!r}")
    # End and Home scroll to the text's ends, the caret staying at the
    # start, where typing goes.
    page.key("ArrowUp", "meta")
    page.settle()
    page.snap("web-mac-home", out)
    page.key("End")
    page.settle()
    page.snap("web-mac-end", out)
    page.key("Home")
    page.settle()
    page.snap("web-mac-home-again", out)
    to_end = page.ae("web-mac-home", "web-mac-end")
    back = page.ae("web-mac-home", "web-mac-home-again")
    page.type("e")
    time.sleep(0.3)
    c.check("mac end-home scroll", to_end > 500 and back < to_end // 4 and lines()[0] == "exab",
            f"End ({to_end} pixels changed), Home ({back} from the top), e: the first line {lines()[0]!r}")
    # Option+PageDown moves the caret a page; Shift+PageDown selects one.
    page.key("ArrowUp", "meta")
    page.key("PageDown", "alt")
    page.type("y")
    time.sleep(0.3)
    at = first_line_with(lines(), "y")
    c.check("mac option-pagedown", at is not None and 3 < at < 24,
            f"Cmd+Up, Option+PageDown, y: y on line {at} of {len(lines())}")
    page.key("ArrowUp", "meta")
    before = len(lines())
    page.key("PageDown", "shift")
    page.type("s")
    time.sleep(0.3)
    gone = before - len(lines())
    c.check("mac shift-pagedown", at is not None and gone == at,
            f"Cmd+Up, Shift+PageDown, s: {gone} lines replaced, a page being {at}")
    # Shift+End selects to the text's end.
    text = "\n".join(lines())
    page.key("ArrowUp", "meta")
    page.key("ArrowRight")
    page.key("End", "shift")
    page.type("f")
    time.sleep(0.3)
    c.check("mac shift-end", "\n".join(lines()) == text[:1] + "f",
            f"Cmd+Up, Right, Shift+End, f: {lines()!r}")
    page.snap("web-mac-textarea-page", out)


def mac_rawkeys(page, out, c):
    """A Mac's browser: the menu's ⌘T is Cmd+T, which runs its command and
    never reaches the element; Ctrl+T, another key there, does."""
    line = rawkeys_line(page, "t", ("meta",))
    c.check("mac rawkeys menu shortcut", line == "Char('q')", f"after Cmd+T, q: {line!r}")
    line = rawkeys_line(page, "t", ("ctrl",))
    c.check("mac rawkeys ctrl+t", line == "ctrl+Char('t')", f"the terminal's first line after Ctrl+T: {line!r}")
    page.snap("web-mac-rawkeys", out)


def mac_menus(page, out, c):
    """menudemo in a Mac's browser: Cmd+D is Edit > Add Item, Ctrl+D nothing.
    Its status line (`Ready — 0 items, saved`) says what ran."""
    page.open("menudemo", (640, 420))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)

    def status():
        return next((t for t in page.overlay("text") or [] if " items, " in t), None)

    def menus():
        return page.overlay("menus")

    # A lone Option: no mnemonics underlined, and the bar doesn't take the
    # keyboard (were it to, Down would open File and Enter run its New).
    before = status()
    page.snap("web-mac-bar", out)
    page.modifier("alt")
    time.sleep(0.3)
    page.snap("web-mac-bar-option", out)
    bar = page.ae("web-mac-bar", "web-mac-bar-option", [640, 30, 0, 0])
    c.check("mac lone option", bar == 0, f"{bar} pixels of the menu bar changed after Option alone")
    page.key("ArrowDown")
    page.key("Enter")
    time.sleep(0.3)
    c.check("mac lone option keys", menus() == 0 and status() == before,
            f"Option, Down, Enter: {menus()} menus open, status {before!r} -> {status()!r}")
    # Option and a letter (sent as the letter; a Mac's layout types ƒ for
    # Option+F) opens no menu.
    page.key("f", "alt")
    time.sleep(0.3)
    c.check("mac option-f", menus() == 0, f"Option+F: {menus()} menus open")
    page.key("Escape")
    page.key("d", "meta")
    time.sleep(0.3)
    after = status()
    c.check("mac menu shortcut", bool(after) and after.startswith("Added item 1"), f"Cmd+D: {before!r} -> {after!r}")
    page.key("d", "ctrl")
    time.sleep(0.3)
    c.check("mac menu ctrl", status() == after, f"Ctrl+D: {after!r} -> {status()!r}")
    # The Edit menu, open: its shortcuts read ⌘D, ⌦, ⌘⌦ and ⌘C (by eye).
    page.click(72, 14)
    time.sleep(0.5)
    page.snap("web-mac-menu", out)


def mac_clipboard(page, out, c):
    """clipboarddemo's field in a Mac's browser, with Cmd for Ctrl."""
    page.open("clipboarddemo", (640, 240))
    page.dt.eval("document.querySelector('canvas').focus()")
    time.sleep(0.3)
    page.key("Tab")
    time.sleep(0.3)
    field = lambda: (page.overlay("textbox") or [None])[0]  # noqa: E731
    c.check("mac field-focus", field() == "Clip", f"the field holds {field()!r}")
    page.key("a", "meta")
    page.type("Yy")
    time.sleep(0.3)
    c.check("mac cmd-a", field() == "Yy", f"Cmd+A, Yy: {field()!r}")
    page.key("a", "meta")
    page.type("Clip")
    page.key("a", "meta")
    page.key("c", "meta")
    time.sleep(0.3)
    # Right collapses the selection to its end (End, on a Mac, would only
    # scroll: scrollToEndOfDocument:).
    page.key("ArrowRight")
    page.key("v", "meta")
    time.sleep(0.5)
    c.check("mac copy-paste", field() == "ClipClip", f"Cmd+A, Clip, Cmd+A, Cmd+C, Right, Cmd+V: {field()!r}")
    # Option moves by word (off a Mac, Alt+Left is a plain Left), and
    # Cmd+Right goes to the end of the line (off a Mac, one character).
    page.key("ArrowLeft", "alt")
    page.type("W")
    time.sleep(0.3)
    c.check("mac option-left", field() == "WClipClip", f"Option+Left, W: {field()!r}")
    page.key("ArrowRight", "meta")
    page.type("Z")
    time.sleep(0.3)
    c.check("mac cmd-right", field() == "WClipClipZ", f"Cmd+Right, Z: {field()!r}")
    # Cocoa's Control bindings: Ctrl+A to the line's start (off a Mac it
    # selects all), Ctrl+E to its end.
    page.key("a", "ctrl")
    page.type("q")
    time.sleep(0.3)
    c.check("mac ctrl-a", field() == "qWClipClipZ", f"Ctrl+A, q: {field()!r}")
    page.key("e", "ctrl")
    page.type("j")
    time.sleep(0.3)
    c.check("mac ctrl-e", field() == "qWClipClipZj", f"Ctrl+E, j: {field()!r}")
    page.snap("web-mac-clip", out)


def mac_textarea(page, out, c):
    """examples/textarea in a Mac's browser: Cmd+Up and Cmd+Down to the
    text's ends, Cocoa's Control bindings for a line's."""
    area = textarea_lines(page)
    c.check("mac textarea typed", area() == "ab\ncd", f"ab, Enter, cd: {area()!r}")
    page.key("ArrowUp", "meta")
    page.type("x")
    time.sleep(0.3)
    c.check("mac cmd-up", area() == "xab\ncd", f"Cmd+Up, x: {area()!r}")
    page.key("ArrowDown", "meta")
    page.type("y")
    time.sleep(0.3)
    c.check("mac cmd-down", area() == "xab\ncdy", f"Cmd+Down, y: {area()!r}")
    page.key("a", "ctrl")
    page.type("w")
    page.key("e", "ctrl")
    page.type("v")
    time.sleep(0.3)
    c.check("mac textarea ctrl-a-e", area() == "xab\nwcdyv", f"Ctrl+A, w, Ctrl+E, v: {area()!r}")
    # Ctrl+K in "x|ab": deletes "ab", then (at the line's end) the line break.
    page.key("ArrowUp", "meta")
    page.key("ArrowRight")
    page.key("k", "ctrl")
    time.sleep(0.3)
    c.check("mac ctrl-k", area() == "x\nwcdyv", f"Cmd+Up, Right, Ctrl+K: {area()!r}")
    page.key("k", "ctrl")
    time.sleep(0.3)
    c.check("mac ctrl-k joins", area() == "xwcdyv", f"Ctrl+K at the line's end: {area()!r}")
    page.key("ArrowDown", "meta")
    page.key("ArrowLeft")
    page.key("ArrowUp", "meta", "shift")
    page.type("z")
    time.sleep(0.3)
    c.check("mac cmd-shift-up", area() == "zv", f"Cmd+Down, Left, Cmd+Shift+Up, z: {area()!r}")
    page.snap("web-mac-textarea", out)
    # Option+Up to a paragraph's start, then the previous one's; Option+Down
    # to its end, then the next one's; with Shift, selecting (Cocoa's
    # moveBackward: then moveToBeginningOfParagraph:, and so on). Off a Mac
    # Alt+Up is a plain Up. On trial until CI has run them.
    page.key("ArrowDown", "meta")
    page.key("Enter")
    page.type("pq")
    page.key("Enter")
    page.type("rs")
    page.key("ArrowLeft")
    page.key("ArrowUp", "alt")
    page.key("ArrowUp", "alt")
    page.type("1")
    time.sleep(0.3)
    c.check("mac option-up", area() == "zv\n1pq\nrs",
            f"zv, pq, rs, Left, Option+Up twice, 1: {area()!r}", trial=True)
    page.key("ArrowDown", "alt")
    page.key("ArrowDown", "alt")
    page.type("2")
    time.sleep(0.3)
    c.check("mac option-down", area() == "zv\n1pq\nrs2", f"Option+Down twice, 2: {area()!r}", trial=True)
    page.key("ArrowUp", "alt", "shift")
    page.type("3")
    time.sleep(0.3)
    c.check("mac option-shift-up", area() == "zv\n1pq\n3", f"Shift+Option+Up, 3: {area()!r}", trial=True)
    # Ctrl+V is a page down there (Cocoa's pageDown:), no paste: a page of
    # the 200 px area is more than its three lines, so from the start it
    # reaches the end. Ctrl+Shift+V selects that far.
    page.key("ArrowUp", "meta")
    page.key("v", "ctrl")
    page.type("4")
    time.sleep(0.3)
    c.check("mac ctrl-v", area() == "zv\n1pq\n34", f"Cmd+Up, Ctrl+V, 4: {area()!r}", trial=True)
    page.key("ArrowUp", "meta")
    page.key("V", "ctrl", "shift")
    page.type("5")
    time.sleep(0.3)
    c.check("mac ctrl-shift-v", area() == "5", f"Cmd+Up, Ctrl+Shift+V, 5: {area()!r}", trial=True)
    page.snap("web-mac-textarea-paragraphs", out)


TESTS = {
    "scroll": scroll,
    "table": table,
    "rawkeys": rawkeys,
    "clipboard": clipboard,
    "altgr": altgr,
    "textarea": textarea,
    "textarea-page": textarea_page,
    "table-page": table_page,
    "mac-rawkeys": mac_rawkeys,
    "mac-menus": mac_menus,
    "mac-clipboard": mac_clipboard,
    "mac-textarea": mac_textarea,
    "mac-textarea-page": mac_textarea_page,
    "mac-table-page": mac_table_page,
}


# ---- The browser and the server ----------------------------------------------


def find_chrome(explicit):
    for c in (
        explicit,
        os.environ.get("CHROME"),
        shutil.which("google-chrome"),
        shutil.which("google-chrome-stable"),
        shutil.which("chromium"),
        shutil.which("chromium-browser"),
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ):
        if c and Path(c).exists():
            return c
    return None


def serve(site):
    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **k):
            super().__init__(*a, directory=str(site), **k)

        def log_message(self, *a):
            pass

    Handler.extensions_map = {**Handler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript"}
    server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("site", type=Path)
    ap.add_argument("--chrome")
    ap.add_argument("--out", type=Path, default=Path("visual_output"))
    ap.add_argument("--only", help="comma-separated: " + ",".join(TESTS))
    a = ap.parse_args()
    chrome = find_chrome(a.chrome)
    if not chrome:
        print("::error::no Chrome found (--chrome, or $CHROME)")
        sys.exit(2)
    a.out.mkdir(parents=True, exist_ok=True)
    server = serve(a.site)
    base = f"http://127.0.0.1:{server.server_address[1]}"
    profile = tempfile.mkdtemp(prefix="stipple-wheel-keys-")
    proc = subprocess.Popen(
        [chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
         "--no-first-run", "--no-default-browser-check", "--mute-audio",
         "--force-device-scale-factor=1", "--window-size=1000,700",
         f"--user-data-dir={profile}", "--remote-debugging-port=0", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    c = Checks()
    try:
        port_file = Path(profile, "DevToolsActivePort")
        for _ in range(100):
            if port_file.exists() and port_file.read_text().count("\n") >= 1:
                break
            time.sleep(0.1)
        port = int(port_file.read_text().split("\n")[0])
        targets = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=10).read())
        ws = next(t["webSocketDebuggerUrl"] for t in targets if t.get("type") == "page")
        dt = DevTools(WebSocket(ws))
        dt.call("Page.enable")
        dt.call("Runtime.enable")
        page = Page(dt, base)
        for name in (a.only.split(",") if a.only else TESTS):
            print(f"--- {name}", flush=True)
            c.trial = name in TRIAL
            try:
                page.host("mac" if name.startswith("mac-") else "linux")
                TESTS[name](page, a.out, c)
            except Exception as e:  # one example failing to run fails its checks
                c.check(name, False, f"{type(e).__name__}: {e}")
            errors = [m for m in dt.console if "panicked" in m or m.startswith("exception")]
            c.check(f"{name} console", not errors, f"{len(errors)} panics or exceptions {errors[:3]}")
            dt.console.clear()
            c.trial = False
    finally:
        proc.kill()
        proc.wait()
        server.shutdown()
        shutil.rmtree(profile, ignore_errors=True)
    print(f"web wheel and keys: {len(c.failed)} failed" + (f" ({', '.join(c.failed)})" if c.failed else ""))
    if c.on_trial:
        print(f"web wheel and keys: {len(c.on_trial)} on trial failed ({', '.join(c.on_trial)})")
    sys.exit(1 if c.failed else 0)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""The media session on the web: mediasession's navigator.mediaSession.

    python3 .github/scripts/media-session-web.py SITE [--chrome PATH] [--out DIR]

SITE is the generated site (tools/site/build.py site) with the mediasession
module (wasm/mediasession.wasm). The script writes a page next to it that
starts the app through stipple.js and keeps what start() returns, serves the
site, opens the page in headless Chrome and, through the DevTools protocol,
reads what the app gave the browser:

- navigator.mediaSession.metadata: the title, artist and album, and the
  artwork, a Blob URL of a PNG (fetched and its signature checked);
- playbackState, and the position state stipple.js handed to
  setPositionState;
- the action handlers the app asked for.

A browser's own media controls (its media hub, the hardware keys) can't be
pressed from a page or DevTools, so the script runs the handlers the way the
browser would, through the mediaAction() start() returns: play, nexttrack,
seekto, seekforward (without an offset: the app's 10 s), seekbackward and
pause each go to the module (stipple_media_command), to the app's
on_media_command, back to the session, and so to navigator.mediaSession,
which the script reads again: playing, the second track's title, the
position.

The helpers (DevTools, the server, finding Chrome) are web-wheel-keys.py's.
Exits non-zero, printing ::error:: lines, when a check fails. Standard
library only.
"""

import argparse
import importlib.util
import json
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("web_wheel_keys", HERE / "web-wheel-keys.py")
ww = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ww)

PAGE = """<!doctype html>
<meta charset="utf-8">
<title>Media session check</title>
<style>body { margin: 0 } canvas { width: 460px; height: 640px; display: block }</style>
<canvas id="app"></canvas>
<script type="module">
import { start } from "./stipple.js";
try {
  window.app = await start(document.getElementById("app"), "wasm/mediasession.wasm",
    { font: "font.ttf", title: false, stateKey: false });
  window.ready = true;
} catch (e) {
  window.failed = String(e?.message ?? e);
}
</script>
"""

# What the page shows the browser, as JSON.
STATE = """(() => {
  const s = navigator.mediaSession;
  const m = s?.metadata;
  return {
    api: !!s,
    title: m?.title ?? null,
    artist: m?.artist ?? null,
    album: m?.album ?? null,
    artwork: m ? [...m.artwork].map((a) => ({ src: a.src, sizes: a.sizes, type: a.type })) : [],
    playbackState: s?.playbackState ?? null,
    position: window.app?.media?.position ?? null,
    actions: [...(window.app?.media?.actions?.keys() ?? [])],
  };
})()"""

# The first bytes of the artwork's Blob, as numbers.
ART_BYTES = """(async () => {
  const src = navigator.mediaSession.metadata?.artwork?.[0]?.src;
  if (!src) return null;
  const b = await (await fetch(src)).arrayBuffer();
  return [...new Uint8Array(b).slice(0, 8)];
})()"""


class Checks:
    def __init__(self):
        self.failed = []

    def check(self, what, ok, detail=""):
        if ok:
            print(f"ok: {what}", flush=True)
        else:
            print(f"::error::media session (web): {what}{': ' + detail if detail else ''}", flush=True)
            self.failed.append(what)


def run(dt, base, c):
    dt.call("Page.navigate", url=f"{base}/media-session-check.html")
    t0 = time.time()
    while time.time() - t0 < 30:
        time.sleep(0.25)
        try:
            if dt.eval("window.ready === true || !!window.failed"):
                break
        except RuntimeError:
            pass  # still loading
    failed = dt.eval("window.failed ?? null")
    c.check("the app starts", dt.eval("window.ready === true"), failed or "it never did")
    if failed:
        return

    def state():
        return dt.eval(STATE)

    def until(what, pred, timeout=5.0):
        t0 = time.time()
        s = state()
        while not pred(s) and time.time() - t0 < timeout:
            time.sleep(0.1)
            s = state()
        c.check(what, pred(s), json.dumps(s))
        return s

    s = until("the metadata is set", lambda s: s["title"] is not None)
    print(json.dumps(s, indent=2), flush=True)
    c.check("the Media Session API is there", s["api"])
    c.check("the title", s["title"] == "Stipple Overture", repr(s["title"]))
    c.check("the artist", s["artist"] == "The Example Ensemble", repr(s["artist"]))
    c.check("the album", s["album"] == "Pretend Music", repr(s["album"]))
    art = s["artwork"][0] if s["artwork"] else {}
    c.check("the artwork is a Blob URL", str(art.get("src", "")).startswith("blob:"), repr(art))
    c.check("the artwork's size and type", art.get("sizes") == "256x256" and art.get("type") == "image/png", repr(art))
    head = dt.eval(ART_BYTES)
    c.check("the artwork is a PNG", head == [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A], repr(head))
    c.check("paused", s["playbackState"] == "paused", repr(s["playbackState"]))
    pos = s["position"] or {}
    c.check("the position state", pos.get("duration") == 228 and pos.get("position") == 0, repr(pos))
    want = {"play", "pause", "stop", "nexttrack", "previoustrack", "seekto", "seekforward", "seekbackward"}
    c.check("a handler for each command", set(s["actions"]) == want, repr(s["actions"]))

    def action(name, details=None):
        ran = dt.eval(f"window.app.mediaAction({json.dumps(name)}, {json.dumps(details or {})})")
        c.check(f"the {name} handler runs", ran is True, repr(ran))

    def near(seconds, slack=3.0):
        return lambda s: s["position"] and abs(s["position"]["position"] - seconds) <= slack

    action("play")
    until("play: playing", lambda s: s["playbackState"] == "playing")
    action("nexttrack")
    s = until("nexttrack: the second track", lambda s: s["title"] == "Second Movement")
    c.check("its duration", (s["position"] or {}).get("duration") == 95, repr(s["position"]))
    action("seekto", {"seekTime": 42})
    until("seekto: at 42 s", near(42))
    action("seekforward")
    until("seekforward without an offset: the app's 10 s on", near(52))
    action("seekbackward", {"seekOffset": 30})
    until("seekbackward by 30 s", near(22))
    action("pause")
    until("pause: paused", lambda s: s["playbackState"] == "paused")
    errors = [m for m in dt.console if "panicked" in m or m.startswith("exception")]
    c.check("no panics or exceptions", not errors, repr(errors[:3]))


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("site", type=Path)
    ap.add_argument("--chrome")
    ap.add_argument("--out", type=Path, default=Path("visual_output"))
    a = ap.parse_args()
    chrome = ww.find_chrome(a.chrome)
    if not chrome:
        print("::error::no Chrome found (--chrome, or $CHROME)")
        sys.exit(2)
    if not (a.site / "wasm" / "mediasession.wasm").exists():
        print(f"::error::no wasm/mediasession.wasm under {a.site}")
        sys.exit(2)
    a.out.mkdir(parents=True, exist_ok=True)
    (a.site / "media-session-check.html").write_text(PAGE)
    server = ww.serve(a.site)
    base = f"http://127.0.0.1:{server.server_address[1]}"
    profile = tempfile.mkdtemp(prefix="stipple-media-session-")
    proc = subprocess.Popen(
        [chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
         "--no-first-run", "--no-default-browser-check", "--mute-audio",
         "--force-device-scale-factor=1", "--window-size=460,640",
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
        dt = ww.DevTools(ww.WebSocket(ws))
        dt.call("Page.enable")
        dt.call("Runtime.enable")
        try:
            run(dt, base, c)
        except Exception as e:  # the page or the protocol failing fails the run
            c.check("the run", False, f"{type(e).__name__}: {e}")
        (a.out / "console.txt").write_text("\n".join(dt.console))
    finally:
        proc.kill()
        proc.wait()
        server.shutdown()
        shutil.rmtree(profile, ignore_errors=True)
    print(f"media session (web): {len(c.failed)} failed" + (f" ({', '.join(c.failed)})" if c.failed else ""))
    sys.exit(1 if c.failed else 0)


if __name__ == "__main__":
    main()

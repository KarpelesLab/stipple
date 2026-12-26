#!/usr/bin/env python3
"""Video::open_stream on the web: videostream's segments through Media
Source Extensions, in headless Chrome.

    python3 .github/scripts/video-stream-web.py SITE [--chrome PATH] [--out DIR]

SITE is the generated site (tools/site/build.py site) with the videostream
module (wasm/videostream.wasm). The script writes a page next to it that
starts the app through stipple.js, serves the site, opens the page in
headless Chrome (its sound muted) and, through the DevTools protocol, reads
the hidden <video> the app plays the stream in:

- its source is a Blob URL (a MediaSource's), and it has no error;
- what it holds (video.buffered) covers the start once the app has fed the
  init segments and the first media segments (H.264 and AAC: the
  SourceBuffers were made for the codecs named from the init segments, and
  took the segments at their timestampOffset);
- its duration is the stream's (30 s, set on the MediaSource);
- it plays (muted, as a page may by itself) past 1.5 s: across the clip's
  first discontinuity, fed as the video asked (stipple_video_buffered and
  the module's on_need);
- a seek to 12.3 s, where nothing was fed: the module is told, asks the
  app, the app feeds the segments there, and it plays on from there;
- no panic and no exception in the console.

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
<title>Video stream check</title>
<style>body { margin: 0 } canvas { width: 620px; height: 460px; display: block }</style>
<canvas id="app"></canvas>
<script type="module">
import { start } from "./stipple.js";
try {
  window.app = await start(document.getElementById("app"), "wasm/videostream.wasm",
    { font: "font.ttf", title: false, stateKey: false });
  window.ready = true;
} catch (e) {
  window.failed = String(e?.message ?? e);
}
</script>
"""

# The <video> the app plays in, as JSON.
STATE = """(() => {
  const v = document.querySelector("video");
  if (!v) return { video: false };
  const ranges = [];
  for (let i = 0; i < v.buffered.length; i++) ranges.push([v.buffered.start(i), v.buffered.end(i)]);
  return {
    video: true,
    src: v.src,
    time: v.currentTime,
    paused: v.paused,
    readyState: v.readyState,
    error: v.error ? v.error.code : null,
    duration: Number.isFinite(v.duration) ? v.duration : null,
    ranges,
  };
})()"""


class Checks:
    def __init__(self):
        self.failed = []

    def check(self, what, ok, detail=""):
        if ok:
            print(f"ok: {what}", flush=True)
        else:
            print(f"::error::video stream (web): {what}{': ' + detail if detail else ''}", flush=True)
            self.failed.append(what)


def holds(s, t):
    return any(a <= t + 0.05 and t < b for a, b in s.get("ranges", []))


def run(dt, base, c):
    dt.call("Page.navigate", url=f"{base}/video-stream-check.html")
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

    def until(what, pred, timeout=20.0):
        t0 = time.time()
        s = state()
        while not pred(s) and time.time() - t0 < timeout:
            time.sleep(0.2)
            s = state()
        c.check(what, pred(s), json.dumps(s))
        return s

    s = until("a <video> playing a MediaSource", lambda s: s["video"] and s["src"].startswith("blob:"))
    if not s["video"]:
        return
    until("the start fed", lambda s: holds(s, 0.5))
    s = until("the stream's duration", lambda s: s["duration"] is not None and abs(s["duration"] - 30) < 0.5)
    s = until("playing past 1.5 s (across a discontinuity)", lambda s: s["time"] >= 1.5)
    print(json.dumps(s, indent=2), flush=True)
    dt.eval("document.querySelector('video').currentTime = 12.3")
    s = until("on from a seek to 12.3 s, where nothing was fed", lambda s: s["time"] >= 13.0 and holds(s, 12.5))
    print(json.dumps(s, indent=2), flush=True)
    c.check("no media error", s.get("error") is None, repr(s.get("error")))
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
    if not (a.site / "wasm" / "videostream.wasm").exists():
        print(f"::error::no wasm/videostream.wasm under {a.site}")
        sys.exit(2)
    a.out.mkdir(parents=True, exist_ok=True)
    (a.site / "video-stream-check.html").write_text(PAGE)
    server = ww.serve(a.site)
    base = f"http://127.0.0.1:{server.server_address[1]}"
    profile = tempfile.mkdtemp(prefix="stipple-video-stream-")
    proc = subprocess.Popen(
        [chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
         "--no-first-run", "--no-default-browser-check", "--mute-audio",
         "--autoplay-policy=no-user-gesture-required",
         "--force-device-scale-factor=1", "--window-size=620,460",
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
    print(f"video stream (web): {len(c.failed)} failed" + (f" ({', '.join(c.failed)})" if c.failed else ""))
    sys.exit(1 if c.failed else 0)


if __name__ == "__main__":
    main()

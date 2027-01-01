#!/usr/bin/env python3
"""Run under dbus-run-session with X11. Check the real picker client against
a delayed portal, including its D-Bus types, parent and UI-thread callback.
"""
import re
import subprocess
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

ROOT = "/org/freedesktop/portal/desktop"
REQUEST = ROOT + "/request/stipple/1"


class Request(dbus.service.Object):
    @dbus.service.signal("org.freedesktop.portal.Request", signature="ua{sv}")
    def Response(self, code, results):
        pass


class Portal(dbus.service.Object):
    @dbus.service.method("org.freedesktop.portal.FileChooser",
                         in_signature="ssa{sv}", out_signature="o")
    def OpenFile(self, parent, title, options):
        self.calls.append((parent, title, options))
        GLib.timeout_add(300, self.answer)
        return REQUEST

    def answer(self):
        paths = ["file:///tmp/first%20clip.mp4", "file:///tmp/second.mkv"]
        request.Response(self.code, {"uris": dbus.Array(paths, signature="s")})
        return False


def check(code):
    portal.calls = []
    portal.code = code
    client = subprocess.Popen([sys.argv[1], "many", "--window"], stdout=subprocess.PIPE,
                              text=True)
    loop = GLib.MainLoop()

    def finished():
        if client.poll() is None:
            return True
        loop.quit()
        return False

    GLib.timeout_add(50, finished)
    timeout = GLib.timeout_add_seconds(20, loop.quit)
    loop.run()
    if client.poll() is None:
        client.kill()
        client.wait()
        raise RuntimeError("file dialog did not finish")
    GLib.source_remove(timeout)
    output = client.communicate()[0]
    print(output)
    assert client.returncode == 0
    [(parent, title, options)] = portal.calls
    assert re.fullmatch("x11:[0-9a-f]+", parent) and parent != "x11:0", parent
    assert title == "Choose videos" and options["multiple"]
    assert options["filters"].signature == "(sa(us))"
    assert options["filters"][0][1] == [(1, "video/*"), (0, "*.mkv")]
    assert output.index("picker returned") < output.index("timer fired") < output.index("selected")
    if code:
        assert "selected 0 files" in output and "PICKED:" not in output
    else:
        assert "selected 2 files\nPICKED: /tmp/first clip.mp4\nPICKED: /tmp/second.mkv" in output


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus=bus, do_not_queue=True)
request = Request(bus, REQUEST)
portal = Portal(bus, ROOT)
check(0)
check(1)

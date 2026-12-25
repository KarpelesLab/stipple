#!/usr/bin/env python3
"""A pointer and a keyboard on GNOME's Mutter or KDE's KWin, driven from stdin.

    python3 .github/scripts/wayland-desktop-input.py mutter|kwin < commands

Neither compositor offers the wlroots virtual pointer or keyboard that
wayland-pointer.py and wtype use under sway. Each has its own way in for a
remote desktop, which this takes, over the session bus ($DBUS_SESSION_BUS_ADDRESS):

- mutter: org.gnome.Mutter.RemoteDesktop. A session (CreateSession, Start)
  adds a virtual pointer and keyboard to the seat; its Notify* calls are the
  input: NotifyPointerAxisDiscrete (wheel notches), NotifyPointerAxis (a
  finger's pixels, flag 4, and the fingers lifting, flag 1),
  NotifyKeyboardKeycode. Moves are relative (absolute ones need a screen
  cast stream): the first is from the top-left corner, where a long move up
  and left leaves the pointer.
- kwin: org.kde.KWin.EIS.RemoteDesktop.connectToEIS gives a libei socket,
  through which libei (by ctypes) emulates KWin's pointer, absolute pointer
  and keyboard devices: ei_device_scroll_discrete (notches, 120 each),
  ei_device_scroll_delta and ei_device_scroll_stop. KWin passes no scroll
  source on to clients for these, so a finger scroll arrives as plain
  pixels.

The devices live until `quit` or the end of stdin; each line is a command:

    move X Y           the pointer to (X, Y) of the layout
    wheel v|h N        N wheel notches (positive down or right)
    scroll v|h PX      a finger scroll of PX pixels
    stop v|h           the fingers lifted
    press | release    the left button
    key NAME...        a chord: NAMEs pressed in order, released in reverse
                       (shift, ctrl, alt, tab, home, end, left, right, up,
                       down, return, escape, space, backspace, a-z, 0-9)
    down NAME | up NAME  a key held, or let go
    type TEXT          letters and digits, Shift held for capitals
    sleep MS           wait
    sync               the compositor has taken all so far
    quit               remove the devices (the seat loses them) and exit

"ok <command>" is printed once the compositor took it (Mutter answered the
call; KWin answered a libei ping sent after it). "ok input" once the devices
are up. Errors end the script with a message. Needs python3-gi (Gio), and
libei1 for KWin.
"""

import ctypes
import select
import sys
import time

from gi.repository import Gio, GLib

KEYS = {
    "escape": 1, "backspace": 14, "tab": 15, "return": 28, "ctrl": 29,
    "shift": 42, "alt": 56, "space": 57, "home": 102, "up": 103,
    "left": 105, "right": 106, "end": 107, "down": 108,
}
KEYS.update(zip("1234567890", range(2, 12)))
KEYS.update(zip("qwertyuiop", range(16, 26)))
KEYS.update(zip("asdfghjkl", range(30, 39)))
KEYS.update(zip("zxcvbnm", range(44, 51)))
BTN_LEFT = 0x110


class Mutter:
    BUS = "org.gnome.Mutter.RemoteDesktop"
    SESSION = "org.gnome.Mutter.RemoteDesktop.Session"

    def __init__(self):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        (self.session,) = self.call("/org/gnome/Mutter/RemoteDesktop", self.BUS, "CreateSession", None, "(o)")
        self.notify("Start")
        # Mutter adds each device on its first use: both now, so the seat
        # has them before the apps start (and the pointer is at the corner).
        self.at = None
        self.move(0.0, 0.0)
        self.key(KEYS["shift"], True)
        self.key(KEYS["shift"], False)

    def call(self, path, interface, method, args=None, reply=None):
        result = self.bus.call_sync(
            self.BUS, path, interface, method, args,
            GLib.VariantType(reply) if reply else None,
            Gio.DBusCallFlags.NONE, 5000, None)
        return result.unpack() if result is not None else ()

    def notify(self, method, signature=None, *args):
        return self.call(self.session, self.SESSION, method, GLib.Variant(signature, args) if signature else None)

    def move(self, x, y):
        if self.at is None:
            self.notify("NotifyPointerMotionRelative", "(dd)", -100000.0, -100000.0)
            self.at = (0.0, 0.0)
        self.notify("NotifyPointerMotionRelative", "(dd)", x - self.at[0], y - self.at[1])
        self.at = (x, y)

    def wheel(self, axis, n):
        self.notify("NotifyPointerAxisDiscrete", "(ui)", axis, n)

    def scroll(self, axis, px):
        dx, dy = (px, 0.0) if axis else (0.0, px)
        self.notify("NotifyPointerAxis", "(ddu)", dx, dy, 4)  # source_finger

    def stop(self, axis):
        self.notify("NotifyPointerAxis", "(ddu)", 0.0, 0.0, 4 | 1)  # finger, finish

    def button(self, press):
        self.notify("NotifyPointerButton", "(ib)", BTN_LEFT, press)

    def key(self, code, press):
        self.notify("NotifyKeyboardKeycode", "(ub)", code, press)

    def sync(self):
        pass  # each call above returned once Mutter took it

    def close(self):
        self.notify("Stop")


class KWin:
    # libei's enum ei_event_type and enum ei_device_capability.
    CONNECT, DISCONNECT, SEAT_ADDED, SEAT_REMOVED, DEVICE_ADDED, DEVICE_REMOVED, PAUSED, RESUMED = range(1, 9)
    PONG = 90
    CAP_POINTER, CAP_ABSOLUTE, CAP_KEYBOARD, CAP_SCROLL, CAP_BUTTON = 1, 2, 4, 16, 32

    def __init__(self):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        # Capabilities as the portal numbers them: 1 keyboard, 2 pointer.
        result, fds = self.bus.call_with_unix_fd_list_sync(
            "org.kde.KWin", "/org/kde/KWin/EIS/RemoteDesktop", "org.kde.KWin.EIS.RemoteDesktop",
            "connectToEIS", GLib.Variant("(i)", (3,)), GLib.VariantType("(hi)"),
            Gio.DBusCallFlags.NONE, 5000, None, None)
        index, self.cookie = result.unpack()
        fd = fds.get(index)
        self.lib = lib = ctypes.CDLL("libei.so.1")
        p, u32, b, d = ctypes.c_void_p, ctypes.c_uint32, ctypes.c_bool, ctypes.c_double
        for name, restype, argtypes in [
            ("ei_new_sender", p, [p]), ("ei_configure_name", None, [p, ctypes.c_char_p]),
            ("ei_setup_backend_fd", ctypes.c_int, [p, ctypes.c_int]), ("ei_get_fd", ctypes.c_int, [p]),
            ("ei_dispatch", None, [p]), ("ei_get_event", p, [p]), ("ei_event_unref", p, [p]),
            ("ei_event_get_type", ctypes.c_int, [p]), ("ei_event_get_seat", p, [p]),
            ("ei_event_get_device", p, [p]), ("ei_device_ref", p, [p]),
            ("ei_device_has_capability", b, [p, ctypes.c_int]), ("ei_device_get_name", ctypes.c_char_p, [p]),
            ("ei_device_start_emulating", None, [p, u32]), ("ei_device_stop_emulating", None, [p]),
            ("ei_device_frame", None, [p, ctypes.c_uint64]), ("ei_now", ctypes.c_uint64, [p]),
            ("ei_device_pointer_motion_absolute", None, [p, d, d]),
            ("ei_device_scroll_delta", None, [p, d, d]),
            ("ei_device_scroll_discrete", None, [p, ctypes.c_int32, ctypes.c_int32]),
            ("ei_device_scroll_stop", None, [p, b, b]),
            ("ei_device_button_button", None, [p, u32, b]),
            ("ei_device_keyboard_key", None, [p, u32, b]),
            ("ei_new_ping", p, [p]), ("ei_ping", None, [p]), ("ei_ping_unref", p, [p]),
            ("ei_event_pong_get_ping", p, [p]), ("ei_disconnect", None, [p]), ("ei_unref", p, [p]),
        ]:
            fn = getattr(lib, name)
            fn.restype, fn.argtypes = restype, argtypes
        lib.ei_seat_bind_capabilities.restype = None  # variadic, 0-terminated
        self.ei = lib.ei_new_sender(None)
        lib.ei_configure_name(self.ei, b"stipple-ci")
        if lib.ei_setup_backend_fd(self.ei, fd) != 0:
            raise RuntimeError("libei didn't take KWin's socket")
        self.pointer = self.keyboard = None
        self.resumed = set()
        self.sequence = 0
        deadline = time.monotonic() + 10
        while not (self.pointer and self.keyboard and {self.pointer, self.keyboard} <= self.resumed):
            if time.monotonic() > deadline:
                raise RuntimeError(f"KWin gave no pointer and keyboard to emulate (pointer {self.pointer}, "
                                   f"keyboard {self.keyboard}, resumed {len(self.resumed)})")
            self.dispatch()

    def dispatch(self, ping=None):
        """Reads what KWin sent; True once `ping` came back."""
        lib = self.lib
        select.select([lib.ei_get_fd(self.ei)], [], [], 0.5)
        lib.ei_dispatch(self.ei)
        ponged = False
        while True:
            event = lib.ei_get_event(self.ei)
            if not event:
                return ponged
            kind = lib.ei_event_get_type(event)
            if kind == self.DISCONNECT:
                raise RuntimeError("KWin disconnected the libei client")
            if kind == self.SEAT_ADDED:
                lib.ei_seat_bind_capabilities(
                    ctypes.c_void_p(lib.ei_event_get_seat(event)),
                    *(ctypes.c_int(c) for c in (self.CAP_POINTER, self.CAP_ABSOLUTE, self.CAP_KEYBOARD,
                                                self.CAP_SCROLL, self.CAP_BUTTON, 0)))
            elif kind == self.DEVICE_ADDED:
                device = lib.ei_event_get_device(event)
                name = lib.ei_device_get_name(device).decode(errors="replace")
                caps = [c for c in (self.CAP_POINTER, self.CAP_ABSOLUTE, self.CAP_KEYBOARD, self.CAP_SCROLL)
                        if lib.ei_device_has_capability(device, c)]
                print(f"device {name!r} capabilities {caps}", flush=True)
                if self.CAP_ABSOLUTE in caps and self.CAP_SCROLL in caps and not self.pointer:
                    self.pointer = lib.ei_device_ref(device)
                elif self.CAP_KEYBOARD in caps and not self.keyboard:
                    self.keyboard = lib.ei_device_ref(device)
            elif kind == self.RESUMED:
                device = lib.ei_event_get_device(event)
                if device in (self.pointer, self.keyboard):
                    self.sequence += 1
                    lib.ei_device_start_emulating(device, self.sequence)
                    self.resumed.add(device)
            elif kind == self.PAUSED:
                self.resumed.discard(lib.ei_event_get_device(event))
            elif kind == self.PONG and ping and lib.ei_event_pong_get_ping(event) == ping:
                ponged = True
            lib.ei_event_unref(event)

    def frame(self, device):
        self.lib.ei_device_frame(device, self.lib.ei_now(self.ei))

    def move(self, x, y):
        self.lib.ei_device_pointer_motion_absolute(self.pointer, x, y)
        self.frame(self.pointer)

    def wheel(self, axis, n):
        dx, dy = (120 * n, 0) if axis else (0, 120 * n)
        self.lib.ei_device_scroll_discrete(self.pointer, dx, dy)
        self.frame(self.pointer)

    def scroll(self, axis, px):
        dx, dy = (px, 0.0) if axis else (0.0, px)
        self.lib.ei_device_scroll_delta(self.pointer, dx, dy)
        self.frame(self.pointer)

    def stop(self, axis):
        self.lib.ei_device_scroll_stop(self.pointer, axis == 1, axis == 0)
        self.frame(self.pointer)

    def button(self, press):
        self.lib.ei_device_button_button(self.pointer, BTN_LEFT, press)
        self.frame(self.pointer)

    def key(self, code, press):
        self.lib.ei_device_keyboard_key(self.keyboard, code, press)
        self.frame(self.keyboard)

    def sync(self):
        ping = self.lib.ei_new_ping(self.ei)
        self.lib.ei_ping(ping)
        deadline = time.monotonic() + 5
        while not self.dispatch(ping):
            if time.monotonic() > deadline:
                raise RuntimeError("KWin didn't answer a libei ping")
        self.lib.ei_ping_unref(ping)

    def close(self):
        for device in (self.pointer, self.keyboard):
            if device in self.resumed:
                self.lib.ei_device_stop_emulating(device)
        self.lib.ei_disconnect(self.ei)
        self.bus.call_sync("org.kde.KWin", "/org/kde/KWin/EIS/RemoteDesktop", "org.kde.KWin.EIS.RemoteDesktop",
                           "disconnect", GLib.Variant("(i)", (self.cookie,)), None,
                           Gio.DBusCallFlags.NONE, 5000, None)


def main():
    backend = {"mutter": Mutter, "kwin": KWin}[sys.argv[1]]()
    print("ok input", flush=True)
    for line in sys.stdin:
        words = line.split()
        if not words:
            continue
        cmd, args = words[0], words[1:]
        axis = {"v": 0, "h": 1}.get(args[0] if args else "", 0)
        if cmd == "move":
            backend.move(float(args[0]), float(args[1]))
        elif cmd == "wheel":
            backend.wheel(axis, int(args[1]))
        elif cmd == "scroll":
            backend.scroll(axis, float(args[1]))
        elif cmd == "stop":
            backend.stop(axis)
        elif cmd in ("press", "release"):
            backend.button(cmd == "press")
        elif cmd == "key":
            codes = [KEYS[name.lower()] for name in args]
            for code in codes:
                backend.key(code, True)
            for code in reversed(codes):
                backend.key(code, False)
        elif cmd in ("down", "up"):
            backend.key(KEYS[args[0].lower()], cmd == "down")
        elif cmd == "type":
            for ch in " ".join(args):
                code = KEYS[ch.lower()]
                if ch.isupper():
                    backend.key(KEYS["shift"], True)
                backend.key(code, True)
                backend.key(code, False)
                if ch.isupper():
                    backend.key(KEYS["shift"], False)
        elif cmd == "sleep":
            time.sleep(float(args[0]) / 1000)
            continue
        elif cmd == "quit":
            break
        elif cmd != "sync":
            print(f"unknown command: {line.strip()}", flush=True)
            sys.exit(2)
        backend.sync()
        print(f"ok {line.strip()}", flush=True)
    backend.close()
    print("ok quit", flush=True)


if __name__ == "__main__":
    main()

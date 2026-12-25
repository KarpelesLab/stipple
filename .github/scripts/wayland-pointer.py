#!/usr/bin/env python3
"""A virtual pointer on a wlroots compositor (sway), driven from stdin.

    python3 .github/scripts/wayland-pointer.py WIDTH HEIGHT < commands

It connects to $WAYLAND_DISPLAY, binds zwlr_virtual_pointer_manager_v1 and
makes a pointer on the seat: the seat then has a pointer, which a headless
compositor (no input devices) otherwise lacks, so clients get a wl_pointer.
The pointer lives until `quit` or the end of stdin; each line is a command:

    move X Y           the pointer to (X, Y) of the WIDTH x HEIGHT layout
    wheel v|h N        N wheel notches (axis_discrete, 15 px each; positive
                       down or right), source wheel
    scroll v|h PX      a finger scroll of PX pixels (axis, source finger)
    stop v|h           the fingers lifted (axis_stop)
    press | release    the left button
    sleep MS           wait
    sync               a roundtrip: the compositor has handled all so far
    quit               destroy the pointer (the seat loses it) and exit

each followed by a frame. "ok <command>" is printed once it was sent, and
any protocol error ends the script with it. `quit` doesn't wait for the end
of stdin, which a FIFO only gives once every process holding its write end
closed it. Standard library only (the
Wayland wire protocol by hand: no fds are needed for a pointer).
"""

import os
import socket
import struct
import sys
import time

# zwlr_virtual_pointer_v1 requests.
MOTION_ABSOLUTE, BUTTON, AXIS, FRAME, AXIS_SOURCE, AXIS_STOP, AXIS_DISCRETE = 1, 2, 3, 4, 5, 6, 7
SOURCE_WHEEL, SOURCE_FINGER = 0, 1
BTN_LEFT = 0x110


def u32(v):
    return struct.pack("<I", v & 0xFFFFFFFF)


def i32(v):
    return struct.pack("<i", v)


def fixed(v):
    return struct.pack("<i", int(round(v * 256)))


def string(s):
    b = s.encode() + b"\0"
    return u32(len(b)) + b + b"\0" * (-len(b) % 4)


class Wayland:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ.get("WAYLAND_DISPLAY", "wayland-0"))
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.next_id = 2  # 1 is wl_display
        self.buf = b""
        self.globals = {}
        self.registry = None

    def new_id(self):
        self.next_id += 1
        return self.next_id - 1

    def send(self, obj, opcode, payload=b""):
        self.sock.sendall(u32(obj) + u32(((8 + len(payload)) << 16) | opcode) + payload)

    def events(self):
        """Yields (object, opcode, payload) as they come."""
        while True:
            while len(self.buf) >= 8:
                obj, word = struct.unpack("<II", self.buf[:8])
                size = word >> 16
                if len(self.buf) < size:
                    break
                payload, self.buf = self.buf[8:size], self.buf[size:]
                yield obj, word & 0xFFFF, payload
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError("the compositor closed the connection")
            self.buf += chunk

    def roundtrip(self):
        """wl_display.sync, reading events (globals, errors) until it's done."""
        callback = self.new_id()
        self.send(1, 0, u32(callback))
        for obj, opcode, payload in self.events():
            if obj == 1 and opcode == 0:  # wl_display.error: object, code, message
                oid, code, n = struct.unpack("<III", payload[:12])
                message = payload[12:12 + n - 1].decode(errors="replace")
                raise RuntimeError(f"protocol error on object {oid}, code {code}: {message}")
            if obj == self.registry and opcode == 0:  # global: name, interface, version
                name, n = struct.unpack("<II", payload[:8])
                interface = payload[8:8 + n - 1].decode()
                (version,) = struct.unpack("<I", payload[8 + n + (-n % 4):][:4])
                self.globals[interface] = (name, version)
            if obj == callback and opcode == 0:
                return

    def bind(self, interface, version):
        if interface not in self.globals:
            raise RuntimeError(f"the compositor has no {interface} (globals: {', '.join(sorted(self.globals))})")
        name, have = self.globals[interface]
        obj = self.new_id()
        self.send(self.registry, 0, u32(name) + string(interface) + u32(min(version, have)) + u32(obj))
        return obj


def main():
    width, height = int(sys.argv[1]), int(sys.argv[2])
    wl = Wayland()
    wl.registry = wl.new_id()
    wl.send(1, 1, u32(wl.registry))  # wl_display.get_registry
    wl.roundtrip()
    seat = wl.bind("wl_seat", 1)
    manager = wl.bind("zwlr_virtual_pointer_manager_v1", 1)
    pointer = wl.new_id()
    wl.send(manager, 0, u32(seat) + u32(pointer))  # create_virtual_pointer
    wl.roundtrip()
    print("ok virtual pointer", flush=True)
    t0 = time.monotonic()
    now = lambda: int((time.monotonic() - t0) * 1000)  # noqa: E731
    at = (width // 2, height // 2)

    for line in sys.stdin:
        words = line.split()
        if not words:
            continue
        cmd, args = words[0], words[1:]
        axis = {"v": 0, "h": 1}.get(args[0] if args else "", 0)
        if cmd == "move":
            at = (int(float(args[0])), int(float(args[1])))
            wl.send(pointer, MOTION_ABSOLUTE, u32(now()) + u32(at[0]) + u32(at[1]) + u32(width) + u32(height))
        elif cmd == "wheel":
            n = int(args[1])
            wl.send(pointer, AXIS_DISCRETE, u32(now()) + u32(axis) + fixed(15.0 * n) + i32(n))
            wl.send(pointer, AXIS_SOURCE, u32(SOURCE_WHEEL))
        elif cmd == "scroll":
            wl.send(pointer, AXIS, u32(now()) + u32(axis) + fixed(float(args[1])))
            wl.send(pointer, AXIS_SOURCE, u32(SOURCE_FINGER))
        elif cmd == "stop":
            wl.send(pointer, AXIS_STOP, u32(now()) + u32(axis))
            wl.send(pointer, AXIS_SOURCE, u32(SOURCE_FINGER))
        elif cmd in ("press", "release"):
            wl.send(pointer, BUTTON, u32(now()) + u32(BTN_LEFT) + u32(1 if cmd == "press" else 0))
        elif cmd == "sleep":
            time.sleep(float(args[0]) / 1000)
            continue
        elif cmd == "sync":
            wl.roundtrip()
            print("ok sync", flush=True)
            continue
        elif cmd == "quit":
            break
        else:
            print(f"unknown command: {line.strip()}", flush=True)
            sys.exit(2)
        wl.send(pointer, FRAME)
        wl.roundtrip()
        print(f"ok {line.strip()}", flush=True)
    wl.send(pointer, 8)  # destroy
    wl.roundtrip()
    print("ok quit", flush=True)


if __name__ == "__main__":
    main()

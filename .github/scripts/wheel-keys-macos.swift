// Test tooling for the wheel and modified keys on macOS (CI only: it posts
// real input to the desktop).
//
//   swiftc -O -o wheel-keys-macos .github/scripts/wheel-keys-macos.swift
//   ./wheel-keys-macos trusted                whether this process may post events
//   ./wheel-keys-macos window PID W H         the content area of PID's window,
//                                             W x H points: "x y w h", top-left origin
//   ./wheel-keys-macos front PID              bring PID's app forward (activate,
//                                             then a click on its window's title bar)
//   ./wheel-keys-macos frontmost              the frontmost app and the windows
//                                             in front (when a key went missing)
//   ./wheel-keys-macos move X Y               the pointer to (X, Y)
//   ./wheel-keys-macos click X Y [right] [MODS]  a click there (MODS: shift+cmd…)
//   ./wheel-keys-macos drag X0 Y0 X1 Y1       a left-button drag, in steps
//   ./wheel-keys-macos wheel line|pixel DY [DX] [began|changed|ended]
//                                             a scroll at the pointer: a wheel's
//                                             lines or a trackpad's pixels (with
//                                             its gesture phase); positive DY is
//                                             up, positive DX left (CGEvent's)
//   ./wheel-keys-macos keys KEY...            key presses: a, A (Shift held), tab,
//                                             left, end, ctrl / shift / cmd / alt
//                                             alone, or MODS+KEY (cmd+a,
//                                             shift+left); "+200" waits 200 ms
//   ./wheel-keys-macos ae A.png B.png W [w h x y]
//                                             the pixels that differ (as
//                                             `compare -metric AE`), in a crop in
//                                             points of an image W points wide
//
// Modifiers are posted as a keyboard does: the modifier key's flagsChanged
// (with its device-dependent left-hand bit), the key with the flags held,
// the modifier's release.
import AppKit
import ApplicationServices
import CoreGraphics
import Foundation
import ImageIO

let source = CGEventSource(stateID: .hidSystemState)

func post(_ event: CGEvent?, wait: UInt32 = 25_000) {
  guard let event else {
    print("wheel-keys-macos: no event")
    exit(1)
  }
  event.post(tap: .cghidEventTap)
  usleep(wait)
}

func pointer() -> CGPoint { CGEvent(source: nil)?.location ?? .zero }

// Each modifier: its key (the left one), its flag and its device bit.
let modifiers: [String: (CGKeyCode, UInt64)] = [
  "ctrl": (59, CGEventFlags.maskControl.rawValue | 0x0001),
  "shift": (56, CGEventFlags.maskShift.rawValue | 0x0002),
  "cmd": (55, CGEventFlags.maskCommand.rawValue | 0x0008),
  "alt": (58, CGEventFlags.maskAlternate.rawValue | 0x0020),
]

let keycodes: [String: CGKeyCode] = [
  "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
  "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "o": 31, "u": 32,
  "i": 34, "p": 35, "l": 37, "j": 38, "k": 40, "n": 45, "m": 46,
  "return": 36, "tab": 48, "space": 49, "delete": 51, "escape": 53,
  "home": 115, "end": 119, "left": 123, "right": 124, "down": 125, "up": 126,
]

func flags(_ mods: [String]) -> CGEventFlags {
  CGEventFlags(rawValue: mods.reduce(UInt64(0)) { $0 | (modifiers[$1]?.1 ?? 0) })
}

func modifierKey(_ name: String, down: Bool, held: [String]) {
  let (code, _) = modifiers[name]!
  let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
  event?.type = .flagsChanged
  event?.flags = flags(held)
  post(event, wait: 40_000)
}

// "cmd+a", "shift+left", "A" (Shift held), "ctrl" (the key alone), "+200".
func press(_ spec: String) {
  if spec.hasPrefix("+"), let ms = UInt32(spec.dropFirst()) {
    usleep(ms * 1000)
    return
  }
  var parts = spec.split(separator: "+").map(String.init)
  var key = parts.removeLast()
  var mods = parts
  if modifiers[key] != nil && mods.isEmpty {
    modifierKey(key, down: true, held: [key])
    modifierKey(key, down: false, held: [])
    usleep(100_000)
    return
  }
  if key.count == 1, key.uppercased() == key, key.lowercased() != key {
    mods.append("shift")
    key = key.lowercased()
  }
  guard let code = keycodes[key], mods.allSatisfy({ modifiers[$0] != nil }) else {
    print("wheel-keys-macos: unknown key \(spec)")
    exit(1)
  }
  var held: [String] = []
  for m in mods {
    held.append(m)
    modifierKey(m, down: true, held: held)
  }
  for down in [true, false] {
    let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down)
    event?.flags = flags(held)
    post(event, wait: 40_000)
  }
  for m in mods.reversed() {
    held.removeAll { $0 == m }
    modifierKey(m, down: false, held: held)
  }
  usleep(120_000)
}

func click(_ at: CGPoint, right: Bool, mods: [String]) {
  for m in mods { modifierKey(m, down: true, held: mods) }
  let (down, up, button): (CGEventType, CGEventType, CGMouseButton) =
    right ? (.rightMouseDown, .rightMouseUp, .right) : (.leftMouseDown, .leftMouseUp, .left)
  for type in [CGEventType.mouseMoved, down, up] {
    let event = CGEvent(
      mouseEventSource: source, mouseType: type, mouseCursorPosition: at,
      mouseButton: type == .mouseMoved ? .left : button)
    event?.flags = flags(mods)
    post(event, wait: 60_000)
  }
  for m in mods.reversed() { modifierKey(m, down: false, held: []) }
  usleep(150_000)
}

struct WindowInfo { let bounds: CGRect; let layer: Int }

func windows(of pid: pid_t) -> [WindowInfo] {
  guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]]
  else { return [] }
  return list.compactMap { w in
    guard (w[kCGWindowOwnerPID as String] as? Int).map(pid_t.init) == pid,
      let b = w[kCGWindowBounds as String] as? [String: Any],
      let rect = CGRect(dictionaryRepresentation: b as CFDictionary)
    else { return nil }
    return WindowInfo(bounds: rect, layer: w[kCGWindowLayer as String] as? Int ?? -1)
  }
}

// The app's normal window whose content is W x H: its frame's bottom part
// (the title bar is above the content).
func content(of pid: pid_t, _ w: Double, _ h: Double) -> CGRect? {
  let normal = windows(of: pid).filter { $0.layer == 0 && $0.bounds.width >= w - 1 }
  guard let frame = normal.min(by: { abs($0.bounds.width - w) < abs($1.bounds.width - w) })?.bounds
  else { return nil }
  return CGRect(x: frame.minX, y: frame.maxY - h, width: w, height: h)
}

func rgba(_ path: String) -> (Int, Int, [UInt8])? {
  guard let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
    let image = CGImageSourceCreateImageAtIndex(src, 0, nil)
  else { return nil }
  let (w, h) = (image.width, image.height)
  var data = [UInt8](repeating: 0, count: w * h * 4)
  let drawn = data.withUnsafeMutableBytes { buf -> Bool in
    guard let ctx = CGContext(
      data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
      space: CGColorSpaceCreateDeviceRGB(),
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return false }
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
    return true
  }
  return drawn ? (w, h, data) : nil
}

let args = Array(CommandLine.arguments.dropFirst())
func num(_ i: Int) -> Double {
  guard i < args.count, let v = Double(args[i]) else {
    print("wheel-keys-macos: argument \(i + 1) isn't a number: \(args)")
    exit(2)
  }
  return v
}

switch args.first {
case "trusted":
  print("wheel-keys-macos: AXIsProcessTrusted=\(AXIsProcessTrusted())")
case "window":
  guard let pid = pid_t(args[1]), let r = content(of: pid, num(2), num(3)) else {
    print("wheel-keys-macos: no window of \(args.dropFirst().first ?? "?") on screen")
    exit(1)
  }
  print("\(Int(r.minX)) \(Int(r.minY)) \(Int(r.width)) \(Int(r.height))")
case "front":
  guard let pid = pid_t(args[1]) else { exit(2) }
  NSRunningApplication(processIdentifier: pid)?.activate(options: [.activateAllWindows])
  usleep(300_000)
  if let frame = windows(of: pid).first(where: { $0.layer == 0 })?.bounds {
    click(CGPoint(x: frame.midX, y: frame.minY + 10), right: false, mods: [])
  }
  usleep(300_000)
  let front = NSWorkspace.shared.frontmostApplication
  print("wheel-keys-macos: frontmost \(front?.localizedName ?? "?") (pid \(front?.processIdentifier ?? 0))")
case "frontmost":
  let front = NSWorkspace.shared.frontmostApplication
  print("wheel-keys-macos: frontmost \(front?.localizedName ?? "?") (pid \(front?.processIdentifier ?? 0))")
  let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
  for w in list.prefix(8) {
    let owner = w[kCGWindowOwnerName as String] as? String ?? "?"
    let layer = w[kCGWindowLayer as String] as? Int ?? -1
    let name = w[kCGWindowName as String] as? String ?? ""
    print("wheel-keys-macos: window \(owner) layer \(layer) \(name)")
  }
case "move":
  post(CGEvent(
    mouseEventSource: source, mouseType: .mouseMoved,
    mouseCursorPosition: CGPoint(x: num(1), y: num(2)), mouseButton: .left), wait: 100_000)
case "click":
  let rest = args.dropFirst(3)
  let mods = rest.first(where: { $0 != "right" }).map { $0.split(separator: "+").map(String.init) } ?? []
  click(CGPoint(x: num(1), y: num(2)), right: rest.contains("right"), mods: mods)
case "drag":
  let (x0, y0, x1, y1) = (num(1), num(2), num(3), num(4))
  let at = { (t: Double) in CGPoint(x: x0 + (x1 - x0) * t, y: y0 + (y1 - y0) * t) }
  post(CGEvent(mouseEventSource: source, mouseType: .mouseMoved, mouseCursorPosition: at(0), mouseButton: .left))
  post(CGEvent(mouseEventSource: source, mouseType: .leftMouseDown, mouseCursorPosition: at(0), mouseButton: .left), wait: 150_000)
  for i in 1...6 {
    post(CGEvent(
      mouseEventSource: source, mouseType: .leftMouseDragged,
      mouseCursorPosition: at(Double(i) / 6), mouseButton: .left), wait: 50_000)
  }
  post(CGEvent(mouseEventSource: source, mouseType: .leftMouseUp, mouseCursorPosition: at(1), mouseButton: .left), wait: 150_000)
case "wheel":
  let units: CGScrollEventUnit = args[1] == "pixel" ? .pixel : .line
  let dy = Int32(num(2))
  let dx = args.count > 3 && Double(args[3]) != nil ? Int32(num(3)) : 0
  let phase = args.last.flatMap { ["began": Int64(1), "changed": 2, "ended": 4][$0] }
  let event = CGEvent(
    scrollWheelEvent2Source: source, units: units, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)
  event?.location = pointer()
  if let phase { event?.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase) }
  post(event, wait: 80_000)
case "keys":
  for spec in args.dropFirst() { press(spec) }
case "ae":
  guard let (aw, ah, a) = rgba(args[1]), let (bw, bh, b) = rgba(args[2]) else {
    print("wheel-keys-macos: can't read \(args[1]) or \(args[2])")
    exit(1)
  }
  let scale = Double(aw) / num(3)
  var (x, y, w, h) = (0, 0, min(aw, bw), min(ah, bh))
  if args.count >= 8 {
    (w, h, x, y) = (Int(num(4) * scale), Int(num(5) * scale), Int(num(6) * scale), Int(num(7) * scale))
  }
  var n = 0
  for j in y..<min(y + h, ah, bh) {
    for i in x..<min(x + w, aw, bw) {
      let o = (j * aw + i) * 4, p = (j * bw + i) * 4
      if a[o] != b[p] || a[o + 1] != b[p + 1] || a[o + 2] != b[p + 2] { n += 1 }
    }
  }
  print(n)
default:
  print("wheel-keys-macos: see the comment at the top for the commands")
  exit(2)
}

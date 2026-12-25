// Drive macOS's own open and save panels (NSOpenPanel / NSSavePanel, and
// the open panel choosing a folder) from outside the app, for CI, as a user
// would: through the AX API and the keyboard. The panels may run out of
// process (the open and save panel service), so the panel is looked for
// among the app's windows and the service's; its elements are read the
// same way either way.
//
//   filedialog-macos trusted               whether this process may use the AX API
//   filedialog-macos <pid> open <file>     go to <file> (Cmd+Shift+G), press Open
//   filedialog-macos <pid> save <file>     go to <file>'s folder, name it, press Save
//   filedialog-macos <pid> folder <dir>    go to <dir> (Cmd+Shift+G), press Open
//   filedialog-macos <pid> cancel          press Cancel
//
// "Go to" empties the Go To sheet's field through AX, types the path into
// it (CGEvents, as typed keys, so the sheet's completion follows) and
// presses Return; the save panel's name field is filled the same way (set
// through AXValue if typing doesn't take); the buttons are pressed with
// AXPress. Every step logs what it found, and the panel's tree is dumped
// when a step fails. With SHOT_PREFIX set it takes screenshots
// (screencapture) at each stage.
//
// Exit status: 0 when the button was pressed and the panel went away, 2 on
// bad arguments, 3 when the AX API is refused (no accessibility
// permission), 4 when no panel showed, 5 when the path couldn't be entered,
// 6 when the button couldn't be pressed or the panel stayed.
import AppKit
import ApplicationServices
import Foundation

setvbuf(stdout, nil, _IOLBF, 0)

func log(_ s: String) { print("filedialog-macos: \(s)") }

let args = Array(CommandLine.arguments.dropFirst())
if args.first == "trusted" {
    let trusted = AXIsProcessTrusted()
    log("trusted=\(trusted)")
    exit(trusted ? 0 : 1)
}
guard args.count >= 2, let pid = pid_t(args[0]),
      ["open", "save", "folder", "cancel"].contains(args[1]),
      args[1] == "cancel" || args.count >= 3 else {
    print("usage: filedialog-macos trusted | <pid> open <file> | <pid> save <file> | "
        + "<pid> folder <dir> | <pid> cancel")
    exit(2)
}
let action = args[1]
let target = args.count >= 3 ? args[2] : ""
log("trusted=\(AXIsProcessTrusted()) action=\(action) target=\(target) "
    + "frontmost=\(NSWorkspace.shared.frontmostApplication?.localizedName ?? "?")")

// ---- AX helpers -----------------------------------------------------------

func copy(_ e: AXUIElement, _ name: String) -> (AXError, CFTypeRef?) {
    var v: CFTypeRef?
    let err = AXUIElementCopyAttributeValue(e, name as CFString, &v)
    return (err, v)
}

func string(_ e: AXUIElement, _ name: String) -> String? {
    let (err, v) = copy(e, name)
    guard err == .success, let v else { return nil }
    if let s = v as? String { return s }
    if let n = v as? NSNumber { return n.stringValue }
    return nil
}

func element(_ e: AXUIElement, _ name: String) -> AXUIElement? {
    let (err, v) = copy(e, name)
    guard err == .success, let v, CFGetTypeID(v) == AXUIElementGetTypeID() else { return nil }
    return (v as! AXUIElement)
}

func elements(_ e: AXUIElement, _ name: String) -> [AXUIElement] {
    let (err, v) = copy(e, name)
    guard err == .success, let list = v as? [AXUIElement] else { return [] }
    return list
}

func children(_ e: AXUIElement) -> [AXUIElement] { elements(e, kAXChildrenAttribute) }
func role(_ e: AXUIElement) -> String { string(e, kAXRoleAttribute) ?? "?" }
func enabled(_ e: AXUIElement) -> Bool { string(e, kAXEnabledAttribute) != "0" }
func ownerPid(_ e: AXUIElement) -> pid_t {
    var p: pid_t = 0
    AXUIElementGetPid(e, &p)
    return p
}

func describe(_ e: AXUIElement) -> String {
    var parts = [role(e)]
    for (key, name) in [("subrole", kAXSubroleAttribute), ("id", kAXIdentifierAttribute),
                        ("title", kAXTitleAttribute), ("desc", kAXDescriptionAttribute),
                        ("value", kAXValueAttribute), ("enabled", kAXEnabledAttribute),
                        ("focused", kAXFocusedAttribute)] {
        if let s = string(e, name), !s.isEmpty { parts.append("\(key)=\"\(s)\"") }
    }
    parts.append("pid=\(ownerPid(e))")
    return parts.joined(separator: " ")
}

/// Every element under `root` (itself first), breadth first, at most
/// `limit` of them and `depth` levels down: a file browser can hold many.
func all(_ root: AXUIElement, depth: Int = 14, limit: Int = 4000) -> [(Int, AXUIElement)] {
    var out: [(Int, AXUIElement)] = []
    var queue: [(Int, AXUIElement)] = [(0, root)]
    var i = 0
    while i < queue.count, out.count < limit {
        let (d, e) = queue[i]
        i += 1
        out.append((d, e))
        if d < depth {
            for c in children(e) { queue.append((d + 1, c)) }
        }
    }
    return out
}

func dump(_ root: AXUIElement, _ why: String) {
    log("tree (\(why)):")
    for (d, e) in all(root, depth: 10, limit: 600) {
        print("filedialog-macos:   \(String(repeating: "  ", count: d))\(describe(e))")
    }
}

func press(_ e: AXUIElement, _ what: String) -> Bool {
    let err = AXUIElementPerformAction(e, kAXPressAction as CFString)
    log("AXPress \(what) (\(describe(e))) -> AXError \(err.rawValue)")
    return err == .success
}

func set(_ e: AXUIElement, _ name: String, _ value: CFTypeRef) -> AXError {
    AXUIElementSetAttributeValue(e, name as CFString, value)
}

/// Wait `seconds`, running the run loop meanwhile (NSWorkspace's notices
/// come through it). A run loop with nothing to run returns at once, so the
/// rest is slept.
func pause(_ seconds: Double) {
    let end = Date().addingTimeInterval(seconds)
    while true {
        let left = end.timeIntervalSinceNow
        if left <= 0 { return }
        if CFRunLoopRunInMode(CFRunLoopMode.defaultMode, left, false) == .finished {
            usleep(useconds_t(left * 1_000_000))
            return
        }
    }
}

var shots = 0
func shot(_ stage: String) {
    guard let prefix = ProcessInfo.processInfo.environment["SHOT_PREFIX"] else { return }
    shots += 1
    let path = "\(prefix)-\(shots)-\(stage).png"
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    p.arguments = ["-x", path]
    do {
        try p.run()
        p.waitUntilExit()
        log("screenshot \(path)")
    } catch {
        log("screenshot failed: \(error)")
    }
}

// ---- keys -----------------------------------------------------------------

let source = CGEventSource(stateID: .hidSystemState)

func post(_ code: CGKeyCode, down: Bool, flags: CGEventFlags) {
    guard let ev = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down) else {
        log("no event for key \(code)")
        return
    }
    ev.flags = flags
    ev.post(tap: .cghidEventTap)
    usleep(25_000)
}

/// A key press, with Command and Shift held down around it as a person's
/// fingers would (their own key events, and the flags on every event).
func key(_ code: CGKeyCode, command: Bool = false, shift: Bool = false) {
    var flags: CGEventFlags = []
    if command {
        flags.insert(.maskCommand)
        post(55, down: true, flags: flags)
    }
    if shift {
        flags.insert(.maskShift)
        post(56, down: true, flags: flags)
    }
    post(code, down: true, flags: flags)
    post(code, down: false, flags: flags)
    if shift {
        flags.remove(.maskShift)
        post(56, down: false, flags: flags)
    }
    if command { post(55, down: false, flags: []) }
    usleep(150_000)
}

/// Type `text` as unicode key events, one character at a time.
func type(_ text: String) {
    for unit in text.utf16 {
        var u = unit
        for down in [true, false] {
            guard let ev = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else {
                continue
            }
            ev.flags = []
            ev.keyboardSetUnicodeString(stringLength: 1, unicodeString: &u)
            ev.post(tap: .cghidEventTap)
            usleep(6_000)
        }
        usleep(14_000)
    }
    usleep(300_000)
}

let keyG: CGKeyCode = 5
let keyReturn: CGKeyCode = 36
let keyEscape: CGKeyCode = 53

// ---- the panel --------------------------------------------------------------

let app = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(app, 5)
let systemWide = AXUIElementCreateSystemWide()

/// The open and save panel service's processes (where the panel runs out of
/// process).
func servicePids() -> [pid_t] {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
    p.arguments = ["-f", "openAndSavePanelService"]
    let pipe = Pipe()
    p.standardOutput = pipe
    do { try p.run() } catch { return [] }
    p.waitUntilExit()
    let text = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    return text.split(separator: "\n").compactMap { pid_t($0.trimmingCharacters(in: .whitespaces)) }
}

func windows(of owner: AXUIElement) -> [AXUIElement] {
    var out = elements(owner, kAXWindowsAttribute)
    for name in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
        if let w = element(owner, name), !out.contains(where: { CFEqual($0, w) }) { out.append(w) }
    }
    for c in children(owner) where role(c) == "AXWindow" && !out.contains(where: { CFEqual($0, c) }) {
        out.append(c)
    }
    return out
}

/// Buttons under `root` by title.
func buttons(_ root: AXUIElement) -> [String: AXUIElement] {
    var out: [String: AXUIElement] = [:]
    for (_, e) in all(root) where role(e) == "AXButton" {
        if let t = string(e, kAXTitleAttribute) ?? string(e, kAXDescriptionAttribute), out[t] == nil {
            out[t] = e
        }
    }
    return out
}

/// Whether `w` is a file panel: it has a Cancel button, and an Open or Save one.
func isPanel(_ w: AXUIElement) -> Bool {
    if element(w, kAXCancelButtonAttribute) != nil, element(w, kAXDefaultButtonAttribute) != nil {
        return true
    }
    let b = buttons(w)
    return b["Cancel"] != nil && ["Open", "Save", "Choose", "Select"].contains { b[$0] != nil }
}

var panelOwner = "app"
func findPanel() -> AXUIElement? {
    var owners: [(String, AXUIElement)] = [("app \(pid)", app)]
    for s in servicePids() {
        let e = AXUIElementCreateApplication(s)
        AXUIElementSetMessagingTimeout(e, 5)
        owners.append(("panel service \(s)", e))
    }
    for (name, owner) in owners {
        for w in windows(of: owner) where isPanel(w) {
            panelOwner = name
            return w
        }
    }
    return nil
}

func gone(_ e: AXUIElement) -> Bool {
    let (err, _) = copy(e, kAXRoleAttribute)
    return err == .invalidUIElement || err == .cannotComplete
}

/// Whether the panel has closed: its element is gone, or no window shows it.
func closed(_ panel: AXUIElement) -> Bool {
    gone(panel) || !windows(of: app).contains(where: { CFEqual($0, panel) }) && findPanel() == nil
}

func defaultButton(_ panel: AXUIElement) -> AXUIElement? {
    if let b = element(panel, kAXDefaultButtonAttribute) { return b }
    let b = buttons(panel)
    return b["Open"] ?? b["Save"] ?? b["Choose"] ?? b["Select"]
}

func cancelButton(_ panel: AXUIElement) -> AXUIElement? {
    element(panel, kAXCancelButtonAttribute) ?? buttons(panel)["Cancel"]
}

func focused() -> AXUIElement? {
    element(systemWide, kAXFocusedUIElementAttribute) ?? element(app, kAXFocusedUIElementAttribute)
}

/// A field text is typed into (a search field too).
func isTextLike(_ e: AXUIElement) -> Bool {
    ["AXTextField", "AXComboBox", "AXTextArea"].contains(role(e))
}

/// A text field that isn't a search field.
func isTextField(_ e: AXUIElement) -> Bool {
    isTextLike(e) && string(e, kAXSubroleAttribute) != "AXSearchField"
}

/// Type `text` into `field` as key events, after emptying it through AX
/// (and selecting what's left, if emptying didn't take: with no Edit menu
/// in the app, Cmd+A needn't select anything). Returns what the field reads.
func enter(_ field: AXUIElement, _ text: String) -> String {
    let focus = set(field, kAXFocusedAttribute, kCFBooleanTrue)
    let empty = set(field, kAXValueAttribute, "" as CFString)
    pause(0.2)
    let left = (string(field, kAXValueAttribute) ?? "").utf16.count
    var select = AXError.success
    if left > 0 {
        var r = CFRange(location: 0, length: left)
        if let v = AXValueCreate(.cfRange, &r) { select = set(field, kAXSelectedTextRangeAttribute, v) }
    }
    log("enter: AXFocused -> AXError \(focus.rawValue), emptied -> AXError \(empty.rawValue), "
        + "\(left) characters left, selected -> AXError \(select.rawValue)")
    type(text)
    return string(field, kAXValueAttribute) ?? ""
}

/// The sheet on the panel (the Go To sheet), if one is up.
func sheet(_ panel: AXUIElement) -> AXUIElement? {
    all(panel, depth: 4, limit: 400).first { role($0.1) == "AXSheet" }?.1
}

func bringForward(_ panel: AXUIElement) {
    let e1 = set(app, kAXFrontmostAttribute, kCFBooleanTrue)
    let e2 = AXUIElementPerformAction(panel, kAXRaiseAction as CFString)
    let e3 = set(panel, kAXMainAttribute, kCFBooleanTrue)
    NSRunningApplication(processIdentifier: pid)?.activate(options: [.activateAllWindows])
    pause(0.7)
    let front = NSWorkspace.shared.frontmostApplication
    log("forward: AXFrontmost -> \(e1.rawValue), AXRaise -> \(e2.rawValue), AXMain -> \(e3.rawValue); "
        + "frontmost now \(front?.processIdentifier ?? -1) \(front?.localizedName ?? "?")")
    if let f = focused() { log("focused: \(describe(f))") }
}

/// Go to `path` through the Go To sheet (Cmd+Shift+G): type it, Return.
func goTo(_ panel: AXUIElement, _ path: String, avoid: AXUIElement?) -> Bool {
    for attempt in 1...2 {
        bringForward(panel)
        let before = focused()
        key(keyG, command: true, shift: true)
        var field: AXUIElement?
        for _ in 0..<25 {
            pause(0.2)
            if let s = sheet(panel),
               let f = all(s, depth: 8, limit: 400).first(where: { isTextLike($0.1) })?.1 {
                log("go to: sheet \(describe(s))")
                field = f
                break
            }
            // No sheet to be seen: the text field that took the focus.
            if let f = focused(), isTextLike(f),
               !([before, avoid].contains { $0.map { CFEqual($0, f) } ?? false }) {
                field = f
                break
            }
        }
        guard let field else {
            log("go to: no Go To field after Cmd+Shift+G (attempt \(attempt))")
            continue
        }
        log("go to: field \(describe(field))")
        shot("goto-sheet")
        // The sheet may start with the last path.
        var now = enter(field, path)
        log("go to: typed, the field reads \"\(now)\"")
        if !now.hasPrefix(path) {
            let err = set(field, kAXValueAttribute, path as CFString)
            pause(0.5)
            now = string(field, kAXValueAttribute) ?? ""
            log("go to: set AXValue -> AXError \(err.rawValue), the field reads \"\(now)\"")
        }
        shot("goto-typed")
        // The sheet (or its field, when no sheet was found) goes once it has
        // gone there. A first Return may only pick the completion.
        func up() -> Bool {
            sheet(panel) != nil || !gone(field) && string(field, kAXFocusedAttribute) == "1"
        }
        for press in 1...2 {
            key(keyReturn)
            for _ in 0..<25 {
                if !up() { break }
                pause(0.2)
            }
            if !up() { break }
            log("go to: the Go To field is still up after Return \(press)")
        }
        pause(1.0)
        if up() {
            dump(panel, "the Go To field still up")
            key(keyEscape)
            return false
        }
        log("go to: done")
        return true
    }
    return false
}

/// The save panel's name field ("Save As:").
func nameField(_ panel: AXUIElement) -> AXUIElement? {
    let fields = all(panel).map { $0.1 }.filter(isTextField)
    for f in fields { log("text field: \(describe(f))") }
    let named = fields.first { f in
        let words = [kAXIdentifierAttribute, kAXDescriptionAttribute, kAXTitleAttribute]
            .compactMap { string(f, $0)?.lowercased() }
        return words.contains { $0.contains("save as") || $0.contains("saveas") || $0.contains("name") }
    }
    return named ?? fields.first { string($0, kAXValueAttribute) == "Untitled" }
        ?? fields.first { string($0, kAXFocusedAttribute) == "1" } ?? fields.first
}

// ---- the run ----------------------------------------------------------------

if !AXIsProcessTrusted() {
    // Reading may still be allowed (the responsible process's grant); a
    // refusal shows up as kAXErrorAPIDisabled below.
    log("not trusted by AXIsProcessTrusted; trying anyway")
}
var panel: AXUIElement?
for i in 0..<60 {
    let (err, _) = copy(app, kAXWindowsAttribute)
    if err == .apiDisabled {
        log("AX API refused (kAXErrorAPIDisabled): no accessibility permission")
        exit(3)
    }
    if let p = findPanel() {
        panel = p
        break
    }
    if i % 10 == 9 { log("no panel yet (\(i / 2 + 1) s; the app's windows: AXError \(err.rawValue))") }
    pause(0.5)
}
guard let panel else {
    log("no open or save panel within 30 s")
    for w in windows(of: app) { dump(w, "an app window") }
    shot("no-panel")
    exit(4)
}
log("panel of the \(panelOwner): \(describe(panel)); panel services: \(servicePids())")
pause(0.8)
shot("panel")
dump(panel, "the panel as it opened")

switch action {
case "cancel":
    bringForward(panel)
    if !(cancelButton(panel).map { press($0, "Cancel") } ?? false) {
        log("no Cancel to press: Escape")
        key(keyEscape)
    }
case "open":
    guard goTo(panel, target, avoid: nil) else {
        log("couldn't go to \(target)")
        shot("goto-failed")
        exit(5)
    }
    shot("went-to")
    if closed(panel) {
        // Going to a file may choose it straight away.
        log("the panel closed on going to the file")
        exit(0)
    }
    guard var open = defaultButton(panel) else {
        dump(panel, "no Open button")
        exit(6)
    }
    if !enabled(open) {
        // Not selected by going there: select it by typing its name in the list.
        log("Open is disabled; typing the file's name to select it")
        type((target as NSString).lastPathComponent)
        pause(1.0)
        open = defaultButton(panel) ?? open
    }
    log("Open: \(describe(open))")
    guard press(open, "Open") else {
        dump(panel, "Open didn't press")
        exit(6)
    }
case "folder":
    // In the folder, with nothing selected, Open chooses the folder itself
    // (the panel can choose folders and not files).
    guard goTo(panel, target, avoid: nil) else {
        log("couldn't go to \(target)")
        shot("goto-failed")
        exit(5)
    }
    shot("went-to")
    if closed(panel) {
        log("the panel closed on going to the folder")
        exit(0)
    }
    guard let open = defaultButton(panel) else {
        dump(panel, "no Open button")
        exit(6)
    }
    log("Open: \(describe(open))")
    if !enabled(open) { dump(panel, "Open is disabled in the folder") }
    guard press(open, "Open") else {
        dump(panel, "Open didn't press")
        exit(6)
    }
case "save":
    let dir = (target as NSString).deletingLastPathComponent
    let name = (target as NSString).lastPathComponent
    let before = nameField(panel)
    guard goTo(panel, dir, avoid: before) else {
        log("couldn't go to \(dir)")
        shot("goto-failed")
        exit(5)
    }
    shot("went-to")
    guard let field = nameField(panel) else {
        dump(panel, "no name field")
        exit(5)
    }
    log("name field: \(describe(field))")
    // Typed into the field, as its editor holds the text Save takes; set
    // through AXValue if typing didn't take.
    bringForward(panel)
    var now = enter(field, name)
    log("name: typed, the field reads \"\(now)\"")
    if now != name {
        let err = set(field, kAXValueAttribute, name as CFString)
        pause(0.5)
        now = string(field, kAXValueAttribute) ?? ""
        log("name: set AXValue -> AXError \(err.rawValue), the field reads \"\(now)\"")
    }
    if now != name {
        dump(panel, "the name didn't take")
        exit(5)
    }
    shot("named")
    guard let save = defaultButton(panel), press(save, "Save") else {
        dump(panel, "Save didn't press")
        exit(6)
    }
default:
    exit(2)
}

// The panel closes once it has answered.
for _ in 0..<50 {
    if closed(panel) {
        log("the panel closed")
        exit(0)
    }
    pause(0.2)
}
log("the panel is still up")
shot("still-up")
dump(panel, "still up")
exit(6)

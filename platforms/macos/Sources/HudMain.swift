import AppKit
import Carbon.HIToolbox
import JavaScriptCore
import notify
import WebKit

final class HudPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

struct ShiftChord {
    static let keys: Set<Int> = [kVK_Shift, kVK_RightShift]
    static let leftMask: UInt = 0x2
    static let rightMask: UInt = 0x4
    private var held = false

    mutating func update(keyCode: Int, flags: UInt) -> Bool {
        let both = flags & Self.leftMask != 0 && flags & Self.rightMask != 0
        let fired = both && !held && Self.keys.contains(keyCode)
        held = both
        return fired
    }
}

struct DoubleEscDetector {
    static let window: TimeInterval = 0.4
    private var last: TimeInterval?

    mutating func onKeyDown(keyCode: Int, at time: TimeInterval) -> Bool {
        guard keyCode == kVK_Escape else {
            last = nil
            return false
        }
        if let previous = last, time >= previous, time <= previous + Self.window {
            last = nil
            return true
        }
        last = time
        return false
    }
}

struct MotionTracker {
    var threshold: CGFloat = 64
    private var dx: CGFloat = 0
    private var dy: CGFloat = 0
    private var last: TimeInterval?

    init(threshold: CGFloat = 64) {
        self.threshold = threshold
    }

    mutating func moved(x: CGFloat, y: CGFloat, at time: TimeInterval) -> Bool {
        guard threshold > 0 else { return false }
        if let last, time >= last + 0.25 { dx = 0; dy = 0 }
        last = time
        dx += x
        dy += y
        return hypot(dx, dy) >= threshold
    }
}

final class HudController: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate {
    let url: URL
    var panel: HudPanel!
    var web: WKWebView!
    var lastMouseDown: NSEvent?
    private var previousApp: NSRunningApplication?
    var agentBusy = false
    var agentRunning = false {
        didSet {
            if agentRunning != oldValue { syncRunningMonitors() }
        }
    }
    private var generation: UInt64 = 0
    var takeoverDeadzonePt: CGFloat = 64
    var motion = MotionTracker(threshold: 64)
    let picker = HudPicker()
    let bridge = HudBridge()
    private var retry: Timer?
    private var chord = ShiftChord()
    private var doubleEsc = DoubleEscDetector()
    private var monitors: [Any] = []
    private var runningMonitors: [Any] = []

    init(url: URL) {
        self.url = url
    }

    deinit {
        for monitor in monitors + runningMonitors { NSEvent.removeMonitor(monitor) }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        rememberFocus()
        installEditMenu()
        panel = Self.makePanel()
        panel.delegate = self
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "starfallHud")
        if let script = Self.secretScript(ProcessInfo.processInfo.environment["STARFALL_SECRET"]) {
            config.userContentController.addUserScript(script)
        }
        web = WKWebView(frame: NSRect(origin: .zero, size: panel.frame.size), configuration: config)
        web.autoresizingMask = [.width, .height]
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        panel.contentView = web
        installSpaceObserver()
        installSummonObserver()
        load()
        show()
        installHotkey()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        notifyVisibility(panel.isVisible)
        sendTargets(preview: picker.savedSelection != nil)
    }

    func windowDidBecomeKey(_ notification: Notification) {
        if picker.savedSelection == nil { rememberFocus() }
    }

    func rememberFocus() {
        if let app = NSWorkspace.shared.frontmostApplication, app.processIdentifier != getpid() {
            previousApp = app
        }
    }

    func notifyVisibility(_ visible: Bool) {
        web?.evaluateJavaScript("window.__starfallVisible?.(\(visible ? "true" : "false"))", completionHandler: nil)
    }

    func hidePanel() {
        panel.orderOut(nil)
        notifyVisibility(false)
    }

    func restoreFocus() {
        clearOverlays()
        hidePanel()
        previousApp?.activate(options: [])
    }

    static func shouldPause(running: Bool, ownWindow: Bool, source: Int64?, isConstellation: Bool = false) -> Bool {
        running && !ownWindow && !isConstellation && source != OsBridge.inputMarker
    }

    static func secretScript(_ secret: String?) -> WKUserScript? {
        guard let secret, !secret.isEmpty, let json = try? JSONEncoder().encode(secret) else { return nil }
        return WKUserScript(source: "window.STARFALL_SECRET = \(String(decoding: json, as: UTF8.self));",
                            injectionTime: .atDocumentStart, forMainFrameOnly: true)
    }

    static func makePanel() -> HudPanel {
        let panel = HudPanel(
            contentRect: NSRect(x: 0, y: 0, width: 560, height: 220),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: false)
        panel.title = "Starfall"
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.isFloatingPanel = true
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isMovableByWindowBackground = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.animationBehavior = .none
        panel.isReleasedWhenClosed = false
        return panel
    }

    static func origin(for size: NSSize, in area: NSRect) -> NSPoint {
        NSPoint(x: (area.midX - size.width / 2).rounded(), y: area.minY + 24)
    }

    static func origin(for size: NSSize, near point: NSPoint, in area: NSRect) -> NSPoint {
        let margin: CGFloat = 14
        let rawX = point.x - min(96, size.width * 0.25)
        let rawY = point.y - 84
        let minX = area.minX + margin
        let maxX = max(minX, area.maxX - size.width - margin)
        let minY = area.minY + margin
        let maxY = max(minY, area.maxY - size.height - margin)
        return NSPoint(
            x: min(max(rawX, minX), maxX).rounded(),
            y: min(max(rawY, minY), maxY).rounded()
        )
    }

    static let overlayCollectionBehavior: NSWindow.CollectionBehavior = [.transient, .fullScreenAuxiliary]

    static func shouldClearOnHotkeySummon(panelVisible: Bool) -> Bool { !panelVisible }

    func show() {
        let point = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(point, $0.frame, false) } ?? NSScreen.main
        if let area = screen?.visibleFrame {
            panel.setFrameOrigin(Self.origin(for: panel.frame.size, near: point, in: area))
        }
        panel.makeKeyAndOrderFront(nil)
        panel.makeFirstResponder(web)
        notifyVisibility(true)
        web.evaluateJavaScript("window.__starfallFocus?.()", completionHandler: nil)
    }

    private func installHotkey() {
        if !AXIsProcessTrusted() {
            FileHandle.standardError.write(Data("starfall-hud: grant Accessibility and relaunch to use Shift+Shift from other apps\n".utf8))
        }
        let globalFlags = NSEvent.addGlobalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
            self?.flagsChanged(event)
        }
        let localFlags = NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
            self?.flagsChanged(event)
            return event
        }
        let globalKey = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { [weak self] event in
            self?.intervene(event)
        }
        let localInput = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown]) { [weak self] event in
            if event.type == .leftMouseDown, event.window === self?.panel {
                self?.lastMouseDown = event
            }
            self?.intervene(event)
            return event
        }
        monitors = [globalFlags, localFlags, globalKey, localInput].compactMap { $0 }
        syncRunningMonitors()
    }

    func syncRunningMonitors() {
        if !agentRunning {
            for monitor in runningMonitors { NSEvent.removeMonitor(monitor) }
            runningMonitors.removeAll()
            return
        }
        guard runningMonitors.isEmpty else { return }
        let globalMask: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown, .flagsChanged,
                                                 .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]
        let localMask: NSEvent.EventTypeMask = [.rightMouseDown, .otherMouseDown, .flagsChanged,
                                                .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]
        let globalMotion = NSEvent.addGlobalMonitorForEvents(matching: globalMask) { [weak self] event in
            self?.intervene(event)
        }
        let localMotion = NSEvent.addLocalMonitorForEvents(matching: localMask) { [weak self] event in
            self?.intervene(event)
            return event
        }
        runningMonitors = [globalMotion, localMotion].compactMap { $0 }
    }

    var activeRunningMonitorCount: Int { runningMonitors.count }

    private func intervene(_ event: NSEvent) {
        let source = event.cgEvent?.getIntegerValueField(.eventSourceUserData)
        guard source != OsBridge.inputMarker else { return }
        if event.type == .keyDown, !event.isARepeat,
           doubleEsc.onKeyDown(keyCode: Int(event.keyCode), at: event.timestamp) {
            stopInput(doubleEscape: true)
            return
        }
        let frontBundle = NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? ""
        let isCstl = frontBundle.hasPrefix("dev.207studio.constellation")
        guard Self.shouldPause(running: agentRunning, ownWindow: event.window === panel,
                               source: source,
                               isConstellation: isCstl) else { return }
        switch event.type {
        case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
            guard motion.moved(x: event.deltaX, y: event.deltaY, at: event.timestamp) else { return }
        default: break
        }
        stopInput(doubleEscape: false)
    }

    private func stopInput(doubleEscape: Bool) {
        agentRunning = false
        generation += 1
        InputGeneration.publish(stopped: true)
        OsBridge.releaseAllInputs()
        let fallback = "window.__starfallUserIntervened && window.__starfallUserIntervened(\(generation))"
        let script = doubleEscape ? "window.__starfallDoubleEsc ? window.__starfallDoubleEsc(\(generation)) : (\(fallback))" : fallback
        web.evaluateJavaScript(script, completionHandler: nil)
    }

    func escapePicker() {
        guard let saved = picker.savedSelection else { return }
        if picker.selection.targets.count > saved.targets.count {
            picker.selection.pop()
            updateOutlines()
            sendTargets(preview: true)
        } else {
            finishPick(commit: false)
        }
    }

    private func flagsChanged(_ event: NSEvent) {
        guard chord.update(keyCode: Int(event.keyCode), flags: event.modifierFlags.rawValue) else { return }
        if picker.savedSelection != nil { finishPick(commit: false) }
        else { beginPick(fresh: Self.shouldClearOnHotkeySummon(panelVisible: panel.isVisible)) }
    }

    private func installEditMenu() {
        let main = NSMenu()
        let item = NSMenuItem()
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        edit.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        item.submenu = edit
        main.addItem(item)
        NSApp.mainMenu = main
    }

    private func load() {
        web.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
    }

    private func sameOrigin(_ other: URL) -> Bool {
        other.scheme == url.scheme && other.host == url.host && other.port == url.port
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        guard let next = action.request.url, !sameOrigin(next), next.scheme != "about" else {
            decisionHandler(.allow)
            return
        }
        if action.navigationType == .linkActivated && (next.scheme == "https" || next.scheme == "http") {
            NSWorkspace.shared.open(next)
        }
        decisionHandler(.cancel)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        retry?.invalidate()
        retry = Timer.scheduledTimer(withTimeInterval: 2, repeats: false) { [weak self] _ in self?.load() }
    }
}

enum HudSelfTest {
    static func run() -> Int32 {
        var failures: [String] = []
        func check(_ passed: Bool, _ name: String) {
            if !passed { failures.append(name) }
        }
        var escape = DoubleEscDetector()
        check(!escape.onKeyDown(keyCode: kVK_Escape, at: 1), "single escape")
        check(escape.onKeyDown(keyCode: kVK_Escape, at: 1.35), "double escape")
        check(!escape.onKeyDown(keyCode: kVK_Escape, at: 1.36), "third escape starts a new pair")
        check(!escape.onKeyDown(keyCode: kVK_Escape, at: 1.86), "late escape")
        check(!escape.onKeyDown(keyCode: kVK_Return, at: 1.9), "other key resets escape")
        check(!escape.onKeyDown(keyCode: kVK_Escape, at: 2), "interrupted escape pair")
        check(escape.onKeyDown(keyCode: kVK_Escape, at: 2.4), "escape window inclusive")
        let left = ShiftChord.leftMask
        let both = left | ShiftChord.rightMask
        var chord = ShiftChord()
        check(!chord.update(keyCode: kVK_Shift, flags: left), "left shift alone")
        check(chord.update(keyCode: kVK_RightShift, flags: both), "left then right fires")
        check(!chord.update(keyCode: kVK_Command, flags: both), "held chord fires once")
        check(!chord.update(keyCode: kVK_RightShift, flags: left), "release")
        check(chord.update(keyCode: kVK_RightShift, flags: both), "re-press fires again")
        _ = chord.update(keyCode: kVK_Shift, flags: 0)
        check(!chord.update(keyCode: kVK_RightShift, flags: ShiftChord.rightMask), "right shift alone")
        check(chord.update(keyCode: kVK_Shift, flags: both), "right then left fires")
        _ = NSApplication.shared
        let panel = HudController.makePanel()
        check(panel.frame.size == NSSize(width: 560, height: 220) && !panel.styleMask.contains(.titled), "frameless pill size")
        check(!panel.isOpaque && panel.backgroundColor == .clear && !panel.hasShadow && panel.level == .floating, "transparent floating")
        check(panel.collectionBehavior == [.canJoinAllSpaces, .fullScreenAuxiliary] && panel.canBecomeKey, "spaces and typing")
        check(!HudController.overlayCollectionBehavior.contains(.canJoinAllSpaces), "picker overlay stays on origin space")
        check(HudController.shouldClearOnHotkeySummon(panelVisible: false), "fresh hotkey summon clears stale selection")
        check(!HudController.shouldClearOnHotkeySummon(panelVisible: true), "visible panel hotkey keeps selection for multi-select")
        var cleared = SelectionStack()
        cleared.push(PickedTarget(kind: "region", bounds: WireRect(x: 1, y: 2, w: 30, h: 40)))
        cleared.clear()
        check(cleared.targets.isEmpty, "selection stack clear")
        let origin = HudController.origin(for: panel.frame.size, in: NSRect(x: -1000, y: 50, width: 1000, height: 800))
        check(origin == NSPoint(x: -780, y: 74), "bottom center")
        let near = HudController.origin(for: panel.frame.size, near: NSPoint(x: 400, y: 500), in: NSRect(x: 0, y: 0, width: 1440, height: 900))
        check(near == NSPoint(x: 304, y: 416), "near cursor anchor")
        let clamped = HudController.origin(for: panel.frame.size, near: NSPoint(x: 1430, y: 20), in: NSRect(x: 0, y: 0, width: 1440, height: 900))
        check(clamped.x == 866 && clamped.y == 14, "clamped inside visible frame")
        let region = ScreenRegion.fromAppKit(
            selection: NSRect(x: 100, y: 200, width: 320, height: 180),
            screenFrame: NSRect(x: 0, y: 0, width: 1440, height: 900),
            primaryHeight: 900
        )
        check(region.x == 100 && region.y == 520 && region.w == 320 && region.h == 180, "top-left region coords")
        let secondary = NSRect(x: -1280, y: -100, width: 1280, height: 800)
        let offscreen = ScreenRegion.fromAppKit(selection: NSRect(x: -900, y: 50, width: 20, height: 60), screenFrame: secondary, primaryHeight: 900)
        check(offscreen.displayX == -1280 && offscreen.displayY == 200 && offscreen.y == 790, "secondary display coordinates")
        check(offscreen.bounds.localRect(in: secondary, primaryHeight: 900) == NSRect(x: 380, y: 150, width: 20, height: 60), "secondary outline round trip")
        check(HudController.origin(for: panel.frame.size, near: NSPoint(x: -1280, y: 700), in: secondary) == NSPoint(x: -1266, y: 466), "secondary anchor clamp")
        check(InteractiveTargetPicker.dragRect(from: .zero, to: NSPoint(x: 8, y: 8)) == nil, "click jitter")
        check(InteractiveTargetPicker.dragRect(from: NSPoint(x: 12, y: 0), to: .zero)?.width == 12, "reverse threshold drag")
        check(InteractiveTargetPicker.dragRect(from: .zero, to: NSPoint(x: 9, y: 9)) != nil, "diagonal drag")
        let picker = InteractiveTargetPicker(frame: NSRect(origin: .zero, size: secondary.size))
        picker.screenFrame = secondary
        picker.primaryHeight = 900
        var picked: PickedTarget?
        var keepPicking = false
        picker.onSelect = { picked = $0; keepPicking = $1 }
        func dragEvent(_ type: NSEvent.EventType, _ point: NSPoint, _ flags: NSEvent.ModifierFlags) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: point, modifierFlags: flags, timestamp: 0, windowNumber: 0,
                               context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        }
        for flags: NSEvent.ModifierFlags in [.command, []] {
            picker.mouseDown(with: dragEvent(.leftMouseDown, NSPoint(x: 380, y: 150), []))
            picker.mouseUp(with: dragEvent(.leftMouseUp, NSPoint(x: 400, y: 210), flags))
            check(picked?.kind == "region" && picked?.bounds == offscreen.bounds && picked?.display == offscreen.display, "picker region payload")
            check(keepPicking == flags.contains(.command), "command on release controls stacking")
        }
        var finished: [Bool] = []
        picker.onFinish = { finished.append($0) }
        for key in [kVK_Return, kVK_Escape] {
            picker.keyDown(with: NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                                   windowNumber: 0, context: nil, characters: "", charactersIgnoringModifiers: "",
                                                   isARepeat: false, keyCode: UInt16(key))!)
        }
        check(finished == [true, false], "enter commits and escape cancels")
        let first = PickedTarget(kind: "element", appName: "Safari", title: "Start", bounds: region.bounds)
        let second = PickedTarget(kind: "region", bounds: offscreen.bounds, display: offscreen.display)
        var stack = SelectionStack()
        stack.push(first)
        let original = stack
        stack.push(second)
        check(stack.json.contains("observed_at_ms") && stack.json.contains("app_name") && stack.json.contains("display"), "selection schema")
        check(stack.pop() == second && stack.targets == original.targets, "undo one target")
        stack.push(second)
        stack.remove(at: 0)
        check(stack.pop() == second && stack.pop() == nil, "individual removal then empty undo")
        var movement = MotionTracker()
        check(!movement.moved(x: 45, y: 0, at: 0), "bump inside 64pt deadzone")
        check(!movement.moved(x: -45, y: 0, at: 0.1), "net displacement resets jitter")
        check(!movement.moved(x: 40, y: 0, at: 0.2), "sub-threshold move")
        check(movement.moved(x: 0, y: 50, at: 0.3), "64pt displacement trips takeover")
        check(!movement.moved(x: 1, y: 0, at: 0.6), "idle reset")
        var disabled = MotionTracker(threshold: 0)
        check(!disabled.moved(x: 500, y: 500, at: 0), "zero deadzone disables motion pause")
        check(HudController.shouldPause(running: true, ownWindow: false, source: 0), "external intervention")
        check(!HudController.shouldPause(running: false, ownWindow: false, source: 0), "idle input")
        check(!HudController.shouldPause(running: true, ownWindow: true, source: 0), "HUD input")
        check(!HudController.shouldPause(running: true, ownWindow: false, source: OsBridge.inputMarker), "agent input")
        check(!HudController.shouldPause(running: true, ownWindow: false, source: 0, isConstellation: true), "constellation input")
        check(HudController.secretScript(nil) == nil && HudController.secretScript("") == nil, "no secret, no script")
        let secret = "a\"b\\c\n</script>"
        let script = HudController.secretScript(secret)
        check(script?.injectionTime == .atDocumentStart && script?.isForMainFrameOnly == true, "secret stays in the main frame")
        let context = JSContext()
        context?.evaluateScript("var window = {};" + (script?.source ?? ""))
        check(context?.evaluateScript("window.STARFALL_SECRET")?.toString() == secret, "secret survives encoding")
        let ctrl = HudController(url: URL(string: "http://127.0.0.1:4317/")!)
        check(ctrl.activeRunningMonitorCount == 0, "no motion monitors when idle")
        ctrl.agentRunning = true
        check(ctrl.activeRunningMonitorCount > 0, "motion monitors attach while running")
        ctrl.agentRunning = false
        check(ctrl.activeRunningMonitorCount == 0, "motion monitors detach when stopped")
        var notifyToken: Int32 = NOTIFY_TOKEN_INVALID
        let notifyQueue = DispatchQueue(label: "starfall.selftest.notify")
        let notified = DispatchSemaphore(value: 0)
        if notify_register_dispatch(HudBridge.summonNotification, &notifyToken, notifyQueue, { _ in notified.signal() }) == NOTIFY_STATUS_OK {
            notify_post(HudBridge.summonNotification)
            check(notified.wait(timeout: .now() + 2) == .success, "darwin summon notification delivers")
            notify_cancel(notifyToken)
        } else {
            check(false, "darwin summon notification registration")
        }
        if failures.isEmpty {
            print("hud self-test: ok")
            return 0
        }
        for name in failures { FileHandle.standardError.write(Data("FAIL \(name)\n".utf8)) }
        return 1
    }
}

@main
enum HudMain {
    static func main() {
        OsBridge.serveGrab()
        let arguments = Array(CommandLine.arguments.dropFirst())
        if let first = arguments.first, OsBridge.commands.contains(first) {
            exit(OsBridge.run(arguments))
        }
        if arguments == ["--self-test"] { exit(HudSelfTest.run()) }
        var address = "http://127.0.0.1:4317/"
        if arguments.count == 2 && arguments[0] == "--url" {
            address = arguments[1]
        } else if !arguments.isEmpty {
            usage()
        }
        guard let url = URL(string: address), ["http", "https"].contains(url.scheme), url.host != nil else { usage() }
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let controller = HudController(url: url)
        app.delegate = controller
        withExtendedLifetime(controller) { app.run() }
    }

    static func usage() -> Never {
        FileHandle.standardError.write(Data("usage: starfall-hud [--url <http-url>] | permissions | observe | open-app <name>\n".utf8))
        exit(2)
    }
}

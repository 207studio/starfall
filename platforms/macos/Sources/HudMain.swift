import AppKit
import Carbon.HIToolbox
import WebKit

final class HudPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

struct ScreenRegion {
    let x: Int
    let y: Int
    let w: Int
    let h: Int
    let displayX: Int
    let displayY: Int
    let displayW: Int
    let displayH: Int

    static func fromAppKit(selection: NSRect, screenFrame: NSRect, primaryHeight: CGFloat) -> ScreenRegion {
        let globalX = selection.origin.x
        let globalY = primaryHeight - (selection.origin.y + selection.size.height)
        let dispX = screenFrame.origin.x
        let dispY = primaryHeight - (screenFrame.origin.y + screenFrame.size.height)
        return ScreenRegion(
            x: Int(globalX.rounded()),
            y: Int(globalY.rounded()),
            w: max(1, Int(selection.size.width.rounded())),
            h: max(1, Int(selection.size.height.rounded())),
            displayX: Int(dispX.rounded()),
            displayY: Int(dispY.rounded()),
            displayW: max(1, Int(screenFrame.size.width.rounded())),
            displayH: max(1, Int(screenFrame.size.height.rounded()))
        )
    }

    var bounds: WireRect {
        WireRect(x: Int32(x), y: Int32(y), w: UInt32(w), h: UInt32(h))
    }

    var display: WireRect {
        WireRect(x: Int32(displayX), y: Int32(displayY), w: UInt32(displayW), h: UInt32(displayH))
    }
}

extension WireRect {
    func localRect(in screen: NSRect, primaryHeight: CGFloat) -> NSRect {
        let r = quartzRect
        return NSRect(x: r.minX - screen.minX, y: primaryHeight - r.maxY - screen.minY, width: r.width, height: r.height)
    }
}

struct PickedTarget: Encodable, Equatable {
    let kind: String
    var appName = ""
    var windowTitle = ""
    var windowId: UInt64 = 0
    var title = ""
    var role = ""
    let bounds: WireRect
    var display: WireRect?
    var observedAtMs = Int64(Date().timeIntervalSince1970 * 1000)

    static func hit(at point: CGPoint) -> PickedTarget? {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        for info in windows {
            guard let pid = info[kCGWindowOwnerPID as String] as? pid_t, pid != getpid(),
                  info[kCGWindowLayer as String] as? Int == 0,
                  let raw = info[kCGWindowBounds as String] as? [String: Any],
                  let rect = CGRect(dictionaryRepresentation: raw as CFDictionary), rect.contains(point) else { continue }
            let app = info[kCGWindowOwnerName as String] as? String ?? ""
            let windowId = (info[kCGWindowNumber as String] as? NSNumber)?.uint64Value ?? 0
            var name = info[kCGWindowName as String] as? String ?? ""
            if AXIsProcessTrusted() {
                let application = AXUIElementCreateApplication(pid)
                AXUIElementSetMessagingTimeout(application, 0.1)
                var hit: AXUIElement?
                if AXUIElementCopyElementAtPosition(application, Float(point.x), Float(point.y), &hit) == .success, let hit {
                    AXUIElementSetMessagingTimeout(hit, 0.1)
                    let bounds = OsBridge.bounds(hit)
                    let role = OsBridge.text(hit, "AXRole") ?? ""
                    let (error, subrole) = OsBridge.attribute(hit, "AXSubrole")
                    let unknown = error != .success && error != .noValue && error != .attributeUnsupported
                    if OsBridge.isSecure(role: role, subrole: subrole as? String, subroleUnknown: unknown) { return nil }
                    if name.isEmpty, let window = OsBridge.element(hit, "AXWindow") {
                        name = OsBridge.text(window, "AXTitle") ?? ""
                    }
                    if bounds.quartzRect.contains(point) {
                        let title = ["AXTitle", "AXDescription", "AXPlaceholderValue"].lazy.compactMap { OsBridge.text(hit, $0) }.first { !$0.isEmpty }
                        return PickedTarget(kind: "element", appName: app, windowTitle: name, windowId: windowId, title: title ?? name,
                                            role: OsBridge.uiRole(role, subrole as? String), bounds: bounds)
                    }
                }
            }
            let bounds = WireRect(x: Int32(rect.minX), y: Int32(rect.minY), w: UInt32(rect.width), h: UInt32(rect.height))
            return PickedTarget(kind: "element", appName: app, windowTitle: name, windowId: windowId, title: name, role: "window", bounds: bounds)
        }
        return nil
    }
}

struct SelectionStack {
    private(set) var targets: [PickedTarget] = []

    mutating func push(_ target: PickedTarget) { targets.append(target) }

    @discardableResult
    mutating func pop() -> PickedTarget? { targets.popLast() }

    mutating func remove(at index: Int) {
        guard targets.indices.contains(index) else { return }
        if index == targets.count - 1 { pop() } else { targets.remove(at: index) }
    }

    var json: String {
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        guard let data = try? encoder.encode(targets) else { return "[]" }
        return String(decoding: data, as: UTF8.self)
    }
}

final class InteractiveTargetPicker: NSView {
    var screenFrame = NSRect.zero
    var primaryHeight: CGFloat = 0
    var targets: [PickedTarget] = [] { didSet { needsDisplay = true } }
    var onSelect: ((PickedTarget, Bool) -> Void)?
    var onFinish: ((Bool) -> Void)?
    private var anchor: NSPoint?
    private var drag: NSRect?
    private var hovered: PickedTarget?
    private var queried: NSPoint?
    private var querying = false
    private var selecting = false
    private var finishAfterSelection = false
    private let queue = DispatchQueue(label: "starfall.hit-test", qos: .userInitiated)
    private let gold = NSColor(calibratedRed: 0.96, green: 0.78, blue: 0.35, alpha: 1)

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() {
        if onSelect != nil { addCursorRect(bounds, cursor: .crosshair) }
    }

    static func dragRect(from start: NSPoint, to end: NSPoint) -> NSRect? {
        let dx = abs(start.x - end.x), dy = abs(start.y - end.y)
        guard hypot(dx, dy) >= 12 else { return nil }
        return NSRect(x: min(start.x, end.x), y: min(start.y, end.y), width: max(1, dx), height: max(1, dy))
    }

    func refreshHover() {
        guard !querying, !selecting, anchor == nil else { return }
        let mouse = NSEvent.mouseLocation
        guard screenFrame.contains(mouse) else {
            queried = nil
            if hovered != nil { hovered = nil; needsDisplay = true }
            return
        }
        guard queried != mouse else { return }
        queried = mouse
        querying = true
        lookup(mouse) { [weak self] target in
            guard let self else { return }
            self.querying = false
            self.hovered = target
            self.needsDisplay = true
        }
    }

    private func lookup(_ mouse: NSPoint, completion: @escaping (PickedTarget?) -> Void) {
        let point = CGPoint(x: mouse.x, y: primaryHeight - mouse.y)
        queue.async {
            let hit = PickedTarget.hit(at: point)
            DispatchQueue.main.async { completion(hit) }
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard !selecting else { return }
        window?.makeFirstResponder(self)
        anchor = event.locationInWindow
    }

    override func mouseDragged(with event: NSEvent) {
        guard let anchor else { return }
        drag = Self.dragRect(from: anchor, to: event.locationInWindow)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard let start = anchor else { return }
        anchor = nil
        drag = nil
        needsDisplay = true
        let keep = event.modifierFlags.contains(.command)
        let end = event.locationInWindow
        if let rect = Self.dragRect(from: start, to: end) {
            let selection = rect.offsetBy(dx: screenFrame.minX, dy: screenFrame.minY)
            let region = ScreenRegion.fromAppKit(selection: selection, screenFrame: screenFrame, primaryHeight: primaryHeight)
            onSelect?(PickedTarget(kind: "region", bounds: region.bounds, display: region.display), keep)
        } else {
            let point = NSPoint(x: screenFrame.minX + end.x, y: screenFrame.minY + end.y)
            if !querying, queried == point, var target = hovered {
                target.observedAtMs = Int64(Date().timeIntervalSince1970 * 1000)
                onSelect?(target, keep)
                return
            }
            selecting = true
            lookup(point) { [weak self] target in
                guard let self else { return }
                self.selecting = false
                if let target { self.onSelect?(target, keep && !self.finishAfterSelection) }
                else if self.finishAfterSelection { self.onFinish?(true) }
                self.finishAfterSelection = false
            }
        }
    }

    override func keyDown(with event: NSEvent) {
        switch Int(event.keyCode) {
        case kVK_Escape: onFinish?(false)
        case kVK_Return, kVK_ANSI_KeypadEnter:
            if selecting { finishAfterSelection = true } else { onFinish?(true) }
        default: break
        }
    }

    private func pill(_ label: String, at point: NSPoint, centered: Bool = false) {
        let attrs: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 13, weight: .semibold), .foregroundColor: NSColor.white]
        let size = label.size(withAttributes: attrs)
        let w = min(bounds.width - 16, size.width.rounded(.up) + 24), h = size.height.rounded(.up) + 12
        let x = centered ? bounds.midX - w / 2 : min(max(8, point.x), bounds.maxX - w - 8)
        let y = min(max(8, point.y), bounds.maxY - h - 8)
        let badge = NSRect(x: x, y: y, width: w, height: h)
        NSColor(calibratedRed: 0.07, green: 0.12, blue: 0.23, alpha: 0.95).setFill()
        NSBezierPath(roundedRect: badge, xRadius: h / 2, yRadius: h / 2).fill()
        label.draw(in: badge.insetBy(dx: 12, dy: 6), withAttributes: attrs)
    }

    private func outline(_ rect: NSRect, color: NSColor) {
        color.setStroke()
        let path = NSBezierPath(rect: rect)
        path.lineWidth = 2.5
        path.stroke()
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.clear.setFill()
        dirtyRect.fill(using: .copy)
        if onSelect != nil {
            NSColor.black.withAlphaComponent(0.12).setFill()
            bounds.fill()
            if let drag {
                gold.withAlphaComponent(0.16).setFill()
                drag.fill()
                outline(drag, color: gold)
                pill("\(Int(drag.width.rounded())) × \(Int(drag.height.rounded()))", at: NSPoint(x: drag.minX, y: drag.maxY + 6))
            } else if let hovered {
                let rect = hovered.bounds.localRect(in: screenFrame, primaryHeight: primaryHeight)
                outline(rect, color: .systemCyan)
                let label = [hovered.appName, hovered.title.isEmpty ? hovered.role : hovered.title].filter { !$0.isEmpty }.joined(separator: " · ")
                pill(label, at: NSPoint(x: rect.minX, y: min(rect.maxY + 6, bounds.height - 122)))
            }
            pill("아무 곳에나 커서를 올리고 클릭해 선택하세요 · ⌘+클릭 추가 선택 · 드래그로 영역 지정 · ESC 취소", at: NSPoint(x: 0, y: bounds.maxY - 78), centered: true)
        }
        for (index, target) in targets.enumerated() {
            let rect = target.bounds.localRect(in: screenFrame, primaryHeight: primaryHeight)
            guard bounds.intersects(rect) else { continue }
            outline(rect, color: gold)
            pill(String(index + 1), at: NSPoint(x: rect.minX + 3, y: rect.maxY - 33))
        }
    }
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

struct MotionTracker {
    private var dx: CGFloat = 0
    private var dy: CGFloat = 0
    private var last: TimeInterval?

    mutating func moved(x: CGFloat, y: CGFloat, at time: TimeInterval) -> Bool {
        if let last, time >= last + 0.3 { dx = 0; dy = 0 }
        last = time
        dx += x
        dy += y
        return hypot(dx, dy) >= 40
    }
}

final class HudController: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate, WKScriptMessageHandler {
    private let url: URL
    private var panel: HudPanel!
    private var web: WKWebView!
    private var previousApp: NSRunningApplication?
    private var agentRunning = false
    private var generation: UInt64 = 0
    private var motion = MotionTracker()
    private var overlays: [HudPanel] = []
    private var selection = SelectionStack()
    private var savedSelection: SelectionStack?
    private var hoverTimer: Timer?
    private var summonTimer: Timer?
    private var lastSummonSeq: UInt64 = 0
    private var bridgeTasks: [Int: URLSessionDataTask] = [:]
    private var retry: Timer?
    private var chord = ShiftChord()
    private var monitors: [Any] = []

    init(url: URL) {
        self.url = url
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        rememberFocus()
        installEditMenu()
        panel = Self.makePanel()
        panel.delegate = self
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "starfallHud")
        web = WKWebView(frame: NSRect(origin: .zero, size: panel.frame.size), configuration: config)
        web.autoresizingMask = [.width, .height]
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        panel.contentView = web
        installSpaceObserver()
        installSummonPoller()
        load()
        show()
        installHotkey()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        sendTargets(preview: savedSelection != nil)
    }

    func windowDidBecomeKey(_ notification: Notification) {
        if savedSelection == nil { rememberFocus() }
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any], let op = body["op"] as? String else { return }
        switch op {
        case "pickRegion", "pickTarget": beginPick()
        case "restoreFocus":
            if savedSelection != nil { finishPick(commit: false) } else { restoreFocus() }
        case "removeTarget":
            if let index = body["index"] as? Int {
                selection.remove(at: index)
                updateOutlines()
            }
        case "setRunning":
            agentRunning = body["running"] as? Bool ?? false
            if agentRunning {
                motion = MotionTracker()
                InputGeneration.publish(stopped: false)
                clearOverlays()
            }
            else if panel.isVisible { displayOverlays(interactive: false) }
        case "constellation": handleConstellation(body)
        case "captureUpload": handleCaptureUpload(body)
        case "cancelBridge":
            if let id = body["id"] as? Int { bridgeTasks.removeValue(forKey: id)?.cancel() }
        default: break
        }
    }

    private func handleConstellation(_ body: [String: Any]) {
        guard let id = body["id"] as? Int,
              let path = body["path"] as? String,
              path.hasPrefix("/api/"),
              !path.contains("..") else { return }
        let method = (body["method"] as? String ?? "GET").uppercased()
        let port = ProcessInfo.processInfo.environment["CONSTELLATION_PORT"] ?? "4207"
        guard let target = URL(string: "http://127.0.0.1:\(port)\(path)") else { return }
        var req = URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: path == "/api/chat" ? 120 : 15)
        req.httpMethod = method
        if let payload = body["body"] as? String, method != "GET" {
            req.httpBody = Data(payload.utf8)
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let task = URLSession.shared.dataTask(with: req) { [weak self] data, response, error in
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let ok = error == nil && status >= 200 && status < 300
            let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
            let encoded = (try? JSONSerialization.data(withJSONObject: [text])).flatMap { String(data: $0, encoding: .utf8) } ?? "[\"{}\"]"
            DispatchQueue.main.async {
                guard self?.bridgeTasks.removeValue(forKey: id) != nil else { return }
                self?.web.evaluateJavaScript("window.__starfallBridgeReply && window.__starfallBridgeReply(\(id), \(ok ? "true" : "false"), \(status), (\(encoded))[0])", completionHandler: nil)
            }
        }
        bridgeTasks[id] = task
        task.resume()
    }

    private func handleCaptureUpload(_ body: [String: Any]) {
        guard let id = body["id"] as? Int,
              let x = body["x"] as? Double,
              let y = body["y"] as? Double,
              let w = body["w"] as? Double,
              let h = body["h"] as? Double,
              w > 1, h > 1 else { return }
        let name = (body["name"] as? String) ?? "region.png"
        let rect = CGRect(x: x, y: y, width: w, height: h)
        clearOverlays()
        let image = OsBridge.capture(rect)
        guard let cgImage = image,
              let png = NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:]) else {
            DispatchQueue.main.async { [weak self] in
                self?.web.evaluateJavaScript("window.__starfallBridgeReply && window.__starfallBridgeReply(\(id), false, 0, \"{}\")", completionHandler: nil)
            }
            return
        }
        let port = ProcessInfo.processInfo.environment["CONSTELLATION_PORT"] ?? "4207"
        let encodedName = name.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? "region.png"
        guard let target = URL(string: "http://127.0.0.1:\(port)/api/attachments?name=\(encodedName)") else { return }
        var req = URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        req.httpMethod = "POST"
        req.httpBody = png
        req.setValue("image/png", forHTTPHeaderField: "Content-Type")
        let task = URLSession.shared.dataTask(with: req) { [weak self] data, response, error in
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let ok = error == nil && status >= 200 && status < 300
            let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
            let encoded = (try? JSONSerialization.data(withJSONObject: [text])).flatMap { String(data: $0, encoding: .utf8) } ?? "[\"{}\"]"
            DispatchQueue.main.async {
                guard self?.bridgeTasks.removeValue(forKey: id) != nil else { return }
                self?.web.evaluateJavaScript("window.__starfallBridgeReply && window.__starfallBridgeReply(\(id), \(ok ? "true" : "false"), \(status), (\(encoded))[0])", completionHandler: nil)
            }
        }
        bridgeTasks[id] = task
        task.resume()
    }

    private func rememberFocus() {
        if let app = NSWorkspace.shared.frontmostApplication, app.processIdentifier != getpid() {
            previousApp = app
        }
    }

    private func restoreFocus() {
        clearOverlays()
        panel.orderOut(nil)
        previousApp?.activate(options: [])
    }

    private func clearOverlays() {
        hoverTimer?.invalidate()
        hoverTimer = nil
        for overlay in overlays {
            if let view = overlay.contentView as? InteractiveTargetPicker {
                view.onSelect = nil
                view.onFinish = nil
            }
            overlay.orderOut(nil)
            overlay.contentView = nil
        }
        overlays.removeAll()
    }

    private func updateOutlines() {
        if selection.targets.isEmpty && savedSelection == nil { clearOverlays() }
        for overlay in overlays {
            (overlay.contentView as? InteractiveTargetPicker)?.targets = selection.targets
        }
    }

    private func sendTargets(preview: Bool) {
        web.evaluateJavaScript("window.__starfallTargets && window.__starfallTargets(\(selection.json), \(preview))", completionHandler: nil)
    }

    private func beginPick() {
        guard savedSelection == nil, !agentRunning, !NSScreen.screens.isEmpty else { return }
        rememberFocus()
        savedSelection = selection
        sendTargets(preview: true)
        panel.orderOut(nil)
        displayOverlays(interactive: true)
        hoverTimer = Timer.scheduledTimer(withTimeInterval: 0.12, repeats: true) { [weak self] _ in
            self?.overlays.forEach { ($0.contentView as? InteractiveTargetPicker)?.refreshHover() }
        }
    }

    private func displayOverlays(interactive: Bool) {
        clearOverlays()
        guard let primary = NSScreen.screens.first, interactive || !selection.targets.isEmpty else { return }
        for screen in NSScreen.screens {
            let overlay = HudPanel(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            overlay.isOpaque = false
            overlay.backgroundColor = .clear
            overlay.hasShadow = false
            overlay.hidesOnDeactivate = false
            overlay.level = interactive ? .screenSaver : .floating
            overlay.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            overlay.ignoresMouseEvents = !interactive
            overlay.isReleasedWhenClosed = false
            let view = InteractiveTargetPicker(frame: NSRect(origin: .zero, size: screen.frame.size))
            view.screenFrame = screen.frame
            view.primaryHeight = primary.frame.height
            view.targets = selection.targets
            if interactive {
                view.onSelect = { [weak self] target, keep in
                    guard let self else { return }
                    self.selection.push(target)
                    if keep {
                        self.updateOutlines()
                        self.sendTargets(preview: true)
                        self.show(at: NSEvent.mouseLocation)
                    } else {
                        self.finishPick(commit: true)
                    }
                }
                view.onFinish = { [weak self] commit in self?.finishPick(commit: commit) }
            }
            overlay.contentView = view
            overlays.append(overlay)
            overlay.orderFrontRegardless()
            if interactive { overlay.makeFirstResponder(view) }
            if interactive && screen.frame.contains(NSEvent.mouseLocation) {
                overlay.makeKeyAndOrderFront(nil)
                view.refreshHover()
            }
        }
    }

    private func finishPick(commit: Bool) {
        guard let saved = savedSelection else { return }
        savedSelection = nil
        if !commit { selection = saved }
        sendTargets(preview: false)
        NSCursor.arrow.set()
        if commit {
            displayOverlays(interactive: false)
            show()
            panel.makeKeyAndOrderFront(nil)
            panel.makeFirstResponder(web)
            web.evaluateJavaScript("document.getElementById('pill-input')?.focus()", completionHandler: nil)
        } else {
            restoreFocus()
        }
    }

    static func shouldPause(running: Bool, ownWindow: Bool, source: Int64?) -> Bool {
        running && !ownWindow && source != OsBridge.inputMarker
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

    private func show(at anchor: NSPoint? = nil) {
        let point = anchor ?? NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(point, $0.frame, false) } ?? NSScreen.main
        if let area = screen?.visibleFrame {
            panel.setFrameOrigin(Self.origin(for: panel.frame.size, near: point, in: area))
        }
        panel.orderFrontRegardless()
    }

    private func installSpaceObserver() {
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            guard let self else { return }
            if self.savedSelection != nil {
                self.finishPick(commit: false)
            } else if self.panel.isVisible && !self.agentRunning {
                self.clearOverlays()
                self.panel.orderOut(nil)
            }
        }
    }

    private func installSummonPoller() {
        guard let summonUrl = URL(string: "/v1/starfall/summon", relativeTo: url) else { return }
        summonTimer?.invalidate()
        summonTimer = Timer.scheduledTimer(withTimeInterval: 0.35, repeats: true) { [weak self] _ in
            guard let self else { return }
            var req = URLRequest(url: summonUrl, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 1.5)
            req.httpMethod = "GET"
            URLSession.shared.dataTask(with: req) { [weak self] data, _, _ in
                guard let self,
                      let data,
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let seq = (obj["seq"] as? NSNumber)?.uint64Value,
                      seq > self.lastSummonSeq else { return }
                let first = self.lastSummonSeq == 0 && seq == 0
                self.lastSummonSeq = seq
                if first { return }
                DispatchQueue.main.async {
                    self.show()
                    self.beginPick()
                }
            }.resume()
        }
    }

    private func installHotkey() {
        if !AXIsProcessTrusted() {
            FileHandle.standardError.write(Data("starfall-hud: grant Accessibility and relaunch to use Shift+Shift from other apps\n".utf8))
        }
        let global = NSEvent.addGlobalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
            self?.flagsChanged(event)
        }
        let local = NSEvent.addLocalMonitorForEvents(matching: .flagsChanged) { [weak self] event in
            self?.flagsChanged(event)
            return event
        }
        let mask: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown, .keyDown, .flagsChanged,
                                          .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]
        let intervention = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] event in
            self?.intervene(event)
        }
        let localInput = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            self?.intervene(event)
            return event
        }
        monitors = [global, local, intervention, localInput].compactMap { $0 }
    }

    private func intervene(_ event: NSEvent) {
        guard Self.shouldPause(running: agentRunning, ownWindow: false,
                               source: event.cgEvent?.getIntegerValueField(.eventSourceUserData)) else { return }
        switch event.type {
        case .mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
            guard motion.moved(x: event.deltaX, y: event.deltaY, at: event.timestamp) else { return }
        default: break
        }
        agentRunning = false
        generation += 1
        InputGeneration.publish(stopped: true)
        OsBridge.releaseAllInputs()
        web.evaluateJavaScript("window.__starfallUserIntervened && window.__starfallUserIntervened(\(generation))", completionHandler: nil)
    }

    private func flagsChanged(_ event: NSEvent) {
        guard chord.update(keyCode: Int(event.keyCode), flags: event.modifierFlags.rawValue) else { return }
        if savedSelection != nil { finishPick(commit: false) }
        else { beginPick() }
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
        check(!movement.moved(x: 39, y: 0, at: 0), "jitter")
        check(!movement.moved(x: -39, y: 0, at: 0.1), "net displacement")
        check(!movement.moved(x: 24, y: 0, at: 0.2), "small move")
        check(movement.moved(x: 0, y: 32, at: 0.3), "40pt displacement")
        check(!movement.moved(x: 1, y: 0, at: 0.6), "idle reset")
        check(HudController.shouldPause(running: true, ownWindow: false, source: 0), "external intervention")
        check(!HudController.shouldPause(running: false, ownWindow: false, source: 0), "idle input")
        check(!HudController.shouldPause(running: true, ownWindow: true, source: 0), "HUD input")
        check(!HudController.shouldPause(running: true, ownWindow: false, source: OsBridge.inputMarker), "agent input")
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

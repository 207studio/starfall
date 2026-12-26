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

    var json: String {
        "{\"x\":\(x),\"y\":\(y),\"w\":\(w),\"h\":\(h),\"display\":{\"x\":\(displayX),\"y\":\(displayY),\"w\":\(displayW),\"h\":\(displayH)}}"
    }
}

final class RegionOverlayView: NSView {
    private var anchor: NSPoint?
    private var current: NSPoint?
    var onComplete: ((NSRect?) -> Void)?

    override var acceptsFirstResponder: Bool { true }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .crosshair)
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == UInt16(kVK_Escape) {
            onComplete?(nil)
            return
        }
        super.keyDown(with: event)
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        anchor = point
        current = point
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        current = convert(event.locationInWindow, from: nil)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard let start = anchor else {
            onComplete?(nil)
            return
        }
        let end = convert(event.locationInWindow, from: nil)
        anchor = nil
        current = nil
        let rect = NSRect(
            x: min(start.x, end.x),
            y: min(start.y, end.y),
            width: abs(end.x - start.x),
            height: abs(end.y - start.y)
        )
        if rect.width < 12 || rect.height < 12 {
            onComplete?(nil)
            return
        }
        onComplete?(rect)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 0.04, alpha: 0.24).setFill()
        bounds.fill()
        guard let start = anchor, let end = current else { return }
        let rect = NSRect(
            x: min(start.x, end.x),
            y: min(start.y, end.y),
            width: abs(end.x - start.x),
            height: abs(end.y - start.y)
        )
        NSGraphicsContext.current?.compositingOperation = .clear
        NSColor.clear.setFill()
        rect.fill()
        NSGraphicsContext.current?.compositingOperation = .sourceOver
        let gold = NSColor(calibratedRed: 0.914, green: 0.769, blue: 0.416, alpha: 0.95)
        gold.withAlphaComponent(0.12).setFill()
        rect.fill()
        let path = NSBezierPath(roundedRect: rect, xRadius: 8, yRadius: 8)
        path.lineWidth = 2.5
        gold.setStroke()
        path.stroke()
        let label = "\(Int(rect.width.rounded())) × \(Int(rect.height.rounded()))" as NSString
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .semibold),
            .foregroundColor: NSColor.white,
        ]
        let size = label.size(withAttributes: attrs)
        let badge = NSRect(x: rect.minX, y: max(8, rect.maxY + 8), width: size.width + 16, height: size.height + 8)
        NSColor(calibratedRed: 0.07, green: 0.12, blue: 0.23, alpha: 0.88).setFill()
        NSBezierPath(roundedRect: badge, xRadius: 6, yRadius: 6).fill()
        label.draw(at: NSPoint(x: badge.minX + 8, y: badge.minY + 4), withAttributes: attrs)
    }
}

final class RegionPickerPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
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

final class HudController: NSObject, NSApplicationDelegate, WKNavigationDelegate, WKScriptMessageHandler {
    private let url: URL
    private var panel: HudPanel!
    private var web: WKWebView!
    private var picker: RegionPickerPanel?
    private var retry: Timer?
    private var chord = ShiftChord()
    private var monitors: [Any] = []

    init(url: URL) {
        self.url = url
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installEditMenu()
        panel = Self.makePanel()
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "starfallHud")
        web = WKWebView(frame: NSRect(origin: .zero, size: panel.frame.size), configuration: config)
        web.autoresizingMask = [.width, .height]
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        panel.contentView = web
        load()
        show()
        installHotkey()
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any], let op = body["op"] as? String else { return }
        if op == "pickRegion" {
            beginRegionPick()
            return
        }
        if op == "constellation" {
            handleConstellation(body)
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
        var req = URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        req.httpMethod = method
        if let payload = body["body"] as? String, method != "GET" {
            req.httpBody = Data(payload.utf8)
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        URLSession.shared.dataTask(with: req) { [weak self] data, response, error in
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let ok = error == nil && status >= 200 && status < 300
            let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
            let encoded = (try? JSONSerialization.data(withJSONObject: [text])).flatMap { String(data: $0, encoding: .utf8) } ?? "[\"{}\"]"
            DispatchQueue.main.async {
                self?.web.evaluateJavaScript("window.__starfallBridgeReply && window.__starfallBridgeReply(\(id), \(ok ? "true" : "false"), \(status), (\(encoded))[0])", completionHandler: nil)
            }
        }.resume()
    }

    private func beginRegionPick() {
        picker?.orderOut(nil)
        picker = nil
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.main
        guard let target = screen else { return }
        let primaryHeight = NSScreen.screens.first?.frame.height ?? target.frame.height
        panel.orderOut(nil)
        let overlay = RegionPickerPanel(
            contentRect: target.frame,
            styleMask: [.borderless],
            backing: .buffered, defer: false)
        overlay.isOpaque = false
        overlay.backgroundColor = .clear
        overlay.hasShadow = false
        overlay.level = .screenSaver
        overlay.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        overlay.isReleasedWhenClosed = false
        let view = RegionOverlayView(frame: NSRect(origin: .zero, size: target.frame.size))
        view.onComplete = { [weak self] localRect in
            guard let self else { return }
            self.picker?.orderOut(nil)
            self.picker = nil
            if let localRect {
                let globalRect = NSRect(
                    x: target.frame.origin.x + localRect.origin.x,
                    y: target.frame.origin.y + localRect.origin.y,
                    width: localRect.width,
                    height: localRect.height
                )
                self.show(at: NSPoint(x: globalRect.minX, y: globalRect.minY))
                let region = ScreenRegion.fromAppKit(selection: globalRect, screenFrame: target.frame, primaryHeight: primaryHeight)
                self.web.evaluateJavaScript("window.__starfallRegionSelected && window.__starfallRegionSelected(\(region.json))", completionHandler: nil)
            } else {
                self.show()
                self.web.evaluateJavaScript("window.__starfallRegionCancelled && window.__starfallRegionCancelled()", completionHandler: nil)
            }
        }
        overlay.contentView = view
        picker = overlay
        NSApp.activate(ignoringOtherApps: true)
        overlay.makeKeyAndOrderFront(nil)
        overlay.makeFirstResponder(view)
        NSCursor.crosshair.set()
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
        monitors = [global, local].compactMap { $0 }
    }

    private func flagsChanged(_ event: NSEvent) {
        guard chord.update(keyCode: Int(event.keyCode), flags: event.modifierFlags.rawValue) else { return }
        if panel.isVisible {
            panel.orderOut(nil)
        } else {
            show()
        }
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

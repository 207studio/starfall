import AppKit
import Carbon.HIToolbox
import WebKit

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

    mutating func clear() { targets.removeAll() }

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
            guard self.anchor == nil, !self.selecting else { self.queried = nil; return }
            var previous = self.hovered
            previous?.observedAtMs = target?.observedAtMs ?? 0
            self.hovered = target
            if previous != target { self.needsDisplay = true }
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
                pill("영역 · \(Int(drag.width.rounded())) × \(Int(drag.height.rounded()))", at: NSPoint(x: drag.minX, y: drag.maxY + 6))
            } else if let hovered {
                let rect = hovered.bounds.localRect(in: screenFrame, primaryHeight: primaryHeight)
                outline(rect, color: .systemCyan)
                let detail = hovered.title == hovered.windowTitle ? "" : hovered.title
                let label = [hovered.appName, hovered.windowTitle, detail].filter { !$0.isEmpty }.joined(separator: " · ")
                pill(label, at: NSPoint(x: rect.minX, y: min(rect.maxY + 6, bounds.height - 122)))
            }
            pill("아무 곳에나 커서를 올리고 클릭해 선택하세요 · ⌘+클릭 추가 선택 · 드래그로 영역 지정 · ↵ 완료 · ESC 되돌리기", at: NSPoint(x: 0, y: bounds.maxY - 78), centered: true)
        }
        for (index, target) in targets.enumerated() {
            let rect = target.bounds.localRect(in: screenFrame, primaryHeight: primaryHeight)
            guard bounds.intersects(rect) else { continue }
            outline(rect, color: gold)
            pill(String(index + 1), at: NSPoint(x: rect.minX + 3, y: rect.maxY - 33))
        }
    }
}

final class HudPicker {
    var overlays: [HudPanel] = []
    var selection = SelectionStack()
    var savedSelection: SelectionStack?
    var hoverTimer: Timer?
}

extension HudController {
    func clearOverlays() {
        picker.hoverTimer?.invalidate()
        picker.hoverTimer = nil
        for overlay in picker.overlays {
            if let view = overlay.contentView as? InteractiveTargetPicker {
                view.onSelect = nil
                view.onFinish = nil
            }
            overlay.orderOut(nil)
            overlay.contentView = nil
        }
        picker.overlays.removeAll()
    }

    func updateOutlines() {
        if picker.selection.targets.isEmpty && picker.savedSelection == nil { clearOverlays() }
        for overlay in picker.overlays {
            (overlay.contentView as? InteractiveTargetPicker)?.targets = picker.selection.targets
        }
    }

    func sendTargets(preview: Bool) {
        web.evaluateJavaScript("window.__starfallTargets && window.__starfallTargets(\(picker.selection.json), \(preview))", completionHandler: nil)
    }

    func beginPick(fresh: Bool = false) {
        guard picker.savedSelection == nil, !agentRunning, !NSScreen.screens.isEmpty else { return }
        if fresh { picker.selection.clear() }
        rememberFocus()
        picker.savedSelection = picker.selection
        sendTargets(preview: true)
        panel.orderOut(nil)
        displayOverlays(interactive: true)
        picker.hoverTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 60, repeats: true) { [weak self] _ in
            self?.picker.overlays.forEach { ($0.contentView as? InteractiveTargetPicker)?.refreshHover() }
        }
    }

    func displayOverlays(interactive: Bool) {
        clearOverlays()
        guard let primary = NSScreen.screens.first, interactive || !picker.selection.targets.isEmpty else { return }
        for screen in NSScreen.screens {
            let overlay = HudPanel(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            overlay.animationBehavior = .none
            overlay.isOpaque = false
            overlay.backgroundColor = .clear
            overlay.hasShadow = false
            overlay.hidesOnDeactivate = false
            overlay.level = interactive ? .screenSaver : .floating
            overlay.collectionBehavior = Self.overlayCollectionBehavior
            overlay.ignoresMouseEvents = !interactive
            overlay.isReleasedWhenClosed = false
            let view = InteractiveTargetPicker(frame: NSRect(origin: .zero, size: screen.frame.size))
            view.screenFrame = screen.frame
            view.primaryHeight = primary.frame.height
            view.targets = picker.selection.targets
            if interactive {
                view.onSelect = { [weak self] target, keep in
                    guard let self else { return }
                    self.picker.selection.push(target)
                    if keep {
                        self.updateOutlines()
                        self.sendTargets(preview: true)
                    } else {
                        self.finishPick(commit: true)
                    }
                }
                view.onFinish = { [weak self] commit in
                    if commit { self?.finishPick(commit: true) } else { self?.escapePicker() }
                }
            }
            overlay.contentView = view
            picker.overlays.append(overlay)
            overlay.orderFrontRegardless()
            if interactive { overlay.makeFirstResponder(view) }
            if interactive && screen.frame.contains(NSEvent.mouseLocation) {
                overlay.makeKeyAndOrderFront(nil)
                view.refreshHover()
            }
        }
    }

    func finishPick(commit: Bool, restore: Bool = true) {
        guard let saved = picker.savedSelection else { return }
        picker.savedSelection = nil
        if !commit { picker.selection = saved }
        sendTargets(preview: false)
        NSCursor.arrow.set()
        if commit {
            displayOverlays(interactive: false)
            show()
        } else if restore {
            restoreFocus()
        } else {
            clearOverlays()
            panel.orderOut(nil)
        }
    }
}

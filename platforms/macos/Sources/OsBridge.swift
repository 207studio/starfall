import notify
import AppKit
import ApplicationServices
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers
import Vision

struct PermissionState: Codable, Equatable {
    var accessibility: Bool
    var screen_recording: Bool
    var input_monitoring: Bool
    var note: String
    var automation: Bool?
}

struct DisplayInfo: Codable {
    var id: UInt32 = 0
    var width_px: UInt32 = 1280
    var height_px: UInt32 = 800
    var width_pt = 1280.0
    var height_pt = 800.0
    var scale_factor = 1.0
    var origin_x: Int32 = 0
    var origin_y: Int32 = 0
}

struct UiNode: Codable {
    var id: String
    var role: String
    var title: String
    var value: String?
    var placeholder: String?
    var bounds: WireRect
    var enabled: Bool
    var focused: Bool
    var secure: Bool
    var actions: [String]
    var depth: UInt32
    var parent_id: String?
}

struct UiTreeSnapshot: Codable {
    var seq: UInt64 = 0
    var timestamp_ms: Int64 = 0
    var app_name = ""
    var app_pid: UInt32 = 0
    var window_id: UInt64 = 0
    var window_title = ""
    var window_bounds = WireRect(x: 0, y: 0, w: 0, h: 0)
    var display = DisplayInfo()
    var nodes: [UiNode] = []
    var content_hash = ""
}

struct ExecOutcome: Codable, Equatable {
    var ok: Bool
    var rung: String
    var detail: String
}

final class ReplyBox<T>: @unchecked Sendable { var value: T? }

@available(macOS 13.0, *)
final class LiveFrameStream: NSObject, SCStreamOutput, SCStreamDelegate {
    struct Frame {
        let buffer: CVPixelBuffer
        private let sample: CMSampleBuffer?
        let bounds: CGRect
        let hash: String
        let seq: UInt64
        let timestamp: TimeInterval

        init(buffer: CVPixelBuffer, sample: CMSampleBuffer? = nil, bounds: CGRect, hash: String, seq: UInt64, timestamp: TimeInterval) {
            self.buffer = buffer
            self.sample = sample
            self.bounds = bounds
            self.hash = hash
            self.seq = seq
            self.timestamp = timestamp
        }

        func image() -> CGImage? {
            LiveFrameStream.copyImage(buffer)
        }

        func image(cropping rect: CGRect) -> CGImage? {
            guard !rect.isEmpty, bounds.contains(rect) else { return nil }
            if rect == bounds { return LiveFrameStream.copyImage(buffer) }
            let bw = CGFloat(CVPixelBufferGetWidth(buffer)), bh = CGFloat(CVPixelBufferGetHeight(buffer))
            guard bounds.width > 0, bounds.height > 0, bw > 0, bh > 0 else { return nil }
            let sx = bw / bounds.width, sy = bh / bounds.height
            let pixels = CGRect(x: (rect.minX - bounds.minX) * sx, y: (rect.minY - bounds.minY) * sy,
                                width: rect.width * sx, height: rect.height * sy).integral
            return LiveFrameStream.copyImage(buffer, crop: pixels)
        }

        func digest(in window: CGRect) -> String {
            guard !window.isEmpty, bounds.contains(window), window != bounds else { return hash }
            let bw = CGFloat(CVPixelBufferGetWidth(buffer)), bh = CGFloat(CVPixelBufferGetHeight(buffer))
            guard bounds.width > 0, bounds.height > 0, bw > 0, bh > 0 else { return hash }
            let sx = bw / bounds.width, sy = bh / bounds.height
            let pixels = CGRect(x: (window.minX - bounds.minX) * sx, y: (window.minY - bounds.minY) * sy,
                                width: window.width * sx, height: window.height * sy).integral
            return OsBridge.frameHash(buffer, crop: pixels) ?? hash
        }
    }

    static let shared = LiveFrameStream()
    private let queue = DispatchQueue(label: "starfall.frames", qos: .userInitiated, autoreleaseFrequency: .workItem)
    private let condition = NSCondition()
    private let lock = NSLock()
    private var latest: Frame?
    private var sequence: UInt64 = 0
    private var stream: SCStream?
    private var starting = false
    private var generation: UInt64 = 0
    private var bounds = CGRect.zero

    private func fresh(after seq: UInt64) -> Frame? {
        lock.withLock {
            guard let latest, latest.seq > seq else { return nil }
            return latest
        }
    }

    func currentFrame() -> Frame? {
        condition.withLock {
            guard stream != nil else { return nil }
            return lock.withLock { latest }
        }
    }

    func stop() {
        let active: SCStream? = condition.withLock {
            let current = stream
            stream = nil
            starting = false
            generation &+= 1
            lock.withLock { latest = nil }
            condition.broadcast()
            return current
        }
        active?.stopCapture { _ in }
    }

    func latestFrame(waitMs: Double, after seq: UInt64 = 0) -> Frame? {
        if let frame = fresh(after: seq) { return frame }
        let end = Date(timeIntervalSinceNow: waitMs / 1000)
        condition.lock()
        defer { condition.unlock() }
        if stream == nil && !starting && seq == 0 {
            guard CGPreflightScreenCaptureAccess() else { return nil }
            starting = true
            let gen = generation
            queue.async { self.start(generation: gen) }
        }
        while starting || stream != nil {
            if let frame = fresh(after: seq) { return frame }
            if !condition.wait(until: end) { break }
        }
        return fresh(after: seq)
    }

    private func start(generation gen: UInt64) {
        SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: false) { content, _ in
            guard let content, let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }),
                  !display.frame.isEmpty else {
                self.reset(nil, generation: gen)
                return
            }
            let filter = SCContentFilter(display: display, excludingWindows: OsBridge.excludedWindows(content))
            let config = SCStreamConfiguration()
            config.minimumFrameInterval = CMTime(value: 1, timescale: 10)
            config.queueDepth = 3
            config.showsCursor = false
            config.pixelFormat = kCVPixelFormatType_32BGRA
            config.width = max(1, min(1920, Int(display.frame.width)))
            config.height = max(1, Int((display.frame.height * CGFloat(config.width) / display.frame.width).rounded()))
            let next = SCStream(filter: filter, configuration: config, delegate: self)
            do {
                try next.addStreamOutput(self, type: .screen, sampleHandlerQueue: self.queue)
            } catch {
                self.reset(nil, generation: gen)
                return
            }
            let shouldStart = self.condition.withLock { () -> Bool in
                guard self.generation == gen else { return false }
                self.stream = next
                self.bounds = display.frame
                self.starting = false
                return true
            }
            guard shouldStart else { return }
            next.startCapture { error in
                if error != nil { self.reset(next) }
            }
        }
    }

    private func reset(_ stopped: SCStream?, generation gen: UInt64? = nil) {
        condition.withLock {
            if let gen, self.generation != gen { return }
            guard stream === stopped else { return }
            stream = nil
            starting = false
            lock.withLock { latest = nil }
            condition.broadcast()
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        reset(stream)
    }

    static func copyImage(_ buffer: CVPixelBuffer, crop: CGRect? = nil) -> CGImage? {
        guard CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        let width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer)
        let info = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue
        guard let source = CVPixelBufferGetBaseAddress(buffer), width > 0, height > 0, stride >= width * 4 else { return nil }
        if let crop {
            let x = max(0, min(width - 1, Int(crop.minX)))
            let y = max(0, min(height - 1, Int(crop.minY)))
            let cw = min(width - x, max(0, Int(crop.width)))
            let ch = min(height - y, max(0, Int(crop.height)))
            guard cw > 0, ch > 0 else { return nil }
            let dstStride = cw * 4
            guard let context = CGContext(data: nil, width: cw, height: ch,
                                          bitsPerComponent: 8, bytesPerRow: dstStride, space: CGColorSpaceCreateDeviceRGB(),
                                          bitmapInfo: info), let data = context.data else { return nil }
            for row in 0..<ch {
                memcpy(data.advanced(by: row * dstStride), source.advanced(by: (y + row) * stride + x * 4), dstStride)
            }
            return context.makeImage()
        }
        guard let context = CGContext(data: nil, width: width, height: height,
                                      bitsPerComponent: 8, bytesPerRow: stride, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: info), let data = context.data else { return nil }
        memcpy(data, source, stride * height)
        return context.makeImage()
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let info = attachments.first,
              info[.status] as? Int == SCFrameStatus.complete.rawValue else { return }
        let hasLatest = lock.withLock { latest != nil }
        if hasLatest, let dirty = info[.dirtyRects] as? [Any] {
            let changed = dirty.contains { entry in
                guard let dict = entry as? NSDictionary,
                      let rect = CGRect(dictionaryRepresentation: dict) else { return true }
                return !rect.isEmpty
            }
            if !changed { return }
        }
        guard let buffer = sampleBuffer.imageBuffer,
              let hash = OsBridge.frameHash(buffer) else { return }
        condition.withLock {
            guard self.stream === stream else { return }
            lock.withLock {
                sequence &+= 1
                latest = Frame(buffer: buffer, sample: sampleBuffer, bounds: bounds, hash: hash, seq: sequence, timestamp: Date().timeIntervalSince1970)
            }
            condition.broadcast()
        }
    }
}

enum OsBridge {
    static let inputMarker: Int64 = 0x5354415246414C4C
    static let commands = ["permissions", "observe", "open-app"]

    static func run(_ arguments: [String]) -> Int32 {
        switch arguments.first {
        case "permissions" where arguments.count == 1:
            return emit(permissions())
        case "observe" where arguments.count == 1:
            guard AXIsProcessTrusted() else { return fail("accessibility permission required") }
            guard let snapshot = observe() else { return fail("no focused application") }
            return emit(snapshot)
        case "open-app" where arguments.count == 2:
            let outcome = openApp(arguments[1])
            let code = emit(outcome)
            return outcome.ok ? code : 1
        default:
            return fail("usage: starfall-hud permissions | observe | open-app <name|bundle-id>")
        }
    }

    private static func fail(_ message: String) -> Int32 {
        FileHandle.standardError.write(Data("starfall-hud: \(message)\n".utf8))
        return 1
    }

    private static func emit<T: Encodable>(_ value: T) -> Int32 {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(value) else { return fail("encoding failed") }
        print(String(decoding: data, as: UTF8.self))
        return 0
    }

    static func permissions(automation: Bool? = nil) -> PermissionState {
        let accessibility = AXIsProcessTrusted()
        let screen = CGPreflightScreenCaptureAccess()
        let input = CGPreflightListenEventAccess()
        let missing = [accessibility ? nil : "Accessibility", screen ? nil : "Screen Recording"].compactMap { $0 }
        return PermissionState(
            accessibility: accessibility, screen_recording: screen, input_monitoring: input,
            note: missing.isEmpty ? "" : "Grant \(missing.joined(separator: " and ")) in System Settings > Privacy & Security", automation: automation)
    }

    static func attribute(_ element: AXUIElement, _ name: String) -> (AXError, CFTypeRef?) {
        var value: CFTypeRef?
        let error = AXUIElementCopyAttributeValue(element, name as CFString, &value)
        return (error, error == .success ? value : nil)
    }

    static func unpackAttribute(_ raw: AnyObject) -> (AXError, CFTypeRef?) {
        if raw === kCFNull { return (.noValue, nil) }
        if CFGetTypeID(raw) == AXValueGetTypeID() {
            let value = raw as! AXValue
            if AXValueGetType(value) == .axError {
                var error = AXError.failure
                AXValueGetValue(value, .axError, &error)
                return (error, nil)
            }
        }
        return (.success, raw)
    }

    static func attributes(_ element: AXUIElement, _ names: [String]) -> [(AXError, CFTypeRef?)] {
        var values: CFArray?
        let error = AXUIElementCopyMultipleAttributeValues(element, names as CFArray, [], &values)
        if error == .success, let list = values as? [AnyObject], list.count == names.count {
            return list.map(unpackAttribute)
        }
        if error == .notImplemented {
            return names.map { attribute(element, $0) }
        }
        return Array(repeating: (error, nil), count: names.count)
    }

    static func stringValue(_ value: CFTypeRef?) -> String? {
        if let string = value as? String { return String(string.prefix(500)) }
        if let number = value as? NSNumber { return number.stringValue }
        return nil
    }

    static func text(_ element: AXUIElement, _ name: String) -> String? {
        stringValue(attribute(element, name).1)
    }

    static func element(_ source: AXUIElement, _ name: String) -> AXUIElement? {
        guard let value = attribute(source, name).1, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    static func rectFromAttributes(position: CFTypeRef?, size rawSize: CFTypeRef?) -> WireRect {
        var point = CGPoint.zero
        var size = CGSize.zero
        if let position, CFGetTypeID(position) == AXValueGetTypeID() {
            AXValueGetValue(position as! AXValue, .cgPoint, &point)
        }
        if let rawSize, CFGetTypeID(rawSize) == AXValueGetTypeID() {
            AXValueGetValue(rawSize as! AXValue, .cgSize, &size)
        }
        func held(_ v: CGFloat) -> CGFloat { v.isFinite ? min(max(v, -1_000_000), 1_000_000) : 0 }
        return WireRect(
            x: Int32(held(point.x)), y: Int32(held(point.y)),
            w: UInt32(max(0, held(size.width))), h: UInt32(max(0, held(size.height))))
    }

    static func bounds(_ element: AXUIElement) -> WireRect {
        let vals = attributes(element, ["AXPosition", "AXSize"])
        return rectFromAttributes(position: vals[0].1, size: vals[1].1)
    }

    static func isSecure(role: String, subrole: String?, subroleUnknown: Bool) -> Bool {
        role == "AXSecureTextField" || subrole == "AXSecureTextField"
            || (subroleUnknown && ["AXTextField", "AXTextArea", ""].contains(role))
    }

    static func uiRole(_ role: String, _ subrole: String?) -> String {
        if role == "AXSearchField" || subrole == "AXSearchField" { return "search_field" }
        switch role {
        case "AXWindow": return subrole == "AXDialog" ? "dialog" : "window"
        case "AXSheet", "AXPopover": return "dialog"
        case "AXButton", "AXPopUpButton", "AXMenuButton": return "button"
        case "AXTextField", "AXSecureTextField": return "text_field"
        case "AXTextArea": return "text_area"
        case "AXLink": return "link"
        case "AXMenuItem", "AXMenuBarItem": return "menu_item"
        case "AXTab": return "tab"
        case "AXCheckBox": return "check_box"
        case "AXRadioButton": return "radio_button"
        case "AXComboBox": return "combo_box"
        case "AXList", "AXTable", "AXOutline": return "list"
        case "AXRow", "AXListItem": return "list_item"
        case "AXStaticText": return "static_text"
        case "AXImage": return "image"
        case "AXGroup", "AXRadioGroup", "AXSplitGroup", "AXTabGroup": return "group"
        case "AXScrollArea": return "scroll_area"
        case "AXToolbar": return "toolbar"
        default: return "unknown"
        }
    }

    static func node(_ element: AXUIElement, id: String, parent: String?, depth: UInt32, knownFocused: Bool? = nil) -> UiNode {
        var keys = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPlaceholderValue", "AXHelp", "AXPosition", "AXSize", "AXEnabled"]
        if knownFocused == nil { keys.append("AXFocused") }
        let vals = attributes(element, keys)
        let role = stringValue(vals[0].1) ?? ""
        let (error, rawSubrole) = vals[1]
        let subrole = rawSubrole as? String
        let unknown = error != .success && error != .noValue && error != .attributeUnsupported
        let secure = isSecure(role: role, subrole: subrole, subroleUnknown: unknown)
        let placeholder = stringValue(vals[4].1)
        let title = [stringValue(vals[2].1), stringValue(vals[3].1), placeholder, stringValue(vals[5].1)]
            .compactMap { $0 }.first { !$0.isEmpty } ?? ""
        var names: CFArray?
        AXUIElementCopyActionNames(element, &names)
        let focused = knownFocused ?? ((vals[9].1 as? Bool) ?? false)
        return UiNode(
            id: id, role: uiRole(role, subrole), title: title,
            value: secure ? nil : text(element, "AXValue"),
            placeholder: placeholder,
            bounds: rectFromAttributes(position: vals[6].1, size: vals[7].1),
            enabled: (vals[8].1 as? Bool) ?? true,
            focused: focused,
            secure: secure, actions: (names as? [String]) ?? [], depth: depth, parent_id: parent)
    }

    static func displayInfo(for window: WireRect) -> DisplayInfo {
        var id = CGMainDisplayID()
        var found = CGDirectDisplayID()
        var count: UInt32 = 0
        if CGGetDisplaysWithRect(CGRect(window), 1, &found, &count) == .success, count > 0 { id = found }
        let frame = CGDisplayBounds(id)
        let mode = CGDisplayCopyDisplayMode(id)
        let width = mode?.pixelWidth ?? CGDisplayPixelsWide(id)
        let height = mode?.pixelHeight ?? CGDisplayPixelsHigh(id)
        return DisplayInfo(
            id: id, width_px: UInt32(width), height_px: UInt32(height),
            width_pt: frame.width, height_pt: frame.height,
            scale_factor: frame.width > 0 ? Double(width) / frame.width : 1,
            origin_x: Int32(frame.minX), origin_y: Int32(frame.minY))
    }

    static func observe(maxNodes: Int = 400, seconds: Double = 5) -> UiTreeSnapshot? {
        let system = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(system, 0.5)
        var pid: pid_t = 0
        if let focused = element(system, "AXFocusedApplication") { AXUIElementGetPid(focused, &pid) }
        if pid <= 0 { pid = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0 }
        guard pid > 0 else { return nil }
        let app = AXUIElementCreateApplication(pid)
        let window = activeWindow(app)
        let roots = [window ?? app]
        var snapshot = UiTreeSnapshot()
        snapshot.timestamp_ms = Int64(Date().timeIntervalSince1970 * 1000)
        snapshot.app_pid = UInt32(pid)
        snapshot.app_name = NSRunningApplication(processIdentifier: pid)?.localizedName ?? ""
        identifyWindow(&snapshot, window: window)
        snapshot.display = displayInfo(for: snapshot.window_bounds)
        var pending: [(AXUIElement, String?, UInt32)] = roots.map { ($0, nil, 0) }
        let deadline = Date().addingTimeInterval(seconds)
        var next = 0
        while next < pending.count && snapshot.nodes.count < maxNodes && Date() < deadline {
            let (current, parent, depth) = pending[next]
            next += 1
            let found = node(current, id: "@e\(snapshot.nodes.count + 1)", parent: parent, depth: depth)
            snapshot.nodes.append(found)
            if found.secure { continue }
            let children = (attribute(current, "AXChildren").1 as? [AXUIElement]) ?? []
            let room = max(0, maxNodes - pending.count)
            pending += children.filter { child in !roots.contains { CFEqual($0, child) } }
                .prefix(room).map { ($0, found.id, depth + 1) }
        }
        appendOCR(to: &snapshot)
        return snapshot
    }

    static func namesAnApp(_ raw: String) -> Bool {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return !name.isEmpty && !name.hasPrefix("-") && !name.contains("/")
    }

    private static func locate(_ name: String) -> URL? {
        let workspace = NSWorkspace.shared
        if name.contains("."), let url = workspace.urlForApplication(withBundleIdentifier: name) { return url }
        let wanted = (name.lowercased().hasSuffix(".app") ? String(name.dropLast(4)) : name).lowercased()
        let running = workspace.runningApplications.first {
            $0.activationPolicy == .regular && $0.localizedName?.lowercased() == wanted
        }
        if let url = running?.bundleURL { return url }
        let home = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Applications").path
        for folder in ["/Applications", "/System/Applications", "/System/Applications/Utilities", "/Applications/Utilities", "/System/Library/CoreServices", home] {
            let entries = (try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? []
            if let match = entries.first(where: { $0.lowercased() == wanted + ".app" }) {
                return URL(fileURLWithPath: folder).appendingPathComponent(match)
            }
        }
        return nil
    }

    static func openApp(_ raw: String) -> ExecOutcome {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        func outcome(_ ok: Bool, _ detail: String) -> ExecOutcome {
            ExecOutcome(ok: ok, rung: "post_to_pid", detail: detail)
        }
        guard namesAnApp(name) else { return outcome(false, "blocked: not an application name") }
        guard let url = locate(name) else { return outcome(false, "application not found: \(name)") }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        var result: ExecOutcome?
        NSWorkspace.shared.openApplication(at: url, configuration: configuration) { _, error in
            let done = error.map { outcome(false, $0.localizedDescription) } ?? outcome(true, "opened \(name)")
            DispatchQueue.main.async { result = done }
        }
        let deadline = Date().addingTimeInterval(10)
        while result == nil && Date() < deadline {
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.05))
        }
        return result ?? outcome(false, "timed out opening \(name)")
    }
}

struct BridgeElement {
    var element: AXUIElement
    var node: UiNode
}

extension OsBridge {
    static let interactiveRoles: Set<String> = [
        "button", "text_field", "text_area", "search_field", "link", "menu_item", "tab",
        "check_box", "radio_button", "combo_box", "list_item",
    ]

    static func fnv1a(_ data: Data) -> String {
        var hash: UInt64 = 0xcbf29ce484222325
        for byte in data {
            hash ^= UInt64(byte)
            hash = hash &* 0x100000001b3
        }
        let hex = String(hash, radix: 16)
        return String(repeating: "0", count: 16 - hex.count) + hex
    }

    static func nodeKey(pid: pid_t, node: UiNode, identifier: String, depth: UInt32) -> String {
        let b = node.bounds
        let parts = ["\(pid)", node.role, node.title, identifier, "\(b.x),\(b.y),\(b.w),\(b.h)", "\(depth)"]
        return "@e" + String(fnv1a(Data(parts.joined(separator: "\u{1f}").utf8)).prefix(10))
    }

    private static let chromiumLock = NSLock()
    private static var chromiumCache: [pid_t: (bundlePath: String?, result: Bool)] = [:]
    static let pureContainerAxRoles: Set<String> = [
        "AXGroup", "AXScrollArea", "AXSplitGroup", "AXTabGroup", "AXRadioGroup",
        "AXWebArea", "AXLayoutArea", "AXToolbar",
    ]

    static func isChromium(_ app: NSRunningApplication) -> Bool {
        let pid = app.processIdentifier
        let bundlePath = app.bundleURL?.path
        if let cached = chromiumLock.withLock({ chromiumCache[pid] }), cached.bundlePath == bundlePath {
            return cached.result
        }
        let id = (app.bundleIdentifier ?? "").lowercased()
        let result: Bool
        if ["com.google.chrome", "org.chromium", "com.microsoft.edgemac", "com.brave.browser", "com.vivaldi", "company.thebrowser"]
            .contains(where: { id.hasPrefix($0) }) {
            result = true
        } else if let frameworks = app.bundleURL?.appendingPathComponent("Contents/Frameworks").path {
            let entries = (try? FileManager.default.contentsOfDirectory(atPath: frameworks)) ?? []
            result = entries.contains { name in
                ["Electron Framework", "Chromium", "Chrome Framework", "Edge Framework", "Brave Browser Framework"]
                    .contains { name.contains($0) }
            }
        } else {
            result = false
        }
        chromiumLock.withLock {
            if chromiumCache.count > 256 { chromiumCache.removeAll(keepingCapacity: true) }
            chromiumCache[pid] = (bundlePath, result)
        }
        return result
    }

    static func enhanceChromium(_ running: NSRunningApplication) -> Bool {
        let app = AXUIElementCreateApplication(running.processIdentifier)
        guard isChromium(running), (attribute(app, "AXEnhancedUserInterface").1 as? Bool) != true else { return false }
        AXUIElementSetAttributeValue(app, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
        AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        usleep(300_000)
        return true
    }

    static func insideSecureField(_ target: AXUIElement) -> Bool {
        var current = target
        for _ in 0..<8 {
            guard let parent = element(current, "AXParent") else { return false }
            if isSecure(role: text(parent, "AXRole") ?? "-", subrole: text(parent, "AXSubrole"), subroleUnknown: false) {
                return true
            }
            current = parent
        }
        return false
    }

    static func trim(_ entries: [BridgeElement], to limit: Int) -> [BridgeElement] {
        guard entries.count > limit else { return entries }
        func tier(_ node: UiNode) -> Int {
            if node.depth == 0 || node.secure || node.focused { return 0 }
            if interactiveRoles.contains(node.role) { return 1 }
            return ["group", "unknown", "scroll_area"].contains(node.role) ? 3 : 2
        }
        let tiers = entries.map { tier($0.node) }
        let ranked = (0...3).flatMap { wanted in entries.indices.filter { tiers[$0] == wanted } }
        let kept = Set(ranked.prefix(limit))
        var parents: [String: String?] = [:]
        for entry in entries { parents[entry.node.id] = entry.node.parent_id }
        let ids = Set(kept.map { entries[$0].node.id })
        return kept.sorted().map { index in
            var entry = entries[index]
            var parent = entry.node.parent_id
            while let id = parent, !ids.contains(id) { parent = parents[id] ?? nil }
            entry.node.parent_id = parent
            return entry
        }
    }

    static func focusedElement(pid: pid_t, window: AXUIElement?) -> AXUIElement? {
        if let focused = element(AXUIElementCreateApplication(pid), "AXFocusedUIElement") { return focused }
        guard let focused = element(AXUIElementCreateSystemWide(), "AXFocusedUIElement") else { return nil }
        var owner: pid_t = 0
        AXUIElementGetPid(focused, &owner)
        if owner == pid { return focused }
        guard let window, let host = element(focused, "AXWindow"), CFEqual(host, window) else { return nil }
        return focused
    }

    static func anchor(_ target: AXUIElement, in found: [BridgeElement],
                       parent: (AXUIElement) -> AXUIElement? = { element($0, "AXParent") }) -> (id: String?, depth: UInt32) {
        var current = target
        for hops in 1...UInt32(64) {
            guard let next = parent(current) else { break }
            if let match = found.first(where: { CFEqual($0.element, next) }) { return (match.node.id, match.node.depth + hops) }
            current = next
        }
        return (found.first?.node.id, (found.first?.node.depth ?? 0) + 1)
    }

    static func collect(maxNodes: Int = 200, maxVisited: Int = 2500, seconds: Double = 1.5) -> (UiTreeSnapshot, [BridgeElement])? {
        AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), 0.5)
        guard let running = NSWorkspace.shared.frontmostApplication, running.processIdentifier > 0 else { return nil }
        let pid = running.processIdentifier
        let app = AXUIElementCreateApplication(pid)
        _ = enhanceChromium(running)
        let window = activeWindow(app)
        let focused = focusedElement(pid: pid, window: window)
        let roots = [window ?? app]
        var snapshot = UiTreeSnapshot()
        snapshot.timestamp_ms = Int64(Date().timeIntervalSince1970 * 1000)
        snapshot.seq = UInt64(max(0, snapshot.timestamp_ms))
        snapshot.app_pid = UInt32(pid)
        snapshot.app_name = running.localizedName ?? ""
        identifyWindow(&snapshot, window: window)
        snapshot.display = displayInfo(for: snapshot.window_bounds)
        var found: [BridgeElement] = []
        var seen: [String: Int] = [:]
        var pending: [(AXUIElement, String?, UInt32)] = roots.map { ($0, nil, 0) }
        let deadline = Date().addingTimeInterval(seconds)
        var next = 0
        var reached = false
        func keep(_ element: AXUIElement, _ entry: inout UiNode, identifier: String) {
            let key = nodeKey(pid: pid, node: entry, identifier: identifier, depth: entry.depth)
            let count = (seen[key] ?? 0) + 1
            seen[key] = count
            entry.id = count == 1 ? key : "\(key)-\(count)"
            found.append(BridgeElement(element: element, node: entry))
        }
        let probeKeys = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXChildren"]
        let detailKeys = ["AXPlaceholderValue", "AXHelp", "AXValue", "AXPosition", "AXSize", "AXEnabled", "AXIdentifier"]
        let detailKeysWithFocused = detailKeys + ["AXFocused"]
        let secureKeys = ["AXPosition", "AXSize", "AXEnabled", "AXIdentifier"]
        let secureKeysWithFocused = secureKeys + ["AXFocused"]
        while next < pending.count && next < maxVisited && Date() < deadline {
            let (current, parent, depth) = pending[next]
            next += 1
            let probe = attributes(current, probeKeys)
            let rawRole = stringValue(probe[0].1) ?? ""
            let (subErr, rawSub) = probe[1]
            let subrole = rawSub as? String
            let unknown = subErr != .success && subErr != .noValue && subErr != .attributeUnsupported
            let secure = isSecure(role: rawRole, subrole: subrole, subroleUnknown: unknown)
            let axTitle = stringValue(probe[2].1)
            let axDesc = stringValue(probe[3].1)
            let children = secure ? [] : ((probe[4].1 as? [AXUIElement]) ?? [])
            let matchedFocused = focused.map { CFEqual($0, current) }
            let isFocused = matchedFocused ?? false
            if isFocused { reached = true }
            var nearest = parent
            let skipContainer = depth > 0 && !isFocused && !secure && pureContainerAxRoles.contains(rawRole)
                && (axTitle ?? "").isEmpty && (axDesc ?? "").isEmpty
            if !skipContainer {
                let mappedRole = uiRole(rawRole, subrole)
                if secure {
                    let details = attributes(current, matchedFocused == nil ? secureKeysWithFocused : secureKeys)
                    let nodeFocused = matchedFocused ?? ((details[4].1 as? Bool) ?? false)
                    let title = [axTitle, axDesc].compactMap { $0 }.first { !$0.isEmpty } ?? ""
                    var names: CFArray?
                    AXUIElementCopyActionNames(current, &names)
                    var entry = UiNode(
                        id: "", role: mappedRole, title: title, value: nil, placeholder: nil,
                        bounds: rectFromAttributes(position: details[0].1, size: details[1].1),
                        enabled: (details[2].1 as? Bool) ?? true, focused: nodeFocused,
                        secure: true, actions: (names as? [String]) ?? [], depth: depth, parent_id: parent)
                    keep(current, &entry, identifier: stringValue(details[3].1) ?? "")
                    nearest = entry.id
                } else {
                    let details = attributes(current, matchedFocused == nil ? detailKeysWithFocused : detailKeys)
                    let placeholder = stringValue(details[0].1)
                    let title = [axTitle, axDesc, placeholder, stringValue(details[1].1)]
                        .compactMap { $0 }.first { !$0.isEmpty } ?? ""
                    let value = stringValue(details[2].1)
                    let nodeFocused = matchedFocused ?? ((details[7].1 as? Bool) ?? false)
                    let labeled = !title.isEmpty || !(value ?? "").isEmpty
                    if depth == 0 || nodeFocused || interactiveRoles.contains(mappedRole) || labeled {
                        var names: CFArray?
                        AXUIElementCopyActionNames(current, &names)
                        var entry = UiNode(
                            id: "", role: mappedRole, title: title, value: value, placeholder: placeholder,
                            bounds: rectFromAttributes(position: details[3].1, size: details[4].1),
                            enabled: (details[5].1 as? Bool) ?? true, focused: nodeFocused,
                            secure: false, actions: (names as? [String]) ?? [], depth: depth, parent_id: parent)
                        keep(current, &entry, identifier: stringValue(details[6].1) ?? "")
                        nearest = entry.id
                    }
                }
            }
            if secure { continue }
            let room = max(0, maxVisited - pending.count)
            pending += children.filter { child in !roots.contains { CFEqual($0, child) } }
                .prefix(room).map { ($0, nearest, depth + 1) }
        }
        if let focused, !reached, !insideSecureField(focused) {
            let (parent, depth) = anchor(focused, in: found)
            var entry = node(focused, id: "", parent: parent, depth: depth, knownFocused: true)
            keep(focused, &entry, identifier: text(focused, "AXIdentifier") ?? "")
        }
        found = trim(found, to: maxNodes)
        snapshot.nodes = found.map(\.node)
        appendOCR(to: &snapshot)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        snapshot.content_hash = fnv1a((try? encoder.encode(snapshot.nodes)) ?? Data())
        return (snapshot, found)
    }
}

extension WireRect {
    var quartzRect: CGRect {
        CGRect(x: Int(x), y: Int(y), width: Int(w), height: Int(h))
    }
}

extension OsBridge {
    static func visibleWindows() -> [[String: Any]] {
        CGWindowListCopyWindowInfo(.optionOnScreenOnly, kCGNullWindowID) as? [[String: Any]] ?? []
    }

    static func activeWindow(_ app: AXUIElement) -> AXUIElement? {
        element(app, "AXFocusedWindow") ?? element(app, "AXMainWindow") ?? (attribute(app, "AXWindows").1 as? [AXUIElement])?.first
    }

    static func identifyWindow(_ snapshot: inout UiTreeSnapshot, window: AXUIElement?, windows: [[String: Any]] = visibleWindows()) {
        let pid = pid_t(snapshot.app_pid)
        if let window {
            snapshot.window_title = text(window, "AXTitle") ?? ""
            snapshot.window_bounds = bounds(window)
            if !snapshot.window_bounds.quartzRect.isEmpty {
                snapshot.window_id = windowID(pid: pid, bounds: snapshot.window_bounds, title: snapshot.window_title, windows: windows)
                return
            }
        }
        for info in windows {
            guard info[kCGWindowOwnerPID as String] as? pid_t == pid, info[kCGWindowLayer as String] as? Int == 0,
                  let raw = info[kCGWindowBounds as String] as? [String: Any],
                  let box = CGRect(dictionaryRepresentation: raw as CFDictionary), !box.isEmpty else { continue }
            snapshot.window_bounds = WireRect(x: Int32(box.minX), y: Int32(box.minY), w: UInt32(box.width), h: UInt32(box.height))
            snapshot.window_id = (info[kCGWindowNumber as String] as? NSNumber)?.uint64Value ?? 0
            if snapshot.window_title.isEmpty { snapshot.window_title = info[kCGWindowName as String] as? String ?? "" }
            return
        }
    }

    static func activeWindowMatches(_ snapshot: UiTreeSnapshot, point: CGPoint? = nil) -> Bool {
        guard let running = NSWorkspace.shared.frontmostApplication,
              running.processIdentifier == pid_t(snapshot.app_pid),
              running.localizedName == snapshot.app_name else { return false }
        let pid = running.processIdentifier
        let app = AXUIElementCreateApplication(pid)
        let windows = visibleWindows()
        var current = UiTreeSnapshot(app_pid: snapshot.app_pid)
        identifyWindow(&current, window: activeWindow(app), windows: windows)
        guard current.window_title == snapshot.window_title, current.window_bounds == snapshot.window_bounds,
              snapshot.window_id == 0 || current.window_id == snapshot.window_id else { return false }
        guard let point else { return true }
        guard snapshot.window_bounds.quartzRect.contains(point) else { return false }
        for info in windows {
            guard info[kCGWindowLayer as String] as? Int == 0,
                  let raw = info[kCGWindowBounds as String] as? [String: Any],
                  let rect = CGRect(dictionaryRepresentation: raw as CFDictionary), rect.contains(point) else { continue }
            return info[kCGWindowOwnerPID as String] as? pid_t == pid &&
                (snapshot.window_id == 0 || (info[kCGWindowNumber as String] as? NSNumber)?.uint64Value == snapshot.window_id)
        }
        return false
    }

    static func windowID(pid: pid_t, bounds: WireRect, title: String, windows: [[String: Any]] = visibleWindows()) -> UInt64 {
        let matches = windows.filter { info in
            guard info[kCGWindowOwnerPID as String] as? pid_t == pid,
                  let raw = info[kCGWindowBounds as String] as? [String: Any],
                  let rect = CGRect(dictionaryRepresentation: raw as CFDictionary) else { return false }
            let box = bounds.quartzRect
            return abs(rect.minX - box.minX) <= 1 && abs(rect.minY - box.minY) <= 1 &&
                abs(rect.width - box.width) <= 1 && abs(rect.height - box.height) <= 1
        }
        let best = matches.first { $0[kCGWindowName as String] as? String == title } ?? matches.first
        return (best?[kCGWindowNumber as String] as? NSNumber)?.uint64Value ?? 0
    }

    static func isOverlay(pid: pid_t, name: String, ownPID: pid_t = getpid()) -> Bool {
        pid == ownPID || ["starfall-hud", "starfall-overlay"].contains(name.lowercased())
    }

    static func captureIDs(_ windows: [[String: Any]], ownPID: pid_t = getpid()) -> [CGWindowID] {
        windows.compactMap { info in
            guard let pid = info[kCGWindowOwnerPID as String] as? pid_t,
                  let name = info[kCGWindowOwnerName as String] as? String,
                  !isOverlay(pid: pid, name: name, ownPID: ownPID) else { return nil }
            return info[kCGWindowNumber as String] as? CGWindowID
        }
    }

    static func bounded<T>(until deadline: DispatchTime, _ start: @escaping (@escaping (T?) -> Void) -> Void) -> T? {
        let box = ReplyBox<T>()
        let done = DispatchSemaphore(value: 0)
        DispatchQueue.global(qos: .userInitiated).async {
            start { value in
                box.value = value
                done.signal()
            }
        }
        return done.wait(timeout: deadline) == .success ? box.value : nil
    }

    static func compose(_ pieces: [(image: CGImage, area: CGRect)], into rect: CGRect, scale: CGFloat) -> CGImage? {
        if pieces.count == 1, pieces[0].area == rect { return pieces[0].image }
        guard !pieces.isEmpty, let context = CGContext(
            data: nil, width: max(1, Int((rect.width * scale).rounded())), height: max(1, Int((rect.height * scale).rounded())),
            bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        for (image, area) in pieces {
            context.draw(image, in: CGRect(x: (area.minX - rect.minX) * scale, y: (rect.maxY - area.maxY) * scale,
                                           width: area.width * scale, height: area.height * scale))
        }
        return context.makeImage()
    }

    static func excludedWindows(_ content: SCShareableContent, ownPID: pid_t = getpid()) -> [SCWindow] {
        let windows = visibleWindows()
        let listed = Set(windows.compactMap { $0[kCGWindowNumber as String] as? CGWindowID }).subtracting(captureIDs(windows, ownPID: ownPID))
        return content.windows.filter { window in
            listed.contains(window.windowID) || window.owningApplication.map { isOverlay(pid: $0.processID, name: $0.applicationName, ownPID: ownPID) } == true
        }
    }

    @available(macOS 14.0, *)
    private static func screenshot(_ rect: CGRect, nominal: Bool, deadline: DispatchTime, ownPID: pid_t = getpid()) -> CGImage? {
        guard let content: SCShareableContent = bounded(until: deadline, { reply in
            SCShareableContent.getExcludingDesktopWindows(false, onScreenWindowsOnly: true) { content, _ in reply(content) }
        }) else { return nil }
        let excluded = excludedWindows(content, ownPID: ownPID)
        var pieces: [(image: CGImage, area: CGRect)] = []
        var scale: CGFloat = 1
        for display in content.displays {
            let area = display.frame.intersection(rect)
            if area.isEmpty { continue }
            let filter = SCContentFilter(display: display, excludingWindows: excluded)
            let density = nominal ? 1 : max(1, CGFloat(filter.pointPixelScale))
            let configuration = SCStreamConfiguration()
            configuration.sourceRect = area.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
            configuration.width = max(1, Int((area.width * density).rounded()))
            configuration.height = max(1, Int((area.height * density).rounded()))
            configuration.captureResolution = nominal ? .nominal : .best
            configuration.showsCursor = false
            guard let image: CGImage = bounded(until: deadline, { reply in
                SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration) { image, _ in reply(image) }
            }) else { return nil }
            pieces.append((image, area))
            scale = max(scale, density)
        }
        return compose(pieces, into: rect, scale: scale)
    }

    static func serveGrab() {
        let arguments = CommandLine.arguments
        guard arguments.count == 8, arguments[1] == "--grab" else { return }
        let numbers = arguments[2...6].compactMap(Double.init)
        guard #available(macOS 14.0, *), numbers.count == 5, let owner = pid_t(arguments[7]) else { exit(1) }
        let rect = CGRect(x: numbers[0], y: numbers[1], width: numbers[2], height: numbers[3])
        let data = NSMutableData()
        guard CGMainDisplayID() != 0,
              let image = screenshot(rect, nominal: numbers[4] == 1, deadline: .now() + 5, ownPID: owner),
              let target = CGImageDestinationCreateWithData(data, UTType.tiff.identifier as CFString, 1, nil) else { exit(1) }
        CGImageDestinationAddImage(target, image, nil)
        guard CGImageDestinationFinalize(target) else { exit(1) }
        FileHandle.standardOutput.write(data as Data)
        exit(0)
    }

    private static func grab(_ rect: CGRect, nominal: Bool, deadline: DispatchTime) -> (ran: Bool, image: CGImage?) {
        var path = [CChar](repeating: 0, count: 4096)
        guard proc_pidpath(getpid(), &path, UInt32(path.count)) > 0 else { return (false, nil) }
        let process = Process()
        let output = Pipe()
        process.executableURL = URL(fileURLWithPath: String(cString: path))
        process.arguments = ["--grab"] + [rect.minX, rect.minY, rect.width, rect.height, nominal ? 1 : 0].map { "\($0)" } + ["\(getpid())"]
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = output
        do {
            try process.run()
        } catch { return (false, nil) }
        let data: Data? = bounded(until: deadline) { $0(output.fileHandleForReading.readDataToEndOfFile()) }
        if data == nil { kill(process.processIdentifier, SIGKILL) }
        let source = data.flatMap { CGImageSourceCreateWithData($0 as CFData, nil) }
        return (true, source.flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) })
    }

    static func capture(_ rect: CGRect, nominal: Bool = false, timeout: Double = 5, inProcess: Bool = true) -> CGImage? {
        guard CGPreflightScreenCaptureAccess(), !rect.isEmpty else { return nil }
        if #available(macOS 13.0, *), let frame = LiveFrameStream.shared.currentFrame(),
           let cropped = frame.image(cropping: rect) {
            return cropped
        }
        if #available(macOS 14.0, *) {
            let deadline = DispatchTime.now() + timeout
            if inProcess {
                if let image = screenshot(rect, nominal: nominal, deadline: deadline) { return image }
                if DispatchTime.now() < deadline {
                    return grab(rect, nominal: nominal, deadline: deadline).image
                }
                return nil
            }
            let result = grab(rect, nominal: nominal, deadline: deadline)
            return result.ran ? result.image : screenshot(rect, nominal: nominal, deadline: deadline)
        }
        var ids = captureIDs(visibleWindows()).map { UnsafeRawPointer(bitPattern: UInt($0)) }
        guard !ids.isEmpty, let list = CFArrayCreate(nil, &ids, ids.count, nil) else { return nil }
        let resolution: CGWindowImageOption = nominal ? .nominalResolution : .bestResolution
        return CGImage(windowListFromArrayScreenBounds: rect, windowArray: list, imageOption: [resolution, .boundsIgnoreFraming])
    }

    static func frameHash(_ buffer: CVPixelBuffer, crop: CGRect? = nil) -> String? {
        guard CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        guard let raw = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer)
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        guard width > 0, height > 0, stride >= width * 4 else { return nil }
        let rx = crop.map { max(0, min(width - 1, Int($0.minX))) } ?? 0
        let ry = crop.map { max(0, min(height - 1, Int($0.minY))) } ?? 0
        let rw = crop.map { min(width - rx, max(0, Int($0.width))) } ?? width
        let rh = crop.map { min(height - ry, max(0, Int($0.height))) } ?? height
        guard rw > 0, rh > 0 else { return nil }
        let ptr = raw.assumingMemoryBound(to: UInt8.self)
        var hash: UInt64 = 0xcbf29ce484222325
        for gy in 0..<30 {
            let py = min(height - 1, ry + (gy * rh + rh / 2) / 30)
            let row = ptr.advanced(by: py * stride)
            for gx in 0..<48 {
                let px = min(width - 1, rx + (gx * rw + rw / 2) / 48)
                let off = px * 4
                let b = UInt32(row[off])
                let g = UInt32(row[off + 1])
                let r = UInt32(row[off + 2])
                let luma = UInt8((r * 77 + g * 150 + b * 29) >> 8)
                hash ^= UInt64(luma)
                hash = hash &* 0x100000001b3
            }
        }
        let hex = String(hash, radix: 16)
        return String(repeating: "0", count: 16 - hex.count) + hex
    }

    static func frameHash(_ image: CGImage) -> String? {
        guard let gray = CGContext(data: nil, width: 48, height: 30, bitsPerComponent: 8, bytesPerRow: 48,
                                   space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue),
              let bytes = gray.data else { return nil }
        gray.setFillColor(gray: 0, alpha: 1)
        gray.fill(CGRect(x: 0, y: 0, width: 48, height: 30))
        gray.interpolationQuality = .low
        gray.draw(image, in: CGRect(x: 0, y: 0, width: 48, height: 30))
        return fnv1a(Data(bytes: bytes, count: 48 * 30))
    }

    static func recognize(_ rect: CGRect) -> [(String, CGRect)] {
        guard let image = capture(rect) else { return [] }
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .fast
        request.recognitionLanguages = ["ko-KR", "en-US"]
        request.usesLanguageCorrection = false
        do { try VNImageRequestHandler(cgImage: image).perform([request]) } catch { return [] }
        return (request.results ?? []).compactMap { result in
            guard let text = result.topCandidates(1).first?.string else { return nil }
            return (text, result.boundingBox)
        }
    }

    static func appendOCR(to snapshot: inout UiTreeSnapshot, read: (CGRect) -> [(String, CGRect)] = recognize) {
        let rect = snapshot.window_bounds.quartzRect
        guard !rect.isEmpty, snapshot.nodes.lazy.filter({ interactiveRoles.contains($0.role) }).prefix(8).count < 8 else { return }
        let protected = snapshot.nodes.filter(\.secure).map { $0.bounds.quartzRect }
        for (text, box) in read(rect).prefix(120) where !text.isEmpty {
            let mapped = CGRect(x: rect.minX + box.minX * rect.width, y: rect.minY + (1 - box.maxY) * rect.height,
                                width: box.width * rect.width, height: box.height * rect.height).integral.intersection(rect)
            guard !mapped.isEmpty, !protected.contains(where: { $0.intersects(mapped) }) else { continue }
            let bounds = WireRect(x: Int32(mapped.minX), y: Int32(mapped.minY), w: UInt32(mapped.width), h: UInt32(mapped.height))
            let id = "@ocr" + fnv1a(Data("\(snapshot.window_id):\(bounds):\(text)".utf8))
            snapshot.nodes.append(UiNode(id: id, role: "static_text", title: text, bounds: bounds, enabled: true,
                                         focused: false, secure: false, actions: [], depth: 1))
        }
    }
}

enum InputGeneration {
    private static let name = "user.uid.\(getuid()).starfall.input"
    private static let token: Int32 = {
        var id: Int32 = -1
        notify_register_check(name, &id)
        return id
    }()

    static let system: (load: () -> UInt64, store: (UInt64) -> Void) = (
        {
            var value: UInt64 = 0
            notify_get_state(token, &value)
            return value
        },
        { value in
            notify_set_state(token, value)
            notify_post(name)
        })

    static var state = system

    static func read() -> UInt64 { state.load() }

    static func publish(stopped: Bool) {
        let epoch = (read() >> 1) + 1
        state.store(epoch << 1 | (stopped ? 1 : 0))
    }
}

extension OsBridge {
    static func releaseAllInputs(post: (CGEvent) -> Void = { $0.post(tap: .cghidEventTap) }) {
        func release(_ event: CGEvent?) {
            guard let event else { return }
            event.flags = []
            event.setIntegerValueField(.eventSourceUserData, value: inputMarker)
            post(event)
        }
        for code: CGKeyCode in [56, 59, 58, 55, 60, 62, 61, 54] {
            let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false)
            event?.type = .keyUp
            release(event)
        }
        let location = CGEvent(source: nil)?.location ?? .zero
        release(CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: location, mouseButton: .left))
        release(CGEvent(mouseEventSource: nil, mouseType: .rightMouseUp, mouseCursorPosition: location, mouseButton: .right))
        release(CGEvent(mouseEventSource: nil, mouseType: .otherMouseUp, mouseCursorPosition: location, mouseButton: .center))
    }
}

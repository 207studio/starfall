import notify
import AppKit
import ApplicationServices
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

    static func text(_ element: AXUIElement, _ name: String) -> String? {
        let value = attribute(element, name).1
        if let string = value as? String { return String(string.prefix(500)) }
        if let number = value as? NSNumber { return number.stringValue }
        return nil
    }

    static func element(_ source: AXUIElement, _ name: String) -> AXUIElement? {
        guard let value = attribute(source, name).1, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    static func bounds(_ element: AXUIElement) -> WireRect {
        var point = CGPoint.zero
        var size = CGSize.zero
        if let value = attribute(element, "AXPosition").1, CFGetTypeID(value) == AXValueGetTypeID() {
            AXValueGetValue(value as! AXValue, .cgPoint, &point)
        }
        if let value = attribute(element, "AXSize").1, CFGetTypeID(value) == AXValueGetTypeID() {
            AXValueGetValue(value as! AXValue, .cgSize, &size)
        }
        func held(_ v: CGFloat) -> CGFloat { v.isFinite ? min(max(v, -1_000_000), 1_000_000) : 0 }
        return WireRect(
            x: Int32(held(point.x)), y: Int32(held(point.y)),
            w: UInt32(max(0, held(size.width))), h: UInt32(max(0, held(size.height))))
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

    static func node(_ element: AXUIElement, id: String, parent: String?, depth: UInt32) -> UiNode {
        let role = text(element, "AXRole") ?? ""
        let (error, raw) = attribute(element, "AXSubrole")
        let subrole = raw as? String
        let unknown = error != .success && error != .noValue && error != .attributeUnsupported
        let secure = isSecure(role: role, subrole: subrole, subroleUnknown: unknown)
        let title = ["AXTitle", "AXDescription", "AXPlaceholderValue", "AXHelp"].lazy
            .compactMap { text(element, $0) }.first { !$0.isEmpty } ?? ""
        var names: CFArray?
        AXUIElementCopyActionNames(element, &names)
        return UiNode(
            id: id, role: uiRole(role, subrole), title: title,
            value: secure ? nil : text(element, "AXValue"),
            placeholder: text(element, "AXPlaceholderValue"),
            bounds: bounds(element),
            enabled: (attribute(element, "AXEnabled").1 as? Bool) ?? true,
            focused: (attribute(element, "AXFocused").1 as? Bool) ?? false,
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

    static func isChromium(_ app: NSRunningApplication) -> Bool {
        let id = (app.bundleIdentifier ?? "").lowercased()
        if ["com.google.chrome", "org.chromium", "com.microsoft.edgemac", "com.brave.browser", "com.vivaldi", "company.thebrowser"]
            .contains(where: { id.hasPrefix($0) }) { return true }
        guard let frameworks = app.bundleURL?.appendingPathComponent("Contents/Frameworks").path else { return false }
        let entries = (try? FileManager.default.contentsOfDirectory(atPath: frameworks)) ?? []
        return entries.contains { name in
            ["Electron Framework", "Chromium", "Chrome Framework", "Edge Framework", "Brave Browser Framework"]
                .contains { name.contains($0) }
        }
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
        func primary(_ node: UiNode) -> Bool {
            node.depth == 0 || node.secure || node.focused || interactiveRoles.contains(node.role)
        }
        let ranked = entries.indices.filter { primary(entries[$0].node) } + entries.indices.filter { !primary(entries[$0].node) }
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

    static func collect(maxNodes: Int = 120, maxVisited: Int = 2000, seconds: Double = 5) -> (UiTreeSnapshot, [BridgeElement])? {
        AXUIElementSetMessagingTimeout(AXUIElementCreateSystemWide(), 0.5)
        guard let running = NSWorkspace.shared.frontmostApplication, running.processIdentifier > 0 else { return nil }
        let pid = running.processIdentifier
        let app = AXUIElementCreateApplication(pid)
        _ = enhanceChromium(running)
        let window = activeWindow(app)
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
        while next < pending.count && next < maxVisited && found.count < maxVisited && Date() < deadline {
            let (current, parent, depth) = pending[next]
            next += 1
            var entry = node(current, id: "", parent: parent, depth: depth)
            var nearest = parent
            let labeled = !entry.title.isEmpty || !(entry.value ?? "").isEmpty
            if depth == 0 || entry.secure || interactiveRoles.contains(entry.role) || labeled {
                let key = nodeKey(pid: pid, node: entry, identifier: text(current, "AXIdentifier") ?? "", depth: depth)
                let count = (seen[key] ?? 0) + 1
                seen[key] = count
                entry.id = count == 1 ? key : "\(key)-\(count)"
                nearest = entry.id
                found.append(BridgeElement(element: current, node: entry))
            }
            if entry.secure { continue }
            let children = (attribute(current, "AXChildren").1 as? [AXUIElement]) ?? []
            let room = max(0, maxVisited - pending.count)
            pending += children.filter { child in !roots.contains { CFEqual($0, child) } }
                .prefix(room).map { ($0, nearest, depth + 1) }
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

    static func captureIDs(_ windows: [[String: Any]], ownPID: pid_t = getpid()) -> [CGWindowID] {
        windows.compactMap { info in
            guard let pid = info[kCGWindowOwnerPID as String] as? pid_t, pid != ownPID,
                  let name = info[kCGWindowOwnerName as String] as? String,
                  !["starfall-hud", "starfall-overlay"].contains(name.lowercased()) else { return nil }
            return info[kCGWindowNumber as String] as? CGWindowID
        }
    }

    static func capture(_ rect: CGRect, nominal: Bool = false) -> CGImage? {
        guard CGPreflightScreenCaptureAccess(), !rect.isEmpty else { return nil }
        var ids = captureIDs(visibleWindows()).map { UnsafeRawPointer(bitPattern: UInt($0)) }
        guard !ids.isEmpty, let list = CFArrayCreate(nil, &ids, ids.count, nil) else { return nil }
        let resolution: CGWindowImageOption = nominal ? .nominalResolution : .bestResolution
        return CGImage(windowListFromArrayScreenBounds: rect, windowArray: list, imageOption: [resolution, .boundsIgnoreFraming])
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

    static func read() -> UInt64 {
        var value: UInt64 = 0
        notify_get_state(token, &value)
        return value
    }

    static func publish(stopped: Bool) {
        let epoch = (read() >> 1) + 1
        notify_set_state(token, epoch << 1 | (stopped ? 1 : 0))
        notify_post(name)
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
    }
}

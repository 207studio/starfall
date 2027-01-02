import AppKit
import Accelerate
import ApplicationServices
import AVFoundation
import ImageIO
import ScreenCaptureKit
import Speech
import UniformTypeIdentifiers

struct BridgeFailure: Encodable {
    var ok = false
    var error: String
    var detail: String
}

struct CaptureFrame: Encodable {
    var width: UInt32
    var height: UInt32
    var scale_factor: Double
    var bytes_b64: String
    var content_hash: String
}

struct FrameChange: Encodable {
    let changed: Bool
    let content_hash: String
    let elapsed_ms: UInt64
    let seq: UInt64
}

struct AudioCaps: Encodable {
    var mic_available: Bool
    var loopback_available: Bool
    var local_stt_ready: Bool
    var note: String
}

struct AudioSegment: Encodable {
    let source = "mic"
    let started_at_ms: Int64
    let ended_at_ms: Int64
    let text: String
}

struct AudioPoll: Encodable {
    var audio_level: UInt8 = 0
    var running = false
    var segments: [AudioSegment] = []

    mutating func append(_ segment: AudioSegment) {
        if segments.count == 64 { segments.removeFirst() }
        segments.append(segment)
    }

    mutating func drain() -> AudioPoll {
        defer { segments.removeAll() }
        return self
    }
}

final class LiveAudioStream {
    private final class Utterance {
        let request = SFSpeechAudioBufferRecognitionRequest()
        let start: Int64
        var end: Int64
        var text = ""
        var task: SFSpeechRecognitionTask?

        init(at time: Int64, local: Bool) {
            start = time
            end = time
            request.shouldReportPartialResults = true
            request.requiresOnDeviceRecognition = local
        }
    }

    static let shared = LiveAudioStream()
    private let lock = NSLock()
    private let queue = DispatchQueue(label: "starfall.speech", qos: .userInitiated, autoreleaseFrequency: .workItem)
    private let slots = DispatchSemaphore(value: 4)
    private var state = AudioPoll()
    private var engine: AVAudioEngine?
    private var current: Utterance?
    private var pending: [Utterance] = []

    func poll() -> AudioPoll {
        let running = engine?.isRunning == true
        return lock.withLock {
            state.running = running
            if !running { state.audio_level = 0 }
            return state.drain()
        }
    }

    private func authorized() -> Bool {
        let mic = AVCaptureDevice.authorizationStatus(for: .audio)
        if mic == .notDetermined {
            let allowed: Bool? = OsBridge.bounded(until: .now() + 60) { reply in
                AVCaptureDevice.requestAccess(for: .audio) { reply($0) }
            }
            guard allowed == true else { return false }
        } else if mic != .authorized { return false }
        if SFSpeechRecognizer.authorizationStatus() == .notDetermined {
            let allowed: Bool? = OsBridge.bounded(until: .now() + 60) { reply in
                SFSpeechRecognizer.requestAuthorization { reply($0 == .authorized) }
            }
            return allowed == true
        }
        return SFSpeechRecognizer.authorizationStatus() == .authorized
    }

    func start() -> BridgeResponse {
        if engine?.isRunning == true { return BridgeOps.outcome(true, "ax_action", "audio started") }
        if engine != nil { stop() }
        guard authorized() else { return BridgeOps.failure("permission_denied", "microphone and speech recognition permission required") }
        guard AVCaptureDevice.default(for: .audio) != nil else { return BridgeOps.failure("failed", "microphone unavailable") }
        guard let recognizer = SFSpeechRecognizer(), recognizer.isAvailable else {
            return BridgeOps.failure("failed", "speech recognition unavailable")
        }
        let audio = AVAudioEngine()
        let input = audio.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0, format.commonFormat == .pcmFormatFloat32 else {
            return BridgeOps.failure("failed", "microphone format unavailable")
        }
        queue.sync { engine = audio }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self, weak audio] buffer, _ in
            guard let self, let audio, self.slots.wait(timeout: .now()) == .success else { return }
            let time = Int64(Date().timeIntervalSince1970 * 1000)
            self.queue.async {
                defer { self.slots.signal() }
                guard audio === self.engine else { return }
                self.consume(buffer, at: time, recognizer: recognizer)
            }
        }
        do {
            audio.prepare()
            try audio.start()
        } catch {
            stop()
            return BridgeOps.failure("failed", "microphone engine failed to start")
        }
        return BridgeOps.outcome(true, "ax_action", "audio started")
    }

    func stop() {
        if let audio = engine {
            audio.inputNode.removeTap(onBus: 0)
            audio.stop()
        }
        queue.sync {
            engine = nil
            current?.request.endAudio()
            current = nil
            for item in pending { item.task?.cancel() }
            pending.removeAll()
            lock.withLock { state = AudioPoll() }
        }
    }

    static func level(_ buffer: AVAudioPCMBuffer) -> UInt8 {
        guard let samples = buffer.floatChannelData, buffer.frameLength > 0 else { return 0 }
        var energy: Float = 0
        for channel in 0..<Int(buffer.format.channelCount) {
            var rms: Float = 0
            vDSP_rmsqv(samples[channel], vDSP_Stride(buffer.stride), &rms, vDSP_Length(buffer.frameLength))
            energy += rms * rms
        }
        let rms = sqrt(energy / Float(buffer.format.channelCount))
        guard rms.isFinite, rms > 0 else { return 0 }
        return UInt8(min(100, max(0, (60 + 20 * log10(rms)) * 100 / 60)))
    }

    private func consume(_ buffer: AVAudioPCMBuffer, at time: Int64, recognizer: SFSpeechRecognizer) {
        let level = Self.level(buffer)
        lock.withLock { state.audio_level = level }
        let voiced = level >= 30
        if current == nil && voiced {
            let item = Utterance(at: time, local: recognizer.supportsOnDeviceRecognition)
            current = item
            pending.append(item)
            item.task = recognizer.recognitionTask(with: item.request) { [weak self, weak item] result, error in
                guard let self, let item else { return }
                self.queue.async {
                    if let result { item.text = result.bestTranscription.formattedString }
                    if result?.isFinal == true || error != nil { self.finish(item) }
                }
            }
        }
        guard let item = current else { return }
        if voiced { item.end = time }
        item.request.append(buffer)
        if time - item.end >= 500 || time - item.start >= 50_000 {
            current = nil
            item.request.endAudio()
            queue.asyncAfter(deadline: .now() + 1.5) { [weak item] in
                guard let item else { return }
                self.finish(item)
            }
        }
    }

    private func finish(_ item: Utterance) {
        guard let index = pending.firstIndex(where: { $0 === item }) else { return }
        pending.remove(at: index)
        if current === item {
            current = nil
            item.request.endAudio()
        }
        item.task?.cancel()
        let text = item.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        let segment = AudioSegment(started_at_ms: item.start, ended_at_ms: max(item.start, item.end), text: text)
        lock.withLock { state.append(segment) }
    }
}

struct CursorPoint: Encodable {
    var x: Int32
    var y: Int32
}

struct ElementInfo: Encodable {
    var app_name: String
    var window_title: String
    var window_id: UInt64 = 0
    var role: String
    var title: String
    var value: String
    var bounds: WireRect
    var secure: Bool
}

struct BridgeRequest {
    var op: String
    var args: [String: Any]

    static func parse(_ data: Data) -> BridgeRequest? {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let op = object["op"] as? String, !op.isEmpty else { return nil }
        if let args = object["args"], !(args is NSNull) {
            guard let map = args as? [String: Any] else { return nil }
            return BridgeRequest(op: op, args: map)
        }
        return BridgeRequest(op: op, args: [:])
    }

    private func numeric(_ key: String) -> Double? {
        guard let number = args[key] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              number.doubleValue.isFinite, abs(number.doubleValue) <= 1_000_000 else { return nil }
        return number.doubleValue
    }

    func number(_ key: String) -> Double? { numeric(key) }

    func point(_ x: String, _ y: String) -> CGPoint? {
        guard let px = numeric(x), let py = numeric(y) else { return nil }
        return CGPoint(x: px, y: py)
    }

    func string(_ key: String) -> String? { args[key] as? String }

    func flag(_ key: String) -> Bool { (args[key] as? Bool) ?? false }

    func boolean(_ key: String) -> Bool? {
        guard let value = args[key] as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
        return value.boolValue
    }

    func button() -> MouseButton? {
        args["button"] == nil ? MouseButton.named["left"] : string("button").flatMap { MouseButton.named[$0] }
    }

    func speed(default fallback: String? = nil) -> String? {
        guard args["speed"] != nil else { return fallback }
        guard let speed = string("speed"), Input.speeds[speed] != nil else { return nil }
        return speed
    }

    func modifiers() -> CGEventFlags? {
        guard let raw = args["modifiers"], !(raw is NSNull) else { return [] }
        guard let names = raw as? [String] else { return nil }
        var flags: CGEventFlags = []
        for name in names {
            guard let (flag, _) = Keys.modifiers[name.lowercased()] else { return nil }
            flags.insert(flag)
        }
        return flags
    }
}

struct MouseButton {
    var down: CGEventType
    var dragged: CGEventType
    var up: CGEventType
    var button: CGMouseButton

    static let named: [String: MouseButton] = [
        "left": MouseButton(down: .leftMouseDown, dragged: .leftMouseDragged, up: .leftMouseUp, button: .left),
        "right": MouseButton(down: .rightMouseDown, dragged: .rightMouseDragged, up: .rightMouseUp, button: .right),
        "middle": MouseButton(down: .otherMouseDown, dragged: .otherMouseDragged, up: .otherMouseUp, button: .center),
    ]
}

struct KeyStroke: Equatable {
    var flags: CGEventFlags = []
    var codes: [CGKeyCode] = []
    var media: Int?
}

enum Keys {
    static let modifiers: [String: (CGEventFlags, CGKeyCode)] = [
        "cmd": (.maskCommand, 55), "command": (.maskCommand, 55), "meta": (.maskCommand, 55),
        "super": (.maskCommand, 55), "win": (.maskCommand, 55),
        "ctrl": (.maskControl, 59), "control": (.maskControl, 59),
        "alt": (.maskAlternate, 58), "option": (.maskAlternate, 58),
        "shift": (.maskShift, 56),
    ]

    static let codes: [String: CGKeyCode] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11,
        "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21,
        "6": 22, "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28, "0": 29, "]": 30, "o": 31,
        "u": 32, "[": 33, "i": 34, "p": 35, "l": 37, "j": 38, "'": 39, "k": 40, ";": 41, "\\": 42,
        ",": 43, "/": 44, "n": 45, "m": 46, ".": 47, "`": 50,
        "enter": 36, "return": 36, "tab": 48, "space": 49, "backspace": 51, "escape": 53, "esc": 53,
        "delete": 117, "del": 117, "insert": 114, "home": 115, "end": 119, "pageup": 116, "pagedown": 121,
        "left": 123, "right": 124, "down": 125, "up": 126,
        "f1": 122, "f2": 120, "f3": 99, "f4": 118, "f5": 96, "f6": 97, "f7": 98, "f8": 100,
        "f9": 101, "f10": 109, "f11": 103, "f12": 111,
    ]

    static let media: [String: Int] = [
        "volume_up": 0, "volume_down": 1, "mute": 7, "play_pause": 16, "media_next": 17, "media_previous": 18,
    ]

    static let shortcuts: [String: [String]] = [
        "browser_back": ["cmd", "["], "browser_forward": ["cmd", "]"], "browser_refresh": ["cmd", "r"],
        "new_tab": ["cmd", "t"], "close_tab": ["cmd", "w"], "reopen_tab": ["cmd", "shift", "t"],
        "address_bar": ["cmd", "l"],
    ]

    static func parse(_ names: [String]) -> KeyStroke? {
        var stroke = KeyStroke()
        for raw in names {
            let name = raw.lowercased()
            if let (flag, _) = modifiers[name] {
                stroke.flags.insert(flag)
            } else if let code = codes[name] {
                stroke.codes.append(code)
            } else if let expansion = shortcuts[name], let inner = parse(expansion) {
                stroke.flags.formUnion(inner.flags)
                stroke.codes += inner.codes
            } else if let key = media[name], stroke.media == nil {
                stroke.media = key
            } else {
                return nil
            }
        }
        if stroke.media != nil { return names.count == 1 ? stroke : nil }
        return names.isEmpty ? nil : stroke
    }

    static func single(_ raw: String) -> (flag: CGEventFlags, code: CGKeyCode)? {
        let name = raw.lowercased()
        if let (flag, code) = modifiers[name] { return (flag, code) }
        return codes[name].map { ([], $0) }
    }
}

enum Input {
    static let speeds: [String: (duration: Double, steps: Int, dragDelay: useconds_t)] = [
        "instant": (0, 0, 8_000), "fast": (0.07, 8, 6_000),
        "normal": (0.16, 16, 10_000), "slow": (0.32, 28, 14_000),
    ]
    static var generation = InputGeneration.read
    static var dispatch: (CGEvent) -> Void = { $0.post(tap: .cghidEventTap) }
    static var started: UInt64 = 0
    static var sticky: CGEventFlags = []
    static var active: Bool { started & 1 == 0 && generation() == started }
    static let source = CGEventSource(stateID: .hidSystemState)

    static func begin() {
        let now = generation()
        if now != started { sticky = [] }
        started = now
    }

    static func post(_ event: CGEvent?, flags: CGEventFlags = [], releasing: Bool = false, delay: useconds_t = 8_000) -> Bool {
        guard let event else { return false }
        event.flags = flags.union(sticky)
        event.setIntegerValueField(.eventSourceUserData, value: OsBridge.inputMarker)
        guard releasing || active else { return false }
        dispatch(event)
        if delay > 0 { usleep(delay) }
        return true
    }

    static func mouse(_ type: CGEventType, _ at: CGPoint, _ button: CGMouseButton, state: Int64 = 0, flags: CGEventFlags = [], delay: useconds_t = 8_000) -> Bool {
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: at, mouseButton: button)
        if state > 0 { event?.setIntegerValueField(.mouseEventClickState, value: state) }
        return post(event, flags: flags, delay: delay)
    }

    static func glide(to: CGPoint, speed: String, button: CGMouseButton = .left) -> Bool {
        let from = speed == "instant" ? to : CGEvent(source: nil)?.location ?? to
        return glide(from: from, to: to, speed: speed, button: button)
    }

    static func glide(from: CGPoint, to: CGPoint, speed: String, button: CGMouseButton = .left) -> Bool {
        guard let profile = speeds[speed], active else { return false }
        let dx = to.x - from.x, dy = to.y - from.y
        guard profile.steps > 0, hypot(dx, dy) >= 2 else { return mouse(.mouseMoved, to, button) && active }
        let start = CACurrentMediaTime()
        for step in 1...profile.steps {
            let t = Double(step) / Double(profile.steps)
            let remaining = start + t * profile.duration - CACurrentMediaTime()
            if remaining > 0 { usleep(useconds_t(remaining * 1_000_000)) }
            let k = 1 - pow(1 - t, 3)
            let at = step == profile.steps ? to : CGPoint(x: from.x + dx * k, y: from.y + dy * k)
            guard mouse(.mouseMoved, at, button, delay: 0), active else { return false }
        }
        return true
    }

    static func key(_ code: CGKeyCode, down: Bool, flags: CGEventFlags) -> Bool {
        post(CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down), flags: flags)
    }

    static func hold(_ flag: CGEventFlags, _ code: CGKeyCode, down: Bool) -> Bool {
        if down { sticky.formUnion(flag) } else { sticky.subtract(flag) }
        return post(CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down), releasing: !down)
    }

    static func holding(_ wanted: CGEventFlags, _ body: (CGEventFlags) -> Bool) -> Bool {
        let order: [(CGEventFlags, CGKeyCode)] = [(.maskCommand, 55), (.maskControl, 59), (.maskAlternate, 58), (.maskShift, 56)]
        let held = order.filter { wanted.contains($0.0) && !sticky.contains($0.0) }
        var flags: CGEventFlags = []
        var ok = true
        for (flag, code) in held {
            flags.insert(flag)
            ok = key(code, down: true, flags: flags) && ok
        }
        ok = ok && body(flags)
        for (flag, code) in held.reversed() {
            flags.remove(flag)
            ok = key(code, down: false, flags: flags) && ok
        }
        return ok
    }

    static func press(_ stroke: KeyStroke) -> Bool {
        if let media = stroke.media { return pressMedia(media) }
        return holding(stroke.flags) { flags in
            stroke.codes.allSatisfy { key($0, down: true, flags: flags) && key($0, down: false, flags: flags) }
        }
    }

    static func pressMedia(_ key: Int) -> Bool {
        for state in [0xA, 0xB] {
            let event = NSEvent.otherEvent(
                with: .systemDefined, location: .zero, modifierFlags: NSEvent.ModifierFlags(rawValue: UInt(state << 8)),
                timestamp: 0, windowNumber: 0, context: nil, subtype: 8, data1: (key << 16) | (state << 8), data2: -1)
            guard let cg = event?.cgEvent else { return false }
            guard post(cg, flags: cg.flags) else { return false }
        }
        return true
    }

    static func chunks(_ text: String, limit: Int = 20) -> [[UniChar]] {
        var result: [[UniChar]] = []
        var current: [UniChar] = []
        for scalar in text.unicodeScalars {
            let units = Array(String(scalar).utf16)
            if current.count + units.count > limit {
                result.append(current)
                current = []
            }
            current += units
        }
        if !current.isEmpty { result.append(current) }
        return result
    }

    static func type(_ text: String) -> Bool {
        for chunk in chunks(text) {
            for down in [true, false] {
                let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                event?.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
                if !post(event) { return false }
            }
        }
        return true
    }

    static func paste(_ text: String) -> Bool {
        let board = NSPasteboard.general
        let saved: [NSPasteboardItem] = (board.pasteboardItems ?? []).map { item in
            let copy = NSPasteboardItem()
            for type in item.types {
                if let data = item.data(forType: type) { copy.setData(data, forType: type) }
            }
            return copy
        }
        board.clearContents()
        let written = board.setString(text, forType: .string)
        let mark = board.changeCount
        let pasted = written && press(KeyStroke(flags: .maskCommand, codes: [9]))
        usleep(250_000)
        if board.changeCount == mark {
            board.clearContents()
            if !saved.isEmpty { board.writeObjects(saved) }
        }
        return pasted
    }
}

struct BridgeResponse {
    var json: String
    var ok: Bool
}

enum BridgeOps {
    static var cursorSpeed: String = "instant"
    static var observed: UiTreeSnapshot?
    static var elements: [BridgeElement] = []
    static var stale = false

    static func current(_ point: CGPoint? = nil, keyboard: Bool = false) -> Bool {
        guard let snapshot = observed else { return true }
        guard OsBridge.activeWindowMatches(snapshot, point: point) else { stale = true; return false }
        let candidate: BridgeElement?
        if let point {
            candidate = elements.filter { $0.node.bounds.quartzRect.contains(point) }.max { $0.node.depth < $1.node.depth }
        } else if keyboard {
            candidate = elements.last { $0.node.focused }
        } else { return true }
        guard let candidate else { return true }
        let node = candidate.node
        let live = OsBridge.node(candidate.element, id: node.id, parent: node.parent_id, depth: node.depth)
        var focused = live.focused
        if keyboard, !focused {
            var pid: pid_t = 0
            AXUIElementGetPid(candidate.element, &pid)
            focused = OsBridge.focusedElement(pid: pid, window: nil).map { CFEqual($0, candidate.element) } ?? false
        }
        if live.title != node.title || live.bounds != node.bounds || live.role != node.role || live.secure != node.secure ||
            live.enabled != node.enabled || (keyboard && !focused) { stale = true; return false }
        return true
    }

    static func respond<T: Encodable>(_ value: T, ok: Bool = true) -> BridgeResponse {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        guard let data = try? encoder.encode(value) else {
            return BridgeResponse(json: #"{"detail":"encoding failed","error":"internal","ok":false}"#, ok: false)
        }
        return BridgeResponse(json: String(decoding: data, as: UTF8.self), ok: ok)
    }

    static func failure(_ error: String, _ detail: String) -> BridgeResponse {
        respond(BridgeFailure(error: error, detail: detail), ok: false)
    }

    static func outcome(_ ok: Bool, _ rung: String, _ detail: String) -> BridgeResponse {
        respond(ExecOutcome(ok: ok, rung: rung, detail: detail), ok: ok)
    }

    static func handle(_ request: BridgeRequest) -> BridgeResponse {
        Input.begin()
        stale = false
        switch request.op {
        case "permissions": return respond(OsBridge.permissions(automation: CGPreflightPostEventAccess()))
        case "audio_caps": return respond(audioCaps())
        case "audio_start":
            if request.string("source") == "system_loopback" { return failure("unsupported", "loopback capture not yet wired") }
            guard request.string("source") == "mic" else { return invalid("source must be mic", rung: "ax_action") }
            return LiveAudioStream.shared.start()
        case "audio_stop":
            LiveAudioStream.shared.stop()
            return outcome(true, "ax_action", "audio stopped")
        case "audio_poll": return respond(LiveAudioStream.shared.poll())
        case "observe": return observe()
        case "cursor_pos": return cursorPosition()
        case "element_at": return elementAt(request)
        case "capture": return capture()
        case "stop_stream":
            LiveFrameStream.shared.stop()
            return BridgeResponse(json: #"{"ok":true}"#, ok: true)
        case "wait_frame_change": return waitFrameChange(request)
        case "frame_hash":
            let window = observed?.window_bounds.quartzRect ?? .zero
            let frame = Daemon.active ? LiveFrameStream.shared.latestFrame(waitMs: 300) : nil
            guard frame != nil || CGPreflightScreenCaptureAccess() else { return failure("permission_denied", "screen recording permission required") }
            guard let digest = frame?.digest(in: window) ?? pollHash(window) else {
                return failure("failed", "fingerprint unavailable")
            }
            return respond(CaptureFrame(width: 48, height: 30, scale_factor: 1, bytes_b64: "", content_hash: digest))
        case "reset_input":
            InputGeneration.publish(stopped: false)
            return outcome(true, "hid_coordinate", "input reset")
        case "set_cursor_speed":
            guard let speed = request.speed() else { return invalid("unknown cursor speed") }
            cursorSpeed = speed
            return outcome(true, "hid_coordinate", "cursor speed \(speed)")
        case "click": return click(request)
        case "move_cursor":
            guard let to = request.point("x", "y") else { return invalid("x and y required") }
            guard let speed = request.speed(default: cursorSpeed) else { return invalid("unknown cursor speed") }
            return synthesize("moved") { Input.glide(to: to, speed: speed) }
        case "drag": return drag(request)
        case "scroll": return scroll(request)
        case "type_text":
            guard let text = request.string("text"), text.utf16.count <= 20_000 else { return invalid("text required") }
            let submit = request.flag("submit")
            return synthesize("typed") {
                Input.type(text) && (!submit || Input.press(KeyStroke(codes: [36])))
            }
        case "paste":
            guard let text = request.string("text") else { return invalid("text required") }
            return synthesize("pasted") { Input.paste(text) }
        case "key_combo":
            guard let names = request.args["keys"] as? [String], let stroke = Keys.parse(names) else {
                return invalid("keys must be a non-empty list of known key names")
            }
            return synthesize("keys") { Input.press(stroke) }
        case "key_hold": return keyHold(request)
        case "open_app":
            guard let name = request.string("app_name") else { return invalid("app_name required") }
            let result = OsBridge.openApp(name)
            return respond(result, ok: result.ok)
        case "focus_app": return focusApp(request)
        case "open_url": return openURL(request)
        case "ax_action", "ax_set_value": return accessibility(request)
        default: return failure("unknown_op", "unknown op: \(request.op)")
        }
    }

    static func cursorPoint() -> CGPoint? {
        CGEvent(source: nil)?.location
    }

    static func cursorPosition() -> BridgeResponse {
        guard let at = cursorPoint() else { return failure("failed", "cursor position unavailable") }
        return respond(CursorPoint(x: Int32(at.x.rounded(.down)), y: Int32(at.y.rounded(.down))))
    }

    static func elementAt(_ request: BridgeRequest) -> BridgeResponse {
        let omitted = request.args["x"] == nil && request.args["y"] == nil
        guard let at = omitted ? cursorPoint() : request.point("x", "y") else {
            return failure("invalid_request", "x and y must both be numbers, or both omitted")
        }
        guard AXIsProcessTrusted() else { return failure("permission_denied", "accessibility permission required") }
        guard let info = inspect(at) else { return failure("target_not_found", "no accessible element at point") }
        return respond(info)
    }

    static func inspect(_ at: CGPoint) -> ElementInfo? {
        let system = AXUIElementCreateSystemWide()
        AXUIElementSetMessagingTimeout(system, 0.5)
        func hit() -> AXUIElement? {
            var found: AXUIElement?
            let error = AXUIElementCopyElementAtPosition(system, Float(at.x), Float(at.y), &found)
            return error == .success ? found : nil
        }
        guard var target = hit() else { return nil }
        var pid: pid_t = 0
        AXUIElementGetPid(target, &pid)
        let running = NSRunningApplication(processIdentifier: pid)
        if let running, OsBridge.enhanceChromium(running) { target = hit() ?? target }
        let node = OsBridge.node(target, id: "", parent: nil, depth: 0)
        let shielded = OsBridge.insideSecureField(target)
        let secure = node.secure || shielded
        let window = OsBridge.element(target, "AXWindow") ?? (node.role == "window" ? target : nil)
        return ElementInfo(
            app_name: running?.localizedName ?? "",
            window_title: window.flatMap { OsBridge.text($0, "AXTitle") } ?? "",
            window_id: window.map { OsBridge.windowID(pid: pid, bounds: OsBridge.bounds($0), title: OsBridge.text($0, "AXTitle") ?? "") } ?? 0,
            role: node.role, title: shielded ? "" : node.title,
            value: secure ? "" : (node.value ?? ""), bounds: node.bounds, secure: secure)
    }

    static func invalid(_ detail: String, rung: String = "hid_coordinate") -> BridgeResponse {
        outcome(false, rung, "invalid arguments: \(detail)")
    }

    static func synthesize(_ detail: String, _ events: () -> Bool) -> BridgeResponse {
        guard AXIsProcessTrusted() else { return outcome(false, "hid_coordinate", "accessibility permission required") }
        guard current(keyboard: ["typed", "pasted", "keys", "key held"].contains(detail)) else { return failure("stale_target", "target changed") }
        guard Input.active else { return outcome(false, "hid_coordinate", "input cancelled") }
        let ok = events() && Input.active
        if stale { return failure("stale_target", "target changed") }
        return outcome(ok, "hid_coordinate", ok ? detail : "event creation failed")
    }

    static func click(_ request: BridgeRequest) -> BridgeResponse {
        guard let speed = request.speed(default: cursorSpeed) else { return invalid("unknown cursor speed") }
        guard let at = request.point("x", "y") else { return invalid("x and y required") }
        guard let kind = request.button() else { return invalid("button must be left, right or middle") }
        guard let modifiers = request.modifiers() else { return invalid("modifiers must be a list of modifier names") }
        let clicks = request.args["clicks"] == nil ? 1 : (request.number("clicks") ?? 0)
        guard clicks >= 1, clicks <= 3, clicks == clicks.rounded() else { return invalid("clicks must be 1, 2 or 3") }
        return synthesize("clicked") {
            guard Input.glide(to: at, speed: speed, button: kind.button), current(at) else { return false }
            return Input.holding(modifiers) { flags in
                (1...Int64(clicks)).allSatisfy { state in
                    Input.mouse(kind.down, at, kind.button, state: state, flags: flags)
                        && Input.mouse(kind.up, at, kind.button, state: state, flags: flags)
                }
            }
        }
    }

    static func keyHold(_ request: BridgeRequest) -> BridgeResponse {
        guard let name = request.string("key"), let key = Keys.single(name) else { return invalid("key must be one known key name") }
        guard let down = request.boolean("down") else { return invalid("down must be true or false") }
        if down { return synthesize("key held") { Input.hold(key.flag, key.code, down: true) } }
        guard AXIsProcessTrusted() else { return outcome(false, "hid_coordinate", "accessibility permission required") }
        let ok = Input.hold(key.flag, key.code, down: false)
        return outcome(ok, "hid_coordinate", ok ? "key released" : "event creation failed")
    }

    static func drag(_ request: BridgeRequest) -> BridgeResponse {
        guard let speed = request.speed(default: cursorSpeed), let profile = Input.speeds[speed] else { return invalid("unknown cursor speed") }
        guard let from = request.point("from_x", "from_y"), let to = request.point("to_x", "to_y") else {
            return invalid("from_x, from_y, to_x and to_y required")
        }
        guard let kind = request.button() else { return invalid("button must be left, right or middle") }
        guard let modifiers = request.modifiers() else { return invalid("modifiers must be a list of modifier names") }
        return synthesize("dragged") {
            guard Input.glide(to: from, speed: speed, button: kind.button), current(from) else { return false }
            return Input.holding(modifiers) { flags in
                guard Input.mouse(kind.down, from, kind.button, state: 1, flags: flags) else { return false }
                usleep(50_000)
                for step in 1...20 {
                    let t = Double(step) / 20
                    let at = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
                    guard Input.mouse(kind.dragged, at, kind.button, state: 1, flags: flags, delay: profile.dragDelay) else { return false }
                }
                return Input.mouse(kind.up, to, kind.button, state: 1, flags: flags)
            }
        }
    }

    static func scroll(_ request: BridgeRequest) -> BridgeResponse {
        let dx = request.args["dx"] == nil ? 0 : request.number("dx")
        let dy = request.args["dy"] == nil ? 0 : request.number("dy")
        guard let dx, let dy, abs(dx) <= 100_000, abs(dy) <= 100_000 else { return invalid("dx and dy must be numbers within 100000") }
        guard let modifiers = request.modifiers() else { return invalid("modifiers must be a list of modifier names") }
        let at = request.point("x", "y")
        return synthesize("scrolled") {
            if let at, !Input.mouse(.mouseMoved, at, .left) { return false }
            let steps = max(1, Int((max(abs(dx), abs(dy)) / 1000).rounded(.up)))
            return Input.holding(modifiers) { flags in
                (0..<steps).allSatisfy { step in
                    func part(_ total: Double) -> Int32 {
                        let whole = Int(total)
                        return Int32(whole * (step + 1) / steps - whole * step / steps)
                    }
                    let event = CGEvent(
                        scrollWheelEvent2Source: Input.source, units: .pixel, wheelCount: 2,
                        wheel1: part(dy), wheel2: part(dx), wheel3: 0)
                    return Input.post(event, flags: flags)
                }
            }
        }
    }

    static func webURL(_ raw: String) -> URL? {
        guard let url = URL(string: raw), let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https", let host = url.host, !host.isEmpty else { return nil }
        return url
    }

    static func openURL(_ request: BridgeRequest) -> BridgeResponse {
        guard let raw = request.string("url"), let url = webURL(raw) else {
            return outcome(false, "browser", "blocked: only http and https URLs are allowed")
        }
        let ok = NSWorkspace.shared.open(url)
        return outcome(ok, "browser", ok ? "opened \(url.absoluteString)" : "no handler opened the URL")
    }

    static func focusApp(_ request: BridgeRequest) -> BridgeResponse {
        let pid = request.number("app_pid").map { pid_t($0) } ?? 0
        if pid > 0, let running = NSRunningApplication(processIdentifier: pid) {
            let ok = running.activate(options: [])
            return outcome(ok, "post_to_pid", ok ? "focused pid \(pid)" : "failed to focus pid \(pid)")
        }
        if let name = request.string("app_name"), !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let result = OsBridge.openApp(name)
            return respond(result, ok: result.ok)
        }
        return invalid("app_pid or app_name required", rung: "post_to_pid")
    }

    static func observe() -> BridgeResponse {
        guard AXIsProcessTrusted() else { return failure("permission_denied", "accessibility permission required") }
        guard let (snapshot, entries) = OsBridge.collect() else { return failure("target_not_found", "no frontmost application") }
        observed = snapshot
        elements = entries
        return respond(snapshot)
    }

    static func accessibility(_ request: BridgeRequest) -> BridgeResponse {
        let setting = request.op == "ax_set_value"
        let rung = setting ? "ax_attribute" : "ax_action"
        let key = setting ? "value" : "action"
        guard let id = request.string("node_id"), let argument = request.string(key) else {
            return invalid("node_id and \(key) required", rung: rung)
        }
        guard AXIsProcessTrusted() else { return outcome(false, rung, "accessibility permission required") }
        let found: BridgeElement?
        if let cached = elements.first(where: { $0.node.id == id }) {
            let live = OsBridge.node(cached.element, id: id, parent: cached.node.parent_id, depth: cached.node.depth)
            found = BridgeElement(element: cached.element, node: live)
        } else {
            found = OsBridge.collect()?.1.first(where: { $0.node.id == id })
        }
        guard let target = found else {
            return outcome(false, rung, "node not found: \(id)")
        }
        if setting && (target.node.secure || OsBridge.insideSecureField(target.element)) {
            return outcome(false, rung, "blocked: secure field")
        }
        guard current() else { return failure("stale_target", "target changed") }
        if let observed {
            guard let previous = observed.nodes.first(where: { $0.id == id }), previous.title == target.node.title,
                  previous.bounds == target.node.bounds, previous.role == target.node.role,
                  previous.secure == target.node.secure else { return failure("stale_target", "element changed") }
        }
        guard Input.active else { return outcome(false, rung, "input cancelled") }
        let error: AXError
        if setting {
            error = AXUIElementSetAttributeValue(target.element, "AXValue" as CFString, argument as CFString)
        } else {
            guard target.node.actions.contains(argument) else { return outcome(false, rung, "unsupported action: \(argument)") }
            error = AXUIElementPerformAction(target.element, argument as CFString)
        }
        let ok = error == .success
        return outcome(ok, rung, ok ? "\(request.op) \(id)" : "\(request.op) failed with AXError \(error.rawValue)")
    }

    static func pollHash(_ window: CGRect, timeout: Double = 5, inProcess: Bool = true) -> String? {
        let area = window.isEmpty ? CGDisplayBounds(CGMainDisplayID()) : window
        return OsBridge.capture(area, nominal: true, timeout: timeout, inProcess: inProcess).flatMap(OsBridge.frameHash)
    }

    static func waitFrameChange(_ request: BridgeRequest) -> BridgeResponse {
        guard CGPreflightScreenCaptureAccess() else { return failure("permission_denied", "screen recording permission required") }
        let since = request.string("since_hash")
        guard since != nil || request.args["since_hash"] == nil else { return invalid("since_hash must be a string") }
        guard let timeout = (request.args["timeout_ms"] ?? 400) as? NSNumber, CFGetTypeID(timeout) != CFBooleanGetTypeID() else {
            return invalid("timeout_ms must be a number")
        }
        let start = CACurrentMediaTime()
        let deadline = start + min(10000, max(0, timeout.doubleValue)) / 1000
        func remaining() -> Double { max(0, deadline - CACurrentMediaTime()) }
        let window = observed?.window_bounds.quartzRect ?? .zero
        var hash: String?
        var seq: UInt64 = 0
        repeat {
            let wait = seq == 0 ? min(0.5, remaining()) : remaining()
            if Daemon.active, let frame = LiveFrameStream.shared.latestFrame(waitMs: wait * 1000, after: seq) {
                hash = frame.digest(in: window)
                seq = frame.seq
            } else if hash == nil || remaining() > 0 {
                let sample = pollHash(window, timeout: hash == nil ? 1 : min(1, remaining()), inProcess: true)
                if Daemon.active, let frame = LiveFrameStream.shared.latestFrame(waitMs: 0) {
                    hash = frame.digest(in: window)
                    seq = frame.seq
                } else if let sample {
                    hash = sample
                    seq = 0
                }
                if seq == 0 && (hash == nil || hash == since) { Thread.sleep(forTimeInterval: min(0.05, remaining())) }
            }
        } while (hash == nil || hash == since) && remaining() > 0
        guard let hash else { return failure("failed", "fingerprint unavailable") }
        return respond(FrameChange(changed: hash != since, content_hash: hash,
                                   elapsed_ms: UInt64((CACurrentMediaTime() - start) * 1000), seq: seq))
    }

    static func capture() -> BridgeResponse {
        if Daemon.active, let frame = LiveFrameStream.shared.latestFrame(waitMs: 300), let image = frame.image() {
            return encodeCapture(image, points: frame.bounds.width)
        }
        guard CGPreflightScreenCaptureAccess() else { return failure("permission_denied", "screen recording permission required") }
        let display = CGMainDisplayID()
        guard let image = OsBridge.capture(CGDisplayBounds(display)) else { return failure("failed", "display capture failed") }
        let points = CGDisplayBounds(display).width
        let width = max(1, min(image.width, min(1920, Int(points))))
        let height = max(1, image.height * width / image.width)
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return failure("failed", "bitmap allocation failed") }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let scaled = context.makeImage() else { return failure("failed", "bitmap unavailable") }
        return encodeCapture(scaled, points: points)
    }

    static func encodeCapture(_ scaled: CGImage, points: CGFloat) -> BridgeResponse {
        let width = scaled.width, height = scaled.height
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil)
        else { return failure("failed", "encoder unavailable") }
        CGImageDestinationAddImage(destination, scaled, [kCGImageDestinationLossyCompressionQuality: 0.7] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return failure("failed", "encoding failed") }
        let bytes = data as Data
        return respond(CaptureFrame(
            width: UInt32(width), height: UInt32(height), scale_factor: points > 0 ? Double(width) / points : 1,
            bytes_b64: bytes.base64EncodedString(), content_hash: OsBridge.fnv1a(bytes)))
    }

    static func audioCaps() -> AudioCaps {
        let status = AVCaptureDevice.authorizationStatus(for: .audio)
        let blocked = status == .denied || status == .restricted
        let mic = AVCaptureDevice.default(for: .audio) != nil && !blocked
        var loopback = false
        if #available(macOS 13.0, *) {
            loopback = SCStream.self.description().isEmpty == false && CGPreflightScreenCaptureAccess()
        }
        var notes: [String] = []
        if blocked { notes.append("microphone access denied") }
        else if status == .notDetermined { notes.append("microphone permission not yet requested") }
        if !loopback { notes.append("system audio loopback needs macOS 13+ and Screen Recording permission") }
        let ready = SFSpeechRecognizer()?.isAvailable == true
        if !ready { notes.append("speech recognition unavailable") }
        return AudioCaps(mic_available: mic, loopback_available: loopback, local_stt_ready: ready, note: notes.joined(separator: "; "))
    }
}

enum Daemon {
    private(set) static var active = false

    static func reply(to request: BridgeRequest?) -> (response: BridgeResponse, quit: Bool) {
        guard let request else {
            return (BridgeOps.failure("invalid_request", #"expected {"op":"...","args":{...}}"#), false)
        }
        if request.op == "quit" { return (BridgeResponse(json: #"{"ok":true}"#, ok: true), true) }
        return (BridgeOps.handle(request), false)
    }

    static func run() -> Never {
        active = true
        let loop = CFRunLoopGetMain()
        Thread.detachNewThread {
            let done = DispatchSemaphore(value: 0)
            while let line = readLine() {
                if line.allSatisfy(\.isWhitespace) { continue }
                let request = autoreleasepool { BridgeRequest.parse(Data(line.utf8)) }
                if let request, ["capture", "frame_hash", "wait_frame_change", "stop_stream", "audio_start", "audio_stop", "audio_poll"].contains(request.op) {
                    autoreleasepool {
                        print(BridgeOps.handle(request).json)
                        fflush(stdout)
                    }
                    continue
                }
                CFRunLoopPerformBlock(loop, CFRunLoopMode.defaultMode.rawValue) {
                    autoreleasepool {
                        let (response, quit) = reply(to: request)
                        print(response.json)
                        fflush(stdout)
                        if quit { exit(0) }
                    }
                    done.signal()
                }
                CFRunLoopWakeUp(loop)
                done.wait()
            }
            exit(0)
        }
        RunLoop.main.add(Port(), forMode: .default)
        while true { RunLoop.main.run(mode: .default, before: .distantFuture) }
    }
}

enum SelfTest {
    static func daemon(_ input: String) -> (status: Int32, lines: [[String: Any]])? {
        guard let executable = Bundle.main.executableURL else { return nil }
        let process = Process()
        let stdin = Pipe()
        let stdout = Pipe()
        process.executableURL = executable
        process.arguments = ["--daemon"]
        process.standardInput = stdin
        process.standardOutput = stdout
        guard (try? process.run()) != nil else { return nil }
        let watchdog = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + 10, execute: watchdog)
        stdin.fileHandleForWriting.write(Data(input.utf8))
        try? stdin.fileHandleForWriting.close()
        let output = stdout.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        watchdog.cancel()
        let lines = String(decoding: output, as: UTF8.self).split(separator: "\n").map {
            ((try? JSONSerialization.jsonObject(with: Data($0.utf8))) as? [String: Any]) ?? [:]
        }
        return (process.terminationStatus, lines)
    }

    static func synthetic(_ check: (Bool, String) -> Void, _ send: (String) -> BridgeResponse?) {
        var state: UInt64 = 5
        var events: [CGEvent] = []
        let trusted = AXIsProcessTrusted()
        InputGeneration.state = ({ state }, { state = $0 })
        Input.dispatch = { events.append($0) }
        defer {
            InputGeneration.state = InputGeneration.system
            Input.begin()
        }
        func types() -> [CGEventType] { events.map(\.type) }
        check(send(#"{"op":"click","args":{"x":1,"y":1}}"#)?.ok == false && events.isEmpty, "stopped input refuses clicks")
        check(!Input.active && send(#"{"op":"reset_input"}"#)?.ok == true && state == 6, "reset_input clears the stop latch")
        Input.begin()
        check(Input.active, "input active after reset")
        let target = CGPoint(x: 512, y: 256)
        check(Input.glide(from: .zero, to: target, speed: "fast") && events.count == 8 &&
              events.last?.location == target && events[3].location == CGPoint(x: 448, y: 224) &&
              types().allSatisfy { $0 == .mouseMoved }, "cubic glide midpoint and endpoint")
        events = []
        check(Input.glide(from: CGPoint(x: 511, y: 256), to: target, speed: "slow") && events.count == 1, "short glide")
        events = []
        Input.dispatch = { events.append($0); if events.count == 3 { state += 1 } }
        check(!Input.glide(from: .zero, to: target, speed: "normal") && events.count == 3, "cancel mid-glide")
        state += 1
        events = []
        Input.dispatch = { events.append($0) }
        guard trusted else { return }
        check(send(#"{"op":"set_cursor_speed","args":{"speed":"slow"}}"#)?.ok == true, "set slow default")
        check(send(#"{"op":"move_cursor","args":{"x":1,"y":1,"speed":"instant"}}"#)?.ok == true &&
              types() == [.mouseMoved] && BridgeOps.cursorSpeed == "slow", "one-shot cursor speed")
        check(send(#"{"op":"set_cursor_speed","args":{"speed":"instant"}}"#)?.ok == true, "restore instant default")
        events = []
        check(send(#"{"op":"click","args":{"x":1,"y":1,"clicks":2,"modifiers":["shift","super"]}}"#)?.ok == true, "modified click")
        let clicks = events.filter { [.leftMouseDown, .leftMouseUp].contains($0.type) }
        check(clicks.map { $0.getIntegerValueField(.mouseEventClickState) } == [1, 1, 2, 2], "double click states")
        check(clicks.allSatisfy { $0.flags.contains([.maskShift, .maskCommand]) } && events.last?.flags.contains(.maskShift) == false, "click modifiers")
        check(types() == [.mouseMoved, .flagsChanged, .flagsChanged, .leftMouseDown, .leftMouseUp, .leftMouseDown, .leftMouseUp, .flagsChanged, .flagsChanged], "modifiers wrap the click")
        for (name, kind) in MouseButton.named {
            events = []
            let drag = #"{"op":"drag","args":{"from_x":1,"from_y":1,"to_x":9,"to_y":9,"modifiers":["alt"],"button":"\#(name)"}}"#
            check(send(drag)?.ok == true, "\(name) drag")
            check(types().filter { $0 != .flagsChanged } == [.mouseMoved, kind.down] + Array(repeating: kind.dragged, count: 20) + [kind.up], "\(name) drag events")
            check(events.filter { $0.type == kind.dragged }.allSatisfy { $0.flags.contains(.maskAlternate) }, "\(name) drag modifiers")
        }
        events = []
        check(send(#"{"op":"scroll","args":{"dy":5,"modifiers":["ctrl"]}}"#)?.ok == true, "modified scroll")
        check(types() == [.flagsChanged, .scrollWheel, .flagsChanged] && events[1].flags.contains(.maskControl), "scroll modifiers")
        events = []
        check(send(#"{"op":"key_hold","args":{"key":"shift","down":true}}"#)?.ok == true, "hold shift")
        check(send(#"{"op":"key_hold","args":{"key":"g","down":true}}"#)?.ok == true, "hold g")
        check(types() == [.flagsChanged, .keyDown] && events.last?.flags.contains(.maskShift) == true, "held modifier applies to later keys")
        state = 9
        check(send(#"{"op":"key_hold","args":{"key":"g","down":true}}"#)?.ok == false && events.count == 2, "stopped input refuses key down")
        check(send(#"{"op":"key_hold","args":{"key":"g","down":false}}"#)?.ok == true && types().last == .keyUp, "key release passes the latch")
        check(events.last?.flags.contains(.maskShift) == false, "intervention forgets held modifiers")
    }

    static func run() -> Int32 {
        var failures: [String] = []
        func check(_ passed: Bool, _ name: String) {
            if !passed { failures.append(name) }
        }
        func object(_ response: BridgeResponse) -> [String: Any] {
            ((try? JSONSerialization.jsonObject(with: Data(response.json.utf8))) as? [String: Any]) ?? [:]
        }
        func send(_ json: String) -> BridgeResponse? {
            BridgeRequest.parse(Data(json.utf8)).map(BridgeOps.handle)
        }
        let permissions = send(#"{"op":"permissions","args":{}}"#)
        check(permissions.map { Set(object($0).keys) } == ["accessibility", "screen_recording", "input_monitoring", "automation", "note"], "permissions keys")
        let audio = send(#"{"op":"audio_caps"}"#)
        check(audio.map { Set(object($0).keys) } == ["mic_available", "loopback_available", "local_stt_ready", "note"], "audio_caps keys")
        let idle = send(#"{"op":"audio_poll"}"#).map(object)
        check(idle?["running"] as? Bool == false && idle?["audio_level"] as? Int == 0 &&
              (idle?["segments"] as? [Any])?.isEmpty == true, "idle audio poll")
        check(send(#"{"op":"audio_stop"}"#)?.ok == true && send(#"{"op":"audio_poll"}"#)?.json == #"{"audio_level":0,"running":false,"segments":[]}"#, "audio stop resets state")
        check(send(#"{"op":"audio_start","args":{"source":"system_loopback"}}"#).map { object($0)["error"] as? String } == "unsupported", "loopback unsupported")
        var pending = AudioPoll(audio_level: 42, running: true)
        for i in 0...65 {
            pending.append(AudioSegment(started_at_ms: Int64(i), ended_at_ms: Int64(i + 1), text: "phrase \(i)"))
        }
        let drained = pending.drain()
        check(drained.segments.count == 64 && drained.segments.first?.text == "phrase 2" &&
              drained.segments.last?.source == "mic" && pending.segments.isEmpty && pending.audio_level == 42 && pending.running, "audio queue capacity and drain")
        if let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: 1),
           let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 128), let samples = buffer.floatChannelData?[0] {
            buffer.frameLength = 128
            for (value, expected) in [(Float(0), UInt8(0)), (0.1, 66), (1, 100), (2, 100)] {
                samples.update(repeating: value, count: 128)
                check(LiveAudioStream.level(buffer) == expected, "RMS level \(value)")
            }
        } else { check(false, "synthetic microphone buffer") }
        for url in ["file:///etc/passwd", "FILE:///etc/passwd", "javascript:alert(1)", "ssh://host", "https://", "example.com", ""] {
            let response = BridgeOps.handle(BridgeRequest(op: "open_url", args: ["url": url]))
            check(!response.ok && object(response)["ok"] as? Bool == false, "open_url rejects '\(url)'")
        }
        check(BridgeOps.webURL("http://127.0.0.1:4317/") != nil && BridgeOps.webURL("HTTPS://example.com") != nil, "web URLs accepted")
        for bad in ["", "[]", "{}", #"{"op":1}"#, #"{"op":"click","args":[1]}"#] {
            check(BridgeRequest.parse(Data(bad.utf8)) == nil, "parse rejects '\(bad)'")
        }
        let typed = BridgeRequest.parse(Data(#"{"op":"click","args":{"x":-4,"y":2.5,"flag":true}}"#.utf8))
        check(typed?.point("x", "y") == CGPoint(x: -4, y: 2.5) && typed?.number("flag") == nil, "argument types")
        check(BridgeOps.cursorSpeed == "instant", "default cursor speed")
        for speed in ["slow", "normal", "fast", "instant"] {
            let result = send(#"{"op":"set_cursor_speed","args":{"speed":"\#(speed)"}}"#)
            check(result?.ok == true && BridgeOps.cursorSpeed == speed, "set speed \(speed)")
        }
        for invalid in [
            #"{"op":"set_cursor_speed"}"#,
            #"{"op":"audio_start"}"#,
            #"{"op":"audio_start","args":{"source":"speaker"}}"#,
            #"{"op":"audio_start","args":{"source":42}}"#,
            #"{"op":"set_cursor_speed","args":{"speed":"turbo"}}"#,
            #"{"op":"click","args":{"x":1,"y":1,"speed":false}}"#,
            #"{"op":"move_cursor","args":{"x":1,"y":1,"speed":null}}"#,
            #"{"op":"drag","args":{"from_x":1,"from_y":1,"to_x":2,"to_y":2,"speed":"bad"}}"#,
            #"{"op":"click","args":{"x":1}}"#,
            #"{"op":"click","args":{"x":1,"y":1,"button":"back"}}"#,
            #"{"op":"click","args":{"x":1,"y":1,"clicks":0}}"#,
            #"{"op":"key_combo","args":{"keys":["cmd","nope"]}}"#,
            #"{"op":"scroll","args":{"dy":"5"}}"#,
            #"{"op":"scroll","args":{"dy":5,"modifiers":["a"]}}"#,
            #"{"op":"click","args":{"x":1,"y":1,"modifiers":["bogus"]}}"#,
            #"{"op":"click","args":{"x":1,"y":1,"modifiers":"shift"}}"#,
            #"{"op":"drag","args":{"from_x":1,"from_y":1,"to_x":2,"to_y":2,"button":"back"}}"#,
            #"{"op":"drag","args":{"from_x":1,"from_y":1,"to_x":2,"to_y":2,"modifiers":[1]}}"#,
            #"{"op":"key_hold","args":{"down":true}}"#,
            #"{"op":"key_hold","args":{"key":"g"}}"#,
            #"{"op":"key_hold","args":{"key":"g","down":1}}"#,
            #"{"op":"key_hold","args":{"key":"mute","down":true}}"#,
            #"{"op":"key_hold","args":{"key":"new_tab","down":true}}"#,
            #"{"op":"focus_app","args":{}}"#,
            #"{"op":"nope"}"#,
        ] {
            let response = send(invalid)
            let detail = response.map { object($0)["detail"] as? String ?? "" } ?? ""
            check(response?.ok == false && (detail.hasPrefix("invalid arguments") || detail.hasPrefix("unknown op")), "rejects \(invalid)")
        }
        check(Keys.parse(["Command", "shift", "t"]) == KeyStroke(flags: [.maskCommand, .maskShift], codes: [17]), "key_combo mapping")
        check(Keys.parse(["browser_back"]) == KeyStroke(flags: .maskCommand, codes: [33]), "shortcut mapping")
        check(Keys.parse(["del"]) == KeyStroke(codes: [117]) && Keys.parse(["insert"]) == KeyStroke(codes: [114]), "del and insert")
        check(Keys.parse(["super", "a"]) == KeyStroke(flags: .maskCommand, codes: [0]) && Keys.parse(["win"]) == KeyStroke(flags: .maskCommand), "super and win")
        check(Keys.parse([]) == nil && Keys.parse(["cmd", "mute"]) == nil, "key_combo rejection")
        let long = String(repeating: "a", count: 19) + "😀"
        var epoch: UInt64 = 2
        var emitted = 0
        var released: [CGEventType] = []
        Input.started = epoch
        Input.generation = { epoch }
        Input.dispatch = { _ in
            emitted += 1
            epoch += 1
            OsBridge.releaseAllInputs { released.append($0.type) }
        }
        check(!Input.type(String(repeating: "x", count: 80)) && emitted == 1, "cancel during typing")
        check(released.filter { $0 == .keyUp }.count == 8 && released.suffix(3) == [.leftMouseUp, .rightMouseUp, .otherMouseUp], "release modifiers and buttons")
        epoch += 1
        Input.started = epoch
        check(Input.mouse(.leftMouseDown, .zero, .left) && !Input.mouse(.leftMouseDragged, .zero, .left) && emitted == 2, "cancel during drag")
        Input.generation = InputGeneration.read
        synthetic(check, send)
        Input.dispatch = { $0.post(tap: .cghidEventTap) }
        var buffer: CVPixelBuffer?
        if CVPixelBufferCreate(nil, 192, 120, kCVPixelFormatType_32BGRA, nil, &buffer) == kCVReturnSuccess,
           let buffer, CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess {
            let base = CVPixelBufferGetBaseAddress(buffer)!
            let stride = CVPixelBufferGetBytesPerRow(buffer)
            memset(base, 255, stride * 60)
            memset(base.advanced(by: stride * 60), 0, stride * 60)
            CVPixelBufferUnlockBaseAddress(buffer, [])
            if let digest = OsBridge.frameHash(buffer), let image = LiveFrameStream.copyImage(buffer) {
                let display = CGRect(x: -384, y: 10, width: 384, height: 240)
                let frame = LiveFrameStream.Frame(buffer: buffer, bounds: display, hash: digest, seq: 1, timestamp: 0)
                let bottom = CGRect(x: -384, y: 130, width: 384, height: 120)
                check(frame.digest(in: bottom) == OsBridge.fnv1a(Data(count: 48 * 30)) && digest != frame.digest(in: bottom), "scaled window crop")
                check(frame.digest(in: .zero) == digest && frame.digest(in: bottom.offsetBy(dx: 1, dy: 0)) == digest, "empty and offscreen use cached hash")
                check(frame.image(cropping: bottom)?.height == 60, "lazy cropped CGImage")
                let jpeg = object(BridgeOps.encodeCapture(image, points: display.width))
                let bytes = Data(base64Encoded: jpeg["bytes_b64"] as? String ?? "") ?? Data()
                check(bytes.starts(with: [0xff, 0xd8]) && jpeg["scale_factor"] as? Double == 0.5 &&
                      jpeg["content_hash"] as? String == OsBridge.fnv1a(bytes), "in-memory JPEG")
            } else { check(false, "copy BGRA frame") }
        } else { check(false, "synthetic frame buffer") }
        check(send(#"{"op":"stop_stream","args":{}}"#)?.json == #"{"ok":true}"#, "stop_stream ack")
        for request in [#"{"op":"frame_hash"}"#, #"{"op":"capture"}"#] {
            let began = Date()
            let response = send(request)
            check(Date().timeIntervalSince(began) < 6, "\(request) is bounded")
            let reply = response.map(object)
            if !CGPreflightScreenCaptureAccess() {
                check(reply?["error"] as? String == "permission_denied", "\(request) needs permission")
            } else if CGDisplayIsAsleep(CGMainDisplayID()) == 0 {
                check(response?.ok == true && (reply?["content_hash"] as? String)?.count == 16, "\(request) succeeds")
            }
        }
        check(Input.chunks(long).map(\.count) == [19, 2], "surrogate-safe chunking")
        let entries = ["window", "static_text", "static_text", "button"].enumerated().map { index, role in
            BridgeElement(element: AXUIElementCreateSystemWide(), node: UiNode(
                id: "n\(index)", role: role, title: "t", bounds: WireRect(x: 0, y: 0, w: 1, h: 1),
                enabled: true, focused: false, secure: false, actions: [], depth: UInt32(index),
                parent_id: index == 0 ? nil : "n\(index - 1)"))
        }
        let trimmed = OsBridge.trim(entries, to: 2)
        check(trimmed.map(\.node.id) == ["n0", "n3"] && trimmed.last?.node.parent_id == "n0", "interactive nodes survive the cap")
        check(OsBridge.fnv1a(Data("a".utf8)) == "af63dc4c8601ec8c", "fnv1a")
        let cursor = send(#"{"op":"cursor_pos"}"#)
        check(cursor?.ok == true && cursor.map { Set(object($0).keys) } == ["x", "y"], "cursor_pos keys")
        for invalid in [#"{"op":"element_at","args":{"x":1}}"#, #"{"op":"element_at","args":{"x":"1","y":1}}"#] {
            check(send(invalid).map { object($0)["error"] as? String } == "invalid_request", "rejects \(invalid)")
        }
        let session = daemon(
            #"{"op":"permissions","args":{}}"# + "\n\nnot json\n" + #"{"op":"cursor_pos"}"# + "\n"
                + #"{"op":"stop_stream","args":{}}"# + "\n"
                + #"{"op":"quit"}"# + "\n" + #"{"op":"permissions"}"# + "\n")
        check(session?.status == 0 && session?.lines.count == 5, "daemon replies once per request and stops at quit")
        if let lines = session?.lines, lines.count == 5 {
            check(lines[0]["accessibility"] is Bool, "daemon permissions")
            check(lines[1]["error"] as? String == "invalid_request", "daemon survives bad input")
            check(lines[2]["x"] is NSNumber && lines[2]["y"] is NSNumber, "daemon cursor_pos")
            check(lines[3]["ok"] as? Bool == true, "daemon stop_stream ack")
            check(lines[4]["ok"] as? Bool == true, "daemon quit ack")
        }
        let ended = daemon(#"{"op":"permissions"}"#)
        check(ended?.status == 0 && ended?.lines.count == 1, "daemon exits cleanly on EOF")
        if failures.isEmpty {
            print("os bridge self-test: ok")
            return 0
        }
        for name in failures { FileHandle.standardError.write(Data("FAIL \(name)\n".utf8)) }
        return 1
    }
}

@main
enum OsBridgeMain {
    static func main() {
        OsBridge.serveGrab()
        let arguments = Array(CommandLine.arguments.dropFirst())
        if arguments == ["--self-test"] { exit(SelfTest.run()) }
        if arguments == ["--daemon"] { Daemon.run() }
        let request: BridgeRequest?
        if arguments == ["--rpc"] {
            request = BridgeRequest.parse(FileHandle.standardInput.readDataToEndOfFile())
        } else if let op = arguments.first, !op.hasPrefix("-"), arguments.count <= 2 {
            let raw = arguments.count == 2 ? arguments[1] : "{}"
            let args = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any]
            request = args.map { BridgeRequest(op: op, args: $0) }
        } else {
            request = nil
        }
        let response = request.map(BridgeOps.handle)
            ?? BridgeOps.failure("invalid_request", "usage: starfall-os-macos --rpc | --daemon | --self-test | <op> [json-args]")
        print(response.json)
        exit(response.ok ? 0 : 1)
    }
}

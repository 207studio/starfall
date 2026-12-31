import Foundation

struct WirePoint: Codable, Equatable {
    var x: Int32
    var y: Int32
}

struct WireRect: Codable, Equatable {
    var x: Int32
    var y: Int32
    var w: UInt32
    var h: UInt32
}

enum AnnotationKind: String, Codable {
    case circle, arrow, box, text
}

struct Annotation: Codable, Equatable {
    var kind: AnnotationKind
    var rect: WireRect?
    var from: WirePoint?
    var to: WirePoint?
    var point: WirePoint?
    var text: String?
    var color = "#7b86eb"
    var bgColor = "#111827cc"

    enum CodingKeys: String, CodingKey {
        case kind, rect, from, to, point, text, color
        case bgColor = "bg_color"
    }
}

extension Annotation {
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(kind: try c.decode(AnnotationKind.self, forKey: .kind))
        rect = try c.decodeIfPresent(WireRect.self, forKey: .rect)
        from = try c.decodeIfPresent(WirePoint.self, forKey: .from)
        to = try c.decodeIfPresent(WirePoint.self, forKey: .to)
        point = try c.decodeIfPresent(WirePoint.self, forKey: .point)
        text = try c.decodeIfPresent(String.self, forKey: .text)
        color = try c.decodeIfPresent(String.self, forKey: .color) ?? color
        bgColor = try c.decodeIfPresent(String.self, forKey: .bgColor) ?? bgColor
    }
}

enum OverlayPhase: String, Codable {
    case observing, thinking, acting
    case skillReplay = "skill_replay"
    case confirming, done, error
}

enum VoiceState: String, Codable {
    case idle, listening, speaking, thinking, muted
}

enum GuideAdvance: String, Codable {
    case clickInRect = "click_in_rect"
    case treeChanged = "tree_changed"
    case manualNext = "manual_next"
}

struct GuideStep: Codable, Equatable {
    var index: UInt32
    var total: UInt32
    var targetRef: String?
    var rect: WireRect
    var title: String
    var hint: String
    var advanceOn: GuideAdvance

    enum CodingKeys: String, CodingKey {
        case index, total, rect, title, hint
        case targetRef = "target_ref"
        case advanceOn = "advance_on"
    }

    init(index: UInt32, total: UInt32, targetRef: String? = nil, rect: WireRect, title: String, hint: String, advanceOn: GuideAdvance = .clickInRect) {
        self.index = index
        self.total = total
        self.targetRef = targetRef
        self.rect = rect
        self.title = title
        self.hint = hint
        self.advanceOn = advanceOn
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        index = try c.decode(UInt32.self, forKey: .index)
        total = try c.decode(UInt32.self, forKey: .total)
        targetRef = try c.decodeIfPresent(String.self, forKey: .targetRef)
        rect = try c.decode(WireRect.self, forKey: .rect)
        title = try c.decode(String.self, forKey: .title)
        hint = try c.decode(String.self, forKey: .hint)
        advanceOn = try c.decodeIfPresent(GuideAdvance.self, forKey: .advanceOn) ?? .clickInRect
    }
}

struct ShowCommand: Equatable {
    var display: WireRect
    var window: WireRect?
    var target: WireRect?
    var cursor: WirePoint?
    var clickRipple = false
    var gaze: WirePoint?
    var phase = OverlayPhase.observing
    var label = ""
    var elapsedMs: UInt64 = 0
}

enum OverlayCommand: Codable, Equatable {
    case show(ShowCommand)
    case summon(display: WireRect?, at: WirePoint?)
    case dismiss
    case voiceState(VoiceState, audioLevel: UInt8?)
    case guide(display: WireRect, step: GuideStep)
    case annotate(display: WireRect, items: [Annotation], ttlMs: UInt32 = 4000)
    case clearAnnotations
    case hide
    case quit

    private enum Key: String, CodingKey {
        case type, display, window, target, cursor, gaze, phase, label, at, state, step
        case clickRipple = "click_ripple"
        case elapsedMs = "elapsed_ms"
        case audioLevel = "audio_level"
        case items
        case ttlMs = "ttl_ms"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        let type = try c.decode(String.self, forKey: .type)
        switch type {
        case "show":
            var show = ShowCommand(display: try c.decode(WireRect.self, forKey: .display))
            show.window = try c.decodeIfPresent(WireRect.self, forKey: .window)
            show.target = try c.decodeIfPresent(WireRect.self, forKey: .target)
            show.cursor = try c.decodeIfPresent(WirePoint.self, forKey: .cursor)
            show.clickRipple = try c.decodeIfPresent(Bool.self, forKey: .clickRipple) ?? false
            show.gaze = try c.decodeIfPresent(WirePoint.self, forKey: .gaze)
            show.phase = try c.decodeIfPresent(OverlayPhase.self, forKey: .phase) ?? .observing
            show.label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
            show.elapsedMs = try c.decodeIfPresent(UInt64.self, forKey: .elapsedMs) ?? 0
            self = .show(show)
        case "summon":
            self = .summon(
                display: try c.decodeIfPresent(WireRect.self, forKey: .display),
                at: try c.decodeIfPresent(WirePoint.self, forKey: .at))
        case "dismiss":
            self = .dismiss
        case "voice_state":
            self = .voiceState(
                try c.decode(VoiceState.self, forKey: .state),
                audioLevel: try c.decodeIfPresent(UInt8.self, forKey: .audioLevel))
        case "guide":
            self = .guide(
                display: try c.decode(WireRect.self, forKey: .display),
                step: try c.decode(GuideStep.self, forKey: .step))
        case "annotate":
            self = .annotate(
                display: try c.decode(WireRect.self, forKey: .display),
                items: try c.decode([Annotation].self, forKey: .items),
                ttlMs: try c.decodeIfPresent(UInt32.self, forKey: .ttlMs) ?? 4000)
        case "clear_annotations":
            self = .clearAnnotations
        case "hide":
            self = .hide
        case "quit":
            self = .quit
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: c, debugDescription: "unknown command \(type)")
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        switch self {
        case .show(let show):
            try c.encode("show", forKey: .type)
            try c.encode(show.display, forKey: .display)
            try c.encodeIfPresent(show.window, forKey: .window)
            try c.encodeIfPresent(show.target, forKey: .target)
            try c.encodeIfPresent(show.cursor, forKey: .cursor)
            try c.encode(show.clickRipple, forKey: .clickRipple)
            try c.encodeIfPresent(show.gaze, forKey: .gaze)
            try c.encode(show.phase, forKey: .phase)
            try c.encode(show.label, forKey: .label)
            try c.encode(show.elapsedMs, forKey: .elapsedMs)
        case .summon(let display, let at):
            try c.encode("summon", forKey: .type)
            try c.encodeIfPresent(display, forKey: .display)
            try c.encodeIfPresent(at, forKey: .at)
        case .dismiss:
            try c.encode("dismiss", forKey: .type)
        case .voiceState(let state, let level):
            try c.encode("voice_state", forKey: .type)
            try c.encode(state, forKey: .state)
            try c.encodeIfPresent(level, forKey: .audioLevel)
        case .guide(let display, let step):
            try c.encode("guide", forKey: .type)
            try c.encode(display, forKey: .display)
            try c.encode(step, forKey: .step)
        case .annotate(let display, let items, let ttlMs):
            try c.encode("annotate", forKey: .type)
            try c.encode(display, forKey: .display)
            try c.encode(items, forKey: .items)
            try c.encode(ttlMs, forKey: .ttlMs)
        case .clearAnnotations:
            try c.encode("clear_annotations", forKey: .type)
        case .hide:
            try c.encode("hide", forKey: .type)
        case .quit:
            try c.encode("quit", forKey: .type)
        }
    }

    static func parse(_ line: String) -> OverlayCommand? {
        try? JSONDecoder().decode(OverlayCommand.self, from: Data(line.utf8))
    }

    func wire() throws -> String {
        String(decoding: try JSONEncoder().encode(self), as: UTF8.self)
    }
}

import AppKit
import QuartzCore

extension CGRect {
    init(_ wire: WireRect) {
        self.init(x: Int(wire.x), y: Int(wire.y), width: Int(wire.w), height: Int(wire.h))
    }

    var center: CGPoint { CGPoint(x: midX, y: midY) }
}

extension CGPoint {
    init(_ wire: WirePoint) {
        self.init(x: Int(wire.x), y: Int(wire.y))
    }
}

struct Desktop {
    var screens: [CGRect]
    var pointer: CGPoint

    func screen(containing point: CGPoint) -> CGRect? {
        screens.first { $0.contains(point) }
    }

    func screen(for points: [CGPoint?]) -> CGRect {
        points.compactMap { $0 }.lazy.compactMap { screen(containing: $0) }.first
            ?? screen(containing: pointer) ?? screens.first ?? CGRect(x: 0, y: 0, width: 1280, height: 800)
    }
}

struct Guided: Equatable {
    var rect: CGRect
    var title: String
    var hint: String
    var progress: String?
}

struct Stage {
    static let restAfter = 4.0
    static let voiceHold = 2.0
    static let glideTime = 0.18
    static let rippleTime = 0.34
    static let fadeTime = 0.09

    private(set) var starVisible = false
    private var starScreen = CGRect.zero
    private(set) var annotations: [Annotation] = []
    private(set) var annotationsSince: Double?
    private(set) var annotationsTtl = 0.0
    private(set) var annotationScreen = CGRect.zero
    var visible: Bool { starVisible || !annotations.isEmpty }
    var screen: CGRect { starVisible ? starScreen : annotationScreen }
    private(set) var phase = OverlayPhase.observing
    private(set) var label = ""
    private(set) var target: CGRect?
    private(set) var guided: Guided?
    private(set) var voice = VoiceState.idle
    private(set) var level = 0.35
    private(set) var rippleSince: Double?
    private(set) var fadingSince: Double?
    private(set) var quitting = false
    private var voiceAt = 0.0
    private var from = CGPoint.zero
    private var to = CGPoint.zero
    private var glideSince = 0.0
    private var roused = 0.0

    var shown: Bool { starVisible && fadingSince == nil }

    mutating func apply(_ command: OverlayCommand, now: Double, desktop: Desktop) {
        switch command {
        case .annotate(let display, let items, let ttlMs):
            clearAnnotations()
            guard !items.isEmpty else { return }
            annotationScreen = desktop.screen(for: [CGRect(display).center])
            annotations = items
            annotationsSince = now
            annotationsTtl = Double(ttlMs) / 1000
            return
        case .clearAnnotations:
            clearAnnotations()
            return
        case .show(let show):
            let cursor = show.cursor.map(CGPoint.init)
            let goal = show.target.map { CGRect($0) }
            let next = desktop.screen(for: [cursor, goal?.center, CGRect(show.display).center])
            let tip = cursor ?? goal?.center ?? (shown ? to : desktop.pointer)
            appear(on: next, tip: tip, glide: true, now: now)
            phase = show.phase
            label = show.label
            target = goal
            guided = nil
            rippleSince = show.clickRipple ? now : nil
        case .summon(let display, let at):
            let bounds = display.map { CGRect($0) }
            let point = at.map(CGPoint.init)
            let tip = point ?? bounds.map { $0.contains(desktop.pointer) ? desktop.pointer : $0.center } ?? desktop.pointer
            appear(on: desktop.screen(for: [tip, bounds?.center]), tip: tip, glide: false, now: now)
            clearSession()
        case .dismiss:
            clearAnnotations()
            if shown { fadingSince = now }
            voice = .idle
        case .voiceState(let state, let audio):
            voice = state
            voiceAt = now
            level = audio.map { Double(min($0, 100)) / 100 } ?? 0.35
        case .guide(let display, let step):
            let rect = CGRect(step.rect)
            let next = desktop.screen(for: [rect.center, CGRect(display).center])
            let tip = CGPoint(x: rect.maxX - 3, y: rect.maxY - 3)
            appear(on: next, tip: tip, glide: shown, now: now)
            clearSession()
            let counted = step.total > 1 && step.index < step.total
            guided = Guided(
                rect: rect, title: step.title, hint: step.hint,
                progress: counted ? "\(step.index + 1)/\(step.total)" : nil)
        case .hide:
            conceal()
        case .quit:
            conceal()
            quitting = true
        }
        roused = now
    }

    private mutating func clearAnnotations() {
        annotations = []
        annotationsSince = nil
        annotationsTtl = 0
        annotationScreen = .zero
    }

    var separateAnnotations: Stage? {
        guard !annotations.isEmpty, annotationScreen != screen else { return nil }
        var copy = self
        copy.starVisible = false
        copy.fadingSince = nil
        return copy
    }

    private mutating func appear(on next: CGRect, tip: CGPoint, glide: Bool, now: Double) {
        if !shown && now - voiceAt > Stage.voiceHold { voice = .idle }
        let held = CGPoint(
            x: min(max(tip.x, next.minX), next.maxX - 36),
            y: min(max(tip.y, next.minY), next.maxY - 36))
        from = glide && shown && next == screen ? position(at: now) : held
        to = held
        glideSince = now
        starScreen = next
        starVisible = true
        fadingSince = nil
    }

    private mutating func clearSession() {
        phase = .observing
        label = ""
        target = nil
        guided = nil
        rippleSince = nil
    }

    private mutating func conceal() {
        starVisible = false
        clearAnnotations()
        fadingSince = nil
        voice = .idle
        clearSession()
    }

    mutating func settle(now: Double) {
        if let since = annotationsSince, annotationsTtl > 0, now - since >= annotationsTtl { clearAnnotations() }
        if let since = fadingSince, now - since >= Stage.fadeTime {
            starVisible = false
            fadingSince = nil
            clearSession()
        }
    }

    func position(at now: Double) -> CGPoint {
        let k = min(max((now - glideSince) / Stage.glideTime, 0), 1)
        let eased = 1 - pow(1 - k, 3)
        return CGPoint(x: from.x + (to.x - from.x) * eased, y: from.y + (to.y - from.y) * eased)
    }

    func opacity(at now: Double) -> Double {
        guard visible else { return 0 }
        guard let since = fadingSince else { return 1 }
        return max(0, 1 - (now - since) / Stage.fadeTime)
    }

    func annotationExpiry(at now: Double) -> Double? {
        guard let since = annotationsSince, annotationsTtl > 0 else { return nil }
        return max(0, since + annotationsTtl - now)
    }

    func needsAnimation(at now: Double) -> Bool {
        guard starVisible else { return false }
        if fadingSince != nil { return true }
        if voice == .listening || voice == .thinking || voice == .speaking { return true }
        if from != to && now - glideSince < Stage.glideTime { return true }
        if let since = rippleSince, now - since < Stage.rippleTime { return true }
        return guided != nil && now - roused < Stage.restAfter
    }

    func pulsing(at now: Double) -> Bool {
        guided != nil && now - roused < Stage.restAfter
    }
}

enum Palette {
    static func parseHex(_ raw: String, fallback: CGColor) -> CGColor {
        guard raw.first == "#", raw.count == 7 || raw.count == 9,
              raw.dropFirst().allSatisfy(\.isHexDigit), let value = UInt32(raw.dropFirst(), radix: 16) else { return fallback }
        return raw.count == 7 ? hex(value) : hex(value >> 8, CGFloat(value & 255) / 255)
    }

    static func hex(_ value: UInt32, _ alpha: CGFloat = 1) -> CGColor {
        CGColor(
            srgbRed: CGFloat((value >> 16) & 0xff) / 255,
            green: CGFloat((value >> 8) & 0xff) / 255,
            blue: CGFloat(value & 0xff) / 255,
            alpha: alpha)
    }

    static let periwinkle = hex(0xd6a43a)
    static let deep = hex(0xb8871c)
    static let coral = hex(0xcd7c5c)
    static let sage = hex(0xa8bda0)
    static let paper = hex(0xffffff, 0.97)
    static let ink = hex(0x1b1838)
    static let inkSoft = hex(0x4a4663)

    static func body(_ phase: OverlayPhase) -> CGColor {
        switch phase {
        case .confirming, .error: return coral
        case .done: return sage
        default: return periwinkle
        }
    }
}

enum StarShape {
    static let longArm: CGFloat = 23
    static let shortArm: CGFloat = 10
    static let waist: CGFloat = 2.8
    static let center = CGPoint(x: longArm * 0.7071, y: longArm * 0.7071)
    static let extent = CGRect(x: 0, y: 0, width: 32, height: 32)

    static var path: CGPath {
        func polar(_ degrees: CGFloat, _ radius: CGFloat) -> CGPoint {
            let a = degrees * .pi / 180
            return CGPoint(x: center.x + cos(a) * radius, y: center.y + sin(a) * radius)
        }
        let path = CGMutablePath()
        path.move(to: .zero)
        path.addQuadCurve(to: polar(315, shortArm), control: polar(270, waist))
        path.addQuadCurve(to: polar(45, shortArm), control: polar(0, waist))
        path.addQuadCurve(to: polar(135, shortArm), control: polar(90, waist))
        path.addQuadCurve(to: .zero, control: polar(180, waist))
        path.closeSubpath()
        return path
    }
}

enum CardPlacement {
    static func origin(size: CGSize, anchor: CGRect, star: CGRect, bounds: CGRect) -> CGPoint {
        let gap: CGFloat = 12
        let both = anchor.union(star)
        let candidates = [
            CGPoint(x: anchor.minX, y: both.maxY + gap),
            CGPoint(x: anchor.minX, y: both.minY - gap - size.height),
            CGPoint(x: both.maxX + gap, y: anchor.minY),
            CGPoint(x: both.minX - gap - size.width, y: anchor.minY),
        ]
        let inner = bounds.insetBy(dx: 8, dy: 8)
        func held(_ p: CGPoint) -> CGPoint {
            CGPoint(
                x: min(max(p.x, inner.minX), inner.maxX - size.width),
                y: min(max(p.y, inner.minY), inner.maxY - size.height))
        }
        for candidate in candidates {
            let rect = CGRect(origin: held(candidate), size: size)
            if !rect.intersects(anchor) && !rect.intersects(star) { return rect.origin }
        }
        return held(candidates[0])
    }
}

final class StarRenderer {
    let root = CALayer()
    let annotationsLayer = CALayer()
    private let starGroup = CALayer()
    private var renderedItems: [Annotation] = []
    private var renderedScreen = CGRect.zero
    private let halo = CAShapeLayer()
    private let outline = CAShapeLayer()
    private let ripple = CAShapeLayer()
    private let voiceRings = [CAShapeLayer(), CAShapeLayer()]
    private let star = CAShapeLayer()
    private let card = CALayer()
    private var cardKey = ""

    init() {
        root.isGeometryFlipped = true
        root.addSublayer(annotationsLayer)
        root.addSublayer(starGroup)
        for layer in [outline, halo, ripple] + voiceRings + [star] {
            layer.fillColor = nil
            starGroup.addSublayer(layer)
        }
        starGroup.addSublayer(card)
        star.path = StarShape.path
        star.strokeColor = Palette.hex(0xffffff)
        star.lineWidth = 1.8
        star.lineJoin = .round
        star.shadowOffset = .zero
        star.shadowColor = Palette.deep
        star.shadowRadius = 9
        star.shadowOpacity = 0.95
        halo.strokeColor = Palette.periwinkle
        halo.shadowColor = Palette.periwinkle
        halo.shadowOffset = .zero
        halo.shadowRadius = 8
        halo.shadowOpacity = 0.9
        outline.strokeColor = Palette.hex(0xd6a43a, 0.85)
        outline.lineWidth = 2
    }

    func draw(_ stage: Stage, now: Double, scale: CGFloat) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        starGroup.opacity = Float(stage.opacity(at: now))
        starGroup.isHidden = !stage.starVisible
        starGroup.frame = root.bounds
        root.isHidden = !stage.visible
        let items = stage.annotationScreen == stage.screen ? stage.annotations : []
        if items != renderedItems || renderedScreen != stage.screen || annotationsLayer.contentsScale != scale {
            renderedItems = items
            renderedScreen = stage.screen
            annotationsLayer.contentsScale = scale
            annotationsLayer.frame = CGRect(origin: .zero, size: stage.screen.size)
            annotationsLayer.sublayers = items.compactMap { annotation($0, screen: stage.screen, scale: scale) }
        }
        guard stage.starVisible else { return }
        let origin = stage.screen.origin
        func local(_ r: CGRect) -> CGRect { r.offsetBy(dx: -origin.x, dy: -origin.y) }
        let absolute = stage.position(at: now)
        let tip = CGPoint(x: absolute.x - origin.x, y: absolute.y - origin.y)
        let center = CGPoint(x: tip.x + StarShape.center.x, y: tip.y + StarShape.center.y)
        let breath = stage.pulsing(at: now) ? (1 - cos(now * 2 * .pi / 1.4)) / 2 : 0.35

        star.position = tip
        star.fillColor = Palette.body(stage.phase)
        let beat = stage.voice == .speaking ? 1 + 0.12 * stage.level * abs(sin(now * 9)) : 1
        star.setAffineTransform(CGAffineTransform(scaleX: beat, y: beat))

        if let guided = stage.guided {
            let rect = local(guided.rect).insetBy(dx: -6, dy: -6)
            halo.isHidden = false
            halo.path = CGPath(roundedRect: rect, cornerWidth: min(11, rect.width / 2), cornerHeight: min(11, rect.height / 2), transform: nil)
            halo.lineWidth = 2.5 + 2 * breath
            halo.opacity = Float(0.65 + 0.35 * breath)
        } else {
            halo.isHidden = true
        }

        if let target = stage.target {
            outline.isHidden = false
            outline.path = CGPath(rect: local(target).insetBy(dx: -3, dy: -3), transform: nil)
        } else {
            outline.isHidden = true
        }

        func circle(_ radius: CGFloat) -> CGRect {
            CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)
        }

        if let since = stage.rippleSince, now - since < Stage.rippleTime {
            let k = (now - since) / Stage.rippleTime
            ripple.isHidden = false
            ripple.path = CGPath(ellipseIn: CGRect(x: tip.x - 8 - 22 * k, y: tip.y - 8 - 22 * k, width: 16 + 44 * k, height: 16 + 44 * k), transform: nil)
            ripple.strokeColor = Palette.body(stage.phase)
            ripple.lineWidth = 3
            ripple.opacity = Float(1 - k)
        } else {
            ripple.isHidden = true
        }

        for (i, ring) in voiceRings.enumerated() {
            ring.isHidden = true
            ring.strokeColor = Palette.periwinkle
            ring.lineWidth = 2
            switch stage.voice {
            case .listening where i == 0:
                let k = (1 - cos(now * 2 * .pi / 1.1)) / 2
                ring.isHidden = false
                ring.path = CGPath(ellipseIn: circle(21 + 6 * k + 10 * stage.level), transform: nil)
                ring.opacity = Float(0.9 - 0.4 * k)
            case .thinking where i == 0:
                let turn = now * 4
                let path = CGMutablePath()
                path.addArc(center: center, radius: 23, startAngle: turn, endAngle: turn + 4.2, clockwise: false)
                ring.isHidden = false
                ring.path = path
                ring.opacity = 0.9
            case .speaking:
                let k = (now / 0.9 + Double(i) * 0.5).truncatingRemainder(dividingBy: 1)
                ring.isHidden = false
                ring.path = CGPath(ellipseIn: circle(18 + 22 * k), transform: nil)
                ring.opacity = Float((1 - k) * (0.5 + 0.5 * stage.level))
            default:
                break
            }
        }

        let bounds = CGRect(origin: .zero, size: stage.screen.size)
        let starRect = StarShape.extent.offsetBy(dx: tip.x, dy: tip.y)
        if let guided = stage.guided {
            layoutCard(
                title: guided.title, hint: guided.hint, progress: guided.progress,
                anchor: local(guided.rect).insetBy(dx: -8, dy: -8), star: starRect, bounds: bounds, scale: scale)
        } else {
            layoutCard(
                title: stage.label, hint: "", progress: nil,
                anchor: starRect, star: starRect, bounds: bounds, scale: scale)
        }
    }

    private func annotation(_ item: Annotation, screen: CGRect, scale: CGFloat) -> CALayer? {
        func local(_ p: WirePoint) -> CGPoint { CGPoint(x: CGFloat(p.x) - screen.minX, y: CGFloat(p.y) - screen.minY) }
        let rect = item.rect.map { CGRect($0).offsetBy(dx: -screen.minX, dy: -screen.minY) }
        let color = Palette.parseHex(item.color, fallback: Palette.periwinkle)
        let shape = CAShapeLayer()
        shape.contentsScale = scale
        shape.strokeColor = color
        shape.fillColor = nil
        shape.lineWidth = 3
        switch item.kind {
        case .circle:
            guard let area = rect ?? item.point.map({ p in
                let center = local(p)
                return CGRect(x: center.x - 28, y: center.y - 28, width: 56, height: 56)
            }), !area.isEmpty else { return nil }
            shape.path = CGPath(ellipseIn: area, transform: nil)
            shape.shadowColor = color
            shape.shadowOffset = .zero
            shape.shadowOpacity = 0.9
            shape.shadowRadius = 6
        case .box:
            guard let rect, !rect.isEmpty else { return nil }
            shape.path = CGPath(roundedRect: rect, cornerWidth: 8, cornerHeight: 8, transform: nil)
            shape.fillColor = color.copy(alpha: 0.12)
        case .arrow:
            guard let a = item.from.map(local), let b = item.to.map(local) else { return nil }
            let distance = hypot(b.x - a.x, b.y - a.y)
            guard distance > 0 else { return nil }
            let length = min(15, distance * 0.8)
            let dx = (b.x - a.x) / distance * length, dy = (b.y - a.y) / distance * length
            let base = CGPoint(x: b.x - dx, y: b.y - dy)
            let line = CGMutablePath()
            line.move(to: a)
            line.addLine(to: base)
            shape.path = line
            shape.lineWidth = 3.5
            shape.lineCap = .round
            let triangle = CGMutablePath()
            triangle.move(to: b)
            triangle.addLine(to: CGPoint(x: base.x - dy * 0.5, y: base.y + dx * 0.5))
            triangle.addLine(to: CGPoint(x: base.x + dy * 0.5, y: base.y - dx * 0.5))
            triangle.closeSubpath()
            let head = CAShapeLayer()
            head.contentsScale = scale
            head.path = triangle
            head.fillColor = color
            shape.addSublayer(head)
        case .text:
            guard let p = item.point.map(local) ?? rect?.origin, let text = item.text, !text.isEmpty else { return nil }
            let value = NSAttributedString(string: text, attributes: [
                .font: NSFont.systemFont(ofSize: 15, weight: .semibold), .foregroundColor: NSColor.white,
            ])
            let width = min(screen.width, ceil(value.size().width) + 26)
            let height = min(screen.height, ceil(value.size().height) + 14)
            let pill = CALayer()
            pill.frame = CGRect(x: min(max(0, p.x), screen.width - width), y: min(max(0, p.y), screen.height - height),
                                width: width, height: height)
            pill.cornerRadius = height / 2
            pill.borderColor = color
            pill.borderWidth = 1.5
            pill.backgroundColor = Palette.parseHex(item.bgColor, fallback: Palette.hex(0x111827, 0.8))
            let label = CATextLayer()
            label.contentsScale = scale
            label.string = value
            label.truncationMode = .end
            label.frame = pill.bounds.insetBy(dx: 12, dy: 6)
            pill.addSublayer(label)
            return pill
        }
        return shape
    }

    private func layoutCard(title: String, hint: String, progress: String?, anchor: CGRect, star: CGRect, bounds: CGRect, scale: CGFloat) {
        let lines: [(String, NSFont, CGColor)] = [
            (title, .boldSystemFont(ofSize: 14), Palette.ink),
            (hint, .systemFont(ofSize: 13), Palette.inkSoft),
            (progress ?? "", .systemFont(ofSize: 11), Palette.deep),
        ].filter { !$0.0.isEmpty }
        card.isHidden = lines.isEmpty
        guard !lines.isEmpty else { return }
        let key = "\(title)\u{0}\(hint)\u{0}\(progress ?? "")\u{0}\(scale)"
        if key != cardKey {
            cardKey = key
            card.sublayers = nil
            let limit: CGFloat = 300
            let strings = lines.map { line in
                NSAttributedString(string: String(line.0.prefix(280)), attributes: [
                    .font: line.1,
                    .foregroundColor: NSColor(cgColor: line.2) ?? .black,
                ])
            }
            let sizes = strings.map { string -> CGSize in
                let box = string.boundingRect(
                    with: CGSize(width: limit, height: 200),
                    options: [.usesLineFragmentOrigin, .usesFontLeading])
                return CGSize(width: ceil(box.width) + 2, height: ceil(box.height) + 1)
            }
            let width = sizes.map(\.width).max() ?? 0
            var y: CGFloat = 10
            for (string, size) in zip(strings, sizes) {
                let text = CATextLayer()
                text.string = string
                text.isWrapped = true
                text.contentsScale = scale
                text.frame = CGRect(x: 14, y: y, width: width, height: size.height)
                card.addSublayer(text)
                y += size.height + 3
            }
            card.bounds = CGRect(x: 0, y: 0, width: width + 28, height: y + 7)
            card.anchorPoint = .zero
            card.backgroundColor = Palette.paper
            card.cornerRadius = 12
            card.borderWidth = 1.5
            card.borderColor = Palette.periwinkle
            card.shadowColor = Palette.hex(0x000000)
            card.shadowOpacity = 0.22
            card.shadowRadius = 10
            card.shadowOffset = .zero
        }
        card.position = CardPlacement.origin(size: card.bounds.size, anchor: anchor, star: star, bounds: bounds)
    }
}

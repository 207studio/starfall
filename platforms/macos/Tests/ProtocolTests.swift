import AppKit

var failures = 0

func expect(_ condition: Bool, _ what: String) {
    if !condition {
        failures += 1
        print("FAIL \(what)")
    }
}

func object(_ text: String) -> NSDictionary? {
    (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? NSDictionary
}

@main
enum ProtocolTests {
    static func main() {
        OsBridge.serveGrab()
        captureChecks()
        screenshots()
        collection()
        latch()
        roundtrips()
        rejections()
        stage()
        annotations()
        cards()
        print(failures == 0 ? "protocol tests: ok" : "protocol tests: \(failures) failed")
        exit(failures == 0 ? 0 : 1)
    }

    static func roundtrips() {
        let wires = [
            #"{"type":"clear_annotations"}"#,
            ##"{"type":"annotate","display":{"x":0,"y":0,"w":640,"h":400},"items":[{"kind":"circle","point":{"x":80,"y":60},"color":"#ff0000","bg_color":"#000000ff"}],"ttl_ms":500}"##,
            #"{"type":"show","display":{"x":0,"y":0,"w":1920,"h":1080},"click_ripple":false,"phase":"observing","label":"","elapsed_ms":0}"#,
            #"{"type":"show","display":{"x":-1920,"y":0,"w":1920,"h":1080},"window":{"x":1,"y":2,"w":3,"h":4},"target":{"x":5,"y":6,"w":7,"h":8},"cursor":{"x":9,"y":10},"click_ripple":true,"gaze":{"x":11,"y":12},"phase":"skill_replay","label":"go","elapsed_ms":42}"#,
            #"{"type":"summon"}"#,
            #"{"type":"summon","display":{"x":0,"y":0,"w":10,"h":10},"at":{"x":400,"y":300}}"#,
            #"{"type":"dismiss"}"#,
            #"{"type":"voice_state","state":"muted"}"#,
            #"{"type":"voice_state","state":"speaking","audio_level":255}"#,
            #"{"type":"guide","display":{"x":0,"y":0,"w":1920,"h":1080},"step":{"index":0,"total":3,"target_ref":"@m1","rect":{"x":100,"y":200,"w":80,"h":32},"title":"Click Save","hint":"Press to save settings","advance_on":"click_in_rect"}}"#,
            #"{"type":"hide"}"#,
            #"{"type":"quit"}"#,
        ]
        for wire in wires {
            guard let command = OverlayCommand.parse(wire), let again = try? command.wire() else {
                expect(false, "parse \(wire)")
                continue
            }
            expect(object(again) == object(wire), "same wire \(wire) -> \(again)")
            expect(OverlayCommand.parse(again) == command, "roundtrip \(wire)")
        }
        for phase in ["observing", "thinking", "acting", "skill_replay", "confirming", "done", "error"] {
            expect(OverlayPhase(rawValue: phase) != nil, "phase \(phase)")
        }
        for state in ["idle", "listening", "speaking", "thinking", "muted"] {
            expect(VoiceState(rawValue: state) != nil, "voice \(state)")
        }
        for advance in ["click_in_rect", "tree_changed", "manual_next"] {
            expect(GuideAdvance(rawValue: advance) != nil, "advance \(advance)")
        }
    }

    static func rejections() {
        for bad in [
            "", "{}", "not json", #"{"type":"bark"}"#, #"{"type":"show"}"#,
            #"{"type":"voice_state","state":"guiding"}"#,
            #"{"type":"voice_state","state":"idle","audio_level":256}"#,
            #"{"type":"guide","display":{"x":0,"y":0,"w":1,"h":1}}"#,
            #"{"type":"annotate","display":{"x":0,"y":0,"w":1,"h":1},"items":[{"kind":"oval"}]}"#,
        ] {
            expect(OverlayCommand.parse(bad) == nil, "reject \(bad)")
        }
    }

    static func stage() {
        let left = CGRect(x: -1000, y: 0, width: 1000, height: 800)
        let main = CGRect(x: 0, y: 0, width: 1280, height: 800)
        let desktop = Desktop(screens: [main, left], pointer: CGPoint(x: 50, y: 60))
        var stage = Stage()
        stage.apply(.voiceState(.listening, audioLevel: 50), now: 1, desktop: desktop)
        expect(!stage.visible && !stage.needsAnimation(at: 1), "hidden voice schedules nothing")
        stage.apply(.summon(display: nil, at: WirePoint(x: -400, y: 300)), now: 2, desktop: desktop)
        expect(stage.screen == left, "summon picks the screen under the point")
        expect(stage.position(at: 2) == CGPoint(x: -400, y: 300), "summon is immediate")
        expect(stage.voice == .listening, "early voice is kept")
        expect(stage.needsAnimation(at: 100), "active voice keeps animating")
        stage.apply(.voiceState(.idle, audioLevel: nil), now: 3, desktop: desktop)
        expect(!stage.needsAnimation(at: 3), "static summon rests immediately without guided halo")
        let guideCmd = OverlayCommand.guide(
            display: WireRect(x: 0, y: 0, w: 1280, h: 800),
            step: GuideStep(index: 0, total: 2, targetRef: nil, rect: WireRect(x: 10, y: 10, w: 80, h: 30),
                            title: "Click", hint: "Here", advanceOn: .clickInRect))
        stage.apply(guideCmd, now: 3, desktop: desktop)
        expect(stage.needsAnimation(at: 6.9) && !stage.needsAnimation(at: 7), "guided halo rests after four seconds")
        let glideCmd = OverlayCommand.show(ShowCommand(
            display: WireRect(x: 0, y: 0, w: 1280, h: 800), window: nil, target: nil,
            cursor: WirePoint(x: 200, y: 200), clickRipple: true, gaze: nil, phase: .acting, label: "", elapsedMs: 0))
        stage.apply(glideCmd, now: 7, desktop: desktop)
        expect(stage.needsAnimation(at: 7.1) && stage.needsAnimation(at: 7.3) && !stage.needsAnimation(at: 7.4), "show animates only during glide and ripple")
        stage.apply(.dismiss, now: 8, desktop: desktop)
        stage.settle(now: 9)
        expect(!stage.visible && !stage.needsAnimation(at: 9), "dismiss ends quiet")
        stage.apply(.summon(display: nil, at: nil), now: 10, desktop: desktop)
        expect(stage.position(at: 10) == desktop.pointer, "summon defaults to the pointer")
        stage.apply(.hide, now: 11, desktop: desktop)
        expect(!stage.visible && !stage.needsAnimation(at: 11), "hide is immediate")
    }

    static func annotations() {
        let wire = #"{"type":"annotate","display":{"x":-640,"y":0,"w":640,"h":400},"items":[{"kind":"circle","rect":{"x":-620,"y":20,"w":60,"h":40}},{"kind":"arrow","from":{"x":-500,"y":60},"to":{"x":-400,"y":30}},{"kind":"box","rect":{"x":-390,"y":40,"w":80,"h":50}},{"kind":"text","rect":{"x":-5,"y":390,"w":2,"h":2},"text":"Save"}]}"#
        guard let command = OverlayCommand.parse(wire), case .annotate(let display, let items, let ttl) = command,
              let encoded = try? command.wire() else { return expect(false, "parse annotations") }
        expect(OverlayCommand.parse(encoded) == command && ttl == 4000 && items.map(\.kind) == [.circle, .arrow, .box, .text], "annotation roundtrip")
        expect(items.allSatisfy { $0.color == "#d6a43a" && $0.bgColor == "#111827cc" }, "default colors")
        expect(Palette.parseHex("#D6A43A", fallback: Palette.ink) == Palette.periwinkle, "hex rgb")
        expect(Palette.parseHex("#111827cc", fallback: Palette.ink) == Palette.hex(0x111827, 0.8), "hex rgba")
        expect(Palette.parseHex("#-12345", fallback: Palette.ink) == Palette.ink, "invalid hex")
        let main = CGRect(x: 0, y: 0, width: 640, height: 400)
        let desktop = Desktop(screens: [main, CGRect(display)], pointer: CGPoint(x: 50, y: 60))
        var stage = Stage()
        stage.apply(command, now: 1, desktop: desktop)
        let renderer = StarRenderer()
        renderer.root.frame = main
        renderer.draw(stage, now: 1, scale: 2)
        let layers = renderer.annotationsLayer.sublayers ?? []
        expect(!stage.starVisible && stage.screen == CGRect(display) && layers.count == 4, "annotations only")
        if layers.count == 4 {
            expect((layers[0] as? CAShapeLayer)?.path?.boundingBox == CGRect(x: 20, y: 20, width: 60, height: 40), "local ellipse")
            expect(layers[1].sublayers?.first is CAShapeLayer && (layers[2] as? CAShapeLayer)?.fillColor?.alpha == 0.12, "arrowhead and box")
            expect(main.contains(layers[3].frame) && layers[3].sublayers?.first is CATextLayer, "clamped text")
        }
        var cleared = stage
        cleared.apply(.clearAnnotations, now: 2, desktop: desktop)
        renderer.draw(cleared, now: 2, scale: 2)
        expect(renderer.root.isHidden && renderer.annotationsLayer.sublayers?.isEmpty != false, "clear removes rendered annotations")
        renderer.draw(stage, now: 3, scale: 2)
        expect(renderer.annotationsLayer.sublayers?.count == 4, "redraw after clearing")
        stage.settle(now: 4.999)
        expect(stage.visible && !stage.needsAnimation(at: 4.999) && stage.annotationExpiry(at: 4.999) != nil, "finite annotations use one-shot expiration")
        stage.settle(now: 5)
        expect(!stage.visible && stage.annotations.isEmpty && !stage.needsAnimation(at: 5) && stage.annotationExpiry(at: 5) == nil, "ttl expiry")
        stage.apply(.annotate(display: display, items: items, ttlMs: 0), now: 6, desktop: desktop)
        stage.settle(now: 100)
        expect(stage.visible && !stage.needsAnimation(at: 100) && stage.annotationExpiry(at: 100) == nil, "persistent annotations rest")
        stage.apply(.summon(display: nil, at: nil), now: 101, desktop: desktop)
        stage.apply(command, now: 102, desktop: desktop)
        expect(stage.screen == main && stage.separateAnnotations?.screen == CGRect(display), "independent screens")
        stage.settle(now: 106)
        expect(stage.shown && stage.position(at: 106) == desktop.pointer && stage.annotations.isEmpty, "star survives expiry")
        for action in [OverlayCommand.clearAnnotations, .dismiss, .hide, .quit] {
            stage.apply(command, now: 107, desktop: desktop)
            stage.apply(action, now: 108, desktop: desktop)
            expect(stage.annotations.isEmpty && stage.shown == (action == .clearAnnotations), "clear \(action)")
        }
    }

    static func cards() {
        let bounds = CGRect(x: 0, y: 0, width: 800, height: 600)
        let size = CGSize(width: 240, height: 80)
        for x in [0, 300, 760] {
            for y in [0, 300, 570] {
                let anchor = CGRect(x: x, y: y, width: 40, height: 30)
                let star = StarShape.extent.offsetBy(dx: anchor.maxX - 3, dy: anchor.maxY - 3)
                let card = CGRect(
                    origin: CardPlacement.origin(size: size, anchor: anchor, star: star, bounds: bounds), size: size)
                expect(bounds.contains(card) && !card.intersects(anchor) && !card.intersects(star), "card clear at \(x),\(y)")
            }
        }
        expect(StarShape.path.contains(StarShape.center), "star is solid")
        let box = StarShape.path.boundingBoxOfPath
        expect(abs(box.minX) < 0.01 && abs(box.minY) < 0.01, "long arm is the tip")
    }
}

extension ProtocolTests {
    static func screenshots() {
        let began = Date()
        let never: Int? = OsBridge.bounded(until: .now() + 0.05) { _ in }
        let stuck: Int? = OsBridge.bounded(until: .now() + 0.05) { _ in Thread.sleep(forTimeInterval: 1) }
        expect(never == nil && stuck == nil && Date().timeIntervalSince(began) < 0.9, "silent or blocking capture times out")
        expect(OsBridge.bounded(until: .now() + 5) { $0(7) } == 7, "bounded reply")
        let context = CGContext(data: nil, width: 20, height: 10, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        context.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
        context.fill(CGRect(x: 0, y: 0, width: 20, height: 10))
        let piece = (image: context.makeImage()!, area: CGRect(x: 0, y: 0, width: 10, height: 5))
        let whole = OsBridge.compose([piece], into: CGRect(x: -10, y: 0, width: 20, height: 10), scale: 2)
        let pixels = whole.map(NSBitmapImageRep.init(cgImage:))
        expect(whole?.width == 40 && whole?.height == 20, "partly offscreen capture keeps its size")
        expect(pixels?.colorAt(x: 30, y: 5)?.alphaComponent == 1 && pixels?.colorAt(x: 30, y: 15)?.alphaComponent == 0
               && pixels?.colorAt(x: 10, y: 5)?.alphaComponent == 0, "partly offscreen capture keeps its place")
        guard CGPreflightScreenCaptureAccess(), CGDisplayIsAsleep(CGMainDisplayID()) == 0 else { return }
        let origin = CGDisplayBounds(CGMainDisplayID()).origin
        let start = Date()
        let live = OsBridge.capture(CGRect(origin: origin, size: CGSize(width: 64, height: 40)), nominal: true)
        expect(live?.width == 64 && live?.height == 40 && Date().timeIntervalSince(start) < 6, "live capture")
    }

    static func collection() {
        func entry(_ index: Int, _ role: String, focused: Bool = false) -> BridgeElement {
            BridgeElement(element: AXUIElementCreateApplication(pid_t(index + 1)), node: UiNode(
                id: "n\(index)", role: role, title: "t", bounds: WireRect(x: 0, y: 0, w: 1, h: 1), enabled: true,
                focused: focused, secure: false, actions: [], depth: index == 0 ? 0 : 1, parent_id: index == 0 ? nil : "n0"))
        }
        let entries = [entry(0, "window"), entry(1, "group"), entry(2, "static_text")]
            + (3..<10).map { entry($0, "button") } + [entry(10, "unknown", focused: true)]
        expect(OsBridge.trim(entries, to: 4).map(\.node.id) == ["n0", "n3", "n4", "n10"], "focused node survives the cap")
        expect(OsBridge.trim(entries, to: 10).map(\.node.id) == entries.map(\.node.id).filter { $0 != "n1" }, "containers go first")
        let deep = AXUIElementCreateApplication(100)
        let middle = AXUIElementCreateApplication(101)
        let place = OsBridge.anchor(deep, in: entries) { CFEqual($0, deep) ? middle : entries[3].element }
        expect(place.id == "n3" && place.depth == 3, "focused node hangs off its nearest kept ancestor")
        let orphan = OsBridge.anchor(deep, in: entries) { _ in nil }
        expect(orphan.id == "n0" && orphan.depth == 1, "orphan focus hangs off the root")
    }

    static func latch() {
        var value: UInt64 = 4
        InputGeneration.state = ({ value }, { value = $0 })
        defer { InputGeneration.state = InputGeneration.system }
        InputGeneration.publish(stopped: true)
        expect(value == 7 && InputGeneration.read() & 1 == 1, "stop latches")
        InputGeneration.publish(stopped: false)
        expect(value == 8, "reset clears the latch in a new generation")
    }

    static func captureChecks() {
        let rect = CGRect(x: -300, y: 50, width: 200, height: 100)
        let windows: [[String: Any]] = ["starfall-hud", "Notes", "starfall-overlay", "Other"].enumerated().map { i, owner in
            [kCGWindowOwnerPID as String: NSNumber(value: i + 10), kCGWindowNumber as String: NSNumber(value: i + 1),
             kCGWindowLayer as String: 0, kCGWindowOwnerName as String: owner, kCGWindowBounds as String: rect.dictionaryRepresentation]
        }
        expect(OsBridge.captureIDs(windows, ownPID: 13) == [2], "HUD, overlay and local windows excluded")
        var snapshot = UiTreeSnapshot(app_pid: 11)
        OsBridge.identifyWindow(&snapshot, window: nil, windows: windows)
        expect(snapshot.window_id == 2 && snapshot.window_bounds.quartzRect == rect, "window without AX")
        snapshot.window_id = OsBridge.windowID(pid: 11, bounds: snapshot.window_bounds, title: "", windows: windows)
        expect(snapshot.window_id == 2, "window identity")
        let button = UiNode(id: "button", role: "button", title: "", bounds: snapshot.window_bounds, enabled: true,
                            focused: false, secure: false, actions: [], depth: 1)
        snapshot.nodes = Array(repeating: button, count: 7)
        var reads = 0
        func read(_ area: CGRect) -> [(String, CGRect)] {
            expect(area == rect, "window crop")
            reads += 1
            return [("전송", CGRect(x: 0.25, y: 0.5, width: 0.5, height: 0.25))]
        }
        OsBridge.appendOCR(to: &snapshot, read: read)
        expect(snapshot.nodes.last?.title == "전송" && snapshot.nodes.last?.bounds == WireRect(x: -250, y: 75, w: 100, h: 25), "OCR global points")
        snapshot.nodes.append(button)
        OsBridge.appendOCR(to: &snapshot, read: read)
        expect(reads == 1, "OCR skipped at eight controls")
        snapshot.nodes.removeLast()
        snapshot.nodes[0].secure = true
        OsBridge.appendOCR(to: &snapshot, read: read)
        expect(snapshot.nodes.count == 8 && reads == 2, "OCR skips secure fields")
        let context = CGContext(data: nil, width: 96, height: 60, bitsPerComponent: 8, bytesPerRow: 96,
                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
        let before = OsBridge.frameHash(context.makeImage()!)
        expect(before == OsBridge.fnv1a(Data(count: 48 * 30)), "48 by 30 gray samples")
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(CGRect(x: 20, y: 10, width: 30, height: 20))
        let after = OsBridge.frameHash(context.makeImage()!)
        expect(before != after && after == OsBridge.frameHash(context.makeImage()!), "changed then stable frame")
    }
}

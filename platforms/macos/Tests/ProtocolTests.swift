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
        captureChecks()
        roundtrips()
        rejections()
        stage()
        cards()
        print(failures == 0 ? "protocol tests: ok" : "protocol tests: \(failures) failed")
        exit(failures == 0 ? 0 : 1)
    }

    static func roundtrips() {
        let wires = [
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
        expect(stage.needsAnimation(at: 6.9) && !stage.needsAnimation(at: 7), "idle rests after four seconds")
        stage.apply(.dismiss, now: 8, desktop: desktop)
        stage.settle(now: 9)
        expect(!stage.visible && !stage.needsAnimation(at: 9), "dismiss ends quiet")
        stage.apply(.summon(display: nil, at: nil), now: 10, desktop: desktop)
        expect(stage.position(at: 10) == desktop.pointer, "summon defaults to the pointer")
        stage.apply(.hide, now: 11, desktop: desktop)
        expect(!stage.visible && !stage.needsAnimation(at: 11), "hide is immediate")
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

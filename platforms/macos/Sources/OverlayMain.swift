import AppKit
import QuartzCore

final class OverlayWindow: NSWindow {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}

final class OverlayController: NSObject, NSApplicationDelegate {
    private var stage = Stage()
    private let renderer = StarRenderer()
    private var timer: Timer?
    private var expiryTimer: Timer?
    private var window: OverlayWindow!
    private let secondaryRenderer = StarRenderer()
    private var secondary: OverlayWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = makeWindow(renderer)
        readInput()
    }

    private func makeWindow(_ renderer: StarRenderer) -> OverlayWindow {
        let window = OverlayWindow(contentRect: .zero, styleMask: .borderless, backing: .buffered, defer: true)
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = false
        window.ignoresMouseEvents = true
        window.sharingType = .none
        window.level = .screenSaver
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        window.isReleasedWhenClosed = false
        let view = NSView()
        view.layer = CALayer()
        view.wantsLayer = true
        view.layer?.addSublayer(renderer.root)
        window.contentView = view
        return window
    }

    private func readInput() {
        Thread.detachNewThread { [weak self] in
            while let line = readLine() {
                guard let command = OverlayCommand.parse(line) else {
                    FileHandle.standardError.write(Data("starfall-overlay: ignored unreadable line\n".utf8))
                    continue
                }
                DispatchQueue.main.async { self?.apply(command) }
                if command == .quit { return }
            }
            DispatchQueue.main.async { self?.apply(.quit) }
        }
    }

    private var primaryHeight: CGFloat { NSScreen.screens.first?.frame.height ?? 800 }

    private func topLeft(_ rect: CGRect) -> CGRect {
        CGRect(x: rect.minX, y: primaryHeight - rect.maxY, width: rect.width, height: rect.height)
    }

    private func desktop() -> Desktop {
        let mouse = NSEvent.mouseLocation
        return Desktop(
            screens: NSScreen.screens.map { topLeft($0.frame) },
            pointer: CGPoint(x: mouse.x, y: primaryHeight - mouse.y))
    }

    private func apply(_ command: OverlayCommand) {
        stage.apply(command, now: CACurrentMediaTime(), desktop: desktop())
        if stage.quitting {
            NSApp.terminate(nil)
            return
        }
        frame()
        schedule()
    }

    private func frame() {
        let now = CACurrentMediaTime()
        stage.settle(now: now)
        draw(stage, in: window, renderer: renderer, now: now)
        if let annotations = stage.separateAnnotations {
            let window = secondary ?? makeWindow(secondaryRenderer)
            secondary = window
            draw(annotations, in: window, renderer: secondaryRenderer, now: now)
        } else if let secondary, secondary.isVisible {
            secondaryRenderer.draw(Stage(), now: now, scale: 1)
            secondary.orderOut(nil)
        }
    }

    private func draw(_ stage: Stage, in window: OverlayWindow, renderer: StarRenderer, now: Double) {
        guard stage.visible else {
            renderer.draw(stage, now: now, scale: 2)
            window.orderOut(nil)
            return
        }
        let target = topLeft(stage.screen)
        if window.frame != target {
            window.setFrame(target, display: false)
        }
        renderer.root.frame = CGRect(origin: .zero, size: target.size)
        renderer.draw(stage, now: now, scale: window.screen?.backingScaleFactor ?? 2)
        if !window.isVisible { window.orderFrontRegardless() }
    }

    private func schedule() {
        let now = CACurrentMediaTime()
        if stage.needsAnimation(at: now) {
            expiryTimer?.invalidate()
            expiryTimer = nil
            guard timer == nil else { return }
            let fps = max(1, (window.screen ?? NSScreen.main)?.maximumFramesPerSecond ?? 60)
            let next = Timer(timeInterval: 1.0 / Double(fps), repeats: true) { [weak self] _ in
                self?.frame()
                self?.schedule()
            }
            RunLoop.main.add(next, forMode: .common)
            timer = next
            return
        }
        timer?.invalidate()
        timer = nil
        expiryTimer?.invalidate()
        expiryTimer = nil
        guard let delay = stage.annotationExpiry(at: now) else { return }
        let oneShot = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
            self?.expiryTimer = nil
            self?.frame()
            self?.schedule()
        }
        RunLoop.main.add(oneShot, forMode: .common)
        expiryTimer = oneShot
    }
}

enum SelfTest {
    static let lines = [
        #"{"type":"annotate","display":{"x":0,"y":0,"w":640,"h":400},"items":[{"kind":"circle","point":{"x":80,"y":80}},{"kind":"arrow","from":{"x":150,"y":50},"to":{"x":270,"y":130}},{"kind":"box","rect":{"x":300,"y":40,"w":90,"h":60}},{"kind":"text","point":{"x":620,"y":390},"text":"Save"}]}"#,
        #"{"type":"clear_annotations"}"#,
        #"{"type":"show","display":{"x":0,"y":0,"w":640,"h":400},"cursor":{"x":120,"y":90},"click_ripple":true,"phase":"skill_replay","label":"Replaying"}"#,
        #"{"type":"summon","at":{"x":200,"y":150}}"#,
        #"{"type":"voice_state","state":"listening","audio_level":60}"#,
        #"{"type":"guide","display":{"x":0,"y":0,"w":640,"h":400},"step":{"index":0,"total":3,"target_ref":"@m1","rect":{"x":220,"y":140,"w":120,"h":36},"title":"Click Save","hint":"Press to save settings","advance_on":"click_in_rect"}}"#,
        #"{"type":"dismiss"}"#,
        #"{"type":"hide"}"#,
        #"{"type":"quit"}"#,
    ]

    static func render(_ stage: Stage, now: Double) -> (context: CGContext, periwinkle: Int)? {
        let width = Int(stage.screen.width), height = Int(stage.screen.height)
        guard width > 0, height > 0,
            let context = CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        let renderer = StarRenderer()
        renderer.root.frame = CGRect(x: 0, y: 0, width: width, height: height)
        renderer.draw(stage, now: now, scale: 1)
        CATransaction.flush()
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: 1, y: -1)
        renderer.root.render(in: context)
        let pixels = context.data!.bindMemory(to: UInt8.self, capacity: width * height * 4)
        var found = 0
        for i in 0..<(width * height) {
            let p = pixels + i * 4
            if abs(Int(p[0]) - 0xd6) < 6 && abs(Int(p[1]) - 0xa4) < 6 && abs(Int(p[2]) - 0x3a) < 6 && p[3] > 250 {
                found += 1
            }
        }
        return (context, found)
    }

    static func run(snapshot: String?) -> Int32 {
        var stage = Stage()
        let desktop = Desktop(screens: [CGRect(x: 0, y: 0, width: 640, height: 400)], pointer: .zero)
        var now = 10.0
        for line in lines {
            guard let command = OverlayCommand.parse(line), let wire = try? command.wire(), OverlayCommand.parse(wire) == command else {
                print("self-test: cannot parse \(line)")
                return 1
            }
            stage.apply(command, now: now, desktop: desktop)
            if case .annotate(_, let items, _) = command {
                var probe = stage
                for item in items {
                    probe.apply(.annotate(display: WireRect(x: 0, y: 0, w: 640, h: 400), items: [item]), now: now, desktop: desktop)
                    guard let frame = render(probe, now: now), frame.periwinkle > 0 else {
                        print("self-test: missing annotation \(item.kind)")
                        return 1
                    }
                }
                probe.settle(now: now + 4)
                guard !probe.visible, !probe.needsAnimation(at: now + 4) else { return 1 }
            }
            if command == .clearAnnotations && stage.visible { return 1 }
            now += 0.5
            if case .guide = command {
                guard let frame = render(stage, now: now), frame.periwinkle > 100 else {
                    print("self-test: guide frame has no periwinkle")
                    return 1
                }
                if let snapshot, let image = frame.context.makeImage() {
                    let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
                    try? png?.write(to: URL(fileURLWithPath: snapshot))
                }
            }
        }
        guard stage.quitting, !stage.visible, !stage.needsAnimation(at: now) else {
            print("self-test: did not end hidden and quiet")
            return 1
        }
        print("self-test: ok (\(lines.count) commands)")
        return 0
    }
}

@main
enum OverlayMain {
    static func main() {
        let arguments = Array(CommandLine.arguments.dropFirst())
        if arguments.contains("--check") || arguments.contains("--self-test") {
            let snapshot = arguments.firstIndex(of: "--snapshot").flatMap {
                $0 + 1 < arguments.count ? arguments[$0 + 1] : nil
            }
            exit(SelfTest.run(snapshot: snapshot))
        }
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let controller = OverlayController()
        app.delegate = controller
        withExtendedLifetime(controller) { app.run() }
    }
}

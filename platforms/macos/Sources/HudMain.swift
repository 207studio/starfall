import AppKit
import Carbon.HIToolbox
import WebKit

final class HudPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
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

final class HudController: NSObject, NSApplicationDelegate, WKNavigationDelegate {
    private let url: URL
    private var panel: HudPanel!
    private var web: WKWebView!
    private var retry: Timer?
    private var chord = ShiftChord()
    private var monitors: [Any] = []

    init(url: URL) {
        self.url = url
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installEditMenu()
        panel = Self.makePanel()
        web = WKWebView(frame: NSRect(origin: .zero, size: panel.frame.size))
        web.autoresizingMask = [.width, .height]
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        panel.contentView = web
        load()
        show()
        installHotkey()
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

    private func show() {
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.main
        if let area = screen?.visibleFrame {
            panel.setFrameOrigin(Self.origin(for: panel.frame.size, in: area))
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

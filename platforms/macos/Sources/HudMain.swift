import AppKit
import WebKit

final class HudPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

final class HudController: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate {
    private let url: URL
    private var panel: HudPanel!
    private var web: WKWebView!
    private var retry: Timer?

    init(url: URL) {
        self.url = url
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        installEditMenu()
        let size = NSSize(width: 420, height: 560)
        panel = HudPanel(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.nonactivatingPanel, .titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        panel.title = "Starfall"
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.level = .floating
        panel.isFloatingPanel = true
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isMovableByWindowBackground = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isReleasedWhenClosed = false
        panel.delegate = self

        let glass = NSVisualEffectView(frame: NSRect(origin: .zero, size: size))
        glass.material = .hudWindow
        glass.blendingMode = .behindWindow
        glass.state = .active
        web = WKWebView(frame: NSRect(x: 0, y: 0, width: size.width, height: size.height - 28))
        web.autoresizingMask = [.width, .height]
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        glass.addSubview(web)
        panel.contentView = glass

        if let area = NSScreen.main?.visibleFrame {
            panel.setFrameOrigin(NSPoint(x: area.maxX - panel.frame.width - 24, y: area.maxY - panel.frame.height - 24))
        }
        panel.orderFrontRegardless()
        load()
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

    func windowWillClose(_ notification: Notification) {
        NSApp.terminate(nil)
    }
}

@main
enum HudMain {
    static func main() {
        let arguments = Array(CommandLine.arguments.dropFirst())
        if let first = arguments.first, OsBridge.commands.contains(first) {
            exit(OsBridge.run(arguments))
        }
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

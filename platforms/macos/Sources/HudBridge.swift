import AppKit
import WebKit

final class HudBridge {
    var summonTimer: Timer?
    var lastSummonSeq: UInt64 = 0
    var tasks: [Int: URLSessionDataTask] = [:]
    var polling = false
    var captures = Set<Int>()
    let captureQueue = DispatchQueue(label: "starfall.capture", qos: .userInitiated)
}

extension HudController: WKScriptMessageHandler {
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, let body = message.body as? [String: Any], let op = body["op"] as? String else { return }
        switch op {
        case "drag":
            if let event = lastMouseDown, NSEvent.pressedMouseButtons & 1 == 1 {
                panel.performDrag(with: event)
            }
        case "pickRegion", "pickTarget": beginPick()
        case "restoreFocus":
            if picker.savedSelection != nil { escapePicker() } else { restoreFocus() }
        case "removeTarget":
            if let index = body["index"] as? Int {
                picker.selection.remove(at: index)
                updateOutlines()
            }
        case "clearTargets":
            picker.selection.clear()
            updateOutlines()
        case "setBusy":
            agentBusy = body["busy"] as? Bool ?? false
            if agentBusy {
                clearOverlays()
            } else if !agentRunning && panel.isVisible {
                displayOverlays(interactive: false)
            }
        case "setRunning":
            agentRunning = body["running"] as? Bool ?? false
            if agentRunning {
                motion = MotionTracker(threshold: takeoverDeadzonePt)
                InputGeneration.publish(stopped: false)
                clearOverlays()
            } else if !agentBusy && panel.isVisible { displayOverlays(interactive: false) }
        case "setTakeoverDeadzone":
            if let num = body["pt"] as? NSNumber {
                takeoverDeadzonePt = CGFloat(min(200, max(0, num.doubleValue)))
                motion = MotionTracker(threshold: takeoverDeadzonePt)
            }
        case "constellation": handleConstellation(body)
        case "captureUpload": handleCaptureUpload(body)
        case "cancelBridge":
            if let id = body["id"] as? Int {
                bridge.captures.remove(id)
                bridge.tasks.removeValue(forKey: id)?.cancel()
            }
        default: break
        }
    }

    private func handleConstellation(_ body: [String: Any]) {
        guard let id = body["id"] as? Int else { return }
        guard let path = body["path"] as? String, path.hasPrefix("/api/"), !path.contains("..") else { captureFailed(id); return }
        let method = (body["method"] as? String ?? "GET").uppercased()
        let port = ProcessInfo.processInfo.environment["CONSTELLATION_PORT"] ?? "4207"
        guard let target = URL(string: "http://127.0.0.1:\(port)\(path)") else { captureFailed(id); return }
        var req = URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: path == "/api/chat" ? 120 : 15)
        req.httpMethod = method
        if let payload = body["body"] as? String, method != "GET" {
            req.httpBody = Data(payload.utf8)
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        send(req, id: id)
    }

    private func send(_ req: URLRequest, id: Int) {
        let task = URLSession.shared.dataTask(with: req) { [weak self] data, response, error in
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let ok = error == nil && status >= 200 && status < 300
            let text = data.flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
            let encoded = (try? JSONSerialization.data(withJSONObject: [text])).flatMap { String(data: $0, encoding: .utf8) } ?? "[\"{}\"]"
            DispatchQueue.main.async {
                guard self?.bridge.tasks.removeValue(forKey: id) != nil else { return }
                self?.web.evaluateJavaScript("window.__starfallBridgeReply && window.__starfallBridgeReply(\(id), \(ok ? "true" : "false"), \(status), (\(encoded))[0])", completionHandler: nil)
            }
        }
        bridge.tasks[id] = task
        task.resume()
    }

    private func handleCaptureUpload(_ body: [String: Any]) {
        guard let id = body["id"] as? Int else { return }
        guard let x = body["x"] as? Double,
              let y = body["y"] as? Double,
              let w = body["w"] as? Double,
              let h = body["h"] as? Double,
              w > 1, h > 1 else { captureFailed(id); return }
        let name = (body["name"] as? String) ?? "region.png"
        let rect = CGRect(x: x, y: y, width: w, height: h)
        guard (agentBusy || agentRunning), panel.isVisible, picker.selection.targets.contains(where: { $0.bounds.quartzRect == rect }) else {
            captureFailed(id)
            return
        }
        clearOverlays()
        bridge.captures.insert(id)
        bridge.captureQueue.async { [weak self] in
            let image = OsBridge.capture(rect)
            let png = image.flatMap { NSBitmapImageRep(cgImage: $0).representation(using: .png, properties: [:]) }
            DispatchQueue.main.async {
                guard let self, self.bridge.captures.remove(id) != nil else { return }
                guard let png else { self.captureFailed(id); return }
                self.upload(png, name: name, id: id)
            }
        }
    }

    private func captureFailed(_ id: Int) {
        web.evaluateJavaScript("window.__starfallBridgeReply?.(\(id), false, 0, '{}')", completionHandler: nil)
    }

    private func upload(_ png: Data, name: String, id: Int) {
        let port = ProcessInfo.processInfo.environment["CONSTELLATION_PORT"] ?? "4207"
        let encodedName = name.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "region.png"
        guard let target = URL(string: "http://127.0.0.1:\(port)/api/attachments?name=\(encodedName)") else { captureFailed(id); return }
        var req = URLRequest(url: target, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        req.httpMethod = "POST"
        req.httpBody = png
        req.setValue("image/png", forHTTPHeaderField: "Content-Type")
        send(req, id: id)
    }

    func installSpaceObserver() {
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.activeSpaceDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            guard let self else { return }
            if self.picker.savedSelection != nil {
                self.finishPick(commit: false, restore: false)
            } else if self.panel.isVisible && !self.agentRunning {
                self.clearOverlays()
                self.panel.orderOut(nil)
            }
        }
    }

    func installSummonPoller() {
        guard let summonUrl = URL(string: "/v1/starfall/summon", relativeTo: url) else { return }
        bridge.summonTimer?.invalidate()
        bridge.summonTimer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { [weak self] _ in
            guard let self, !self.bridge.polling else { return }
            self.bridge.polling = true
            var req = URLRequest(url: summonUrl, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 1.5)
            req.httpMethod = "GET"
            URLSession.shared.dataTask(with: req) { [weak self] data, _, _ in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.bridge.polling = false
                    guard let data,
                          let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                          let seq = (obj["seq"] as? NSNumber)?.uint64Value,
                          seq > self.bridge.lastSummonSeq else { return }
                    self.bridge.lastSummonSeq = seq
                    self.picker.selection.clear()
                    self.beginPick()
                }
            }.resume()
        }
    }
}

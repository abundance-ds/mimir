// Run with a Vite server: swift scripts/check-terminal-images-webkit.swift [base URL] [--performance]
// Uses the macOS WebView engine with the same browser fixture. No user data.
import AppKit
import WebKit

final class ImageCheck: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
    var window: NSWindow!
    var webView: WKWebView!
    func start() {
        let configuration = WKWebViewConfiguration()
        configuration.userContentController.add(self, name: "result")
        webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 900, height: 700), configuration: configuration)
        webView.navigationDelegate = self
        window = NSWindow(contentRect: webView.frame, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        window.title = "Mimir terminal image check"
        window.contentView = webView
        window.orderFront(nil)
        let base = CommandLine.arguments.dropFirst().first(where: { !$0.hasPrefix("--") }) ?? "http://127.0.0.1:1420"
        let query = CommandLine.arguments.contains("--performance") ? "?performance" : ""
        webView.load(URLRequest(url: URL(string: base + "/harness/terminal-images.html" + query)!))
        DispatchQueue.main.asyncAfter(deadline: .now() + 60) {
            fputs("Terminal image WebKit check timed out.\n", stderr)
            exit(1)
        }
    }
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let result = message.body as? [String: Any], let ok = result["ok"] as? Bool else { exit(1) }
        if let data = try? JSONSerialization.data(withJSONObject: result, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8) {
            print("Terminal image WebKit checks:", json)
        }
        exit(ok ? 0 : 1)
    }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        print("WebKit fixture failed:", error)
        exit(1)
    }
}

let application = NSApplication.shared
application.setActivationPolicy(.accessory)
let check = ImageCheck()
check.start()
application.run()

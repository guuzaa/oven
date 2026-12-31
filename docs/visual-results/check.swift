// macOS probe for the bundled fixture only. Run from this directory.
import AppKit
import WebKit

@main @MainActor
final class Probe: NSObject, WKNavigationDelegate {
    private static let probe = Probe()
    private var view: WKWebView?
    private var start = 0.0

    static func main() throws {
        let args = CommandLine.arguments
        guard args.count == 4, let width = Int(args[1]), (320...800).contains(width),
              ["light", "dark"].contains(args[2]) else {
            print("Usage: check <width 320–800> <light|dark> <new.png>")
            exit(2)
        }
        let html = try String(contentsOfFile: "report.html", encoding: .utf8)
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        DispatchQueue.main.async {
            probe.start = ProcessInfo.processInfo.systemUptime
            let config = WKWebViewConfiguration()
            config.websiteDataStore = .nonPersistent()
            config.defaultWebpagePreferences.allowsContentJavaScript = false
            let frame = CGRect(x: 0, y: 0, width: width, height: 850)
            let view = WKWebView(frame: frame, configuration: config)
            probe.view = view
            view.appearance = NSAppearance(named: args[2] == "dark" ? .darkAqua : .aqua)
            view.navigationDelegate = probe
            view.loadHTMLString(html, baseURL: nil)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { print("timeout"); exit(1) }
        app.run()
    }

    func webView(_ page: WKWebView, didFinish navigation: WKNavigation!) {
        let ms = (ProcessInfo.processInfo.systemUptime - start) * 1000
        print("didFinish_ms=\(ms)")
        Task {
            do {
                // Only the native test driver evaluates code. The report contains no scripts.
                let result = try await page.evaluateJavaScript("""
                    (() => {
                      const find = q => document.querySelector(q);
                      const check = (q, text) => {
                        const el = find(q);
                        if (!el.getClientRects().length || !el.innerText.includes(text)) throw Error(q);
                        if (document.documentElement.scrollWidth > innerWidth) throw Error('overflow');
                      };
                      check('#settled', '113.15');
                      find('[for=first]').click();
                      check('#initial', '18.56');
                      find('summary').click();
                      check('details p:last-child', '256');
                      find('summary').click();
                      find('[for=done]').click();
                      check('#settled', '19.74');
                      document.body.classList.add('still');
                      return find('main').offsetHeight;
                    })()
                    """)
                guard let height = result as? CGFloat, height > 0, height <= page.bounds.height else {
                    print("Unexpected height"); exit(1)
                }
                let config = WKSnapshotConfiguration()
                config.rect = CGRect(x: 0, y: 0, width: page.bounds.width, height: height)
                let shot = try await page.takeSnapshot(configuration: config)
                guard let tiff = shot.tiffRepresentation,
                      let bitmap = NSBitmapImageRep(data: tiff),
                      let data = bitmap.representation(using: .png, properties: [:]) else {
                    print("PNG export failed"); exit(1)
                }
                try data.write(to: URL(fileURLWithPath: CommandLine.arguments[3]), options: .withoutOverwriting)
                print("OK \(bitmap.pixelsWide)x\(bitmap.pixelsHigh) bytes=\(data.count)")
                exit(0)
            } catch { print(error as NSError); exit(1) }
        }
    }
}

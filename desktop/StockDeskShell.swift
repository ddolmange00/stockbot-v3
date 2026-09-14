// STOCK DESK 네이티브 셸 — WKWebView 단일 창 (2026-08-01)
// 역할: ①데스크 백엔드 보장 기동(scripts/ops/stock_desk.py --ensure — read-only 서버 + 분석 워커
//   **만**. 트레이드 러너는 띄우지 않는다) ②네이티브 창에 데스크 UI(/desk) 로드.
//   대표님 지시(2026-08-03): "앱 켜면 그냥 자동매매 배선 없이 그냥 나머지 기능들만 돌아가면서
//   내가 자동매매 앱에서 on 누르면 그제서야 자동매매 시작" — 봇 수명의 소유자는 데스크 화면
//   토글(POST /api/control/bot → restart_bot.sh 위임)이고, 앱 기동·종료는 봇을 켜지 않는다.
// CryptoTrader 셸을 참고하되 개선: 준비완료 후 로드(흰 플래시/연결거부 제거) · 새로고침/확대 메뉴 ·
//   로드 실패 시 정직한 오류 페이지(검은 화면 금지). 빌드: desktop/build_stock_desk_app.sh (swiftc).
import Cocoa
import WebKit

let PROJECT_ROOT = "/Users/ljm/STOCKBOT_V3"
let DESK_PORT = ProcessInfo.processInfo.environment["DASHBOARD_PORT"] ?? "9101"
let DESK_URL = "http://127.0.0.1:\(DESK_PORT)/desk"

final class AppDelegate: NSObject, NSApplicationDelegate, WKUIDelegate, WKNavigationDelegate {
    var window: NSWindow!
    var webView: WKWebView!

    func applicationDidFinishLaunching(_ notification: Notification) {
        buildMenu()

        let config = WKWebViewConfiguration()
        webView = WKWebView(frame: .zero, configuration: config)
        webView.uiDelegate = self
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")  // 먹빛 배경 — 로드 직전 흰 플래시 방지

        // 포트폴리오 half 카드(min-height 320 × 2열)가 들쭉날쭉하지 않게 기본 창을 넉넉히.
        // 1680×1040 에서는 가로 짝이 좁아 주석 줄이 높이 차이를 키웠다(owner 2026-08-06).
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1800, height: 1140),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered, defer: false
        )
        window.title = "STOCK DESK"
        window.minSize = NSSize(width: 1280, height: 800)
        window.backgroundColor = NSColor(red: 0.055, green: 0.071, blue: 0.094, alpha: 1.0) // #0e1218
        window.contentView = webView
        window.center()
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        // 서버 보장 기동은 UI 를 막지 않도록 백그라운드에서 — 준비되면 메인스레드에서 로드.
        DispatchQueue.global(qos: .userInitiated).async {
            let ok = self.ensureDesk()
            DispatchQueue.main.async {
                if ok {
                    self.webView.load(URLRequest(url: URL(string: DESK_URL)!))
                } else {
                    self.showFailurePage(reason: "데스크 백엔드 기동 실패")
                }
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        // 창 닫기 = 셸 종료. 데스크 서버는 분리 프로세스라 영향 없음(구조 불변식).
        return true
    }

    /// 데스크 서버 + 분석 워커 보장 기동(--ensure 는 이미 떠 있으면 즉시, 없으면 기동 후 준비 대기).
    /// 자동매매 러너는 이 경로에서 뜨지 않는다(화면 ON 토글이 기동) · 실주문 잠금 그대로.
    /// 실패 시 false → 정직한 오류 페이지.
    private func ensureDesk() -> Bool {
        let venvPython = "\(PROJECT_ROOT)/.venv/bin/python"
        let python = FileManager.default.isExecutableFile(atPath: venvPython) ? venvPython : "/usr/bin/env"
        let task = Process()
        if python == "/usr/bin/env" {
            task.executableURL = URL(fileURLWithPath: "/usr/bin/env")
            task.arguments = ["python3", "scripts/ops/stock_desk.py", "--ensure"]
        } else {
            task.executableURL = URL(fileURLWithPath: python)
            task.arguments = ["scripts/ops/stock_desk.py", "--ensure"]
        }
        task.currentDirectoryURL = URL(fileURLWithPath: PROJECT_ROOT)
        do {
            try task.run()
            task.waitUntilExit()
            return task.terminationStatus == 0
        } catch {
            return false
        }
    }

    // ── 로드 실패 = 검은 화면 금지, 정직한 안내 ────────────────────────────────
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        showFailurePage(reason: error.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!,
                 withError error: Error) {
        showFailurePage(reason: error.localizedDescription)
    }

    private func showFailurePage(reason: String) {
        let esc = reason.replacingOccurrences(of: "<", with: "&lt;")
        let html = """
        <html><body style="margin:0;height:100vh;display:flex;align-items:center;justify-content:center;
        background:#0e1218;color:#e7eaf0;font:14px -apple-system,'Apple SD Gothic Neo',sans-serif">
        <div style="text-align:center;max-width:560px;padding:32px">
        <div style="font-size:20px;font-weight:700;color:#d4a94a;margin-bottom:12px">STOCK DESK</div>
        <div style="color:#99a3b3;line-height:1.6">데스크 백엔드에 연결하지 못했습니다.<br>\(esc)</div>
        <div style="margin-top:20px;font-size:12px;color:#6b7484">
        터미널에서 확인: <code>.venv/bin/python -m stockbot.surface.dashboard.app</code><br>
        ⌘R 로 다시 시도하세요.</div></div></body></html>
        """
        webView.loadHTMLString(html, baseURL: nil)
    }

    @objc private func reload(_ sender: Any?) {
        DispatchQueue.global(qos: .userInitiated).async {
            _ = self.ensureDesk()
            DispatchQueue.main.async { self.webView.load(URLRequest(url: URL(string: DESK_URL)!)) }
        }
    }

    // ── target=_blank(공시 DART 원문·뉴스 링크) → 기본 브라우저로 연다(WKWebView 는 새 창을 안 만듦) ──
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if let url = navigationAction.request.url, url.scheme?.hasPrefix("http") == true {
            NSWorkspace.shared.open(url)
        }
        return nil
    }

    // ── WKUIDelegate: JS confirm/prompt/alert → 네이티브 시트(제어 버튼 게이트에 필수) ──────
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) {
        let alert = NSAlert()
        alert.messageText = message
        alert.addButton(withTitle: "확인")
        alert.beginSheetModal(for: window) { _ in completionHandler() }
    }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
        let alert = NSAlert()
        alert.messageText = message
        alert.addButton(withTitle: "실행")
        alert.addButton(withTitle: "취소")
        alert.beginSheetModal(for: window) { r in completionHandler(r == .alertFirstButtonReturn) }
    }

    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
                 defaultText: String?, initiatedByFrame frame: WKFrameInfo,
                 completionHandler: @escaping (String?) -> Void) {
        let alert = NSAlert()
        alert.messageText = prompt
        alert.addButton(withTitle: "확인")
        alert.addButton(withTitle: "취소")
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        field.stringValue = defaultText ?? ""
        alert.accessoryView = field
        alert.beginSheetModal(for: window) { r in
            completionHandler(r == .alertFirstButtonReturn ? field.stringValue : nil)
        }
    }

    // ── 메뉴: 종료 · 편집(복붙 — 종목검색/메모 입력) · 보기(새로고침·확대) ──────────
    private func buildMenu() {
        let mainMenu = NSMenu()

        let appItem = NSMenuItem(); mainMenu.addItem(appItem)
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "STOCK DESK 종료",
                        action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu

        let editItem = NSMenuItem(); mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: "편집")
        editMenu.addItem(withTitle: "잘라내기", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "복사", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "붙여넣기", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "전체 선택", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu

        let viewItem = NSMenuItem(); mainMenu.addItem(viewItem)
        let viewMenu = NSMenu(title: "보기")
        viewMenu.addItem(withTitle: "새로고침", action: #selector(reload(_:)), keyEquivalent: "r")
        viewMenu.addItem(NSMenuItem.separator())
        viewMenu.addItem(withTitle: "실제 크기", action: #selector(zoomReset(_:)), keyEquivalent: "0")
        viewMenu.addItem(withTitle: "확대", action: #selector(zoomIn(_:)), keyEquivalent: "+")
        viewMenu.addItem(withTitle: "축소", action: #selector(zoomOut(_:)), keyEquivalent: "-")
        viewItem.submenu = viewMenu

        NSApp.mainMenu = mainMenu
    }

    @objc private func zoomIn(_ s: Any?) { webView.pageZoom += 0.1 }
    @objc private func zoomOut(_ s: Any?) { webView.pageZoom = max(0.5, webView.pageZoom - 0.1) }
    @objc private func zoomReset(_ s: Any?) { webView.pageZoom = 1.0 }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = AppDelegate()
app.delegate = delegate
app.run()

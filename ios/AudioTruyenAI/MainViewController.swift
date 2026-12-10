import AVFoundation
import UIKit
import WebKit

final class MainViewController: UIViewController, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
    private var webView: WKWebView!
    private var serverPort: Int32 = -1
    private var bgmPlayer: AVPlayer?
    private var bgmCurrentUrl: String?
    private var bgmLoopOne = false

    override var preferredStatusBarStyle: UIStatusBarStyle {
        .lightContent
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0x0f / 255.0, green: 0x12 / 255.0, blue: 0x15 / 255.0, alpha: 1.0)

        let port = startBackend()
        guard port > 0 else {
            showStartupError("Không thể khởi động máy chủ nội bộ (mã \(port)).")
            return
        }
        serverPort = port

        let contentController = WKUserContentController()
        contentController.add(self, name: "nativeBgm")

        let config = WKWebViewConfiguration()
        config.userContentController = contentController
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        config.websiteDataStore = .default()

        let wv = WKWebView(frame: view.bounds, configuration: config)
        wv.translatesAutoresizingMaskIntoConstraints = false
        wv.isOpaque = false
        wv.backgroundColor = view.backgroundColor
        wv.scrollView.backgroundColor = view.backgroundColor
        wv.scrollView.contentInsetAdjustmentBehavior = .never
        wv.scrollView.bounces = false
        wv.navigationDelegate = self
        wv.uiDelegate = self

        view.addSubview(wv)
        NSLayoutConstraint.activate([
            wv.topAnchor.constraint(equalTo: view.topAnchor),
            wv.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            wv.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            wv.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])

        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleBgmItemEnded(_:)),
            name: .AVPlayerItemDidPlayToEndTime,
            object: nil
        )

        webView = wv
        loadApp()
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    private func startBackend() -> Int32 {
        let fm = FileManager.default
        let supportDir = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fm.urls(for: .documentDirectory, in: .userDomainMask).first!
        let appDir = supportDir.appendingPathComponent("AudioTruyenAI", isDirectory: true)
        try? fm.createDirectory(at: appDir, withIntermediateDirectories: true)
        return appDir.path.withCString { audiotruyen_start_server($0) }
    }

    private func loadApp() {
        guard serverPort > 0, let url = URL(string: "http://127.0.0.1:\(serverPort)/") else { return }
        webView.load(URLRequest(url: url))
    }

    private func showStartupError(_ message: String) {
        let label = UILabel()
        label.translatesAutoresizingMaskIntoConstraints = false
        label.text = message
        label.textColor = .white
        label.numberOfLines = 0
        label.textAlignment = .center
        label.font = .systemFont(ofSize: 15, weight: .medium)
        view.addSubview(label)
        NSLayoutConstraint.activate([
            label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24),
        ])
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.name == "nativeBgm", let body = message.body as? [String: Any] else { return }
        let action = body["action"] as? String ?? ""

        switch action {
        case "play":
            guard let rawUrl = body["url"] as? String, serverPort > 0 else { return }
            let fullUrlString = rawUrl.hasPrefix("http") ? rawUrl : "http://127.0.0.1:\(serverPort)\(rawUrl)"
            guard let url = URL(string: fullUrlString) else { return }
            let volume = Float((body["volume"] as? Double) ?? 0.22)
            bgmLoopOne = (body["loop"] as? Bool) ?? false

            if bgmPlayer == nil {
                bgmPlayer = AVPlayer()
                bgmPlayer?.automaticallyWaitsToMinimizeStalling = false
            }
            if bgmCurrentUrl != fullUrlString {
                bgmCurrentUrl = fullUrlString
                bgmPlayer?.replaceCurrentItem(with: AVPlayerItem(url: url))
            }
            bgmPlayer?.volume = min(1.0, max(0.0, volume))
            bgmPlayer?.play()

        case "pause":
            bgmPlayer?.pause()

        case "stop":
            bgmPlayer?.pause()
            bgmPlayer?.replaceCurrentItem(with: nil)
            bgmCurrentUrl = nil

        case "volume":
            let volume = Float((body["volume"] as? Double) ?? 0.22)
            bgmPlayer?.volume = min(1.0, max(0.0, volume))

        case "loop":
            bgmLoopOne = (body["loop"] as? Bool) ?? false

        default:
            break
        }
    }

    @objc private func handleBgmItemEnded(_ note: Notification) {
        guard let item = note.object as? AVPlayerItem, item == bgmPlayer?.currentItem else { return }
        if bgmLoopOne {
            bgmPlayer?.seek(to: .zero) { [weak self] _ in
                self?.bgmPlayer?.play()
            }
        } else {
            DispatchQueue.main.async { [weak self] in
                self?.webView?.evaluateJavaScript("window.__onNativeBgmEnded && window.__onNativeBgmEnded()", completionHandler: nil)
            }
        }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        loadApp()
    }
}

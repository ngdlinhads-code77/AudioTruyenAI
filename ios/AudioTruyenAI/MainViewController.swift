import AVFoundation
import MediaPlayer
import UIKit
import WebKit

final class MainViewController: UIViewController, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
    private var webView: WKWebView!
    private var serverPort: Int32 = -1

    // BGM native player
    private var bgmPlayer: AVPlayer?
    private var bgmCurrentUrl: String?
    private var bgmLoopOne = false
    private var bgmShouldPlay = false

    // Story native player (same process -> mixes seamlessly with BGM in hardware)
    private var storyPlayer: AVPlayer?
    private var storyStatusObserver: NSKeyValueObservation?
    private var storyTimeObserver: Any?
    private var storyDesiredRate: Float = 1.0
    private var storyShouldPlay = false
    private var storyMeta: [String: Any] = [:]
    private var storyArtwork: MPMediaItemArtwork?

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
        contentController.add(self, name: "nativeStory")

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
            selector: #selector(handlePlayerItemEnded(_:)),
            name: .AVPlayerItemDidPlayToEndTime,
            object: nil
        )
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleAudioInterruption(_:)),
            name: AVAudioSession.interruptionNotification,
            object: nil
        )

        setupRemoteCommands()
        webView = wv
        loadApp()
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
        storyStatusObserver?.invalidate()
        if let obs = storyTimeObserver {
            storyPlayer?.removeTimeObserver(obs)
        }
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

    private func resolveLocalUrl(_ rawUrl: String) -> URL? {
        guard serverPort > 0 else { return nil }
        let full = rawUrl.hasPrefix("http") ? rawUrl : "http://127.0.0.1:\(serverPort)\(rawUrl)"
        return URL(string: full)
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
        guard let body = message.body as? [String: Any] else { return }
        if message.name == "nativeBgm" {
            handleBgmMessage(body)
        } else if message.name == "nativeStory" {
            handleStoryMessage(body)
        }
    }

    // MARK: - Native BGM
    private func handleBgmMessage(_ body: [String: Any]) {
        let action = body["action"] as? String ?? ""
        switch action {
        case "play":
            guard let rawUrl = body["url"] as? String, let url = resolveLocalUrl(rawUrl) else { return }
            let volume = Float((body["volume"] as? Double) ?? 0.22)
            bgmLoopOne = (body["loop"] as? Bool) ?? false
            bgmShouldPlay = true

            if bgmPlayer == nil {
                bgmPlayer = AVPlayer()
                bgmPlayer?.automaticallyWaitsToMinimizeStalling = false
            }
            let fullStr = url.absoluteString
            if bgmCurrentUrl != fullStr {
                bgmCurrentUrl = fullStr
                bgmPlayer?.replaceCurrentItem(with: AVPlayerItem(url: url))
            }
            bgmPlayer?.volume = min(1.0, max(0.0, volume))
            bgmPlayer?.play()

        case "pause":
            bgmShouldPlay = false
            bgmPlayer?.pause()

        case "stop":
            bgmShouldPlay = false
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

    // MARK: - Native Story Player
    private func ensureStoryPlayer() -> AVPlayer {
        if let p = storyPlayer { return p }
        let p = AVPlayer()
        p.automaticallyWaitsToMinimizeStalling = true
        storyTimeObserver = p.addPeriodicTimeObserver(
            forInterval: CMTime(seconds: 0.5, preferredTimescale: 600),
            queue: .main
        ) { [weak self] time in
            guard let self else { return }
            let cur = time.seconds.isFinite ? max(0.0, time.seconds) : 0.0
            let durRaw = p.currentItem?.duration.seconds ?? 0.0
            let dur = (durRaw.isFinite && durRaw > 0) ? durRaw : 0.0
            self.emitStoryEvent("timeupdate", data: ["currentTime": cur, "duration": dur])
            self.updateNowPlayingInfo(currentTime: cur, duration: dur)
        }
        storyPlayer = p
        return p
    }

    private func handleStoryMessage(_ body: [String: Any]) {
        let action = body["action"] as? String ?? ""
        switch action {
        case "load":
            guard let rawUrl = body["url"] as? String, let url = resolveLocalUrl(rawUrl) else { return }
            let rate = Float((body["rate"] as? Double) ?? 1.0)
            storyDesiredRate = max(0.5, min(4.0, rate))
            storyShouldPlay = false

            let p = ensureStoryPlayer()
            p.pause()
            storyStatusObserver?.invalidate()

            let item = AVPlayerItem(url: url)
            item.audioTimePitchAlgorithm = .timeDomain
            storyStatusObserver = item.observe(\.status, options: [.new]) { [weak self] observed, _ in
                DispatchQueue.main.async {
                    guard let self, self.storyPlayer?.currentItem === observed else { return }
                    switch observed.status {
                    case .readyToPlay:
                        let durRaw = observed.duration.seconds
                        let dur = (durRaw.isFinite && durRaw > 0) ? durRaw : 0.0
                        self.emitStoryEvent("loadedmetadata", data: ["duration": dur])
                        self.updateNowPlayingInfo(currentTime: observed.currentTime().seconds, duration: dur)
                    case .failed:
                        self.storyShouldPlay = false
                        self.emitStoryEvent("error", data: [:])
                    default:
                        break
                    }
                }
            }
            p.replaceCurrentItem(with: item)

        case "play":
            guard let p = storyPlayer, p.currentItem != nil else { return }
            storyShouldPlay = true
            try? AVAudioSession.sharedInstance().setActive(true)
            p.playImmediately(atRate: storyDesiredRate)
            emitStoryEvent("play", data: [:])
            updateNowPlayingInfo()

        case "pause":
            storyShouldPlay = false
            storyPlayer?.pause()
            emitStoryEvent("pause", data: [:])
            updateNowPlayingInfo()

        case "clear":
            storyShouldPlay = false
            storyStatusObserver?.invalidate()
            storyStatusObserver = nil
            storyPlayer?.pause()
            storyPlayer?.replaceCurrentItem(with: nil)
            MPNowPlayingInfoCenter.default().nowPlayingInfo = nil

        case "seek":
            guard let sec = body["time"] as? Double, sec.isFinite else { return }
            let target = CMTime(seconds: max(0.0, sec), preferredTimescale: 600)
            storyPlayer?.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
                DispatchQueue.main.async {
                    self?.updateNowPlayingInfo()
                }
            }

        case "rate":
            let rate = Float((body["rate"] as? Double) ?? 1.0)
            storyDesiredRate = max(0.5, min(4.0, rate))
            if storyShouldPlay {
                storyPlayer?.rate = storyDesiredRate
            }
            updateNowPlayingInfo()

        case "meta":
            storyMeta = body
            storyArtwork = nil
            if let artStr = body["artwork"] as? String, let artUrl = resolveLocalUrl(artStr) {
                URLSession.shared.dataTask(with: artUrl) { [weak self] data, _, _ in
                    guard let data, let img = UIImage(data: data) else { return }
                    let artwork = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
                    DispatchQueue.main.async {
                        self?.storyArtwork = artwork
                        self?.updateNowPlayingInfo()
                    }
                }.resume()
            }
            updateNowPlayingInfo()

        default:
            break
        }
    }

    private func emitStoryEvent(_ name: String, data: [String: Any]) {
        guard let jsonData = try? JSONSerialization.data(withJSONObject: data),
              let jsonStr = String(data: jsonData, encoding: .utf8)
        else { return }
        let js = "window.__nativeStoryEvent && window.__nativeStoryEvent('\(name)', \(jsonStr));"
        webView?.evaluateJavaScript(js, completionHandler: nil)
    }

    // MARK: - Lock Screen & Interruptions
    private func setupRemoteCommands() {
        let cc = MPRemoteCommandCenter.shared()
        cc.playCommand.isEnabled = true
        cc.playCommand.addTarget { [weak self] _ in
            self?.webView?.evaluateJavaScript("document.getElementById('playBtn')?.click();", completionHandler: nil)
            return .success
        }
        cc.pauseCommand.isEnabled = true
        cc.pauseCommand.addTarget { [weak self] _ in
            self?.storyShouldPlay = false
            self?.storyPlayer?.pause()
            self?.emitStoryEvent("pause", data: [:])
            self?.updateNowPlayingInfo()
            return .success
        }
        cc.previousTrackCommand.isEnabled = true
        cc.previousTrackCommand.addTarget { [weak self] _ in
            self?.webView?.evaluateJavaScript("document.getElementById('prevBtn')?.click();", completionHandler: nil)
            return .success
        }
        cc.nextTrackCommand.isEnabled = true
        cc.nextTrackCommand.addTarget { [weak self] _ in
            self?.webView?.evaluateJavaScript("document.getElementById('nextBtn')?.click();", completionHandler: nil)
            return .success
        }
        cc.skipBackwardCommand.isEnabled = true
        cc.skipBackwardCommand.preferredIntervals = [15]
        cc.skipBackwardCommand.addTarget { [weak self] _ in
            self?.webView?.evaluateJavaScript("document.getElementById('rewBtn')?.click();", completionHandler: nil)
            return .success
        }
        cc.skipForwardCommand.isEnabled = true
        cc.skipForwardCommand.preferredIntervals = [30]
        cc.skipForwardCommand.addTarget { [weak self] _ in
            self?.webView?.evaluateJavaScript("document.getElementById('fwdBtn')?.click();", completionHandler: nil)
            return .success
        }
        cc.changePlaybackPositionCommand.isEnabled = true
        cc.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let posEvent = event as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            let target = CMTime(seconds: max(0.0, posEvent.positionTime), preferredTimescale: 600)
            self?.storyPlayer?.seek(to: target)
            self?.emitStoryEvent("timeupdate", data: [
                "currentTime": posEvent.positionTime,
                "duration": self?.storyPlayer?.currentItem?.duration.seconds ?? 0.0,
            ])
            return .success
        }
    }

    private func updateNowPlayingInfo(currentTime: Double? = nil, duration: Double? = nil) {
        guard let title = storyMeta["title"] as? String, !title.isEmpty else { return }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: title,
            MPMediaItemPropertyArtist: (storyMeta["artist"] as? String) ?? "Audio Truyện AI",
            MPMediaItemPropertyAlbumTitle: (storyMeta["album"] as? String) ?? "",
            MPNowPlayingInfoPropertyPlaybackRate: storyShouldPlay ? storyDesiredRate : 0.0,
        ]
        let cur = currentTime ?? (storyPlayer?.currentTime().seconds ?? 0.0)
        if cur.isFinite {
            info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = max(0.0, cur)
        }
        let dur = duration ?? (storyPlayer?.currentItem?.duration.seconds ?? 0.0)
        if dur.isFinite && dur > 0 {
            info[MPMediaItemPropertyPlaybackDuration] = dur
        }
        if let art = storyArtwork {
            info[MPMediaItemPropertyArtwork] = art
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
    }

    @objc private func handlePlayerItemEnded(_ note: Notification) {
        guard let item = note.object as? AVPlayerItem else { return }
        if item == bgmPlayer?.currentItem {
            if bgmLoopOne {
                bgmPlayer?.seek(to: .zero) { [weak self] _ in
                    self?.bgmPlayer?.play()
                }
            } else {
                DispatchQueue.main.async { [weak self] in
                    self?.webView?.evaluateJavaScript("window.__onNativeBgmEnded && window.__onNativeBgmEnded()", completionHandler: nil)
                }
            }
            return
        }
        if item == storyPlayer?.currentItem {
            storyShouldPlay = false
            DispatchQueue.main.async { [weak self] in
                self?.emitStoryEvent("ended", data: [:])
                self?.updateNowPlayingInfo()
            }
        }
    }

    @objc private func handleAudioInterruption(_ note: Notification) {
        guard let info = note.userInfo,
              let rawType = info[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: rawType)
        else { return }
        if type == .ended {
            let rawOpt = info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
            let opts = AVAudioSession.InterruptionOptions(rawValue: rawOpt)
            if opts.contains(.shouldResume) {
                try? AVAudioSession.sharedInstance().setActive(true)
                if storyShouldPlay {
                    storyPlayer?.playImmediately(atRate: storyDesiredRate)
                }
                if bgmShouldPlay {
                    bgmPlayer?.play()
                }
            }
        }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        loadApp()
    }
}

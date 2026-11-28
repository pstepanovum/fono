import AVFoundation
import FonoKit
import Foundation
import Observation

/// Plays one call's `audio.m4a` from the mirror, downloading it from iCloud first when it is not on
/// the iPhone (docs/SYNC.md, "Audio"). The file stays after playing; "Remove download" evicts it.
@MainActor
@Observable
final class AudioController {
    enum Download: Equatable {
        /// No audio for this call in iCloud.
        case unavailable
        /// In iCloud; pressing play fetches it.
        case inCloud
        /// Coming down; the fraction when iCloud reports one.
        case downloading(Double?)
        case ready
        case failed(String)
    }

    private(set) var callID: String?
    private(set) var download: Download = .unavailable
    private(set) var isPlaying = false
    private(set) var currentTime: Double = 0
    private(set) var duration: Double = 0

    private var url: URL?
    private var player: AVPlayer?
    private var timeObserver: Any?
    private var endObserver: NSObjectProtocol?
    private var poll: Task<Void, Never>?
    private var query: NSMetadataQuery?
    private var queryObservers: [NSObjectProtocol] = []
    private var playWhenReady = false

    /// Shows a call's audio. Keeps playing if it is the same call.
    func load(_ id: String, url: URL?, presence: AudioPresence, fallbackDuration: Double) {
        guard id != callID || self.url != url else { return }
        stop()
        callID = id
        self.url = url
        duration = fallbackDuration
        currentTime = 0
        guard let url, presence != .none else { download = .unavailable; return }
        if Self.isDownloaded(url) {
            download = .ready
        } else {
            download = .inCloud
        }
    }

    func togglePlay() {
        switch download {
        case .ready:
            if isPlaying { pause() } else { play() }
        case .inCloud, .failed:
            playWhenReady = true
            fetch()
        case .downloading:
            playWhenReady.toggle()
        case .unavailable:
            break
        }
    }

    func seek(to seconds: Double) {
        let target = min(max(0, seconds), max(duration, 0))
        currentTime = target
        guard download == .ready else { return }
        preparePlayer()
        player?.seek(to: CMTime(seconds: target, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    func skip(by seconds: Double) { seek(to: currentTime + seconds) }

    /// Plays from `seconds`, downloading first if needed (tapping a line's time).
    func play(from seconds: Double) {
        currentTime = seconds
        if download == .ready {
            seek(to: seconds)
            play()
        } else {
            togglePlay()
        }
    }

    /// Lets go of a call's audio (it is being deleted).
    func release(_ id: String) {
        guard callID == id else { return }
        stop()
        callID = nil
        url = nil
        download = .unavailable
    }

    /// Whether the audio can be removed from this iPhone (downloaded and stored in iCloud).
    var canRemoveDownload: Bool {
        guard download == .ready, let url else { return false }
        return (try? url.resourceValues(forKeys: [.isUbiquitousItemKey]))?.isUbiquitousItem == true
    }

    func removeDownload() {
        guard let url else { return }
        stop()
        do {
            try FileManager.default.evictUbiquitousItem(at: url)
            download = .inCloud
        } catch {
            download = .failed("Could not remove the download: \(error.localizedDescription)")
        }
    }

    // MARK: Playing

    private func play() {
        preparePlayer()
        // While recording, the session already plays and records; switching it would stop the recording.
        if !Recorder.shared.isActive {
            try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .spokenAudio)
            try? AVAudioSession.sharedInstance().setActive(true)
        }
        if currentTime >= duration - 0.25 { seek(to: 0) }
        player?.play()
        isPlaying = true
    }

    private func pause() {
        player?.pause()
        isPlaying = false
    }

    private func preparePlayer() {
        guard player == nil, let url else { return }
        let item = AVPlayerItem(url: url)
        let player = AVPlayer(playerItem: item)
        self.player = player
        if currentTime > 0 { player.seek(to: CMTime(seconds: currentTime, preferredTimescale: 600)) }
        timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.2, preferredTimescale: 600), queue: .main) { [weak self] time in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.currentTime = time.seconds
                if let d = player.currentItem?.duration.seconds, d.isFinite, d > 0 { self.duration = d }
            }
        }
        endObserver = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.isPlaying = false }
        }
    }

    private func stop() {
        poll?.cancel()
        poll = nil
        stopQuery()
        playWhenReady = false
        player?.pause()
        if let timeObserver { player?.removeTimeObserver(timeObserver) }
        if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
        timeObserver = nil
        endObserver = nil
        player = nil
        isPlaying = false
    }

    // MARK: Downloading

    private func fetch() {
        guard let url else { return }
        if Self.isDownloaded(url) { finishDownload(); return }
        do {
            try FileManager.default.startDownloadingUbiquitousItem(at: url)
        } catch {
            download = .failed("This audio isn't reachable in iCloud right now.")
            playWhenReady = false
            return
        }
        download = .downloading(nil)
        watchProgress(url)
        poll?.cancel()
        poll = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                guard let self, !Task.isCancelled else { return }
                if Self.isDownloaded(url) { self.finishDownload(); return }
                if let error = (try? url.resourceValues(forKeys: [.ubiquitousItemDownloadingErrorKey]))?.ubiquitousItemDownloadingError {
                    self.download = .failed(error.localizedDescription)
                    self.playWhenReady = false
                    return
                }
            }
        }
    }

    private func finishDownload() {
        poll?.cancel()
        poll = nil
        stopQuery()
        download = .ready
        if playWhenReady {
            playWhenReady = false
            play()
        }
    }

    private func stopQuery() {
        query?.stop()
        query = nil
        queryObservers.forEach { NotificationCenter.default.removeObserver($0) }
        queryObservers = []
    }

    /// iCloud reports a percentage through a metadata query on the file. If the query finds
    /// nothing (it can, for folders outside the app's container) the ring just spins.
    private func watchProgress(_ url: URL) {
        let query = NSMetadataQuery()
        query.searchScopes = [NSMetadataQueryAccessibleUbiquitousExternalDocumentsScope]
        query.predicate = NSPredicate(format: "%K == %@", NSMetadataItemPathKey, url.path)
        let update: (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let item = query.results.first as? NSMetadataItem,
                      let percent = item.value(forAttribute: NSMetadataUbiquitousItemPercentDownloadedKey) as? Double else { return }
                if case .downloading = self.download { self.download = .downloading(percent / 100) }
            }
        }
        queryObservers = [
            NotificationCenter.default.addObserver(forName: .NSMetadataQueryDidUpdate, object: query, queue: .main, using: update),
            NotificationCenter.default.addObserver(forName: .NSMetadataQueryDidFinishGathering, object: query, queue: .main, using: update),
        ]
        query.start()
        self.query = query
    }

    /// True when the bytes are on this iPhone. Outside iCloud (the Simulator's sample folder) there
    /// is no downloading status, and a file that exists is simply here.
    static func isDownloaded(_ url: URL) -> Bool {
        let values = try? url.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey, .isUbiquitousItemKey])
        if values?.isUbiquitousItem == true {
            return values?.ubiquitousItemDownloadingStatus == .current || values?.ubiquitousItemDownloadingStatus == .downloaded
        }
        return FileManager.default.fileExists(atPath: url.path)
    }
}

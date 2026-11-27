import ActivityKit
import AVFoundation
import FonoKit
import Foundation
import Observation
import UIKit

/// Records one conversation on this iPhone into the phone's own library (never into the mirror):
/// AAC mono, 24 kHz, 48 kbps, carrying on with the screen locked (the audio background mode). A
/// phone call or Siri pauses it; it resumes by itself when iOS says it may. A Live Activity shows
/// the running time on the lock screen and in the Dynamic Island, with pause and stop buttons.
@MainActor
@Observable
final class Recorder: NSObject {
    static let shared = Recorder()

    enum Phase: Equatable {
        case idle
        case recording
        case paused
        case saving
    }

    private(set) var phase: Phase = .idle
    /// Paused by the system rather than by the owner.
    private(set) var interrupted = false
    private(set) var call: LocalCall?
    /// Recent input levels, 0 to 1, newest last, for the live meter.
    private(set) var levels: [Float] = Array(repeating: 0, count: Recorder.meterBars)
    private(set) var problem: String?

    static let meterBars = 48

    var isActive: Bool { phase == .recording || phase == .paused }

    /// Seconds recorded so far, pauses left out. Read it inside a TimelineView for a live clock.
    func elapsed(at now: Date = Date()) -> TimeInterval {
        guard let segmentStart else { return banked }
        return banked + now.timeIntervalSince(segmentStart)
    }

    private var recorder: AVAudioRecorder?
    private var banked: TimeInterval = 0
    private var segmentStart: Date?
    private var meter: Task<Void, Never>?
    private var activity: Activity<RecordingAttributes>?
    private var observers: [NSObjectProtocol] = []
    private var library: LocalLibrary?

    /// Called when a recording has been saved and is ready to publish.
    var onSaved: ((LocalCall) -> Void)?

    /// 16-bit PCM in CAF while recording: unlike AAC (whose packet table is only written when the
    /// file is closed), it stays readable up to the last sample if the app is killed. `CaptureFile`
    /// encodes it to the AAC `audio.m4a` that syncs when the recording ends.
    static let settings: [String: Any] = [
        AVFormatIDKey: kAudioFormatLinearPCM,
        AVSampleRateKey: CaptureFile.sampleRate,
        AVNumberOfChannelsKey: 1,
        AVLinearPCMBitDepthKey: 16,
        AVLinearPCMIsFloatKey: false,
        AVLinearPCMIsBigEndianKey: false,
    ]

    // MARK: Permission

    enum Permission { case granted, denied, undetermined }

    var permission: Permission {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: return .granted
        case .denied: return .denied
        default: return .undetermined
        }
    }

    func requestPermission() async -> Bool {
        await AVAudioApplication.requestRecordPermission()
    }

    // MARK: Recording

    enum StartError: LocalizedError {
        case microphoneDenied
        case busy
        case failed(String)

        var errorDescription: String? {
            switch self {
            case .microphoneDenied: return "Fono can't use the microphone. Allow it in Settings › Fono."
            case .busy: return "The microphone is in use by something else, a phone call perhaps."
            case .failed(let detail): return "Recording couldn't start: \(detail)"
            }
        }
    }

    /// Starts recording a new call in `library`. `takenInMirror` keeps the id clear of the mirror.
    func start(in library: LocalLibrary, takenInMirror: @escaping (String) -> Bool) async throws {
        guard !isActive, phase != .saving else { return }
        problem = nil
        if permission != .granted {
            guard await requestPermission() else { throw StartError.microphoneDenied }
        }
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetoothA2DP])
            try session.setActive(true)
        } catch {
            throw StartError.busy
        }

        let call: LocalCall
        let recorder: AVAudioRecorder
        do {
            call = try library.create(takenElsewhere: takenInMirror)
            recorder = try AVAudioRecorder(url: library.captureURL(call.id), settings: Self.settings)
        } catch {
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            throw StartError.failed(error.localizedDescription)
        }
        recorder.delegate = self
        recorder.isMeteringEnabled = true
        guard recorder.prepareToRecord(), recorder.record() else {
            try? library.remove(call.id)
            try? session.setActive(false, options: .notifyOthersOnDeactivation)
            throw StartError.busy
        }

        self.library = library
        self.recorder = recorder
        self.call = call
        banked = 0
        segmentStart = Date()
        interrupted = false
        levels = Array(repeating: 0, count: Self.meterBars)
        phase = .recording
        observeSession()
        startMeter()
        startActivity()
    }

    func togglePause() {
        switch phase {
        case .recording: pause()
        case .paused: resume()
        default: break
        }
    }

    func pause(interruptedBySystem: Bool = false) {
        guard phase == .recording else { return }
        if !interruptedBySystem { recorder?.pause() }
        bank()
        interrupted = interruptedBySystem
        phase = .paused
        stopMeter()
        updateActivity()
    }

    func resume() {
        guard phase == .paused, let recorder else { return }
        do {
            try AVAudioSession.sharedInstance().setActive(true)
        } catch {
            problem = StartError.busy.localizedDescription
            return
        }
        guard recorder.record() else {
            problem = StartError.busy.localizedDescription
            return
        }
        problem = nil
        interrupted = false
        segmentStart = Date()
        phase = .recording
        startMeter()
        updateActivity()
    }

    /// Stops, finishes the file and saves the call for publishing. Returns the saved call.
    @discardableResult
    func stop() async -> LocalCall? {
        guard isActive, let recorder, var call, let library else { return nil }
        bank()
        phase = .saving
        stopMeter()
        recorder.stop()
        self.recorder = nil
        endObserving()
        await endActivity()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)

        let audio = library.audioURL(call.id)
        let capture = library.captureURL(call.id)
        let waveURL = library.waveformURL(call.id)
        let measured: (Double, Waveform?) = await Task.detached(priority: .userInitiated) {
            // If repackaging fails the capture stays, and the next launch tries again.
            try? CaptureFile.finish(capture, into: audio)
            let secs = WaveformBuilder.duration(audio)
            let wave = try? WaveformBuilder.fromFile(audio)
            if let wave, let data = try? JSONEncoder().encode(wave) { try? data.write(to: waveURL, options: .atomic) }
            return (secs, wave)
        }.value
        call = library.load(call.id) ?? call
        call.durationSecs = measured.0 > 0 ? measured.0 : banked
        call.stage = measured.0 > 0 || FileManager.default.fileExists(atPath: audio.path) ? .saved : .lost
        try? library.save(call)

        self.call = nil
        banked = 0
        segmentStart = nil
        interrupted = false
        phase = .idle
        if call.stage == .saved { onSaved?(call) }
        return call
    }

    /// Throws the recording away (after the owner confirmed).
    func discard() async {
        guard isActive, let recorder, let call, let library else { return }
        stopMeter()
        recorder.stop()
        recorder.deleteRecording()
        self.recorder = nil
        endObserving()
        await endActivity()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        try? library.remove(call.id)
        self.call = nil
        banked = 0
        segmentStart = nil
        interrupted = false
        phase = .idle
    }

    /// The title shown while recording; saved into the local call so it is published with it.
    func setTitle(_ title: String) {
        guard var call, let library else { return }
        let clean = title.trimmingCharacters(in: .whitespacesAndNewlines)
        call.title = clean.isEmpty ? CallID.defaultTitle(for: call.createdDate) : String(clean.prefix(200))
        self.call = call
        library.update(call.id) { $0.title = call.title }
        updateActivity()
    }

    private func bank() {
        if let segmentStart { banked += Date().timeIntervalSince(segmentStart) }
        segmentStart = nil
    }

    // MARK: Levels

    private func startMeter() {
        meter?.cancel()
        meter = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(70))
                guard let self, let recorder = self.recorder, self.phase == .recording else { continue }
                recorder.updateMeters()
                let db = recorder.averagePower(forChannel: 0)
                // -55 dB and below reads as silence; 0 dB is full scale.
                let level = Float(max(0, min(1, (db + 55) / 55)))
                var next = self.levels
                next.removeFirst()
                next.append(level)
                self.levels = next
            }
        }
    }

    private func stopMeter() {
        meter?.cancel()
        meter = nil
    }

    // MARK: Interruptions

    private func observeSession() {
        endObserving()
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { [weak self] note in
            let info = note.userInfo ?? [:]
            let type = (info[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init)
            let options = AVAudioSession.InterruptionOptions(rawValue: info[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0)
            MainActor.assumeIsolated {
                guard let self else { return }
                switch type {
                case .began:
                    self.pause(interruptedBySystem: true)
                case .ended:
                    if self.phase == .paused, self.interrupted, options.contains(.shouldResume) { self.resume() }
                default:
                    break
                }
            }
        })
        observers.append(center.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                Task { await self.stop() }
            }
        })
        observers.append(center.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
            // Finish the file so what was recorded can be read on the next launch.
            MainActor.assumeIsolated { self?.recorder?.stop() }
        })
    }

    private func endObserving() {
        observers.forEach { NotificationCenter.default.removeObserver($0) }
        observers = []
    }

    // MARK: Live Activity

    private var activityState: RecordingAttributes.ContentState {
        RecordingAttributes.ContentState(elapsed: elapsed(), at: Date(), isPaused: phase != .recording, interrupted: interrupted)
    }

    private func startActivity() {
        guard ActivityAuthorizationInfo().areActivitiesEnabled, let call else { return }
        let attributes = RecordingAttributes(title: call.title, callID: call.id)
        activity = try? Activity.request(attributes: attributes, content: ActivityContent(state: activityState, staleDate: nil))
    }

    private func updateActivity() {
        guard let activity else { return }
        let state = activityState
        Task { await activity.update(ActivityContent(state: state, staleDate: nil)) }
    }

    private func endActivity() async {
        guard let activity else { return }
        self.activity = nil
        await activity.end(ActivityContent(state: activityState, staleDate: nil), dismissalPolicy: .immediate)
    }

    /// Ends Live Activities left over from a run that did not finish (the app was closed).
    static func endStaleActivities() {
        for activity in Activity<RecordingAttributes>.activities {
            Task { await activity.end(nil, dismissalPolicy: .immediate) }
        }
    }
}

extension Recorder: AVAudioRecorderDelegate {
    nonisolated func audioRecorderEncodeErrorDidOccur(_ recorder: AVAudioRecorder, error: Error?) {
        Task { @MainActor in
            self.problem = "Recording stopped: \(error?.localizedDescription ?? "the audio could not be written")."
            await self.stop()
        }
    }
}

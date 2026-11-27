import FonoKit
import Foundation
import Observation
import UIKit
import WidgetKit

/// The app's state: where the mirror is, the last snapshot of it, the phone's own recordings and
/// the sync line. File work runs off the main thread through `MirrorStore` and `LocalLibrary`; the
/// UI only reads `library`.
@MainActor
@Observable
final class AppModel {
    static let shared = AppModel()

    enum SyncState: Equatable {
        case notSetUp
        case checking
        case upToDate(Date)
        case waiting(Int)
        case problem(String)
    }

    /// A folder the owner picked that has no Fono mirror yet, waiting for them to agree to make one.
    struct PendingCreate: Identifiable {
        let id = UUID()
        let picked: URL
        let subpath: String
        var folderName: String { subpath.isEmpty ? picked.lastPathComponent : "\(picked.lastPathComponent) › \(subpath)" }
    }

    let device = DeviceID.current()
    let local = LocalLibrary.standard
    private(set) var snapshot: LibrarySnapshot
    /// Recordings made on this iPhone that are not finished with yet.
    private(set) var localCalls: [LocalCall] = []
    private(set) var location: LibraryLocation?
    private(set) var sync: SyncState = .notSetUp
    /// The call this iPhone is transcribing right now.
    private(set) var transcribingID: String?
    /// A one-off message for the Calls list (a recording that could not be saved).
    var notice: String?
    var pendingCreate: PendingCreate?
    var pickError: String?
    /// Set by a link or a control: the Calls tab shows the recorder.
    var wantsRecorder = false
    /// Set by a link from the widget: the Calls tab opens this call.
    var openCallID: String?

    var me: String {
        didSet { UserDefaults.standard.set(me, forKey: "ownerName") }
    }

    /// The Deepgram language code for this iPhone's transcriptions.
    var language: String {
        didSet { UserDefaults.standard.set(language, forKey: "language") }
    }

    /// Download every call's audio, not just what is played.
    var keepAudio: Bool {
        didSet {
            UserDefaults.standard.set(keepAudio, forKey: "keepAudio")
            if keepAudio { refresh() }
        }
    }

    private var access: LibraryLocation.Access?
    private var store: MirrorStore?
    private var refreshTask: Task<Void, Never>?
    private var outboxTask: Task<Void, Never>?

    /// FONO_MIRROR points the app at a folder directly (tests, the Simulator); see project.yml.
    private let overridePath = ProcessInfo.processInfo.environment["FONO_MIRROR"].flatMap { $0.isEmpty ? nil : $0 }

    init() {
        me = UserDefaults.standard.string(forKey: "ownerName") ?? ""
        language = UserDefaults.standard.string(forKey: "language") ?? Languages.systemDefault
        keepAudio = UserDefaults.standard.bool(forKey: "keepAudio")
        snapshot = LibrarySnapshot.load(from: Self.snapshotURL) ?? LibrarySnapshot()
        if let overridePath {
            location = .override(overridePath)
        } else if let data = try? Data(contentsOf: Self.locationURL) {
            location = try? JSONDecoder().decode(LibraryLocation.self, from: data)
        }
        if location != nil { sync = .checking }
        localCalls = local.all()
    }

    var isSetUp: Bool { location != nil }

    /// The Mac this phone last heard from, for "Synced with Studio MacBook Pro, 2 minutes ago".
    var mac: DeviceInfo? {
        snapshot.devices.filter { $0.kind == "mac" }.max { ($0.lastSeenDate ?? .distantPast) < ($1.lastSeenDate ?? .distantPast) }
    }

    /// Where the library is, in words.
    var locationName: String {
        guard let location else { return "Not chosen" }
        if let path = location.path { return (path as NSString).lastPathComponent }
        let picked = access?.picked.lastPathComponent
        let base = (picked == nil || picked == "com~apple~CloudDocs") ? "iCloud Drive" : picked!
        return location.subpath.isEmpty ? base : "\(base) › \(location.subpath)"
    }

    // MARK: What the screens show

    /// The mirror's calls plus this phone's recordings that are not in the mirror yet.
    var library: LibrarySnapshot {
        let pending = localCalls.filter { $0.stage == .saved && snapshot.call($0.id) == nil }
        guard !pending.isEmpty else { return snapshot }
        var out = snapshot
        out.calls += pending.map(entry)
        out.calls.sort { $0.createdDate > $1.createdDate }
        return out
    }

    private func entry(_ call: LocalCall) -> CallEntry {
        let record = CallRecord(
            id: call.id, origin: device, audioOwner: device, createdAt: call.createdAt, durationSecs: call.durationSecs,
            status: .transcribing, hasAudio: true, audioBytes: nil, hasVideo: false, title: call.title,
            folder: call.folder, pinned: call.pinned, speakers: [:], transcript: nil, stamps: [:]
        )
        return CallEntry(record: record, audio: .local, transcript: .none, hasOwnRecord: false,
                         hasWaveform: FileManager.default.fileExists(atPath: local.waveformURL(call.id).path))
    }

    /// This phone's own record of a recording, while it has one.
    func localCall(_ id: String) -> LocalCall? { localCalls.first { $0.id == id } }

    /// Whether a call is only on this iPhone so far.
    func isOnlyHere(_ id: String) -> Bool {
        localCall(id)?.stage == .saved && snapshot.call(id) == nil
    }

    // MARK: Passes

    /// Runs a pass unless one is already running.
    func refresh() {
        guard refreshTask == nil else { return }
        refreshTask = Task { await runPass() }
    }

    /// For pull to refresh: waits for the pass.
    func refreshNow() async {
        if let refreshTask { await refreshTask.value; return }
        let task = Task { await runPass() }
        refreshTask = task
        await task.value
    }

    /// A pass from a background refresh task: sync, then finish any recordings.
    func backgroundPass() async {
        await refreshNow()
        processOutbox()
        await outboxTask?.value
    }

    /// Opens the mirror if it is not open yet. Nil (with the reason in `sync`) when it cannot be.
    private func openStore() -> MirrorStore? {
        if let store { return store }
        guard let location else { sync = .notSetUp; return nil }
        do {
            let opened = try location.open()
            if let fresh = opened.refreshedBookmark {
                var updated = location
                updated.bookmark = fresh
                save(location: updated)
            }
            access = opened
            let made = MirrorStore(root: opened.mirror, device: device)
            store = made
            return made
        } catch {
            sync = .problem(error.localizedDescription)
            return nil
        }
    }

    /// The open mirror (for the recorder's id check).
    var mirror: MirrorStore? { openStore() }

    private func runPass() async {
        defer { refreshTask = nil }
        guard let store = openStore() else { return }
        if case .upToDate = sync {} else if case .waiting = sync {} else { sync = .checking }
        let previous = snapshot
        let name = UIDevice.current.name
        let keep = keepAudio
        let result: Result<LibrarySnapshot, Error> = await Task.detached(priority: .userInitiated) {
            Result {
                let snap = try store.scan(previous: previous)
                try? store.touchDevice(name: name)
                if keep {
                    for call in snap.calls where call.audio == .inCloud {
                        try? FileManager.default.startDownloadingUbiquitousItem(at: store.audioURL(call.id))
                    }
                }
                return snap
            }
        }.value
        switch result {
        case .success(let snap):
            snapshot = snap
            try? snap.save(to: Self.snapshotURL)
            sync = snap.waiting > 0 ? .waiting(snap.waiting) : .upToDate(snap.scannedAt)
            // iCloud delivers asked-for files within seconds to minutes: look again shortly.
            if snap.waiting > 0 { scheduleFollowUp() }
        case .failure(let error):
            sync = .problem(error.localizedDescription)
        }
        reloadLocal()
        updateWidget()
        if localCalls.contains(where: { !$0.isSettled && $0.stage != .recording && $0.stage != .lost }) { processOutbox() }
    }

    private var followUp: Task<Void, Never>?
    private func scheduleFollowUp() {
        followUp?.cancel()
        followUp = Task {
            try? await Task.sleep(for: .seconds(8))
            guard !Task.isCancelled else { return }
            refresh()
        }
    }

    // MARK: This iPhone's recordings

    /// Starts recording a conversation on this iPhone, with an id clear of the mirror too.
    func startRecording() async throws {
        let store = mirror
        try await Recorder.shared.start(in: local) { store?.hasCall($0) ?? false }
        Haptics.impact()
        updateWidget()
    }

    /// Stops the recording, saves it and sends it on its way.
    func stopRecording() async {
        guard await Recorder.shared.stop() != nil else { return }
        Haptics.success()
    }

    /// The recorder saved a recording (from the app, the Live Activity, or after an error).
    func recordingSaved() {
        reloadLocal()
        updateWidget()
        processOutbox()
    }

    func reloadLocal() {
        localCalls = local.all()
    }

    /// Called at launch: a recording left in the `recording` stage by an app that was closed is
    /// saved if its audio can be read, or removed with a notice if not.
    func recoverInterruptedRecordings(activeID: String?) async {
        for call in local.all() where (call.stage == .recording && call.id != activeID) || call.stage == .lost {
            // Runs after launch, so a recording started meanwhile is not an interrupted one.
            if call.id == Recorder.shared.call?.id { continue }
            let audio = local.audioURL(call.id)
            let capture = local.captureURL(call.id)
            if FileManager.default.fileExists(atPath: capture.path) {
                // A cut-off capture is readable up to its last packet; finish it into audio.m4a.
                await Task.detached(priority: .userInitiated) { try? CaptureFile.finish(capture, into: audio) }.value
            }
            let secs = WaveformBuilder.duration(audio)
            if secs > 0.5 {
                local.update(call.id) {
                    $0.stage = .saved
                    $0.durationSecs = secs
                }
                if let wave = try? WaveformBuilder.fromFile(audio), let data = try? JSONEncoder().encode(wave) {
                    try? data.write(to: local.waveformURL(call.id), options: .atomic)
                }
            } else {
                try? local.remove(call.id)
                notice = "A recording was cut off when Fono closed and could not be saved."
            }
        }
        reloadLocal()
    }

    /// Takes each local recording one step further: into the mirror, through Deepgram, and off
    /// this iPhone once the mirror has everything.
    func processOutbox() {
        guard outboxTask == nil else { return }
        outboxTask = Task {
            defer { outboxTask = nil }
            var changed = false
            for call in local.all() where call.stage == .saved || call.stage == .published {
                if await advance(call) { changed = true }
                reloadLocal()
            }
            if changed { await refreshNow() }
            updateWidget()
        }
    }

    /// Returns whether the mirror changed.
    private func advance(_ start: LocalCall) async -> Bool {
        var call = start
        guard let store = openStore() else { return false }
        let local = self.local
        let id = call.id
        var changed = false

        if FileManager.default.fileExists(atPath: store.callFolder(id).appendingPathComponent("deleted.json").path) {
            try? local.remove(id)
            return false
        }

        if call.stage == .saved {
            let toPublish = call
            let failure: String? = await Task.detached(priority: .utility) {
                let wave = (try? Data(contentsOf: local.waveformURL(id))).flatMap { try? JSONDecoder().decode(Waveform.self, from: $0) }
                do {
                    try store.publishRecording(toPublish, audio: local.audioURL(id), waveform: wave)
                    return nil
                } catch {
                    return error.localizedDescription
                }
            }.value
            if let failure {
                local.update(id) { $0.error = failure }
                return false
            }
            call.stage = .published
            call.error = nil
            try? local.save(call)
            changed = true
        }

        if call.stage == .published, call.transcription == .pending {
            let outcome = await transcribe(call, store: store, audio: local.audioURL(id))
            local.update(id) {
                $0.transcription = outcome.transcription
                $0.error = outcome.error
                if outcome.counted { $0.attempts += 1 }
                // A few tries while offline, then the Mac takes it.
                if $0.transcription == .pending, $0.attempts >= 5 { $0.transcription = .leftToMac }
            }
            if outcome.published { changed = true }
            call = local.load(id) ?? call
        }

        if call.isSettled {
            try? local.remove(id)
        }
        return changed
    }

    private struct Outcome {
        var transcription: LocalCall.Transcription
        var error: String?
        var counted = false
        var published = false
    }

    private func transcribe(_ call: LocalCall, store: MirrorStore, audio: URL) async -> Outcome {
        let id = call.id
        if await Task.detached(operation: { store.hasTranscript(call: id) }).value {
            return Outcome(transcription: .done)
        }
        guard let key = DeepgramKeychain.read() else {
            return Outcome(transcription: .leftToMac)
        }
        transcribingID = id
        defer { transcribingID = nil }
        let background = UIApplication.shared.beginBackgroundTask(withName: "Transcribe") {}
        defer { UIApplication.shared.endBackgroundTask(background) }
        do {
            let utterances = try await DeepgramClient.transcribe(file: audio, key: key, language: language)
            _ = try await Task.detached { try store.publishTranscript(utterances, call: id) }.value
            Haptics.success()
            return Outcome(transcription: .done, published: true)
        } catch let failure as DeepgramClient.Failure {
            switch failure {
            case .keyRefused:
                return Outcome(transcription: .leftToMac, error: failure.localizedDescription)
            case .busy, .offline:
                return Outcome(transcription: .pending, error: failure.localizedDescription, counted: true)
            case .rejected, .unreadable:
                _ = try? await Task.detached { try store.markTranscriptionFailed(call: id) }.value
                return Outcome(transcription: .failed, error: failure.localizedDescription, published: true)
            }
        } catch {
            return Outcome(transcription: .pending, error: error.localizedDescription, counted: true)
        }
    }

    /// Transcribes a phone recording again from the mirror's audio (after Deepgram refused it, or
    /// once a key was added).
    func retranscribe(_ id: String) {
        guard let store = openStore(), let entry = snapshot.call(id), entry.record.origin.hasPrefix("iphone-") else { return }
        guard DeepgramKeychain.hasKey else {
            notice = "Add a Deepgram key in Settings to transcribe on this iPhone."
            return
        }
        Task {
            let staged = FileManager.default.temporaryDirectory.appendingPathComponent("retranscribe-\(UUID().uuidString).m4a")
            defer { try? FileManager.default.removeItem(at: staged) }
            let source = store.audioURL(id)
            let copied: Bool = await Task.detached(priority: .userInitiated) {
                try? FileManager.default.startDownloadingUbiquitousItem(at: source)
                guard let data = try? store.files.read(source) else { return false }
                return (try? data.write(to: staged)) != nil
            }.value
            guard copied else {
                notice = "The audio for that call isn't on this iPhone yet. Try again in a moment."
                return
            }
            let call = LocalCall(id: id, createdAt: entry.record.createdAt, title: entry.title, stage: .published)
            mutateLocally(id) { $0.record.status = .transcribing }
            let outcome = await transcribe(call, store: store, audio: staged)
            if let error = outcome.error, outcome.transcription != .done { notice = error }
            await refreshNow()
        }
    }

    // MARK: Edits

    func setPinned(_ pinned: Bool, _ id: String) {
        Haptics.selection()
        mutateLocally(id) { $0.record.pinned = pinned }
        if isOnlyHere(id) { updateLocal(id) { $0.pinned = pinned }; return }
        perform { try $0.setPinned(pinned, call: id) }
    }

    func setFolder(_ folder: String?, _ id: String) {
        mutateLocally(id) { $0.record.folder = folder }
        if isOnlyHere(id) { updateLocal(id) { $0.folder = folder }; return }
        perform { try $0.setFolder(folder, call: id) }
    }

    func rename(_ id: String, to title: String) {
        let clean = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        mutateLocally(id) { $0.record.title = clean }
        if isOnlyHere(id) { updateLocal(id) { $0.title = clean }; return }
        perform { try $0.rename(clean, call: id) }
    }

    func renameSpeaker(_ key: String, to name: String?, in id: String) {
        let clean = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        mutateLocally(id) { $0.record.speakers[key] = .some((clean?.isEmpty ?? true) ? nil : clean) }
        perform { try $0.renameSpeaker(key, to: clean, call: id) }
    }

    /// `from` and `into` are the same person: `from`'s lines become `into`'s everywhere.
    func mergeSpeakers(from: String, into: String, in id: String) {
        let utterances = snapshot.utterances(id)
        guard !utterances.isEmpty, from != into else { return }
        Haptics.success()
        if var stored = snapshot.transcripts[id] {
            stored.utterances = TranscriptEdit.mergeSpeakers(utterances, from: from, into: into)
            snapshot.transcripts[id] = stored
        }
        mutateLocally(id) { $0.record.speakers[from] = .some(nil) }
        perform { try $0.mergeSpeakers(from: from, into: into, utterances: utterances, call: id) }
    }

    /// Deletes a call everywhere: a tombstone in the mirror, then this phone's own files.
    func delete(_ id: String) {
        Haptics.warning()
        let title = library.call(id)?.title
        let onlyHere = isOnlyHere(id)
        snapshot.calls.removeAll { $0.id == id }
        snapshot.transcripts[id] = nil
        localCalls.removeAll { $0.id == id }
        let local = self.local
        if onlyHere {
            try? local.remove(id)
            updateWidget()
            return
        }
        perform { store in
            try store.delete(call: id, title: title)
            try? local.remove(id)
        }
    }

    func addFolder(_ name: String) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !snapshot.folders.contains(where: { $0.caseInsensitiveCompare(clean) == .orderedSame }) else { return }
        let names = snapshot.folders + [clean]
        snapshot.folders = names
        let ordered = names
        perform { try $0.saveFolders(ordered) }
    }

    func moveFolders(from source: IndexSet, to destination: Int) {
        var names = snapshot.folders
        names.move(fromOffsets: source, toOffset: destination)
        snapshot.folders = names
        let ordered = names
        perform { try $0.saveFolders(ordered) }
    }

    private func mutateLocally(_ id: String, _ change: (inout CallEntry) -> Void) {
        guard let index = snapshot.calls.firstIndex(where: { $0.id == id }) else { return }
        change(&snapshot.calls[index])
    }

    private func updateLocal(_ id: String, _ change: (inout LocalCall) -> Void) {
        local.update(id, change)
        reloadLocal()
        updateWidget()
    }

    /// Runs a write off the main thread, then a pass so the screen shows the merged result.
    private func perform(_ work: @escaping @Sendable (MirrorStore) throws -> Void) {
        guard let store = openStore() else { return }
        Task {
            let error: Error? = await Task.detached(priority: .userInitiated) {
                do { try work(store); return nil } catch { return error }
            }.value
            if let error { sync = .problem(error.localizedDescription) }
            await refreshNow()
        }
    }

    // MARK: Widget

    func updateWidget() {
        let calls = library.ordered.prefix(4).map { entry -> WidgetCall in
            let note: String? = {
                if isOnlyHere(entry.id) { return "On this iPhone" }
                switch entry.record.status {
                case .transcribing: return "Transcribing"
                case .failed: return "Not transcribed"
                case .ready: return nil
                }
            }()
            return WidgetCall(id: entry.id, title: entry.title, createdAt: entry.createdDate, durationSecs: entry.record.durationSecs,
                              pinned: entry.record.pinned, note: note)
        }
        let widget = WidgetSnapshot(calls: Array(calls), isRecording: Recorder.shared.isActive)
        if widget.save() { WidgetCenter.shared.reloadTimelines(ofKind: WidgetSnapshot.kind) }
    }

    // MARK: Choosing the folder

    /// Called with the folder the owner picked in the document picker.
    func picked(_ url: URL) {
        pickError = nil
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        switch LibraryLocation.check(url) {
        case .mirror(let subpath):
            adopt(url, subpath: subpath)
        case .canCreate(let subpath):
            pendingCreate = PendingCreate(picked: url, subpath: subpath)
        case .wrongFolder:
            pickError = "That folder isn't Fono's. In iCloud Drive, choose the folder named Fono, or iCloud Drive itself if there is none yet."
        }
    }

    /// The owner agreed to make the Fono folder in the folder they picked.
    func createPending() {
        guard let pending = pendingCreate else { return }
        pendingCreate = nil
        let scoped = pending.picked.startAccessingSecurityScopedResource()
        defer { if scoped { pending.picked.stopAccessingSecurityScopedResource() } }
        let mirror = pending.subpath.isEmpty ? pending.picked : pending.picked.appendingPathComponent(pending.subpath, isDirectory: true)
        do {
            try LibraryLocation.create(at: mirror, device: device)
            adopt(pending.picked, subpath: pending.subpath)
        } catch {
            pickError = "Fono could not make its folder there: \(error.localizedDescription)"
        }
    }

    private func adopt(_ picked: URL, subpath: String) {
        do {
            let made = try LibraryLocation.make(picked: picked, subpath: subpath)
            access = nil
            store = nil
            snapshot = LibrarySnapshot()
            save(location: made)
            sync = .checking
            refresh()
        } catch {
            pickError = "Fono could not keep access to that folder: \(error.localizedDescription)"
        }
    }

    private func save(location: LibraryLocation) {
        self.location = location
        guard overridePath == nil, let data = try? JSONEncoder().encode(location) else { return }
        try? FileManager.default.createDirectory(at: Self.supportFolder, withIntermediateDirectories: true)
        try? data.write(to: Self.locationURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    // MARK: Audio

    func audioURL(_ id: String) -> URL? {
        if isOnlyHere(id) { return local.audioURL(id) }
        guard let store, snapshot.call(id)?.audio != AudioPresence.none else { return nil }
        return store.audioURL(id)
    }

    func waveform(_ id: String) async -> Waveform? {
        if isOnlyHere(id) {
            let url = local.waveformURL(id)
            return await Task.detached { (try? Data(contentsOf: url)).flatMap { try? JSONDecoder().decode(Waveform.self, from: $0) } }.value
        }
        guard let store, snapshot.call(id)?.hasWaveform == true else { return nil }
        return await Task.detached { store.waveform(id) }.value
    }

    // MARK: Storage

    private static var supportFolder: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    }

    private static var snapshotURL: URL { supportFolder.appendingPathComponent("library.json") }
    private static var locationURL: URL { supportFolder.appendingPathComponent("location.json") }
}

/// Deepgram languages offered on the phone, the same codes the Mac's setting uses.
enum Languages {
    static let all: [(code: String, name: String)] = [
        ("en", "English"), ("multi", "Several languages"), ("es", "Spanish"), ("fr", "French"), ("de", "German"),
        ("it", "Italian"), ("pt", "Portuguese"), ("nl", "Dutch"), ("ru", "Russian"),
        ("hi", "Hindi"), ("ja", "Japanese"),
    ]

    static var systemDefault: String {
        let code = Locale.current.language.languageCode?.identifier ?? "en"
        return all.contains { $0.code == code } ? code : "en"
    }

    static func name(_ code: String) -> String { all.first { $0.code == code }?.name ?? code }
}

/// Short, plain haptics for the moments that matter.
enum Haptics {
    static func selection() { UISelectionFeedbackGenerator().selectionChanged() }
    static func success() { UINotificationFeedbackGenerator().notificationOccurred(.success) }
    static func warning() { UINotificationFeedbackGenerator().notificationOccurred(.warning) }
    static func impact(_ style: UIImpactFeedbackGenerator.FeedbackStyle = .medium) { UIImpactFeedbackGenerator(style: style).impactOccurred() }
}

import Foundation

/// Call ids are the Mac's: `YYYY-MM-DD HH.MM.SS` in local time, with ` (2)`, ` (3)` on a clash
/// (`store::new_call`). Both the phone's own library and the mirror are checked for a clash.
public enum CallID {
    public static func base(for date: Date, timeZone: TimeZone = .current) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = timeZone
        f.dateFormat = "yyyy-MM-dd HH.mm.ss"
        return f.string(from: date)
    }

    public static func make(for date: Date, timeZone: TimeZone = .current, taken: (String) -> Bool) -> String {
        let base = base(for: date, timeZone: timeZone)
        var id = base
        var n = 2
        while taken(id) {
            id = "\(base) (\(n))"
            n += 1
        }
        return id
    }

    /// "Recording, Nov 26, 9:05 AM": the title the Mac gives an iPhone call that has none.
    public static func defaultTitle(for date: Date, timeZone: TimeZone = .current) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = timeZone
        f.dateFormat = "MMM d, h:mm a"
        return "Recording, \(f.string(from: date))"
    }
}

/// A recording made on this iPhone, kept in the app's own storage until it is in the mirror and its
/// transcript is settled (docs/SYNC.md, "Recording on the iPhone").
public struct LocalCall: Codable, Hashable, Identifiable, Sendable {
    public enum Stage: String, Codable, Sendable {
        /// The recorder is writing `audio.m4a`.
        case recording
        /// The audio is finished; the mirror does not have it yet.
        case saved
        /// The audio and this phone's record are in the mirror.
        case published
        /// The recording could not be saved (the app was closed mid-recording, say).
        case lost
    }

    public enum Transcription: String, Codable, Sendable {
        /// Not tried yet, or tried while offline: try again on the next pass.
        case pending
        case done
        case failed
        /// No key on this iPhone, or Deepgram refused it: the Mac transcribes after its grace period.
        case leftToMac
    }

    public var id: String
    public var createdAt: String
    public var durationSecs: Double
    public var title: String
    public var folder: String?
    public var pinned: Bool
    public var stage: Stage
    public var transcription: Transcription
    public var attempts: Int
    public var error: String?

    public init(id: String, createdAt: String, durationSecs: Double = 0, title: String, folder: String? = nil, pinned: Bool = false,
                stage: Stage = .recording, transcription: Transcription = .pending, attempts: Int = 0, error: String? = nil) {
        self.id = id
        self.createdAt = createdAt
        self.durationSecs = durationSecs
        self.title = title
        self.folder = folder
        self.pinned = pinned
        self.stage = stage
        self.transcription = transcription
        self.attempts = attempts
        self.error = error
    }

    public var createdDate: Date { FonoDate.parse(createdAt) ?? .distantPast }

    /// Done with: in the mirror and nothing left for this phone to do, so the local copy can go.
    public var isSettled: Bool {
        stage == .published && transcription != .pending
    }
}

/// The phone's own recordings: `Application Support/Calls/<id>/` with `call.json`, `audio.m4a` and
/// `waveform.json`. Nothing here is ever in iCloud; the mirror gets copies.
public final class LocalLibrary: @unchecked Sendable {
    public let root: URL

    public init(root: URL) {
        self.root = root
    }

    public static var standard: LocalLibrary {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return LocalLibrary(root: support.appendingPathComponent("Calls", isDirectory: true))
    }

    public func folder(_ id: String) -> URL { root.appendingPathComponent(id, isDirectory: true) }
    public func audioURL(_ id: String) -> URL { folder(id).appendingPathComponent("audio.m4a") }
    /// Where the recorder writes while recording (see `CaptureFile`); gone once `audio.m4a` is made.
    public func captureURL(_ id: String) -> URL { folder(id).appendingPathComponent("audio.caf") }
    public func waveformURL(_ id: String) -> URL { folder(id).appendingPathComponent("waveform.json") }
    private func recordURL(_ id: String) -> URL { folder(id).appendingPathComponent("call.json") }

    public func exists(_ id: String) -> Bool {
        FileManager.default.fileExists(atPath: folder(id).path)
    }

    /// Every local recording, newest first.
    public func all() -> [LocalCall] {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: root.path)) ?? []
        return names.compactMap { load($0) }.sorted { $0.createdDate > $1.createdDate }
    }

    public func load(_ id: String) -> LocalCall? {
        guard let data = try? Data(contentsOf: recordURL(id)) else { return nil }
        return try? JSONDecoder().decode(LocalCall.self, from: data)
    }

    public func save(_ call: LocalCall) throws {
        try FileManager.default.createDirectory(at: folder(call.id), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(call).write(to: recordURL(call.id), options: .atomic)
    }

    /// Changes a saved call in place; nothing happens if it is gone.
    @discardableResult
    public func update(_ id: String, _ change: (inout LocalCall) -> Void) -> LocalCall? {
        guard var call = load(id) else { return nil }
        change(&call)
        try? save(call)
        return call
    }

    public func remove(_ id: String) throws {
        guard exists(id) else { return }
        try FileManager.default.removeItem(at: folder(id))
    }

    /// Makes the folder and record for a new recording at `date`, with an id clear of this library
    /// and of `takenElsewhere` (the mirror).
    public func create(at date: Date = Date(), timeZone: TimeZone = .current, takenElsewhere: (String) -> Bool = { _ in false }) throws -> LocalCall {
        let id = CallID.make(for: date, timeZone: timeZone) { exists($0) || takenElsewhere($0) }
        let call = LocalCall(id: id, createdAt: FonoDate.format(date), title: CallID.defaultTitle(for: date, timeZone: timeZone))
        try save(call)
        return call
    }
}

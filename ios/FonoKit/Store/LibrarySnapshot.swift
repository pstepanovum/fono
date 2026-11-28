import Foundation

/// Whether a call's audio can be played here.
public enum AudioPresence: String, Codable, Hashable, Sendable {
    /// No audio in the mirror (none recorded, or not uploaded yet by its owner).
    case none
    /// In iCloud, not on this iPhone: playing downloads it.
    case inCloud
    /// On this iPhone.
    case local
}

public enum TranscriptState: String, Codable, Hashable, Sendable {
    /// No transcript yet (still transcribing, failed, or no words).
    case none
    /// The current transcript is here.
    case ready
    /// A newer transcript is named but iCloud has not delivered it yet.
    case waiting
}

public struct CallEntry: Codable, Hashable, Identifiable, Sendable {
    public var id: String { record.id }
    /// The merged view of the call.
    public var record: CallRecord
    public var audio: AudioPresence
    public var transcript: TranscriptState
    /// Whether this iPhone has a `call.<device>.json` of its own for the call.
    public var hasOwnRecord: Bool
    public var hasWaveform: Bool

    public init(record: CallRecord, audio: AudioPresence, transcript: TranscriptState, hasOwnRecord: Bool, hasWaveform: Bool) {
        self.record = record
        self.audio = audio
        self.transcript = transcript
        self.hasOwnRecord = hasOwnRecord
        self.hasWaveform = hasWaveform
    }

    public var title: String { record.title.isEmpty ? "Untitled call" : record.title }
    public var createdDate: Date { record.createdDate }
}

/// Transcript text kept with the snapshot, so search and the call screen work offline.
public struct StoredTranscript: Codable, Hashable, Sendable {
    public var sha256: String
    public var utterances: [Utterance]
}

/// Everything the app shows, as of one pass over the mirror. Saved to the app's own storage so the
/// list appears at once on the next launch, before iCloud answers.
public struct LibrarySnapshot: Codable, Hashable, Sendable {
    public var calls: [CallEntry]
    public var folders: [String]
    public var devices: [DeviceInfo]
    public var transcripts: [String: StoredTranscript]
    /// Files iCloud has been asked for and has not delivered yet.
    public var waiting: Int
    public var scannedAt: Date

    public init(calls: [CallEntry] = [], folders: [String] = [], devices: [DeviceInfo] = [], transcripts: [String: StoredTranscript] = [:], waiting: Int = 0, scannedAt: Date = .distantPast) {
        self.calls = calls
        self.folders = folders
        self.devices = devices
        self.transcripts = transcripts
        self.waiting = waiting
        self.scannedAt = scannedAt
    }

    public func call(_ id: String) -> CallEntry? { calls.first { $0.id == id } }

    public func utterances(_ id: String) -> [Utterance] { transcripts[id]?.utterances ?? [] }

    /// Pinned calls first, then newest first, the way the Mac's list reads.
    public var ordered: [CallEntry] {
        calls.sorted { a, b in
            if a.record.pinned != b.record.pinned { return a.record.pinned }
            return a.createdDate > b.createdDate
        }
    }

    public func calls(inFolder folder: String?) -> [CallEntry] {
        ordered.filter { entry in
            guard let folder else { return entry.record.folder == nil }
            return entry.record.folder?.caseInsensitiveCompare(folder) == .orderedSame
        }
    }

    // MARK: Saved copy

    public static func load(from url: URL) -> LibrarySnapshot? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(LibrarySnapshot.self, from: data)
    }

    public func save(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
    }
}

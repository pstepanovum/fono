import Foundation

/// One line of a transcript, the same shape as `Utterance` in deepgram.rs.
/// Channel 0 is the Mac's microphone (the owner), channel 1 everyone else; an iPhone recording puts
/// every voice on channel 1.
public struct Utterance: Codable, Hashable, Sendable {
    public var start: Double
    public var end: Double
    public var channel: Int
    public var speaker: Int
    public var text: String

    public init(start: Double, end: Double, channel: Int, speaker: Int, text: String) {
        self.start = start
        self.end = end
        self.channel = channel
        self.speaker = speaker
        self.text = text
    }

    /// "channel:speaker", the key speaker names are stored under.
    public var speakerKey: String { "\(channel):\(speaker)" }
}

/// Which device's transcript file holds the current transcript, and the SHA-256 (lowercase hex) of
/// that file's exact bytes, so a reader can tell whether iCloud has delivered that version yet.
public struct TranscriptRef: Codable, Hashable, Sendable {
    public var by: String
    public var sha256: String
    public var utterances: Int

    public init(by: String, sha256: String, utterances: Int) {
        self.by = by
        self.sha256 = sha256
        self.utterances = utterances
    }
}

/// `calls/<id>/call.<device>.json`: one device's view of a call (docs/SYNC.md).
public struct CallRecord: Codable, Hashable, Sendable {
    public var id: String
    public var origin: String
    public var audioOwner: String?
    public var createdAt: String
    public var durationSecs: Double
    public var status: CallStatus
    public var hasAudio: Bool
    public var audioBytes: Int?
    public var hasVideo: Bool
    public var title: String
    public var folder: String?
    public var pinned: Bool
    /// Speaker names keyed "channel:speaker". A nil value is a name that was removed, kept with its
    /// stamp so it does not come back from an older file.
    public var speakers: [String: String?]
    public var transcript: TranscriptRef?
    public var summary: String?
    public var stamps: [String: Stamp]

    /// The device whose file this is (from the file name), not part of the JSON.
    public var writer: String = ""

    enum CodingKeys: String, CodingKey {
        case id, origin, audioOwner, createdAt, durationSecs, status, hasAudio, audioBytes, hasVideo
        case title, folder, pinned, speakers, transcript, summary, stamps
    }

    public init(
        id: String, origin: String, audioOwner: String?, createdAt: String, durationSecs: Double,
        status: CallStatus, hasAudio: Bool, audioBytes: Int?, hasVideo: Bool, title: String,
        folder: String?, pinned: Bool, speakers: [String: String?], transcript: TranscriptRef?,
        summary: String? = nil, stamps: [String: Stamp], writer: String = ""
    ) {
        self.id = id
        self.origin = origin
        self.audioOwner = audioOwner
        self.createdAt = createdAt
        self.durationSecs = durationSecs
        self.status = status
        self.hasAudio = hasAudio
        self.audioBytes = audioBytes
        self.hasVideo = hasVideo
        self.title = title
        self.folder = folder
        self.pinned = pinned
        self.speakers = speakers
        self.transcript = transcript
        self.summary = summary
        self.stamps = stamps
        self.writer = writer
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        origin = try c.decodeIfPresent(String.self, forKey: .origin) ?? ""
        audioOwner = try c.decodeIfPresent(String.self, forKey: .audioOwner)
        createdAt = try c.decodeIfPresent(String.self, forKey: .createdAt) ?? ""
        durationSecs = try c.decodeIfPresent(Double.self, forKey: .durationSecs) ?? 0
        status = (try? c.decodeIfPresent(CallStatus.self, forKey: .status)) ?? .ready
        hasAudio = try c.decodeIfPresent(Bool.self, forKey: .hasAudio) ?? false
        audioBytes = try c.decodeIfPresent(Int.self, forKey: .audioBytes)
        hasVideo = try c.decodeIfPresent(Bool.self, forKey: .hasVideo) ?? false
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        folder = try c.decodeIfPresent(String.self, forKey: .folder)
        pinned = try c.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
        speakers = try c.decodeIfPresent([String: String?].self, forKey: .speakers) ?? [:]
        transcript = try c.decodeIfPresent(TranscriptRef.self, forKey: .transcript)
        summary = try c.decodeIfPresent(String.self, forKey: .summary)
        stamps = try c.decodeIfPresent([String: Stamp].self, forKey: .stamps) ?? [:]
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(origin, forKey: .origin)
        try c.encodeIfPresent(audioOwner, forKey: .audioOwner)
        try c.encode(createdAt, forKey: .createdAt)
        try c.encode(durationSecs, forKey: .durationSecs)
        try c.encode(status, forKey: .status)
        try c.encode(hasAudio, forKey: .hasAudio)
        try c.encodeIfPresent(audioBytes, forKey: .audioBytes)
        try c.encode(hasVideo, forKey: .hasVideo)
        try c.encode(title, forKey: .title)
        try c.encode(folder, forKey: .folder) // null, not absent: "not filed" is a value
        try c.encode(pinned, forKey: .pinned)
        try c.encode(speakers, forKey: .speakers)
        try c.encodeIfPresent(transcript, forKey: .transcript)
        try c.encodeIfPresent(summary, forKey: .summary)
        try c.encode(stamps, forKey: .stamps)
    }

    /// Speaker names in effect (removed ones left out).
    public var speakerNames: [String: String] {
        speakers.compactMapValues { $0 }
    }

    public var createdDate: Date { FonoDate.parse(createdAt) ?? .distantPast }
}

/// Only these three are ever published; `recording` and `saving` stay on the device that records.
public enum CallStatus: String, Codable, Hashable, Sendable {
    case ready, transcribing, failed
}

/// `calls/<id>/deleted.json`.
public struct Tombstone: Codable, Hashable, Sendable {
    public var deletedAt: String
    public var by: String
    public var title: String?

    public init(deletedAt: String, by: String, title: String?) {
        self.deletedAt = deletedAt
        self.by = by
        self.title = title
    }
}

/// `fono-sync.json` at the mirror's root.
public struct SyncMarker: Codable, Hashable, Sendable {
    public var format: Int
    public var created: String
    public var by: String

    public static let currentFormat = 1

    public init(format: Int = SyncMarker.currentFormat, created: String, by: String) {
        self.format = format
        self.created = created
        self.by = by
    }
}

/// `devices/<device>.json`.
public struct DeviceInfo: Codable, Hashable, Sendable {
    public var device: String
    public var name: String
    public var kind: String
    public var lastSeen: String

    public init(device: String, name: String, kind: String, lastSeen: String) {
        self.device = device
        self.name = name
        self.kind = kind
        self.lastSeen = lastSeen
    }

    public var lastSeenDate: Date? { FonoDate.parse(lastSeen) }
}

/// `library/folders.<device>.json`: the whole ordered folder list as one stamped value.
public struct FolderList: Codable, Hashable, Sendable {
    public var names: [String]
    public var stamp: Stamp

    public init(names: [String], stamp: Stamp) {
        self.names = names
        self.stamp = stamp
    }
}

/// `waveform.json`: 600 bins of peaks, `[you, them]`, written by the audio's owner.
public struct Waveform: Codable, Hashable, Sendable {
    public var you: [Float]
    public var them: [Float]

    public init(you: [Float], them: [Float]) {
        self.you = you
        self.them = them
    }

    public init(from decoder: Decoder) throws {
        var c = try decoder.unkeyedContainer()
        you = try c.decode([Float].self)
        them = try c.decode([Float].self)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.unkeyedContainer()
        try c.encode(you)
        try c.encode(them)
    }

    /// The louder of the two channels per bin, for a one-line waveform.
    public var combined: [Float] {
        zip(you, them).map { max($0, $1) }
    }
}

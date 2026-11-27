import CryptoKit
import Foundation

public enum MirrorError: LocalizedError, Equatable {
    case newerFormat(Int)
    case unreadable(String)

    public var errorDescription: String? {
        switch self {
        case .newerFormat: return "Update Fono on this iPhone to keep syncing."
        case .unreadable(let detail): return "Fono could not read the iCloud folder: \(detail)"
        }
    }
}

/// Reads and writes the iCloud mirror described in docs/SYNC.md. Every call is synchronous file
/// work; the app runs them off the main thread. The store only ever writes files that carry this
/// device's id (plus the tombstone and format marker), so it can never conflict with the Mac.
public final class MirrorStore: @unchecked Sendable {
    public let root: URL
    public let device: String
    public let files: CoordinatedFiles

    public init(root: URL, device: String, files: CoordinatedFiles = CoordinatedFiles()) {
        precondition(DeviceID.isValid(device), "bad device id \(device)")
        self.root = root
        self.device = device
        self.files = files
    }

    // MARK: Paths

    public var callsFolder: URL { root.appendingPathComponent("calls", isDirectory: true) }
    public var libraryFolder: URL { root.appendingPathComponent("library", isDirectory: true) }
    public var devicesFolder: URL { root.appendingPathComponent("devices", isDirectory: true) }
    public var markerURL: URL { root.appendingPathComponent("fono-sync.json") }

    public func callFolder(_ id: String) -> URL { callsFolder.appendingPathComponent(id, isDirectory: true) }
    public func audioURL(_ id: String) -> URL { callFolder(id).appendingPathComponent("audio.m4a") }

    // MARK: The pass

    /// One pass: reads every call folder, asks iCloud for whatever has not arrived, merges, and
    /// returns what the app should show. `previous` supplies transcripts that are not here yet.
    public func scan(previous: LibrarySnapshot? = nil) throws -> LibrarySnapshot {
        try checkMarker()
        var waiting = 0
        var calls: [CallEntry] = []
        var transcripts: [String: StoredTranscript] = [:]
        var records: [CallRecord] = []

        let folders = (try? files.list(callsFolder)) ?? []
        for folder in folders where !folder.lastPathComponent.hasPrefix(".") {
            guard let read = try? readCall(folder.lastPathComponent) else { continue }
            waiting += read.waiting
            guard read.tombstone == nil else {
                cleanUpAfterDeletion(read)
                continue
            }
            guard let merged = read.merged else { continue }
            records.append(merged.merged)
            if merged.publish {
                try? publish(merged.merged)
            }
            let id = merged.merged.id
            var shown = merged.merged
            shown.writer = "" // which file it came from means nothing once merged, and is not saved
            var entry = CallEntry(
                record: shown,
                audio: read.audio,
                transcript: .none,
                hasOwnRecord: read.own != nil,
                hasWaveform: read.files["waveform.json"]?.isLocal == true
            )
            if let ref = merged.merged.transcript {
                let name = "transcript.\(ref.by).json"
                if let file = read.files[name], file.isLocal, let data = try? files.read(file.url), sha256(data) == ref.sha256,
                   let utterances = try? JSONDecoder().decode([Utterance].self, from: data) {
                    transcripts[id] = StoredTranscript(sha256: ref.sha256, utterances: utterances)
                    entry.transcript = .ready
                } else {
                    if let cached = previous?.transcripts[id] {
                        transcripts[id] = cached
                        if cached.sha256 == ref.sha256 { entry.transcript = .ready }
                    }
                    if entry.transcript != .ready {
                        entry.transcript = .waiting
                        if read.files[name] == nil || read.files[name]?.isLocal == true { waiting += 1 }
                    }
                }
                // Adopting another device's newer transcript: this device drops its own file.
                if ref.by != device, let mine = read.files["transcript.\(device).json"], mine.isLocal {
                    try? remove(mine.url)
                }
            }
            calls.append(entry)
        }

        let lists = readFolderLists()
        waiting += lists.waiting
        let devices = readDevices()
        waiting += devices.waiting

        return LibrarySnapshot(
            calls: calls.sorted { $0.createdDate > $1.createdDate },
            folders: FolderMerge.names(lists: lists.lists, calls: records),
            devices: devices.devices.sorted { $0.device < $1.device },
            transcripts: transcripts,
            waiting: waiting,
            scannedAt: Date()
        )
    }

    struct CallRead {
        var id: String
        var files: [String: MirrorFile]
        var own: CallRecord?
        var remotes: [CallRecord]
        var tombstone: Tombstone?
        var merged: Merge.Result?
        var audio: AudioPresence
        var waiting: Int
    }

    func readCall(_ id: String) throws -> CallRead {
        var byName: [String: MirrorFile] = [:]
        for listed in try files.list(callFolder(id)) {
            let (name, file) = MirrorFile.classify(listed)
            if byName[name]?.isLocal == true { continue }
            byName[name] = file
        }
        var waiting = 0
        var own: CallRecord?
        var remotes: [CallRecord] = []
        var tombstone: Tombstone?
        let decoder = JSONDecoder()

        for (name, file) in byName {
            let isMetadata = name == "deleted.json" || name == "waveform.json"
                || (name.hasPrefix("call.") && name.hasSuffix(".json"))
                || (name.hasPrefix("transcript.") && name.hasSuffix(".json"))
            if isMetadata, !file.isLocal {
                try? FileManager.default.startDownloadingUbiquitousItem(at: file.url)
                waiting += 1
            }
            if name == "deleted.json" {
                // Present means deleted, even before its contents arrive.
                tombstone = file.isLocal
                    ? ((try? decoder.decode(Tombstone.self, from: files.read(file.url))) ?? Tombstone(deletedAt: "", by: "", title: nil))
                    : Tombstone(deletedAt: "", by: "", title: nil)
                continue
            }
            guard file.isLocal, let writer = Self.writer(of: name, kind: "call") else { continue }
            guard var record = try? decoder.decode(CallRecord.self, from: files.read(file.url)), record.id == id else { continue }
            record.writer = writer
            if writer == device { own = record } else { remotes.append(record) }
        }

        let merged: Merge.Result? = (own == nil && remotes.isEmpty) ? nil : Merge.merge(local: own, remotes: remotes)
        let audio: AudioPresence = {
            guard merged?.merged.hasAudio != false, let file = byName["audio.m4a"] else { return .none }
            return file.isLocal ? .local : .inCloud
        }()
        return CallRead(id: id, files: byName, own: own, remotes: remotes, tombstone: tombstone, merged: merged, audio: audio, waiting: waiting)
    }

    /// `call.mac-3f9a2c.json` -> `mac-3f9a2c`, for a valid device id only.
    static func writer(of name: String, kind: String) -> String? {
        let prefix = kind + "."
        guard name.hasPrefix(prefix), name.hasSuffix(".json") else { return nil }
        let id = String(name.dropFirst(prefix.count).dropLast(".json".count))
        return DeviceID.isValid(id) ? id : nil
    }

    private func checkMarker() throws {
        guard let data = try? files.read(markerURL) else { return }
        guard let marker = try? JSONDecoder().decode(SyncMarker.self, from: data) else {
            throw MirrorError.unreadable("fono-sync.json is damaged")
        }
        if marker.format > SyncMarker.currentFormat { throw MirrorError.newerFormat(marker.format) }
    }

    private func readFolderLists() -> (lists: [FolderList], waiting: Int) {
        var lists: [FolderList] = []
        var waiting = 0
        for listed in (try? files.list(libraryFolder)) ?? [] {
            let (name, file) = MirrorFile.classify(listed)
            guard Self.writer(of: name, kind: "folders") != nil else { continue }
            guard file.isLocal else {
                try? FileManager.default.startDownloadingUbiquitousItem(at: file.url)
                waiting += 1
                continue
            }
            if let list = try? JSONDecoder().decode(FolderList.self, from: files.read(file.url)) { lists.append(list) }
        }
        return (lists, waiting)
    }

    private func readDevices() -> (devices: [DeviceInfo], waiting: Int) {
        var devices: [DeviceInfo] = []
        var waiting = 0
        for listed in (try? files.list(devicesFolder)) ?? [] {
            let (name, file) = MirrorFile.classify(listed)
            guard name.hasSuffix(".json"), DeviceID.isValid(String(name.dropLast(5))) else { continue }
            guard file.isLocal else {
                try? FileManager.default.startDownloadingUbiquitousItem(at: file.url)
                waiting += 1
                continue
            }
            if let info = try? JSONDecoder().decode(DeviceInfo.self, from: files.read(file.url)) { devices.append(info) }
        }
        return (devices, waiting)
    }

    // MARK: Edits

    /// Pins or unpins a call. Returns the merged call after the edit.
    @discardableResult
    public func setPinned(_ pinned: Bool, call id: String, at date: Date = Date()) throws -> CallRecord {
        try edit(id, at: date) { record in
            record.pinned = pinned
            return ["pinned"]
        }
    }

    /// Files a call in a folder, or takes it out of any with nil.
    @discardableResult
    public func setFolder(_ folder: String?, call id: String, at date: Date = Date()) throws -> CallRecord {
        let cleaned = folder?.trimmingCharacters(in: .whitespacesAndNewlines)
        return try edit(id, at: date) { record in
            record.folder = (cleaned?.isEmpty ?? true) ? nil : cleaned
            return ["folder"]
        }
    }

    /// Applies an edit on top of the latest merged view of the call and publishes this device's
    /// record for it.
    public func edit(_ id: String, at date: Date = Date(), change: (inout CallRecord) -> [String]) throws -> CallRecord {
        let read = try readCall(id)
        guard read.tombstone == nil, let merged = read.merged else {
            throw MirrorError.unreadable("that call is no longer in iCloud")
        }
        let edited = Merge.edit(merged.merged, device: device, at: date, change: change)
        try publish(edited)
        return edited
    }

    /// Saves the ordered folder list as this device's `folders.<device>.json`.
    public func saveFolders(_ names: [String], at date: Date = Date()) throws {
        var seen: [String] = []
        for name in names.map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) }) where !name.isEmpty {
            if !seen.contains(where: { $0.caseInsensitiveCompare(name) == .orderedSame }) { seen.append(name) }
        }
        let current = FolderMerge.winning(readFolderLists().lists)
        var stamp = Stamp(date: date, by: device)
        if let old = current?.stamp, !stamp.isNewer(than: old) {
            stamp = Stamp(date: old.date.addingTimeInterval(0.001), by: device)
        }
        let list = FolderList(names: seen, stamp: stamp)
        try files.write(Self.encode(list), to: libraryFolder.appendingPathComponent("folders.\(device).json"))
    }

    /// Writes `devices/<device>.json` when the last one is older than `every` (so a pass does not
    /// churn iCloud), or when the name changed.
    public func touchDevice(name: String, now: Date = Date(), every: TimeInterval = 15 * 60) throws {
        let url = devicesFolder.appendingPathComponent("\(device).json")
        if let data = try? files.read(url), let info = try? JSONDecoder().decode(DeviceInfo.self, from: data),
           info.name == name, let seen = info.lastSeenDate, now.timeIntervalSince(seen) < every {
            return
        }
        let info = DeviceInfo(device: device, name: name, kind: "iphone", lastSeen: FonoDate.format(now))
        try files.write(Self.encode(info), to: url)
    }

    func publish(_ record: CallRecord) throws {
        try files.write(Self.encode(record), to: callFolder(record.id).appendingPathComponent("call.\(device).json"))
    }

    // MARK: Deleting

    /// After a tombstone: remove only what this device wrote (docs/SYNC.md, "Deleting").
    private func cleanUpAfterDeletion(_ read: CallRead) {
        var mine = ["call.\(device).json", "transcript.\(device).json"]
        if read.own?.audioOwner == device || read.remotes.first?.audioOwner == device {
            mine += ["audio.m4a", "waveform.json"]
        }
        for name in mine {
            if let file = read.files[name] { try? remove(file.url) }
        }
    }

    private func remove(_ url: URL) throws {
        var result: Result<Void, Error> = .success(())
        var coordError: NSError?
        NSFileCoordinator().coordinate(writingItemAt: url, options: [.forDeleting], error: &coordError) { actual in
            result = Result { try FileManager.default.removeItem(at: actual) }
        }
        if let coordError { throw coordError }
        try result.get()
    }

    // MARK: Audio and waveform

    public func waveform(_ id: String) -> Waveform? {
        guard let data = try? files.read(callFolder(id).appendingPathComponent("waveform.json")) else { return nil }
        return try? JSONDecoder().decode(Waveform.self, from: data)
    }

    // MARK: Helpers

    static func encode<T: Encodable>(_ value: T) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(value)
    }
}

public func sha256(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

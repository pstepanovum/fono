import Foundation

/// The phone's writes beyond pins and folders: its own recordings, transcripts, renames, speakers
/// and deletions. Each one writes only files tagged with this device's id, plus `deleted.json`.
extension MirrorStore {
    /// Whether the mirror has a folder for this call id (for picking a new id without a clash).
    public func hasCall(_ id: String) -> Bool {
        FileManager.default.fileExists(atPath: callFolder(id).path)
    }

    // MARK: Recordings

    /// Puts a phone recording in the mirror: `audio.m4a` first, then `waveform.json`, then this
    /// phone's `call.<device>.json` with `status: transcribing`, so a reader that sees the record
    /// finds the audio beside it. Safe to run again: unchanged files are not rewritten and an
    /// existing record keeps its stamps.
    @discardableResult
    public func publishRecording(_ call: LocalCall, audio: URL, waveform: Waveform?, at date: Date = Date()) throws -> CallRecord {
        let folder = callFolder(call.id)
        try files.makeFolder(folder)
        if FileManager.default.fileExists(atPath: folder.appendingPathComponent("deleted.json").path) {
            throw MirrorError.unreadable("that call was deleted on another device")
        }
        let bytes = (try? audio.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? nil
        let destination = audioURL(call.id)
        let existing = (try? destination.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? nil
        if existing == nil || existing != bytes {
            try files.copy(audio, to: destination)
        }
        if let waveform {
            try files.write(Self.encode(waveform), to: folder.appendingPathComponent("waveform.json"))
        }
        if let read = try? readCall(call.id), let own = read.own {
            return own
        }
        let stamp = Stamp(date: date, by: device)
        let record = CallRecord(
            id: call.id, origin: device, audioOwner: device, createdAt: call.createdAt,
            durationSecs: (call.durationSecs * 100).rounded() / 100, status: .transcribing, hasAudio: true,
            audioBytes: bytes, hasVideo: false, title: call.title, folder: call.folder, pinned: call.pinned,
            speakers: [:], transcript: nil,
            stamps: ["title": stamp, "folder": stamp, "pinned": stamp], writer: device
        )
        try publish(record)
        return record
    }

    /// Publishes `transcript.<device>.json` and points this phone's record at it with
    /// `status: ready`. The file goes first, so the stamp never names a file that is not there.
    @discardableResult
    public func publishTranscript(_ utterances: [Utterance], call id: String, at date: Date = Date()) throws -> CallRecord {
        let data = try TranscriptEdit.encode(utterances)
        try files.write(data, to: callFolder(id).appendingPathComponent("transcript.\(device).json"))
        return try edit(id, at: date) { record in
            record.transcript = TranscriptRef(by: device, sha256: sha256(data), utterances: utterances.count)
            record.status = .ready
            return ["transcript"]
        }
    }

    /// Marks a phone recording as not transcribed (Deepgram refused the audio itself).
    @discardableResult
    public func markTranscriptionFailed(call id: String) throws -> CallRecord {
        try edit(id) { record in
            record.status = .failed
            return []
        }
    }

    /// Whether some device's transcript already won for this call (the Mac got there first).
    public func hasTranscript(call id: String) -> Bool {
        (try? readCall(id))?.merged?.merged.transcript != nil
    }

    // MARK: Renames and speakers

    @discardableResult
    public func rename(_ title: String, call id: String, at date: Date = Date()) throws -> CallRecord {
        let clean = String(title.trimmingCharacters(in: .whitespacesAndNewlines).prefix(200))
        return try edit(id, at: date) { record in
            record.title = clean
            return ["title"]
        }
    }

    /// Names a speaker, or with nil or an empty name gives them back their default name. The
    /// removal is a stamped null, so an older file cannot bring the old name back.
    @discardableResult
    public func renameSpeaker(_ key: String, to name: String?, call id: String, at date: Date = Date()) throws -> CallRecord {
        let clean = name?.trimmingCharacters(in: .whitespacesAndNewlines)
        let value: String? = (clean?.isEmpty ?? true) ? nil : String(clean!.prefix(80))
        return try edit(id, at: date) { record in
            record.speakers[key] = .some(value)
            return ["speakers.\(key)"]
        }
    }

    /// Joins two speakers the way the Mac's merge_speakers does: `from`'s lines become `into`'s,
    /// this phone publishes the changed transcript, and `from`'s name is removed.
    @discardableResult
    public func mergeSpeakers(from: String, into: String, utterances: [Utterance], call id: String, at date: Date = Date()) throws -> CallRecord {
        let merged = TranscriptEdit.mergeSpeakers(utterances, from: from, into: into)
        let data = try TranscriptEdit.encode(merged)
        try files.write(data, to: callFolder(id).appendingPathComponent("transcript.\(device).json"))
        return try edit(id, at: date) { record in
            record.transcript = TranscriptRef(by: device, sha256: sha256(data), utterances: merged.count)
            record.speakers[from] = .some(nil)
            return ["transcript", "speakers.\(from)"]
        }
    }

    // MARK: Deleting

    /// Writes `deleted.json`, then removes this phone's own files from the call's folder (and the
    /// audio when this phone recorded it). Other devices remove theirs when they see the tombstone.
    public func delete(call id: String, title: String?, at date: Date = Date()) throws {
        let read = try? readCall(id)
        let stone = Tombstone(deletedAt: FonoDate.format(date), by: device, title: title)
        try files.write(Self.encode(stone), to: callFolder(id).appendingPathComponent("deleted.json"))
        if let read { cleanUpAfterDeletion(read) }
    }
}

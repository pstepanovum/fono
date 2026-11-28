import AVFoundation
import XCTest
@testable import FonoKit

final class RecordingTests: XCTestCase {
    private let phone = "iphone-123456"
    private let newYork = TimeZone(identifier: "America/New_York")!

    private func scratchFolder() throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("fono-rec-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return dir
    }

    // MARK: Ids and the local library

    func testCallIDsMatchTheMacAndAvoidClashes() {
        let at = date("2026-11-26T14:05:09.400Z")
        XCTAssertEqual(CallID.base(for: at, timeZone: newYork), "2026-11-26 09.05.09")
        let taken: Set = ["2026-11-26 09.05.09", "2026-11-26 09.05.09 (2)"]
        XCTAssertEqual(CallID.make(for: at, timeZone: newYork) { taken.contains($0) }, "2026-11-26 09.05.09 (3)")
        XCTAssertEqual(CallID.defaultTitle(for: at, timeZone: newYork), "Recording, Nov 26, 9:05 AM")
    }

    func testLocalLibraryKeepsRecordingsUntilRemoved() throws {
        let library = LocalLibrary(root: try scratchFolder())
        let at = date("2026-11-26T14:05:09Z")
        let first = try library.create(at: at, timeZone: newYork)
        let second = try library.create(at: at, timeZone: newYork) { $0 == "2026-11-26 09.05.09 (2)" }
        XCTAssertEqual(first.id, "2026-11-26 09.05.09")
        XCTAssertEqual(second.id, "2026-11-26 09.05.09 (3)", "clear of this library and of the mirror")
        XCTAssertEqual(first.stage, .recording)

        library.update(first.id) { $0.stage = .saved; $0.durationSecs = 12 }
        XCTAssertEqual(library.load(first.id)?.stage, .saved)
        XCTAssertEqual(library.all().count, 2)
        try library.remove(first.id)
        XCTAssertNil(library.load(first.id))
        XCTAssertFalse(LocalCall(id: "a", createdAt: "", title: "", stage: .published, transcription: .pending).isSettled)
        XCTAssertTrue(LocalCall(id: "a", createdAt: "", title: "", stage: .published, transcription: .leftToMac).isSettled)
    }

    // MARK: Waveform

    func testPeaksFillSixHundredBinsOnTheirSide() {
        let samples = (0..<6000).map { i in Float(i % 10 == 0 ? -0.5 : 0.1) }
        let peaks = WaveformBuilder.peaks(samples)
        XCTAssertEqual(peaks.count, 600)
        XCTAssertEqual(peaks[0], 0.5)
        let wave = WaveformBuilder.waveform(fromPeaks: peaks)
        XCTAssertEqual(wave.you, [Float](repeating: 0, count: 600))
        let json = try! JSONEncoder().encode(wave)
        XCTAssertTrue(String(decoding: json, as: UTF8.self).hasPrefix("[["), "the Mac reads [you, them]")
    }

    func testWaveformFromAFile() throws {
        let url = try scratchFolder().appendingPathComponent("tone.wav")
        let format = AVAudioFormat(standardFormatWithSampleRate: 16_000, channels: 1)!
        do {
            let file = try AVAudioFile(forWriting: url, settings: [
                AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1,
                AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
            ])
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 16_000)!
            buffer.frameLength = 16_000
            for i in 0..<16_000 { buffer.floatChannelData![0][i] = i < 8_000 ? 0 : 0.6 * sin(Float(i) * 0.3) }
            try file.write(from: buffer)
        }
        let wave = try WaveformBuilder.fromFile(url)
        XCTAssertEqual(wave.them.count, 600)
        XCTAssertEqual(wave.them[10], 0, "silent first half")
        XCTAssertGreaterThan(wave.them[500], 0.5)
        XCTAssertEqual(WaveformBuilder.duration(url), 1, accuracy: 0.01)
    }

    // MARK: Deepgram

    func testDeepgramRequestMatchesTheMacWithoutMultichannel() {
        let request = DeepgramClient.request(key: " k ", language: "multi")
        let items = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)!.queryItems!
        let query = Dictionary(uniqueKeysWithValues: items.map { ($0.name, $0.value ?? "") })
        XCTAssertEqual(query["model"], "nova-3")
        XCTAssertEqual(query["language"], "multi")
        XCTAssertEqual(query["diarize"], "true")
        XCTAssertEqual(query["utterances"], "true")
        XCTAssertEqual(query["utt_split"], "1.1")
        XCTAssertNil(query["multichannel"])
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Token k")
        XCTAssertEqual(request.httpMethod, "POST")
    }

    func testDeepgramAnswerPutsEveryVoiceOnChannelOne() throws {
        let body = """
        {"results":{"channels":[],"utterances":[
          {"start":4.2,"end":5.0,"channel":0,"speaker":1,"transcript":" Sounds good. "},
          {"start":0.5,"end":3.9,"channel":0,"speaker":0,"transcript":"Shall we start?"},
          {"start":5.1,"end":5.3,"channel":0,"speaker":0,"transcript":"  "}
        ]}}
        """
        let utterances = try DeepgramClient.parse(Data(body.utf8))
        XCTAssertEqual(utterances, [
            Utterance(start: 0.5, end: 3.9, channel: 1, speaker: 0, text: "Shall we start?"),
            Utterance(start: 4.2, end: 5.0, channel: 1, speaker: 1, text: "Sounds good."),
        ])
        XCTAssertEqual(try DeepgramClient.parse(Data(#"{"results":{}}"#.utf8)), [])
        XCTAssertThrowsError(try DeepgramClient.parse(Data("nope".utf8)))
    }

    func testDeepgramFailuresSayWhetherToRetry() {
        XCTAssertEqual(DeepgramClient.failure(status: 401, body: Data()), .keyRefused)
        XCTAssertTrue(DeepgramClient.failure(status: 503, body: Data()).isTemporary)
        XCTAssertTrue(DeepgramClient.failure(status: 429, body: Data()).isTemporary)
        let bad = DeepgramClient.failure(status: 400, body: Data(#"{"err_msg":"Bad audio"}"#.utf8))
        XCTAssertEqual(bad, .rejected(400, "Bad audio"))
        XCTAssertFalse(bad.isTemporary)
    }

    // MARK: Speakers

    func testMergingSpeakersMovesTheirLines() {
        let lines = [
            Utterance(start: 0, end: 1, channel: 1, speaker: 0, text: "a"),
            Utterance(start: 1, end: 2, channel: 1, speaker: 2, text: "b"),
            Utterance(start: 2, end: 3, channel: 1, speaker: 1, text: "c"),
        ]
        let merged = TranscriptEdit.mergeSpeakers(lines, from: "1:2", into: "1:0")
        XCTAssertEqual(merged.map(\.speakerKey), ["1:0", "1:0", "1:1"])
        XCTAssertEqual(TranscriptEdit.mergeSpeakers(lines, from: "1:2", into: "1:2"), lines)
        XCTAssertEqual(TranscriptEdit.mergeSpeakers(lines, from: "bad", into: "1:0"), lines)
    }

    // MARK: The mirror

    private func recordedCall(in mirror: URL) throws -> (MirrorStore, LocalLibrary, LocalCall) {
        let library = LocalLibrary(root: try scratchFolder())
        var call = try library.create(at: date("2026-11-26T20:00:00Z"), timeZone: newYork)
        call.durationSecs = 61.237
        call.stage = .saved
        try library.save(call)
        try Data(repeating: 7, count: 4096).write(to: library.audioURL(call.id))
        let store = MirrorStore(root: mirror, device: phone)
        return (store, library, call)
    }

    func testPublishingARecordingWritesAudioThenARecordTheMacCanAdopt() throws {
        let mirror = try scratchMirror(self)
        let (store, library, call) = try recordedCall(in: mirror)
        let wave = WaveformBuilder.waveform(fromPeaks: [Float](repeating: 0.25, count: 600))
        try store.publishRecording(call, audio: library.audioURL(call.id), waveform: wave, at: date("2026-11-26T20:01:00Z"))

        let folder = mirror.appendingPathComponent("calls/\(call.id)")
        XCTAssertEqual(try Data(contentsOf: folder.appendingPathComponent("audio.m4a")).count, 4096)
        XCTAssertEqual(try JSONDecoder().decode(Waveform.self, from: Data(contentsOf: folder.appendingPathComponent("waveform.json"))), wave)
        let json = try JSONSerialization.jsonObject(with: Data(contentsOf: folder.appendingPathComponent("call.\(phone).json"))) as! [String: Any]
        XCTAssertEqual(json["origin"] as? String, phone)
        XCTAssertEqual(json["audioOwner"] as? String, phone)
        XCTAssertEqual(json["status"] as? String, "transcribing")
        XCTAssertEqual(json["hasAudio"] as? Bool, true)
        XCTAssertEqual(json["audioBytes"] as? Int, 4096)
        XCTAssertEqual(json["durationSecs"] as? Double, 61.24)
        XCTAssertTrue(json["folder"] is NSNull, "folder is an explicit null")
        XCTAssertEqual(json["title"] as? String, "Recording, Nov 26, 3:00 PM")
        XCTAssertEqual(Set((json["stamps"] as! [String: Any]).keys), ["title", "folder", "pinned"])

        // Running it again changes nothing.
        let before = try Data(contentsOf: folder.appendingPathComponent("call.\(phone).json"))
        try store.publishRecording(call, audio: library.audioURL(call.id), waveform: wave, at: date("2026-11-26T20:09:00Z"))
        XCTAssertEqual(try Data(contentsOf: folder.appendingPathComponent("call.\(phone).json")), before)

        let snap = try store.scan()
        let entry = try XCTUnwrap(snap.call(call.id))
        XCTAssertEqual(entry.record.status, .transcribing)
        XCTAssertEqual(entry.audio, .local)
        XCTAssertTrue(entry.hasOwnRecord)
        XCTAssertTrue(store.hasCall(call.id))
    }

    func testPublishingATranscriptNamesItsExactBytes() throws {
        let mirror = try scratchMirror(self)
        let (store, library, call) = try recordedCall(in: mirror)
        try store.publishRecording(call, audio: library.audioURL(call.id), waveform: nil)
        XCTAssertFalse(store.hasTranscript(call: call.id))
        let lines = [Utterance(start: 0.5, end: 2, channel: 1, speaker: 0, text: "Hello there."),
                     Utterance(start: 2.5, end: 4, channel: 1, speaker: 1, text: "Hi.")]
        let record = try store.publishTranscript(lines, call: call.id)
        XCTAssertEqual(record.status, .ready)

        let file = mirror.appendingPathComponent("calls/\(call.id)/transcript.\(phone).json")
        let bytes = try Data(contentsOf: file)
        XCTAssertEqual(record.transcript, TranscriptRef(by: phone, sha256: sha256(bytes), utterances: 2))
        XCTAssertEqual(try JSONDecoder().decode([Utterance].self, from: bytes), lines)

        let snap = try store.scan()
        XCTAssertEqual(snap.call(call.id)?.transcript, .ready)
        XCTAssertEqual(snap.call(call.id)?.record.status, .ready)
        XCTAssertEqual(snap.utterances(call.id), lines)
        XCTAssertTrue(store.hasTranscript(call: call.id))
    }

    func testRenamesAndSpeakerEditsSyncAsStampedFields() throws {
        let mirror = try scratchMirror(self)
        let store = MirrorStore(root: mirror, device: phone)
        let id = "2026-11-24 10.15.02"
        try store.rename("  Pilot debrief  ", call: id, at: date("2026-11-27T10:00:00Z"))
        try store.renameSpeaker("1:0", to: "", call: id, at: date("2026-11-27T10:00:01Z"))
        try store.renameSpeaker("1:1", to: "Sam", call: id, at: date("2026-11-27T10:00:02Z"))

        var snap = try store.scan()
        var call = try XCTUnwrap(snap.call(id))
        XCTAssertEqual(call.title, "Pilot debrief")
        XCTAssertEqual(call.record.speakerNames, ["1:1": "Sam"], "an emptied name is removed")
        XCTAssertNotNil(call.record.stamps["speakers.1:0"], "the removal carries a stamp")

        let lines = snap.utterances(id)
        let keys = Set(lines.map(\.speakerKey))
        XCTAssertTrue(keys.contains("1:1"))
        try store.mergeSpeakers(from: "1:1", into: "0:0", utterances: lines, call: id, at: date("2026-11-27T10:00:03Z"))
        snap = try store.scan(previous: snap)
        call = try XCTUnwrap(snap.call(id))
        XCTAssertFalse(snap.utterances(id).contains { $0.speakerKey == "1:1" })
        XCTAssertEqual(snap.utterances(id).count, lines.count)
        XCTAssertEqual(call.record.transcript?.by, phone)
        XCTAssertNil(call.record.speakerNames["1:1"])
        XCTAssertEqual(call.transcript, .ready)
    }

    func testDeletingWritesATombstoneAndRemovesOnlyOwnFiles() throws {
        let mirror = try scratchMirror(self)
        let (store, library, call) = try recordedCall(in: mirror)
        try store.publishRecording(call, audio: library.audioURL(call.id), waveform: WaveformBuilder.waveform(fromPeaks: [0.1]))
        try store.delete(call: call.id, title: call.title)
        let folder = mirror.appendingPathComponent("calls/\(call.id)")
        let left = try FileManager.default.contentsOfDirectory(atPath: folder.path)
        XCTAssertEqual(left, ["deleted.json"], "the phone owned the audio, so it goes too")
        XCTAssertNil(try store.scan().call(call.id))

        // A Mac call: only the phone's own record goes; the Mac's files stay for the Mac to remove.
        let macCall = "2026-11-24 10.15.02"
        try store.setPinned(false, call: macCall)
        try store.delete(call: macCall, title: nil)
        let macFolder = mirror.appendingPathComponent("calls/\(macCall)")
        let names = Set(try FileManager.default.contentsOfDirectory(atPath: macFolder.path))
        XCTAssertTrue(names.contains("deleted.json"))
        XCTAssertTrue(names.contains("audio.m4a"))
        XCTAssertTrue(names.contains("call.\(sampleMac).json"))
        XCTAssertFalse(names.contains("call.\(phone).json"))
        let stone = try JSONDecoder().decode(Tombstone.self, from: Data(contentsOf: macFolder.appendingPathComponent("deleted.json")))
        XCTAssertEqual(stone.by, phone)
    }
}

import XCTest
@testable import FonoKit

final class MergeFixtureTests: XCTestCase {
    /// Every case in sync-fixtures/merge/, the same files the Mac's `shared_fixtures` test reads.
    func testSharedFixtures() throws {
        struct Case: Decodable {
            var description: String
            var local: Fields
            var remotes: [Fields]
            var expected: Fields
        }
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: Repo.mergeFixtures.path) else {
            throw XCTSkip("no shared fixtures at \(Repo.mergeFixtures.path)")
        }
        var seen = 0
        for name in names.sorted() where name.hasSuffix(".json") {
            let data = try Data(contentsOf: Repo.mergeFixtures.appendingPathComponent(name))
            let c = try JSONDecoder().decode(Case.self, from: data)
            XCTAssertEqual(Merge.merge(local: c.local, remotes: c.remotes), c.expected, "\(name): \(c.description)")
            seen += 1
        }
        XCTAssertGreaterThanOrEqual(seen, 5, "expected the shared merge cases")
    }

    func testOrderDoesNotMatter() {
        let a: Fields = ["title": Field(value: .string("A"), stamp: Stamp(at: "2026-11-20T10:00:00.000Z", by: "mac-aaaaaa")),
                         "pinned": Field(value: .bool(true), stamp: Stamp(at: "2026-11-20T10:09:00.000Z", by: "mac-aaaaaa"))]
        let b: Fields = ["title": Field(value: .string("B"), stamp: Stamp(at: "2026-11-20T10:05:00.000Z", by: "iphone-bbbbbb"))]
        XCTAssertEqual(Merge.merge(local: a, remotes: [b]), Merge.merge(local: b, remotes: [a]))
    }
}

final class StampTests: XCTestCase {
    func testParsesBothWriters() {
        let mac = FonoDate.parse("2026-11-13T09:05:10.680174-05:00")!
        let phone = FonoDate.parse("2026-11-13T14:05:10.680Z")!
        XCTAssertEqual(mac.timeIntervalSince(phone), 0.000174, accuracy: 0.00001)
        XCTAssertNotNil(FonoDate.parse("2026-11-20T10:00:00Z"))
        XCTAssertNil(FonoDate.parse("yesterday"))
    }

    func testFormatsMilliseconds() {
        XCTAssertEqual(FonoDate.format(date("2026-11-16T16:30:02.114Z")), "2026-11-16T16:30:02.114Z")
    }

    func testNewestWinsThenGreaterDevice() {
        let early = Stamp(at: "2026-11-20T10:00:00.000Z", by: "mac-aaaaaa")
        let late = Stamp(at: "2026-11-20T10:00:00.001Z", by: "iphone-bbbbbb")
        XCTAssertTrue(late.isNewer(than: early))
        let tie = Stamp(at: "2026-11-20T10:00:00.000Z", by: "iphone-bbbbbb")
        XCTAssertTrue(early.isNewer(than: tie), "mac- > iphone- as strings")
        XCTAssertFalse(early.isNewer(than: early))
    }

    func testDeviceIDs() {
        XCTAssertTrue(DeviceID.isValid("mac-3f9a2c"))
        XCTAssertTrue(DeviceID.isValid(DeviceID.makeIPhone()))
        for bad in ["mac-3F9A2C", "ipad-123456", "mac-12345", "mac-1234567", "mac-12345g", "../etc", "iphone-12345/"] {
            XCTAssertFalse(DeviceID.isValid(bad), bad)
        }
    }
}

final class CallMergeTests: XCTestCase {
    func record(_ writer: String, title: String, at: String, by: String? = nil, status: CallStatus = .ready, transcript: (String, String)? = nil) -> CallRecord {
        var stamps = ["title": Stamp(at: at, by: by ?? writer)]
        var ref: TranscriptRef?
        if let transcript {
            ref = TranscriptRef(by: transcript.0, sha256: "sha-\(transcript.0)", utterances: 3)
            stamps["transcript"] = Stamp(at: transcript.1, by: transcript.0)
        }
        return CallRecord(id: "2026-11-20 10.00.00", origin: "mac-aaaaaa", audioOwner: "mac-aaaaaa", createdAt: "2026-11-20T10:00:00.000Z",
                          durationSecs: 60, status: status, hasAudio: true, audioBytes: 1000, hasVideo: true, title: title,
                          folder: nil, pinned: false, speakers: [:], transcript: ref, stamps: stamps, writer: writer)
    }

    func testFixedFieldsComeFromTheOrigin() {
        var phone = record("iphone-bbbbbb", title: "Renamed", at: "2026-11-20T11:00:00.000Z")
        phone.durationSecs = 1 // a phone that got this wrong must not override the origin
        let mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z")
        let result = Merge.merge(local: phone, remotes: [mac])
        XCTAssertEqual(result.merged.title, "Renamed")
        XCTAssertEqual(result.merged.durationSecs, 60)
        XCTAssertTrue(result.merged.hasVideo)
        XCTAssertEqual(result.merged.writer, "iphone-bbbbbb")
        XCTAssertTrue(result.publish, "the phone's own file had the wrong duration")
    }

    func testNothingToPublishWithoutAnOwnRecord() {
        let mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z")
        XCTAssertFalse(Merge.merge(local: nil, remotes: [mac]).publish)
    }

    func testNothingToPublishWhenUpToDate() {
        let mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z")
        var mine = mac
        mine.writer = "iphone-bbbbbb"
        XCTAssertFalse(Merge.merge(local: mine, remotes: [mac]).publish)
    }

    func testStatusFollowsTheWinningTranscript() {
        let phone = record("iphone-bbbbbb", title: "Call", at: "2026-11-20T10:00:00.000Z", status: .transcribing)
        let mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z", status: .ready, transcript: ("mac-aaaaaa", "2026-11-20T10:03:00.000Z"))
        let merged = Merge.merge(local: phone, remotes: [mac]).merged
        XCTAssertEqual(merged.status, .ready)
        XCTAssertEqual(merged.transcript?.by, "mac-aaaaaa")
    }

    func testSpeakerRemovalIsKeptAsNull() {
        var mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z")
        mac.speakers = ["1:0": nil, "1:1": "Lee"]
        mac.stamps["speakers.1:0"] = Stamp(at: "2026-11-20T10:06:00.000Z", by: "mac-aaaaaa")
        mac.stamps["speakers.1:1"] = Stamp(at: "2026-11-20T10:01:00.000Z", by: "mac-aaaaaa")
        var phone = record("iphone-bbbbbb", title: "Call", at: "2026-11-20T10:00:00.000Z", by: "mac-aaaaaa")
        phone.speakers = ["1:0": "Dana"]
        phone.stamps["speakers.1:0"] = Stamp(at: "2026-11-20T10:05:00.000Z", by: "iphone-bbbbbb")
        let merged = Merge.merge(local: phone, remotes: [mac]).merged
        XCTAssertEqual(merged.speakerNames, ["1:1": "Lee"])
        XCTAssertEqual(merged.speakers["1:0"], .some(nil), "the removal travels on as null")
        XCTAssertEqual(merged.stamps["speakers.1:0"]?.by, "mac-aaaaaa")
    }

    func testEditStampsNewerThanWhatItReplaces() {
        let mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z")
        // A phone whose clock is behind the Mac's.
        let edited = Merge.edit(mac, device: "iphone-bbbbbb", at: date("2026-11-20T09:00:00.000Z")) { r in
            r.title = "Mine"
            return ["title"]
        }
        XCTAssertEqual(edited.title, "Mine")
        XCTAssertTrue(edited.stamps["title"]!.isNewer(than: mac.stamps["title"]!))
        XCTAssertEqual(Merge.merge(local: edited, remotes: [mac]).merged.title, "Mine")
    }

    func testRecordRoundTripsThroughJSON() throws {
        var mac = record("mac-aaaaaa", title: "Call", at: "2026-11-20T10:00:00.000Z", transcript: ("mac-aaaaaa", "2026-11-20T10:03:00.000Z"))
        mac.speakers = ["1:0": nil, "1:1": "Lee"]
        let data = try MirrorStore.encode(mac)
        let text = String(decoding: data, as: UTF8.self)
        XCTAssertTrue(text.contains("\"1:0\" : null"), text)
        XCTAssertTrue(text.contains("\"folder\" : null"), text)
        var back = try JSONDecoder().decode(CallRecord.self, from: data)
        back.writer = mac.writer
        XCTAssertEqual(back, mac)
    }
}

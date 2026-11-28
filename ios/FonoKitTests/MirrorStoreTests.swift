import XCTest
@testable import FonoKit

final class MirrorStoreTests: XCTestCase {
    func testScanListsMergedCallsAndHidesDeleted() throws {
        let store = MirrorStore(root: try scratchMirror(self), device: "iphone-123456")
        let snap = try store.scan()
        XCTAssertEqual(snap.calls.map(\.id), [
            // 09:00 in New York is 14:00 UTC, later than the 11:30 UTC iPhone call.
            "2026-11-26 09.00.00", "2026-11-26 11.30.00", "2026-11-25 12.05.40", "2026-11-24 10.15.02", "2026-11-22 16.40.11",
        ], "newest first by the instant, the deleted call left out")
        XCTAssertNil(snap.call("2026-11-10 08.00.00"))

        let planning = try XCTUnwrap(snap.call("2026-11-22 16.40.11"))
        XCTAssertEqual(planning.title, "Weekly planning", "the phone's later rename wins")
        XCTAssertEqual(planning.record.folder, "Business")
        XCTAssertFalse(planning.hasOwnRecord)

        let pilot = try XCTUnwrap(snap.call("2026-11-24 10.15.02"))
        XCTAssertTrue(pilot.record.pinned)
        XCTAssertEqual(pilot.audio, .local)
        XCTAssertTrue(pilot.hasWaveform)
        XCTAssertEqual(pilot.transcript, .ready)
        XCTAssertEqual(snap.utterances(pilot.id).count, 6)
        XCTAssertEqual(pilot.record.speakerNames, ["1:0": "Dana Whitfield"])

        let coffee = try XCTUnwrap(snap.call("2026-11-25 12.05.40"))
        XCTAssertEqual(coffee.audio, .inCloud, "a .audio.m4a.icloud placeholder is audio still in iCloud")
        XCTAssertEqual(coffee.record.audioOwner, samplePhone)

        let standup = try XCTUnwrap(snap.call("2026-11-26 09.00.00"))
        XCTAssertEqual(standup.transcript, .waiting, "the stamp arrived before the file")
        XCTAssertEqual(standup.audio, .none)

        let hallway = try XCTUnwrap(snap.call("2026-11-26 11.30.00"))
        XCTAssertEqual(hallway.record.status, .transcribing)
        XCTAssertEqual(hallway.transcript, .none)

        XCTAssertEqual(snap.folders, ["Clients", "Business", "Personal"], "the Mac's list is newer")
        XCTAssertEqual(snap.devices.map(\.name), ["Test iPhone", "Studio MacBook Pro"])
        XCTAssertGreaterThanOrEqual(snap.waiting, 2, "the old phone's placeholder and the standup transcript")
        XCTAssertEqual(snap.ordered.first?.id, pilot.id, "pinned first")
    }

    func testPinningPublishesThisDevicesRecordOnly() throws {
        let mirror = try scratchMirror(self)
        let store = MirrorStore(root: mirror, device: "iphone-123456")
        let id = "2026-11-22 16.40.11"
        let macFile = mirror.appendingPathComponent("calls/\(id)/call.\(sampleMac).json")
        let before = try Data(contentsOf: macFile)

        try store.setPinned(true, call: id)
        let own = mirror.appendingPathComponent("calls/\(id)/call.iphone-123456.json")
        XCTAssertTrue(FileManager.default.fileExists(atPath: own.path))
        XCTAssertEqual(try Data(contentsOf: macFile), before, "never writes another device's file")

        let snap = try store.scan()
        let call = try XCTUnwrap(snap.call(id))
        XCTAssertTrue(call.record.pinned)
        XCTAssertEqual(call.title, "Weekly planning", "other fields keep their winners")
        XCTAssertTrue(call.hasOwnRecord)
        XCTAssertEqual(call.record.stamps["pinned"]?.by, "iphone-123456")

        // Seen from the Mac's side: its own record plus ours merge to pinned.
        let mac = try JSONDecoder().decode(CallRecord.self, from: before)
        var mine = try JSONDecoder().decode(CallRecord.self, from: Data(contentsOf: own))
        mine.writer = "iphone-123456"
        var macRecord = mac
        macRecord.writer = sampleMac
        XCTAssertTrue(Merge.merge(local: macRecord, remotes: [mine]).merged.pinned)
    }

    func testFilingAndUnfiling() throws {
        let store = MirrorStore(root: try scratchMirror(self), device: "iphone-123456")
        let id = "2026-11-25 12.05.40"
        try store.setFolder("  Personal ", call: id)
        XCTAssertEqual(try store.scan().call(id)?.record.folder, "Personal")
        try store.setFolder(nil, call: id)
        let snap = try store.scan()
        XCTAssertNil(snap.call(id)?.record.folder)
        XCTAssertTrue(snap.calls(inFolder: nil).contains { $0.id == id })
    }

    func testAFolderOnlyACallUsesStillShows() throws {
        let store = MirrorStore(root: try scratchMirror(self), device: "iphone-123456")
        try store.setFolder("Side projects", call: "2026-11-25 12.05.40")
        XCTAssertEqual(try store.scan().folders, ["Clients", "Business", "Personal", "Side projects"])
    }

    func testSavingFoldersBeatsTheCurrentList() throws {
        let mirror = try scratchMirror(self)
        let store = MirrorStore(root: mirror, device: "iphone-123456")
        // Even with a clock behind the Mac's stamp, the saved list is stamped newer.
        try store.saveFolders(["Personal", "clients", "Clients", " ", "Business"], at: date("2026-01-01T00:00:00.000Z"))
        XCTAssertEqual(try store.scan().folders, ["Personal", "clients", "Business"])
        XCTAssertTrue(FileManager.default.fileExists(atPath: mirror.appendingPathComponent("library/folders.iphone-123456.json").path))
    }

    func testEditingIdenticalContentWritesNothing() throws {
        let mirror = try scratchMirror(self)
        let files = CoordinatedFiles(staging: mirror.deletingLastPathComponent().appendingPathComponent("staging"))
        let url = mirror.appendingPathComponent("library/x.json")
        XCTAssertTrue(try files.write(Data("a".utf8), to: url))
        XCTAssertFalse(try files.write(Data("a".utf8), to: url))
        XCTAssertTrue(try files.write(Data("b".utf8), to: url))
        XCTAssertEqual(try files.read(url), Data("b".utf8))
    }

    func testOwnRecordIsRepublishedWhenBehind() throws {
        // The sample phone's own record for "Weekly planning" carries the Mac's older stamps for
        // other fields; after the Mac renames again, the phone's pass republishes its record.
        let mirror = try scratchMirror(self)
        let id = "2026-11-22 16.40.11"
        let macURL = mirror.appendingPathComponent("calls/\(id)/call.\(sampleMac).json")
        var mac = try JSONDecoder().decode(CallRecord.self, from: Data(contentsOf: macURL))
        mac.title = "Planning, week 48"
        mac.stamps["title"] = Stamp(at: "2026-11-24T09:00:00.000Z", by: sampleMac)
        try MirrorStore.encode(mac).write(to: macURL)

        let store = MirrorStore(root: mirror, device: samplePhone)
        XCTAssertEqual(try store.scan().call(id)?.title, "Planning, week 48")
        let own = try JSONDecoder().decode(CallRecord.self, from: Data(contentsOf: mirror.appendingPathComponent("calls/\(id)/call.\(samplePhone).json")))
        XCTAssertEqual(own.title, "Planning, week 48")
    }

    func testTranscriptKeptFromThePreviousPassWhileANewOneArrives() throws {
        let mirror = try scratchMirror(self)
        let store = MirrorStore(root: mirror, device: "iphone-123456")
        let id = "2026-11-24 10.15.02"
        let first = try store.scan()
        XCTAssertEqual(first.call(id)?.transcript, .ready)

        // The Mac retranscribes: its record names a new sha before the new file lands.
        let macURL = mirror.appendingPathComponent("calls/\(id)/call.\(sampleMac).json")
        var mac = try JSONDecoder().decode(CallRecord.self, from: Data(contentsOf: macURL))
        mac.transcript?.sha256 = String(repeating: "f", count: 64)
        mac.stamps["transcript"] = Stamp(at: "2026-11-26T10:00:00.000Z", by: sampleMac)
        try MirrorStore.encode(mac).write(to: macURL)

        let second = try store.scan(previous: first)
        XCTAssertEqual(second.call(id)?.transcript, .waiting)
        XCTAssertEqual(second.utterances(id).count, 6, "the old words stay readable meanwhile")
    }

    func testTombstoneRemovesOnlyThisDevicesFiles() throws {
        let mirror = try scratchMirror(self)
        let id = "2026-11-10 08.00.00"
        let folder = mirror.appendingPathComponent("calls/\(id)")
        let mine = folder.appendingPathComponent("call.\(samplePhone).json")
        try Data(contentsOf: folder.appendingPathComponent("call.\(sampleMac).json")).write(to: mine)

        _ = try MirrorStore(root: mirror, device: samplePhone).scan()
        XCTAssertFalse(FileManager.default.fileExists(atPath: mine.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("call.\(sampleMac).json").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("deleted.json").path))
    }

    func testANewerFormatStopsSync() throws {
        let mirror = try scratchMirror(self)
        try Data(#"{"format":2,"created":"2027-01-01T00:00:00.000Z","by":"mac-3f9a2c"}"#.utf8).write(to: mirror.appendingPathComponent("fono-sync.json"))
        XCTAssertThrowsError(try MirrorStore(root: mirror, device: "iphone-123456").scan()) { error in
            XCTAssertEqual(error as? MirrorError, .newerFormat(2))
        }
    }

    func testDeviceFileIsThrottled() throws {
        let mirror = try scratchMirror(self)
        let store = MirrorStore(root: mirror, device: "iphone-123456")
        let url = mirror.appendingPathComponent("devices/iphone-123456.json")
        try store.touchDevice(name: "Phone", now: date("2026-11-26T10:00:00.000Z"))
        try store.touchDevice(name: "Phone", now: date("2026-11-26T10:05:00.000Z"))
        XCTAssertEqual(try JSONDecoder().decode(DeviceInfo.self, from: Data(contentsOf: url)).lastSeen, "2026-11-26T10:00:00.000Z")
        try store.touchDevice(name: "Phone", now: date("2026-11-26T10:20:00.000Z"))
        XCTAssertEqual(try JSONDecoder().decode(DeviceInfo.self, from: Data(contentsOf: url)).lastSeen, "2026-11-26T10:20:00.000Z")
    }

    func testSnapshotSurvivesASaveAndLoad() throws {
        let snap = try MirrorStore(root: try scratchMirror(self), device: "iphone-123456").scan()
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("snap-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: url) }
        try snap.save(to: url)
        XCTAssertEqual(LibrarySnapshot.load(from: url), snap)
    }
}

final class LibraryLocationTests: XCTestCase {
    func temp() throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("loc-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: dir) }
        return dir
    }

    func testRecognisesTheMirrorOrItsParent() throws {
        let mirror = try scratchMirror(self)
        XCTAssertEqual(LibraryLocation.check(mirror), .mirror(subpath: ""))
        XCTAssertEqual(LibraryLocation.check(mirror.deletingLastPathComponent()), .mirror(subpath: "Fono"))
    }

    func testOffersToCreate() throws {
        let drive = try temp()
        XCTAssertEqual(LibraryLocation.check(drive), .canCreate(subpath: "Fono"))
        let fono = drive.appendingPathComponent("Fono")
        try FileManager.default.createDirectory(at: fono, withIntermediateDirectories: true)
        XCTAssertEqual(LibraryLocation.check(fono), .canCreate(subpath: ""))
        XCTAssertEqual(LibraryLocation.check(drive), .canCreate(subpath: "Fono"))

        try LibraryLocation.create(at: fono, device: "iphone-123456")
        XCTAssertEqual(LibraryLocation.check(fono), .mirror(subpath: ""))
        let snap = try MirrorStore(root: fono, device: "iphone-123456").scan()
        XCTAssertTrue(snap.calls.isEmpty)
    }

    func testRefusesSomeOtherFolder() throws {
        let other = try temp().appendingPathComponent("Fono")
        try FileManager.default.createDirectory(at: other, withIntermediateDirectories: true)
        try Data("x".utf8).write(to: other.appendingPathComponent("notes.txt"))
        XCTAssertEqual(LibraryLocation.check(other), .wrongFolder)
    }

    func testOverridePathOpens() throws {
        let mirror = try scratchMirror(self)
        let access = try LibraryLocation.override(mirror.path).open()
        XCTAssertEqual(access.mirror.standardizedFileURL, mirror.standardizedFileURL)
    }
}

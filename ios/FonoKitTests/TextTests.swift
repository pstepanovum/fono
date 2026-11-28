import XCTest
@testable import FonoKit

final class FormatTests: XCTestCase {
    func testSpeakerNames() {
        let names = ["1:0": "Dana"]
        XCTAssertEqual(TranscriptFormat.speakerName("1:0", names: names, me: "Pavel"), "Dana")
        XCTAssertEqual(TranscriptFormat.speakerName("0:0", names: names, me: "Pavel"), "Pavel")
        XCTAssertEqual(TranscriptFormat.speakerName("0:0", names: [:], me: " "), "Me")
        XCTAssertEqual(TranscriptFormat.speakerName("0:1", names: [:], me: "Pavel"), "Pavel (room 2)")
        XCTAssertEqual(TranscriptFormat.speakerName("1:2", names: [:], me: "Pavel"), "Speaker 3")
    }

    func testClockAndDuration() {
        XCTAssertEqual(TranscriptFormat.clock(65), "01:05")
        XCTAssertEqual(TranscriptFormat.clock(3723), "1:02:03")
        XCTAssertEqual(TranscriptFormat.duration(0), "")
        XCTAssertEqual(TranscriptFormat.duration(25), "25 sec")
        XCTAssertEqual(TranscriptFormat.duration(231.84), "4 min")
        XCTAssertEqual(TranscriptFormat.duration(3900), "1 h 5 min")
    }

    func testTurnsJoinOneSpeakersLines() {
        let u = [
            Utterance(start: 0, end: 1, channel: 0, speaker: 0, text: "Hi."),
            Utterance(start: 1, end: 2, channel: 0, speaker: 0, text: "Ready?"),
            Utterance(start: 2, end: 3, channel: 1, speaker: 0, text: "Yes."),
        ]
        let turns = TranscriptFormat.turns(u)
        XCTAssertEqual(turns.map(\.text), ["Hi. Ready?", "Yes."])
        XCTAssertEqual(turns.map(\.end), [2, 3])
        XCTAssertEqual(TranscriptFormat.speakerKeys(u), ["0:0", "1:0"])
    }

    func testSnippetCutsOnCharacters() {
        XCTAssertEqual(TranscriptFormat.snippet("Цена пилота: сто долларов в месяц", needle: "сто", radius: 6), "…лота: сто долла…")
        XCTAssertEqual(TranscriptFormat.snippet("short", needle: "short", radius: 10), "short")
        XCTAssertNil(TranscriptFormat.snippet("abc", needle: "zz", radius: 3))
    }

    func testWhen() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "America/New_York")!
        let locale = Locale(identifier: "en_US")
        let now = date("2026-11-26T17:00:00.000Z")
        XCTAssertEqual(TranscriptFormat.when(date("2026-11-26T14:05:00.000Z"), now: now, calendar: calendar, locale: locale), "Today, 9:05\u{202F}AM")
        XCTAssertTrue(TranscriptFormat.when(date("2026-11-25T14:05:00.000Z"), now: now, calendar: calendar, locale: locale).hasPrefix("Yesterday, "))
        XCTAssertTrue(TranscriptFormat.when(date("2026-11-13T14:05:00.000Z"), now: now, calendar: calendar, locale: locale).hasPrefix("Nov 13, "))
        XCTAssertTrue(TranscriptFormat.when(date("2025-12-03T14:05:00.000Z"), now: now, calendar: calendar, locale: locale).hasPrefix("Dec 3, 2025, "))
    }

    func testColours() {
        XCTAssertNil(TranscriptFormat.colorIndex("0:0"))
        XCTAssertEqual(TranscriptFormat.colorIndex("1:0"), 0)
        XCTAssertEqual(TranscriptFormat.colorIndex("1:7"), 1)
        XCTAssertEqual(TranscriptFormat.colorIndex("0:1"), 4)
    }
}

final class SearchTests: XCTestCase {
    var snapshot: LibrarySnapshot!

    override func setUpWithError() throws {
        snapshot = try MirrorStore(root: try scratchMirror(self), device: "iphone-123456").scan()
    }

    func testEmptyQueryListsEverything() {
        XCTAssertEqual(Search.run("  ", in: snapshot, me: "Pavel").count, snapshot.calls.count)
    }

    func testEveryWordMustMatchSomewhere() {
        // "northwind" is in the title, "questionnaire" in the transcript.
        let hits = Search.run("Northwind questionnaire", in: snapshot, me: "Pavel")
        XCTAssertEqual(hits.map(\.id), ["2026-11-24 10.15.02"])
        XCTAssertEqual(hits.first?.snippet, "Can we get the security questionnaire back by Wednesday?")
        XCTAssertEqual(hits.first?.at, 27.4)
        XCTAssertTrue(Search.run("northwind giraffe", in: snapshot, me: "Pavel").isEmpty)
    }

    func testPhraseSnippetAndNames() {
        let hits = Search.run("wood order", in: snapshot, me: "Pavel")
        XCTAssertEqual(hits.map(\.id), ["2026-11-25 12.05.40"])
        XCTAssertEqual(hits.first?.snippet, "Good. And the wood order goes in tomorrow.")

        XCTAssertEqual(Search.run("dana", in: snapshot, me: "Pavel").map(\.id), ["2026-11-24 10.15.02"], "a speaker's name")
        XCTAssertEqual(Search.run("SAM", in: snapshot, me: "Pavel").map(\.id), ["2026-11-25 12.05.40"])
        XCTAssertEqual(Search.run("pavel", in: snapshot, me: "Pavel").map(\.id), ["2026-11-24 10.15.02", "2026-11-22 16.40.11"], "the owner's own name on channel 0")
    }
}

import ActivityKit
import AppIntents
import Foundation

/// The Live Activity for a recording in progress: lock screen and Dynamic Island.
struct RecordingAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        /// Seconds recorded as of `at` (pauses not counted).
        var elapsed: TimeInterval
        var at: Date
        var isPaused: Bool
        /// Paused by the system (a phone call, Siri), not by the owner.
        var interrupted: Bool

        /// When a clock started at zero would read `elapsed` at `at`: what a running timer counts from.
        var timerStart: Date { at.addingTimeInterval(-elapsed) }
    }

    var title: String
    var callID: String
}

/// What the Live Activity's buttons, the Control Center control and the widget ask the app to do.
enum RecordingCommand: String, Sendable {
    case start, togglePause, stop
}

/// The app sets `handler` at launch. Live Activity intents run in the app's own process, so the
/// handler is there when a button is pressed; in the widget extension it stays nil.
@MainActor
enum RecordingControl {
    static var handler: ((RecordingCommand) async -> Void)?

    static func run(_ command: RecordingCommand) async {
        await handler?(command)
    }
}

struct ToggleRecordingPauseIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Pause or resume recording"
    static let isDiscoverable = false

    init() {}

    func perform() async throws -> some IntentResult {
        await RecordingControl.run(.togglePause)
        return .result()
    }
}

struct StopRecordingIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Stop recording"
    static let isDiscoverable = false

    init() {}

    func perform() async throws -> some IntentResult {
        await RecordingControl.run(.stop)
        return .result()
    }
}

/// "Record a conversation": opens Fono and starts recording (Control Center, the Action button,
/// Shortcuts).
struct StartRecordingIntent: AppIntent {
    static let title: LocalizedStringResource = "Record a conversation"
    static let description = IntentDescription("Opens Fono and starts recording.")
    static let openAppWhenRun = true

    init() {}

    func perform() async throws -> some IntentResult {
        await RecordingControl.run(.start)
        return .result()
    }
}

/// Links into the app.
enum FonoLink {
    static let record = URL(string: "fono://record")!

    static func call(_ id: String) -> URL {
        var parts = URLComponents()
        parts.scheme = "fono"
        parts.host = "call"
        parts.queryItems = [URLQueryItem(name: "id", value: id)]
        return parts.url!
    }

    enum Target: Equatable {
        case record
        case call(String)
    }

    static func parse(_ url: URL) -> Target? {
        guard url.scheme == "fono" else { return nil }
        switch url.host {
        case "record": return .record
        case "call":
            let id = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "id" }?.value
            return id.map(Target.call)
        default: return nil
        }
    }
}

/// The few recent calls the home screen widget shows, written by the app into the shared App Group
/// container. Titles and times only: no transcript text leaves the app.
struct WidgetCall: Codable, Hashable, Identifiable {
    var id: String
    var title: String
    var createdAt: Date
    var durationSecs: Double
    var pinned: Bool
    /// "Transcribing", "Not in iCloud yet", or nil.
    var note: String?
}

struct WidgetSnapshot: Codable, Hashable {
    var calls: [WidgetCall]
    var isRecording: Bool

    static let groupID = "group.dev.pstepanov.fono"
    static let kind = "RecentCalls"

    private static var url: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: groupID)?
            .appendingPathComponent("widget.json")
    }

    static func load() -> WidgetSnapshot? {
        guard let url, let data = try? Data(contentsOf: url) else { return nil }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try? decoder.decode(WidgetSnapshot.self, from: data)
    }

    /// Returns whether anything changed (so the widget is only reloaded when it must be).
    @discardableResult
    func save() -> Bool {
        guard let url = Self.url else { return false }
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = .sortedKeys
        guard let data = try? encoder.encode(self) else { return false }
        if let old = try? Data(contentsOf: url), old == data { return false }
        try? data.write(to: url, options: .atomic)
        return true
    }
}

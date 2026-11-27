import Foundation

/// When a field was last set, and by which device. The newest stamp wins; ties on time are broken
/// by comparing device ids as strings, the greater one winning (docs/SYNC.md, "The merge rule").
public struct Stamp: Codable, Hashable, Sendable {
    /// ISO 8601, kept exactly as read so a file written back is byte-for-byte what came in.
    public var at: String
    public var by: String

    public init(at: String, by: String) {
        self.at = at
        self.by = by
    }

    public init(date: Date, by: String) {
        self.at = FonoDate.format(date)
        self.by = by
    }

    public var date: Date { FonoDate.parse(at) ?? .distantPast }

    /// True when `self` beats `other`.
    public func isNewer(than other: Stamp) -> Bool {
        let (a, b) = (date, other.date)
        if a != b { return a > b }
        return by > other.by
    }
}

/// Dates in the mirror come from two writers: chrono on the Mac (`2026-11-13T09:05:10.680174-05:00`,
/// six fraction digits) and this app (`2026-11-16T16:30:02.114Z`). ISO8601DateFormatter only takes
/// three fraction digits, so the fraction is split off and added back by hand.
public enum FonoDate {
    private static let lock = NSLock()
    private static let plain: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()
    private static let fractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    public static func parse(_ text: String) -> Date? {
        var base = text
        var fraction = 0.0
        if let dot = text.firstIndex(of: "."), let tIndex = text.firstIndex(of: "T"), dot > tIndex {
            var end = text.index(after: dot)
            while end < text.endIndex, text[end].isNumber { end = text.index(after: end) }
            fraction = Double("0" + text[dot..<end]) ?? 0
            base = String(text[..<dot]) + String(text[end...])
        }
        lock.lock()
        defer { lock.unlock() }
        guard let date = plain.date(from: base) else { return nil }
        return date.addingTimeInterval(fraction)
    }

    public static func format(_ date: Date) -> String {
        lock.lock()
        defer { lock.unlock() }
        return fractional.string(from: date)
    }
}

import Foundation

/// Turning a call into readable text. Mirrors src/transcript.ts and src-tauri/src/format.rs so a
/// call reads the same on the Mac and the iPhone.
public enum TranscriptFormat {
    /// A speaker's name: the one given to them, else the owner for channel 0 speaker 0, else
    /// "Speaker N".
    public static func speakerName(_ key: String, names: [String: String], me: String) -> String {
        if let named = names[key], !named.isEmpty { return named }
        let me = me.trimmingCharacters(in: .whitespaces).isEmpty ? "Me" : me
        let parts = key.split(separator: ":").map { Int($0) ?? 0 }
        let (channel, speaker) = (parts.first ?? 0, parts.count > 1 ? parts[1] : 0)
        switch (channel, speaker) {
        case (0, 0): return me
        case (0, let n): return "\(me) (room \(n + 1))"
        default: return "Speaker \(speaker + 1)"
        }
    }

    /// Speaker keys in order of first appearance.
    public static func speakerKeys(_ utterances: [Utterance]) -> [String] {
        var seen: [String] = []
        for u in utterances where !seen.contains(u.speakerKey) { seen.append(u.speakerKey) }
        return seen
    }

    public struct Turn: Hashable, Identifiable, Sendable {
        public var id: Int
        public var key: String
        public var start: Double
        public var end: Double
        public var text: String
    }

    /// Consecutive lines from one speaker joined into one turn.
    public static func turns(_ utterances: [Utterance]) -> [Turn] {
        var out: [Turn] = []
        for u in utterances {
            if var last = out.last, last.key == u.speakerKey {
                last.text += " " + u.text
                last.end = u.end
                out[out.count - 1] = last
            } else {
                out.append(Turn(id: out.count, key: u.speakerKey, start: u.start, end: u.end, text: u.text))
            }
        }
        return out
    }

    /// `04:05`, or `1:02:03` past an hour.
    public static func clock(_ secs: Double) -> String {
        let s = Int(max(0, secs))
        let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60)
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, r) : String(format: "%02d:%02d", m, r)
    }

    /// `45 sec`, `12 min`, `1 h 5 min`.
    public static func duration(_ secs: Double) -> String {
        guard secs > 0 else { return "" }
        let m = Int((secs / 60).rounded())
        if m < 1 { return "\(Int(secs.rounded())) sec" }
        if m < 60 { return "\(m) min" }
        return "\(m / 60) h \(m % 60) min"
    }

    /// `Today, 9:05 AM`, `Yesterday, 4:30 PM`, `Nov 13, 9:05 AM`, `Dec 3, 2025, 9:05 AM`.
    public static func when(_ date: Date, now: Date = Date(), calendar: Calendar = .current, locale: Locale = .current) -> String {
        let time = date.formatted(Date.FormatStyle(date: .omitted, time: .shortened, locale: locale, calendar: calendar, timeZone: calendar.timeZone))
        if calendar.isDate(date, inSameDayAs: now) { return "Today, \(time)" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(date, inSameDayAs: yesterday) {
            return "Yesterday, \(time)"
        }
        var style = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: calendar.timeZone).month(.abbreviated).day()
        if calendar.component(.year, from: date) != calendar.component(.year, from: now) { style = style.year() }
        return "\(date.formatted(style)), \(time)"
    }

    /// What lands on the clipboard: a header, then one line per turn (same as the Mac's Copy).
    public static func plainText(title: String, date: Date, durationSecs: Double, utterances: [Utterance], names: [String: String], me: String) -> String {
        let head = [title, [when(date), duration(durationSecs)].filter { !$0.isEmpty }.joined(separator: " · ")].joined(separator: "\n")
        let body = turns(utterances).map { "[\(clock($0.start))] \(speakerName($0.key, names: names, me: me)): \($0.text)" }.joined(separator: "\n\n")
        return "\(head)\n\n\(body)\n"
    }

    /// A piece of `text` around the first match of `needle` (already lowercased), cut on characters,
    /// with ellipses where it was cut. Same as `format::snippet`.
    public static func snippet(_ text: String, needle: String, radius: Int = 48) -> String? {
        let chars = Array(text)
        let lower = chars.map { Character($0.lowercased()) }
        let needleChars = Array(needle)
        guard !needleChars.isEmpty, needleChars.count <= lower.count else { return nil }
        var at: Int?
        for i in 0...(lower.count - needleChars.count) where Array(lower[i..<(i + needleChars.count)]) == needleChars {
            at = i
            break
        }
        guard let at else { return nil }
        let from = max(0, at - radius)
        let to = min(chars.count, at + needleChars.count + radius)
        var piece = String(chars[from..<to]).trimmingCharacters(in: .whitespacesAndNewlines)
        if from > 0 { piece = "…" + piece }
        if to < chars.count { piece += "…" }
        return piece
    }

    /// The Mac's speaker colours: the owner is the accent, others cycle through a fixed palette.
    /// Returns an index into `palette`, or nil for the owner.
    public static func colorIndex(_ key: String, paletteCount: Int = 6) -> Int? {
        let parts = key.split(separator: ":").map { Int($0) ?? 0 }
        let (channel, speaker) = (parts.first ?? 0, parts.count > 1 ? parts[1] : 0)
        if channel == 0, speaker == 0 { return nil }
        return channel == 0 ? paletteCount - 1 - (speaker % paletteCount) : speaker % paletteCount
    }
}

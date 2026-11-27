import Foundation

/// Changes to a transcript's lines, the same as the Mac's `store::merge_speakers`.
public enum TranscriptEdit {
    /// Every line spoken by `from` becomes `into`'s.
    public static func mergeSpeakers(_ utterances: [Utterance], from: String, into: String) -> [Utterance] {
        guard from != into, let (fc, fs) = parse(from), let (ic, isp) = parse(into) else { return utterances }
        return utterances.map { u in
            guard u.channel == fc, u.speaker == fs else { return u }
            var moved = u
            moved.channel = ic
            moved.speaker = isp
            return moved
        }
    }

    static func parse(_ key: String) -> (Int, Int)? {
        let parts = key.split(separator: ":")
        guard parts.count == 2, let c = Int(parts[0]), let s = Int(parts[1]) else { return nil }
        return (c, s)
    }

    /// The bytes of `transcript.<device>.json`: what its sha256 is taken over.
    public static func encode(_ utterances: [Utterance]) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        return try encoder.encode(utterances)
    }
}

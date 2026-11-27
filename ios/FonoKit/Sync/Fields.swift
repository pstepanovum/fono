import Foundation

/// A JSON value, so one merge rule covers titles, folders, pins, speaker names (null once removed),
/// the transcript reference and later the summary. Same idea as `serde_json::Value` in
/// `sync_merge.rs`.
public enum JSONValue: Codable, Hashable, Sendable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() { self = .null }
        else if let b = try? c.decode(Bool.self) { self = .bool(b) }
        else if let n = try? c.decode(Double.self) { self = .number(n) }
        else if let s = try? c.decode(String.self) { self = .string(s) }
        else if let a = try? c.decode([JSONValue].self) { self = .array(a) }
        else { self = .object(try c.decode([String: JSONValue].self)) }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let b): try c.encode(b)
        case .number(let n): try c.encode(n)
        case .string(let s): try c.encode(s)
        case .array(let a): try c.encode(a)
        case .object(let o): try c.encode(o)
        }
    }

    public var string: String? {
        if case .string(let s) = self { return s }
        return nil
    }

    public var bool: Bool? {
        if case .bool(let b) = self { return b }
        return nil
    }

    /// Re-decodes the value as `T` (for the transcript reference).
    public func decode<T: Decodable>(_ type: T.Type) -> T? {
        guard let data = try? JSONEncoder().encode(self) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    public static func encoding<T: Encodable>(_ value: T?) -> JSONValue {
        guard let value, let data = try? JSONEncoder().encode(value) else { return .null }
        return (try? JSONDecoder().decode(JSONValue.self, from: data)) ?? .null
    }
}

/// One stamped value.
public struct Field: Codable, Hashable, Sendable {
    public var value: JSONValue
    public var stamp: Stamp

    public init(value: JSONValue, stamp: Stamp) {
        self.value = value
        self.stamp = stamp
    }
}

/// Field name to stamped value: `title`, `folder`, `pinned`, `speakers.<key>`, `transcript`,
/// `summary`.
public typealias Fields = [String: Field]

extension Merge {
    /// The newest value of every field across the local copy and all remote copies: the same
    /// function as `sync_merge::merge` on the Mac, checked against `sync-fixtures/merge/`.
    public static func merge(local: Fields, remotes: [Fields]) -> Fields {
        var out = local
        for remote in remotes {
            for (key, field) in remote {
                if let current = out[key], !field.stamp.isNewer(than: current.stamp) { continue }
                out[key] = field
            }
        }
        return out
    }
}

extension CallRecord {
    /// The record's stamped fields. A field with no stamp is left out (it cannot win anything).
    public var fields: Fields {
        var out = Fields()
        func put(_ key: String, _ value: JSONValue) {
            if let stamp = stamps[key] { out[key] = Field(value: value, stamp: stamp) }
        }
        put("title", .string(title))
        put("folder", folder.map(JSONValue.string) ?? .null)
        put("pinned", .bool(pinned))
        put("transcript", JSONValue.encoding(transcript))
        put("summary", summary.map(JSONValue.string) ?? .null)
        for key in stamps.keys where key.hasPrefix("speakers.") {
            let speaker = String(key.dropFirst("speakers.".count))
            put(key, (speakers[speaker] ?? nil).map(JSONValue.string) ?? .null)
        }
        return out
    }

    /// Writes merged fields back into the record's values and stamps.
    public mutating func apply(_ fields: Fields) {
        for (key, field) in fields {
            stamps[key] = field.stamp
            switch key {
            case "title": title = field.value.string ?? ""
            case "folder": folder = field.value.string
            case "pinned": pinned = field.value.bool ?? false
            case "transcript": transcript = field.value.decode(TranscriptRef.self)
            case "summary": summary = field.value.string
            default:
                if key.hasPrefix("speakers.") {
                    speakers[String(key.dropFirst("speakers.".count))] = .some(field.value.string)
                }
            }
        }
    }
}

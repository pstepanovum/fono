import Foundation

/// Transcribes a phone recording with Deepgram Nova-3, the way the Mac does (`deepgram::transcribe`)
/// minus `multichannel`: one microphone hears everyone, so every utterance goes on channel 1 and
/// everyone starts as Speaker 1, 2 (docs/SYNC.md, "Recording on the iPhone").
public enum DeepgramClient {
    public static let listen = URL(string: "https://api.deepgram.com/v1/listen")!

    public enum Failure: LocalizedError, Equatable {
        /// Deepgram refused the key (401 or 403).
        case keyRefused
        /// Too many requests or a server error: worth trying again later.
        case busy(Int)
        /// Deepgram answered and will answer the same again (bad audio, say).
        case rejected(Int, String)
        /// No connection, or it dropped.
        case offline(String)
        case unreadable

        public var errorDescription: String? {
            switch self {
            case .keyRefused: return "Deepgram did not accept the key on this iPhone."
            case .busy(let code): return "Deepgram is busy (\(code)). Fono tries again shortly."
            case .rejected(let code, let message): return "Deepgram \(code): \(message)"
            case .offline(let detail): return "Could not reach Deepgram: \(detail)"
            case .unreadable: return "Deepgram's answer could not be read."
            }
        }

        /// Whether trying again later can help.
        public var isTemporary: Bool {
            switch self {
            case .busy, .offline: return true
            default: return false
            }
        }
    }

    public static func request(key: String, language: String, contentType: String = "audio/mp4") -> URLRequest {
        var parts = URLComponents(url: listen, resolvingAgainstBaseURL: false)!
        parts.queryItems = [
            URLQueryItem(name: "model", value: "nova-3"),
            URLQueryItem(name: "language", value: language.isEmpty ? "en" : language),
            URLQueryItem(name: "smart_format", value: "true"),
            URLQueryItem(name: "punctuate", value: "true"),
            URLQueryItem(name: "diarize", value: "true"),
            URLQueryItem(name: "utterances", value: "true"),
            URLQueryItem(name: "utt_split", value: "1.1"),
        ]
        var request = URLRequest(url: parts.url!)
        request.httpMethod = "POST"
        request.setValue("Token \(key.trimmingCharacters(in: .whitespacesAndNewlines))", forHTTPHeaderField: "Authorization")
        request.setValue(contentType, forHTTPHeaderField: "Content-Type")
        request.timeoutInterval = 30 * 60
        return request
    }

    private struct Response: Decodable {
        struct Results: Decodable { var utterances: [Raw]? }
        struct Raw: Decodable {
            var start: Double
            var end: Double
            var speaker: Int?
            var transcript: String
        }
        var results: Results
    }

    /// Utterances in time order, empty ones dropped, every one on channel 1.
    public static func parse(_ data: Data) throws -> [Utterance] {
        guard let response = try? JSONDecoder().decode(Response.self, from: data) else { throw Failure.unreadable }
        return (response.results.utterances ?? [])
            .compactMap { raw in
                let text = raw.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { return nil }
                return Utterance(start: raw.start, end: raw.end, channel: 1, speaker: raw.speaker ?? 0, text: text)
            }
            .sorted { $0.start < $1.start }
    }

    /// The message Deepgram put in an error body, or the body itself.
    static func message(_ data: Data) -> String {
        if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let text = (object["err_msg"] ?? object["message"]) as? String {
            return text
        }
        return String(decoding: data.prefix(300), as: UTF8.self)
    }

    public static func failure(status: Int, body: Data) -> Failure {
        switch status {
        case 401, 403: return .keyRefused
        case 408, 429, 500...599: return .busy(status)
        default: return .rejected(status, message(body))
        }
    }

    public static func transcribe(file: URL, key: String, language: String, session: URLSession = .shared) async throws -> [Utterance] {
        let request = request(key: key, language: language)
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.upload(for: request, fromFile: file)
        } catch {
            throw Failure.offline(error.localizedDescription)
        }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw failure(status: status, body: data) }
        return try parse(data)
    }
}

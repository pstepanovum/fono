import Foundation

/// Full-text search over the synced calls, the same rule as `store::search` on the Mac: every word
/// of the query must appear in the title, a speaker's name, or the transcript.
public enum Search {
    public struct Hit: Hashable, Identifiable, Sendable {
        public var id: String { call.id }
        public var call: CallEntry
        /// Where the words were found in the transcript, if not only in the title or a name.
        public var snippet: String?
        /// Where in the call the snippet's line starts, so the call can open there.
        public var at: Double?
    }

    public static func run(_ query: String, in snapshot: LibrarySnapshot, me: String) -> [Hit] {
        let terms = query.split(whereSeparator: \.isWhitespace).map { $0.lowercased() }
        let calls = snapshot.calls.sorted { $0.createdDate > $1.createdDate }
        guard !terms.isEmpty else { return calls.map { Hit(call: $0, snippet: nil, at: nil) } }

        var hits: [Hit] = []
        for call in calls {
            let utterances = snapshot.utterances(call.id)
            let names = Set(TranscriptFormat.speakerKeys(utterances) + Array(call.record.speakerNames.keys))
                .map { TranscriptFormat.speakerName($0, names: call.record.speakerNames, me: me).lowercased() }
            let title = call.title.lowercased()
            let lowered = utterances.map { $0.text.lowercased() }
            let found: (String) -> Bool = { term in
                title.contains(term) || names.contains { $0.contains(term) } || lowered.contains { $0.contains(term) }
            }
            guard terms.allSatisfy(found) else { continue }

            // The snippet shows the whole phrase if it occurs, otherwise the first word that does.
            let phrase = terms.joined(separator: " ")
            var snippet: String?
            var at: Double?
            for needle in [phrase] + terms {
                if let index = lowered.firstIndex(where: { $0.contains(needle) }) {
                    snippet = TranscriptFormat.snippet(utterances[index].text, needle: needle)
                    at = utterances[index].start
                    break
                }
            }
            hits.append(Hit(call: call, snippet: snippet, at: at))
        }
        return hits
    }
}

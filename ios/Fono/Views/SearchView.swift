import FonoKit
import SwiftUI

/// Full-text search over titles, speaker names and every transcript on the phone.
struct SearchView: View {
    @Environment(AppModel.self) private var model
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                if trimmed.isEmpty {
                    EmptyState(title: "Search your calls", detail: "Words said, names, titles. Every word has to match.")
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                } else if hits.isEmpty {
                    EmptyState(title: "Nothing found", detail: "No call has all of “\(trimmed)”.")
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                } else {
                    ForEach(hits) { hit in
                        NavigationLink(value: CallRoute(id: hit.id, at: hit.at)) {
                            CallRow(call: hit.call, snippet: hit.snippet)
                        }
                        .callActions(hit.call)
                        .listRowBackground(Palette.bg)
                        .listRowSeparatorTint(Palette.line)
                    }
                }
            }
            .listStyle(.plain)
            .fonoBackground()
            .navigationTitle("Search")
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Words, names, titles")
            .autocorrectionDisabled()
            .navigationDestination(for: CallRoute.self) { CallDetailView(route: $0) }
        }
    }

    private var trimmed: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var hits: [Search.Hit] {
        Search.run(trimmed, in: model.snapshot, me: model.me)
    }
}

import FonoKit
import SwiftUI

/// Every call, pinned first, then newest first.
struct CallsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        NavigationStack {
            CallList(calls: model.snapshot.ordered, emptyTitle: emptyTitle, emptyDetail: emptyDetail)
                .navigationTitle("Calls")
                .navigationDestination(for: CallRoute.self) { CallDetailView(route: $0) }
        }
    }

    private var emptyTitle: String {
        switch model.sync {
        case .checking: return "Looking in iCloud"
        case .waiting: return "Calls are on their way"
        default: return "No calls yet"
        }
    }

    private var emptyDetail: String {
        switch model.sync {
        case .checking, .waiting: return "iCloud is bringing your calls down. This takes a moment the first time."
        default: return "Calls recorded with Fono on your Mac show up here once Sync with iCloud is on."
        }
    }
}

/// A list of calls with pull to refresh, the sync banner and the shared actions.
struct CallList: View {
    @Environment(AppModel.self) private var model
    let calls: [CallEntry]
    var showFolder = true
    var emptyTitle = "No calls here"
    var emptyDetail = ""

    var body: some View {
        List {
            SyncBanner()
            if calls.isEmpty {
                EmptyState(title: emptyTitle, detail: emptyDetail)
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
            }
            ForEach(calls) { call in
                NavigationLink(value: CallRoute(id: call.id)) {
                    CallRow(call: call, showFolder: showFolder)
                }
                .callActions(call)
                .listRowBackground(Palette.bg)
                .listRowSeparatorTint(Palette.line)
            }
        }
        .listStyle(.plain)
        .fonoBackground()
        .refreshable { await model.refreshNow() }
    }
}

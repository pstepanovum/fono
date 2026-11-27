import FonoKit
import SwiftUI

/// Every call, pinned first, then newest first, with the record button at the bottom.
struct CallsView: View {
    @Environment(AppModel.self) private var model
    @Environment(Recorder.self) private var recorder
    @State private var path = NavigationPath()
    @State private var showingRecorder = false

    var body: some View {
        NavigationStack(path: $path) {
            CallList(calls: model.library.ordered, emptyTitle: emptyTitle, emptyDetail: emptyDetail, emptyIcon: emptyIcon)
                .navigationTitle("Calls")
                .navigationDestination(for: CallRoute.self) { CallDetailView(route: $0) }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    RecordDock { showingRecorder = true }
                }
        }
        .fullScreenCover(isPresented: $showingRecorder) {
            RecordingView()
        }
        .onChange(of: model.wantsRecorder, initial: true) { _, wants in
            guard wants else { return }
            model.wantsRecorder = false
            showingRecorder = true
        }
        .onChange(of: model.openCallID, initial: true) { _, id in
            guard let id else { return }
            model.openCallID = nil
            showingRecorder = false
            path = NavigationPath()
            path.append(CallRoute(id: id))
        }
    }

    private var emptyTitle: String {
        switch model.sync {
        case .checking: return "Looking in iCloud"
        case .waiting: return "Calls are on their way"
        default: return "No calls yet"
        }
    }

    private var emptyIcon: String? {
        switch model.sync {
        case .checking, .waiting: return nil
        default: return "microphone"
        }
    }

    private var emptyDetail: String {
        switch model.sync {
        case .checking, .waiting: return "iCloud is bringing your calls down. This takes a moment the first time."
        default: return "Record a conversation with the button below, or turn on Sync with iCloud in Fono on your Mac to see its calls here."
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
    var emptyIcon: String?

    var body: some View {
        List {
            SyncBanner()
            if let notice = model.notice {
                Notice(icon: "warning", text: notice, tint: Palette.warn, action: ("OK", { model.notice = nil }))
                    .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
            }
            if calls.isEmpty {
                EmptyState(title: emptyTitle, detail: emptyDetail, icon: emptyIcon, loading: isLoading)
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
        .animation(.snappy(duration: 0.3), value: calls.map(\.id))
        .animation(.snappy(duration: 0.3), value: model.notice)
        .refreshable { await model.refreshNow() }
    }

    private var isLoading: Bool {
        if case .checking = model.sync { return true }
        return false
    }
}

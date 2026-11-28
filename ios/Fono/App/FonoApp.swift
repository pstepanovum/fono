import BackgroundTasks
import FonoKit
import SwiftUI
import UIKit

@main
struct FonoApp: App {
    @State private var model = AppModel.shared
    @State private var audio = AudioController()
    @State private var recorder = Recorder.shared
    @Environment(\.scenePhase) private var scenePhase

    static let refreshTaskID = "dev.pstepanov.fono.ios.refresh"

    init() {
        Appearance.apply()
        // Nothing records across launches, so any Live Activity still showing is left over.
        Recorder.endStaleActivities()
        let model = AppModel.shared
        Recorder.shared.onSaved = { _ in model.recordingSaved() }
        RecordingControl.handler = { command in
            switch command {
            case .start: model.wantsRecorder = true
            case .togglePause: Recorder.shared.togglePause()
            case .stop: await model.stopRecording()
            }
        }
        Task {
            await model.recoverInterruptedRecordings(activeID: nil)
            model.processOutbox()
        }
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .environment(audio)
                .environment(recorder)
                .tint(Palette.accent)
                .onChange(of: scenePhase, initial: true) { _, phase in
                    switch phase {
                    case .active:
                        model.refresh()
                        model.processOutbox()
                    case .background:
                        Self.scheduleRefresh()
                    default:
                        break
                    }
                }
                .onOpenURL { url in
                    switch FonoLink.parse(url) {
                    case .record: model.wantsRecorder = true
                    case .call(let id): model.openCallID = id
                    case nil: break
                    }
                }
        }
        .backgroundTask(.appRefresh(Self.refreshTaskID)) {
            Self.scheduleRefresh()
            await AppModel.shared.backgroundPass()
        }
    }

    /// Asks iOS for a background pass in about half an hour (it decides when, if at all).
    nonisolated static func scheduleRefresh() {
        let request = BGAppRefreshTaskRequest(identifier: refreshTaskID)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 30 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }
}

struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if model.isSetUp {
            MainTabs()
        } else {
            WelcomeView()
        }
    }
}

/// Calls, Folders, Search, Settings.
struct MainTabs: View {
    enum TabID: Hashable { case calls, folders, search, settings }
    @Environment(AppModel.self) private var model
    @State private var selection: TabID = .calls

    var body: some View {
        TabView(selection: $selection) {
            Tab(value: TabID.calls) {
                CallsView()
            } label: {
                Label { Text("Calls") } icon: { Image("Icons/waveform") }
            }
            Tab(value: TabID.folders) {
                FoldersView()
            } label: {
                Label { Text("Folders") } icon: { Image("Icons/folder-simple") }
            }
            Tab(value: TabID.search, role: .search) {
                SearchView()
            } label: {
                Label { Text("Search") } icon: { Image("Icons/magnifying-glass") }
            }
            Tab(value: TabID.settings) {
                SettingsView()
            } label: {
                Label { Text("Settings") } icon: { Image("Icons/gear-six") }
            }
        }
        .onChange(of: model.wantsRecorder, initial: true) { _, wants in
            if wants { selection = .calls }
        }
        .onChange(of: model.openCallID, initial: true) { _, id in
            if id != nil { selection = .calls }
        }
    }
}

/// UIKit bars in Fono's type and colours.
enum Appearance {
    static func apply() {
        let nav = UINavigationBarAppearance()
        nav.configureWithDefaultBackground()
        nav.backgroundColor = UIColor(Palette.bg).withAlphaComponent(0.92)
        nav.shadowColor = UIColor(Palette.line)
        nav.largeTitleTextAttributes = [
            .font: FonoFont.uiFont(.display, 26, 500, .largeTitle),
            .foregroundColor: UIColor(Palette.text),
        ]
        nav.titleTextAttributes = [
            .font: FonoFont.uiFont(.body, 17, 600, .headline),
            .foregroundColor: UIColor(Palette.text),
        ]
        let button = UIBarButtonItemAppearance()
        button.normal.titleTextAttributes = [.font: FonoFont.uiFont(.body, 17, 500, .body)]
        nav.buttonAppearance = button
        nav.backButtonAppearance = button
        UINavigationBar.appearance().standardAppearance = nav
        UINavigationBar.appearance().compactAppearance = nav
        let edge = UINavigationBarAppearance()
        edge.configureWithTransparentBackground()
        edge.largeTitleTextAttributes = nav.largeTitleTextAttributes
        edge.titleTextAttributes = nav.titleTextAttributes
        edge.buttonAppearance = button
        edge.backButtonAppearance = button
        UINavigationBar.appearance().scrollEdgeAppearance = edge

        let tabFont = FonoFont.uiFont(.body, 10.5, 550, .caption2)
        UITabBarItem.appearance().setTitleTextAttributes([.font: tabFont], for: .normal)
    }
}

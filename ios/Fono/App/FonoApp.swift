import FonoKit
import SwiftUI
import UIKit

@main
struct FonoApp: App {
    @State private var model = AppModel()
    @State private var audio = AudioController()
    @Environment(\.scenePhase) private var scenePhase

    init() {
        Appearance.apply()
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .environment(audio)
                .tint(Palette.accent)
                .onChange(of: scenePhase, initial: true) { _, phase in
                    if phase == .active { model.refresh() }
                }
        }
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

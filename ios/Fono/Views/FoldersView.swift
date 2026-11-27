import FonoKit
import SwiftUI

/// The folders, in the owner's order, with how many calls each holds.
struct FoldersView: View {
    @Environment(AppModel.self) private var model
    @State private var naming = false
    @State private var newName = ""

    var body: some View {
        NavigationStack {
            List {
                SyncBanner()
                Section {
                    ForEach(model.snapshot.folders, id: \.self) { folder in
                        NavigationLink(value: FolderRoute(name: folder)) {
                            row(folder, icon: "folder-simple", count: model.snapshot.calls(inFolder: folder).count)
                        }
                    }
                    .onMove { model.moveFolders(from: $0, to: $1) }
                    NavigationLink(value: FolderRoute(name: nil)) {
                        row("Not in a folder", icon: "folder-simple", count: model.snapshot.calls(inFolder: nil).count, quiet: true)
                    }
                }
                .listRowBackground(Palette.bg)
                .listRowSeparatorTint(Palette.line)
            }
            .listStyle(.plain)
            .fonoBackground()
            .refreshable { await model.refreshNow() }
            .navigationTitle("Folders")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    EditButton().font(FonoFont.body(17, weight: 500))
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        newName = ""
                        naming = true
                    } label: {
                        Icon("folder-simple-plus", size: 22)
                    }
                    .accessibilityLabel("New folder")
                }
            }
            .alert("New folder", isPresented: $naming) {
                TextField("Name", text: $newName)
                Button("Add") { model.addFolder(String(newName.prefix(40))) }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("It appears on your Mac too.")
            }
            .navigationDestination(for: FolderRoute.self) { route in
                CallList(calls: model.snapshot.calls(inFolder: route.name), showFolder: false, emptyTitle: "Nothing filed here", emptyDetail: "Move a call here from its menu.")
                    .navigationTitle(route.name ?? "Not in a folder")
                    .navigationBarTitleDisplayMode(.inline)
            }
            .navigationDestination(for: CallRoute.self) { CallDetailView(route: $0) }
        }
    }

    private func row(_ name: String, icon: String, count: Int, quiet: Bool = false) -> some View {
        HStack(spacing: 12) {
            Icon(icon, size: 20)
                .foregroundStyle(quiet ? Palette.faint : Palette.accent)
            Text(name)
                .font(FonoFont.body(16.5, weight: 500, relativeTo: .body))
                .foregroundStyle(quiet ? Palette.muted : Palette.text)
            Spacer()
            Text("\(count)")
                .font(FonoFont.mono(13))
                .foregroundStyle(Palette.faint)
        }
        .padding(.vertical, 6)
    }
}

struct FolderRoute: Hashable {
    var name: String?
}

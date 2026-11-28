import FonoKit
import SwiftUI
import UniformTypeIdentifiers

/// First run: connect the phone to the Fono folder in iCloud Drive.
struct WelcomeView: View {
    @State private var choosing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Wordmark(size: 16)
                .padding(.top, 24)
            Spacer()
            VStack(alignment: .leading, spacing: 14) {
                Text("Your calls, on your iPhone")
                    .font(FonoFont.display(26, weight: 500, relativeTo: .largeTitle))
                    .foregroundStyle(Palette.text)
                    .fixedSize(horizontal: false, vertical: true)
                Text("Fono on your Mac keeps a copy of your calls in iCloud Drive. Choose that folder once and they appear here: transcripts, folders, pins and audio.")
                    .font(FonoFont.body(16, relativeTo: .body))
                    .foregroundStyle(Palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 10) {
                step("1", "On the Mac, turn on Sync with iCloud in Fono's Settings.")
                step("2", "Here, choose iCloud Drive, then the Fono folder.")
            }
            .padding(.top, 28)
            Spacer()
            Button {
                choosing = true
            } label: {
                Text("Choose the Fono folder")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(FonoButtonStyle(kind: .primary))
            Text("No Fono folder yet? Choose iCloud Drive and Fono makes one.")
                .font(FonoFont.body(13, relativeTo: .footnote))
                .foregroundStyle(Palette.faint)
                .padding(.top, 10)
                .padding(.bottom, 12)
        }
        .padding(.horizontal, 24)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(Palette.bg.ignoresSafeArea())
        .folderPicker(isPresented: $choosing)
    }

    private func step(_ number: String, _ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(number)
                .font(FonoFont.mono(13, weight: 500))
                .foregroundStyle(Palette.accent)
            Text(text)
                .font(FonoFont.body(15, relativeTo: .subheadline))
                .foregroundStyle(Palette.text)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// The folder picker plus what follows it: an error, or the question before Fono makes its folder.
struct FolderPicker: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var isPresented: Bool

    func body(content: Content) -> some View {
        @Bindable var model = model
        content
            .fileImporter(isPresented: $isPresented, allowedContentTypes: [.folder]) { result in
                if case .success(let url) = result { model.picked(url) }
            }
            .alert("That folder won't work", isPresented: Binding(get: { model.pickError != nil }, set: { if !$0 { model.pickError = nil } })) {
                Button("Choose again") { isPresented = true }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text(model.pickError ?? "")
            }
            .confirmationDialog(
                "Make a Fono folder in \(model.pendingCreate?.picked.lastPathComponent ?? "this folder")?",
                isPresented: Binding(get: { model.pendingCreate != nil }, set: { if !$0 { model.pendingCreate = nil } }),
                titleVisibility: .visible
            ) {
                Button("Make the folder") { model.createPending() }
                Button("Cancel", role: .cancel) { model.pendingCreate = nil }
            } message: {
                Text("There is no Fono folder here yet. Your Mac uses the same folder once Sync with iCloud is on.")
            }
    }
}

extension View {
    func folderPicker(isPresented: Binding<Bool>) -> some View { modifier(FolderPicker(isPresented: isPresented)) }
}

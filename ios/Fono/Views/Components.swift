import FonoKit
import SwiftUI

/// Where a call screen opens: the call, and optionally a moment in it (from a search hit).
struct CallRoute: Hashable {
    var id: String
    var at: Double?
}

/// One call in a list: title, then when, how long and where it is filed.
struct CallRow: View {
    @Environment(AppModel.self) private var model
    let call: CallEntry
    var snippet: String?
    var showFolder = true

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(call.title)
                    .font(FonoFont.body(16.5, weight: 600, relativeTo: .headline))
                    .foregroundStyle(Palette.text)
                    .lineLimit(2)
                Spacer(minLength: 8)
                if call.record.pinned {
                    Icon("push-pin-fill", size: 13)
                        .foregroundStyle(Palette.faint)
                        .accessibilityLabel("Pinned")
                }
            }
            // One Text, so the status note wraps with the line at large text sizes instead of clipping it.
            metaLine
                .lineLimit(3)
            if let snippet {
                Text(snippet)
                    .font(FonoFont.body(14, relativeTo: .subheadline))
                    .foregroundStyle(Palette.muted)
                    .lineLimit(3)
                    .padding(.top, 2)
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
        .accessibilityValue(call.record.pinned ? "Pinned" : "")
    }

    private var metaLine: Text {
        let line = Text(meta)
            .font(FonoFont.mono(12, relativeTo: .caption1))
            .foregroundStyle(Palette.muted)
        guard let note = statusNote else { return line }
        let dot = Text(" · ").font(FonoFont.mono(12, relativeTo: .caption1)).foregroundStyle(Palette.muted)
        let status = Text(note)
            .font(FonoFont.body(12.5, weight: 500, relativeTo: .caption1))
            .foregroundStyle(call.record.status == .failed ? Palette.rec : Palette.warn)
        return Text("\(line)\(dot)\(status)")
    }

    private var meta: String {
        var parts = [TranscriptFormat.when(call.createdDate)]
        let length = TranscriptFormat.duration(call.record.durationSecs)
        if !length.isEmpty { parts.append(length) }
        if showFolder, let folder = call.record.folder { parts.append(folder) }
        return parts.joined(separator: " · ")
    }

    private var statusNote: String? {
        if model.isOnlyHere(call.id) { return "On this iPhone" }
        switch call.record.status {
        case .transcribing: return model.transcribingID == call.id ? "Transcribing here" : "Transcribing"
        case .failed: return "Not transcribed"
        case .ready: return nil
        }
    }
}

/// Swipe and long-press actions shared by every list of calls: pin, file, rename, share, delete.
struct CallActions: ViewModifier {
    @Environment(AppModel.self) private var model
    let call: CallEntry
    @State private var renaming = false
    @State private var newTitle = ""
    @State private var confirmDelete = false

    func body(content: Content) -> some View {
        content
            .swipeActions(edge: .leading) {
                Button {
                    model.setPinned(!call.record.pinned, call.id)
                } label: {
                    Label { Text(call.record.pinned ? "Unpin" : "Pin") } icon: { Image(call.record.pinned ? "Icons/push-pin-slash" : "Icons/push-pin") }
                }
                .tint(Palette.accent)
            }
            .swipeActions(edge: .trailing) {
                Button {
                    confirmDelete = true
                } label: {
                    Label { Text("Delete") } icon: { Image("Icons/trash") }
                }
                .tint(Palette.rec)
            }
            .contextMenu {
                Button {
                    model.setPinned(!call.record.pinned, call.id)
                } label: {
                    Label { Text(call.record.pinned ? "Unpin" : "Pin") } icon: { Image(call.record.pinned ? "Icons/push-pin-slash" : "Icons/push-pin") }
                }
                FolderMenu(call: call)
                Button {
                    newTitle = call.title
                    renaming = true
                } label: {
                    Label { Text("Rename") } icon: { Image("Icons/pencil-simple") }
                }
                ShareTranscriptButton(call: call)
                Divider()
                Button(role: .destructive) {
                    confirmDelete = true
                } label: {
                    Label { Text("Delete") } icon: { Image.destructive("Icons/trash") }
                }
            }
            .renameAlert(isPresented: $renaming, title: $newTitle) { model.rename(call.id, to: $0) }
            .deleteConfirmation(isPresented: $confirmDelete, call: call) { model.delete(call.id) }
    }
}

extension View {
    /// "Rename call" with the title in a field.
    func renameAlert(isPresented: Binding<Bool>, title: Binding<String>, save: @escaping (String) -> Void) -> some View {
        alert("Rename call", isPresented: isPresented) {
            TextField("Title", text: title)
            Button("Save") { save(title.wrappedValue) }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The new title shows on your Mac too.")
        }
    }

    /// "Delete this call?", saying where it goes.
    func deleteConfirmation(isPresented: Binding<Bool>, call: CallEntry, delete: @escaping () -> Void) -> some View {
        confirmationDialog("Delete \u{201C}\(call.title)\u{201D}?", isPresented: isPresented, titleVisibility: .visible) {
            Button("Delete call", role: .destructive, action: delete)
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(call.record.origin.hasPrefix("mac-")
                 ? "It's removed from this iPhone and iCloud, and moved to the Trash on your Mac."
                 : "It's removed from this iPhone, iCloud and your Mac.")
        }
    }
}

/// Shares the transcript as text (the same text as Copy on the Mac).
struct ShareTranscriptButton: View {
    @Environment(AppModel.self) private var model
    let call: CallEntry

    var body: some View {
        let utterances = model.snapshot.utterances(call.id)
        if !utterances.isEmpty {
            ShareLink(item: TranscriptFormat.plainText(
                title: call.title, date: call.createdDate, durationSecs: call.record.durationSecs,
                utterances: utterances, names: call.record.speakerNames, me: model.me),
                      subject: Text(call.title)) {
                Label { Text("Share transcript") } icon: { Image("Icons/export") }
            }
        }
    }
}

extension View {
    func callActions(_ call: CallEntry) -> some View { modifier(CallActions(call: call)) }
}

/// "Move to folder" with every folder, plus taking the call out of its folder.
struct FolderMenu: View {
    @Environment(AppModel.self) private var model
    let call: CallEntry

    var body: some View {
        Menu {
            ForEach(model.snapshot.folders, id: \.self) { folder in
                Button {
                    model.setFolder(folder, call.id)
                } label: {
                    if call.record.folder?.caseInsensitiveCompare(folder) == .orderedSame {
                        Label { Text(folder) } icon: { Image("Icons/check-bold") }
                    } else {
                        Text(folder)
                    }
                }
            }
            if call.record.folder != nil {
                Divider()
                Button("Not in a folder") { model.setFolder(nil, call.id) }
            }
        } label: {
            Label { Text("Move to folder") } icon: { Image("Icons/folder-simple") }
        }
    }
}

/// A one-line notice in the Mac's style: hairline box, raised fill, an icon and plain words.
struct Notice: View {
    var icon: String
    var text: String
    var tint: Color = Palette.muted
    var action: (title: String, run: () -> Void)?

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, size: 18)
                .foregroundStyle(tint)
                .padding(.top, 1)
            VStack(alignment: .leading, spacing: 8) {
                Text(text)
                    .font(FonoFont.body(14, relativeTo: .subheadline))
                    .foregroundStyle(Palette.text)
                    .fixedSize(horizontal: false, vertical: true)
                if let action {
                    Button(action.title, action: action.run)
                        .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                        .foregroundStyle(Palette.accent)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .background(RoundedRectangle(cornerRadius: Radius.base).fill(Palette.raised))
        .overlay(RoundedRectangle(cornerRadius: Radius.base).strokeBorder(Palette.lineStrong, lineWidth: 1))
    }
}

/// The sync problem, if any, above a list.
struct SyncBanner: View {
    @Environment(AppModel.self) private var model
    @State private var choosing = false

    var body: some View {
        if case .problem(let message) = model.sync {
            Notice(icon: "warning", text: message, tint: Palette.warn, action: ("Choose the folder", { choosing = true }))
                .folderPicker(isPresented: $choosing)
                .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
        }
    }
}

/// A quiet empty state: the mark (or an icon, or a spinner while loading), a line, a hint.
struct EmptyState: View {
    var title: String
    var detail: String
    var icon: String?
    var loading = false

    var body: some View {
        VStack(spacing: 14) {
            Group {
                if loading {
                    ProgressView().controlSize(.regular)
                } else if let icon {
                    Icon(icon, size: 30).foregroundStyle(Palette.faint)
                } else {
                    LogoMark(size: 34).opacity(0.35)
                }
            }
            .frame(height: 36)
            Text(title)
                .font(FonoFont.body(17, weight: 600, relativeTo: .headline))
                .foregroundStyle(Palette.text)
                .multilineTextAlignment(.center)
            Text(detail)
                .font(FonoFont.body(14.5, relativeTo: .subheadline))
                .foregroundStyle(Palette.muted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(32)
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .combine)
    }
}

/// Section headers in sentence case (lists uppercase them by default).
struct SectionTitle: View {
    var text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text)
            .font(FonoFont.body(13.5, weight: 600, relativeTo: .footnote))
            .foregroundStyle(Palette.muted)
            .textCase(nil)
    }
}

extension Image {
    /// A menu icon drawn in the record red: menus tint template images with the app's green
    /// accent, even in a destructive item whose label they turn red.
    static func destructive(_ name: String) -> Image {
        guard let image = UIImage(named: name) else { return Image(name) }
        return Image(uiImage: image.withTintColor(UIColor(Palette.rec), renderingMode: .alwaysOriginal))
    }
}

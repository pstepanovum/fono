import FonoKit
import SwiftUI

/// Where a call screen opens: the call, and optionally a moment in it (from a search hit).
struct CallRoute: Hashable {
    var id: String
    var at: Double?
}

/// One call in a list: title, then when, how long and where it is filed.
struct CallRow: View {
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
            HStack(spacing: 6) {
                Text(meta)
                    .font(FonoFont.mono(12, relativeTo: .caption1))
                    .foregroundStyle(Palette.muted)
                    .lineLimit(1)
                if let note = statusNote {
                    Text(note)
                        .font(FonoFont.body(12.5, weight: 500, relativeTo: .caption1))
                        .foregroundStyle(call.record.status == .failed ? Palette.rec : Palette.warn)
                }
            }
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
    }

    private var meta: String {
        var parts = [TranscriptFormat.when(call.createdDate)]
        let length = TranscriptFormat.duration(call.record.durationSecs)
        if !length.isEmpty { parts.append(length) }
        if showFolder, let folder = call.record.folder { parts.append(folder) }
        return parts.joined(separator: " · ")
    }

    private var statusNote: String? {
        switch call.record.status {
        case .transcribing: return "Transcribing"
        case .failed: return "Not transcribed"
        case .ready: return nil
        }
    }
}

/// Swipe and long-press actions shared by every list of calls.
struct CallActions: ViewModifier {
    @Environment(AppModel.self) private var model
    let call: CallEntry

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
            .contextMenu {
                Button {
                    model.setPinned(!call.record.pinned, call.id)
                } label: {
                    Label { Text(call.record.pinned ? "Unpin" : "Pin") } icon: { Image(call.record.pinned ? "Icons/push-pin-slash" : "Icons/push-pin") }
                }
                FolderMenu(call: call)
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

/// A quiet empty state: the mark, a line, a hint.
struct EmptyState: View {
    var title: String
    var detail: String

    var body: some View {
        VStack(spacing: 14) {
            LogoMark(size: 34)
                .opacity(0.35)
            Text(title)
                .font(FonoFont.body(17, weight: 600, relativeTo: .headline))
                .foregroundStyle(Palette.text)
            Text(detail)
                .font(FonoFont.body(14.5, relativeTo: .subheadline))
                .foregroundStyle(Palette.muted)
                .multilineTextAlignment(.center)
        }
        .padding(32)
        .frame(maxWidth: .infinity)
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

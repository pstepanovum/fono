import FonoKit
import SwiftUI

/// Name a speaker, or say they are the same person as another speaker in the call. Both sync to the
/// Mac: a name as a stamped field, a join as a new transcript from this iPhone.
struct SpeakerSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let callID: String
    let key: String
    @State private var name = ""
    @State private var joining: String?
    @FocusState private var focused: Bool

    private var call: CallEntry? { model.library.call(callID) }
    private var names: [String: String] { call?.record.speakerNames ?? [:] }
    private var defaultName: String { TranscriptFormat.speakerName(key, names: [:], me: model.me) }
    private var currentName: String { TranscriptFormat.speakerName(key, names: names, me: model.me) }
    private var others: [String] {
        TranscriptFormat.speakerKeys(model.snapshot.utterances(callID)).filter { $0 != key }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    HStack(spacing: 10) {
                        Circle().fill(Palette.speaker(key)).frame(width: 9, height: 9)
                        TextField(defaultName, text: $name)
                            .font(FonoFont.body(17, relativeTo: .body))
                            .textContentType(.name)
                            .submitLabel(.done)
                            .focused($focused)
                            .onSubmit(save)
                    }
                } header: {
                    SectionTitle("Name")
                } footer: {
                    Text("Shown on your Mac too. Leave it empty for \(defaultName).")
                        .font(FonoFont.body(13, relativeTo: .footnote))
                }

                if !others.isEmpty {
                    Section {
                        ForEach(others, id: \.self) { other in
                            Button {
                                joining = other
                            } label: {
                                HStack(spacing: 10) {
                                    Circle().fill(Palette.speaker(other)).frame(width: 9, height: 9)
                                    Text(TranscriptFormat.speakerName(other, names: names, me: model.me))
                                        .font(FonoFont.body(16, relativeTo: .body))
                                        .foregroundStyle(Palette.text)
                                    Spacer()
                                    Icon("arrows-merge", size: 18).foregroundStyle(Palette.faint)
                                }
                                .contentShape(Rectangle())
                            }
                            .accessibilityHint("Joins \(currentName) with this speaker.")
                        }
                    } header: {
                        SectionTitle("Same person as")
                    } footer: {
                        Text("Their lines are joined under one name, here and on your Mac.")
                            .font(FonoFont.body(13, relativeTo: .footnote))
                    }
                }
            }
            .fonoBackground()
            .navigationTitle(currentName)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save", action: save)
                        .fontWeight(.semibold)
                }
            }
            .confirmationDialog(joinQuestion, isPresented: Binding(get: { joining != nil }, set: { if !$0 { joining = nil } }), titleVisibility: .visible) {
                Button("Join") {
                    if let joining { model.mergeSpeakers(from: key, into: joining, in: callID) }
                    dismiss()
                }
                Button("Cancel", role: .cancel) { joining = nil }
            }
        }
        .presentationDetents([.medium, .large])
        .onAppear { name = names[key] ?? "" }
    }

    private var joinQuestion: String {
        guard let joining else { return "" }
        return "Join \(currentName) with \(TranscriptFormat.speakerName(joining, names: names, me: model.me))?"
    }

    private func save() {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if clean != (names[key] ?? "") {
            Haptics.selection()
            model.renameSpeaker(key, to: clean, in: callID)
        }
        dismiss()
    }
}

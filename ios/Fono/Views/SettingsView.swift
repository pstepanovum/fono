import FonoKit
import SwiftUI

/// Library location, sync status, the owner's name and the Deepgram key.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var choosing = false

    var body: some View {
        @Bindable var model = model
        NavigationStack {
            Form {
                Section {
                    LabeledContent {
                        Text(model.locationName)
                            .font(FonoFont.body(15, relativeTo: .body))
                            .foregroundStyle(Palette.muted)
                            .multilineTextAlignment(.trailing)
                    } label: {
                        Text("Folder").font(FonoFont.body(16, relativeTo: .body))
                    }
                    HStack(alignment: .top, spacing: 10) {
                        syncIcon
                        VStack(alignment: .leading, spacing: 3) {
                            Text(syncLine)
                                .font(FonoFont.body(15, weight: 500, relativeTo: .body))
                                .foregroundStyle(Palette.text)
                            if let detail = syncDetail {
                                Text(detail)
                                    .font(FonoFont.body(13.5, relativeTo: .footnote))
                                    .foregroundStyle(Palette.muted)
                            }
                        }
                    }
                    .padding(.vertical, 2)
                    Toggle(isOn: $model.keepAudio) {
                        Text("Keep audio on this iPhone").font(FonoFont.body(16, relativeTo: .body))
                    }
                    .tint(Palette.accent)
                    Button("Check now") { model.refresh() }
                        .font(FonoFont.body(16, weight: 500, relativeTo: .body))
                    Button("Choose another folder") { choosing = true }
                        .font(FonoFont.body(16, weight: 500, relativeTo: .body))
                } header: {
                    SectionTitle("iCloud")
                } footer: {
                    Text(model.keepAudio
                         ? "Calls, transcripts, folders and pins sync through this folder. Every call's audio is downloaded to this iPhone."
                         : "Calls, transcripts, folders and pins sync through this folder. Audio downloads when you play it.")
                        .font(FonoFont.body(13, relativeTo: .footnote))
                }

                Section {
                    TextField("Your name", text: $model.me)
                        .font(FonoFont.body(16, relativeTo: .body))
                        .textContentType(.givenName)
                } header: {
                    SectionTitle("You")
                } footer: {
                    Text("Shown for your own voice in Mac transcripts.")
                        .font(FonoFont.body(13, relativeTo: .footnote))
                }

                DeepgramSection()

                Section {
                    LabeledContent {
                        Text(model.device).font(FonoFont.mono(13)).foregroundStyle(Palette.muted)
                    } label: {
                        Text("This iPhone").font(FonoFont.body(16, relativeTo: .body))
                    }
                    LabeledContent {
                        Text(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")
                            .font(FonoFont.mono(13)).foregroundStyle(Palette.muted)
                    } label: {
                        Text("Version").font(FonoFont.body(16, relativeTo: .body))
                    }
                } header: {
                    SectionTitle("About")
                }
            }
            .fonoBackground()
            .navigationTitle("Settings")
            .folderPicker(isPresented: $choosing)
        }
    }

    private var syncLine: String {
        switch model.sync {
        case .notSetUp: return "Not set up"
        case .checking: return "Checking iCloud"
        case .upToDate: return "Up to date"
        case .waiting(let n): return n == 1 ? "Waiting for 1 file from iCloud" : "Waiting for \(n) files from iCloud"
        case .problem(let message): return message
        }
    }

    private var syncDetail: String? {
        guard let mac = model.mac, let seen = mac.lastSeenDate else {
            return model.snapshot.devices.isEmpty ? nil : "Your Mac hasn't synced yet."
        }
        return "Synced with \(mac.name), \(seen.formatted(.relative(presentation: .named)))"
    }

    @ViewBuilder
    private var syncIcon: some View {
        switch model.sync {
        case .upToDate: Icon("cloud-check", size: 20).foregroundStyle(Palette.accent)
        case .problem: Icon("warning", size: 20).foregroundStyle(Palette.warn)
        default: Icon("cloud-arrow-down", size: 20).foregroundStyle(Palette.muted)
        }
    }
}

/// The phone's own Deepgram key, checked before it is kept, stored only in this iPhone's Keychain,
/// and the language recordings on this iPhone are transcribed in.
struct DeepgramSection: View {
    @Environment(AppModel.self) private var model
    @State private var hasKey = DeepgramKeychain.hasKey
    @State private var entering = false
    @State private var draft = ""
    @State private var checking = false
    @State private var message: String?
    @State private var confirmRemove = false

    var body: some View {
        Section {
            if hasKey, !entering {
                HStack(spacing: 10) {
                    Icon("check-circle", size: 20).foregroundStyle(Palette.accent)
                    Text("Key saved on this iPhone").font(FonoFont.body(16, relativeTo: .body))
                }
                Button("Replace key") { entering = true; draft = ""; message = nil }
                    .font(FonoFont.body(16, weight: 500, relativeTo: .body))
                Button("Remove key", role: .destructive) { confirmRemove = true }
                    .font(FonoFont.body(16, weight: 500, relativeTo: .body))
            } else {
                SecureField("Deepgram API key", text: $draft)
                    .font(FonoFont.mono(14))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .textContentType(.password)
                Button {
                    Task { await save() }
                } label: {
                    HStack {
                        Text(checking ? "Checking with Deepgram" : "Save key")
                        if checking { Spacer(); ProgressView() }
                    }
                }
                .font(FonoFont.body(16, weight: 500, relativeTo: .body))
                .disabled(draft.trimmingCharacters(in: .whitespaces).isEmpty || checking)
                if hasKey {
                    Button("Cancel") { entering = false; draft = ""; message = nil }
                        .font(FonoFont.body(16, relativeTo: .body))
                }
            }
            Picker(selection: Binding(get: { model.language }, set: { model.language = $0 })) {
                ForEach(Languages.all, id: \.code) { language in
                    Text(language.name).tag(language.code)
                }
            } label: {
                Text("Language").font(FonoFont.body(16, relativeTo: .body))
            }
            if let message {
                Text(message)
                    .font(FonoFont.body(13.5, relativeTo: .footnote))
                    .foregroundStyle(Palette.rec)
            }
        } header: {
            SectionTitle("Deepgram")
        } footer: {
            Text("Recordings made on this iPhone are transcribed with this key, in this language. The key never leaves this iPhone; without one, your Mac transcribes them.")
                .font(FonoFont.body(13, relativeTo: .footnote))
        }
        .confirmationDialog("Remove the Deepgram key from this iPhone?", isPresented: $confirmRemove, titleVisibility: .visible) {
            Button("Remove key", role: .destructive) {
                DeepgramKeychain.delete()
                hasKey = false
            }
        }
    }

    private func save() async {
        let key = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        checking = true
        message = nil
        let failure = await DeepgramKeyCheck.verify(key)
        checking = false
        if let failure {
            message = failure.localizedDescription
            return
        }
        do {
            try DeepgramKeychain.save(key)
            Haptics.success()
            hasKey = true
            entering = false
            draft = ""
            model.processOutbox()
        } catch {
            message = error.localizedDescription
        }
    }
}

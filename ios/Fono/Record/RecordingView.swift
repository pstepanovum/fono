import FonoKit
import SwiftUI
import UIKit

/// The recorder, full screen: the title, a large running clock, the live input level, and the
/// controls. It keeps recording when hidden or with the screen locked.
struct RecordingView: View {
    @Environment(AppModel.self) private var model
    @Environment(Recorder.self) private var recorder
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var title = ""
    @State private var startError: String?
    @State private var confirmDiscard = false
    @State private var starting = false
    @FocusState private var editingTitle: Bool

    var body: some View {
        VStack(spacing: 0) {
            topBar
            Spacer(minLength: 12)
            if let startError {
                failed(startError)
            } else {
                recording
            }
            Spacer(minLength: 12)
            if startError == nil { controls }
        }
        .padding(.horizontal, 20)
        .padding(.bottom, 12)
        .background(Palette.bg.ignoresSafeArea())
        .task { await startIfIdle() }
        .onChange(of: recorder.phase) { _, phase in
            // Stopped from the Live Activity or after an error: nothing left to show.
            if phase == .idle, !starting { dismiss() }
        }
        .confirmationDialog("Discard this recording?", isPresented: $confirmDiscard, titleVisibility: .visible) {
            Button("Discard", role: .destructive) {
                Task {
                    await recorder.discard()
                    Haptics.warning()
                    model.updateWidget()
                    dismiss()
                }
            }
            Button("Keep recording", role: .cancel) {}
        } message: {
            Text("The audio is deleted from this iPhone and never synced.")
        }
    }

    // MARK: Parts

    private var topBar: some View {
        HStack {
            Button {
                dismiss()
            } label: {
                Text("Hide")
                    .font(FonoFont.body(16, weight: 500, relativeTo: .body))
                    .frame(minHeight: 44)
            }
            .accessibilityHint("Recording carries on. Return to it from the bar at the bottom of Calls.")
            Spacer()
            if recorder.isActive {
                HStack(spacing: 7) {
                    Circle()
                        .fill(recorder.phase == .recording ? Palette.rec : Palette.faint)
                        .frame(width: 8, height: 8)
                    Text(statusWord)
                        .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                        .foregroundStyle(recorder.phase == .recording ? Palette.rec : Palette.muted)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.top, 4)
    }

    private var statusWord: String {
        switch recorder.phase {
        case .recording: return "Recording"
        case .paused: return recorder.interrupted ? "Paused by a call" : "Paused"
        case .saving: return "Saving"
        case .idle: return ""
        }
    }

    private var recording: some View {
        VStack(spacing: 18) {
            TextField("Title", text: $title, axis: .vertical)
                .font(FonoFont.display(21, weight: 500, relativeTo: .title2))
                .foregroundStyle(Palette.text)
                .multilineTextAlignment(.center)
                .lineLimit(1...3)
                .submitLabel(.done)
                .focused($editingTitle)
                .onChange(of: editingTitle) { _, editing in
                    if !editing { recorder.setTitle(title) }
                }
                .onSubmit { editingTitle = false }
                .accessibilityLabel("Title")

            TimelineView(.periodic(from: .now, by: 0.25)) { context in
                Text(TranscriptFormat.clock(recorder.elapsed(at: context.date)))
                    .font(FonoFont.mono(58, weight: 300, relativeTo: .largeTitle))
                    .monospacedDigit()
                    .foregroundStyle(recorder.phase == .recording ? Palette.text : Palette.muted)
                    .contentTransition(.numericText())
                    .accessibilityLabel("Recorded \(spoken(recorder.elapsed(at: context.date)))")
            }

            LevelMeter(levels: recorder.levels, active: recorder.phase == .recording)
                .frame(height: 72)
                .padding(.top, 6)

            Group {
                if recorder.interrupted {
                    Notice(icon: "pause-fill", text: "Paused while the microphone was needed elsewhere. Fono carries on by itself when it can, or press Resume.")
                } else if let problem = recorder.problem {
                    Notice(icon: "warning", text: problem, tint: Palette.warn)
                } else {
                    Text("Keeps recording with the screen locked.")
                        .font(FonoFont.body(13.5, relativeTo: .footnote))
                        .foregroundStyle(Palette.faint)
                }
            }
            .padding(.top, 8)
            .animation(.easeOut(duration: 0.2), value: recorder.interrupted)
        }
    }

    private var controls: some View {
        HStack(alignment: .center) {
            // Equal side columns keep Stop centred whatever the labels' widths.
            RoundControl(icon: "trash", label: "Discard", size: 56) { confirmDiscard = true }
                .disabled(!recorder.isActive)
                .frame(maxWidth: .infinity)
            Button {
                Task {
                    await model.stopRecording()
                    dismiss()
                }
            } label: {
                ZStack {
                    Circle().strokeBorder(Palette.lineStrong, lineWidth: 3)
                    Circle().fill(Palette.rec).padding(7)
                    RoundedRectangle(cornerRadius: Radius.base).fill(Color.white).frame(width: 26, height: 26)
                }
                .frame(width: 84, height: 84)
            }
            .buttonStyle(PressScale())
            .disabled(!recorder.isActive)
            .accessibilityLabel("Stop and save")
            RoundControl(icon: recorder.phase == .paused ? "microphone" : "pause-fill",
                         label: recorder.phase == .paused ? "Resume" : "Pause", size: 56) {
                Haptics.selection()
                recorder.togglePause()
            }
            .disabled(!recorder.isActive)
            .frame(maxWidth: .infinity)
        }
    }

    private func failed(_ message: String) -> some View {
        VStack(spacing: 16) {
            Icon("microphone-slash", size: 36)
                .foregroundStyle(Palette.muted)
            Text(message)
                .font(FonoFont.body(16, relativeTo: .body))
                .foregroundStyle(Palette.text)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if recorder.permission == .denied {
                Button("Open Settings") {
                    if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                }
                .buttonStyle(FonoButtonStyle(kind: .primary))
            } else {
                Button("Try again") {
                    startError = nil
                    Task { await startIfIdle() }
                }
                .buttonStyle(FonoButtonStyle())
            }
        }
        .padding(.horizontal, 12)
    }

    // MARK: Starting

    private func startIfIdle() async {
        if recorder.isActive {
            title = recorder.call?.title ?? ""
            return
        }
        guard recorder.phase == .idle else { return }
        starting = true
        defer { starting = false }
        do {
            try await model.startRecording()
            title = recorder.call?.title ?? ""
        } catch {
            startError = error.localizedDescription
        }
    }

    private func spoken(_ secs: TimeInterval) -> String {
        Duration.seconds(Int(secs)).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .wide))
    }
}

/// The input level as bars, newest on the right; quiet while paused.
struct LevelMeter: View {
    let levels: [Float]
    let active: Bool

    var body: some View {
        Canvas { context, size in
            let count = levels.count
            guard count > 0 else { return }
            let step = size.width / CGFloat(count)
            let bar = max(2, step * 0.55)
            for (i, level) in levels.enumerated() {
                let h = max(3, CGFloat(level) * size.height)
                let rect = CGRect(x: CGFloat(i) * step + (step - bar) / 2, y: (size.height - h) / 2, width: bar, height: h)
                context.fill(Path(roundedRect: rect, cornerRadius: 1), with: .color(active ? Palette.rec.opacity(0.35 + Double(level) * 0.65) : Palette.lineStrong))
            }
        }
        .animation(.linear(duration: 0.07), value: levels)
        .accessibilityHidden(true)
    }
}

/// A round outlined control with an icon (discard, pause).
struct RoundControl: View {
    let icon: String
    let label: String
    var size: CGFloat = 56
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(spacing: 6) {
                ZStack {
                    Circle().fill(Palette.raised)
                    Circle().strokeBorder(Palette.lineStrong, lineWidth: 1)
                    Icon(icon, size: size * 0.38).foregroundStyle(Palette.text)
                }
                .frame(width: size, height: size)
                Text(label)
                    .font(FonoFont.body(12.5, weight: 500, relativeTo: .caption1))
                    .foregroundStyle(Palette.muted)
            }
        }
        .buttonStyle(PressScale())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
    }
}

/// A slight shrink while pressed, so a tap is felt as well as heard.
struct PressScale: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.94 : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(.snappy(duration: 0.18), value: configuration.isPressed)
    }
}

/// The bottom of the Calls list: the record button, or while recording with the recorder hidden, a
/// bar with the running clock that brings it back.
struct RecordDock: View {
    @Environment(Recorder.self) private var recorder
    @Environment(AppModel.self) private var model
    let open: () -> Void

    var body: some View {
        Group {
            if recorder.isActive || recorder.phase == .saving {
                bar
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            } else {
                Button(action: open) {
                    ZStack {
                        Circle().strokeBorder(Palette.lineStrong, lineWidth: 3)
                        Circle().fill(Palette.rec).padding(7)
                    }
                    .frame(width: 66, height: 66)
                }
                .buttonStyle(PressScale())
                .accessibilityLabel("Record")
                .accessibilityHint("Records a conversation on this iPhone.")
                .padding(.vertical, 10)
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity)
        .background(Palette.bg.opacity(0.96))
        .overlay(alignment: .top) { Rectangle().fill(Palette.line).frame(height: 1) }
        .animation(.snappy(duration: 0.25), value: recorder.isActive)
    }

    private var bar: some View {
        HStack(spacing: 12) {
            Button(action: open) {
                HStack(spacing: 10) {
                    Circle().fill(recorder.phase == .recording ? Palette.rec : Palette.faint).frame(width: 9, height: 9)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(recorder.call?.title ?? "Recording")
                            .font(FonoFont.body(15, weight: 600, relativeTo: .subheadline))
                            .foregroundStyle(Palette.text)
                            .lineLimit(1)
                        TimelineView(.periodic(from: .now, by: 1)) { context in
                            Text("\(recorder.phase == .paused ? "Paused" : recorder.phase == .saving ? "Saving" : "Recording") · \(TranscriptFormat.clock(recorder.elapsed(at: context.date)))")
                                .font(FonoFont.mono(12, relativeTo: .caption1))
                                .foregroundStyle(Palette.muted)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityHint("Opens the recorder.")

            Button {
                Haptics.selection()
                recorder.togglePause()
            } label: {
                Icon(recorder.phase == .paused ? "microphone" : "pause-fill", size: 20)
                    .foregroundStyle(Palette.text)
                    .frame(width: 44, height: 44)
            }
            .accessibilityLabel(recorder.phase == .paused ? "Resume" : "Pause")
            Button {
                Task { await model.stopRecording() }
            } label: {
                ZStack {
                    Circle().fill(Palette.rec)
                    RoundedRectangle(cornerRadius: Radius.small).fill(Color.white).frame(width: 13, height: 13)
                }
                .frame(width: 40, height: 40)
            }
            .buttonStyle(PressScale())
            .accessibilityLabel("Stop and save")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .disabled(recorder.phase == .saving)
    }
}

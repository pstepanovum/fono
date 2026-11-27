import FonoKit
import SwiftUI

/// One call: title and details, the player, and the transcript by speaker.
struct CallDetailView: View {
    @Environment(AppModel.self) private var model
    @Environment(AudioController.self) private var audio
    let route: CallRoute
    @State private var waveform: Waveform?
    @State private var scrolledToStart = false

    var body: some View {
        if let call = model.snapshot.call(route.id) {
            content(call)
        } else {
            EmptyState(title: "This call is gone", detail: "It was deleted on another device.")
                .frame(maxHeight: .infinity)
                .background(Palette.bg)
        }
    }

    private func content(_ call: CallEntry) -> some View {
        let utterances = model.snapshot.utterances(call.id)
        let turns = TranscriptFormat.turns(utterances)
        let names = call.record.speakerNames
        return ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    header(call)
                    if call.audio != .none || call.record.hasAudio {
                        PlayerCard(call: call, waveform: waveform)
                            .padding(.top, 20)
                    }
                    if call.record.hasVideo {
                        HStack(spacing: 8) {
                            Icon("video-camera", size: 16)
                            Text("Video on the Mac")
                                .font(FonoFont.body(13.5, relativeTo: .footnote))
                        }
                        .foregroundStyle(Palette.muted)
                        .padding(.top, 12)
                    }
                    transcriptNotice(call, hasWords: !turns.isEmpty)
                        .padding(.top, 20)
                    if !turns.isEmpty {
                        speakersLine(TranscriptFormat.speakerKeys(utterances), names: names)
                            .padding(.top, 22)
                        LazyVStack(alignment: .leading, spacing: 4) {
                            ForEach(turns) { turn in
                                TurnView(turn: turn, name: TranscriptFormat.speakerName(turn.key, names: names, me: model.me), isNow: isNow(turn, call)) {
                                    audio.play(from: turn.start)
                                }
                                .id(turn.id)
                            }
                        }
                        .padding(.top, 16)
                    }
                }
                .padding(.horizontal, 20)
                .padding(.bottom, 48)
            }
            .background(Palette.bg)
            .refreshable { await model.refreshNow() }
            .onAppear {
                guard !scrolledToStart, let at = route.at, let target = turns.last(where: { $0.start <= at + 0.01 }) else { return }
                scrolledToStart = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {
                    withAnimation { proxy.scrollTo(target.id, anchor: .center) }
                }
            }
        }
        .navigationTitle("")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { menu(call, utterances: utterances) }
        }
        .task(id: call.id) {
            audio.load(call.id, url: model.audioURL(call.id), presence: call.audio, fallbackDuration: call.record.durationSecs)
            waveform = await model.waveform(call.id)
        }
        .onChange(of: call.audio) { _, presence in
            audio.load(call.id, url: model.audioURL(call.id), presence: presence, fallbackDuration: call.record.durationSecs)
        }
    }

    private func header(_ call: CallEntry) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(call.title)
                .font(FonoFont.display(22, weight: 500, relativeTo: .title2))
                .foregroundStyle(Palette.text)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            HStack(spacing: 6) {
                Text([TranscriptFormat.when(call.createdDate), TranscriptFormat.duration(call.record.durationSecs)].filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(FonoFont.mono(12.5))
                    .foregroundStyle(Palette.muted)
                if call.record.pinned {
                    Icon("push-pin-fill", size: 13).foregroundStyle(Palette.faint)
                }
            }
            if let folder = call.record.folder {
                HStack(spacing: 6) {
                    Icon("folder-simple", size: 14)
                    Text(folder).font(FonoFont.body(13.5, weight: 500, relativeTo: .footnote))
                }
                .foregroundStyle(Palette.muted)
            }
        }
        .padding(.top, 8)
    }

    @ViewBuilder
    private func transcriptNotice(_ call: CallEntry, hasWords: Bool) -> some View {
        switch (call.transcript, call.record.status) {
        case (.waiting, _):
            Notice(icon: "cloud-arrow-down", text: hasWords ? "A newer transcript is on its way from iCloud." : "The transcript is on its way from iCloud.")
        case (.none, .transcribing):
            Notice(icon: "waveform", text: call.record.origin.hasPrefix("iphone-") ? "Transcribing. Your Mac takes over if this iPhone can't." : "Transcribing on your Mac.")
        case (.none, .failed):
            Notice(icon: "warning", text: "This call wasn't transcribed. Transcribe it again from Fono on your Mac.", tint: Palette.warn)
        case (.none, .ready) where !hasWords:
            Notice(icon: "warning", text: "No words were heard in this call.")
        default:
            EmptyView()
        }
    }

    private func speakersLine(_ keys: [String], names: [String: String]) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(keys, id: \.self) { key in
                    HStack(spacing: 6) {
                        Circle().fill(Palette.speaker(key)).frame(width: 7, height: 7)
                        Text(TranscriptFormat.speakerName(key, names: names, me: model.me))
                            .font(FonoFont.body(13.5, weight: 500, relativeTo: .footnote))
                            .foregroundStyle(Palette.text)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .overlay(RoundedRectangle(cornerRadius: Radius.base).strokeBorder(Palette.lineStrong, lineWidth: 1))
                }
            }
        }
    }

    private func isNow(_ turn: TranscriptFormat.Turn, _ call: CallEntry) -> Bool {
        audio.callID == call.id && audio.isPlaying && audio.currentTime >= turn.start && audio.currentTime < turn.end + 0.4
    }

    private func menu(_ call: CallEntry, utterances: [Utterance]) -> some View {
        Menu {
            Button {
                model.setPinned(!call.record.pinned, call.id)
            } label: {
                Label { Text(call.record.pinned ? "Unpin" : "Pin") } icon: { Image(call.record.pinned ? "Icons/push-pin-slash" : "Icons/push-pin") }
            }
            FolderMenu(call: call)
            if !utterances.isEmpty {
                Button {
                    UIPasteboard.general.string = TranscriptFormat.plainText(
                        title: call.title, date: call.createdDate, durationSecs: call.record.durationSecs,
                        utterances: utterances, names: call.record.speakerNames, me: model.me)
                } label: {
                    Label { Text("Copy transcript") } icon: { Image("Icons/copy") }
                }
            }
            if audio.callID == call.id, audio.canRemoveDownload {
                Divider()
                Button {
                    audio.removeDownload()
                } label: {
                    Label { Text("Remove download") } icon: { Image("Icons/cloud-slash") }
                }
            }
        } label: {
            Icon("dots-three-bold", size: 22)
                .frame(width: 36, height: 36)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Call menu")
    }
}

/// One speaker's turn: the time (tap to play from there), the name, the words.
struct TurnView: View {
    let turn: TranscriptFormat.Turn
    let name: String
    let isNow: Bool
    let play: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(name)
                    .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                    .foregroundStyle(Palette.speaker(turn.key))
                Button(action: play) {
                    Text(TranscriptFormat.clock(turn.start))
                        .font(FonoFont.mono(11.5))
                        .foregroundStyle(Palette.faint)
                        .padding(.vertical, 4)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Play from \(TranscriptFormat.clock(turn.start))")
            }
            Text(turn.text)
                .font(FonoFont.body(16.5, relativeTo: .body))
                .foregroundStyle(Palette.text)
                .lineSpacing(5)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Radius.base).fill(isNow ? Palette.accentSoft : .clear))
        .padding(.horizontal, -12)
        .animation(.easeOut(duration: 0.16), value: isNow)
    }
}

/// The player: play with the download ring, the waveform as a scrubber, the times, and skips.
struct PlayerCard: View {
    @Environment(AudioController.self) private var audio
    let call: CallEntry
    let waveform: Waveform?

    private var isThis: Bool { audio.callID == call.id }
    private var duration: Double { isThis ? max(audio.duration, 0.1) : max(call.record.durationSecs, 0.1) }
    private var current: Double { isThis ? audio.currentTime : 0 }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 14) {
                PlayButton(state: isThis ? audio.download : .inCloud, isPlaying: isThis && audio.isPlaying) {
                    audio.togglePlay()
                }
                WaveformScrubber(bins: waveform?.combined, progress: current / duration) { fraction in
                    audio.seek(to: fraction * duration)
                }
                .frame(height: 40)
            }
            HStack {
                Button { audio.skip(by: -15) } label: { Icon("arrow-counter-clockwise", size: 18) }
                    .accessibilityLabel("Back 15 seconds")
                Text(TranscriptFormat.clock(current))
                    .font(FonoFont.mono(12))
                    .foregroundStyle(Palette.text)
                Spacer()
                Text(statusText)
                    .font(FonoFont.body(12.5, relativeTo: .caption1))
                    .foregroundStyle(statusColor)
                    .lineLimit(1)
                Spacer()
                Text(TranscriptFormat.clock(duration))
                    .font(FonoFont.mono(12))
                    .foregroundStyle(Palette.muted)
                Button { audio.skip(by: 15) } label: { Icon("arrow-clockwise", size: 18) }
                    .accessibilityLabel("Forward 15 seconds")
            }
            .foregroundStyle(Palette.muted)
            .disabled(!isThis || audio.download != .ready)
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: Radius.base).fill(Palette.raised))
        .overlay(RoundedRectangle(cornerRadius: Radius.base).strokeBorder(Palette.line, lineWidth: 1))
    }

    private var statusText: String {
        guard isThis else { return "" }
        switch audio.download {
        case .unavailable: return call.record.hasAudio ? "Audio not in iCloud yet" : "No audio"
        case .inCloud: return "Audio in iCloud"
        case .downloading(let fraction): return fraction.map { "Downloading \(Int($0 * 100))%" } ?? "Downloading"
        case .ready: return ""
        case .failed(let message): return message
        }
    }

    private var statusColor: Color {
        if case .failed = audio.download { return Palette.rec }
        return Palette.muted
    }
}

/// Play or pause; while iCloud downloads the audio, a ring shows how far it got.
struct PlayButton: View {
    let state: AudioController.Download
    let isPlaying: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle().fill(state == .unavailable ? Palette.hover : Palette.accent)
                switch state {
                case .downloading(let fraction):
                    if let fraction {
                        Circle()
                            .trim(from: 0, to: max(0.03, fraction))
                            .stroke(Palette.accentInk, style: StrokeStyle(lineWidth: 2.5, lineCap: .butt))
                            .rotationEffect(.degrees(-90))
                            .padding(5)
                    } else {
                        ProgressView().tint(Palette.accentInk)
                    }
                case .inCloud, .failed:
                    Icon("cloud-arrow-down", size: 22).foregroundStyle(Palette.accentInk)
                case .unavailable:
                    Icon("play-fill", size: 18).foregroundStyle(Palette.faint)
                case .ready:
                    Icon(isPlaying ? "pause-fill" : "play-fill", size: 18)
                        .foregroundStyle(Palette.accentInk)
                        .offset(x: isPlaying ? 0 : 1)
                }
            }
            .frame(width: 48, height: 48)
        }
        .buttonStyle(.plain)
        .disabled(state == .unavailable)
        .accessibilityLabel(label)
    }

    private var label: String {
        switch state {
        case .ready: return isPlaying ? "Pause" : "Play"
        case .downloading: return "Downloading audio"
        case .inCloud, .failed: return "Download and play"
        case .unavailable: return "No audio"
        }
    }
}

/// The call's loudness as bars, played part in green; drag or tap to seek.
struct WaveformScrubber: View {
    let bins: [Float]?
    let progress: Double
    let seek: (Double) -> Void

    var body: some View {
        GeometryReader { geo in
            Canvas { context, size in
                let count = max(1, Int(size.width / 3))
                let values = resample(bins, to: count)
                let played = Int(Double(count) * min(max(progress, 0), 1))
                for (i, value) in values.enumerated() {
                    let h = max(2, CGFloat(value) * size.height)
                    let rect = CGRect(x: CGFloat(i) * 3, y: (size.height - h) / 2, width: 2, height: h)
                    context.fill(Path(roundedRect: rect, cornerRadius: 1), with: .color(i < played ? Palette.accent : Palette.lineStrong))
                }
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onEnded { value in
                seek(min(max(value.location.x / geo.size.width, 0), 1))
            })
        }
        .accessibilityElement()
        .accessibilityLabel("Position")
        .accessibilityValue("\(Int(progress * 100)) percent")
        .accessibilityAdjustableAction { direction in
            seek(min(max(progress + (direction == .increment ? 0.05 : -0.05), 0), 1))
        }
    }

    /// Peaks down to `count` bars; without a waveform, a flat line.
    private func resample(_ bins: [Float]?, to count: Int) -> [Float] {
        guard let bins, !bins.isEmpty else { return Array(repeating: 0.06, count: count) }
        return (0..<count).map { i in
            let from = i * bins.count / count
            let to = max(from + 1, (i + 1) * bins.count / count)
            return min(1, (bins[from..<min(to, bins.count)].max() ?? 0) * 0.9 + 0.04)
        }
    }
}

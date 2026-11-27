import ActivityKit
import AppIntents
import FonoKit
import SwiftUI
import WidgetKit

@main
struct FonoWidgets: WidgetBundle {
    var body: some Widget {
        RecentCallsWidget()
        RecordingLiveActivity()
        RecordControl()
    }
}

// MARK: Home screen: recent calls and a record button

struct CallsEntry: TimelineEntry {
    var date: Date
    var snapshot: WidgetSnapshot
}

struct CallsProvider: TimelineProvider {
    func placeholder(in context: Context) -> CallsEntry {
        CallsEntry(date: Date(), snapshot: .preview)
    }

    func getSnapshot(in context: Context, completion: @escaping (CallsEntry) -> Void) {
        completion(CallsEntry(date: Date(), snapshot: context.isPreview ? .preview : (WidgetSnapshot.load() ?? .empty)))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<CallsEntry>) -> Void) {
        let entry = CallsEntry(date: Date(), snapshot: WidgetSnapshot.load() ?? .empty)
        // The app reloads the widget when calls change; midnight turns "Today" into "Yesterday".
        let midnight = Calendar.current.nextDate(after: Date(), matching: DateComponents(hour: 0, minute: 1), matchingPolicy: .nextTime) ?? Date().addingTimeInterval(3600)
        completion(Timeline(entries: [entry], policy: .after(midnight)))
    }
}

extension WidgetSnapshot {
    static let empty = WidgetSnapshot(calls: [], isRecording: false)
    static let preview = WidgetSnapshot(calls: [
        WidgetCall(id: "a", title: "Weekly planning", createdAt: Date().addingTimeInterval(-3_600), durationSecs: 1_860, pinned: true, note: nil),
        WidgetCall(id: "b", title: "Coffee with Sam", createdAt: Date().addingTimeInterval(-90_000), durationSecs: 2_400, pinned: false, note: nil),
        WidgetCall(id: "c", title: "Site visit", createdAt: Date().addingTimeInterval(-200_000), durationSecs: 900, pinned: false, note: nil),
    ], isRecording: false)
}

struct RecentCallsWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: WidgetSnapshot.kind, provider: CallsProvider()) { entry in
            RecentCallsView(entry: entry)
                .containerBackground(for: .widget) { Palette.bg }
        }
        .configurationDisplayName("Calls")
        .description("Your latest calls, and a button to record.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular])
    }
}

struct RecentCallsView: View {
    @Environment(\.widgetFamily) private var family
    let entry: CallsEntry

    var body: some View {
        switch family {
        case .accessoryCircular: circular
        case .accessoryRectangular: rectangular
        case .systemMedium: medium
        default: small
        }
    }

    private var calls: [WidgetCall] { entry.snapshot.calls }

    // Small: the latest call, and record.
    private var small: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                LogoMark(size: 18)
                Spacer()
                RecordLink(size: 40, isRecording: entry.snapshot.isRecording)
            }
            Spacer(minLength: 6)
            if let call = calls.first {
                Link(destination: FonoLink.call(call.id)) {
                    CallLine(call: call, titleLines: 3, now: entry.date)
                }
            } else {
                Text("No calls yet")
                    .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                    .foregroundStyle(Palette.text)
                Text("Press record to start one.")
                    .font(FonoFont.body(12, relativeTo: .caption1))
                    .foregroundStyle(Palette.muted)
            }
        }
        .widgetURL(calls.first.map { FonoLink.call($0.id) } ?? FonoLink.record)
    }

    // Medium: record on the left, three calls on the right.
    private var medium: some View {
        HStack(alignment: .top, spacing: 14) {
            VStack(alignment: .leading) {
                LogoMark(size: 18)
                Spacer()
                RecordLink(size: 52, isRecording: entry.snapshot.isRecording)
                Text(entry.snapshot.isRecording ? "Recording" : "Record")
                    .font(FonoFont.body(12, weight: 600, relativeTo: .caption1))
                    .foregroundStyle(entry.snapshot.isRecording ? Palette.rec : Palette.muted)
                    .padding(.top, 4)
            }
            Rectangle().fill(Palette.line).frame(width: 1)
            VStack(alignment: .leading, spacing: 9) {
                if calls.isEmpty {
                    Spacer()
                    Text("No calls yet")
                        .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                        .foregroundStyle(Palette.text)
                    Text("Calls from your Mac and this iPhone show up here.")
                        .font(FonoFont.body(12, relativeTo: .caption1))
                        .foregroundStyle(Palette.muted)
                    Spacer()
                } else {
                    ForEach(calls.prefix(3)) { call in
                        Link(destination: FonoLink.call(call.id)) {
                            CallLine(call: call, titleLines: 1, now: entry.date)
                        }
                    }
                    Spacer(minLength: 0)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // Lock screen.
    private var circular: some View {
        ZStack {
            AccessoryWidgetBackground()
            Image("Icons/microphone-fill")
                .renderingMode(.template)
                .resizable()
                .scaledToFit()
                .padding(13)
        }
        .widgetURL(FonoLink.record)
        .accessibilityLabel("Record with Fono")
    }

    private var rectangular: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(calls.first?.title ?? "Fono")
                .font(.headline)
                .lineLimit(1)
            if let call = calls.first {
                Text(when(call.createdAt, now: entry.date))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Text("Tap to record")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .widgetURL(FonoLink.record)
    }
}

/// A call's title over when it was and how long.
struct CallLine: View {
    let call: WidgetCall
    let titleLines: Int
    let now: Date

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                if call.pinned {
                    Image("Icons/push-pin-fill").renderingMode(.template).resizable().scaledToFit()
                        .frame(width: 10, height: 10).foregroundStyle(Palette.faint)
                }
                Text(call.title)
                    .font(FonoFont.body(14, weight: 600, relativeTo: .subheadline))
                    .foregroundStyle(Palette.text)
                    .lineLimit(titleLines)
            }
            Text([when(call.createdAt, now: now), TranscriptFormat.duration(call.durationSecs), call.note ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                .font(FonoFont.mono(10.5, relativeTo: .caption2))
                .foregroundStyle(Palette.muted)
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

private func when(_ date: Date, now: Date) -> String {
    TranscriptFormat.when(date, now: now)
}

/// The record button: a red disc in a ring, linking to the recorder.
struct RecordLink: View {
    let size: CGFloat
    let isRecording: Bool

    var body: some View {
        Link(destination: FonoLink.record) {
            ZStack {
                Circle().strokeBorder(Palette.lineStrong, lineWidth: max(2, size * 0.05))
                if isRecording {
                    Circle().fill(Palette.rec).padding(size * 0.12)
                    RoundedRectangle(cornerRadius: Radius.small).fill(Color.white).frame(width: size * 0.28, height: size * 0.28)
                } else {
                    Circle().fill(Palette.rec).padding(size * 0.12)
                }
            }
            .frame(width: size, height: size)
        }
        .accessibilityLabel(isRecording ? "Open the recording" : "Record")
    }
}

// MARK: Live Activity: lock screen and Dynamic Island

struct RecordingLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: RecordingAttributes.self) { context in
            LockScreenRecording(context: context)
                .activityBackgroundTint(Palette.bg)
                .activitySystemActionForegroundColor(Palette.text)
                .widgetURL(FonoLink.record)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    StatusLabel(state: context.state)
                        .padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    RecordingClock(state: context.state, size: 20)
                        .padding(.trailing, 4)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    HStack(spacing: 12) {
                        Text(context.attributes.title)
                            .font(FonoFont.body(14, weight: 500, relativeTo: .subheadline))
                            .foregroundStyle(.white.opacity(0.75))
                            .lineLimit(1)
                        Spacer()
                        RecordingButtons(state: context.state, size: 40)
                    }
                    .padding(.horizontal, 4)
                }
            } compactLeading: {
                HStack(spacing: 4) {
                    Circle().fill(context.state.isPaused ? Palette.faint : Palette.rec).frame(width: 7, height: 7)
                    Image("Icons/microphone-fill").renderingMode(.template).resizable().scaledToFit().frame(width: 13, height: 13)
                        .foregroundStyle(context.state.isPaused ? Palette.faint : Palette.rec)
                }
            } compactTrailing: {
                RecordingClock(state: context.state, size: 13)
                    .frame(maxWidth: 52)
            } minimal: {
                Circle().fill(context.state.isPaused ? Palette.faint : Palette.rec).frame(width: 9, height: 9)
            }
            .widgetURL(FonoLink.record)
            .keylineTint(Palette.rec)
        }
    }
}

struct LockScreenRecording: View {
    let context: ActivityViewContext<RecordingAttributes>

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                StatusLabel(state: context.state)
                Text(context.attributes.title)
                    .font(FonoFont.body(14, weight: 500, relativeTo: .subheadline))
                    .foregroundStyle(Palette.muted)
                    .lineLimit(1)
                RecordingClock(state: context.state, size: 26)
            }
            Spacer(minLength: 8)
            RecordingButtons(state: context.state, size: 46)
        }
        .padding(16)
    }
}

struct StatusLabel: View {
    let state: RecordingAttributes.ContentState

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(state.isPaused ? Palette.faint : Palette.rec).frame(width: 8, height: 8)
            Text(state.isPaused ? (state.interrupted ? "Paused by a call" : "Paused") : "Recording")
                .font(FonoFont.body(13, weight: 600, relativeTo: .footnote))
                .foregroundStyle(state.isPaused ? Palette.muted : Palette.rec)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Counts up on its own while recording; stands still while paused.
struct RecordingClock: View {
    let state: RecordingAttributes.ContentState
    let size: CGFloat

    var body: some View {
        Text(timerInterval: state.timerStart...state.timerStart.addingTimeInterval(24 * 3600),
             pauseTime: state.isPaused ? state.at : nil,
             countsDown: false,
             showsHours: true)
            .font(FonoFont.mono(size, weight: 400, relativeTo: .body))
            .monospacedDigit()
            .multilineTextAlignment(.trailing)
            .foregroundStyle(state.isPaused ? Palette.muted : Palette.text)
    }
}

/// Pause or resume, and stop, run in the app through Live Activity intents.
struct RecordingButtons: View {
    let state: RecordingAttributes.ContentState
    let size: CGFloat

    var body: some View {
        HStack(spacing: 10) {
            Button(intent: ToggleRecordingPauseIntent()) {
                ZStack {
                    Circle().fill(Palette.raised)
                    Circle().strokeBorder(Palette.lineStrong, lineWidth: 1)
                    Image(state.isPaused ? "Icons/microphone" : "Icons/pause-fill")
                        .renderingMode(.template).resizable().scaledToFit()
                        .frame(width: size * 0.4, height: size * 0.4)
                        .foregroundStyle(Palette.text)
                }
                .frame(width: size, height: size)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(state.isPaused ? "Resume" : "Pause")

            Button(intent: StopRecordingIntent()) {
                ZStack {
                    Circle().fill(Palette.rec)
                    RoundedRectangle(cornerRadius: Radius.small).fill(Color.white).frame(width: size * 0.32, height: size * 0.32)
                }
                .frame(width: size, height: size)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Stop and save")
        }
    }
}

// MARK: Control Center, the Action button and the lock screen

struct RecordControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "dev.pstepanov.fono.ios.record") {
            ControlWidgetButton(action: StartRecordingIntent()) {
                Label("Record", systemImage: "mic.fill")
            }
        }
        .displayName("Record with Fono")
        .description("Opens Fono and starts recording a conversation.")
    }
}

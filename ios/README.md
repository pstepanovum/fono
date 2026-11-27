# Fono for iPhone

Native SwiftUI app (iOS 18+, iPhone only, bundle id `dev.pstepanov.fono.ios`) that shows the calls
Fono on the Mac mirrors to iCloud Drive (`docs/SYNC.md`, option A).

- `FonoKit/`: the model, the merge rule (`Sync/Fields.swift` is the same function as
  `src-tauri/src/sync_merge.rs`), the coordinated mirror store, search, Keychain.
- `Fono/`: the app (Calls, Folders, Search, Settings, the call screen and player, and
  `Record/`: the recorder, its screen and the record dock).
- `FonoKit/Record`, `FonoKit/Transcribe`: the phone's own library of recordings (call ids,
  waveform), and the Deepgram client (Nova-3, diarized, every voice on channel 1).
- `FonoWidgets/`: the home screen and lock screen widget (recent calls, record), the recording
  Live Activity (lock screen and Dynamic Island, with pause and stop), and a Control Center control.
- `Shared/`: compiled into both the app and the widget extension: the theme, the Live Activity
  attributes and intents, `fono://` links and the widget's data in the App Group
  `group.dev.pstepanov.fono`.
- `FonoKitTests/`: unit tests, including the shared cases in `../sync-fixtures/merge/`.
- `Fixtures/sample-mirror/`: a made-up mirror, regenerated with
  `python3 ios/scripts/make-sample-mirror.py ios/Fixtures/sample-mirror` (from the repo root).
- Icons: `node ios/scripts/phosphor-icons.mjs` copies the Phosphor icons into the asset catalog.

```sh
cd ios
xcodegen   # after changing project.yml
xcodebuild -project Fono.xcodeproj -scheme Fono -destination 'platform=iOS Simulator,name=iPhone 17' test
```

To try it in the Simulator without iCloud, launch with `FONO_MIRROR` set to a copy of the sample
mirror (the scheme has it, unticked; it edits files, so use a copy).

## Recording on the iPhone

A recording goes to `Application Support/Calls/<id>/audio.m4a` (AAC mono, 24 kHz, 48 kbps), never
straight into iCloud. When it stops, the app publishes `audio.m4a`, `waveform.json` and
`call.<iphone>.json` (`status: transcribing`) to the mirror, transcribes with the phone's own
Deepgram key if there is one, publishes `transcript.<iphone>.json` with `status: ready`, and then
removes its local copy. Without a key, after a refused key, or after five failed tries offline, the
Mac transcribes it after its grace period. A recording the app was closed during is saved on the
next launch if its file can be read.

# Fono for iPhone

Native SwiftUI app (iOS 18+, iPhone only, bundle id `dev.pstepanov.fono.ios`, team V7H9Y9K6Z7).
It shows the calls Fono on the Mac keeps in iCloud Drive, edits them, and records in-person
conversations that then appear on the Mac.

## How sync works

The full design is `../docs/SYNC.md` (option A). In short:

- Both devices share a plain folder, `iCloud Drive/Fono/` (on the Mac,
  `~/Library/Mobile Documents/com~apple~CloudDocs/Fono/`). No CloudKit and no iCloud container:
  the Mac app needs no entitlement, and the iPhone reaches the folder through a one-time folder
  pick kept as a security-scoped bookmark.
- Every file is written by one device only, so iCloud never makes conflict copies:
  `call.<device>.json` (title, folder, pin, speaker names, transcript pointer, each with a time
  stamp), `transcript.<device>.json`, `waveform.json`, `audio.m4a` (written once, by the device
  that recorded it), and `deleted.json` when a call is deleted. Folder lists are
  `library/folders.<device>.json`; devices say hello in `devices/<device>.json`.
- For each field the newest stamp wins (ties go to the greater device id). The rule is the same
  pure function on both sides (`src-tauri/src/sync_merge.rs`, `FonoKit/Sync/Fields.swift`) and
  both run the shared cases in `../sync-fixtures/merge/`.
- The Mac publishes its calls (transcripts first, then audio as the existing `listen.m4a`; the FLAC
  stays on the Mac) and adopts iPhone recordings into its library as "Recorded on iPhone". If the
  phone has not transcribed one after 2 minutes, the Mac does (Settings, on by default).
- The phone shows everything at once from a saved snapshot, downloads audio only when played
  (or all of it with "Keep audio on this iPhone"), and checks on open, pull to refresh, after an
  edit and in background refresh.
- Nothing secret goes to iCloud. The phone's Deepgram key stays in this iPhone's Keychain.

## Turning sync on (the owner's steps)

1. On the Mac, install the Fono build from this branch (it is not in /Applications yet), open
   Fono, Settings, iCloud, and switch on "Sync with iCloud". It checks that iCloud Drive is on,
   then copies calls newest first: transcripts for every call, then audio (about 165 MB for the
   current library). The status line says how far it is; it picks up again after a quit.
2. On the iPhone, open Fono, tap "Choose the Fono folder", pick iCloud Drive, then the `Fono`
   folder (pick iCloud Drive itself if the Mac has not made it yet; Fono creates it).
3. Optional: Settings, Deepgram, paste a key so the phone transcribes its own recordings. Without
   one the Mac transcribes them when it next sees them.

Turning sync off on the Mac leaves the iCloud folder alone; "Remove Fono's copy from iCloud" deletes
it after a confirmation. The Mac's own library is never touched by either.

## Building

```sh
cd ios
xcodegen   # after changing project.yml
xcodebuild -project Fono.xcodeproj -scheme Fono -destination 'platform=iOS Simulator,name=iPhone 17' test
```

To try it in the Simulator without iCloud, launch with `FONO_MIRROR` set to a copy of the sample
mirror (the scheme has it, unticked; it edits files, so use a copy):

```sh
cp -R Fixtures/sample-mirror /tmp/fono-mirror
SIMCTL_CHILD_FONO_MIRROR=/tmp/fono-mirror xcrun simctl launch booted dev.pstepanov.fono.ios
```

### On the iPhone

The App Group `group.dev.pstepanov.fono` (shared by the app and the widget) is not registered
yet: the App Store Connect API cannot create App Groups, and `xcodebuild -allowProvisioningUpdates`
with the API key fails ("Authentication failed ... bearer token"), presumably because the key
cannot manage signing. Until it is registered, build without entitlements, which signs with the
team's wildcard profile:

```sh
mkdir -p build
printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict/></plist>\n' > build/empty.entitlements
FLAGS=(-project Fono.xcodeproj -scheme Fono -configuration Release
       -destination "platform=iOS,id=<UDID>" -derivedDataPath build/device
       DEVELOPMENT_TEAM=V7H9Y9K6Z7 CODE_SIGN_STYLE=Automatic
       "CODE_SIGN_ENTITLEMENTS=$PWD/build/empty.entitlements")
xcodebuild "${FLAGS[@]}" build
xcrun devicectl device install app --device <UDID> build/device/Build/Products/Release-iphoneos/Fono.app
```

Everything works in that build except the widget's list of recent calls (the widget and the app
cannot share data without the group; the record button, the Live Activity and the Control Center
control still work). To get it back: sign in to Xcode with the team account once (Xcode,
Settings, Accounts), or add the App Group on developer.apple.com (Identifiers, App Groups,
`group.dev.pstepanov.fono`, then enable it on `dev.pstepanov.fono.ios` and register
`dev.pstepanov.fono.ios.widgets` with it), and build with the entitlements as committed.

## Recording on the iPhone

A recording is captured as 16-bit PCM in `Application Support/Calls/<id>/audio.caf`, never straight
into iCloud. PCM in CAF stays readable up to the last sample if iOS kills the app, so a recording
cut off that way is still saved at the next launch (AAC, in any container, is unreadable until it
is closed). When it stops, `FonoKit/Record/CaptureFile.swift` encodes `audio.m4a` (AAC mono,
24 kHz, 48 kbps) and removes the capture; the app publishes `audio.m4a`, `waveform.json` and
`call.<iphone>.json` (`status: transcribing`), transcribes with the phone's own Deepgram key if
there is one (Nova-3, diarized, every voice on channel 1), publishes `transcript.<iphone>.json`
with `status: ready`, and then removes its local copy. Without a key, after a refused key, or
after five failed tries offline, the Mac transcribes it after its grace period.

## Layout

- `FonoKit/`: the model, the merge rule, the coordinated mirror store, search, Keychain, the
  phone's own library of recordings (`Record/`) and the Deepgram client (`Transcribe/`).
- `Fono/`: the app (Calls, Folders, Search, Settings, the call screen and player, and `Record/`:
  the recorder, its screen and the record dock).
- `FonoWidgets/`: the home and lock screen widget, the recording Live Activity (lock screen and
  Dynamic Island, with pause and stop) and a Control Center control.
- `Shared/`: compiled into the app and the widget: the theme, the Live Activity attributes and
  intents, `fono://` links (`fono://record`, `fono://call?id=`) and the widget's data.
- `FonoKitTests/`: unit tests, including the shared merge cases.
- `Fixtures/sample-mirror/`: a made-up mirror, regenerated with
  `python3 ios/scripts/make-sample-mirror.py ios/Fixtures/sample-mirror` (from the repo root).
- `docs/screens/`: Simulator screenshots of every screen (dark, light, largest text sizes).
- Icons: `node ios/scripts/phosphor-icons.mjs` copies the Phosphor icons into the asset catalog.

## Testing sync end to end on the Mac

`fono --sync [on|off|pass|status]` runs one sync pass with no window, so it can run beside the
installed Fono. Point it at scratch folders:

```sh
FONO_HOME=/tmp/fono-e2e/home FONO_MIRROR=/tmp/fono-e2e/mirror/Fono \
  src-tauri/target/release/fono --sync on
```

`FONO_HOME` moves the settings and library, `FONO_MIRROR` the shared folder. Edits can be made
with `fono --mcp` under the same variables, and the Simulator app can be pointed at the same
`FONO_MIRROR` to play the phone.

## Known limits

- Not tried on a real iPhone yet beyond installing and launching: real iCloud Drive and the folder
  pick, the bookmark across launches, background recording with the screen locked, the pause for
  a phone call, a real Deepgram key, the Live Activity, the Dynamic Island and the widgets.
- The widget's recent calls need the App Group (above).
- Changing the title during a recording does not update the Live Activity until it ends.
- A call deleted on the Mac while sync is off stays on the iPhone.
- Edits made through `fono --mcp` reach the phone on the Mac's next check (up to 5 minutes).
- Settings use the system grouped list, whose rounded sections and text fields are rounder than
  Fono's 2 to 3 point corners; iOS offers no way to change them.
- A recording uses about 170 MB an hour on the phone while it runs; the encoded m4a is about
  21 MB an hour.

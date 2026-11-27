# Fono for iPhone

Native SwiftUI app (iOS 18+, iPhone only, bundle id `dev.pstepanov.fono.ios`) that shows the calls
Fono on the Mac mirrors to iCloud Drive (`docs/SYNC.md`, option A).

- `FonoKit/`: the model, the merge rule (`Sync/Fields.swift` is the same function as
  `src-tauri/src/sync_merge.rs`), the coordinated mirror store, search, Keychain.
- `Fono/`: the app (Calls, Folders, Search, Settings, the call screen and player).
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

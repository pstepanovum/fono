# Sync with iCloud

Fono on the Mac and Fono on the iPhone share calls through a plain folder in the owner's iCloud
Drive. Each device keeps its own library and stays the authority for it; the iCloud folder is a
mirror that both devices read from and write to. Nothing in this design moves the Mac library back
into iCloud: that was undone on purpose on 2026-11-12 (big FLAC files, eviction from the Mac).

## Decision

**Option A: a plain iCloud Drive folder, `~/Library/Mobile Documents/com~apple~CloudDocs/Fono/`.**
The Mac app writes it with ordinary file calls. The iPhone app gets lasting access to it through a
one-time folder pick (UIDocumentPicker, then a security-scoped bookmark).

### What was tested on this Mac (macOS 26.6, 2026-11-26)

| Test | Result |
| --- | --- |
| An unsandboxed process with no entitlements creates folders and files under `com~apple~CloudDocs/` | Works. `brctl status` showed them queued, then uploaded. |
| They actually reach iCloud | Yes. A 15-byte JSON and a 2 MB file read `ubiquitousItemIsUploaded = true` after about 2 to 3 minutes. For the first minute or two `ubiquitousItemUploadingError` read "Couldn't access your iCloud account" while `brctl` showed `pending-sync-up`: a status that clears by itself, not a real failure. The sync status in the UI must not treat it as an error until it has stayed for more than 10 minutes. |
| The same process creates `~/Library/Mobile Documents/iCloud~dev~pstepanov~fono/` (option B) | Refused: `mkdir: Permission denied` (the Mobile Documents folder is `dr-x------`). `brctl status iCloud.dev.pstepanov.fono` answers `Client zone not found`. |
| Can an unentitled process write into an app container that already exists | Not tested, so that no other app's container was touched (the Margin container is there). It might work once the iPhone app creates the container, but nothing promises it, and the Mac would depend on the phone having run first. |

The probe folder was deleted afterwards. The owner's call library was only read (sizes), never written.

### Why A

1. **It works today with the Mac app as it is**: ad-hoc signed, no entitlements, no provisioning
   profile. Shown above, not assumed.
2. **The phone needs no iCloud entitlement either.** Folder access through the document picker
   needs no capability, so the iPhone app's signing stays simple.
3. **Neither side depends on the other having run first.** B needs the container to exist on the
   Mac, which for an unentitled app happens only by luck. C needs an entitled Mac helper.
4. **The owner can see and rescue it.** The mirror is a normal folder in Finder and the Files app.
   If either app breaks, the transcripts are still readable JSON and the audio plays.
5. **Same sync engine underneath.** A and B both ride iCloud Drive; A only gives up B's
   `NSMetadataQuery` live updates on the phone, which this design does not need (see "When the phone
   looks").

### Why not B or C

- **B (app container `iCloud.dev.pstepanov.fono`)**: native and tidy on the phone, but the Mac app
  cannot create the container (tested) and writing into one it did not create is unsupported. Doing
  B properly means signing the Mac app with Developer ID plus an embedded provisioning profile that
  carries `com.apple.developer.icloud-container-identifiers`, for every build, including the
  `--mcp` binary and dev builds. That is a lot of new machinery for one benefit (live change
  notifications on the phone). Keep B as the fallback if A ever fails in practice; the file layout
  below works unchanged inside a container's `Documents/`.
- **C (CloudKit + CKAsset)**: the most control, but it needs the same entitled signing as B plus a
  schema, a record-change engine and its own conflict handling on both sides. Not worth it for one
  user with two devices, and a CloudKit-only copy is invisible in Finder.

## Principles

- **Local first.** Each device records, edits and reads from its own library. The mirror is written
  after the fact and read when convenient. Every feature works offline; iCloud queues uploads by
  itself.
- **One writer per file.** No file in the mirror is ever written by two devices. Every device writes
  files tagged with its own device id, and readers merge them. iCloud conflict copies therefore cannot
  happen for metadata, and the merge rule is ours, not iCloud's.
- **Small things eagerly, audio on demand.** Metadata and transcripts (a few KB each) are copied and
  downloaded right away. Audio is a compressed copy, uploaded once, and downloaded on the phone only
  when the owner plays it (or asks to keep it).
- **The FLAC never leaves the Mac.** The mirror holds `audio.m4a`, never `audio.flac`.
- **Audio is only removed when the owner deletes the call**, and then through a tombstone, never by
  a file that seems to be missing.
- **No secrets in iCloud.** No key, no settings file, nothing from the Keychain.

## Devices

Each install has a device id, made once and kept locally:

- Mac: `syncDevice` in `settings.json`, e.g. `mac-3f9a2c`.
- iPhone: in UserDefaults, e.g. `iphone-81d0e4`.

Format: `mac-` or `iphone-` plus 6 lowercase hex characters. It appears in file names, so it must
never contain anything else. Reinstalling makes a new id; old files from a gone device are still
read and merged (they just never change again).

## File layout

```
~/Library/Mobile Documents/com~apple~CloudDocs/Fono/
  fono-sync.json                     format marker (written once, by whoever creates the folder)
  devices/
    <device>.json                    { device, name: "Pavel's MacBook Pro", kind: "mac", lastSeen }
  library/
    folders.<device>.json            this device's folder list and order, with a stamp
  calls/
    <call id>/
      call.<device>.json             this device's view of the call's metadata, with per-field stamps
      transcript.<device>.json       only written by a device that produced or changed the transcript
      waveform.json                  600-bin [you, them] peaks, written by the audio owner
      audio.m4a                      compressed listening copy, written once by the audio owner
      deleted.json                   tombstone; present means the call was deleted
```

`<call id>` is the existing id, `YYYY-MM-DD HH.MM.SS` (with ` (2)` on a clash), so the mirror reads
naturally in Finder and matches the local folder names. Before creating a call, both apps check the
mirror as well as the local library for a clash.

Not synced: `audio.flac`, `listen.m4a` (it becomes the mirror's `audio.m4a`), `waveform-<n>.json`
caches, `video.mp4`, `*.partial.*`, `settings.json`, `ui.log`, `last-*.json`, the Keychain.

### fono-sync.json

```json
{ "format": 1, "created": "2026-11-27T14:02:11.123Z", "by": "mac-3f9a2c" }
```

A reader that finds a higher `format` than it knows stops syncing and says "Update Fono on this
device to keep syncing", rather than guessing.

### call.<device>.json

The fields of `Call` in `store.rs` that mean the same thing on every device, plus a stamp per field:

```json
{
  "id": "2026-11-13 09.05.10",
  "origin": "mac-3f9a2c",
  "audioOwner": "mac-3f9a2c",
  "createdAt": "2026-11-13T09:05:10.680174-05:00",
  "durationSecs": 231.84,
  "status": "ready",
  "hasAudio": true,
  "audioBytes": 1196902,
  "hasVideo": false,
  "title": "UM CRANE I-9 verification",
  "folder": null,
  "pinned": false,
  "speakers": { "1:0": "Danelie Ramirez" },
  "transcript": { "by": "mac-3f9a2c", "sha256": "…", "utterances": 84 },
  "stamps": {
    "title":          { "at": "2026-11-16T16:30:02.114Z", "by": "mac-3f9a2c" },
    "folder":         { "at": "2026-11-13T14:05:10.680Z", "by": "mac-3f9a2c" },
    "pinned":         { "at": "2026-11-13T14:05:10.680Z", "by": "mac-3f9a2c" },
    "speakers.1:0":   { "at": "2026-11-16T16:30:02.114Z", "by": "mac-3f9a2c" },
    "transcript":     { "at": "2026-11-13T14:20:44.020Z", "by": "mac-3f9a2c" }
  }
}
```

- Editable fields carry stamps: `title`, `folder`, `pinned`, each speaker name as
  `speakers.<key>` (so renaming two different speakers on two devices both survive), `transcript`,
  and later `summary` (small text, same rule).
- `createdAt`, `origin`, `audioOwner`, `durationSecs`, `hasAudio`, `audioBytes`, `hasVideo` are set
  by the call's origin and not edited elsewhere.
- `status` is published only as `ready`, `transcribing` or `failed`, and only once the audio is
  saved: a call that is still `recording` or `saving` is not in the mirror yet. `error`, `warning`
  and `devices` stay local (they describe one machine).
- A removed speaker name (merge_speakers drops it) is written as `null` with a stamp, so it does not
  come back from an older file.

### transcript.<device>.json

The same array of `Utterance` (`start`, `end`, `channel`, `speaker`, `text`) that `transcript.json`
holds today. The winning transcript is the one named by the winning `transcript` stamp across all
`call.*.json` files (`by` says whose file to read; `sha256` lets a reader confirm it has the right
version and wait if iCloud has not delivered it yet). A device that adopts another device's newer
transcript deletes its own `transcript.<device>.json`; it may only ever delete its own files.

### library/folders.<device>.json

```json
{ "names": ["Relvema", "Business", "Personal"], "stamp": { "at": "…", "by": "iphone-81d0e4" } }
```

The whole ordered list is one value: the newest stamp wins and becomes `folders.json` locally.
Folder membership lives on each call (`folder` field), so a call filed in a folder that the winning
list lacks still shows it, exactly as `store::folders()` already does.

### deleted.json

```json
{ "deletedAt": "2026-11-20T10:00:00Z", "by": "iphone-81d0e4", "title": "…" }
```

## The merge rule

For every stamped field, the value with the newest stamp across all `call.*.json` files and the
local copy wins. Ties on `at` are broken by comparing `by` as a string. The rule is a pure function
(`merge(local, remotes) -> (local', publish)`) on both platforms and must have unit tests for:
concurrent edits to different fields, the same field, a speaker removed on one side and renamed on
the other, an older device file arriving late, and a missing transcript file whose stamp has
already arrived.

### Detecting local edits on the Mac without touching every edit path

The Mac has two writers of `call.json`: the app and the separate `fono --mcp` process. Rather than
stamping in each command, the sync engine keeps a local sidecar per call,
`Calls/<id>/sync.json`:

```json
{ "published": { "title": "<hash>", "folder": "<hash>", "pinned": "<hash>", "speakers.1:0": "<hash>", "transcript": "<sha256>" },
  "stamps": { "title": { "at": "…", "by": "mac-3f9a2c" } } }
```

On each pass it hashes the current local values; any field whose hash differs from `published` was
edited locally since the last pass and gets a fresh stamp (`at` = `call.json`'s modification time,
or `transcript.json`'s for the transcript). Then it merges with the remote files, writes winning
remote values into the local `call.json` / `transcript.json`, and republishes its own
`call.<device>.json` if anything changed. Edits made through MCP are therefore synced the next time
the app runs a pass. The phone does the same with its own sidecar.

## Writing to the mirror

- Write the file to a staging folder on the same volume
  (`~/Library/Application Support/dev.pstepanov.fono/sync-staging/` on the Mac, the app's
  temporary folder on the phone), then rename it into place. iCloud sees one finished file, never a
  half-written one. Never record or encode directly into the mirror.
- On the phone, every read and write goes through `NSFileCoordinator` while the security scope is
  open. On the Mac, plain `std::fs` is fine (tested above); a read of a file iCloud has evicted
  blocks until it downloads, so reads run off the main thread with a timeout, and the engine first
  asks for the download with `NSFileManager.startDownloadingUbiquitousItemAtURL:` (objc2, already a
  dependency).
- Only publish when the content changed (compare with what is there), so idle passes cost nothing
  and iCloud is not churned.

## Audio

| | Mac call | iPhone call |
| --- | --- | --- |
| Original | `audio.flac` (stereo: you / them), local only | `audio.m4a` in the phone's library |
| Mirror | `audio.m4a`: the existing `listen.m4a` (mono AAC, 40 kbps, made by `store::playback_file`) | `audio.m4a`: the phone's own file, copied as is |
| Owner (`audioOwner`) | the Mac | the iPhone |

- The owner writes `audio.m4a` once, after the call is saved, and never again (a merge on the
  Mac, see below, is the only rewrite). It writes `waveform.json` beside it from its own data
  (`store::waveform(id, 600)` on the Mac) so the phone can draw who spoke where without decoding.
- The owner's existing library is about 9.1 hours: 806 MB as FLAC, roughly 165 MB as 40 kbps AAC,
  plus about 1 MB of transcripts.
- **The phone** lists every call with its transcript straight away and fetches audio only when the
  owner presses play (`startDownloadingUbiquitousItem`, progress shown on the play button). It
  plays from the coordinated file and keeps it; "Remove download" in the call's menu evicts it again
  (`evictUbiquitousItem`). A Settings switch "Keep audio on this iPhone" downloads all of it.
- **The Mac** downloads iPhone audio immediately, because it adopts those calls into its own
  library (next section). If "Optimize Mac Storage" later evicts the mirror's copy, nothing is lost:
  the Mac's local FLAC is the authority.
- Video stays on the Mac. The phone shows "Video on the Mac" for calls with `hasVideo`.

## Recording on the iPhone

1. The phone records into its own library (`Application Support/Calls/<id>/audio.m4a`, AAC mono,
   48 kbps at 24 kHz is plenty for Deepgram). Nothing touches the mirror while recording.
2. When the recording stops, the call is saved locally, then published: `audio.m4a`, then
   `call.<iphone>.json` with `status: "transcribing"` and `audioOwner` = the phone.
3. If the phone has a Deepgram key and is online, it transcribes (Nova-3, `diarize`, `utterances`,
   `utt_split` 1.1, no `multichannel`: one microphone) and stores every utterance on **channel 1**,
   the same as `importer.rs` does for an imported file, so everyone starts as Speaker 1, 2 and the
   owner names them. It then publishes `transcript.<iphone>.json` and `status: "ready"`.
4. If the phone has no key, or is offline for long, the Mac does it: when the Mac adopts a call with
   `status: "transcribing"` and no transcript stamp that is more than 2 minutes old, and the Mac
   setting "Transcribe iPhone recordings" is on (default on), it transcribes the adopted FLAC and
   publishes `transcript.<mac>.json`. If both happen to transcribe, the newest stamp wins and the
   other file is removed by its writer. Costs one extra transcription at worst, loses nothing.

### The Mac adopting an iPhone call

A call in the mirror with no local folder and no tombstone, whose origin is not this Mac, becomes a
local call:

- `Calls/<id>/audio.flac` is decoded from the mirror's `audio.m4a` with `afconvert` the way
  `importer::convert` does it (16 kHz, everything on the "them" channel, the "you" channel silent),
  so search, playback, waveform, retranscribe and MCP work exactly as for any other call.
- `call.json` gets the merged metadata, `devices: "Recorded on iPhone"`, and
  `transcript.json` the winning transcript.
- The Mac never publishes its own `audio.m4a` for it; the phone owns that file.

The importer's helper should be split so that both import and adoption call one
`decode_to_call_flac(source, dir)` function.

## Deleting

- Deleting a call on either device writes `deleted.json` in its mirror folder, then removes that
  device's own files in the folder (`call.<device>.json`, `transcript.<device>.json`, and
  `audio.m4a` / `waveform.json` if it is the audio owner).
- Every other device, on seeing `deleted.json`: the Mac moves its local call to the Trash with the
  existing `store::trash` (so it can still be restored from Finder), the phone removes its local copy;
  then each removes its own files from the folder, and the audio owner removes `audio.m4a`.
- Audio is removed for no other reason. A missing `call.*.json` or a folder that iCloud has not
  delivered yet is never read as a deletion.
- The tombstone stays for 90 days so a device that was offline for weeks still learns of the
  deletion; then any device removes the folder once only `deleted.json` is left in it.
- Restoring a call from the Mac's Trash after its tombstone was written: the next pass sees a local
  call whose id has a tombstone older than the local folder's restore and publishes it again with
  fresh stamps (removing `deleted.json`). Edge case; worth a test, not worth more design.
- `merge_calls` (in the owner's working tree): the merged call keeps the earliest id; the other ids
  get tombstones; the Mac republishes `audio.m4a`, `waveform.json` and the transcript for the kept
  id. Calls whose audio the phone owns cannot be merged until adopted (they always are on the Mac,
  so in practice merge runs on the Mac only).

## When each side looks

- **Mac**: a pass at launch, after every local change (the existing `changed(app)` hook), on file
  events in the mirror (FSEvents through the `notify` crate, debounced 2 s), and every 5 minutes.
  Passes run on a background thread, one at a time.
- **iPhone**: a pass when the app comes to the foreground, on pull to refresh, after a local edit,
  and in a `BGAppRefreshTask` when iOS allows one. Each pass does a coordinated read of `calls/`,
  then `startDownloadingUbiquitousItem` for every `call.*.json`, `transcript.*.json` and
  `deleted.json` it does not have current, and merges what has arrived; what has not arrived is
  merged on the next pass. Files may also appear as legacy placeholders (`.name.icloud`) on some
  iOS versions: treat `.<name>.icloud` as `<name>` not yet downloaded.

No `NSMetadataQuery` is required. The phone may use one with
`NSMetadataQueryAccessibleUbiquitousExternalDocumentsScope` to react sooner, but correctness never
depends on it.

## The iPhone's access to the folder

- First run: "Sync with your Mac" opens `UIDocumentPickerViewController(forOpeningContentTypes:
  [.folder])` with a short note to choose iCloud Drive › Fono. If the folder does not exist yet
  (the Mac never turned sync on), the phone may create `Fono/` itself in the picked iCloud Drive
  location: it then writes `fono-sync.json`, and the Mac adopts the same folder when its switch is
  turned on.
- The chosen URL is saved as a bookmark (`bookmarkData(options: .minimalBookmark)` on iOS) in the
  app's own storage, resolved at every launch, and opened with
  `startAccessingSecurityScopedResource()` for the duration of a pass.
- `bookmarkDataIsStale`: make a fresh bookmark from the resolved URL and save it. If resolution
  fails (folder renamed, moved, or iCloud signed out): a banner "Choose the Fono folder in iCloud
  Drive again" and the picker. The phone's own library keeps working meanwhile.
- The phone checks the picked folder has `fono-sync.json` (or is empty and named Fono) so a wrong
  folder is caught at once.

## Secrets and settings

- The Deepgram key never enters the mirror. The Mac keeps its key in the Keychain item it has today
  (`dev.pstepanov.fono` / `deepgram`, not synchronizable). The phone asks for its own key in its
  Settings, verifies it the way `deepgram::verify_key` does, and stores it in its Keychain with
  `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` and `kSecAttrSynchronizable = false`.
- Settings are per device and not synced. The phone asks for the owner's name and language on first
  run (defaulting to the device owner's first name and the system language).
- `devices/<device>.json` carries a device name and last-seen time only, for the "Synced with
  Pavel's MacBook Pro, 2 minutes ago" line.

## Turning it on: the Mac (migration)

Settings gets a section **iCloud** with one switch, **Sync with iCloud**, off by default.

Turning it on:

1. Check `~/Library/Mobile Documents/com~apple~CloudDocs/` exists and is writable. If not: "Turn on
   iCloud Drive in System Settings, then try again." The switch stays off.
2. Make the device id if there is none, create `Fono/` with `fono-sync.json`, `devices/`,
   `library/`, `calls/` (or adopt them if the phone made them first), and write
   `devices/<mac>.json`.
3. Copy existing calls in the background, newest first, in two rounds:
   - Round one, all calls: `call.<mac>.json` (stamps seeded from `call.json`'s modification time),
     `transcript.<mac>.json`, `waveform.json`, the local `sync.json`. A few MB in total, so the
     phone sees the whole list within minutes.
   - Round two, audio: make `listen.m4a` where missing (`store::playback_file`), copy it to the
     mirror as `audio.m4a`. Calls that are still recording, saving or transcribing wait for their
     next state change.
   - Progress line under the switch: "Copying 12 of 15 calls to iCloud" then "Up to date". The work
     resumes after a quit, since each step is idempotent (skip what is already published).
4. From then on every new call is published when it reaches `ready` (or `failed` with audio).

Turning it off stops all passes and leaves the iCloud folder as it is. A separate button, **Remove
Fono's copy from iCloud**, behind an in-app confirm, deletes `Fono/` from iCloud Drive (all devices
lose the mirror; each keeps its own library). The local library is never touched by either.

The `fono --mcp` process never syncs; it only edits the local library, which the app picks up on
its next pass.

## Status the owner sees

- Mac Settings › iCloud: "Up to date", "Copying 3 of 15 calls", "Waiting for iCloud" (uploads
  queued, e.g. offline), or a real problem in plain words ("iCloud Drive is off on this Mac").
- Each call in the Mac list may show a small cloud glyph only while it is not yet uploaded
  (`ubiquitousItemIsUploaded` false for more than 10 minutes), never a decoration otherwise.
- iPhone: the same one line in Settings, and per call "Audio in iCloud" / a download progress ring
  on play.

## Pieces to build

Mac (Rust, `src-tauri/src/`):

- `sync.rs`: device id, mirror paths, staging and atomic publish, the pass (publish local, merge
  remote, adopt, tombstones), the FSEvents watcher, progress for the UI.
- `sync_merge.rs`: the pure merge rule and stamp detection, with the unit tests listed above.
- `importer.rs`: split out `decode_to_call_flac` for adoption.
- `store.rs`: `Settings.sync_enabled`, `Settings.sync_device`; the clash check against the mirror in
  `new_call`; `trash` also writes the tombstone when sync is on.
- `lib.rs`: commands `sync_status`, `set_sync_enabled`, `remove_icloud_copy`; call the pass from
  `changed(app)`.
- UI: the Settings section and the per-call glyph, in the existing design language.

iPhone (native Swift and SwiftUI recommended: `NSFileCoordinator`, security-scoped bookmarks,
`AVAudioRecorder` and background audio are first-class there):

- The same merge rule as a Swift module with the same test cases, plus a shared JSON fixture folder
  both test suites read, so the two implementations cannot drift.
- Folder pick and bookmark, the pass, on-demand audio, recording, Deepgram client, Keychain key.
- Bundle id `dev.pstepanov.fono.ios`, team V7H9Y9K6Z7. Option A needs **no iCloud capability**; the
  bundle id needs only Background Modes (audio) for recording with the screen locked. Enabling iCloud
  Documents on it does no harm and keeps option B open, but nothing here uses it.

## Testing without touching the real library

- `FONO_HOME` (new env override) moves `config_dir()` and therefore `Calls/` to a scratch folder;
  `FONO_MIRROR` moves the mirror root. Tests and manual runs use both, pointing the mirror at a
  scratch folder under `com~apple~CloudDocs/FonoTest/` for real iCloud runs or a plain temp folder
  for unit tests. `/Applications/Fono.app` and the owner's `Calls/` are never used by tests.
- Two-device simulation for the pass: two scratch homes with different device ids sharing one plain
  temp mirror.

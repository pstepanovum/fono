# Fono

Record a call on your Mac, get the transcript with every speaker.

- **Record** (or ⌥⌘R from any app) captures your microphone and the Mac's own sound as two channels. No OBS, no virtual audio driver: the system sound comes from a Core Audio process tap (macOS 14.2+).
- **Stop** saves a stereo FLAC to `~/Documents/Fono/<date>/` and sends it to Deepgram (Nova-3, per-channel transcription plus speaker separation). You are always the microphone channel; everyone else is Speaker 1, 2, … until renamed.
- **Copy transcript** gives `[mm:ss] Name: text` per turn. **Search** (⌘F) looks through titles, speaker names and every transcript.
- The Deepgram key lives in the macOS Keychain.

## MCP

`Fono --mcp` is a local stdio MCP server over the same folders (list, search, read transcripts, rename speakers and calls). It opens no window and has no network access.

```
claude mcp add --scope user fono -- /Applications/Fono.app/Contents/MacOS/fono --mcp
```

## Develop

```
npm install
npm run tauri dev        # the app
npx vite                 # the UI alone in a browser, on sample data
cd src-tauri && cargo test
npx tauri build --bundles app
```

# Fono

Record a call on your Mac, get the transcript with every speaker.

- **Record** (or ⌥⌘R from any app) captures your microphone and the Mac's own sound as two channels. No OBS, no virtual audio driver: the system sound comes from a global Core Audio process tap (macOS 14.2+), so it hears every app on every output device. If the output or the microphone changes mid-call, the capture follows it and the gap is padded so both channels stay in step. If other apps are playing but nothing reaches Fono for 12 seconds, the recording card turns red.
- **Audio check** (Settings, or the start screen) plays a chime and confirms both sides are heard.
- **Stop** saves a stereo FLAC to `~/Library/Application Support/dev.pstepanov.fono/Calls/<date>/` (not Documents, which iCloud may sync and evict) and sends it to Deepgram (Nova-3, per-channel transcription plus speaker separation). You are always the microphone channel; everyone else is Speaker 1, 2, … until renamed.
- **Copy transcript** gives `[mm:ss] Name: text` per turn. **Search** (⌘F) looks through titles, speaker names and every transcript.
- **Merge with…** joins a call with another (a meeting recorded in parts): the audio end to end, the transcripts with their times moved along, nothing transcribed again. The merged call keeps the earlier one's date; the originals go to the Trash. Other people in the later part are numbered on (a second "Speaker 1" becomes a new speaker) unless they carry the same name, so merge speakers afterwards where they are the same person.
- The Deepgram key lives in the macOS Keychain.

## MCP

`Fono --mcp` is a local stdio MCP server over the same folders: list, search and read calls, rename and merge speakers, rename calls, `merge_calls` (one meeting recorded in parts becomes one call), `import_audio` (any audio or video file on the Mac, transcribed and returned with speakers) and `transcribe_call`. It opens no window, cannot record or delete (a merge moves the originals to the Trash), and sends nothing anywhere except audio to Deepgram for transcription.

**Import:** the Import button or a file dropped on the window brings in mp3, m4a, wav, aiff, flac, ogg, opus, mp4, mov (decoded by macOS) and mkv, webm (via ffmpeg when installed).

```
claude mcp add --scope user fono -- /Applications/Fono.app/Contents/MacOS/fono --mcp
```

## Develop

```
npm install
npm run tauri dev        # the app
npx vite                 # the UI alone in a browser, on sample data
cd src-tauri && cargo test
/Applications/Fono.app/Contents/MacOS/fono --check        # chime check, prints JSON
open -W -a Fono --args --record-test                       # real 6 s recording through the full path
npm run install-app                # build, install to /Applications, remove the build copy
```

## License

MIT. See [LICENSE](LICENSE).

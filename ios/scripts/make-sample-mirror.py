#!/usr/bin/env python3
"""Writes a made-up iCloud mirror (docs/SYNC.md layout) for tests and the Simulator.

Every name and word in it is invented; nothing comes from the owner's call library.

    python3 ios/scripts/make-sample-mirror.py ios/Fixtures/sample-mirror

The folder it writes is the mirror itself (what would be iCloud Drive/Fono). Audio is made with
afconvert from a generated tone, so it only runs on a Mac.
"""

import hashlib
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import wave

MAC = "mac-3f9a2c"
PHONE = "iphone-81d0e4"
OLD_PHONE = "iphone-0a0a0a"


def write(path, value, raw=False):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    data = value if raw else (json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode()
    with open(path, "wb") as f:
        f.write(data)
    return data


def stamp(at, by):
    return {"at": at, "by": by}


def call_record(cid, origin, created, secs, title, folder=None, pinned=False, speakers=None, transcript=None,
                stamps=None, status="ready", has_audio=True, audio_bytes=None, has_video=False):
    return {
        "id": cid,
        "origin": origin,
        "audioOwner": origin,
        "createdAt": created,
        "durationSecs": secs,
        "status": status,
        "hasAudio": has_audio,
        "audioBytes": audio_bytes,
        "hasVideo": has_video,
        "title": title,
        "folder": folder,
        "pinned": pinned,
        "speakers": speakers or {},
        "transcript": transcript,
        "stamps": stamps or {},
    }


def transcript_file(folder, by, utterances):
    data = write(os.path.join(folder, f"transcript.{by}.json"), utterances)
    return {"by": by, "sha256": hashlib.sha256(data).hexdigest(), "utterances": len(utterances)}


def u(start, end, channel, speaker, text):
    return {"start": start, "end": end, "channel": channel, "speaker": speaker, "text": text}


def waveform(bins=600, seed=1):
    you, them = [], []
    for i in range(bins):
        you.append(round(abs(math.sin(i / 17 + seed)) * (0.9 if (i // 60) % 2 == 0 else 0.1), 3))
        them.append(round(abs(math.cos(i / 11 + seed)) * (0.1 if (i // 60) % 2 == 0 else 0.8), 3))
    return [you, them]


def tone_m4a(path, secs=4.0):
    """A short two-tone AAC file, mono 40 kbps like the Mac's listen.m4a."""
    with tempfile.TemporaryDirectory() as tmp:
        wav = os.path.join(tmp, "tone.wav")
        rate = 16000
        with wave.open(wav, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(rate)
            frames = bytearray()
            for n in range(int(secs * rate)):
                freq = 330 if (n // rate) % 2 == 0 else 440
                frames += struct.pack("<h", int(6000 * math.sin(2 * math.pi * freq * n / rate)))
            w.writeframes(bytes(frames))
        os.makedirs(os.path.dirname(path), exist_ok=True)
        subprocess.run(["afconvert", "-f", "m4af", "-d", "aac", "-b", "40000", "-c", "1", wav, path], check=True)
    return os.path.getsize(path)


def main(out):
    if os.path.exists(out):
        shutil.rmtree(out)
    calls = os.path.join(out, "calls")
    write(os.path.join(out, "fono-sync.json"), {"format": 1, "created": "2026-11-20T09:00:00.000Z", "by": MAC})
    write(os.path.join(out, "devices", f"{MAC}.json"),
          {"device": MAC, "name": "Studio MacBook Pro", "kind": "mac", "lastSeen": "2026-11-26T18:40:00.000Z"})
    write(os.path.join(out, "devices", f"{PHONE}.json"),
          {"device": PHONE, "name": "Test iPhone", "kind": "iphone", "lastSeen": "2026-11-25T08:00:00.000Z"})
    write(os.path.join(out, "library", f"folders.{MAC}.json"),
          {"names": ["Clients", "Business", "Personal"], "stamp": stamp("2026-11-20T10:00:00.000Z", MAC)})
    write(os.path.join(out, "library", f"folders.{PHONE}.json"),
          {"names": ["Personal", "Clients"], "stamp": stamp("2026-11-19T10:00:00.000Z", PHONE)})

    # 1. A Mac call, pinned, filed, one speaker named, with audio and a waveform.
    cid = "2026-11-24 10.15.02"
    folder = os.path.join(calls, cid)
    ref = transcript_file(folder, MAC, [
        u(0.4, 6.1, 0, 0, "Thanks for making time. I wanted to walk through the pilot pricing before Friday."),
        u(6.5, 12.0, 1, 0, "Of course. We looked at the proposal and the monthly number works for us."),
        u(12.2, 18.9, 1, 0, "The open question is onboarding. Who runs the first two weeks?"),
        u(19.3, 27.0, 0, 0, "We do. Two sessions a week, and a shared channel for anything urgent."),
        u(27.4, 33.5, 1, 1, "Can we get the security questionnaire back by Wednesday?"),
        u(33.8, 38.0, 0, 0, "Yes, I will send it Tuesday night."),
    ])
    size = tone_m4a(os.path.join(folder, "audio.m4a"))
    write(os.path.join(folder, "waveform.json"), waveform(seed=1))
    t = "2026-11-24T15:20:00.000Z"
    write(os.path.join(folder, f"call.{MAC}.json"), call_record(
        cid, MAC, "2026-11-24T10:15:02.120544-05:00", 38.0, "Pilot pricing with Northwind",
        folder="Clients", pinned=True, speakers={"1:0": "Dana Whitfield"}, transcript=ref, audio_bytes=size,
        stamps={"title": stamp(t, MAC), "folder": stamp(t, MAC), "pinned": stamp(t, MAC),
                "speakers.1:0": stamp(t, MAC), "transcript": stamp("2026-11-24T15:21:30.000Z", MAC)}))

    # 2. A Mac call the phone renamed later: the phone's title is newer and wins.
    cid = "2026-11-22 16.40.11"
    folder = os.path.join(calls, cid)
    ref = transcript_file(folder, MAC, [
        u(0.0, 5.0, 0, 0, "Let's do the weekly planning. Three things on the list."),
        u(5.2, 11.0, 0, 1, "First the release, then the budget review, then hiring."),
        u(11.5, 16.0, 0, 0, "Release first. The build is on TestFlight since Monday."),
    ])
    write(os.path.join(folder, f"call.{MAC}.json"), call_record(
        cid, MAC, "2026-11-22T16:40:11.004211-05:00", 16.0, "Planning", folder="Business",
        transcript=ref, audio_bytes=None, has_audio=False,
        stamps={"title": stamp("2026-11-22T22:00:00.000Z", MAC), "folder": stamp("2026-11-22T22:00:00.000Z", MAC),
                "pinned": stamp("2026-11-22T22:00:00.000Z", MAC), "transcript": stamp("2026-11-22T22:01:00.000Z", MAC)}))
    write(os.path.join(folder, f"call.{PHONE}.json"), call_record(
        cid, MAC, "2026-11-22T16:40:11.004211-05:00", 16.0, "Weekly planning", folder="Business",
        transcript=ref, audio_bytes=None, has_audio=False,
        stamps={"title": stamp("2026-11-23T08:30:00.000Z", PHONE), "folder": stamp("2026-11-22T22:00:00.000Z", MAC),
                "pinned": stamp("2026-11-22T22:00:00.000Z", MAC), "transcript": stamp("2026-11-22T22:01:00.000Z", MAC)}))

    # 3. Recorded on the iPhone: everyone on channel 1, audio owned by the phone, audio in the cloud.
    cid = "2026-11-25 12.05.40"
    folder = os.path.join(calls, cid)
    ref = transcript_file(folder, PHONE, [
        u(0.0, 4.0, 1, 0, "So the coffee place on the corner closes at six now."),
        u(4.3, 9.5, 1, 1, "Then we meet at five. I will bring the sketches for the shelf."),
        u(9.8, 13.0, 1, 0, "Good. And the wood order goes in tomorrow."),
    ])
    write(os.path.join(folder, ".audio.m4a.icloud"), b"placeholder", raw=True)
    write(os.path.join(folder, f"call.{PHONE}.json"), call_record(
        cid, PHONE, "2026-11-25T12:05:40.511Z", 13.0, "Coffee with Sam", audio_bytes=52000,
        speakers={"1:1": "Sam"}, transcript=ref,
        stamps={"title": stamp("2026-11-25T17:06:00.000Z", PHONE), "folder": stamp("2026-11-25T17:06:00.000Z", PHONE),
                "pinned": stamp("2026-11-25T17:06:00.000Z", PHONE), "speakers.1:1": stamp("2026-11-25T17:10:00.000Z", PHONE),
                "transcript": stamp("2026-11-25T17:07:00.000Z", PHONE)}))

    # 4. The transcript stamp arrived but the transcript file has not.
    cid = "2026-11-26 09.00.00"
    folder = os.path.join(calls, cid)
    write(os.path.join(folder, f"call.{MAC}.json"), call_record(
        cid, MAC, "2026-11-26T09:00:00.000000-05:00", 600.0, "Standup", has_audio=False,
        transcript={"by": MAC, "sha256": "0" * 64, "utterances": 40},
        stamps={"title": stamp("2026-11-26T14:11:00.000Z", MAC), "transcript": stamp("2026-11-26T14:12:00.000Z", MAC)}))

    # 5. Deleted: has a tombstone, so it is never listed.
    cid = "2026-11-10 08.00.00"
    folder = os.path.join(calls, cid)
    write(os.path.join(folder, f"call.{MAC}.json"), call_record(
        cid, MAC, "2026-11-10T08:00:00.000000-05:00", 60.0, "Old test call", has_audio=False,
        stamps={"title": stamp("2026-11-10T13:01:00.000Z", MAC)}))
    write(os.path.join(folder, "deleted.json"), {"deletedAt": "2026-11-20T10:00:00Z", "by": MAC, "title": "Old test call"})

    # 6. Still transcribing on the phone, transcript file not written yet, call file a legacy placeholder
    #    from an old phone install next to a downloaded one.
    cid = "2026-11-26 11.30.00"
    folder = os.path.join(calls, cid)
    write(os.path.join(folder, f".call.{OLD_PHONE}.json.icloud"), b"placeholder", raw=True)
    write(os.path.join(folder, f"call.{PHONE}.json"), call_record(
        cid, PHONE, "2026-11-26T11:30:00.000Z", 95.0, "Hallway chat", status="transcribing", audio_bytes=40000,
        stamps={"title": stamp("2026-11-26T11:31:40.000Z", PHONE)}))
    write(os.path.join(folder, ".audio.m4a.icloud"), b"placeholder", raw=True)

    print("sample mirror written to", out)


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "ios/Fixtures/sample-mirror")

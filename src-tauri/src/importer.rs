//! Bringing in a recording made elsewhere (an mp3 from a phone, a meeting's mp4)
//! so it gets the same transcript, search, playback and MCP access as a call
//! recorded in Fono. Used by the window (Import, drag and drop) and by MCP.
//!
//! The file is decoded to 16 kHz, mixed to mono, and saved like a recorded call
//! with everything on the "them" channel: one mixed recording cannot tell your
//! voice apart by channel, so every voice is a speaker to name.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};

use crate::audio::{write_stereo_flac, TARGET_RATE};
use crate::store::{self, Call, Status};

/// File types offered in the picker; anything else is still tried.
pub const EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "aac", "wav", "aiff", "aif", "caf", "flac", "ogg", "opus", "webm", "mp4", "mov", "m4v", "mkv",
];

fn ffmpeg() -> Option<PathBuf> {
    ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].iter().map(PathBuf::from).find(|p| p.exists())
}

/// Creates the call right away (status Saving), so the window shows it while decoding runs.
pub fn begin(source: &Path, title: Option<String>) -> Result<Call> {
    if !source.is_file() {
        return Err(anyhow!("No file at {}", source.display()));
    }
    let name = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported recording".into());
    // The file's own date is closer to when the meeting happened than the moment of import.
    let when: DateTime<Local> = std::fs::metadata(source).and_then(|m| m.modified()).map(DateTime::from).unwrap_or_else(|_| Local::now());
    let call = store::new_call()?;
    store::update(&call.id, |c| {
        c.title = title.filter(|t| !t.trim().is_empty()).unwrap_or(name);
        c.created_at = when;
        c.status = Status::Saving;
        c.devices = Some(format!("Imported from {}", source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    })
}

/// Decodes the file into the call's audio.flac. On failure the call is marked failed with the reason.
pub fn finish(call_id: &str, source: &Path) -> Result<()> {
    let result = convert(call_id, source);
    match &result {
        Ok(secs) => {
            store::update(call_id, |c| c.duration_secs = *secs)?;
        }
        Err(e) => {
            store::update(call_id, |c| {
                c.status = Status::Failed;
                c.error = Some(format!("Could not import this file: {e:#}"));
            })?;
        }
    }
    result.map(|_| ())
}

fn convert(call_id: &str, source: &Path) -> Result<f64> {
    decode_to_call_flac(source, &store::folder(call_id)?)
}

/// Decodes any audio file into `dir/audio.flac` the way a call stores it, everything on the "them"
/// channel and the "you" channel silent. Returns the length in seconds. Shared by import and by
/// adopting a call recorded on the iPhone.
pub fn decode_to_call_flac(source: &Path, dir: &Path) -> Result<f64> {
    let decoded = dir.join("import.partial.wav");

    // macOS decodes most audio and the sound of mp4/mov itself; ffmpeg covers the rest (mkv, webm).
    let apple = std::process::Command::new("afconvert")
        .args(["-f", "WAVE", "-d", &format!("LEI16@{TARGET_RATE}")])
        .arg(source)
        .arg(&decoded)
        .output();
    if !apple.map(|o| o.status.success()).unwrap_or(false) {
        let ffmpeg = ffmpeg().ok_or_else(|| anyhow!("macOS cannot read this format, and ffmpeg is not installed"))?;
        let out = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-i"])
            .arg(source)
            .args(["-vn", "-ac", "1", "-ar", &TARGET_RATE.to_string(), "-f", "wav"])
            .arg(&decoded)
            .output()
            .context("Could not run ffmpeg")?;
        if !out.status.success() {
            let _ = std::fs::remove_file(&decoded);
            return Err(anyhow!("This file has no audio Fono can read ({})", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }

    // Mix to mono on the "them" channel; the "you" channel stays silent.
    let them = dir.join("system.wav");
    let you = dir.join("mic.wav");
    let frames = {
        let mut reader = hound::WavReader::open(&decoded)?;
        let channels = reader.spec().channels.max(1) as i32;
        let spec = hound::WavSpec { channels: 1, sample_rate: TARGET_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(&them, spec)?;
        let (mut sum, mut n, mut frames) = (0i32, 0i32, 0u64);
        for sample in reader.samples::<i16>() {
            sum += sample? as i32;
            n += 1;
            if n == channels {
                writer.write_sample((sum / channels) as i16)?;
                sum = 0;
                n = 0;
                frames += 1;
            }
        }
        writer.finalize()?;
        hound::WavWriter::create(&you, spec)?.finalize()?;
        frames
    };
    let _ = std::fs::remove_file(&decoded);
    if frames == 0 {
        return Err(anyhow!("The file has no audio"));
    }
    write_stereo_flac(&you, Some(&them), &dir.join("audio.flac"))?;
    let _ = std::fs::remove_file(&you);
    let _ = std::fs::remove_file(&them);
    Ok(frames as f64 / TARGET_RATE as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_an_mp3_onto_the_them_channel() {
        let dir = std::env::temp_dir().join(format!("fono-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("meeting.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..44_100 * 2 {
            let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
            w.write_sample(v).unwrap();
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        let mp3 = dir.join("meeting.m4a");
        assert!(std::process::Command::new("afconvert").args(["-f", "m4af", "-d", "aac"]).arg(&wav).arg(&mp3).status().unwrap().success());

        let call = begin(&mp3, None).unwrap();
        assert_eq!(call.title, "meeting");
        finish(&call.id, &mp3).unwrap();
        let saved = store::load(&call.id).unwrap();
        assert!((saved.duration_secs - 2.0).abs() < 0.2, "{}", saved.duration_secs);
        let (you, them) = store::waveform(&call.id, 50).unwrap();
        assert!(you.iter().all(|v| *v == 0.0), "your channel should be silent");
        assert!(them.iter().any(|v| *v > 0.1), "their channel should carry the audio");
        std::fs::remove_dir_all(store::folder(&call.id).unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

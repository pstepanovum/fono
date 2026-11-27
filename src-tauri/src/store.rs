//! Calls live as plain folders in ~/Documents/Fono, one per call:
//! `audio.flac`, `call.json` (title, status, speaker names) and
//! `transcript.json`. Settings sit in the app's config folder; the Deepgram key
//! is kept in the macOS Keychain, never in a file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

use crate::deepgram::Utterance;

const KEYCHAIN_SERVICE: &str = "dev.pstepanov.fono";
const KEYCHAIN_ACCOUNT: &str = "deepgram";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Recording,
    Saving,
    Transcribing,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Call {
    pub id: String,
    pub title: String,
    pub created_at: DateTime<Local>,
    #[serde(default)]
    pub duration_secs: f64,
    pub status: Status,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    /// The microphone and the sound output that were recorded.
    #[serde(default)]
    pub devices: Option<String>,
    /// The folder the call is filed in (Relvema, Business, Personal…), if any.
    #[serde(default)]
    pub folder: Option<String>,
    /// Pinned calls stay at the top of the list.
    #[serde(default)]
    pub pinned: bool,
    /// Names given to speakers, keyed "channel:speaker" (0 is you, 1 is them).
    #[serde(default)]
    pub speakers: BTreeMap<String, String>,
    /// The video recorded with the call (window plus webcam), a file in the call's folder.
    #[serde(default)]
    pub video: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallDetail {
    #[serde(flatten)]
    pub call: Call,
    pub utterances: Vec<Utterance>,
    /// Where the call lives on disk.
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// How you appear in transcripts.
    pub name: String,
    /// A Deepgram language code; "multi" detects and switches between languages.
    pub language: String,
    /// The microphone to record, by name; None follows the Mac's default input.
    #[serde(default)]
    pub microphone: Option<String>,
    /// Other people sometimes speak into your microphone (a shared room). Off: everything on
    /// your microphone is you, which stops one voice being split into "Pavel" and "Pavel (room 2)".
    #[serde(default)]
    pub room_speakers: bool,
    /// Start Fono, in the menu bar, when you log in.
    #[serde(default)]
    pub launch_at_login: bool,
    /// Record video (the chosen window plus the webcam) along with the audio.
    #[serde(default)]
    pub record_video: bool,
    /// The window the video shows.
    #[serde(default)]
    pub video_window: Option<crate::video::WindowChoice>,
    /// The camera for the bubble, by id; None is the Mac's default, "none" is no bubble.
    #[serde(default)]
    pub video_camera: Option<String>,
    /// Where the bubble sits: br, bl, tr or tl.
    #[serde(default)]
    pub video_corner: Option<String>,
    /// The bubble's size: s, m or l.
    #[serde(default)]
    pub video_bubble: Option<String>,
    /// Mirror calls to the Fono folder in iCloud Drive so the iPhone app sees them (docs/SYNC.md).
    #[serde(default)]
    pub sync_enabled: bool,
    /// This Mac's sync device id, e.g. "mac-3f9a2c"; made the first time sync is turned on.
    #[serde(default)]
    pub sync_device: Option<String>,
    /// Transcribe calls recorded on the iPhone here when the phone could not.
    #[serde(default = "yes")]
    pub sync_transcribe_iphone: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self { name: account_first_name().unwrap_or_else(|| "Me".into()), language: "en".into(), microphone: None, room_speakers: false, launch_at_login: false, record_video: false, video_window: None, video_camera: None, video_corner: None, video_bubble: None, sync_enabled: false, sync_device: None, sync_transcribe_iphone: true }
    }
}

/// The first name on the Mac's user account, so transcripts start with your name instead of "Me".
fn account_first_name() -> Option<String> {
    let output = std::process::Command::new("id").arg("-F").output().ok()?;
    let full = String::from_utf8(output.stdout).ok()?;
    full.split_whitespace().next().map(str::to_string)
}

/// Calls live in Application Support, not Documents: Documents is often synced to iCloud,
/// which uploads every recording and can evict the audio from the Mac to save space.
pub fn root() -> Result<PathBuf> {
    let root = config_dir().join("Calls");
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

/// Moves calls saved by the first version (in ~/Documents/Fono) to the new folder.
pub fn migrate_from_documents() -> Result<()> {
    // A scratch home must never pull the real ~/Documents/Fono into it.
    if std::env::var_os("FONO_HOME").is_some_and(|h| !h.is_empty()) {
        return Ok(());
    }
    let Some(old) = dirs::document_dir().map(|d| d.join("Fono")) else { return Ok(()) };
    if !old.is_dir() {
        return Ok(());
    }
    let new = root()?;
    for entry in std::fs::read_dir(&old)?.flatten() {
        let target = new.join(entry.file_name());
        if entry.path().is_dir() && !target.exists() {
            std::fs::rename(entry.path(), target)?;
        }
    }
    let _ = std::fs::remove_dir(&old); // only succeeds once empty
    Ok(())
}

pub fn folder(id: &str) -> Result<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return Err(anyhow!("Bad call id"));
    }
    Ok(root()?.join(id))
}

pub fn new_call() -> Result<Call> {
    let now = Local::now();
    let mut id = now.format("%Y-%m-%d %H.%M.%S").to_string();
    let mut n = 2;
    while root()?.join(&id).exists() || crate::sync::mirror_has_call(&id) {
        id = format!("{} ({n})", now.format("%Y-%m-%d %H.%M.%S"));
        n += 1;
    }
    std::fs::create_dir_all(root()?.join(&id))?;
    let call = Call {
        id,
        title: format!("Call, {}", now.format("%b %-d, %-I:%M %p")),
        created_at: now,
        duration_secs: 0.0,
        status: Status::Recording,
        error: None,
        warning: None,
        devices: None,
        folder: None,
        pinned: false,
        speakers: BTreeMap::new(),
        video: None,
    };
    save(&call)?;
    Ok(call)
}

pub fn save(call: &Call) -> Result<()> {
    let path = folder(&call.id)?.join("call.json");
    std::fs::write(path, serde_json::to_vec_pretty(call)?)?;
    Ok(())
}

pub fn load(id: &str) -> Result<Call> {
    let path = folder(id)?.join("call.json");
    let bytes = std::fs::read(&path).with_context(|| format!("No call {id}"))?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn update(id: &str, change: impl FnOnce(&mut Call)) -> Result<Call> {
    let mut call = load(id)?;
    change(&mut call);
    save(&call)?;
    Ok(call)
}

pub fn list() -> Result<Vec<Call>> {
    let mut calls: Vec<Call> = std::fs::read_dir(root()?)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| load(&entry.file_name().to_string_lossy()).ok())
        .collect();
    calls.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(calls)
}

pub fn detail(id: &str) -> Result<CallDetail> {
    let call = load(id)?;
    let dir = folder(id)?;
    let utterances = std::fs::read(dir.join("transcript.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    Ok(CallDetail { call, utterances, path: dir.to_string_lossy().into_owned() })
}

pub fn save_transcript(id: &str, utterances: &[Utterance]) -> Result<()> {
    std::fs::write(folder(id)?.join("transcript.json"), serde_json::to_vec_pretty(utterances)?)?;
    Ok(())
}

pub fn audio_path(id: &str) -> Result<PathBuf> {
    Ok(folder(id)?.join("audio.flac"))
}

/// Moves a call's folder to the Trash, so a deletion can be undone from Finder. With sync on, the
/// other devices are told first (a tombstone in the iCloud folder).
pub fn trash(id: &str) -> Result<()> {
    crate::sync::local_delete(id);
    trash_folder(id)
}

/// The Trash move alone, for a deletion that came from another device.
#[cfg(test)]
pub fn trash_folder(id: &str) -> Result<()> {
    // Tests keep their own "Trash" so nothing lands in the owner's.
    let bin = config_dir().join("Trash");
    std::fs::create_dir_all(&bin)?;
    std::fs::rename(folder(id)?, bin.join(id))?;
    Ok(())
}

/// The Trash move alone, for a deletion that came from another device.
#[cfg(not(test))]
pub fn trash_folder(id: &str) -> Result<()> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    // NSFileManager directly: the default goes through Finder by AppleScript, which needs an extra
    // permission and fails on files iCloud has moved off the Mac.
    let mut context = trash::TrashContext::default();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(folder(id)?).map_err(|_| anyhow!("Could not move this call to the Trash"))
}

/// Calls left in "recording" or "saving" by a quit or crash: the audio is gone or
/// partial, so they are marked failed rather than spinning forever.
pub fn recover_interrupted() -> Result<()> {
    for call in list()? {
        if matches!(call.status, Status::Recording | Status::Saving) {
            update(&call.id, |c| {
                c.status = Status::Failed;
                c.error = Some("The app closed before this recording was saved.".into());
            })?;
        } else if call.status == Status::Transcribing && !crate::sync::awaits_remote_transcript(&call.id) {
            update(&call.id, |c| {
                c.status = Status::Failed;
                c.error = Some("Transcription was interrupted. Try again.".into());
            })?;
        }
    }
    Ok(())
}

fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load_settings(config_dir: &Path) -> Settings {
    std::fs::read(settings_path(config_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_settings(config_dir: &Path, settings: &Settings) -> Result<()> {
    std::fs::create_dir_all(config_dir)?;
    std::fs::write(settings_path(config_dir), serde_json::to_vec_pretty(settings)?)?;
    Ok(())
}

pub fn api_key() -> Option<String> {
    security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .filter(|k| !k.is_empty())
}

pub fn set_api_key(key: &str) -> Result<()> {
    security_framework::passwords::set_generic_password(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT, key.as_bytes())?;
    Ok(())
}

pub fn delete_api_key() -> Result<()> {
    match security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == -25300 => Ok(()), // errSecItemNotFound
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
thread_local! {
    /// Tests give each thread its own home (two homes in one test simulate two devices).
    pub static TEST_HOME: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where settings live; the same folder Tauri uses for the app, so the MCP server reads the same name and language.
/// `FONO_HOME` moves it (and so the call library) to a scratch folder for testing; tests never use
/// the real library even without it.
pub fn config_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(home) = TEST_HOME.with(|h| h.borrow().clone()) {
        return home;
    }
    if let Some(home) = std::env::var_os("FONO_HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home);
    }
    if cfg!(test) {
        return std::env::temp_dir().join(format!("fono-test-home-{}", std::process::id()));
    }
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("dev.pstepanov.fono")
}

pub fn transcript(id: &str) -> Vec<Utterance> {
    folder(id)
        .ok()
        .and_then(|dir| std::fs::read(dir.join("transcript.json")).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    #[serde(flatten)]
    pub call: Call,
    /// Where the words were found in the transcript, if not only in the title.
    pub snippet: Option<String>,
}

/// Calls where every word of the query appears in the title, a speaker's name, or the transcript.
/// Newest first, like the list.
pub fn search(query: &str, me: &str) -> Result<Vec<Hit>> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        return Ok(list()?.into_iter().map(|call| Hit { call, snippet: None }).collect());
    }
    let mut hits = Vec::new();
    for call in list()? {
        let utterances = transcript(&call.id);
        let names: Vec<String> = crate::format::speakers(&call, &utterances, me).into_iter().map(|(_, n)| n.to_lowercase()).collect();
        let title = call.title.to_lowercase();
        let found = |term: &String| {
            title.contains(term.as_str()) || names.iter().any(|n| n.contains(term.as_str())) || utterances.iter().any(|u| u.text.to_lowercase().contains(term.as_str()))
        };
        if !terms.iter().all(found) {
            continue;
        }
        // The snippet shows the whole phrase if it occurs, otherwise the first word that does.
        let phrase = terms.join(" ");
        let snippet = utterances
            .iter()
            .find_map(|u| crate::format::snippet(&u.text, &phrase, 48))
            .or_else(|| terms.iter().find_map(|t| utterances.iter().find_map(|u| crate::format::snippet(&u.text, t, 48))));
        hits.push(Hit { call, snippet });
    }
    Ok(hits)
}

/// Folds one speaker into another in a call ("Pavel (room 2)" is really "Pavel"). The transcript is
/// rewritten, so it holds everywhere: the window, copy, search, and MCP. Transcribe again undoes it.
pub fn merge_speakers(id: &str, from: &str, into: &str) -> Result<Call> {
    if from == into {
        return load(id);
    }
    let parse = |key: &str| -> Result<(u32, u32)> {
        let mut parts = key.split(':').map(|p| p.parse::<u32>());
        match (parts.next(), parts.next()) {
            (Some(Ok(c)), Some(Ok(s))) => Ok((c, s)),
            _ => Err(anyhow!("Bad speaker {key}")),
        }
    };
    let (from_channel, from_speaker) = parse(from)?;
    let (into_channel, into_speaker) = parse(into)?;
    let mut utterances = transcript(id);
    for u in utterances.iter_mut().filter(|u| u.channel == from_channel && u.speaker == from_speaker) {
        u.channel = into_channel;
        u.speaker = into_speaker;
    }
    save_transcript(id, &utterances)?;
    update(id, |c| {
        c.speakers.remove(from);
    })
}

/// A mono AAC copy for listening, made on first play. The saved FLAC keeps you and them on separate
/// channels, which in headphones puts each side in one ear; this mixes them to the middle.
pub fn playback_file(id: &str) -> Result<PathBuf> {
    let dir = folder(id)?;
    let listen = dir.join("listen.m4a");
    let source = dir.join("audio.flac");
    if !source.exists() {
        return Err(anyhow!("This call has no saved audio"));
    }
    let fresh = listen.metadata().and_then(|m| m.modified()).ok() >= source.metadata().and_then(|m| m.modified()).ok();
    if listen.exists() && fresh {
        return Ok(listen);
    }
    // Both channels averaged into one, written as WAV, then encoded by macOS (its converter
    // will not downmix a stereo file itself).
    let mono = dir.join("listen.partial.wav");
    {
        let mut reader = claxon::FlacReader::open(&source).map_err(|e| anyhow!("Could not read the audio: {e}"))?;
        let channels = reader.streaminfo().channels.max(1) as i32;
        let rate = reader.streaminfo().sample_rate;
        let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(&mono, spec)?;
        let (mut sum, mut n) = (0i32, 0i32);
        for sample in reader.samples() {
            sum += sample.map_err(|e| anyhow!("Could not read the audio: {e}"))?;
            n += 1;
            if n == channels {
                writer.write_sample((sum / channels).clamp(i16::MIN as i32, i16::MAX as i32) as i16)?;
                sum = 0;
                n = 0;
            }
        }
        writer.finalize()?;
    }
    let partial = dir.join("listen.partial.m4a");
    let status = std::process::Command::new("afconvert").args(["-f", "m4af", "-d", "aac", "-b", "40000"]).arg(&mono).arg(&partial).status();
    let _ = std::fs::remove_file(&mono);
    if !status.map(|s| s.success()).unwrap_or(false) {
        let _ = std::fs::remove_file(&partial);
        return Err(anyhow!("Could not prepare the audio for playback"));
    }
    std::fs::rename(&partial, &listen)?;
    Ok(listen)
}

/// Loudness over the call for the player's waveform: `bins` slots, each the peak of your channel
/// and of theirs (0 to 1), so the player can show who was speaking where. Cached beside the audio.
pub fn waveform(id: &str, bins: usize) -> Result<(Vec<f32>, Vec<f32>)> {
    let dir = folder(id)?;
    let source = dir.join("audio.flac");
    let cache = dir.join(format!("waveform-{bins}.json"));
    let fresh = cache.metadata().and_then(|m| m.modified()).ok() >= source.metadata().and_then(|m| m.modified()).ok();
    if cache.exists() && fresh {
        if let Ok(pair) = serde_json::from_slice(&std::fs::read(&cache)?) {
            return Ok(pair);
        }
    }
    let mut reader = claxon::FlacReader::open(&source).map_err(|e| anyhow!("Could not read the audio: {e}"))?;
    let info = reader.streaminfo();
    let channels = info.channels.max(1) as usize;
    let total = info.samples.unwrap_or(0).max(1) as usize;
    let per_bin = (total / bins.max(1)).max(1);
    let (mut mic, mut system) = (vec![0f32; bins], vec![0f32; bins]);
    for (i, sample) in reader.samples().enumerate() {
        let value = (sample.map_err(|e| anyhow!("Could not read the audio: {e}"))?.unsigned_abs() as f32) / i16::MAX as f32;
        let frame = i / channels;
        let bin = (frame / per_bin).min(bins - 1);
        let slot = if i % channels == 0 { &mut mic[bin] } else { &mut system[bin] };
        if value > *slot {
            *slot = value;
        }
    }
    let _ = std::fs::write(&cache, serde_json::to_vec(&(&mic, &system))?);
    Ok((mic, system))
}

/// Folder names, in the order the owner arranged them. Kept in folders.json next to the settings;
/// a folder also exists implicitly while any call is filed in it.
pub fn folders() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read(config_dir().join("folders.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for call in list().unwrap_or_default() {
        if let Some(f) = call.folder {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&f)) {
                names.push(f);
            }
        }
    }
    names
}

/// The folder list exactly as arranged (folders.json), without the implicit ones.
pub fn saved_folders() -> Vec<String> {
    std::fs::read(config_dir().join("folders.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Replaces the arranged folder list (a newer list from another device).
pub fn replace_folders(names: &[String]) -> Result<()> {
    save_folders(names)
}

fn save_folders(names: &[String]) -> Result<()> {
    std::fs::create_dir_all(config_dir())?;
    std::fs::write(config_dir().join("folders.json"), serde_json::to_vec_pretty(names)?)?;
    Ok(())
}

fn clean_folder_name(name: &str) -> Result<String> {
    let name = name.trim().trim_matches('/').trim().to_string();
    if name.is_empty() {
        return Err(anyhow!("A folder needs a name"));
    }
    if name.chars().count() > 40 {
        return Err(anyhow!("Keep folder names under 40 characters"));
    }
    Ok(name)
}

/// Adds a folder (case-insensitive match returns the existing one) and returns its name.
pub fn add_folder(name: &str) -> Result<String> {
    let name = clean_folder_name(name)?;
    let mut names = folders();
    if let Some(existing) = names.iter().find(|n| n.eq_ignore_ascii_case(&name)) {
        return Ok(existing.clone());
    }
    names.push(name.clone());
    save_folders(&names)?;
    Ok(name)
}

/// Renames a folder and moves its calls with it.
pub fn rename_folder(old: &str, new: &str) -> Result<()> {
    let new = clean_folder_name(new)?;
    let names: Vec<String> = folders().into_iter().map(|n| if n == old { new.clone() } else { n }).collect();
    let mut seen = Vec::new();
    for n in names {
        if !seen.iter().any(|s: &String| s.eq_ignore_ascii_case(&n)) {
            seen.push(n);
        }
    }
    save_folders(&seen)?;
    for call in list()? {
        if call.folder.as_deref() == Some(old) {
            update(&call.id, |c| c.folder = Some(new.clone()))?;
        }
    }
    Ok(())
}

/// Deletes a folder; its calls stay, unfiled.
pub fn delete_folder(name: &str) -> Result<()> {
    for call in list()? {
        if call.folder.as_deref() == Some(name) {
            update(&call.id, |c| c.folder = None)?;
        }
    }
    let names: Vec<String> = folders().into_iter().filter(|n| n != name).collect();
    save_folders(&names)
}

/// Files a call in a folder (created if new); None or "" takes it out of any folder.
pub fn set_folder(id: &str, folder: Option<&str>) -> Result<Call> {
    let folder = match folder.map(str::trim).filter(|f| !f.is_empty()) {
        Some(name) => Some(add_folder(name)?),
        None => None,
    };
    update(id, |c| c.folder = folder)
}

pub fn set_pinned(id: &str, pinned: bool) -> Result<Call> {
    update(id, |c| c.pinned = pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run on a real call with: FONO_CALL="<id>" cargo test real_call_playback -- --ignored
    #[test]
    #[ignore]
    fn real_call_playback() {
        let id = std::env::var("FONO_CALL").expect("FONO_CALL");
        let path = playback_file(&id).unwrap();
        let bytes = std::fs::metadata(&path).unwrap().len();
        println!("listening copy: {} ({} KB)", path.display(), bytes / 1024);
        assert!(bytes > 10_000);
    }

    /// One side of the call on each channel; the listening copy must carry both.
    #[test]
    fn playback_copy_keeps_both_sides() {
        let id = format!("test-playback-{}", std::process::id());
        let dir = root().unwrap().join(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        // Left: a tone in the first second only. Right: a tone in the second second only.
        for (name, first) in [("l.wav", true), ("r.wav", false)] {
            let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
            for i in 0..32_000 {
                let on = (i < 16_000) == first;
                let v = if on { ((i as f32 * 0.17).sin() * 9000.0) as i16 } else { 0 };
                w.write_sample(v).unwrap();
            }
            w.finalize().unwrap();
        }
        crate::audio::write_stereo_flac(&dir.join("l.wav"), Some(&dir.join("r.wav")), &dir.join("audio.flac")).unwrap();
        let listen = playback_file(&id).unwrap();
        // Decode the AAC back with macOS and check there is sound in both halves.
        let back = dir.join("back.wav");
        assert!(std::process::Command::new("afconvert").args(["-f", "WAVE", "-d", "LEI16"]).arg(&listen).arg(&back).status().unwrap().success());
        let mut reader = hound::WavReader::open(&back).unwrap();
        let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        let half = samples.len() / 2;
        let peak = |part: &[i16]| part.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(peak(&samples[..half - 2000]) > 1000, "your side missing");
        assert!(peak(&samples[half + 2000..]) > 1000, "their side missing");
    }
}

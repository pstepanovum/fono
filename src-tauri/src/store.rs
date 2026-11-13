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
    /// Names given to speakers, keyed "channel:speaker" (0 is you, 1 is them).
    #[serde(default)]
    pub speakers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallDetail {
    #[serde(flatten)]
    pub call: Call,
    pub utterances: Vec<Utterance>,
    pub folder: String,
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
}

impl Default for Settings {
    fn default() -> Self {
        Self { name: account_first_name().unwrap_or_else(|| "Me".into()), language: "en".into(), microphone: None }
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
    while root()?.join(&id).exists() {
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
        speakers: BTreeMap::new(),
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
    Ok(CallDetail { call, utterances, folder: dir.to_string_lossy().into_owned() })
}

pub fn save_transcript(id: &str, utterances: &[Utterance]) -> Result<()> {
    std::fs::write(folder(id)?.join("transcript.json"), serde_json::to_vec_pretty(utterances)?)?;
    Ok(())
}

pub fn audio_path(id: &str) -> Result<PathBuf> {
    Ok(folder(id)?.join("audio.flac"))
}

/// Moves a call's folder to the Trash, so a deletion can be undone from Finder.
pub fn trash(id: &str) -> Result<()> {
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
        } else if call.status == Status::Transcribing {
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

/// Where settings live; the same folder Tauri uses for the app, so the MCP server reads the same name and language.
pub fn config_dir() -> PathBuf {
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

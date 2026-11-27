//! Sync with iCloud (docs/SYNC.md): the Mac mirrors its calls into a plain folder in iCloud Drive,
//! `~/Library/Mobile Documents/com~apple~CloudDocs/Fono/`, and adopts the calls the iPhone puts
//! there. The local library stays the authority; the folder is a mirror both devices write to, each
//! only its own files (`call.<device>.json`, `transcript.<device>.json`, and the audio of the calls
//! it recorded), so iCloud never has two writers for one file.
//!
//! A pass publishes what changed locally, merges what other devices wrote (sync_merge), adopts new
//! iPhone calls, honours tombstones and then copies audio. Every step skips what is already done, so
//! a pass can stop anywhere (a quit, iCloud not delivering yet) and the next one picks up.
//!
//! `FONO_MIRROR` points the mirror at another folder for testing; `FONO_HOME` (store.rs) moves the
//! local library.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::deepgram::Utterance;
use crate::store::{self, Call, Status};
use crate::sync_merge::{self, Field, Fields, FolderList, Stamp, TranscriptStep};

/// The mirror's layout version (fono-sync.json). A higher one means a newer Fono wrote it.
pub const FORMAT: u64 = 1;
/// Tombstones are kept this long so a device that was away for weeks still learns of a deletion.
const TOMBSTONE_DAYS: i64 = 90;
/// iCloud reports a fresh upload as failing for a minute or two; only this long counts as waiting.
const UPLOAD_GRACE: Duration = Duration::from_secs(10 * 60);
/// How long the iPhone gets to transcribe its own recording before the Mac does it.
const PHONE_TRANSCRIBE_GRACE: Duration = Duration::from_secs(2 * 60);
const WAVEFORM_BINS: usize = 600;

// ---------------------------------------------------------------------------------------------
// Files in the mirror

/// `call.<device>.json`: one device's view of a call, with a stamp per editable field.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SharedCall {
    pub id: String,
    pub origin: String,
    pub audio_owner: String,
    pub created_at: String,
    #[serde(default)]
    pub duration_secs: f64,
    pub status: String,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub audio_bytes: u64,
    #[serde(default)]
    pub has_video: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub speakers: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub transcript: Option<Value>,
    #[serde(default)]
    pub stamps: BTreeMap<String, Stamp>,
    /// Stamped fields this version does not know yet (a summary, later): carried through untouched.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl SharedCall {
    /// The stamped fields, in the shape the merge rule works on.
    pub fn fields(&self) -> Fields {
        let mut out = Fields::new();
        let mut put = |key: &str, value: Value| {
            if let Some(stamp) = self.stamps.get(key) {
                out.insert(key.to_string(), Field { value, stamp: stamp.clone() });
            }
        };
        put("title", json!(self.title));
        put("folder", json!(self.folder));
        put("pinned", json!(self.pinned));
        for (key, name) in &self.speakers {
            put(&format!("speakers.{key}"), json!(name));
        }
        if let Some(t) = &self.transcript {
            put("transcript", t.clone());
        }
        for (key, value) in &self.extra {
            put(key, value.clone());
        }
        out
    }

    /// Writes merged fields back into this file's shape.
    fn set_fields(&mut self, fields: &Fields) {
        self.stamps.clear();
        self.speakers.clear();
        self.extra.clear();
        self.transcript = None;
        for (key, field) in fields {
            match key.as_str() {
                "title" => self.title = field.value.as_str().unwrap_or_default().to_string(),
                "folder" => self.folder = field.value.as_str().map(str::to_string),
                "pinned" => self.pinned = field.value.as_bool().unwrap_or(false),
                "transcript" => self.transcript = (!field.value.is_null()).then(|| field.value.clone()),
                k if k.starts_with("speakers.") => {
                    self.speakers.insert(k["speakers.".len()..].to_string(), field.value.as_str().map(str::to_string));
                }
                k => {
                    self.extra.insert(k.to_string(), field.value.clone());
                }
            }
            self.stamps.insert(key.clone(), field.stamp.clone());
        }
    }
}

/// `deleted.json`: the call was deleted on `by`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub deleted_at: String,
    pub by: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFile {
    pub device: String,
    pub name: String,
    pub kind: String,
    pub last_seen: String,
}

/// `Calls/<id>/sync.json`, local only: what this Mac last published for the call, so a pass can
/// tell its own edits (made by the window or by `fono --mcp`) from values it took from elsewhere.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sidecar {
    /// Field name to fingerprint of the value last published.
    #[serde(default)]
    pub published: BTreeMap<String, String>,
    #[serde(default)]
    pub stamps: BTreeMap<String, Stamp>,
    /// The merged values last published (the transcript's reference keeps who produced it).
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// sha256 of the local transcript (compact JSON) when `values.transcript` was set.
    #[serde(default)]
    pub local_transcript_sha: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub audio_owner: Option<String>,
    /// "<bytes>:<mtime>" of audio.flac when its listening copy went to the mirror.
    #[serde(default)]
    pub audio_source: Option<String>,
    #[serde(default)]
    pub audio_bytes: u64,
    /// Mirror file name to sha256 of what this Mac wrote there, so unchanged files are not rewritten.
    #[serde(default)]
    pub written: BTreeMap<String, String>,
    /// Set when this Mac moved the call to the Trash for a tombstone; finding the folder again with
    /// this set means the owner restored it from the Trash.
    #[serde(default)]
    pub trashed_for: Option<String>,
}

/// Local state outside any one call (`sync-state.json` next to the settings).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    #[serde(default)]
    written: BTreeMap<String, String>,
    #[serde(default)]
    folders_published: Option<String>,
    #[serde(default)]
    folders_stamp: Option<Stamp>,
    #[serde(default)]
    device_written_at: Option<DateTime<Utc>>,
    #[serde(default)]
    last_synced: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------------------------
// Where things are

/// iCloud Drive's own folder on this Mac, if iCloud Drive is on.
pub fn cloud_docs() -> Option<PathBuf> {
    let dir = dirs::home_dir()?.join("Library/Mobile Documents/com~apple~CloudDocs");
    dir.is_dir().then_some(dir)
}

#[cfg(test)]
thread_local! {
    /// Tests point each thread at its own mirror, so parallel tests never share one.
    pub static TEST_MIRROR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn mirror_override() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(m) = TEST_MIRROR.with(|m| m.borrow().clone()) {
        return Some(m);
    }
    std::env::var_os("FONO_MIRROR").filter(|m| !m.is_empty()).map(PathBuf::from)
}

/// The mirror folder: `FONO_MIRROR`, or Fono in iCloud Drive.
pub fn mirror_root() -> Option<PathBuf> {
    mirror_override().or_else(|| cloud_docs().map(|d| d.join("Fono")))
}

fn staging() -> Result<PathBuf> {
    let dir = store::config_dir().join("sync-staging");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn settings() -> store::Settings {
    store::load_settings(&store::config_dir())
}

pub fn enabled() -> bool {
    settings().sync_enabled
}

/// True when the mirror already holds a call with this id (checked before naming a new call).
pub fn mirror_has_call(id: &str) -> bool {
    enabled() && mirror_root().is_some_and(|root| root.join("calls").join(id).exists())
}

pub fn valid_device(id: &str) -> bool {
    let hex = id.strip_prefix("mac-").or_else(|| id.strip_prefix("iphone-"));
    hex.is_some_and(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)))
}

fn valid_call_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 120 && !id.starts_with('.') && !id.contains('/') && !id.contains("..") && !id.contains('\0')
}

fn new_device_id() -> String {
    use std::io::Read;
    let mut b = [0u8; 3];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let n = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos() as u32 ^ std::process::id();
        b = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
    }
    format!("mac-{:02x}{:02x}{:02x}", b[0], b[1], b[2])
}

/// This Mac's device id, made and saved the first time it is needed.
pub fn device_id() -> Result<String> {
    let mut s = settings();
    if let Some(id) = s.sync_device.clone().filter(|d| valid_device(d)) {
        return Ok(id);
    }
    let id = new_device_id();
    s.sync_device = Some(id.clone());
    store::save_settings(&store::config_dir(), &s)?;
    Ok(id)
}

fn computer_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

// ---------------------------------------------------------------------------------------------
// iCloud file states

/// A file iCloud has listed but not downloaded (or evicted) reads as "dataless": opening it would
/// block until it arrives. Such files are asked for and read on a later pass instead.
fn is_dataless(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    std::fs::symlink_metadata(path).map(|m| m.st_flags() & SF_DATALESS != 0).unwrap_or(false)
}

/// Some systems still show a file not yet downloaded as `.<name>.icloud`.
fn placeholder(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let p = path.with_file_name(format!(".{name}.icloud"));
    p.exists().then_some(p)
}

fn request_download(path: &Path) {
    objc2::rc::autoreleasepool(|_| {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let _ = NSFileManager::defaultManager().startDownloadingUbiquitousItemAtURL_error(&url);
    });
}

/// Whether iCloud has uploaded a file. None when the file is not in iCloud (a test folder).
fn is_uploaded(path: &Path) -> Option<bool> {
    objc2::rc::autoreleasepool(|_| {
        use objc2_foundation::{NSNumber, NSString, NSURLUbiquitousItemIsUploadedKey, NSURL};
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let mut value = None;
        // SAFETY: the key's documented value is an NSNumber, which is what is read below.
        unsafe { url.getResourceValue_forKey_error(&mut value, NSURLUbiquitousItemIsUploadedKey) }.ok()?;
        let number = value?.downcast::<NSNumber>().ok()?;
        Some(number.boolValue())
    })
}

enum Fetch {
    Missing,
    /// Listed by iCloud, not on this Mac yet; a download was asked for.
    Pending,
    Ready(Vec<u8>),
}

fn fetch(path: &Path) -> Fetch {
    match fetch_state(path) {
        FileState::Missing => return Fetch::Missing,
        FileState::Pending => return Fetch::Pending,
        FileState::Here => {}
    }
    match std::fs::read(path) {
        Ok(bytes) => Fetch::Ready(bytes),
        Err(_) => Fetch::Pending,
    }
}

/// File names in a mirror folder, with `.<name>.icloud` placeholders listed as `<name>`.
fn names_in(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(inner) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".icloud")) {
            out.insert(inner.to_string());
        } else if !name.starts_with('.') {
            out.insert(name);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Writing: staged, renamed into place, skipped when unchanged

fn place(dest: &Path, staged: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A rename onto the same volume is atomic; iCloud Drive is on the same volume as Application
    // Support. A test folder elsewhere falls back to a copy.
    if std::fs::rename(staged, dest).is_err() {
        let tmp = dest.with_file_name(format!(".{}.fono-partial", dest.file_name().unwrap_or_default().to_string_lossy()));
        std::fs::copy(staged, &tmp)?;
        std::fs::rename(&tmp, dest)?;
        let _ = std::fs::remove_file(staged);
    }
    Ok(())
}

/// Writes `bytes` to `dest` unless `written[key]` says the same bytes are already there.
fn put(dest: &Path, bytes: &[u8], written: &mut BTreeMap<String, String>, key: &str) -> Result<bool> {
    let sha = sync_merge::sha256_hex(bytes);
    if written.get(key) == Some(&sha) && (dest.exists() || placeholder(dest).is_some()) {
        return Ok(false);
    }
    let staged = staging()?.join(format!("{}-{}", std::process::id(), sync_merge::sha256_hex(dest.to_string_lossy().as_bytes())));
    std::fs::write(&staged, bytes)?;
    place(dest, &staged).with_context(|| format!("Could not write {}", dest.display()))?;
    written.insert(key.to_string(), sha);
    Ok(true)
}

fn put_file(dest: &Path, source: &Path) -> Result<()> {
    let staged = staging()?.join(format!("{}-audio", std::process::id()));
    std::fs::copy(source, &staged)?;
    place(dest, &staged).with_context(|| format!("Could not copy audio to {}", dest.display()))
}

fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(p) = placeholder(path) {
        let _ = std::fs::remove_file(p);
    }
}

// ---------------------------------------------------------------------------------------------
// Local state files

fn sidecar_path(id: &str) -> Result<PathBuf> {
    Ok(store::folder(id)?.join("sync.json"))
}

pub fn load_sidecar(id: &str) -> Option<Sidecar> {
    std::fs::read(sidecar_path(id).ok()?).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

fn save_sidecar(id: &str, sidecar: &Sidecar) -> Result<()> {
    let path = sidecar_path(id)?;
    let bytes = serde_json::to_vec_pretty(sidecar)?;
    if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

fn state_path() -> PathBuf {
    store::config_dir().join("sync-state.json")
}

fn load_state() -> State {
    std::fs::read(state_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_state(state: &State) -> Result<()> {
    std::fs::create_dir_all(store::config_dir())?;
    std::fs::write(state_path(), serde_json::to_vec_pretty(state)?)?;
    Ok(())
}

fn mtime(path: &Path) -> Option<DateTime<Utc>> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().map(DateTime::<Utc>::from)
}

fn age(path: &Path) -> Option<Duration> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok())
}

/// A stamp for an edit seen now: the file's own time, but never earlier than a stamp already known
/// for the call, so a local edit always beats what it replaced.
fn fresh_stamp(at: Option<DateTime<Utc>>, known: &BTreeMap<String, Stamp>, me: &str) -> Stamp {
    let at = at.unwrap_or_else(Utc::now);
    let floor = known.values().map(|s| s.at + chrono::Duration::milliseconds(1)).max();
    Stamp::new(floor.map_or(at, |f| f.max(at)), me)
}

// ---------------------------------------------------------------------------------------------
// Status for the window and for MCP

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherDevice {
    pub device: String,
    pub name: String,
    pub last_seen: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub enabled: bool,
    /// "off", "working", "ok", "waiting" or "problem".
    pub state: String,
    /// One line for the owner: "Up to date", "Copying 3 of 15 calls to iCloud", "Waiting for iCloud".
    pub line: String,
    pub last_synced: Option<String>,
    /// Files this Mac wrote that iCloud has not uploaded yet.
    pub pending: usize,
    /// Calls in the iCloud folder.
    pub calls: usize,
    pub device: Option<String>,
    pub folder: Option<String>,
    pub other_devices: Vec<OtherDevice>,
    pub transcribe_iphone: bool,
}

static STATUS: Mutex<Option<SyncStatus>> = Mutex::new(None);

fn status_path() -> PathBuf {
    store::config_dir().join("sync-status.json")
}

fn base_status() -> SyncStatus {
    let s = settings();
    SyncStatus {
        enabled: s.sync_enabled,
        state: if s.sync_enabled { "working".into() } else { "off".into() },
        line: if s.sync_enabled { "Checking iCloud".into() } else { "Off".into() },
        last_synced: load_state().last_synced.map(|t| sync_merge::format_time(&t)),
        device: s.sync_device.clone(),
        folder: mirror_root().map(|p| p.to_string_lossy().into_owned()),
        transcribe_iphone: s.sync_transcribe_iphone,
        ..Default::default()
    }
}

/// The latest status; read from the file the app keeps when asked from another process (MCP).
pub fn status() -> SyncStatus {
    if let Some(s) = STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        let mut s = s;
        let settings = settings();
        s.enabled = settings.sync_enabled;
        s.transcribe_iphone = settings.sync_transcribe_iphone;
        if !s.enabled {
            s.state = "off".into();
            s.line = "Off".into();
        }
        return s;
    }
    let mut s: SyncStatus = std::fs::read(status_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(base_status);
    let settings = settings();
    s.enabled = settings.sync_enabled;
    s.transcribe_iphone = settings.sync_transcribe_iphone;
    if !s.enabled {
        s.state = "off".into();
        s.line = "Off".into();
    }
    s
}

fn set_status(s: SyncStatus, notify: &dyn Fn(&SyncStatus)) {
    let _ = std::fs::write(status_path(), serde_json::to_vec_pretty(&s).unwrap_or_default());
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.clone());
    notify(&s);
}

// ---------------------------------------------------------------------------------------------
// Turning it on and off

/// Turns sync on (after checking iCloud Drive) or off. Off leaves the iCloud folder as it is.
pub fn set_enabled(on: bool) -> Result<SyncStatus> {
    let mut s = settings();
    if on {
        if mirror_override().is_none() && cloud_docs().is_none() {
            return Err(anyhow!("Turn on iCloud Drive in System Settings, then try again."));
        }
        let root = mirror_root().ok_or_else(|| anyhow!("Turn on iCloud Drive in System Settings, then try again."))?;
        std::fs::create_dir_all(&root).map_err(|_| anyhow!("Fono cannot write to iCloud Drive. Check that iCloud Drive is on, then try again."))?;
        s.sync_device = Some(device_id()?);
        s.sync_enabled = true;
        store::save_settings(&store::config_dir(), &s)?;
        ensure_layout(&root, s.sync_device.as_deref().unwrap_or_default())?;
    } else {
        s.sync_enabled = false;
        store::save_settings(&store::config_dir(), &s)?;
    }
    let st = base_status();
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(st.clone());
    let _ = std::fs::write(status_path(), serde_json::to_vec_pretty(&st).unwrap_or_default());
    trigger();
    Ok(st)
}

pub fn set_transcribe_iphone(on: bool) -> Result<()> {
    let mut s = settings();
    s.sync_transcribe_iphone = on;
    store::save_settings(&store::config_dir(), &s)
}

/// Deletes Fono's folder from iCloud Drive (every device loses the mirror; each keeps its own
/// library) and turns sync off. The local library is not touched.
pub fn remove_icloud_copy() -> Result<()> {
    set_enabled(false)?;
    let _guard = PASS.lock().unwrap_or_else(|e| e.into_inner());
    let root = mirror_root().ok_or_else(|| anyhow!("There is no Fono folder in iCloud Drive"))?;
    if root.exists() {
        std::fs::remove_dir_all(&root).context("Could not remove the Fono folder from iCloud Drive")?;
    }
    let mut state = load_state();
    state.written.clear();
    state.device_written_at = None;
    save_state(&state)?;
    Ok(())
}

fn ensure_layout(root: &Path, me: &str) -> Result<()> {
    for dir in ["devices", "library", "calls"] {
        std::fs::create_dir_all(root.join(dir))?;
    }
    let marker = root.join("fono-sync.json");
    if !marker.exists() && placeholder(&marker).is_none() {
        let bytes = serde_json::to_vec_pretty(&json!({ "format": FORMAT, "created": sync_merge::format_time(&Utc::now()), "by": me }))?;
        let staged = staging()?.join("fono-sync.json");
        std::fs::write(&staged, bytes)?;
        place(&marker, &staged)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Deleting on this Mac

/// Called just before a call goes to the Trash: writes the tombstone and removes this Mac's files
/// from the call's mirror folder. Does nothing with sync off or for a call never published.
pub fn local_delete(id: &str) {
    if !enabled() {
        return;
    }
    let (Some(root), Ok(me)) = (mirror_root(), device_id()) else { return };
    let Some(mut sidecar) = load_sidecar(id) else { return };
    let dir = root.join("calls").join(id);
    let now = sync_merge::format_time(&Utc::now());
    let title = store::load(id).map(|c| c.title).unwrap_or_default();
    let tomb = Tombstone { deleted_at: now.clone(), by: me.clone(), title };
    let mut written = BTreeMap::new();
    if put(&dir.join("deleted.json"), &serde_json::to_vec_pretty(&tomb).unwrap_or_default(), &mut written, "deleted.json").is_err() {
        return;
    }
    remove_own_files(&dir, &me, sidecar.audio_owner.as_deref() == Some(me.as_str()));
    sidecar.trashed_for = Some(now);
    sidecar.written.clear();
    let _ = save_sidecar(id, &sidecar);
}

fn remove_own_files(dir: &Path, me: &str, audio_owner: bool) {
    remove(&dir.join(format!("call.{me}.json")));
    remove(&dir.join(format!("transcript.{me}.json")));
    if audio_owner {
        remove(&dir.join("audio.m4a"));
        remove(&dir.join("waveform.json"));
    }
}

/// A call recorded on another device whose transcript this Mac is still waiting for; such a call
/// is not marked failed at launch the way an interrupted local transcription is.
pub fn awaits_remote_transcript(id: &str) -> bool {
    let me = settings().sync_device;
    load_sidecar(id).and_then(|s| s.origin).is_some_and(|o| Some(o) != me)
}

// ---------------------------------------------------------------------------------------------
// The pass

/// What a pass did that the app has to act on.
#[derive(Debug, Default)]
pub struct Outcome {
    /// The local library changed (values from another device, adopted or removed calls).
    pub changed: bool,
    /// Calls recorded on the iPhone that this Mac should transcribe.
    pub transcribe: Vec<String>,
}

/// What the mirror holds for one call id.
#[derive(Default)]
struct Remote {
    names: BTreeSet<String>,
    /// Other devices' copies, with each file's age.
    copies: Vec<(String, SharedCall, Option<Duration>)>,
    /// This Mac's own copy, if one is there.
    mine: Option<SharedCall>,
    tombstone: Option<Tombstone>,
    tombstone_pending: bool,
}

impl Remote {
    fn fields(&self) -> Vec<Fields> {
        self.copies.iter().map(|(_, c, _)| c.fields()).collect()
    }

    /// The copy written by the device that recorded the call, or any copy.
    fn origin_copy(&self) -> Option<&SharedCall> {
        self.copies.iter().find(|(d, c, _)| *d == c.origin).or_else(|| self.copies.first()).map(|(_, c, _)| c)
    }
}

static PASS: Mutex<()> = Mutex::new(());
static STARTED_TRANSCRIBING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static FIRST_UNUPLOADED: Mutex<Option<HashMap<PathBuf, SystemTime>>> = Mutex::new(None);

/// One sync pass. `notify` receives status updates as it goes (progress through the audio copy).
pub fn pass(notify: &dyn Fn(&SyncStatus)) -> Result<Outcome> {
    let _guard = PASS.lock().unwrap_or_else(|e| e.into_inner());
    let s = settings();
    if !s.sync_enabled {
        set_status(base_status(), notify);
        return Ok(Outcome::default());
    }
    match run_pass(notify) {
        Ok(outcome) => Ok(outcome),
        Err(e) => {
            let mut st = base_status();
            st.state = "problem".into();
            st.line = format!("{e:#}");
            set_status(st, notify);
            Err(e)
        }
    }
}

fn run_pass(notify: &dyn Fn(&SyncStatus)) -> Result<Outcome> {
    let me = device_id()?;
    let settings = settings();
    if mirror_override().is_none() && cloud_docs().is_none() {
        return Err(anyhow!("iCloud Drive is off on this Mac"));
    }
    let root = mirror_root().ok_or_else(|| anyhow!("iCloud Drive is off on this Mac"))?;
    ensure_layout(&root, &me)?;
    if let Fetch::Ready(bytes) = fetch(&root.join("fono-sync.json")) {
        let format = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v["format"].as_u64()).unwrap_or(FORMAT);
        if format > FORMAT {
            return Err(anyhow!("Update Fono on this Mac to keep syncing"));
        }
    }
    let mut status = base_status();
    status.state = "working".into();
    let mut state = load_state();
    let mut outcome = Outcome::default();

    write_device_file(&root, &me, &mut state)?;
    status.other_devices = other_devices(&root, &me);
    if sync_folders(&root, &me, &mut state)? {
        outcome.changed = true;
    }

    // What the mirror holds.
    let calls_dir = root.join("calls");
    let mut remotes: BTreeMap<String, Remote> = BTreeMap::new();
    for entry in std::fs::read_dir(&calls_dir).into_iter().flatten().flatten() {
        let id = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_dir() || !valid_call_id(&id) {
            continue;
        }
        remotes.insert(id.clone(), scan_remote(&entry.path(), &me));
    }
    status.calls = remotes.values().filter(|r| r.tombstone.is_none() && !r.tombstone_pending).count();

    // Tombstones first, so nothing deleted elsewhere is published or adopted again.
    let mut skip: HashSet<String> = HashSet::new();
    let mut restored: HashSet<String> = HashSet::new();
    for (id, remote) in &remotes {
        let dir = calls_dir.join(id);
        if remote.tombstone_pending {
            skip.insert(id.clone());
            continue;
        }
        let Some(tomb) = &remote.tombstone else { continue };
        let local = store::folder(id).map(|d| d.join("call.json").exists()).unwrap_or(false);
        let audio_owner = remote.copies.iter().map(|(_, c, _)| c).chain(remote.mine.iter()).any(|c| c.audio_owner == me);
        if local {
            match load_sidecar(id) {
                Some(mut sc) if sc.trashed_for.as_deref() == Some(tomb.deleted_at.as_str()) => {
                    // Restored from the Trash after the deletion: publish it again with fresh stamps.
                    remove(&dir.join("deleted.json"));
                    sc.trashed_for = None;
                    sc.published.clear();
                    sc.written.clear();
                    if sc.audio_owner.as_deref() != Some(me.as_str()) {
                        // The device that owned the audio has removed it; this Mac has the FLAC.
                        sc.audio_owner = Some(me.clone());
                        sc.audio_source = None;
                    }
                    save_sidecar(id, &sc)?;
                    restored.insert(id.clone());
                }
                Some(mut sc) => {
                    sc.trashed_for = Some(tomb.deleted_at.clone());
                    save_sidecar(id, &sc)?;
                    remove_own_files(&dir, &me, audio_owner || sc.audio_owner.as_deref() == Some(me.as_str()));
                    store::trash_folder(id)?;
                    outcome.changed = true;
                    skip.insert(id.clone());
                }
                // A local call that was never published under a deleted id: leave it alone.
                None => {
                    skip.insert(id.clone());
                }
            }
        } else {
            remove_own_files(&dir, &me, audio_owner);
            skip.insert(id.clone());
            let old = DateTime::parse_from_rfc3339(&tomb.deleted_at).map(|t| Utc::now() - t.with_timezone(&Utc) > chrono::Duration::days(TOMBSTONE_DAYS)).unwrap_or(false);
            if old && names_in(&dir).iter().all(|n| n == "deleted.json") {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    // Round one: metadata and transcripts of every local call.
    let local_calls = store::list()?;
    let local_ids: HashSet<String> = local_calls.iter().map(|c| c.id.clone()).collect();
    for call in &local_calls {
        if skip.contains(&call.id) || !publishable(call) {
            continue;
        }
        let remote = remotes.get(&call.id);
        match sync_call(&root, &me, call, remote, restored.contains(&call.id)) {
            Ok(changed) => outcome.changed |= changed,
            Err(e) => eprintln!("sync {}: {e:#}", call.id),
        }
    }

    // Calls recorded on another device that this Mac does not have yet.
    for (id, remote) in &remotes {
        if skip.contains(id) || local_ids.contains(id) || remote.copies.is_empty() {
            continue;
        }
        let Some(origin) = remote.origin_copy() else { continue };
        if origin.origin == me {
            continue;
        }
        match adopt(&root, &me, id, remote) {
            Ok(true) => outcome.changed = true,
            Ok(false) => {}
            Err(e) => eprintln!("sync adopt {id}: {e:#}"),
        }
    }

    // iPhone recordings the phone did not transcribe.
    if settings.sync_transcribe_iphone {
        let mut started = STARTED_TRANSCRIBING.lock().unwrap_or_else(|e| e.into_inner());
        let started = started.get_or_insert_with(HashSet::new);
        for call in store::list()? {
            if call.status != Status::Transcribing || started.contains(&call.id) || !store::transcript(&call.id).is_empty() {
                continue;
            }
            let Some(sc) = load_sidecar(&call.id) else { continue };
            let Some(origin) = sc.origin.clone().filter(|o| *o != me) else { continue };
            let Some(remote) = remotes.get(&call.id) else { continue };
            let phone_copy = remote.copies.iter().find(|(d, _, _)| *d == origin);
            let waited = phone_copy.is_none_or(|(_, _, age)| age.is_some_and(|a| a > PHONE_TRANSCRIBE_GRACE));
            let any_transcript = remote.copies.iter().any(|(_, c, _)| c.transcript.is_some());
            if waited && !any_transcript {
                started.insert(call.id.clone());
                outcome.transcribe.push(call.id.clone());
            }
        }
    }

    // Round two: audio for calls this Mac recorded.
    let need_audio: Vec<&Call> = local_calls.iter().filter(|c| !skip.contains(&c.id) && audio_due(c, &root, &me)).collect();
    let total = need_audio.len();
    for (i, call) in need_audio.into_iter().enumerate() {
        status.line = format!("Copying {} of {} calls to iCloud", i + 1, total);
        set_status(status.clone(), notify);
        if let Err(e) = publish_audio(&root, &me, call) {
            eprintln!("sync audio {}: {e:#}", call.id);
        }
    }

    // What iCloud still has to upload.
    status.pending = 0;
    let mut waiting = false;
    {
        let mut first = FIRST_UNUPLOADED.lock().unwrap_or_else(|e| e.into_inner());
        let first = first.get_or_insert_with(HashMap::new);
        let mut seen = HashSet::new();
        for call in store::list()? {
            let dir = calls_dir.join(&call.id);
            for name in [format!("call.{me}.json"), "audio.m4a".to_string()] {
                let path = dir.join(&name);
                if !path.exists() || (name == "audio.m4a" && load_sidecar(&call.id).and_then(|s| s.audio_owner).as_deref() != Some(me.as_str())) {
                    continue;
                }
                if is_uploaded(&path) == Some(false) {
                    status.pending += 1;
                    let since = *first.entry(path.clone()).or_insert_with(SystemTime::now);
                    waiting |= since.elapsed().unwrap_or_default() > UPLOAD_GRACE;
                    seen.insert(path);
                }
            }
        }
        first.retain(|p, _| seen.contains(p));
    }

    state.last_synced = Some(Utc::now());
    save_state(&state)?;
    status.last_synced = state.last_synced.map(|t| sync_merge::format_time(&t));
    status.calls = std::fs::read_dir(&calls_dir).map(|d| d.flatten().filter(|e| e.path().is_dir() && !e.path().join("deleted.json").exists()).count()).unwrap_or(status.calls);
    if waiting {
        status.state = "waiting".into();
        status.line = "Waiting for iCloud".into();
    } else if status.pending > 0 {
        status.state = "ok".into();
        status.line = format!("Uploading {} {} to iCloud", status.pending, if status.pending == 1 { "file" } else { "files" });
    } else {
        status.state = "ok".into();
        status.line = "Up to date".into();
    }
    set_status(status, notify);
    Ok(outcome)
}

/// Only calls whose audio is saved are mirrored: ready, being transcribed, or failed with audio.
fn publishable(call: &Call) -> bool {
    match call.status {
        Status::Recording | Status::Saving => false,
        Status::Failed => store::audio_path(&call.id).is_ok_and(|p| p.exists()),
        Status::Ready | Status::Transcribing => true,
    }
}

fn status_word(status: Status) -> &'static str {
    match status {
        Status::Ready => "ready",
        Status::Failed => "failed",
        _ => "transcribing",
    }
}

fn scan_remote(dir: &Path, me: &str) -> Remote {
    let mut remote = Remote { names: names_in(dir), ..Default::default() };
    for name in remote.names.clone() {
        if name == "deleted.json" {
            match fetch(&dir.join(&name)) {
                Fetch::Ready(bytes) => match serde_json::from_slice::<Tombstone>(&bytes) {
                    Ok(t) => remote.tombstone = Some(t),
                    Err(_) => remote.tombstone_pending = true,
                },
                Fetch::Pending => remote.tombstone_pending = true,
                Fetch::Missing => {}
            }
            continue;
        }
        let Some(device) = name.strip_prefix("call.").and_then(|n| n.strip_suffix(".json")) else { continue };
        if !valid_device(device) {
            continue;
        }
        let path = dir.join(&name);
        if let Fetch::Ready(bytes) = fetch(&path) {
            if let Ok(copy) = serde_json::from_slice::<SharedCall>(&bytes) {
                if device == me {
                    remote.mine = Some(copy);
                } else {
                    remote.copies.push((device.to_string(), copy, age(&path)));
                }
            }
        }
    }
    remote
}

fn utterances_bytes(utterances: &[Utterance]) -> Vec<u8> {
    serde_json::to_vec(utterances).unwrap_or_default()
}

/// The values this Mac holds for a call, keyed like the stamped fields.
fn local_values(call: &Call, utterances: &[Utterance], sidecar: &Sidecar, me: &str) -> (BTreeMap<String, Value>, Option<(String, Value)>) {
    let mut values = BTreeMap::new();
    values.insert("title".to_string(), json!(call.title));
    values.insert("folder".to_string(), json!(call.folder));
    values.insert("pinned".to_string(), json!(call.pinned));
    for (key, name) in &call.speakers {
        values.insert(format!("speakers.{key}"), json!(name));
    }
    // Speaker names removed from call.json but published before become null through detect().
    let transcript = (!utterances.is_empty()).then(|| {
        let sha = sync_merge::sha256_hex(&utterances_bytes(utterances));
        let value = match (&sidecar.local_transcript_sha, sidecar.values.get("transcript")) {
            (Some(known), Some(v)) if *known == sha && !v.is_null() => v.clone(),
            _ => json!({ "by": me, "sha256": sha, "utterances": utterances.len() }),
        };
        (sha, value)
    });
    (values, transcript)
}

/// Publishes one local call and takes in what other devices changed. Returns true when the local
/// call changed.
fn sync_call(root: &Path, me: &str, call: &Call, remote: Option<&Remote>, restamp: bool) -> Result<bool> {
    let dir = store::folder(&call.id)?;
    let mirror = root.join("calls").join(&call.id);
    let mut sidecar = load_sidecar(&call.id).unwrap_or_default();
    let first = sidecar.origin.is_none();
    if first {
        sidecar.origin = Some(me.to_string());
        sidecar.audio_owner = Some(me.to_string());
    }
    let utterances = store::transcript(&call.id);
    let (values, transcript) = local_values(call, &utterances, &sidecar, me);

    // Spot local edits since the last pass.
    let (meta_time, transcript_time) = if restamp {
        (Some(Utc::now()), Some(Utc::now()))
    } else {
        (mtime(&dir.join("call.json")), mtime(&dir.join("transcript.json")))
    };
    let mut local = sync_merge::detect(&values, &sidecar.published, &sidecar.stamps, &fresh_stamp(meta_time, &sidecar.stamps, me));
    if let Some((_, value)) = &transcript {
        let mut current = BTreeMap::new();
        current.insert("transcript".to_string(), value.clone());
        local.extend(sync_merge::detect(&current, &sidecar.published, &sidecar.stamps, &fresh_stamp(transcript_time, &sidecar.stamps, me)));
    }
    // Fields this version does not edit (a summary from a newer phone app) are carried as they were.
    for (key, value) in &sidecar.values {
        if !local.contains_key(key) && !key.starts_with("speakers.") && !["title", "folder", "pinned", "transcript"].contains(&key.as_str()) {
            if let Some(stamp) = sidecar.stamps.get(key) {
                local.insert(key.clone(), Field { value: value.clone(), stamp: stamp.clone() });
            }
        }
    }

    let remote_fields = remote.map(Remote::fields).unwrap_or_default();
    let mut merged = sync_merge::merge(&local, &remote_fields);

    // The transcript: keep, adopt another device's newer file, or wait for it to arrive.
    let mut new_utterances: Option<Vec<Utterance>> = None;
    if let Some(winner) = merged.get("transcript").cloned() {
        let by = winner.value.get("by").and_then(Value::as_str).unwrap_or_default().to_string();
        let local_sha = transcript.as_ref().and_then(|(_, v)| v.get("sha256").and_then(Value::as_str).map(str::to_string));
        let mut remote_sha = None;
        let mut remote_utterances = None;
        if by != me && valid_device(&by) && local_sha.as_deref() != winner.value.get("sha256").and_then(Value::as_str) {
            if let Fetch::Ready(bytes) = fetch(&mirror.join(format!("transcript.{by}.json"))) {
                remote_sha = Some(sync_merge::sha256_hex(&bytes));
                remote_utterances = serde_json::from_slice::<Vec<Utterance>>(&bytes).ok();
            }
        }
        match sync_merge::transcript_step(&winner.value, local_sha.as_deref(), remote_sha.as_deref()) {
            TranscriptStep::Keep => {}
            TranscriptStep::Adopt => match remote_utterances {
                Some(u) => new_utterances = Some(u),
                None => restore_local_transcript(&mut merged, &local),
            },
            TranscriptStep::Wait => restore_local_transcript(&mut merged, &local),
        }
    }

    // Write winning values into the local call.
    let mut changed = false;
    let differs = |key: &str, value: &Value| merged.get(key).is_some_and(|f| f.value != *value);
    let speakers_differ = merged.iter().any(|(k, f)| {
        k.strip_prefix("speakers.").is_some_and(|key| match f.value.as_str() {
            Some(name) => call.speakers.get(key).map(String::as_str) != Some(name),
            None => call.speakers.contains_key(key),
        })
    });
    if differs("title", &json!(call.title)) || differs("folder", &json!(call.folder)) || differs("pinned", &json!(call.pinned)) || speakers_differ {
        store::update(&call.id, |c| apply_fields(c, &merged))?;
        changed = true;
    }
    if let Some(u) = &new_utterances {
        store::save_transcript(&call.id, u)?;
        sidecar.local_transcript_sha = Some(sync_merge::sha256_hex(&utterances_bytes(u)));
        if call.status != Status::Ready {
            store::update(&call.id, |c| {
                c.status = Status::Ready;
                c.error = None;
            })?;
        }
        changed = true;
    } else if let Some((sha, _)) = &transcript {
        sidecar.local_transcript_sha = Some(sha.clone());
    }

    // Remember what is now published.
    sidecar.published = merged.iter().map(|(k, f)| (k.clone(), sync_merge::field_hash(k, &f.value))).collect();
    sidecar.stamps = merged.iter().map(|(k, f)| (k.clone(), f.stamp.clone())).collect();
    sidecar.values = merged.iter().map(|(k, f)| (k.clone(), f.value.clone())).collect();

    // This Mac's transcript file, only while its transcript is the winning one.
    let mine_wins = merged.get("transcript").and_then(|f| f.value.get("by")).and_then(Value::as_str) == Some(me);
    let transcript_key = format!("transcript.{me}.json");
    if mine_wins {
        let current = if let Some(u) = &new_utterances { u.clone() } else { store::transcript(&call.id) };
        put(&mirror.join(&transcript_key), &utterances_bytes(&current), &mut sidecar.written, &transcript_key)?;
    } else if mirror.join(&transcript_key).exists() || sidecar.written.contains_key(&transcript_key) {
        remove(&mirror.join(&transcript_key));
        sidecar.written.remove(&transcript_key);
    }

    let fresh = store::load(&call.id).unwrap_or_else(|_| call.clone());
    write_call_file(root, me, &fresh, &mut sidecar, remote)?;
    save_sidecar(&call.id, &sidecar)?;
    Ok(changed)
}

fn restore_local_transcript(merged: &mut Fields, local: &Fields) {
    match local.get("transcript") {
        Some(f) => {
            merged.insert("transcript".into(), f.clone());
        }
        None => {
            merged.remove("transcript");
        }
    }
}

fn apply_fields(c: &mut Call, merged: &Fields) {
    for (key, field) in merged {
        match key.as_str() {
            "title" => {
                if let Some(t) = field.value.as_str().filter(|t| !t.trim().is_empty()) {
                    c.title = t.to_string();
                }
            }
            "folder" => c.folder = field.value.as_str().map(str::to_string),
            "pinned" => c.pinned = field.value.as_bool().unwrap_or(false),
            k => {
                if let Some(speaker) = k.strip_prefix("speakers.") {
                    match field.value.as_str() {
                        Some(name) => {
                            c.speakers.insert(speaker.to_string(), name.to_string());
                        }
                        None => {
                            c.speakers.remove(speaker);
                        }
                    }
                }
            }
        }
    }
}

/// Writes `call.<me>.json` from the sidecar's merged fields, when its content changed.
fn write_call_file(root: &Path, me: &str, call: &Call, sidecar: &mut Sidecar, remote: Option<&Remote>) -> Result<()> {
    let origin = sidecar.origin.clone().unwrap_or_else(|| me.to_string());
    let audio_owner = sidecar.audio_owner.clone().unwrap_or_else(|| origin.clone());
    let origin_copy = remote.and_then(Remote::origin_copy);
    let (has_audio, audio_bytes) = if audio_owner == me {
        (store::audio_path(&call.id).is_ok_and(|p| p.exists()), sidecar.audio_bytes)
    } else {
        origin_copy.map(|c| (c.has_audio, c.audio_bytes)).unwrap_or((true, 0))
    };
    let mut shared = SharedCall {
        id: call.id.clone(),
        origin,
        audio_owner,
        created_at: call.created_at.to_rfc3339(),
        duration_secs: (call.duration_secs * 100.0).round() / 100.0,
        status: status_word(call.status).to_string(),
        has_audio,
        audio_bytes,
        has_video: call.video.is_some(),
        ..Default::default()
    };
    let fields: Fields = sidecar
        .values
        .iter()
        .filter_map(|(k, v)| sidecar.stamps.get(k).map(|s| (k.clone(), Field { value: v.clone(), stamp: s.clone() })))
        .collect();
    shared.set_fields(&fields);
    let key = format!("call.{me}.json");
    let bytes = serde_json::to_vec_pretty(&shared)?;
    put(&root.join("calls").join(&call.id).join(&key), &bytes, &mut sidecar.written, &key)?;
    Ok(())
}

fn flac_key(id: &str) -> Option<String> {
    let meta = std::fs::metadata(store::audio_path(id).ok()?).ok()?;
    let t = meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis();
    Some(format!("{}:{t}", meta.len()))
}

/// True when a call this Mac recorded has audio that is not in the mirror yet (or changed).
fn audio_due(call: &Call, root: &Path, me: &str) -> bool {
    if !matches!(call.status, Status::Ready | Status::Failed) || !publishable(call) {
        return false;
    }
    let Some(sc) = load_sidecar(&call.id) else { return false };
    if sc.audio_owner.as_deref() != Some(me) {
        return false;
    }
    let dest = root.join("calls").join(&call.id).join("audio.m4a");
    sc.audio_source.is_none() || sc.audio_source != flac_key(&call.id) || !(dest.exists() || placeholder(&dest).is_some())
}

fn publish_audio(root: &Path, me: &str, call: &Call) -> Result<()> {
    let mirror = root.join("calls").join(&call.id);
    let listen = store::playback_file(&call.id)?;
    put_file(&mirror.join("audio.m4a"), &listen)?;
    let mut sidecar = load_sidecar(&call.id).unwrap_or_default();
    sidecar.audio_bytes = std::fs::metadata(&listen).map(|m| m.len()).unwrap_or(0);
    sidecar.audio_source = flac_key(&call.id);
    if let Ok((mic, system)) = store::waveform(&call.id, WAVEFORM_BINS) {
        let round = |v: &Vec<f32>| v.iter().map(|x| (x * 1000.0).round() / 1000.0).collect::<Vec<f32>>();
        let bytes = serde_json::to_vec(&json!([round(&mic), round(&system)]))?;
        put(&mirror.join("waveform.json"), &bytes, &mut sidecar.written, "waveform.json")?;
    }
    write_call_file(root, me, call, &mut sidecar, None)?;
    save_sidecar(&call.id, &sidecar)
}

/// Brings a call recorded on another device into the local library. Returns false while its audio
/// has not arrived (the next pass tries again).
fn adopt(root: &Path, me: &str, id: &str, remote: &Remote) -> Result<bool> {
    let mirror = root.join("calls").join(id);
    let origin = remote.origin_copy().ok_or_else(|| anyhow!("No copy of {id}"))?.clone();
    let audio = mirror.join("audio.m4a");
    match fetch_state(&audio) {
        FileState::Missing | FileState::Pending => return Ok(false),
        FileState::Here => {}
    }
    let target = store::root()?.join(id);
    if target.exists() {
        return Ok(false);
    }
    let merged = sync_merge::merge(&Fields::new(), &remote.fields());

    let work = staging()?.join(format!("adopt-{}", sync_merge::sha256_hex(id.as_bytes())));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let secs = crate::importer::decode_to_call_flac(&audio, &work)?;

    // The winning transcript, if its file is here.
    let mut utterances: Option<Vec<Utterance>> = None;
    if let Some(winner) = merged.get("transcript") {
        let by = winner.value.get("by").and_then(Value::as_str).unwrap_or_default();
        if valid_device(by) {
            if let Fetch::Ready(bytes) = fetch(&mirror.join(format!("transcript.{by}.json"))) {
                if sync_merge::transcript_step(&winner.value, None, Some(&sync_merge::sha256_hex(&bytes))) == TranscriptStep::Adopt {
                    utterances = serde_json::from_slice(&bytes).ok();
                }
            }
        }
    }
    let mut merged = merged;
    if utterances.is_none() {
        merged.remove("transcript");
    }

    let created_at = DateTime::parse_from_rfc3339(&origin.created_at).map(|t| t.with_timezone(&Local)).unwrap_or_else(|_| Local::now());
    let (status, error) = match (&utterances, origin.status.as_str()) {
        (Some(_), _) => (Status::Ready, None),
        (None, "failed") => (Status::Failed, Some("The iPhone could not transcribe this recording. Press Transcribe.".to_string())),
        (None, "ready") => (Status::Ready, None),
        _ => (Status::Transcribing, None),
    };
    let kind = if origin.origin.starts_with("iphone-") { "Recorded on iPhone" } else { "Recorded on another device" };
    let mut call = Call {
        id: id.to_string(),
        title: format!("Recording, {}", created_at.format("%b %-d, %-I:%M %p")),
        created_at,
        duration_secs: if origin.duration_secs > 0.0 { origin.duration_secs } else { secs },
        status,
        error,
        warning: None,
        devices: Some(kind.to_string()),
        folder: None,
        pinned: false,
        speakers: BTreeMap::new(),
        video: None,
    };
    apply_fields(&mut call, &merged);
    std::fs::write(work.join("call.json"), serde_json::to_vec_pretty(&call)?)?;
    let mut sidecar = Sidecar { origin: Some(origin.origin.clone()), audio_owner: Some(origin.audio_owner.clone()), ..Default::default() };
    if let Some(u) = &utterances {
        std::fs::write(work.join("transcript.json"), serde_json::to_vec_pretty(u)?)?;
        sidecar.local_transcript_sha = Some(sync_merge::sha256_hex(&utterances_bytes(u)));
    }
    sidecar.published = merged.iter().map(|(k, f)| (k.clone(), sync_merge::field_hash(k, &f.value))).collect();
    sidecar.stamps = merged.iter().map(|(k, f)| (k.clone(), f.stamp.clone())).collect();
    sidecar.values = merged.iter().map(|(k, f)| (k.clone(), f.value.clone())).collect();
    std::fs::write(work.join("sync.json"), serde_json::to_vec_pretty(&sidecar)?)?;
    std::fs::rename(&work, &target).with_context(|| format!("Could not add {id} to the library"))?;

    let mut sidecar = sidecar;
    write_call_file(root, me, &call, &mut sidecar, Some(remote))?;
    save_sidecar(id, &sidecar)?;
    Ok(true)
}

enum FileState {
    Missing,
    Pending,
    Here,
}

/// Like fetch(), without reading the file (audio can be large).
fn fetch_state(path: &Path) -> FileState {
    if !path.exists() {
        if placeholder(path).is_some() {
            request_download(path);
            return FileState::Pending;
        }
        return FileState::Missing;
    }
    if is_dataless(path) {
        request_download(path);
        return FileState::Pending;
    }
    FileState::Here
}

fn write_device_file(root: &Path, me: &str, state: &mut State) -> Result<()> {
    let due = state.device_written_at.is_none_or(|t| Utc::now() - t > chrono::Duration::minutes(10));
    let path = root.join("devices").join(format!("{me}.json"));
    if !due && path.exists() {
        return Ok(());
    }
    let file = DeviceFile { device: me.to_string(), name: computer_name(), kind: "mac".into(), last_seen: sync_merge::format_time(&Utc::now()) };
    let key = format!("devices/{me}.json");
    put(&path, &serde_json::to_vec_pretty(&file)?, &mut state.written, &key)?;
    state.device_written_at = Some(Utc::now());
    Ok(())
}

fn other_devices(root: &Path, me: &str) -> Vec<OtherDevice> {
    let dir = root.join("devices");
    let mut out = Vec::new();
    for name in names_in(&dir) {
        let Some(device) = name.strip_suffix(".json") else { continue };
        if device == me || !valid_device(device) {
            continue;
        }
        if let Fetch::Ready(bytes) = fetch(&dir.join(&name)) {
            if let Ok(d) = serde_json::from_slice::<DeviceFile>(&bytes) {
                out.push(OtherDevice { device: d.device, name: d.name, last_seen: d.last_seen });
            }
        }
    }
    out.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    out
}

/// The ordered folder list: the newest device's list wins whole. Returns true when the local list changed.
fn sync_folders(root: &Path, me: &str, state: &mut State) -> Result<bool> {
    let names = store::saved_folders();
    let hash = sync_merge::hash_value(&json!(names));
    let stamp = match (&state.folders_published, &state.folders_stamp) {
        (Some(h), Some(s)) if *h == hash => s.clone(),
        (_, previous) => {
            let path = store::config_dir().join("folders.json");
            let at = mtime(&path).unwrap_or(DateTime::<Utc>::UNIX_EPOCH);
            let floor = previous.as_ref().map(|s| s.at + chrono::Duration::milliseconds(1));
            Stamp::new(floor.map_or(at, |f| f.max(at)), me)
        }
    };
    let local = FolderList { names: names.clone(), stamp };
    let dir = root.join("library");
    let mut remotes = Vec::new();
    for name in names_in(&dir) {
        let Some(device) = name.strip_prefix("folders.").and_then(|n| n.strip_suffix(".json")) else { continue };
        if device == me || !valid_device(device) {
            continue;
        }
        if let Fetch::Ready(bytes) = fetch(&dir.join(&name)) {
            if let Ok(list) = serde_json::from_slice::<FolderList>(&bytes) {
                remotes.push(list);
            }
        }
    }
    let winner = sync_merge::merge_folders(&local, &remotes);
    let changed = winner.names != names;
    if changed {
        store::replace_folders(&winner.names)?;
    }
    state.folders_published = Some(sync_merge::hash_value(&json!(winner.names)));
    state.folders_stamp = Some(winner.stamp.clone());
    let key = format!("library/folders.{me}.json");
    put(&dir.join(format!("folders.{me}.json")), &serde_json::to_vec_pretty(&winner)?, &mut state.written, &key)?;
    Ok(changed)
}

// ---------------------------------------------------------------------------------------------
// When passes run: a worker thread, nudged by local changes and by file events in the mirror

enum Nudge {
    Now,
    Soon,
}

static NUDGE: OnceLock<Mutex<Sender<Nudge>>> = OnceLock::new();

/// Asks for a pass soon (after a local change). Cheap; does nothing before the worker starts.
pub fn trigger() {
    if let Some(tx) = NUDGE.get() {
        let _ = tx.lock().unwrap().send(Nudge::Soon);
    }
}

/// Starts the background worker: a pass now, after changes, on file events in the mirror
/// (debounced 2 s), and every 5 minutes. `on_status` gets every status update; `on_outcome` what a
/// pass did.
pub fn start_worker(on_status: impl Fn(&SyncStatus) + Send + 'static, on_outcome: impl Fn(Outcome) + Send + 'static) {
    let (tx, rx) = channel::<Nudge>();
    if NUDGE.set(Mutex::new(tx.clone())).is_err() {
        return;
    }
    let _ = tx.send(Nudge::Now);
    std::thread::spawn(move || {
        let mut watcher: Option<(PathBuf, notify::RecommendedWatcher)> = None;
        loop {
            match rx.recv_timeout(Duration::from_secs(5 * 60)) {
                Ok(Nudge::Soon) => {
                    // Let a burst of events settle.
                    std::thread::sleep(Duration::from_secs(2));
                    while rx.try_recv().is_ok() {}
                }
                Ok(Nudge::Now) => while rx.try_recv().is_ok() {},
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let on = enabled();
            let root = mirror_root();
            // Watch the mirror while sync is on.
            match (&watcher, on, &root) {
                (Some((watched, _)), true, Some(r)) if watched == r => {}
                (_, true, Some(r)) if r.exists() => {
                    let tx = tx.clone();
                    let made = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                        if let Ok(e) = event {
                            if !e.kind.is_access() {
                                let _ = tx.send(Nudge::Soon);
                            }
                        }
                    });
                    if let Ok(mut w) = made {
                        use notify::Watcher;
                        if w.watch(r, notify::RecursiveMode::Recursive).is_ok() {
                            watcher = Some((r.clone(), w));
                        }
                    }
                }
                (_, false, _) => watcher = None,
                _ => {}
            }
            // The pass's own writes fire file events too; they cause one more pass, which finds
            // nothing to do and writes nothing, so it does not repeat.
            if let Ok(outcome) = pass(&on_status) {
                on_outcome(outcome);
            }
        }
    });
}

#[cfg(test)]
mod tests;

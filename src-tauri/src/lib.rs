mod audio;
mod deepgram;
mod format;
mod importer;
mod integrations;
mod merge;
mod transcribe;
mod video;
pub mod mcp;
mod store;
mod sync;
mod sync_merge;
mod systap;

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use store::{Call, CallDetail, Settings, Status};

struct Active {
    call_id: String,
    recording: audio::Recording,
    /// The audio's time zero on the wall clock, to line the video up with it.
    audio_started_ms: i64,
    video: Option<video::Run>,
}

#[derive(Default)]
struct AppState {
    active: Mutex<Option<Active>>,
    preview: Mutex<Option<audio::Preview>>,
}

struct TrayItems {
    toggle: MenuItem<tauri::Wry>,
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn config_dir(_app: &AppHandle) -> PathBuf {
    store::config_dir()
}

fn changed(app: &AppHandle) {
    let _ = app.emit("calls-changed", ());
    sync::trigger();
}

fn recording_changed(app: &AppHandle, active: bool) {
    let _ = app.emit("recording-changed", active);
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.toggle.set_text(if active { "Stop recording" } else { "Start recording" });
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_title(if active { Some("REC") } else { None });
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    has_key: bool,
    settings: Settings,
    folder: String,
    recording_call: Option<String>,
    /// Set when started with --ui-test-playback: the window plays the newest call muted, logs, and quits.
    ui_test: bool,
}

#[tauri::command]
fn overview(app: AppHandle, state: tauri::State<AppState>) -> CmdResult<Overview> {
    let recording_call = state.active.lock().unwrap().as_ref().map(|a| a.call_id.clone());
    Ok(Overview {
        has_key: store::api_key().is_some(),
        settings: store::load_settings(&config_dir(&app)),
        folder: store::root().map_err(err)?.to_string_lossy().into_owned(),
        recording_call,
        ui_test: std::env::args().any(|a| a == "--ui-test-playback"),
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> CmdResult<()> {
    // The sync switches have their own commands; a save from the window never changes them.
    let current = store::load_settings(&config_dir(&app));
    let settings = Settings { sync_enabled: current.sync_enabled, sync_device: current.sync_device, sync_transcribe_iphone: current.sync_transcribe_iphone, ..settings };
    store::save_settings(&config_dir(&app), &settings).map_err(err)
}

#[tauri::command]
fn sync_status() -> sync::SyncStatus {
    sync::status()
}

/// Turns Sync with iCloud on (checking iCloud Drive first) or off.
#[tauri::command]
async fn set_sync_enabled(app: AppHandle, enabled: bool) -> CmdResult<sync::SyncStatus> {
    let status = tauri::async_runtime::spawn_blocking(move || sync::set_enabled(enabled)).await.map_err(err)?.map_err(|e| format!("{e:#}"))?;
    let _ = app.emit("sync-status", &status);
    Ok(status)
}

#[tauri::command]
fn set_sync_transcribe(enabled: bool) -> CmdResult<()> {
    sync::set_transcribe_iphone(enabled).map_err(err)
}

/// Deletes Fono's folder from iCloud Drive and turns sync off; the calls on this Mac stay.
#[tauri::command]
async fn remove_icloud_copy(app: AppHandle) -> CmdResult<sync::SyncStatus> {
    tauri::async_runtime::spawn_blocking(sync::remove_icloud_copy).await.map_err(err)?.map_err(|e| format!("{e:#}"))?;
    let status = sync::status();
    let _ = app.emit("sync-status", &status);
    Ok(status)
}

#[tauri::command]
fn sync_now() {
    sync::trigger();
}

#[tauri::command]
async fn save_api_key(key: String) -> CmdResult<()> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Paste your Deepgram API key first".into());
    }
    deepgram::verify_key(&key).await.map_err(err)?;
    store::set_api_key(&key).map_err(err)
}

#[tauri::command]
fn remove_api_key() -> CmdResult<()> {
    store::delete_api_key().map_err(err)
}

fn start(app: &AppHandle) -> anyhow::Result<Call> {
    let state = app.state::<AppState>();
    // The meter's preview stream would hold the microphone too.
    state.preview.lock().unwrap().take();
    let mut active = state.active.lock().unwrap();
    if let Some(a) = active.as_ref() {
        return store::load(&a.call_id);
    }
    let call = store::new_call()?;
    let settings = store::load_settings(&config_dir(app));
    let microphone = settings.microphone.clone();
    let audio_started_ms = video::now_ms();
    let recording = match audio::Recording::start(&store::folder(&call.id)?, microphone.as_deref()) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(store::folder(&call.id)?);
            return Err(e);
        }
    };
    // The video is extra: if it cannot start, the call records audio as always and says why.
    let video = if settings.record_video {
        match video::start(&store::folder(&call.id)?, &settings) {
            Ok(run) => Some(run),
            Err(e) => {
                let _ = store::update(&call.id, |c| c.warning = Some(format!("No video: {e:#}")));
                None
            }
        }
    } else {
        None
    };
    *active = Some(Active { call_id: call.id.clone(), recording, audio_started_ms, video });
    drop(active);
    recording_changed(app, true);
    changed(app);
    Ok(call)
}

fn stop(app: &AppHandle) -> anyhow::Result<Option<Call>> {
    let state = app.state::<AppState>();
    let Some(Active { call_id, recording, audio_started_ms, mut video }) = state.active.lock().unwrap().take() else {
        return Ok(None);
    };
    if let Some(v) = video.as_mut() {
        v.signal_stop(); // end the picture with the sound, not after the audio is saved
    }
    let call = store::update(&call_id, |c| c.status = Status::Saving)?;
    recording_changed(app, false);
    changed(app);

    let app = app.clone();
    std::thread::spawn(move || {
        let saved = store::audio_path(&call_id).and_then(|out| recording.finish(&out));
        match saved {
            Ok(finished) => {
                let mut notes = finished.notes.clone();
                let mut video_file = None;
                if let (Some(v), Ok(audio)) = (video, store::audio_path(&call_id)) {
                    let (file, video_notes) = v.finish(&audio, audio_started_ms);
                    video_file = file;
                    notes.extend(video_notes);
                }
                let _ = store::update(&call_id, |c| {
                    c.duration_secs = finished.duration_secs;
                    c.video = video_file.clone();
                    if let Some(w) = c.warning.take() {
                        notes.insert(0, w);
                    }
                    c.warning = (!notes.is_empty()).then(|| notes.join(" "));
                    c.devices = Some(match &finished.system_device {
                        Some(system) => format!("{} · {}", finished.mic_device, system),
                        None => finished.mic_device.clone(),
                    });
                });
                transcribe_now(&app, &call_id);
            }
            Err(e) => {
                let _ = store::update(&call_id, |c| {
                    c.status = Status::Failed;
                    c.error = Some(format!("Saving the audio failed: {e:#}"));
                });
                changed(&app);
            }
        }
    });
    Ok(Some(call))
}

/// Sends the call's audio to Deepgram and stores the transcript, telling the window as it goes.
/// Runs on a worker thread.
fn transcribe_now(app: &AppHandle, call_id: &str) {
    let app2 = app.clone();
    let _ = transcribe::run(call_id, move || changed(&app2));
}

/// Quitting mid-call keeps the audio: it is saved here, and the call waits for Transcribe.
fn save_before_quit(app: &AppHandle) {
    let Some(Active { call_id, recording, audio_started_ms, mut video }) = app.state::<AppState>().active.lock().unwrap().take() else {
        return;
    };
    if let Some(v) = video.as_mut() {
        v.signal_stop();
    }
    let saved = store::audio_path(&call_id).and_then(|out| recording.finish(&out));
    if let (Some(v), Ok(audio), true) = (video, store::audio_path(&call_id), saved.is_ok()) {
        let (file, _) = v.finish(&audio, audio_started_ms);
        let _ = store::update(&call_id, |c| c.video = file);
    }
    let _ = store::update(&call_id, |c| {
        c.status = Status::Failed;
        match saved {
            Ok(finished) => {
                c.duration_secs = finished.duration_secs;
                c.error = Some("Fono quit before transcribing this call. Press Transcribe.".into());
            }
            Err(e) => c.error = Some(format!("Saving the audio failed: {e:#}")),
        }
    });
}

fn toggle(app: &AppHandle) {
    let recording = app.state::<AppState>().active.lock().unwrap().is_some();
    let result = if recording { stop(app).map(|_| ()) } else { start(app).map(|_| ()) };
    if let Err(e) = result {
        let _ = app.emit("fono-error", format!("{e:#}"));
        show_window(app);
    }
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn start_recording(app: AppHandle) -> CmdResult<Call> {
    start(&app).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn stop_recording(app: AppHandle) -> CmdResult<Option<Call>> {
    stop(&app).map_err(|e| format!("{e:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Live {
    call_id: String,
    elapsed_secs: f64,
    mic: f32,
    system: f32,
    /// Other apps are playing but nothing reaches the system channel.
    system_silent: bool,
    /// The system capture is not running at all.
    system_down: bool,
    /// The microphone delivers pure silence.
    mic_silent: bool,
    /// The microphone being recorded.
    mic_name: String,
    /// Set when Fono switched microphones by itself.
    mic_rescue: Option<String>,
    /// The video beside the audio, when one is recording.
    video: Option<video::LiveVideo>,
}

#[tauri::command]
fn recording_status(state: tauri::State<AppState>) -> Option<Live> {
    let active = state.active.lock().unwrap();
    active.as_ref().map(|a| Live {
        video: a.video.as_ref().map(video::Run::live),
        call_id: a.call_id.clone(),
        elapsed_secs: a.recording.started.elapsed().as_secs_f64(),
        mic: a.recording.levels.take(audio::Track::Mic),
        system: a.recording.levels.take(audio::Track::System),
        system_silent: a.recording.health.system_silent.load(std::sync::atomic::Ordering::Relaxed),
        system_down: a.recording.health.system_down.load(std::sync::atomic::Ordering::Relaxed),
        mic_silent: a.recording.health.mic_silent.load(std::sync::atomic::Ordering::Relaxed),
        mic_name: a.recording.health.mic_name.lock().unwrap().clone(),
        mic_rescue: a.recording.health.mic_rescue.lock().unwrap().clone(),
    })
}

/// Plays a chime and confirms Fono hears both your Mac's sound and your microphone.
#[tauri::command]
async fn check_audio(state: tauri::State<'_, AppState>) -> CmdResult<audio::Check> {
    if state.active.lock().unwrap().is_some() {
        return Err("Stop the recording first".into());
    }
    let microphone = store::load_settings(&store::config_dir()).microphone;
    tauri::async_runtime::spawn_blocking(move || audio::check(microphone.as_deref())).await.map_err(err)
}

#[tauri::command]
async fn list_microphones() -> Vec<audio::Microphone> {
    tauri::async_runtime::spawn_blocking(audio::microphones).await.unwrap_or_default()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewLevel {
    name: String,
    level: f32,
}

/// Starts (or switches) the microphone level meter; a no-op while recording, whose own meter is live.
#[tauri::command]
fn mic_preview_start(state: tauri::State<AppState>) -> CmdResult<String> {
    if state.active.lock().unwrap().is_some() {
        return Ok(String::new());
    }
    let microphone = store::load_settings(&store::config_dir()).microphone;
    let preview = audio::Preview::start(microphone.as_deref()).map_err(|e| format!("{e:#}"))?;
    let name = preview.name.clone();
    *state.preview.lock().unwrap() = Some(preview);
    Ok(name)
}

#[tauri::command]
fn mic_preview_level(state: tauri::State<AppState>) -> Option<PreviewLevel> {
    state.preview.lock().unwrap().as_ref().map(|p| PreviewLevel { name: p.name.clone(), level: p.level() })
}

#[tauri::command]
fn mic_preview_stop(state: tauri::State<AppState>) {
    state.preview.lock().unwrap().take();
}

/// Switches the microphone mid-call; also saved as the choice for the next call.
#[tauri::command]
fn switch_microphone(app: AppHandle, state: tauri::State<AppState>, microphone: Option<String>) -> CmdResult<()> {
    let mut settings = store::load_settings(&config_dir(&app));
    settings.microphone = microphone.clone();
    store::save_settings(&config_dir(&app), &settings).map_err(err)?;
    if let Some(active) = state.active.lock().unwrap().as_ref() {
        *active.recording.health.mic_request.lock().unwrap() = Some(microphone);
    }
    Ok(())
}

#[tauri::command]
fn mcp_status() -> integrations::Status {
    integrations::status()
}

#[tauri::command]
async fn mcp_connect(which: String) -> CmdResult<integrations::Status> {
    tauri::async_runtime::spawn_blocking(move || integrations::connect(&which).map(|_| integrations::status()))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn open_privacy() -> CmdResult<()> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture")
        .spawn()
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
fn list_calls() -> CmdResult<Vec<Call>> {
    store::list().map_err(err)
}

#[tauri::command]
fn search_calls(app: AppHandle, query: String) -> CmdResult<Vec<store::Hit>> {
    let me = store::load_settings(&config_dir(&app)).name;
    store::search(&query, &me).map_err(err)
}

#[tauri::command]
fn get_call(id: String) -> CmdResult<CallDetail> {
    store::detail(&id).map_err(err)
}

#[tauri::command]
fn rename_call(app: AppHandle, id: String, title: String) -> CmdResult<Call> {
    let title = title.trim().to_string();
    let call = store::update(&id, |c| {
        if !title.is_empty() {
            c.title = title
        }
    })
    .map_err(err)?;
    changed(&app);
    Ok(call)
}

#[tauri::command]
fn rename_speaker(app: AppHandle, id: String, key: String, name: String) -> CmdResult<Call> {
    let name = name.trim().to_string();
    let call = store::update(&id, |c| {
        if name.is_empty() {
            c.speakers.remove(&key);
        } else {
            c.speakers.insert(key, name);
        }
    })
    .map_err(err)?;
    changed(&app);
    Ok(call)
}

#[tauri::command]
fn merge_speakers(app: AppHandle, id: String, from: String, into: String) -> CmdResult<Call> {
    let call = store::merge_speakers(&id, &from, &into).map_err(err)?;
    changed(&app);
    Ok(call)
}

/// Joins calls into one (see merge.rs); returns the merged call, which keeps the earliest one's id.
#[tauri::command]
fn merge_calls(app: AppHandle, state: tauri::State<AppState>, ids: Vec<String>, title: Option<String>) -> CmdResult<Call> {
    if state.active.lock().unwrap().as_ref().is_some_and(|a| ids.contains(&a.call_id)) {
        return Err("Stop the recording before merging it".into());
    }
    let call = merge::merge(&ids, title.as_deref()).map_err(err)?;
    changed(&app);
    Ok(call)
}

/// The listening copy's bytes, made on first use. Sent over IPC as raw bytes and played from a
/// blob URL: the file-URL route (asset protocol) did not play audio in the window.
#[tauri::command]
async fn playback_audio(id: String) -> CmdResult<tauri::ipc::Response> {
    let bytes = tauri::async_runtime::spawn_blocking(move || store::playback_file(&id).and_then(|p| Ok(std::fs::read(p)?)))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[derive(Serialize)]
struct Waveform {
    mic: Vec<f32>,
    system: Vec<f32>,
}

#[tauri::command]
async fn waveform(id: String, bins: usize) -> CmdResult<Waveform> {
    let bins = bins.clamp(50, 2000);
    tauri::async_runtime::spawn_blocking(move || store::waveform(&id, bins))
        .await
        .map_err(err)?
        .map(|(mic, system)| Waveform { mic, system })
        .map_err(|e| format!("{e:#}"))
}

/// Imports audio or video files: each becomes a call right away, then is decoded and transcribed in turn.
#[tauri::command]
fn import_files(app: AppHandle, paths: Vec<String>) -> CmdResult<Vec<Call>> {
    let mut calls = Vec::new();
    let mut errors = Vec::new();
    for path in &paths {
        match importer::begin(std::path::Path::new(path), None) {
            Ok(call) => calls.push((call, path.clone())),
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    if calls.is_empty() {
        return Err(errors.join("; "));
    }
    changed(&app);
    let created: Vec<Call> = calls.iter().map(|(c, _)| c.clone()).collect();
    std::thread::spawn(move || {
        for (call, path) in calls {
            if importer::finish(&call.id, std::path::Path::new(&path)).is_ok() {
                transcribe_now(&app, &call.id);
            } else {
                changed(&app);
            }
        }
    });
    Ok(created)
}

#[tauri::command]
fn import_extensions() -> Vec<&'static str> {
    importer::EXTENSIONS.to_vec()
}

/// Errors from the window, kept in ui.log next to the settings for diagnosis.
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn ui_log(message: String) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(store::config_dir().join("ui.log")) {
        let _ = writeln!(f, "{} {}", chrono::Local::now().format("%F %T"), message);
    }
}

/// Turns starting at login on or off. Fono then opens quietly in the menu bar.
#[tauri::command]
fn set_launch_at_login(app: AppHandle, enabled: bool) -> CmdResult<bool> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable().map_err(err)?;
    } else {
        launcher.disable().map_err(err)?;
    }
    let mut settings = store::load_settings(&config_dir(&app));
    settings.launch_at_login = launcher.is_enabled().unwrap_or(enabled);
    store::save_settings(&config_dir(&app), &settings).map_err(err)?;
    Ok(settings.launch_at_login)
}

#[tauri::command]
fn list_folders() -> Vec<String> {
    store::folders()
}

#[tauri::command]
fn add_folder(app: AppHandle, name: String) -> CmdResult<String> {
    let name = store::add_folder(&name).map_err(err)?;
    changed(&app);
    Ok(name)
}

#[tauri::command]
fn rename_folder(app: AppHandle, old: String, new: String) -> CmdResult<()> {
    store::rename_folder(&old, &new).map_err(err)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
fn delete_folder(app: AppHandle, name: String) -> CmdResult<()> {
    store::delete_folder(&name).map_err(err)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
fn set_call_folder(app: AppHandle, id: String, folder: Option<String>) -> CmdResult<Call> {
    let call = store::set_folder(&id, folder.as_deref()).map_err(err)?;
    changed(&app);
    Ok(call)
}

#[tauri::command]
fn pin_call(app: AppHandle, id: String, pinned: bool) -> CmdResult<Call> {
    let call = store::set_pinned(&id, pinned).map_err(err)?;
    changed(&app);
    Ok(call)
}

#[tauri::command]
fn delete_call(app: AppHandle, state: tauri::State<AppState>, id: String) -> CmdResult<()> {
    if state.active.lock().unwrap().as_ref().is_some_and(|a| a.call_id == id) {
        return Err("Stop the recording before deleting it".into());
    }
    store::trash(&id).map_err(err)?;
    changed(&app);
    Ok(())
}

#[tauri::command]
fn retranscribe(app: AppHandle, id: String) -> CmdResult<()> {
    if !store::audio_path(&id).map_err(err)?.exists() {
        return Err("This call has no saved audio".into());
    }
    std::thread::spawn(move || transcribe_now(&app, &id));
    Ok(())
}

/// Live video controls: "start" adds video to a call already recording; "camera", "corner" and
/// "bubble" change the layout from now on. Corner and size are kept for the next calls too.
#[tauri::command]
fn video_control(app: AppHandle, state: tauri::State<AppState>, what: String, value: String) -> CmdResult<()> {
    let mut active = state.active.lock().unwrap();
    let a = active.as_mut().ok_or("Nothing is recording")?;
    let settings = store::load_settings(&config_dir(&app));
    if what == "start" {
        if let Some(run) = a.video.as_mut() {
            if !run.ended() {
                return Ok(());
            }
        }
        // A fresh start replaces a video that never got going.
        let run = video::start(&store::folder(&a.call_id).map_err(err)?, &settings).map_err(|e| format!("{e:#}"))?;
        a.video = Some(run);
        let _ = store::update(&a.call_id, |c| {
            if c.warning.as_deref().is_some_and(|w| w.starts_with("No video")) {
                c.warning = None;
            }
        });
        return Ok(());
    }
    let run = a.video.as_mut().ok_or("No video is recording")?;
    run.control(&what, &value).map_err(|e| format!("{e:#}"))?;
    if what == "corner" || what == "bubble" {
        let mut next = settings;
        if what == "corner" {
            next.video_corner = Some(value);
        } else {
            next.video_bubble = Some(value);
        }
        let _ = store::save_settings(&config_dir(&app), &next);
    }
    Ok(())
}

#[tauri::command]
async fn video_sources() -> CmdResult<serde_json::Value> {
    tauri::async_runtime::spawn_blocking(video::sources).await.map_err(err)?.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn video_test(app: AppHandle) -> CmdResult<()> {
    let settings = store::load_settings(&config_dir(&app));
    tauri::async_runtime::spawn_blocking(move || video::test(&settings)).await.map_err(err)?.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn open_video(id: String) -> CmdResult<()> {
    let call = store::load(&id).map_err(err)?;
    let file = call.video.ok_or("This call has no video")?;
    let path = store::folder(&id).map_err(err)?.join(file);
    if !path.exists() {
        return Err("The video file is gone from the call's folder".into());
    }
    std::process::Command::new("open").arg(&path).spawn().map_err(err)?;
    Ok(())
}

#[tauri::command]
fn reveal(id: Option<String>) -> CmdResult<()> {
    let path = match id {
        Some(id) => store::folder(&id).map_err(err)?,
        None => store::root().map_err(err)?,
    };
    std::process::Command::new("open").arg(&path).spawn().map_err(err)?;
    Ok(())
}

/// `Fono --check`: the audio check from the command line, printed as JSON (also saved next to the settings).
pub fn check_cli() {
    let result = audio::check(store::load_settings(&store::config_dir()).microphone.as_deref());
    let json = serde_json::to_string_pretty(&result).unwrap_or_default();
    let _ = std::fs::create_dir_all(store::config_dir());
    let _ = std::fs::write(store::config_dir().join("last-check.json"), &json);
    println!("{json}");
}

/// `Fono --record-test`: a real 6-second recording through the full path while chimes play,
/// then the loudest sample on each channel of the saved file. For checking a Mac's setup.
pub fn record_test_cli() {
    let dir = std::env::temp_dir().join(format!("fono-record-test-{}", std::process::id()));
    let report = (|| -> anyhow::Result<serde_json::Value> {
        std::fs::create_dir_all(&dir)?;
        let microphone = store::load_settings(&store::config_dir()).microphone;
        let recording = audio::Recording::start(&dir, microphone.as_deref())?;
        let mut chimes = Vec::new();
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(1200));
            chimes.push((recording.started.elapsed().as_secs_f64() * 10.0).round() / 10.0);
            let _ = std::process::Command::new("afplay").args(["-v", "0.6", "/System/Library/Sounds/Glass.aiff"]).status();
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        let out = dir.join("audio.flac");
        let finished = recording.finish(&out)?;
        let (mic, system) = audio::channel_peaks(&out)?;
        let heard = audio::onsets(&out)?;
        Ok(serde_json::json!({
            "seconds": finished.duration_secs,
            "micSecs": finished.mic_secs,
            "systemSecs": finished.system_secs,
            "wallSecs": finished.wall_secs,
            "micPeak": mic,
            "systemPeak": system,
            "micDevice": finished.mic_device,
            "systemDevice": finished.system_device,
            "notes": finished.notes,
            "chimesPlayedAt": chimes,
            "systemSoundStartsAt": heard,
            "flacBytes": std::fs::metadata(&out)?.len(),
        }))
    })()
    .unwrap_or_else(|e| serde_json::json!({ "error": format!("{e:#}") }));
    let _ = std::fs::remove_dir_all(&dir);
    let json = serde_json::to_string_pretty(&report).unwrap_or_default();
    let _ = std::fs::create_dir_all(store::config_dir());
    let _ = std::fs::write(store::config_dir().join("last-record-test.json"), &json);
    println!("{json}");
}

/// `Fono --transcribe <id|latest>`: what the Transcribe button does, from the command line.
/// `Fono --repair-squeezed <id> [factor]`: un-squeezes a call's "them" channel (see audio::repair_squeezed).
pub fn repair_cli(id: &str, factor: f64) {
    let result = store::folder(id).and_then(|dir| audio::repair_squeezed(&dir, factor));
    let json = match result {
        Ok((secs, segments)) => serde_json::json!({ "id": id, "seconds": secs, "segments": segments }),
        Err(e) => serde_json::json!({ "error": format!("{e:#}") }),
    };
    let _ = std::fs::write(store::config_dir().join("last-repair.json"), json.to_string());
    println!("{json}");
}

/// `Fono --sync [on|off|pass|status]`: one sync pass with no window, for testing against
/// `FONO_HOME` and `FONO_MIRROR` while the installed Fono keeps running. `on` and `off` switch
/// sync first. Prints the status and what the pass did; it does not transcribe.
pub fn sync_cli(action: &str) {
    let report = (|| -> anyhow::Result<serde_json::Value> {
        match action {
            "on" => drop(sync::set_enabled(true)?),
            "off" => drop(sync::set_enabled(false)?),
            "status" => return Ok(serde_json::to_value(sync::status())?),
            _ => {}
        }
        let outcome = sync::pass(&|_| {})?;
        Ok(serde_json::json!({
            "status": sync::status(),
            "changed": outcome.changed,
            "transcribe": outcome.transcribe,
        }))
    })()
    .unwrap_or_else(|e| serde_json::json!({ "error": format!("{e:#}") }));
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
}

pub fn transcribe_cli(target: &str) {
    let report = (|| -> anyhow::Result<serde_json::Value> {
        let id = if target == "latest" {
            store::list()?.into_iter().next().map(|c| c.id).ok_or_else(|| anyhow::anyhow!("No calls"))?
        } else {
            target.to_string()
        };
        let started = std::time::Instant::now();
        let utterances = transcribe::run(&id, || {})?;
        let settings = store::load_settings(&store::config_dir());
        let call = store::load(&id)?;
        Ok(serde_json::json!({
            "id": id,
            "seconds": started.elapsed().as_secs_f64(),
            "lines": utterances.len(),
            "transcript": format::transcript_text(&call, &utterances, &settings.name),
        }))
    })()
    .unwrap_or_else(|e| serde_json::json!({ "error": format!("{e:#}") }));
    let json = serde_json::to_string_pretty(&report).unwrap_or_default();
    let _ = std::fs::write(store::config_dir().join("last-transcribe.json"), &json);
    println!("{json}");
}

pub fn run() {
    let shortcut = Shortcut::new(Some(Modifiers::ALT | Modifiers::SUPER), Code::KeyR);

    tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, pressed, event| {
                    if pressed == &shortcut && event.state() == ShortcutState::Pressed {
                        toggle(app);
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .manage(AppState::default())
        .setup(move |app| {
            // Opened at login: stay in the menu bar. Otherwise show the window (it starts hidden so
            // a login launch never flashes it).
            if !std::env::args().any(|a| a == "--hidden") {
                show_window(app.handle());
            }
            let _ = store::migrate_from_documents();
            let _ = store::recover_interrupted();
            let _ = app.global_shortcut().register(shortcut);

            // Sync with iCloud runs on its own thread; it tells the window what it changed.
            let status_app = app.handle().clone();
            let outcome_app = app.handle().clone();
            sync::start_worker(
                move |status| {
                    let _ = status_app.emit("sync-status", status);
                },
                move |outcome| {
                    if outcome.changed {
                        let _ = outcome_app.emit("calls-changed", ());
                    }
                    for id in outcome.transcribe {
                        let app = outcome_app.clone();
                        std::thread::spawn(move || transcribe_now(&app, &id));
                    }
                },
            );

            let handle = app.handle();
            let toggle_item = MenuItem::with_id(handle, "toggle", "Start recording", true, Some("Alt+Cmd+R"))?;
            let open = MenuItem::with_id(handle, "open", "Open Fono", true, None::<&str>)?;
            let folder = MenuItem::with_id(handle, "folder", "Show recordings in Finder", true, None::<&str>)?;
            let quit = MenuItem::with_id(handle, "quit", "Quit Fono", true, None::<&str>)?;
            let menu = Menu::with_items(
                handle,
                &[&toggle_item, &PredefinedMenuItem::separator(handle)?, &open, &folder, &PredefinedMenuItem::separator(handle)?, &quit],
            )?;
            app.manage(TrayItems { toggle: toggle_item });

            TrayIconBuilder::with_id("main")
                .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
                .icon_as_template(true)
                .tooltip("Fono")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "toggle" => toggle(app),
                    "open" => show_window(app),
                    "folder" => {
                        let _ = reveal(None);
                    }
                    "quit" => {
                        save_before_quit(app);
                        app.exit(0);
                    }
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps Fono in the menu bar, ready for the next call.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            overview,
            save_settings,
            save_api_key,
            remove_api_key,
            start_recording,
            stop_recording,
            video_sources,
            video_control,
            video_test,
            open_video,
            recording_status,
            list_calls,
            search_calls,
            get_call,
            rename_call,
            rename_speaker,
            merge_speakers,
            merge_calls,
            list_folders,
            add_folder,
            rename_folder,
            delete_folder,
            set_call_folder,
            pin_call,
            playback_audio,
            waveform,
            ui_log,
            import_files,
            import_extensions,
            quit_app,
            set_launch_at_login,
            delete_call,
            retranscribe,
            reveal,
            check_audio,
            list_microphones,
            mic_preview_start,
            mic_preview_level,
            mic_preview_stop,
            mcp_status,
            switch_microphone,
            mcp_connect,
            open_privacy,
            sync_status,
            set_sync_enabled,
            set_sync_transcribe,
            remove_icloud_copy,
            sync_now
        ])
        .build(tauri::generate_context!())
        .expect("error while building Fono")
        .run(|app, event| {
            if let RunEvent::Reopen { .. } = event {
                show_window(app);
            }
        });
}

mod audio;
mod deepgram;
mod format;
pub mod mcp;
mod store;

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};

use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use store::{Call, CallDetail, Settings, Status};

struct Active {
    call_id: String,
    recording: audio::Recording,
}

#[derive(Default)]
struct AppState {
    active: Mutex<Option<Active>>,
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
}

#[tauri::command]
fn overview(app: AppHandle, state: tauri::State<AppState>) -> CmdResult<Overview> {
    let recording_call = state.active.lock().unwrap().as_ref().map(|a| a.call_id.clone());
    Ok(Overview {
        has_key: store::api_key().is_some(),
        settings: store::load_settings(&config_dir(&app)),
        folder: store::root().map_err(err)?.to_string_lossy().into_owned(),
        recording_call,
    })
}

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> CmdResult<()> {
    store::save_settings(&config_dir(&app), &settings).map_err(err)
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
    let mut active = state.active.lock().unwrap();
    if let Some(a) = active.as_ref() {
        return store::load(&a.call_id);
    }
    let call = store::new_call()?;
    let recording = match audio::Recording::start(&store::folder(&call.id)?) {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(store::folder(&call.id)?);
            return Err(e);
        }
    };
    let call = match &recording.system_error {
        Some(warning) => store::update(&call.id, |c| c.warning = Some(warning.clone()))?,
        None => call,
    };
    *active = Some(Active { call_id: call.id.clone(), recording });
    drop(active);
    recording_changed(app, true);
    changed(app);
    Ok(call)
}

fn stop(app: &AppHandle) -> anyhow::Result<Option<Call>> {
    let state = app.state::<AppState>();
    let Some(Active { call_id, recording }) = state.active.lock().unwrap().take() else {
        return Ok(None);
    };
    let call = store::update(&call_id, |c| c.status = Status::Saving)?;
    recording_changed(app, false);
    changed(app);

    let app = app.clone();
    std::thread::spawn(move || {
        let saved = store::audio_path(&call_id).and_then(|out| recording.finish(&out));
        match saved {
            Ok(finished) => {
                let _ = store::update(&call_id, |c| {
                    c.duration_secs = finished.duration_secs;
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

/// Sends the call's audio to Deepgram and stores the transcript. Runs on a worker thread.
fn transcribe_now(app: &AppHandle, call_id: &str) {
    let Some(key) = store::api_key() else {
        let _ = store::update(call_id, |c| {
            c.status = Status::Failed;
            c.error = Some("Add your Deepgram key in Settings, then press Transcribe.".into());
        });
        changed(app);
        return;
    };
    let _ = store::update(call_id, |c| {
        c.status = Status::Transcribing;
        c.error = None;
    });
    changed(app);

    let language = store::load_settings(&config_dir(app)).language;
    let result = store::audio_path(call_id)
        .and_then(|path| Ok(std::fs::read(path)?))
        .and_then(|bytes| tauri::async_runtime::block_on(deepgram::transcribe(&key, bytes, &language)));
    match result.and_then(|utterances| store::save_transcript(call_id, &utterances)) {
        Ok(()) => {
            let _ = store::update(call_id, |c| c.status = Status::Ready);
        }
        Err(e) => {
            let _ = store::update(call_id, |c| {
                c.status = Status::Failed;
                c.error = Some(format!("{e:#}"));
            });
        }
    }
    changed(app);
}

/// Quitting mid-call keeps the audio: it is saved here, and the call waits for Transcribe.
fn save_before_quit(app: &AppHandle) {
    let Some(Active { call_id, recording }) = app.state::<AppState>().active.lock().unwrap().take() else {
        return;
    };
    let saved = store::audio_path(&call_id).and_then(|out| recording.finish(&out));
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
    system_ok: bool,
}

#[tauri::command]
fn recording_status(state: tauri::State<AppState>) -> Option<Live> {
    let active = state.active.lock().unwrap();
    active.as_ref().map(|a| Live {
        call_id: a.call_id.clone(),
        elapsed_secs: a.recording.started.elapsed().as_secs_f64(),
        mic: a.recording.levels.take(audio::Track::Mic),
        system: a.recording.levels.take(audio::Track::System),
        system_ok: a.recording.system_error.is_none(),
    })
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

#[tauri::command]
fn reveal(id: Option<String>) -> CmdResult<()> {
    let path = match id {
        Some(id) => store::folder(&id).map_err(err)?,
        None => store::root().map_err(err)?,
    };
    std::process::Command::new("open").arg(&path).spawn().map_err(err)?;
    Ok(())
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
        .manage(AppState::default())
        .setup(move |app| {
            let _ = store::recover_interrupted();
            let _ = app.global_shortcut().register(shortcut);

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
            recording_status,
            list_calls,
            search_calls,
            get_call,
            rename_call,
            rename_speaker,
            delete_call,
            retranscribe,
            reveal
        ])
        .build(tauri::generate_context!())
        .expect("error while building Fono")
        .run(|app, event| {
            if let RunEvent::Reopen { .. } = event {
                show_window(app);
            }
        });
}

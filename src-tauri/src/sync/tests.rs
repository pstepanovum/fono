//! Two devices simulated in one process: each test thread switches between scratch homes that
//! share one scratch mirror. Nothing here touches the real library or iCloud Drive.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use super::*;
use crate::store::TEST_HOME;

struct World {
    base: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let base = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(base.path().join("mirror")).unwrap();
        Self { base }
    }

    fn mirror(&self) -> PathBuf {
        self.base.path().join("mirror")
    }

    /// Makes `device` the current one for this thread, with sync on.
    fn on(&self, device: &str) {
        let home = self.base.path().join(device);
        std::fs::create_dir_all(&home).unwrap();
        TEST_HOME.with(|h| *h.borrow_mut() = Some(home.clone()));
        TEST_MIRROR.with(|m| *m.borrow_mut() = Some(self.mirror()));
        let mut s = store::load_settings(&home);
        if s.sync_device.as_deref() != Some(device) || !s.sync_enabled {
            s.sync_device = Some(device.to_string());
            s.sync_enabled = true;
            store::save_settings(&home, &s).unwrap();
        }
    }

    fn pass(&self, device: &str) -> Outcome {
        self.on(device);
        pass(&|_| {}).unwrap()
    }

    fn call_dir(&self, id: &str) -> PathBuf {
        self.mirror().join("calls").join(id)
    }
}

fn wav(path: &Path, secs: f32) {
    let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..(16_000.0 * secs) as usize {
        w.write_sample(((i as f32 * 0.07).sin() * 7000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
}

fn utterance(channel: u32, speaker: u32, text: &str) -> Utterance {
    Utterance { start: 0.5, end: 1.5, channel, speaker, text: text.into() }
}

/// A finished call recorded on the current device: audio, transcript, ready.
fn make_local_call(id: &str, title: &str) {
    let dir = store::root().unwrap().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    wav(&dir.join("mic.wav"), 1.0);
    wav(&dir.join("system.wav"), 1.0);
    crate::audio::write_stereo_flac(&dir.join("mic.wav"), Some(&dir.join("system.wav")), &dir.join("audio.flac")).unwrap();
    let _ = std::fs::remove_file(dir.join("mic.wav"));
    let _ = std::fs::remove_file(dir.join("system.wav"));
    let call = Call {
        id: id.into(),
        title: title.into(),
        created_at: Local::now(),
        duration_secs: 1.0,
        status: Status::Ready,
        error: None,
        warning: None,
        devices: Some("MacBook Pro Microphone".into()),
        folder: None,
        pinned: false,
        speakers: BTreeMap::new(),
        video: None,
    };
    store::save(&call).unwrap();
    store::save_transcript(id, &[utterance(0, 0, "Hello there"), utterance(1, 0, "Hi, thanks for calling")]).unwrap();
}

/// What the iPhone app writes for a call it recorded.
fn phone_call(world: &World, id: &str, phone: &str, transcript: Option<&[Utterance]>, at: &str) {
    let dir = world.call_dir(id);
    std::fs::create_dir_all(&dir).unwrap();
    let w = world.base.path().join(format!("{id}.wav"));
    wav(&w, 2.0);
    assert!(std::process::Command::new("afconvert").args(["-f", "m4af", "-d", "aac"]).arg(&w).arg(dir.join("audio.m4a")).status().unwrap().success());
    let mut stamps = json!({
        "title": { "at": at, "by": phone },
        "folder": { "at": at, "by": phone },
        "pinned": { "at": at, "by": phone }
    });
    let mut transcript_ref = Value::Null;
    if let Some(u) = transcript {
        let bytes = serde_json::to_vec(u).unwrap();
        std::fs::write(dir.join(format!("transcript.{phone}.json")), &bytes).unwrap();
        transcript_ref = json!({ "by": phone, "sha256": sync_merge::sha256_hex(&bytes), "utterances": u.len() });
        stamps["transcript"] = json!({ "at": at, "by": phone });
    }
    let file = json!({
        "id": id, "origin": phone, "audioOwner": phone, "createdAt": "2026-11-20T09:00:00-05:00",
        "durationSecs": 2.0, "status": if transcript.is_some() { "ready" } else { "transcribing" },
        "hasAudio": true, "audioBytes": 1000, "hasVideo": false,
        "title": "Coffee with Lee", "folder": "Personal", "pinned": false, "speakers": {},
        "transcript": transcript_ref, "stamps": stamps,
    });
    std::fs::write(dir.join(format!("call.{phone}.json")), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn mtimes(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut out = Vec::new();
    for entry in walk(dir) {
        out.push((entry.clone(), std::fs::metadata(&entry).unwrap().modified().unwrap()));
    }
    out.sort();
    out
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

const MAC: &str = "mac-aaaaaa";
const MAC2: &str = "mac-bbbbbb";
const PHONE: &str = "iphone-cccccc";

#[test]
fn first_pass_publishes_everything_and_reruns_write_nothing() {
    let world = World::new();
    world.on(MAC);
    make_local_call("2026-11-20 10.00.00", "Acme pricing");
    store::add_folder("Business").unwrap();
    world.pass(MAC);

    let m = world.mirror();
    assert_eq!(read_json(&m.join("fono-sync.json"))["format"], 1);
    assert_eq!(read_json(&m.join("devices").join(format!("{MAC}.json")))["kind"], "mac");
    assert_eq!(read_json(&m.join("library").join(format!("folders.{MAC}.json")))["names"], json!(["Business"]));
    let dir = world.call_dir("2026-11-20 10.00.00");
    let shared = read_json(&dir.join(format!("call.{MAC}.json")));
    assert_eq!(shared["title"], "Acme pricing");
    assert_eq!(shared["origin"], MAC);
    assert_eq!(shared["audioOwner"], MAC);
    assert_eq!(shared["status"], "ready");
    assert!(shared["audioBytes"].as_u64().unwrap() > 1000);
    assert_eq!(shared["transcript"]["by"], MAC);
    assert!(shared["stamps"]["title"]["at"].is_string());
    let t: Vec<Utterance> = serde_json::from_slice(&std::fs::read(dir.join(format!("transcript.{MAC}.json"))).unwrap()).unwrap();
    assert_eq!(t.len(), 2);
    assert_eq!(sync_merge::sha256_hex(&std::fs::read(dir.join(format!("transcript.{MAC}.json"))).unwrap()), shared["transcript"]["sha256"].as_str().unwrap());
    assert!(dir.join("audio.m4a").metadata().unwrap().len() > 1000);
    let wave = read_json(&dir.join("waveform.json"));
    assert_eq!(wave[0].as_array().unwrap().len(), 600);
    assert_eq!(wave[1].as_array().unwrap().len(), 600);
    // Never the FLAC, never the local sidecar.
    assert!(!dir.join("audio.flac").exists() && !dir.join("sync.json").exists());

    // Idle passes change nothing in the mirror (device file aside, which is rate limited).
    let before = mtimes(&m);
    std::thread::sleep(Duration::from_millis(20));
    world.pass(MAC);
    world.pass(MAC);
    assert_eq!(mtimes(&m), before);
}

#[test]
fn a_second_device_adopts_and_edits_merge_both_ways() {
    let world = World::new();
    let id = "2026-11-20 11.00.00";
    world.on(MAC);
    make_local_call(id, "Weekly sync");
    world.pass(MAC);

    // The other device takes the call in, audio and transcript included.
    let out = world.pass(MAC2);
    assert!(out.changed);
    let adopted = store::load(id).unwrap();
    assert_eq!(adopted.title, "Weekly sync");
    assert_eq!(adopted.status, Status::Ready);
    assert_eq!(adopted.devices.as_deref(), Some("Recorded on another device"));
    assert_eq!(store::transcript(id).len(), 2);
    assert!(store::audio_path(id).unwrap().exists());
    // It never publishes audio it does not own.
    let audio_before = std::fs::metadata(world.call_dir(id).join("audio.m4a")).unwrap().modified().unwrap();

    // Edits on both sides, different fields, then a speaker named on one side.
    std::thread::sleep(Duration::from_millis(20));
    store::update(id, |c| {
        c.title = "Weekly sync with Dana".into();
        c.pinned = true;
    })
    .unwrap();
    world.pass(MAC2);

    world.on(MAC);
    std::thread::sleep(Duration::from_millis(20));
    store::update(id, |c| {
        c.speakers.insert("1:0".into(), "Dana".into());
        c.folder = Some("Business".into());
    })
    .unwrap();
    world.pass(MAC);
    let mac_view = store::load(id).unwrap();
    assert_eq!(mac_view.title, "Weekly sync with Dana");
    assert!(mac_view.pinned);
    assert_eq!(mac_view.speakers.get("1:0").map(String::as_str), Some("Dana"));
    assert_eq!(mac_view.folder.as_deref(), Some("Business"));

    world.pass(MAC2);
    let other_view = store::load(id).unwrap();
    assert_eq!(other_view.title, "Weekly sync with Dana");
    assert_eq!(other_view.speakers.get("1:0").map(String::as_str), Some("Dana"));
    assert_eq!(other_view.folder.as_deref(), Some("Business"));
    assert_eq!(std::fs::metadata(world.call_dir(id).join("audio.m4a")).unwrap().modified().unwrap(), audio_before);

    // A speaker removed later (merge_speakers drops the name) stays removed everywhere.
    std::thread::sleep(Duration::from_millis(20));
    store::update(id, |c| {
        c.speakers.remove("1:0");
    })
    .unwrap();
    world.pass(MAC2);
    world.pass(MAC);
    assert!(store::load(id).unwrap().speakers.get("1:0").is_none());
    // And settles: further passes leave both sides as they are.
    let before = mtimes(&world.mirror().join("calls"));
    world.pass(MAC2);
    world.pass(MAC);
    assert_eq!(mtimes(&world.mirror().join("calls")), before);
}

#[test]
fn iphone_recordings_are_adopted_with_their_transcript() {
    let world = World::new();
    let id = "2026-11-20 09.00.00";
    world.on(MAC);
    phone_call(&world, id, PHONE, Some(&[utterance(1, 0, "Shall we start?"), utterance(1, 1, "Yes")]), "2026-11-20T14:05:00.000Z");
    let out = world.pass(MAC);
    assert!(out.changed);
    let call = store::load(id).unwrap();
    assert_eq!(call.title, "Coffee with Lee");
    assert_eq!(call.folder.as_deref(), Some("Personal"));
    assert_eq!(call.devices.as_deref(), Some("Recorded on iPhone"));
    assert_eq!(call.status, Status::Ready);
    let t = store::transcript(id);
    assert_eq!(t.len(), 2);
    assert!(t.iter().all(|u| u.channel == 1));
    // Everything is on the "them" channel; "you" is silent.
    let (you, them) = store::waveform(id, 40).unwrap();
    assert!(you.iter().all(|v| *v == 0.0));
    assert!(them.iter().any(|v| *v > 0.05));
    // The Mac publishes its view but leaves the phone's audio and transcript alone.
    let dir = world.call_dir(id);
    let mine = read_json(&dir.join(format!("call.{MAC}.json")));
    assert_eq!(mine["audioOwner"], PHONE);
    assert_eq!(mine["transcript"]["by"], PHONE);
    assert!(!dir.join(format!("transcript.{MAC}.json")).exists());
    assert!(!dir.join("waveform.json").exists());
    // Nothing to transcribe.
    assert!(out.transcribe.is_empty());
}

#[test]
fn an_untranscribed_iphone_call_waits_then_the_mac_takes_it_and_a_late_phone_transcript_wins() {
    let world = World::new();
    let id = "2026-11-20 08.00.00";
    world.on(MAC);
    phone_call(&world, id, PHONE, None, "2026-11-20T13:00:00.000Z");
    let out = world.pass(MAC);
    assert_eq!(store::load(id).unwrap().status, Status::Transcribing);
    assert!(out.transcribe.is_empty(), "the phone gets two minutes first");

    // Two minutes later the Mac offers to transcribe it, once.
    let phone_file = world.call_dir(id).join(format!("call.{PHONE}.json"));
    std::fs::File::options().write(true).open(&phone_file).unwrap().set_modified(SystemTime::now() - Duration::from_secs(300)).unwrap();
    assert_eq!(world.pass(MAC).transcribe, vec![id.to_string()]);
    assert!(world.pass(MAC).transcribe.is_empty());

    // The phone's transcript arrives after all: it is adopted and the call is ready.
    phone_call(&world, id, PHONE, Some(&[utterance(1, 0, "Late but here")]), "2026-11-20T13:10:00.000Z");
    world.pass(MAC);
    assert_eq!(store::load(id).unwrap().status, Status::Ready);
    assert_eq!(store::transcript(id)[0].text, "Late but here");
}

#[test]
fn a_transcript_stamp_without_its_file_waits_for_it() {
    let world = World::new();
    let id = "2026-11-20 07.00.00";
    world.on(MAC);
    make_local_call(id, "Standup");
    world.pass(MAC);
    let ours = read_json(&world.call_dir(id).join(format!("call.{MAC}.json")));

    // The phone published a newer transcript reference; its file has not been delivered.
    let new = vec![utterance(1, 0, "Edited on the phone")];
    let bytes = serde_json::to_vec(&new).unwrap();
    let mut phone = ours.clone();
    phone["transcript"] = json!({ "by": PHONE, "sha256": sync_merge::sha256_hex(&bytes), "utterances": 1 });
    phone["stamps"]["transcript"] = json!({ "at": "2099-01-01T00:00:00.000Z", "by": PHONE });
    std::fs::write(world.call_dir(id).join(format!("call.{PHONE}.json")), serde_json::to_vec(&phone).unwrap()).unwrap();
    world.pass(MAC);
    assert_eq!(store::transcript(id).len(), 2, "kept until the file arrives");
    assert_eq!(read_json(&world.call_dir(id).join(format!("call.{MAC}.json")))["transcript"]["by"], MAC);

    // Arrives: adopted, and the Mac drops its own transcript file.
    std::fs::write(world.call_dir(id).join(format!("transcript.{PHONE}.json")), &bytes).unwrap();
    world.pass(MAC);
    assert_eq!(store::transcript(id), new);
    assert!(!world.call_dir(id).join(format!("transcript.{MAC}.json")).exists());
    assert_eq!(read_json(&world.call_dir(id).join(format!("call.{MAC}.json")))["transcript"]["by"], PHONE);
    // Settled: the adopted transcript is not mistaken for a local edit.
    world.pass(MAC);
    assert_eq!(read_json(&world.call_dir(id).join(format!("call.{MAC}.json")))["transcript"]["by"], PHONE);
}

#[test]
fn deleting_on_one_device_trashes_on_the_other_and_restore_republishes() {
    let world = World::new();
    let id = "2026-11-20 12.00.00";
    world.on(MAC);
    make_local_call(id, "To delete");
    world.pass(MAC);
    world.pass(MAC2);
    assert!(store::load(id).is_ok());

    // Deleted on the second device.
    world.on(MAC2);
    store::trash(id).unwrap();
    let dir = world.call_dir(id);
    assert_eq!(read_json(&dir.join("deleted.json"))["by"], MAC2);
    assert!(!dir.join(format!("call.{MAC2}.json")).exists());
    assert!(dir.join("audio.m4a").exists(), "only the audio owner removes the audio");

    // The Mac that owns the audio trashes its copy and removes its files.
    let out = world.pass(MAC);
    assert!(out.changed);
    assert!(store::load(id).is_err());
    assert!(store::config_dir().join("Trash").join(id).join("call.json").exists());
    assert!(!dir.join(format!("call.{MAC}.json")).exists());
    assert!(!dir.join("audio.m4a").exists());
    assert!(!dir.join("waveform.json").exists());
    assert!(dir.join("deleted.json").exists());
    // Nothing comes back on later passes.
    world.pass(MAC2);
    world.pass(MAC);
    assert!(store::load(id).is_err());

    // The owner restores it from the Trash: published again, tombstone gone, audio back.
    std::fs::rename(store::config_dir().join("Trash").join(id), store::root().unwrap().join(id)).unwrap();
    world.pass(MAC);
    assert!(!dir.join("deleted.json").exists());
    assert!(dir.join(format!("call.{MAC}.json")).exists());
    assert!(dir.join("audio.m4a").exists());
    world.pass(MAC2);
    assert_eq!(store::load(id).unwrap().title, "To delete");
}

#[test]
fn files_icloud_has_not_delivered_are_never_read_as_deleted_or_adopted_early() {
    let world = World::new();
    world.on(MAC);
    // Only a placeholder for the phone's call file, and audio still a placeholder too.
    let id = "2026-11-20 06.00.00";
    let dir = world.call_dir(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!(".call.{PHONE}.json.icloud")), b"").unwrap();
    std::fs::write(dir.join(".audio.m4a.icloud"), b"").unwrap();
    let out = world.pass(MAC);
    assert!(!out.changed);
    assert!(store::load(id).is_err());
    assert!(dir.join(".audio.m4a.icloud").exists());

    // A pending tombstone holds a local call back without trashing it.
    let id2 = "2026-11-20 06.30.00";
    make_local_call(id2, "Keep me");
    world.pass(MAC);
    std::fs::write(world.call_dir(id2).join(".deleted.json.icloud"), b"").unwrap();
    world.pass(MAC);
    assert!(store::load(id2).is_ok());

    // Phone files arrive but its audio has not: still waiting.
    std::fs::remove_file(dir.join(format!(".call.{PHONE}.json.icloud"))).unwrap();
    phone_call(&world, id, PHONE, None, "2026-11-20T11:00:00.000Z");
    std::fs::remove_file(dir.join("audio.m4a")).unwrap();
    assert!(!world.pass(MAC).changed);
    assert!(store::load(id).is_err());
}

#[test]
fn folder_lists_follow_the_newest_device() {
    let world = World::new();
    world.on(MAC);
    store::add_folder("Business").unwrap();
    store::add_folder("Personal").unwrap();
    world.pass(MAC);
    world.pass(MAC2);
    assert_eq!(store::saved_folders(), vec!["Business", "Personal"]);

    // The second device reorders and adds one.
    std::thread::sleep(Duration::from_millis(20));
    store::replace_folders(&["Relvema".into(), "Personal".into(), "Business".into()]).unwrap();
    world.pass(MAC2);
    world.on(MAC);
    assert!(world.pass(MAC).changed);
    assert_eq!(store::saved_folders(), vec!["Relvema", "Personal", "Business"]);
    // Stable afterwards.
    assert!(!world.pass(MAC).changed);
    assert!(!world.pass(MAC2).changed);
}

#[test]
fn a_newer_format_stops_syncing() {
    let world = World::new();
    world.on(MAC);
    std::fs::write(world.mirror().join("fono-sync.json"), br#"{"format":2,"created":"2027-01-01T00:00:00.000Z","by":"iphone-cccccc"}"#).unwrap();
    make_local_call("2026-11-20 05.00.00", "Untouched");
    let err = pass(&|_| {}).unwrap_err();
    assert!(format!("{err:#}").contains("Update Fono"));
    assert!(!world.mirror().join("calls").join("2026-11-20 05.00.00").exists());
}

#[test]
fn calls_still_recording_are_not_published_and_new_ids_avoid_the_mirror() {
    let world = World::new();
    world.on(MAC);
    let call = store::new_call().unwrap();
    world.pass(MAC);
    assert!(!world.call_dir(&call.id).exists());

    // An id the iPhone already used is skipped when naming a new call.
    let taken = chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string();
    std::fs::create_dir_all(world.call_dir(&taken)).unwrap();
    let next = store::new_call().unwrap();
    assert_ne!(next.id, taken);
}

#[test]
fn sync_off_does_nothing() {
    let world = World::new();
    world.on(MAC);
    let mut s = store::load_settings(&store::config_dir());
    s.sync_enabled = false;
    store::save_settings(&store::config_dir(), &s).unwrap();
    make_local_call("2026-11-20 04.00.00", "Local only");
    pass(&|_| {}).unwrap();
    assert!(!world.mirror().join("calls").exists());
    assert_eq!(status().state, "off");
}

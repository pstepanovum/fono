//! Recording a call: the microphone (you) and the Mac's own sound (everyone
//! else) are captured as two separate tracks, each downmixed to mono and
//! resampled to 16 kHz, then joined into one stereo FLAC: left is you, right is them.
//!
//! The system sound comes from a global Core Audio tap (`systap.rs`), so it
//! does not depend on which device Meet or Zoom plays to. A monitor thread keeps
//! both captures alive for the whole call: when the output or input device
//! changes (headphones in or out), it rebuilds that capture and pads the gap
//! with silence so the two channels stay in step. It also raises an alarm when
//! other apps are playing sound but the system channel hears pure silence.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

use crate::systap::{self, SystemTap};

pub const TARGET_RATE: u32 = 16_000;

/// Seconds of pure silence on the system channel, while another app is playing sound, before the alarm.
const SILENCE_ALARM_SECS: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Mic,
    System,
}

/// Peak level of each track: one pair for the meters (read by the window) and one
/// for the monitor's silence check, so the two readers never steal from each other.
#[derive(Default)]
pub struct Levels {
    mic: AtomicU32,
    system: AtomicU32,
    mic_watch: AtomicU32,
    system_watch: AtomicU32,
    /// Frames the system tap has delivered, to check the real rate against the assumed one.
    system_frames: std::sync::atomic::AtomicU64,
}

fn raise(slot: &AtomicU32, peak: f32) {
    let mut current = slot.load(Ordering::Relaxed);
    while f32::from_bits(current) < peak {
        match slot.compare_exchange_weak(current, peak.to_bits(), Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(seen) => current = seen,
        }
    }
}

impl Levels {
    /// Reads and resets a meter.
    pub fn take(&self, track: Track) -> f32 {
        let slot = match track {
            Track::Mic => &self.mic,
            Track::System => &self.system,
        };
        f32::from_bits(slot.swap(0, Ordering::Relaxed))
    }
    pub fn bump(&self, track: Track, peak: f32) {
        match track {
            Track::Mic => {
                raise(&self.mic, peak);
                raise(&self.mic_watch, peak);
            }
            Track::System => {
                raise(&self.system, peak);
                raise(&self.system_watch, peak);
            }
        }
    }
    fn take_watch(&self) -> f32 {
        f32::from_bits(self.system_watch.swap(0, Ordering::Relaxed))
    }
    pub fn count_system(&self, frames: usize) {
        self.system_frames.fetch_add(frames as u64, Ordering::Relaxed);
    }
    fn system_frames(&self) -> u64 {
        self.system_frames.load(Ordering::Relaxed)
    }
    fn take_mic_watch(&self) -> f32 {
        f32::from_bits(self.mic_watch.swap(0, Ordering::Relaxed))
    }
}

/// What a writer thread receives.
pub enum Msg {
    Samples(Vec<f32>),
    /// The source changed and now delivers at this rate.
    Rate(u32),
    /// Pad with silence up to this many 16 kHz frames, to cover a gap.
    PadTo(u64),
}

/// State shared between the recording, its monitor thread, and the window.
#[derive(Default)]
pub struct Health {
    /// Other apps are playing sound but the system channel has heard nothing.
    pub system_silent: AtomicBool,
    /// The system capture could not be started (or restarted) at all.
    pub system_down: AtomicBool,
    /// The microphone has delivered nothing but digital silence (muted, lid closed, or the wrong device).
    pub mic_silent: AtomicBool,
    /// The microphone being recorded right now.
    pub mic_name: Mutex<String>,
    /// A switch asked for from the window mid-call: Some(name) pins a microphone, None follows the default.
    pub mic_request: Mutex<Option<Option<String>>>,
    /// Set when Fono moved to another microphone by itself because the chosen one was silent.
    pub mic_rescue: Mutex<Option<String>>,
    pub notes: Mutex<Vec<String>>,
    stop: AtomicBool,
}

impl Health {
    fn note(&self, text: impl Into<String>) {
        let mut notes = self.notes.lock().unwrap();
        let text = text.into();
        if !notes.contains(&text) {
            notes.push(text);
        }
    }
}

pub struct Recording {
    pub started: Instant,
    pub levels: Arc<Levels>,
    pub health: Arc<Health>,
    monitor: JoinHandle<Devices>,
    mic_writer: JoinHandle<Result<u64>>,
    system_writer: JoinHandle<Result<u64>>,
    mic_path: PathBuf,
    system_path: PathBuf,
}

#[derive(Default)]
struct Devices {
    mic: Vec<String>,
    system: Vec<String>,
}

pub struct Finished {
    pub duration_secs: f64,
    pub mic_secs: f64,
    pub system_secs: f64,
    pub wall_secs: f64,
    pub mic_device: String,
    pub system_device: Option<String>,
    pub notes: Vec<String>,
}

fn frames_since(started: Instant) -> u64 {
    (started.elapsed().as_secs_f64() * TARGET_RATE as f64) as u64
}

fn device_name(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown device".into())
}

fn device_key(device: &cpal::Device) -> String {
    device.id().map(|id| id.to_string()).unwrap_or_else(|_| device_name(device))
}

fn output_name() -> String {
    cpal::default_host().default_output_device().map(|d| device_name(&d)).unwrap_or_else(|| "Mac sound".into())
}

impl Recording {
    /// Starts both tracks. The microphone is required; the system sound is
    /// retried for the whole call if it cannot start, so a call is never lost.
    pub fn start(dir: &Path, microphone: Option<&str>) -> Result<Self> {
        let levels = Arc::new(Levels::default());
        let health = Arc::new(Health::default());
        let started = Instant::now();

        let mic_path = dir.join("mic.wav");
        let system_path = dir.join("system.wav");
        let (mic_tx, mic_rx) = mpsc::channel::<Msg>();
        let (sys_tx, sys_rx) = mpsc::channel::<Msg>();

        // The microphone opens here, so a missing or refused microphone fails Record at once.
        let pinned = microphone.and_then(find_microphone);
        if microphone.is_some() && pinned.is_none() {
            health.note(format!("{} was not connected, so the default microphone was used.", microphone.unwrap_or_default()));
        }
        let pinned_name = pinned.as_ref().map(device_name);
        let mic_device = match pinned {
            Some(device) => device,
            None => cpal::default_host().default_input_device().ok_or_else(|| anyhow!("No microphone found"))?,
        };
        let (mic_stream, mic_rate) = open_mic(&mic_device, mic_tx.clone(), levels.clone()).context("Could not open the microphone")?;

        let mic_writer = spawn_writer("mic", mic_rx, mic_rate, mic_path.clone())?;
        let system_writer = spawn_writer("system", sys_rx, 48_000, system_path.clone())?;

        let monitor = {
            let levels = levels.clone();
            let health = health.clone();
            std::thread::Builder::new()
                .name("fono-monitor".into())
                .spawn(move || monitor(started, mic_device, pinned_name, mic_stream, mic_tx, sys_tx, levels, health))?
        };

        Ok(Self { started, levels, health, monitor, mic_writer, system_writer, mic_path, system_path })
    }

    /// Stops both tracks and writes `audio.flac` (left: mic, right: system).
    pub fn finish(self, out: &Path) -> Result<Finished> {
        self.health.stop.store(true, Ordering::Relaxed);
        let devices = self.monitor.join().map_err(|_| anyhow!("The recorder stopped unexpectedly"))?;
        let mic_len = self.mic_writer.join().map_err(|_| anyhow!("The audio writer stopped unexpectedly"))??;
        let system_len = self.system_writer.join().map_err(|_| anyhow!("The audio writer stopped unexpectedly"))??;

        write_stereo_flac(&self.mic_path, Some(&self.system_path), out)?;
        let _ = std::fs::remove_file(&self.mic_path);
        let _ = std::fs::remove_file(&self.system_path);

        let notes = self.health.notes.lock().unwrap().clone();
        Ok(Finished {
            duration_secs: mic_len.max(system_len) as f64 / TARGET_RATE as f64,
            mic_secs: mic_len as f64 / TARGET_RATE as f64,
            system_secs: system_len as f64 / TARGET_RATE as f64,
            wall_secs: self.started.elapsed().as_secs_f64(),
            mic_device: devices.mic.join(" → "),
            system_device: (!devices.system.is_empty()).then(|| devices.system.join(" → ")),
            notes,
        })
    }
}

/// Keeps both captures running until Stop, rebuilding either one when its device changes.
#[allow(clippy::too_many_arguments)]
fn monitor(
    started: Instant,
    mic_device: cpal::Device,
    pinned: Option<String>,
    mic_stream: cpal::Stream,
    mic_tx: Sender<Msg>,
    sys_tx: Sender<Msg>,
    levels: Arc<Levels>,
    health: Arc<Health>,
) -> Devices {
    let host = cpal::default_host();
    let mut devices = Devices { mic: vec![device_name(&mic_device)], system: Vec::new() };
    let mut mic_key = device_key(&mic_device);
    *health.mic_name.lock().unwrap() = device_name(&mic_device);
    let mut pinned = pinned;
    let mut last_rescue: Option<Instant> = None;
    let mut mic_stream = Some(mic_stream);

    let mut tap: Option<SystemTap> = None;
    let mut silent_since: Option<Instant> = None;
    let mut rate_probe: Option<(Instant, u64, u32)> = None;
    let mut corrected_rate: Option<u32> = None;
    let mut mic_silent_since: Option<Instant> = None;
    let mut tick = 0u64;
    let mut first = true;

    let start_tap = |tap: &mut Option<SystemTap>, devices: &mut Devices| {
        *tap = None; // Destroy the old tap before building the next.
        let _ = sys_tx.send(Msg::PadTo(frames_since(started)));
        match SystemTap::start(sys_tx.clone(), levels.clone()) {
            Ok(t) => {
                let _ = sys_tx.send(Msg::Rate(t.sample_rate));
                let name = output_name();
                if devices.system.last() != Some(&name) {
                    devices.system.push(name);
                }
                health.system_down.store(false, Ordering::Relaxed);
                *tap = Some(t);
            }
            Err(e) => {
                health.system_down.store(true, Ordering::Relaxed);
                health.note(format!("System audio could not be recorded: {e:#}"));
            }
        }
    };

    while !health.stop.load(Ordering::Relaxed) {
        // System sound: (re)build when missing or when the output device it is clocked by has changed.
        let output_now = systap::default_output();
        let stale = tap.as_ref().map_or(true, |t| Some(t.clock_device) != output_now);
        if stale {
            if !first && tap.is_some() {
                health.note("The sound output changed during the call; recording followed it.");
            }
            start_tap(&mut tap, &mut devices);
        }

        // Microphone: a chosen one stays, unless it is unplugged; otherwise follow the default input
        // (AirPods connected mid-call). Listing devices is slow, so the chosen one is checked every 2 s.
        let requested = health.mic_request.lock().unwrap().take();
        let asked = requested.is_some();
        if let Some(choice) = requested {
            pinned = choice;
            health.mic_rescue.lock().unwrap().take();
        }
        let wanted = match &pinned {
            Some(name) if asked || tick % 5 == 0 => match find_microphone(name) {
                Some(device) => Some(device),
                None => host.default_input_device(),
            },
            Some(_) => None,
            None => host.default_input_device(),
        };
        if let Some(device) = wanted {
            let key = device_key(&device);
            if key != mic_key {
                mic_stream = None;
                let _ = mic_tx.send(Msg::PadTo(frames_since(started)));
                match open_mic(&device, mic_tx.clone(), levels.clone()) {
                    Ok((stream, rate)) => {
                        let _ = mic_tx.send(Msg::Rate(rate));
                        mic_stream = Some(stream);
                        mic_key = key;
                        let name = device_name(&device);
                        devices.mic.push(name.clone());
                        *health.mic_name.lock().unwrap() = name;
                        mic_silent_since = None;
                        health.mic_silent.store(false, Ordering::Relaxed);
                        if !asked {
                            health.note("The microphone changed during the call; recording followed it.");
                        }
                    }
                    Err(e) => health.note(format!("Switching microphones failed: {e:#}")),
                }
            }
        }

        // Rate check: count what the tap really delivers over ~3 s and correct the writer if the
        // device's reported rate is wrong (it must never squeeze or stretch the other side again).
        if let Some(t) = tap.as_ref() {
            let frames = levels.system_frames();
            match rate_probe {
                Some((since, start_frames, assumed)) if assumed == t.sample_rate || assumed == corrected_rate.unwrap_or(0) => {
                    let secs = since.elapsed().as_secs_f64();
                    if secs >= 3.0 {
                        let measured = (frames.saturating_sub(start_frames)) as f64 / secs;
                        let current = corrected_rate.unwrap_or(t.sample_rate) as f64;
                        if measured > 4_000.0 && (measured - current).abs() / current > 0.08 {
                            let fixed = nearest_rate(measured);
                            let _ = sys_tx.send(Msg::Rate(fixed));
                            corrected_rate = Some(fixed);
                            health.note(format!("Corrected the call audio rate to {fixed} Hz."));
                        }
                        rate_probe = Some((Instant::now(), frames, corrected_rate.unwrap_or(t.sample_rate)));
                    }
                }
                _ => {
                    corrected_rate = None;
                    rate_probe = Some((Instant::now(), frames, t.sample_rate));
                }
            }
        } else {
            rate_probe = None;
        }

        // The alarm: other apps are playing, yet not one sample above zero has arrived.
        let heard = levels.take_watch() > 0.0;
        if heard || !systap::others_playing() {
            silent_since = None;
            health.system_silent.store(false, Ordering::Relaxed);
        } else {
            let since = *silent_since.get_or_insert_with(Instant::now);
            if since.elapsed().as_secs_f64() >= SILENCE_ALARM_SECS {
                if !health.system_silent.swap(true, Ordering::Relaxed) {
                    health.note("For a while other apps were playing sound but Fono heard nothing from them.");
                }
                // A fresh tap sometimes recovers a stuck one.
                if since.elapsed().as_secs_f64() >= SILENCE_ALARM_SECS * 2.0 {
                    start_tap(&mut tap, &mut devices);
                    silent_since = Some(Instant::now() - Duration::from_secs_f64(SILENCE_ALARM_SECS));
                }
            }
        }

        // The microphone alarm: pure digital zero for a few seconds means it is muted, closed, or the wrong device.
        if levels.take_mic_watch() > 0.0 {
            mic_silent_since = None;
            health.mic_silent.store(false, Ordering::Relaxed);
        } else {
            let since = *mic_silent_since.get_or_insert_with(Instant::now);
            if since.elapsed().as_secs_f64() >= 4.0 {
                health.mic_silent.store(true, Ordering::Relaxed);
                // Rescue: find another real microphone that is hearing something, and move to it.
                let due = last_rescue.map_or(true, |t| t.elapsed() >= Duration::from_secs(15));
                if due {
                    last_rescue = Some(Instant::now());
                    let current = health.mic_name.lock().unwrap().clone();
                    if let Some(found) = find_live_microphone(&current) {
                        let name = device_name(&found);
                        health.note(format!("{current} was silent, so Fono switched to {name}."));
                        *health.mic_rescue.lock().unwrap() = Some(format!("{current} was silent. Switched to {name}."));
                        pinned = Some(name);
                        // The switch happens at the top of the next pass.
                        *health.mic_request.lock().unwrap() = Some(pinned.clone());
                    } else {
                        health.note("Your microphone recorded silence and no other microphone was hearing anything.");
                    }
                }
            }
        }

        first = false;
        tick += 1;
        std::thread::sleep(Duration::from_millis(400));
    }

    drop(mic_stream);
    drop(tap);
    // Both tracks end at the same moment.
    let end = frames_since(started);
    let _ = mic_tx.send(Msg::PadTo(end));
    let _ = sys_tx.send(Msg::PadTo(end));
    devices
}

/// The standard rate closest to a measured one.
fn nearest_rate(measured: f64) -> u32 {
    [8_000u32, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000]
        .into_iter()
        .min_by(|a, b| ((*a as f64) - measured).abs().total_cmp(&((*b as f64) - measured).abs()))
        .unwrap_or(48_000)
}

fn spawn_writer(name: &str, rx: Receiver<Msg>, rate: u32, path: PathBuf) -> Result<JoinHandle<Result<u64>>> {
    Ok(std::thread::Builder::new().name(format!("fono-{name}-writer")).spawn(move || write_track(rx, rate, &path))?)
}

fn open_mic(device: &cpal::Device, tx: Sender<Msg>, levels: Arc<Levels>) -> Result<(cpal::Stream, u32)> {
    let supported = device.default_input_config()?;
    let channels = supported.channels() as usize;
    let rate = supported.sample_rate();
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, channels, tx, levels)?,
        SampleFormat::I16 => build::<i16>(device, config, channels, tx, levels)?,
        SampleFormat::I32 => build::<i32>(device, config, channels, tx, levels)?,
        SampleFormat::U16 => build::<u16>(device, config, channels, tx, levels)?,
        other => return Err(anyhow!("Unsupported sample format {other:?}")),
    };
    stream.play()?;
    Ok((stream, rate))
}

fn build<T>(device: &cpal::Device, config: cpal::StreamConfig, channels: usize, tx: Sender<Msg>, levels: Arc<Levels>) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let stream = device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _| {
            let mut mono = Vec::with_capacity(data.len() / channels.max(1));
            let mut peak = 0f32;
            for frame in data.chunks(channels.max(1)) {
                let sum: f32 = frame.iter().map(|s| f32::from_sample(*s)).sum();
                let value = sum / frame.len() as f32;
                peak = peak.max(value.abs());
                mono.push(value);
            }
            levels.bump(Track::Mic, peak);
            let _ = tx.send(Msg::Samples(mono));
        },
        move |error| eprintln!("fono: microphone stream error: {error}"),
        None,
    )?;
    Ok(stream)
}

/// Resamples a track to 16 kHz mono and writes it as 16-bit WAV. Returns the frame count.
fn write_track(rx: Receiver<Msg>, rate: u32, path: &Path) -> Result<u64> {
    let spec = hound::WavSpec { channels: 1, sample_rate: TARGET_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec)?;
    let mut resampler = Resampler::new(rate, TARGET_RATE);
    let mut out = Vec::new();
    let mut frames = 0u64;
    for msg in rx {
        match msg {
            Msg::Samples(chunk) => {
                out.clear();
                resampler.process(&chunk, &mut out);
                for sample in &out {
                    writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
                }
                frames += out.len() as u64;
            }
            Msg::Rate(new) => resampler = Resampler::new(new, TARGET_RATE),
            Msg::PadTo(target) => {
                while frames < target {
                    writer.write_sample(0i16)?;
                    frames += 1;
                }
            }
        }
    }
    writer.finalize()?;
    Ok(frames)
}

/// Result of the audio check: a chime is played and both inputs are listened to.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub system_ok: bool,
    pub mic_ok: bool,
    pub system_peak: f32,
    pub mic_peak: f32,
    pub output: String,
    pub microphone: String,
    pub error: Option<String>,
}

/// Plays a short chime and checks that the system tap heard it and the microphone delivers sound.
pub fn check(microphone: Option<&str>) -> Check {
    let levels = Arc::new(Levels::default());
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut error = None;

    let tap = match SystemTap::start(tx.clone(), levels.clone()) {
        Ok(t) => Some(t),
        Err(e) => {
            error = Some(format!("{e:#}"));
            None
        }
    };
    let mic_device = microphone.and_then(find_microphone).or_else(|| cpal::default_host().default_input_device());
    let mic = mic_device.as_ref().and_then(|d| open_mic(d, tx.clone(), levels.clone()).ok());
    drop(tx);

    std::thread::sleep(Duration::from_millis(250));
    let chime = std::process::Command::new("afplay").args(["-v", "0.6", "/System/Library/Sounds/Glass.aiff"]).spawn();
    let deadline = Instant::now() + Duration::from_millis(1700);
    let (mut system_peak, mut mic_peak) = (0f32, 0f32);
    while Instant::now() < deadline {
        while rx.try_recv().is_ok() {}
        system_peak = system_peak.max(levels.take(Track::System));
        mic_peak = mic_peak.max(levels.take(Track::Mic));
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Ok(mut child) = chime {
        let _ = child.wait();
    }
    drop(mic);
    drop(tap);

    Check {
        system_ok: error.is_none() && system_peak > 0.002,
        mic_ok: mic_peak > 0.0,
        system_peak,
        mic_peak,
        output: output_name(),
        microphone: mic_device.map(|d| device_name(&d)).unwrap_or_else(|| "No microphone".into()),
        error,
    }
}

/// The loudest sample on each channel of a saved call (left: mic, right: system), from 0 to 1.
pub fn channel_peaks(flac: &Path) -> Result<(f32, f32)> {
    // Decoding is left to macOS so this also proves the file plays outside Fono.
    let wav = flac.with_extension("check.wav");
    let status = std::process::Command::new("afconvert").args(["-f", "WAVE", "-d", "LEI16"]).arg(flac).arg(&wav).status()?;
    if !status.success() {
        return Err(anyhow!("macOS could not decode the saved FLAC"));
    }
    let mut reader = hound::WavReader::open(&wav)?;
    let (mut left, mut right) = (0i32, 0i32);
    for (i, sample) in reader.samples::<i16>().enumerate() {
        let v = (sample? as i32).abs();
        if i % 2 == 0 {
            left = left.max(v);
        } else {
            right = right.max(v);
        }
    }
    let _ = std::fs::remove_file(wav);
    Ok((left as f32 / i16::MAX as f32, right as f32 / i16::MAX as f32))
}

/// A short-lived microphone stream for the level meter next to the picker. Only one runs, and
/// only while the picker is on screen, so the Mac's microphone light is not left on.
pub struct Preview {
    _stream: cpal::Stream,
    levels: Arc<Levels>,
    pub name: String,
    _drain: JoinHandle<()>,
}

impl Preview {
    pub fn start(microphone: Option<&str>) -> Result<Self> {
        let device = microphone.and_then(find_microphone).or_else(|| cpal::default_host().default_input_device()).ok_or_else(|| anyhow!("No microphone found"))?;
        let levels = Arc::new(Levels::default());
        let (tx, rx) = mpsc::channel::<Msg>();
        let (stream, _) = open_mic(&device, tx, levels.clone())?;
        // Nothing is kept; the samples only feed the meter.
        let drain = std::thread::spawn(move || for _ in rx {});
        Ok(Self { _stream: stream, levels, name: device_name(&device), _drain: drain })
    }

    pub fn level(&self) -> f32 {
        self.levels.take(Track::Mic)
    }
}

/// A microphone the user can choose. Fono's own capture devices and macOS's hidden aggregates are left out.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Microphone {
    pub name: String,
    pub is_default: bool,
}

fn is_choosable(name: &str) -> bool {
    !name.starts_with("Fono") && !name.starts_with("CADefaultDeviceAggregate") && !name.contains("Aggregate")
}

/// Software inputs (meeting apps' virtual devices, loopback drivers) and a phone's microphone are
/// never picked automatically: they are not the mic you speak into.
fn is_real_microphone(name: &str) -> bool {
    let lower = name.to_lowercase();
    is_choosable(name)
        && !["zoom", "teams", "realphones", "landr", "iphone", "blackhole", "loopback", "virtual", "soundflower", "krisp", "multi-output", "obs"]
            .iter()
            .any(|word| lower.contains(word))
}

/// Listens briefly to every real microphone except `current` and returns the first that hears anything.
fn find_live_microphone(current: &str) -> Option<cpal::Device> {
    let devices: Vec<cpal::Device> = cpal::default_host().input_devices().ok()?.collect();
    devices.into_iter().filter(|d| {
        let name = device_name(d);
        name != current && is_real_microphone(&name)
    }).find(|device| {
        let levels = Arc::new(Levels::default());
        let (tx, rx) = mpsc::channel::<Msg>();
        let Ok((stream, _)) = open_mic(device, tx, levels.clone()) else { return false };
        std::thread::sleep(Duration::from_millis(700));
        drop(stream);
        while rx.try_recv().is_ok() {}
        levels.take(Track::Mic) > 0.0
    })
}

pub fn microphones() -> Vec<Microphone> {
    let host = cpal::default_host();
    let default = host.default_input_device().map(|d| device_name(&d));
    let mut out: Vec<Microphone> = Vec::new();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            let name = device_name(&device);
            if is_choosable(&name) && !out.iter().any(|m| m.name == name) {
                out.push(Microphone { is_default: Some(&name) == default.as_ref(), name });
            }
        }
    }
    out
}

fn find_microphone(name: &str) -> Option<cpal::Device> {
    cpal::default_host().input_devices().ok()?.find(|d| device_name(d) == name)
}

/// Seconds where sound starts on the system channel (after at least 0.4 s of quiet), for timing checks.
pub fn onsets(flac: &Path) -> Result<Vec<f64>> {
    let mut reader = claxon::FlacReader::open(flac).map_err(|e| anyhow!("{e}"))?;
    let mut out = Vec::new();
    let (mut quiet, mut frame) = (u64::MAX / 2, 0u64);
    for (i, s) in reader.samples().enumerate() {
        if i % 2 == 0 {
            continue;
        }
        let loud = s.map_err(|e| anyhow!("{e}"))?.unsigned_abs() > 1500;
        if loud {
            if quiet >= (TARGET_RATE as u64 * 4 / 10) {
                out.push((frame as f64 / TARGET_RATE as f64 * 10.0).round() / 10.0);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
        frame += 1;
    }
    Ok(out)
}

/// Repairs a call whose "them" channel was squeezed by `factor` (AirPods in a call ran at 24 kHz
/// while Fono assumed 48 kHz). Runs of digital silence longer than a minute are the padding a
/// capture restart wrote to catch up with the clock, so each stretch of real audio after one is
/// re-anchored at its own start. The original file is kept as audio.original.flac.
pub fn repair_squeezed(dir: &Path, factor: f64) -> Result<(f64, usize)> {
    let flac = dir.join("audio.flac");
    let backup = dir.join("audio.original.flac");
    if !backup.exists() {
        std::fs::copy(&flac, &backup)?;
    }
    let mut reader = claxon::FlacReader::open(&backup).map_err(|e| anyhow!("{e}"))?;
    let (mut mic, mut them) = (Vec::new(), Vec::new());
    for (i, s) in reader.samples().enumerate() {
        let v = s.map_err(|e| anyhow!("{e}"))? as i16;
        if i % 2 == 0 { mic.push(v) } else { them.push(v) }
    }
    let total = mic.len().max(them.len());

    // Segments of written audio, split at zero runs over 60 s (restart padding).
    let pad = TARGET_RATE as usize * 60;
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut zeros) = (0usize, 0usize);
    let last = them.iter().rposition(|v| *v != 0).map(|i| i + 1).unwrap_or(0);
    for (i, v) in them[..last].iter().enumerate() {
        if *v == 0 {
            zeros += 1;
        } else {
            if zeros > pad {
                segments.push((start, i - zeros));
                start = i;
            }
            zeros = 0;
        }
    }
    segments.push((start, last));

    let mut fixed = vec![0i16; total];
    for &(from, to) in &segments {
        let out_len = ((to - from) as f64 * factor) as usize;
        for k in 0..out_len {
            let at = from + k;
            if at >= total {
                break;
            }
            let pos = from as f64 + k as f64 / factor;
            let i = pos.floor() as usize;
            let frac = (pos - i as f64) as f32;
            let a = them.get(i).copied().unwrap_or(0) as f32;
            let b = them.get(i + 1).copied().unwrap_or(0) as f32;
            fixed[at] = (a + (b - a) * frac) as i16;
        }
    }

    let spec = hound::WavSpec { channels: 1, sample_rate: TARGET_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let (mp, tp) = (dir.join("repair-mic.wav"), dir.join("repair-them.wav"));
    let mut w = hound::WavWriter::create(&mp, spec)?;
    for v in &mic { w.write_sample(*v)?; }
    w.finalize()?;
    let mut w = hound::WavWriter::create(&tp, spec)?;
    for v in &fixed { w.write_sample(*v)?; }
    w.finalize()?;
    write_stereo_flac(&mp, Some(&tp), &flac)?;
    let _ = std::fs::remove_file(&mp);
    let _ = std::fs::remove_file(&tp);
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "listen.m4a" || name.starts_with("waveform-") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok((total as f64 / TARGET_RATE as f64, segments.len()))
}

/// Streaming downsampler: a low-pass (two Butterworth biquads at 7 kHz) to keep
/// speech clean, then linear interpolation to the target rate.
pub struct Resampler {
    step: f64,
    next: f64,
    index: u64,
    previous: f32,
    filters: Option<[Biquad; 2]>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let filters = (from > to).then(|| [Biquad::low_pass(from as f32, 7_000.0), Biquad::low_pass(from as f32, 7_000.0)]);
        Self { step: from as f64 / to as f64, next: 0.0, index: 0, previous: 0.0, filters }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &raw in input {
            let x = match &mut self.filters {
                Some([a, b]) => b.run(a.run(raw)),
                None => raw,
            };
            let at = self.index as f64;
            while self.next <= at {
                let frac = (self.next - (at - 1.0)) as f32;
                out.push(self.previous + (x - self.previous) * frac);
                self.next += self.step;
            }
            self.previous = x;
            self.index += 1;
        }
    }
}

struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn low_pass(rate: f32, cutoff: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * cutoff / rate;
        let alpha = w.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let cos = w.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cos) / 2.0 / a0,
            b1: (1.0 - cos) / a0,
            b2: (1.0 - cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Reads the two mono tracks side by side for the FLAC encoder; the shorter one is padded with silence.
struct StereoSource {
    left: hound::WavIntoSamples<BufReader<File>, i16>,
    right: Option<hound::WavIntoSamples<BufReader<File>, i16>>,
    buffer: Vec<i32>,
}

impl flacenc::source::Source for StereoSource {
    fn channels(&self) -> usize {
        2
    }
    fn bits_per_sample(&self) -> usize {
        16
    }
    fn sample_rate(&self) -> usize {
        TARGET_RATE as usize
    }
    fn read_samples<F: flacenc::source::Fill>(&mut self, block_size: usize, dest: &mut F) -> Result<usize, flacenc::error::SourceError> {
        self.buffer.clear();
        let mut frames = 0;
        while frames < block_size {
            let left = self.left.next().and_then(|s| s.ok());
            let right = self.right.as_mut().and_then(|r| r.next()).and_then(|s| s.ok());
            if left.is_none() && right.is_none() {
                break;
            }
            self.buffer.push(left.unwrap_or(0) as i32);
            self.buffer.push(right.unwrap_or(0) as i32);
            frames += 1;
        }
        // Like flacenc's own sources, always fill, even with nothing, so the frame buffer never holds stale samples.
        dest.fill_interleaved(&self.buffer)?;
        Ok(frames)
    }
}

pub fn write_stereo_flac(mic: &Path, system: Option<&Path>, out: &Path) -> Result<()> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;

    let left = hound::WavReader::open(mic)?.into_samples::<i16>();
    let right = match system {
        Some(path) => Some(hound::WavReader::open(path)?.into_samples::<i16>()),
        None => None,
    };
    let source = StereoSource { left, right, buffer: Vec::with_capacity(8192) };
    let config = flacenc::config::Encoder::default().into_verified().map_err(|(_, e)| anyhow!("FLAC config: {e:?}"))?;
    let stream = flacenc::encode_with_fixed_block_size(&config, source, 4096).map_err(|e| anyhow!("FLAC encoding failed: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| anyhow!("FLAC write failed: {e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    fix_block_size(&mut bytes);
    std::fs::write(out, bytes)?;
    Ok(())
}

/// flacenc records the short last frame as the stream's minimum block size, which
/// marks a fixed-block stream as variable; Apple's decoder then refuses the file.
/// STREAMINFO follows "fLaC" and a 4-byte block header: min block size at 8..10, max at 10..12.
fn fix_block_size(bytes: &mut [u8]) {
    if bytes.len() > 12 && &bytes[..4] == b"fLaC" && bytes[4] & 0x7f == 0 {
        let max = [bytes[10], bytes[11]];
        bytes[8..10].copy_from_slice(&max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_duration() {
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        for _ in 0..100 {
            r.process(&vec![0.25; 480], &mut out);
        }
        assert!((out.len() as i64 - 16_000).abs() <= 1, "{}", out.len());
        assert!((out[out.len() - 1] - 0.25).abs() < 0.01);
    }

    #[test]
    fn resampler_handles_44100() {
        let mut r = Resampler::new(44_100, 16_000);
        let mut out = Vec::new();
        r.process(&vec![0.0; 44_100], &mut out);
        assert!((out.len() as i64 - 16_000).abs() <= 1, "{}", out.len());
    }

    #[test]
    fn writer_pads_gaps_and_follows_rate_changes() {
        let dir = std::env::temp_dir().join(format!("fono-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.wav");
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Samples(vec![0.1; 48_000])).unwrap(); // 1 s at 48 kHz
        tx.send(Msg::PadTo(32_000)).unwrap(); // a 1 s gap
        tx.send(Msg::Rate(44_100)).unwrap();
        tx.send(Msg::Samples(vec![0.1; 44_100])).unwrap(); // 1 s at 44.1 kHz
        drop(tx);
        let frames = write_track(rx, 48_000, &path).unwrap();
        assert!((frames as i64 - 48_000).abs() <= 2, "{frames}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stereo_flac_has_a_fixed_block_header() {
        let dir = std::env::temp_dir().join(format!("fono-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: TARGET_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        for (name, len) in [("a.wav", 16_000), ("b.wav", 8_000)] {
            let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
            for i in 0..len {
                w.write_sample(((i % 100) * 100) as i16).unwrap();
            }
            w.finalize().unwrap();
        }
        let out = dir.join("out.flac");
        write_stereo_flac(&dir.join("a.wav"), Some(&dir.join("b.wav")), &out).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[..4], b"fLaC");
        assert_eq!(bytes[8..10], bytes[10..12], "min block size must equal max");
        // When the reference decoder is installed, the file must pass its integrity test.
        if let Ok(result) = std::process::Command::new("flac").args(["-t", "-s"]).arg(&out).output() {
            assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
            assert!(result.stderr.is_empty(), "{}", String::from_utf8_lossy(&result.stderr));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

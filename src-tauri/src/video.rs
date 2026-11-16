//! Video beside the audio: one chosen window plus the webcam, recorded by the `fono-video`
//! helper (ScreenCaptureKit and AVFoundation, composed live into 1920x1080), then given the
//! call's own audio once the call stops. The audio recording never depends on any of this:
//! a video that fails leaves a warning on the call, nothing more.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::store::Settings;

/// The video before it has sound, in the call's folder; replaced by `video.mp4`.
pub const SILENT: &str = "video.silent.mp4";
pub const FINAL: &str = "video.mp4";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowChoice {
    pub bundle: String,
    pub app: String,
    pub title: String,
}

fn helper() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let bundled = exe.with_file_name("fono-video");
    if bundled.exists() {
        return Ok(bundled);
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/fono-video-aarch64-apple-darwin");
    if dev.exists() {
        return Ok(dev);
    }
    bail!("The video recorder is missing from Fono.app; reinstall Fono")
}

fn ffmpeg() -> Option<PathBuf> {
    ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].iter().map(PathBuf::from).find(|p| p.exists())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Windows, cameras and permission states, as the helper reports them.
pub fn sources() -> Result<serde_json::Value> {
    let out = Command::new(helper()?).arg("list").output().context("Could not run the video recorder")?;
    serde_json::from_slice(&out.stdout).map_err(|_| anyhow!("The video recorder gave no answer"))
}

fn record_args(settings: &Settings, window: &WindowChoice, out: &Path) -> Vec<String> {
    let mut args: Vec<String> = vec!["record".into(), "--bundle".into(), window.bundle.clone(), "--title".into(), window.title.clone()];
    // No camera id means the Mac's default camera; "none" means no bubble.
    if let Some(camera) = settings.video_camera.as_ref().filter(|c| !c.is_empty()) {
        args.extend(["--camera".into(), camera.clone()]);
    }
    args.extend([
        "--corner".into(),
        settings.video_corner.clone().unwrap_or_else(|| "br".into()),
        "--bubble".into(),
        settings.video_bubble.clone().unwrap_or_else(|| "m".into()),
        "--out".into(),
        out.to_string_lossy().into_owned(),
    ]);
    args
}

#[derive(Default)]
struct Events {
    started_ms: Option<i64>,
    warnings: Vec<String>,
    error: Option<String>,
}

pub struct Run {
    child: Child,
    stdin: Option<ChildStdin>,
    events: Arc<Mutex<Events>>,
    dir: PathBuf,
    /// The layout as it is now, changed from the live card.
    pub state: LiveVideo,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveVideo {
    pub window: String,
    pub camera_on: bool,
    /// The camera in use; None is the Mac's default.
    pub camera: Option<String>,
    pub corner: String,
    pub bubble: String,
    /// Set when the video stopped or never started; the audio goes on regardless.
    pub problem: Option<String>,
}

/// Starts recording without waiting for it: a permission prompt or a slow camera must not hold
/// up the audio. Problems surface when the call stops.
pub fn start(dir: &Path, settings: &Settings) -> Result<Run> {
    let window = settings.video_window.as_ref().ok_or_else(|| anyhow!("Choose the window to record in Settings › Video."))?;
    let mut child = Command::new(helper()?)
        .args(record_args(settings, window, &dir.join(SILENT)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start the video recorder")?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let events = Arc::new(Mutex::new(Events::default()));
    let sink = events.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            let message = v["message"].as_str().map(str::to_string);
            let mut e = sink.lock().unwrap();
            match v["event"].as_str() {
                Some("started") => e.started_ms = v["epochMs"].as_i64(),
                Some("warning") => e.warnings.extend(message),
                Some("error") => e.error = message,
                _ => {}
            }
        }
    });
    let camera = settings.video_camera.clone().filter(|c| !c.is_empty());
    let state = LiveVideo {
        window: format!("{}: {}", window.app, window.title),
        camera_on: camera.as_deref() != Some("none"),
        camera: camera.filter(|c| c != "none"),
        corner: settings.video_corner.clone().unwrap_or_else(|| "br".into()),
        bubble: settings.video_bubble.clone().unwrap_or_else(|| "m".into()),
        problem: None,
    };
    Ok(Run { child, stdin, events, dir: dir.to_path_buf(), state })
}

impl Run {
    /// The live state, with any error the helper has reported.
    pub fn live(&self) -> LiveVideo {
        let mut state = self.state.clone();
        state.problem = self.events.lock().unwrap().error.clone();
        state
    }

    /// Whether the helper is gone (failed to start, or the window vanished for good).
    pub fn ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Changes the layout while recording: camera on|off|<id>, corner br|bl|tr|tl, bubble s|m|l.
    pub fn control(&mut self, what: &str, value: &str) -> Result<()> {
        match what {
            "camera" => match value {
                "on" => self.state.camera_on = true,
                "off" => self.state.camera_on = false,
                id => {
                    self.state.camera_on = true;
                    self.state.camera = (!id.is_empty()).then(|| id.to_string());
                }
            },
            "corner" if ["br", "bl", "tr", "tl"].contains(&value) => self.state.corner = value.into(),
            "bubble" if ["s", "m", "l"].contains(&value) => self.state.bubble = value.into(),
            _ => bail!("Unknown video change"),
        }
        // An empty id means the default camera; the helper takes "on" for that.
        let value = if what == "camera" && value.is_empty() { "on" } else { value };
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow!("The video has already stopped"))?;
        writeln!(stdin, "{what} {value}").context("The video recorder is not running")?;
        stdin.flush()?;
        Ok(())
    }

    /// Tells the helper to stop now (it then finishes the file on its own).
    pub fn signal_stop(&mut self) {
        self.stdin.take();
    }

    /// Waits for the file, adds the call audio, and returns the video's name in the call folder,
    /// or why there is none. Warnings worth showing on the call come back either way.
    pub fn finish(mut self, audio: &Path, audio_started_ms: i64) -> (Option<String>, Vec<String>) {
        self.signal_stop();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                _ => {
                    let _ = self.child.kill();
                    let _ = self.child.wait();
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50)); // let the reader take the last lines
        let e = self.events.lock().unwrap();
        let mut notes: Vec<String> = e.warnings.clone();
        let silent = self.dir.join(SILENT);
        if let Some(error) = &e.error {
            notes.push(format!("No video: {error}"));
            return (None, notes);
        }
        if !silent.exists() {
            notes.push("No video: the recorder stopped without a file.".into());
            return (None, notes);
        }
        let offset = e.started_ms.map(|v| (v - audio_started_ms) as f64 / 1000.0).unwrap_or(0.0);
        match add_audio(&silent, audio, offset, &self.dir.join(FINAL)) {
            Ok(()) => {
                let _ = std::fs::remove_file(&silent);
            }
            Err(err) => {
                // Keep the picture even when the sound could not be joined.
                let _ = std::fs::rename(&silent, self.dir.join(FINAL));
                notes.push(format!("The video has no sound: {err:#}"));
            }
        }
        (Some(FINAL.into()), notes)
    }
}

/// Joins the call audio to the video without re-encoding the picture. `offset` is how many
/// seconds after the audio began the video began. You on the left channel and the other side
/// on the right become one mix in both ears, as a viewer expects.
fn add_audio(video: &Path, audio: &Path, offset: f64, out: &Path) -> Result<()> {
    let ffmpeg = ffmpeg().ok_or_else(|| anyhow!("ffmpeg is not installed (brew install ffmpeg)"))?;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-y", "-i"]).arg(video);
    if offset >= 0.0 {
        cmd.args(["-ss", &format!("{offset:.3}")]).arg("-i").arg(audio);
    } else {
        cmd.args(["-itsoffset", &format!("{:.3}", -offset)]).arg("-i").arg(audio);
    }
    let status = cmd
        .args([
            "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy",
            "-af", "pan=stereo|c0=c0+c1|c1=c0+c1,alimiter=limit=0.95",
            "-c:a", "aac", "-b:a", "160k", "-shortest", "-movflags", "+faststart",
        ])
        .arg(out)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .context("Could not run ffmpeg")?;
    if !status.status.success() {
        let _ = std::fs::remove_file(out);
        bail!("ffmpeg: {}", String::from_utf8_lossy(&status.stderr).lines().last().unwrap_or("failed"));
    }
    Ok(())
}

/// A five-second sample with the current settings, opened in QuickTime, so the owner sees the
/// layout before a call.
pub fn test(settings: &Settings) -> Result<()> {
    let window = settings.video_window.as_ref().ok_or_else(|| anyhow!("Choose a window first."))?;
    let dir = std::env::temp_dir().join("fono-video-test");
    std::fs::create_dir_all(&dir)?;
    let out = dir.join("Fono video test.mp4");
    let mut args = record_args(settings, window, &out);
    args.extend(["--seconds".into(), "5".into()]);
    let result = Command::new(helper()?).args(args).stdin(Stdio::piped()).output().context("Could not start the video recorder")?;
    for line in String::from_utf8_lossy(&result.stdout).lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            if v["event"] == "error" {
                bail!("{}", v["message"].as_str().unwrap_or("The test failed"));
            }
        }
    }
    if !out.exists() {
        bail!("The test made no video");
    }
    Command::new("open").arg(&out).status()?;
    Ok(())
}

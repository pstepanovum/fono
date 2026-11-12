//! Recording a call: the microphone (you) and the Mac's own sound output (everyone
//! else) are captured as two separate tracks, each downmixed to mono and resampled
//! to 16 kHz, then joined into one stereo FLAC: left is you, right is them.
//!
//! The system sound comes from a Core Audio process tap on the default output
//! device (macOS 14.2 and later, through cpal's loopback support), so no virtual
//! audio driver or OBS scene is needed. macOS asks once for "System Audio
//! Recording" permission.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

pub const TARGET_RATE: u32 = 16_000;

/// Peak level of each track since it was last read, as f32 bits, for the meters.
#[derive(Default)]
pub struct Levels {
    pub mic: AtomicU32,
    pub system: AtomicU32,
}

impl Levels {
    fn slot(&self, track: Track) -> &AtomicU32 {
        match track {
            Track::Mic => &self.mic,
            Track::System => &self.system,
        }
    }
    /// Reads and resets a meter.
    pub fn take(&self, track: Track) -> f32 {
        f32::from_bits(self.slot(track).swap(0, Ordering::Relaxed))
    }
    fn bump(&self, track: Track, peak: f32) {
        let slot = self.slot(track);
        let mut current = slot.load(Ordering::Relaxed);
        while f32::from_bits(current) < peak {
            match slot.compare_exchange_weak(current, peak.to_bits(), Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(seen) => current = seen,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Mic,
    System,
}

/// One running capture: the stream feeding a writer thread.
struct Capture {
    _stream: cpal::Stream,
    writer: JoinHandle<Result<u64>>,
    path: PathBuf,
    device: String,
}

pub struct Recording {
    mic: Capture,
    system: Option<Capture>,
    pub system_error: Option<String>,
    pub started: Instant,
    pub levels: Arc<Levels>,
}

pub struct Finished {
    pub duration_secs: f64,
    pub mic_device: String,
    pub system_device: Option<String>,
}

impl Recording {
    /// Starts both tracks. The microphone is required; the system sound is
    /// best effort, so a call is never lost because the tap was refused.
    pub fn start(dir: &Path) -> Result<Self> {
        let host = cpal::default_host();
        let levels = Arc::new(Levels::default());

        let mic_device = host.default_input_device().ok_or_else(|| anyhow!("No microphone found"))?;
        let mic = capture(&mic_device, Track::Mic, &dir.join("mic.wav"), levels.clone())
            .context("Could not open the microphone")?;

        let (system, system_error) = match host.default_output_device() {
            Some(output) => match capture(&output, Track::System, &dir.join("system.wav"), levels.clone()) {
                Ok(capture) => (Some(capture), None),
                Err(error) => (None, Some(format!("System audio was not recorded: {error:#}"))),
            },
            None => (None, Some("No output device to record system audio from".into())),
        };

        Ok(Self { mic, system, system_error, started: Instant::now(), levels })
    }

    /// Stops both tracks and writes `audio.flac` (left: mic, right: system).
    pub fn finish(self, out: &Path) -> Result<Finished> {
        let Recording { mic, system, .. } = self;
        let mic_device = mic.device.clone();
        let system_device = system.as_ref().map(|s| s.device.clone());
        let mic_path = mic.path.clone();
        let system_path = system.as_ref().map(|s| s.path.clone());

        let mic_len = stop(mic)?;
        let system_len = match system {
            Some(capture) => stop(capture)?,
            None => 0,
        };

        let frames = mic_len.max(system_len);
        write_stereo_flac(&mic_path, system_path.as_deref(), out)?;
        let _ = std::fs::remove_file(&mic_path);
        if let Some(path) = system_path {
            let _ = std::fs::remove_file(path);
        }
        Ok(Finished { duration_secs: frames as f64 / TARGET_RATE as f64, mic_device, system_device })
    }
}

fn stop(capture: Capture) -> Result<u64> {
    let Capture { _stream, writer, .. } = capture;
    // Dropping the stream drops its callback and with it the sender, which ends the writer.
    drop(_stream);
    writer.join().map_err(|_| anyhow!("The audio writer stopped unexpectedly"))?
}

fn device_name(device: &cpal::Device) -> String {
    device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown device".into())
}

fn capture(device: &cpal::Device, track: Track, path: &Path, levels: Arc<Levels>) -> Result<Capture> {
    let supported = if device.supports_input() { device.default_input_config()? } else { device.default_output_config()? };
    let channels = supported.channels() as usize;
    let rate = supported.sample_rate();
    let config = supported.config();

    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let writer_path = path.to_path_buf();
    let writer = std::thread::Builder::new()
        .name(format!("fono-{track:?}-writer"))
        .spawn(move || write_track(rx, rate, &writer_path))?;

    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, channels, track, tx, levels)?,
        SampleFormat::I16 => build::<i16>(device, config, channels, track, tx, levels)?,
        SampleFormat::I32 => build::<i32>(device, config, channels, track, tx, levels)?,
        SampleFormat::U16 => build::<u16>(device, config, channels, track, tx, levels)?,
        other => return Err(anyhow!("Unsupported sample format {other:?}")),
    };
    stream.play()?;
    Ok(Capture { _stream: stream, writer, path: path.to_path_buf(), device: device_name(device) })
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    track: Track,
    tx: Sender<Vec<f32>>,
    levels: Arc<Levels>,
) -> Result<cpal::Stream>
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
            levels.bump(track, peak);
            let _ = tx.send(mono);
        },
        move |error| eprintln!("fono: {track:?} stream error: {error}"),
        None,
    )?;
    Ok(stream)
}

/// Resamples a track to 16 kHz mono and writes it as 16-bit WAV. Returns the frame count.
fn write_track(rx: Receiver<Vec<f32>>, rate: u32, path: &Path) -> Result<u64> {
    let spec = hound::WavSpec { channels: 1, sample_rate: TARGET_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec)?;
    let mut resampler = Resampler::new(rate, TARGET_RATE);
    let mut out = Vec::new();
    let mut frames = 0u64;
    for chunk in rx {
        out.clear();
        resampler.process(&chunk, &mut out);
        for sample in &out {
            writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
        }
        frames += out.len() as u64;
    }
    writer.finalize()?;
    Ok(frames)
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
        if frames > 0 {
            dest.fill_interleaved(&self.buffer)?;
        }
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
    std::fs::write(out, sink.as_slice())?;
    Ok(())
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
        // One second in, one second out (±1 sample).
        assert!((out.len() as i64 - 16_000).abs() <= 1, "{}", out.len());
        // A steady level passes the low-pass unchanged once it settles.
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
    fn stereo_flac_pads_the_shorter_track() {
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}

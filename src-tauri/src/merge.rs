//! Joining calls into one: a call that dropped and was picked up again, or one
//! meeting recorded in two parts. The audio is laid end to end, the transcripts
//! follow with their times moved along, and nothing is transcribed again.
//!
//! The merged call takes the earliest call's id, date and place in the list.
//! The originals go to the Trash, so a merge can be undone from Finder.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::deepgram::Utterance;
use crate::store::{self, Call, Status};

/// Merges `ids` (two or more, any order) into one call and returns it.
pub fn merge(ids: &[String], title: Option<&str>) -> Result<Call> {
    let mut unique: Vec<&String> = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    if unique.len() < 2 {
        return Err(anyhow!("Choose at least two calls to merge"));
    }
    let mut calls = Vec::new();
    for id in unique {
        let call = store::load(id)?;
        if call.status != Status::Ready {
            return Err(anyhow!("\"{}\" is not transcribed yet, so it cannot be merged", call.title));
        }
        if call.video.is_some() {
            return Err(anyhow!("\"{}\" has a video, and calls with video cannot be merged yet", call.title));
        }
        if !store::audio_path(&call.id)?.exists() {
            return Err(anyhow!("\"{}\" has no saved audio", call.title));
        }
        calls.push(call);
    }
    calls.sort_by(|a, b| a.created_at.cmp(&b.created_at));

    let first = calls[0].clone();
    let staging = store::root()?.join(format!(".merging-{}", first.id));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    std::fs::create_dir_all(&staging)?;
    let built = build(&calls, &staging);
    let (offsets, total_secs) = match built {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };

    let parts: Vec<(&Call, Vec<Utterance>, f64)> = calls.iter().zip(offsets).map(|(c, o)| (c, store::transcript(&c.id), o)).collect();
    let (utterances, speakers) = join_transcripts(&parts);
    std::fs::write(staging.join("transcript.json"), serde_json::to_vec_pretty(&utterances)?)?;

    let warnings: Vec<String> = calls.iter().filter_map(|c| c.warning.clone()).filter(|w| !w.trim().is_empty()).collect();
    let merged = Call {
        id: first.id.clone(),
        title: title.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| first.title.clone()),
        created_at: first.created_at,
        duration_secs: total_secs,
        status: Status::Ready,
        error: None,
        warning: if warnings.is_empty() { None } else { Some(warnings.join(" ")) },
        devices: first.devices.clone(),
        folder: calls.iter().find_map(|c| c.folder.clone()),
        pinned: calls.iter().any(|c| c.pinned),
        speakers,
        video: None,
    };

    // The originals go to the Trash first, so the merged call can take the first one's folder name.
    for call in &calls {
        store::trash(&call.id).with_context(|| format!("Merged, but could not move \"{}\" to the Trash", call.title))?;
    }
    std::fs::rename(&staging, store::folder(&merged.id)?)?;
    store::save(&merged)?;
    Ok(merged)
}

/// Writes the joined stereo FLAC into `dir` and returns where each call starts, plus the total length, in seconds.
fn build(calls: &[Call], dir: &Path) -> Result<(Vec<f64>, f64)> {
    let mut rate = None;
    let spec = |rate| hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let (mic_path, system_path) = (dir.join("mic.partial.wav"), dir.join("system.partial.wav"));
    let mut writers: Option<(hound::WavWriter<_>, hound::WavWriter<_>)> = None;
    let mut offsets = Vec::new();
    let mut frames: u64 = 0;
    for call in calls {
        let path = store::audio_path(&call.id)?;
        let mut reader = claxon::FlacReader::open(&path).map_err(|e| anyhow!("Could not read the audio of \"{}\": {e}", call.title))?;
        let info = reader.streaminfo();
        if info.bits_per_sample != 16 || info.channels == 0 || info.channels > 2 {
            return Err(anyhow!("\"{}\" has audio in a format Fono cannot merge", call.title));
        }
        match rate {
            None => rate = Some(info.sample_rate),
            Some(r) if r != info.sample_rate => return Err(anyhow!("\"{}\" was saved at a different sample rate", call.title)),
            _ => {}
        }
        let r = info.sample_rate;
        if writers.is_none() {
            writers = Some((hound::WavWriter::create(&mic_path, spec(r))?, hound::WavWriter::create(&system_path, spec(r))?));
        }
        let (mic, system) = writers.as_mut().unwrap();
        offsets.push(frames as f64 / r as f64);
        let channels = info.channels as usize;
        let mut slot = 0;
        for sample in reader.samples() {
            let v = sample.map_err(|e| anyhow!("Could not read the audio of \"{}\": {e}", call.title))? as i16;
            if slot == 0 {
                mic.write_sample(v)?;
                if channels == 1 {
                    system.write_sample(0i16)?;
                    frames += 1;
                }
            } else {
                system.write_sample(v)?;
                frames += 1;
            }
            slot = (slot + 1) % channels;
        }
    }
    let (mic, system) = writers.ok_or_else(|| anyhow!("Nothing to merge"))?;
    mic.finalize()?;
    system.finalize()?;
    let result = crate::audio::write_stereo_flac(&mic_path, Some(&system_path), &dir.join("audio.flac"));
    let _ = std::fs::remove_file(&mic_path);
    let _ = std::fs::remove_file(&system_path);
    result?;
    Ok((offsets, frames as f64 / rate.unwrap_or(16_000) as f64))
}

/// Joins transcripts, each moved to where its call starts. You (channel 0, speaker 0) stay one speaker.
/// Everyone else is numbered on from the calls before, since "Speaker 1" in one recording is not the
/// same person as "Speaker 1" in the next; a speaker given the same name in two calls becomes one.
pub fn join_transcripts(parts: &[(&Call, Vec<Utterance>, f64)]) -> (Vec<Utterance>, BTreeMap<String, String>) {
    let mut out: Vec<Utterance> = Vec::new();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut next: BTreeMap<u32, u32> = BTreeMap::new();
    for (index, (call, utterances, offset)) in parts.iter().enumerate() {
        let mut map: BTreeMap<(u32, u32), (u32, u32)> = BTreeMap::new();
        for u in utterances {
            let from = (u.channel, u.speaker);
            let to = *map.entry(from).or_insert_with(|| {
                let key = format!("{}:{}", u.channel, u.speaker);
                let name = call.speakers.get(&key).filter(|n| !n.trim().is_empty());
                let target = if index == 0 || from == (0, 0) {
                    from
                } else if let Some(existing) = name.and_then(|n| {
                    names.iter().find(|(k, v)| v.eq_ignore_ascii_case(n) && k.starts_with(&format!("{}:", u.channel))).map(|(k, _)| k.clone())
                }) {
                    let mut p = existing.split(':').map(|p| p.parse::<u32>().unwrap_or(0));
                    (p.next().unwrap_or(0), p.next().unwrap_or(0))
                } else {
                    let n = next.entry(u.channel).or_insert(if u.channel == 0 { 1 } else { 0 });
                    let target = (u.channel, *n);
                    *n += 1;
                    target
                };
                if let Some(name) = name {
                    names.entry(format!("{}:{}", target.0, target.1)).or_insert_with(|| name.clone());
                }
                target
            });
            let n = next.entry(to.0).or_insert(0);
            *n = (*n).max(to.1 + 1);
            out.push(Utterance { start: u.start + offset, end: u.end + offset, channel: to.0, speaker: to.1, text: u.text.clone() });
        }
        // Names on speakers who never spoke in this call's transcript are left behind.
        if index == 0 {
            for (key, name) in &call.speakers {
                names.entry(key.clone()).or_insert_with(|| name.clone());
            }
        }
    }
    (out, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Local;

    fn call(id: &str, speakers: &[(&str, &str)]) -> Call {
        Call {
            id: id.into(),
            title: id.into(),
            created_at: Local::now(),
            duration_secs: 0.0,
            status: Status::Ready,
            error: None,
            warning: None,
            devices: None,
            folder: None,
            pinned: false,
            speakers: speakers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            video: None,
        }
    }

    fn u(start: f64, channel: u32, speaker: u32) -> Utterance {
        Utterance { start, end: start + 1.0, channel, speaker, text: format!("{channel}:{speaker}") }
    }

    #[test]
    fn later_speakers_get_new_numbers_and_you_stay_one() {
        let a = call("a", &[("1:0", "Ana")]);
        let b = call("b", &[("1:1", "Ana")]);
        let parts = vec![(&a, vec![u(0.0, 0, 0), u(2.0, 1, 0), u(3.0, 1, 1)], 0.0), (&b, vec![u(0.0, 0, 0), u(1.0, 1, 0), u(2.0, 1, 1)], 100.0)];
        let (out, names) = join_transcripts(&parts);
        let keys: Vec<(u32, u32, f64)> = out.iter().map(|u| (u.channel, u.speaker, u.start)).collect();
        // b's 1:0 is someone new (1:2); b's 1:1 is named Ana, who is a's 1:0.
        assert_eq!(keys, vec![(0, 0, 0.0), (1, 0, 2.0), (1, 1, 3.0), (0, 0, 100.0), (1, 2, 101.0), (1, 0, 102.0)]);
        assert_eq!(names.get("1:0").map(String::as_str), Some("Ana"));
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn audio_is_laid_end_to_end() {
        let root = store::root().unwrap();
        let ids = [format!("test-merge-a-{}", std::process::id()), format!("test-merge-b-{}", std::process::id())];
        for (i, id) in ids.iter().enumerate() {
            let dir = root.join(id);
            std::fs::create_dir_all(&dir).unwrap();
            let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            for name in ["l.wav", "r.wav"] {
                let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
                for s in 0..16_000 * (i + 1) {
                    w.write_sample(((s % 50) * 200) as i16).unwrap();
                }
                w.finalize().unwrap();
            }
            crate::audio::write_stereo_flac(&dir.join("l.wav"), Some(&dir.join("r.wav")), &dir.join("audio.flac")).unwrap();
        }
        let calls: Vec<Call> = ids.iter().map(|id| call(id, &[])).collect();
        let staging = root.join(format!(".merging-test-{}", std::process::id()));
        std::fs::create_dir_all(&staging).unwrap();
        let (offsets, total) = build(&calls, &staging).unwrap();
        let reader = claxon::FlacReader::open(staging.join("audio.flac")).unwrap();
        let samples = reader.streaminfo().samples.unwrap();
        for id in &ids {
            std::fs::remove_dir_all(root.join(id)).unwrap();
        }
        std::fs::remove_dir_all(&staging).unwrap();
        assert_eq!(offsets, vec![0.0, 1.0]);
        assert!((total - 3.0).abs() < 0.001, "{total}");
        assert_eq!(samples, 48_000);
    }
}

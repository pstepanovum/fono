//! Turning a call into readable text, shared by search and the MCP server.
//! Mirrors src/transcript.ts, which does the same for the window.

use crate::deepgram::Utterance;
use crate::store::Call;

/// "channel:speaker": channel 0 is your microphone, channel 1 is everyone on the call.
pub fn speaker_key(u: &Utterance) -> String {
    format!("{}:{}", u.channel, u.speaker)
}

pub fn speaker_name(call: &Call, key: &str, me: &str) -> String {
    if let Some(name) = call.speakers.get(key) {
        return name.clone();
    }
    let me = if me.trim().is_empty() { "Me" } else { me };
    let mut parts = key.split(':').map(|p| p.parse::<u32>().unwrap_or(0));
    let (channel, speaker) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    match (channel, speaker) {
        (0, 0) => me.to_string(),
        (0, n) => format!("{me} (room {})", n + 1),
        (_, n) => format!("Speaker {}", n + 1),
    }
}

/// Speakers in order of first appearance, as (key, name).
pub fn speakers(call: &Call, utterances: &[Utterance], me: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for u in utterances {
        let key = speaker_key(u);
        if !out.iter().any(|(k, _)| *k == key) {
            let name = speaker_name(call, &key, me);
            out.push((key, name));
        }
    }
    out
}

pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{r:02}")
    } else {
        format!("{m:02}:{r:02}")
    }
}

pub fn duration(secs: f64) -> String {
    if secs <= 0.0 {
        return String::new();
    }
    let m = (secs / 60.0).round() as u64;
    match m {
        0 => format!("{} sec", secs.round() as u64),
        1..=59 => format!("{m} min"),
        _ => format!("{} h {} min", m / 60, m % 60),
    }
}

pub fn when(call: &Call) -> String {
    call.created_at.format("%b %-d, %Y, %-I:%M %p").to_string()
}

/// Consecutive lines from one speaker joined into one turn: (key, start, text).
pub fn turns(utterances: &[Utterance]) -> Vec<(String, f64, String)> {
    let mut out: Vec<(String, f64, String)> = Vec::new();
    for u in utterances {
        let key = speaker_key(u);
        match out.last_mut() {
            Some((k, _, text)) if *k == key => {
                text.push(' ');
                text.push_str(&u.text);
            }
            _ => out.push((key, u.start, u.text.clone())),
        }
    }
    out
}

/// The same text the Copy button puts on the clipboard.
pub fn transcript_text(call: &Call, utterances: &[Utterance], me: &str) -> String {
    let mut head = vec![call.title.clone()];
    let line = [when(call), duration(call.duration_secs)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    head.push(line);
    let body = turns(utterances)
        .into_iter()
        .map(|(key, start, text)| format!("[{}] {}: {}", clock(start), speaker_name(call, &key, me), text))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("{}\n\n{}\n", head.join("\n"), body)
}

/// A short piece of `text` around the first match of `needle` (lowercase), with ellipses.
pub fn snippet(text: &str, needle: &str, radius: usize) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower.find(needle)?;
    // Work in chars so a cut never lands inside a multi-byte letter.
    let chars: Vec<char> = text.chars().collect();
    let start_char = lower[..at].chars().count();
    let from = start_char.saturating_sub(radius);
    let to = (start_char + needle.chars().count() + radius).min(chars.len());
    let mut piece: String = chars[from..to].iter().collect();
    piece = piece.trim().to_string();
    if from > 0 {
        piece = format!("…{piece}");
    }
    if to < chars.len() {
        piece.push('…');
    }
    Some(piece)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn call() -> Call {
        Call {
            id: "x".into(),
            title: "Acme".into(),
            created_at: chrono::Local::now(),
            duration_secs: 125.0,
            status: crate::store::Status::Ready,
            error: None,
            warning: None,
            devices: None,
            folder: None,
            pinned: false,
            speakers: BTreeMap::from([("1:0".to_string(), "John".to_string())]),
            video: None,
        }
    }

    fn u(start: f64, channel: u32, speaker: u32, text: &str) -> Utterance {
        Utterance { start, end: start + 1.0, channel, speaker, text: text.into() }
    }

    #[test]
    fn names_and_turns() {
        let c = call();
        let lines = [u(0.0, 0, 0, "Hi."), u(1.0, 1, 0, "Hello."), u(2.0, 1, 0, "How are you?"), u(65.0, 1, 1, "Fine.")];
        let text = transcript_text(&c, &lines, "Pavel");
        assert!(text.contains("[00:00] Pavel: Hi."));
        assert!(text.contains("[00:01] John: Hello. How are you?"));
        assert!(text.contains("[01:05] Speaker 2: Fine."));
        assert!(text.contains("2 min"));
    }

    #[test]
    fn snippet_cuts_on_characters() {
        assert_eq!(snippet("Цена пилота: сто долларов в месяц", "сто", 6).unwrap(), "…лота: сто долла…");
        assert_eq!(snippet("short", "short", 10).unwrap(), "short");
        assert!(snippet("abc", "zz", 3).is_none());
    }
}

//! Deepgram's pre-recorded API: one upload after the call, Nova-3, each channel
//! transcribed on its own (left: you, right: them) and the voices inside each
//! channel told apart.

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

const LISTEN: &str = "https://api.deepgram.com/v1/listen";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Utterance {
    pub start: f64,
    pub end: f64,
    pub channel: u32,
    pub speaker: u32,
    pub text: String,
}

#[derive(Deserialize)]
struct Response {
    results: Results,
}

#[derive(Deserialize)]
struct Results {
    #[serde(default)]
    utterances: Vec<RawUtterance>,
}

#[derive(Deserialize)]
struct RawUtterance {
    start: f64,
    end: f64,
    #[serde(default)]
    channel: u32,
    #[serde(default)]
    speaker: Option<u32>,
    transcript: String,
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().timeout(Duration::from_secs(30 * 60)).build()?)
}

/// Checks a key by listing the projects it can see.
pub async fn verify_key(key: &str) -> Result<()> {
    let response = client()?.get("https://api.deepgram.com/v1/projects").header("Authorization", format!("Token {key}")).send().await?;
    match response.status().as_u16() {
        200 => Ok(()),
        401 | 403 => Err(anyhow!("Deepgram did not accept this key")),
        code => Err(anyhow!("Deepgram answered {code}")),
    }
}

pub async fn transcribe(key: &str, audio: Vec<u8>, language: &str) -> Result<Vec<Utterance>> {
    let language = if language.is_empty() { "en" } else { language };
    let query = [
        ("model", "nova-3"),
        ("language", language),
        ("smart_format", "true"),
        ("punctuate", "true"),
        ("diarize", "true"),
        ("multichannel", "true"),
        ("utterances", "true"),
        ("utt_split", "1.1"),
    ];
    let response = client()?
        .post(LISTEN)
        .query(&query)
        .header("Authorization", format!("Token {key}"))
        .header("Content-Type", "audio/flac")
        .body(audio)
        .send()
        .await?;
    let status = response.status();
    let body = response.text().await?;
    if !status.is_success() {
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("err_msg").or_else(|| v.get("message")).and_then(|m| m.as_str()).map(str::to_string))
            .unwrap_or(body);
        return Err(anyhow!("Deepgram {}: {}", status.as_u16(), message));
    }
    parse(&body)
}

pub fn parse(body: &str) -> Result<Vec<Utterance>> {
    let response: Response = serde_json::from_str(body)?;
    let mut utterances: Vec<Utterance> = response
        .results
        .utterances
        .into_iter()
        .filter(|u| !u.transcript.trim().is_empty())
        .map(|u| Utterance { start: u.start, end: u.end, channel: u.channel, speaker: u.speaker.unwrap_or(0), text: u.transcript.trim().to_string() })
        .collect();
    utterances.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(drop_echo(utterances))
}

/// On laptop speakers the microphone also hears the other side, so their words
/// come back twice: once on their channel, once on yours. A line on your channel
/// that overlaps one of theirs in time and mostly repeats its words is that echo.
pub fn drop_echo(utterances: Vec<Utterance>) -> Vec<Utterance> {
    let theirs: Vec<&Utterance> = utterances.iter().filter(|u| u.channel == 1).collect();
    let keep: Vec<bool> = utterances
        .iter()
        .map(|u| {
            if u.channel != 0 {
                return true;
            }
            let words = word_set(&u.text);
            if words.is_empty() {
                return true;
            }
            !theirs.iter().any(|t| {
                let overlaps = t.start < u.end + 1.5 && u.start < t.end + 1.5;
                if !overlaps {
                    return false;
                }
                let other = word_set(&t.text);
                let shared = words.iter().filter(|w| other.contains(*w)).count();
                shared as f64 / words.len() as f64 >= 0.6
            })
        })
        .collect();
    utterances.into_iter().zip(keep).filter_map(|(u, k)| k.then_some(u)).collect()
}

fn word_set(text: &str) -> std::collections::HashSet<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// Everything on your microphone channel is you, unless others share your room.
pub fn mic_is_one_person(utterances: &mut [Utterance]) {
    for u in utterances.iter_mut().filter(|u| u.channel == 0) {
        u.speaker = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multichannel_utterances_in_time_order() {
        let body = r#"{"results":{"channels":[],"utterances":[
            {"start":4.0,"end":6.0,"channel":1,"speaker":0,"transcript":"Sounds good to me.","confidence":0.9},
            {"start":0.5,"end":3.0,"channel":0,"speaker":0,"transcript":"Thanks for jumping on.","confidence":0.9},
            {"start":7.0,"end":8.0,"channel":1,"speaker":1,"transcript":"  ","confidence":0.9}
        ]}}"#;
        let u = parse(body).unwrap();
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].channel, 0);
        assert_eq!(u[1].text, "Sounds good to me.");
    }

    #[test]
    fn drops_their_words_heard_by_your_mic() {
        let u = |start, channel, text: &str| Utterance { start, end: start + 3.0, channel, speaker: 0, text: text.into() };
        let kept = drop_echo(vec![
            u(1.0, 1, "We looked at the numbers yesterday"),
            u(1.2, 0, "we looked at the numbers yesterday"),
            u(5.0, 0, "Great, what did you think?"),
        ]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].text, "Great, what did you think?");
    }
}

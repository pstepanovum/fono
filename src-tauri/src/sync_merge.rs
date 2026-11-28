//! The merge rule for syncing calls between devices (docs/SYNC.md, "The merge rule"), kept pure so
//! the iPhone's Swift copy can be checked against the same fixtures (`sync-fixtures/merge/`).
//!
//! Every editable value travels with a stamp: when it was set and by which device. Across the local
//! copy and every device's `call.<device>.json`, the newest stamp wins; equal times are settled by
//! comparing the device ids as strings, so every device reaches the same answer.

use std::collections::BTreeMap;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// When a value was set, and by which device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    #[serde(serialize_with = "ser_time", deserialize_with = "de_time")]
    pub at: DateTime<Utc>,
    pub by: String,
}

impl Stamp {
    /// Times are kept to the millisecond, which is what the files carry.
    pub fn new(at: DateTime<Utc>, by: &str) -> Self {
        let millis = at.timestamp_millis();
        Self { at: DateTime::from_timestamp_millis(millis).unwrap_or(at), by: by.to_string() }
    }

    /// True when this stamp beats `other`: a later time, or the same time and a greater device id.
    pub fn beats(&self, other: &Stamp) -> bool {
        (self.at, self.by.as_str()) > (other.at, other.by.as_str())
    }
}

pub fn format_time(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn ser_time<S: Serializer>(at: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format_time(at))
}

fn de_time<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
    let text = String::deserialize(d)?;
    DateTime::parse_from_rfc3339(&text).map(|t| t.with_timezone(&Utc)).map_err(serde::de::Error::custom)
}

/// One stamped value. `value` is JSON so one rule covers titles, folders, pins, speaker names
/// (null once removed) and the transcript reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub value: Value,
    pub stamp: Stamp,
}

/// Field name to stamped value: "title", "folder", "pinned", "speakers.<key>", "transcript".
pub type Fields = BTreeMap<String, Field>;

/// The newest value of every field across the local copy and all remote copies.
pub fn merge(local: &Fields, remotes: &[Fields]) -> Fields {
    let mut out = local.clone();
    for remote in remotes {
        for (key, field) in remote {
            match out.get(key) {
                Some(current) if !field.stamp.beats(&current.stamp) => {}
                _ => {
                    out.insert(key.clone(), field.clone());
                }
            }
        }
    }
    out
}

/// A short, stable fingerprint of a JSON value (object keys are sorted by serde_json's map).
pub fn hash_value(value: &Value) -> String {
    sha256_hex(serde_json::to_string(value).unwrap_or_default().as_bytes())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The fingerprint a field is compared by when spotting local edits: the transcript by its
/// sha256 alone (who produced it does not change what it says), everything else by its value.
pub fn field_hash(key: &str, value: &Value) -> String {
    if key == "transcript" {
        return value.get("sha256").and_then(Value::as_str).unwrap_or("").to_string();
    }
    hash_value(value)
}

/// Turns the device's current values into stamped fields. A value whose fingerprint still matches
/// what was last published keeps its old stamp; anything new or changed gets `fresh`. A speaker name
/// that was published and is now gone becomes null with a fresh stamp, so an older copy elsewhere
/// cannot bring it back.
pub fn detect(current: &BTreeMap<String, Value>, published: &BTreeMap<String, String>, stamps: &BTreeMap<String, Stamp>, fresh: &Stamp) -> Fields {
    let mut out = Fields::new();
    for (key, value) in current {
        let hash = field_hash(key, value);
        let stamp = match (published.get(key), stamps.get(key)) {
            (Some(old), Some(stamp)) if *old == hash => stamp.clone(),
            _ => fresh.clone(),
        };
        out.insert(key.clone(), Field { value: value.clone(), stamp });
    }
    for key in published.keys().filter(|k| k.starts_with("speakers.") && !current.contains_key(*k)) {
        let already_null = published.get(key).is_some_and(|h| *h == hash_value(&Value::Null));
        let stamp = match stamps.get(key) {
            Some(stamp) if already_null => stamp.clone(),
            _ => fresh.clone(),
        };
        out.insert(key.clone(), Field { value: Value::Null, stamp });
    }
    out
}

/// What to do about the winning transcript: keep ours, take another device's file, or wait for
/// iCloud to deliver it (its stamp can arrive before the file does).
#[derive(Debug, PartialEq, Eq)]
pub enum TranscriptStep {
    Keep,
    Adopt,
    Wait,
}

/// `winner` is the merged "transcript" value; `local_sha` what this device holds; `remote_sha`
/// the sha256 of the winner's `transcript.<by>.json` if it has arrived and could be read.
pub fn transcript_step(winner: &Value, local_sha: Option<&str>, remote_sha: Option<&str>) -> TranscriptStep {
    let Some(want) = winner.get("sha256").and_then(Value::as_str) else { return TranscriptStep::Keep };
    if local_sha == Some(want) {
        return TranscriptStep::Keep;
    }
    if remote_sha == Some(want) {
        TranscriptStep::Adopt
    } else {
        TranscriptStep::Wait
    }
}

/// An ordered folder list as one stamped value (`library/folders.<device>.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FolderList {
    pub names: Vec<String>,
    pub stamp: Stamp,
}

/// The newest folder list wins as a whole.
pub fn merge_folders(local: &FolderList, remotes: &[FolderList]) -> FolderList {
    let mut best = local.clone();
    for remote in remotes {
        if remote.stamp.beats(&best.stamp) {
            best = remote.clone();
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn st(secs: i64, by: &str) -> Stamp {
        Stamp::new(DateTime::from_timestamp(1_800_000_000 + secs, 0).unwrap(), by)
    }

    fn f(value: Value, secs: i64, by: &str) -> Field {
        Field { value, stamp: st(secs, by) }
    }

    fn fields(items: &[(&str, Field)]) -> Fields {
        items.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn concurrent_edits_to_different_fields_both_survive() {
        let base = fields(&[("title", f(json!("Call"), 0, "mac-aaaaaa")), ("pinned", f(json!(false), 0, "mac-aaaaaa"))]);
        let mut mac = base.clone();
        mac.insert("title".into(), f(json!("Acme pricing"), 10, "mac-aaaaaa"));
        let mut phone = base.clone();
        phone.insert("pinned".into(), f(json!(true), 12, "iphone-bbbbbb"));
        let merged = merge(&mac, &[phone.clone()]);
        assert_eq!(merged["title"].value, json!("Acme pricing"));
        assert_eq!(merged["pinned"].value, json!(true));
        // Order does not matter.
        assert_eq!(merge(&phone, &[mac]), merged);
    }

    #[test]
    fn same_field_newest_wins_and_ties_go_to_the_greater_device() {
        let mac = fields(&[("title", f(json!("From Mac"), 10, "mac-aaaaaa"))]);
        let phone = fields(&[("title", f(json!("From phone"), 11, "iphone-bbbbbb"))]);
        assert_eq!(merge(&mac, &[phone])["title"].value, json!("From phone"));

        let mac = fields(&[("title", f(json!("From Mac"), 10, "mac-aaaaaa"))]);
        let phone = fields(&[("title", f(json!("From phone"), 10, "iphone-bbbbbb"))]);
        // "mac-…" > "iphone-…" as strings.
        assert_eq!(merge(&mac, &[phone.clone()])["title"].value, json!("From Mac"));
        assert_eq!(merge(&phone, &[mac])["title"].value, json!("From Mac"));
    }

    #[test]
    fn speaker_removed_on_one_side_renamed_on_the_other() {
        // The Mac merged Speaker 1 away at t=20; the phone named it at t=15: the removal is newer.
        let mac = fields(&[("speakers.1:0", f(Value::Null, 20, "mac-aaaaaa"))]);
        let phone = fields(&[("speakers.1:0", f(json!("Dana"), 15, "iphone-bbbbbb"))]);
        assert_eq!(merge(&mac, &[phone])["speakers.1:0"].value, Value::Null);
        // Named after the removal: the name comes back.
        let mac = fields(&[("speakers.1:0", f(Value::Null, 20, "mac-aaaaaa"))]);
        let phone = fields(&[("speakers.1:0", f(json!("Dana"), 25, "iphone-bbbbbb"))]);
        assert_eq!(merge(&mac, &[phone])["speakers.1:0"].value, json!("Dana"));
    }

    #[test]
    fn an_older_device_file_arriving_late_changes_nothing() {
        let local = fields(&[("title", f(json!("Newest"), 30, "mac-aaaaaa")), ("folder", f(json!("Business"), 30, "mac-aaaaaa"))]);
        let late = fields(&[("title", f(json!("Stale"), 5, "iphone-bbbbbb")), ("folder", f(Value::Null, 5, "iphone-bbbbbb"))]);
        assert_eq!(merge(&local, &[late]), local);
    }

    #[test]
    fn a_transcript_stamp_before_its_file_waits() {
        let winner = json!({ "by": "iphone-bbbbbb", "sha256": "abc", "utterances": 3 });
        assert_eq!(transcript_step(&winner, Some("old"), None), TranscriptStep::Wait);
        assert_eq!(transcript_step(&winner, Some("old"), Some("older")), TranscriptStep::Wait);
        assert_eq!(transcript_step(&winner, Some("old"), Some("abc")), TranscriptStep::Adopt);
        assert_eq!(transcript_step(&winner, Some("abc"), None), TranscriptStep::Keep);
        assert_eq!(transcript_step(&Value::Null, Some("x"), None), TranscriptStep::Keep);
    }

    #[test]
    fn detect_stamps_only_what_changed() {
        let old = st(0, "mac-aaaaaa");
        let fresh = st(100, "mac-aaaaaa");
        let mut current = BTreeMap::new();
        current.insert("title".to_string(), json!("Renamed"));
        current.insert("pinned".to_string(), json!(false));
        current.insert("transcript".to_string(), json!({ "by": "mac-aaaaaa", "sha256": "s1", "utterances": 2 }));
        let mut published = BTreeMap::new();
        published.insert("title".to_string(), hash_value(&json!("Call")));
        published.insert("pinned".to_string(), hash_value(&json!(false)));
        published.insert("transcript".to_string(), "s1".to_string());
        published.insert("speakers.1:0".to_string(), hash_value(&json!("Dana")));
        let stamps: BTreeMap<String, Stamp> = ["title", "pinned", "transcript", "speakers.1:0"].iter().map(|k| (k.to_string(), old.clone())).collect();
        let out = detect(&current, &published, &stamps, &fresh);
        assert_eq!(out["title"].stamp, fresh);
        assert_eq!(out["pinned"].stamp, old);
        assert_eq!(out["transcript"].stamp, old);
        assert_eq!(out["speakers.1:0"], Field { value: Value::Null, stamp: fresh.clone() });

        // Once the removal is published, the null keeps its stamp.
        let mut published2 = published.clone();
        published2.insert("speakers.1:0".into(), hash_value(&Value::Null));
        let mut stamps2 = stamps.clone();
        stamps2.insert("speakers.1:0".into(), st(50, "mac-aaaaaa"));
        let again = detect(&current, &published2, &stamps2, &st(200, "mac-aaaaaa"));
        assert_eq!(again["speakers.1:0"].stamp, st(50, "mac-aaaaaa"));
    }

    #[test]
    fn newest_folder_list_wins_whole() {
        let local = FolderList { names: vec!["A".into(), "B".into()], stamp: st(10, "mac-aaaaaa") };
        let phone = FolderList { names: vec!["B".into(), "A".into(), "C".into()], stamp: st(20, "iphone-bbbbbb") };
        assert_eq!(merge_folders(&local, &[phone.clone()]), phone);
        let stale = FolderList { names: vec![], stamp: st(1, "iphone-bbbbbb") };
        assert_eq!(merge_folders(&local, &[stale]), local);
    }

    #[test]
    fn stamps_round_trip_with_milliseconds() {
        let s = Stamp::new(DateTime::parse_from_rfc3339("2026-11-16T16:30:02.114567Z").unwrap().with_timezone(&Utc), "mac-aaaaaa");
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(text, r#"{"at":"2026-11-16T16:30:02.114Z","by":"mac-aaaaaa"}"#);
        assert_eq!(serde_json::from_str::<Stamp>(&text).unwrap(), s);
    }

    /// The shared fixtures in sync-fixtures/merge/: the iPhone's tests read the same files.
    #[test]
    fn shared_fixtures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sync-fixtures/merge");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            if entry.path().extension().is_none_or(|e| e != "json") {
                continue;
            }
            let case: Value = serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap();
            let local: Fields = serde_json::from_value(case["local"].clone()).unwrap();
            let remotes: Vec<Fields> = serde_json::from_value(case["remotes"].clone()).unwrap();
            let expected: Fields = serde_json::from_value(case["expected"].clone()).unwrap();
            assert_eq!(merge(&local, &remotes), expected, "{}", entry.path().display());
            seen += 1;
        }
        assert!(seen >= 5, "expected the fixture cases, found {seen}");
    }
}

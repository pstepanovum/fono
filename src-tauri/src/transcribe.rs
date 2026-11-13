//! Sending a call to Deepgram and storing the transcript: one path for the window, the command
//! line, and MCP, so all three behave the same.

use anyhow::{anyhow, Result};

use crate::deepgram::{self, Utterance};
use crate::store::{self, Status};

/// Transcribes a call. `changed` is called whenever the call's status moves, so the window can
/// refresh. The call ends Ready with its transcript, or Failed with the reason.
pub fn run(call_id: &str, changed: impl Fn()) -> Result<Vec<Utterance>> {
    let Some(key) = store::api_key() else {
        store::update(call_id, |c| {
            c.status = Status::Failed;
            c.error = Some("Add your Deepgram key in Settings, then press Transcribe.".into());
        })?;
        changed();
        return Err(anyhow!("No Deepgram key. Add it in Fono's Settings."));
    };
    store::update(call_id, |c| {
        c.status = Status::Transcribing;
        c.error = None;
    })?;
    changed();

    let settings = store::load_settings(&store::config_dir());
    let result = store::audio_path(call_id)
        .and_then(|path| Ok(std::fs::read(path)?))
        .and_then(|bytes| tauri::async_runtime::block_on(deepgram::transcribe(&key, bytes, &settings.language)))
        .map(|mut utterances| {
            if !settings.room_speakers {
                deepgram::mic_is_one_person(&mut utterances);
            }
            utterances
        })
        .and_then(|utterances| {
            store::save_transcript(call_id, &utterances)?;
            Ok(utterances)
        });
    match &result {
        Ok(_) => {
            store::update(call_id, |c| c.status = Status::Ready)?;
        }
        Err(e) => {
            store::update(call_id, |c| {
                c.status = Status::Failed;
                c.error = Some(format!("{e:#}"));
            })?;
        }
    }
    changed();
    result
}

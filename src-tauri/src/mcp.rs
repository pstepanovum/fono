//! A local MCP server over stdio, so an agent can read recorded calls directly
//! instead of having transcripts pasted in. Started as `Fono --mcp` by the
//! agent; it opens no window and reads the same folders the app writes.
//!
//! The server reads and renames calls, merges them, and can import an audio or
//! video file and transcribe it. It cannot record or delete (a merge moves the
//! originals to the Trash, where they can be restored), and sends nothing
//! anywhere except the audio itself to Deepgram for transcription, as the app does.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::{format, store};

const INSTRUCTIONS: &str = "Fono holds the owner's recorded calls, transcribed with speakers. \
Use search_calls to find a call by topic, person, or words said; list_calls for the most recent ones; \
get_transcript for the full text (pass \"latest\" for the newest call). Speaker 0 on the microphone is the owner; \
others start as Speaker 1, 2, and so on until renamed. When the transcript makes it clear who a speaker is, \
offer to name them with rename_speaker. To transcribe a recording made elsewhere (an mp3, m4a, wav, \
mp4 or mov on this Mac, e.g. audio you extracted), call import_audio with its absolute path: it becomes a call \
in Fono and the transcript comes back with speakers; everyone in an imported file starts as Speaker 1, 2, \
so ask the owner who is who if it is not clear. When one meeting was recorded as two or more calls, \
merge_calls joins them into one (audio end to end, transcripts kept, nothing transcribed again). These are private conversations: summarise or quote them for the owner, \
and do not paste them anywhere else unless asked.";

fn tools() -> Value {
    json!([
        {
            "name": "list_calls",
            "description": "The most recent recorded calls, newest first: id, title, date, length, status, and who spoke.",
            "inputSchema": { "type": "object", "properties": {
                "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "How many calls (default 20)." },
                "folder": { "type": "string", "description": "Only calls in this folder." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "search_calls",
            "description": "Find calls by words in the title, a speaker's name, or anything said. Every word of the query must appear. Returns matching calls with a snippet.",
            "inputSchema": { "type": "object", "required": ["query"], "properties": {
                "query": { "type": "string", "description": "Words to look for, e.g. \"pricing Acme\"." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Most results to return (default 20)." },
                "folder": { "type": "string", "description": "Only calls in this folder." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "get_transcript",
            "description": "The full transcript of one call, one line per turn as [mm:ss] Speaker: text, with a header and the speaker list.",
            "inputSchema": { "type": "object", "required": ["id"], "properties": {
                "id": { "type": "string", "description": "A call id from list_calls or search_calls, or \"latest\"." }
            }},
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "rename_speaker",
            "description": "Give a speaker in one call a real name, e.g. Speaker 1 becomes John. Shows in the app and in later transcripts.",
            "inputSchema": { "type": "object", "required": ["id", "speaker", "name"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." },
                "speaker": { "type": "string", "description": "The speaker as the transcript shows them now, e.g. \"Speaker 1\"." },
                "name": { "type": "string", "description": "The new name. Empty restores the default." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "list_folders",
            "description": "The folders calls are filed in (e.g. Relvema, Business, Personal), with how many calls each holds.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "set_call_folder",
            "description": "File a call in a folder; the folder is created if it does not exist. An empty folder takes the call out of any folder.",
            "inputSchema": { "type": "object", "required": ["id", "folder"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." },
                "folder": { "type": "string", "description": "Folder name, e.g. \"Business\"; empty to unfile." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "pin_call",
            "description": "Pin a call to the top of the list, or unpin it.",
            "inputSchema": { "type": "object", "required": ["id"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." },
                "pinned": { "type": "boolean", "description": "true to pin (default), false to unpin." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "import_audio",
            "description": "Bring an audio or video file on this Mac (mp3, m4a, wav, aiff, flac, ogg, opus, mp4, mov, mkv, webm) into Fono and transcribe it with speakers. Returns the call id and the transcript. Takes about as long as Deepgram needs, usually under a minute.",
            "inputSchema": { "type": "object", "required": ["path"], "properties": {
                "path": { "type": "string", "description": "Absolute path to the file (~ is allowed)." },
                "title": { "type": "string", "description": "A title for the call; defaults to the file name." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true }
        },
        {
            "name": "transcribe_call",
            "description": "Transcribe a call again, e.g. one that failed or after changing the language in Fono. Returns the new transcript.",
            "inputSchema": { "type": "object", "required": ["id"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true }
        },
        {
            "name": "merge_speakers",
            "description": "Fold one speaker into another in a call, when the transcript split one person in two (e.g. \"Pavel (room 2)\" is really Pavel). Their lines take the other speaker's name.",
            "inputSchema": { "type": "object", "required": ["id", "speaker", "into"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." },
                "speaker": { "type": "string", "description": "The speaker to fold in, as the transcript shows them now." },
                "into": { "type": "string", "description": "The speaker they really are, as the transcript shows them now." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        },
        {
            "name": "merge_calls",
            "description": "Join two or more calls into one, e.g. a meeting recorded in parts. The audio is laid end to end in date order and the transcripts follow with their times moved along; nothing is transcribed again. The merged call keeps the earliest call's id and date. The originals move to the Trash. Other people are numbered on from the earlier calls (Speaker 1 in the second part becomes e.g. Speaker 6), so ask the owner who is who, then use merge_speakers and rename_speaker.",
            "inputSchema": { "type": "object", "required": ["ids"], "properties": {
                "ids": { "type": "array", "minItems": 2, "items": { "type": "string" }, "description": "The call ids to join, in any order." },
                "title": { "type": "string", "description": "A title for the merged call; defaults to the earliest call's." }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false }
        },
        {
            "name": "sync_status",
            "description": "Whether calls sync with the iPhone through iCloud Drive, and how far along it is: up to date, copying, or waiting for iCloud, when it last synced, and the other devices seen.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "rename_call",
            "description": "Change a call's title, e.g. to the company or topic it was about.",
            "inputSchema": { "type": "object", "required": ["id", "title"], "properties": {
                "id": { "type": "string", "description": "The call id, or \"latest\"." },
                "title": { "type": "string" }
            }},
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true }
        }
    ])
}

fn me() -> String {
    store::load_settings(&store::config_dir()).name
}

fn resolve(id: &str) -> Result<String, String> {
    if id == "latest" {
        return store::list()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|c| c.status == store::Status::Ready)
            .map(|c| c.id)
            .ok_or_else(|| "No transcribed calls yet.".to_string());
    }
    store::load(id).map(|c| c.id).map_err(|_| format!("No call with id \"{id}\". Use list_calls or search_calls to find one."))
}

/// Like `resolve`, but "latest" means the newest call whatever its state (to retry a failed one).
fn resolve_any(id: &str) -> Result<String, String> {
    if id == "latest" {
        return store::list().map_err(|e| e.to_string())?.into_iter().next().map(|c| c.id).ok_or_else(|| "No calls yet.".to_string());
    }
    store::load(id).map(|c| c.id).map_err(|_| format!("No call with id \"{id}\". Use list_calls or search_calls to find one."))
}

fn summary_line(call: &store::Call, me: &str) -> String {
    let speakers = format::speakers(call, &store::transcript(&call.id), me).into_iter().map(|(_, n)| n).collect::<Vec<_>>();
    let mut line = format!("- {}{} | id: {} | {}", if call.pinned { "📌 " } else { "" }, call.title, call.id, format::when(call));
    if let Some(folder) = &call.folder {
        line.push_str(&format!(" | folder: {folder}"));
    }
    let length = format::duration(call.duration_secs);
    if !length.is_empty() {
        line.push_str(&format!(" | {length}"));
    }
    match call.status {
        store::Status::Ready => {}
        other => line.push_str(&format!(" | {}", serde_json::to_value(other).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default())),
    }
    if !speakers.is_empty() {
        line.push_str(&format!(" | speakers: {}", speakers.join(", ")));
    }
    line
}

fn call_tool(name: &str, args: &Value) -> Result<String, String> {
    let me = me();
    let limit = |default: usize| args.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(default);
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("Missing \"{key}\"."));

    let in_folder = |call: &store::Call| match args.get("folder").and_then(Value::as_str).map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => call.folder.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(f)),
        None => true,
    };
    match name {
        "sync_status" => {
            let s = crate::sync::status();
            if !s.enabled {
                return Ok("Sync with iCloud is off. The owner can turn it on in Fono's Settings, under iCloud.".into());
            }
            let mut lines = vec![format!("Sync with iCloud: {}", s.line)];
            if let Some(t) = &s.last_synced {
                lines.push(format!("Last synced: {t}"));
            }
            lines.push(format!("Calls in iCloud: {}", s.calls));
            if s.pending > 0 {
                lines.push(format!("Files waiting to upload: {}", s.pending));
            }
            for d in &s.other_devices {
                lines.push(format!("Other device: {} (last seen {})", d.name, d.last_seen));
            }
            Ok(lines.join("\n"))
        }
        "list_folders" => {
            let calls = store::list().map_err(|e| e.to_string())?;
            let folders = store::folders();
            if folders.is_empty() {
                return Ok("No folders yet. File a call with set_call_folder to create one.".into());
            }
            let unfiled = calls.iter().filter(|c| c.folder.is_none()).count();
            let mut lines: Vec<String> = folders
                .iter()
                .map(|f| format!("- {f} ({} calls)", calls.iter().filter(|c| c.folder.as_deref() == Some(f.as_str())).count()))
                .collect();
            lines.push(format!("- (no folder) ({unfiled} calls)"));
            Ok(lines.join("\n"))
        }
        "set_call_folder" => {
            let id = resolve_any(&text("id")?)?;
            let folder = text("folder")?;
            let call = store::set_folder(&id, Some(&folder)).map_err(|e| format!("{e:#}"))?;
            Ok(match call.folder {
                Some(f) => format!("\"{}\" is in {f}.", call.title),
                None => format!("\"{}\" is no longer in a folder.", call.title),
            })
        }
        "pin_call" => {
            let id = resolve_any(&text("id")?)?;
            let pinned = args.get("pinned").and_then(Value::as_bool).unwrap_or(true);
            let call = store::set_pinned(&id, pinned).map_err(|e| e.to_string())?;
            Ok(format!("\"{}\" is {}.", call.title, if pinned { "pinned" } else { "unpinned" }))
        }
        "list_calls" => {
            let mut calls: Vec<store::Call> = store::list().map_err(|e| e.to_string())?.into_iter().filter(|c| in_folder(c)).collect();
            calls.sort_by_key(|c| !c.pinned);
            if calls.is_empty() {
                return Ok("No calls recorded yet.".into());
            }
            Ok(calls.iter().take(limit(20)).map(|c| summary_line(c, &me)).collect::<Vec<_>>().join("\n"))
        }
        "search_calls" => {
            let query = text("query")?;
            let hits: Vec<store::Hit> = store::search(&query, &me).map_err(|e| e.to_string())?.into_iter().filter(|h| in_folder(&h.call)).collect();
            if hits.is_empty() {
                return Ok(format!("No calls mention \"{query}\"."));
            }
            Ok(hits
                .iter()
                .take(limit(20))
                .map(|h| match &h.snippet {
                    Some(s) => format!("{}\n  \"{}\"", summary_line(&h.call, &me), s),
                    None => summary_line(&h.call, &me),
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "get_transcript" => {
            let id = resolve(&text("id")?)?;
            let call = store::load(&id).map_err(|e| e.to_string())?;
            let utterances = store::transcript(&id);
            if utterances.is_empty() {
                return Ok(match call.status {
                    store::Status::Recording => "This call is still being recorded.".into(),
                    store::Status::Saving | store::Status::Transcribing => "This call is being transcribed; try again in a moment.".into(),
                    store::Status::Failed => format!("This call has no transcript: {}", call.error.unwrap_or_default()),
                    store::Status::Ready => "Nothing was said loudly enough to transcribe in this call.".into(),
                });
            }
            let speakers = format::speakers(&call, &utterances, &me).into_iter().map(|(_, n)| n).collect::<Vec<_>>().join(", ");
            Ok(format!("id: {id}\nspeakers: {speakers}\n\n{}", format::transcript_text(&call, &utterances, &me)))
        }
        "rename_speaker" => {
            let id = resolve(&text("id")?)?;
            let wanted = text("speaker")?;
            let name = text("name")?.trim().to_string();
            let call = store::load(&id).map_err(|e| e.to_string())?;
            let speakers = format::speakers(&call, &store::transcript(&id), &me);
            let key = speakers
                .iter()
                .find(|(key, current)| current.eq_ignore_ascii_case(wanted.trim()) || key == wanted.trim())
                .map(|(key, _)| key.clone())
                .ok_or_else(|| format!("No speaker \"{wanted}\" in this call. Speakers: {}", speakers.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")))?;
            store::update(&id, |c| {
                if name.is_empty() {
                    c.speakers.remove(&key);
                } else {
                    c.speakers.insert(key, name.clone());
                }
            })
            .map_err(|e| e.to_string())?;
            Ok(if name.is_empty() { format!("{wanted} is back to the default name.") } else { format!("{wanted} is now {name}.") })
        }
        "import_audio" => {
            let raw = text("path")?;
            let path = match raw.strip_prefix("~/") {
                Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
                None => std::path::PathBuf::from(&raw),
            };
            let title = args.get("title").and_then(Value::as_str).map(str::to_string);
            let call = crate::importer::begin(&path, title).map_err(|e| format!("{e:#}"))?;
            crate::importer::finish(&call.id, &path).map_err(|e| format!("{e:#}"))?;
            let utterances = crate::transcribe::run(&call.id, || {}).map_err(|e| format!("Imported as call {}, but transcription failed: {e:#}", call.id))?;
            let call = store::load(&call.id).map_err(|e| e.to_string())?;
            if utterances.is_empty() {
                return Ok(format!("Imported as call {}. No speech was found in it.", call.id));
            }
            Ok(format!("Imported as call {}.\n\n{}", call.id, format::transcript_text(&call, &utterances, &me)))
        }
        "transcribe_call" => {
            let id = resolve_any(&text("id")?)?;
            let utterances = crate::transcribe::run(&id, || {}).map_err(|e| format!("{e:#}"))?;
            let call = store::load(&id).map_err(|e| e.to_string())?;
            Ok(format::transcript_text(&call, &utterances, &me))
        }
        "merge_speakers" => {
            let id = resolve(&text("id")?)?;
            let call = store::load(&id).map_err(|e| e.to_string())?;
            let speakers = format::speakers(&call, &store::transcript(&id), &me);
            let key_of = |wanted: &str| {
                speakers
                    .iter()
                    .find(|(key, name)| name.eq_ignore_ascii_case(wanted.trim()) || key == wanted.trim())
                    .map(|(key, _)| key.clone())
                    .ok_or_else(|| format!("No speaker \"{wanted}\" in this call. Speakers: {}", speakers.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")))
            };
            let from_name = text("speaker")?;
            let into_name = text("into")?;
            let (from, into) = (key_of(&from_name)?, key_of(&into_name)?);
            store::merge_speakers(&id, &from, &into).map_err(|e| e.to_string())?;
            Ok(format!("{from_name} is now part of {into_name}."))
        }
        "merge_calls" => {
            let ids: Vec<String> = args
                .get("ids")
                .and_then(Value::as_array)
                .ok_or("Missing \"ids\".")?
                .iter()
                .filter_map(Value::as_str)
                .map(|id| resolve(id))
                .collect::<Result<_, _>>()?;
            let title = args.get("title").and_then(Value::as_str);
            let call = crate::merge::merge(&ids, title).map_err(|e| format!("{e:#}"))?;
            let speakers = format::speakers(&call, &store::transcript(&call.id), &me).into_iter().map(|(_, n)| n).collect::<Vec<_>>().join(", ");
            Ok(format!(
                "Merged {} calls into \"{}\" (id: {}, {}). The originals are in the Trash.\nspeakers: {speakers}",
                ids.len(),
                call.title,
                call.id,
                format::duration(call.duration_secs)
            ))
        }
        "rename_call" => {
            let id = resolve(&text("id")?)?;
            let title = text("title")?.trim().to_string();
            if title.is_empty() {
                return Err("The title is empty.".into());
            }
            store::update(&id, |c| c.title = title.clone()).map_err(|e| e.to_string())?;
            Ok(format!("Renamed to \"{title}\"."))
        }
        other => Err(format!("Unknown tool {other}")),
    }
}

fn respond(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Handles one JSON-RPC message; None for notifications, which get no reply.
pub fn handle(message: &Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("2025-06-18");
            respond(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "fono", "title": "Fono", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS
                }),
            )
        }
        "ping" => respond(id, json!({})),
        "tools/list" => respond(id, json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(name, &args) {
                Ok(text) => respond(id, json!({ "content": [{ "type": "text", "text": text }] })),
                Err(text) => respond(id, json!({ "content": [{ "type": "text", "text": text }], "isError": true })),
            }
        }
        _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("Method not found: {method}") } }),
    })
}

pub fn run() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message),
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(reply) = reply {
            let _ = writeln!(stdout, "{reply}");
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_list_tools() {
        let init = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "fono");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let tools = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 13);
        let bad = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_transcript","arguments":{"id":"../etc"}}})).unwrap();
        assert_eq!(bad["result"]["isError"], true);
    }
}

//! Connecting Fono's MCP server to the agents on this Mac: Claude Code (through
//! its own CLI, so its config format is never guessed) and Claude Desktop
//! (its JSON config, edited with a backup kept beside it).

use std::path::PathBuf;

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

const NAME: &str = "fono";

/// The command an agent runs to start Fono's MCP server: this app's own binary with --mcp.
pub fn server_command() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/Applications/Fono.app/Contents/MacOS/fono".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub command: String,
    pub claude_code: Target,
    pub claude_desktop: Target,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    /// The app is on this Mac.
    pub installed: bool,
    /// Fono is in its MCP servers.
    pub connected: bool,
    /// Connected, but to a different copy of Fono (an old build path).
    pub stale: bool,
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_default()
}

fn claude_code_config() -> PathBuf {
    home().join(".claude.json")
}

fn claude_desktop_config() -> PathBuf {
    home().join("Library/Application Support/Claude/claude_desktop_config.json")
}

/// The Claude Code CLI. Apps launched from Finder get a minimal PATH, so the usual places are checked directly.
fn claude_cli() -> Option<PathBuf> {
    [home().join(".local/bin/claude"), home().join(".claude/local/claude"), "/opt/homebrew/bin/claude".into(), "/usr/local/bin/claude".into()]
        .into_iter()
        .find(|p| p.exists())
}

fn server_in(config: &PathBuf) -> Option<Value> {
    let text = std::fs::read_to_string(config).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get("mcpServers")?.get(NAME).cloned()
}

fn target(installed: bool, entry: Option<Value>, command: &str) -> Target {
    let connected = entry.is_some();
    let stale = entry.and_then(|e| e.get("command").and_then(Value::as_str).map(|c| c != command)).unwrap_or(false);
    Target { installed, connected, stale }
}

pub fn status() -> Status {
    let command = server_command();
    let desktop_installed = std::path::Path::new("/Applications/Claude.app").exists() || claude_desktop_config().exists();
    Status {
        claude_code: target(claude_cli().is_some(), server_in(&claude_code_config()), &command),
        claude_desktop: target(desktop_installed, server_in(&claude_desktop_config()), &command),
        command,
    }
}

pub fn connect(which: &str) -> Result<()> {
    let command = server_command();
    match which {
        "claude-code" => {
            let cli = claude_cli().ok_or_else(|| anyhow!("Claude Code is not installed on this Mac"))?;
            // Replace any old entry (e.g. from an earlier build path) before adding.
            let _ = std::process::Command::new(&cli).args(["mcp", "remove", "--scope", "user", NAME]).output();
            let out = std::process::Command::new(&cli)
                .args(["mcp", "add", "--scope", "user", NAME, "--"])
                .arg(&command)
                .arg("--mcp")
                .output()
                .context("Could not run Claude Code")?;
            if !out.status.success() {
                return Err(anyhow!("Claude Code said: {}", String::from_utf8_lossy(&out.stderr).trim()));
            }
            Ok(())
        }
        "claude-desktop" => {
            let path = claude_desktop_config();
            let mut config: Value = match std::fs::read_to_string(&path) {
                Ok(text) => serde_json::from_str(&text).context("Claude Desktop's config is not valid JSON; not touching it")?,
                Err(_) => json!({}),
            };
            if path.exists() {
                std::fs::copy(&path, path.with_extension("json.fono-backup"))?;
            } else if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let object = config.as_object_mut().ok_or_else(|| anyhow!("Claude Desktop's config is not an object"))?;
            let servers = object.entry("mcpServers").or_insert_with(|| json!({}));
            servers
                .as_object_mut()
                .ok_or_else(|| anyhow!("mcpServers is not an object"))?
                .insert(NAME.into(), json!({ "command": command, "args": ["--mcp"] }));
            std::fs::write(&path, serde_json::to_string_pretty(&config)?)?;
            Ok(())
        }
        other => Err(anyhow!("Unknown agent {other}")),
    }
}

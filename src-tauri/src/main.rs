// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `Fono --mcp` is the local MCP server an agent starts over stdio; no window opens.
    if std::env::args().any(|arg| arg == "--mcp") {
        fono_lib::mcp::run();
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--transcribe") {
        fono_lib::transcribe_cli(args.get(i + 1).map(String::as_str).unwrap_or("latest"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--repair-squeezed") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        let factor: f64 = args.get(i + 2).and_then(|f| f.parse().ok()).unwrap_or(2.0);
        fono_lib::repair_cli(&id, factor);
        return;
    }
    if std::env::args().any(|arg| arg == "--record-test") {
        fono_lib::record_test_cli();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--sync") {
        fono_lib::sync_cli(args.get(i + 1).map(String::as_str).unwrap_or("pass"));
        return;
    }
    if std::env::args().any(|arg| arg == "--check") {
        fono_lib::check_cli();
        return;
    }
    fono_lib::run();
}

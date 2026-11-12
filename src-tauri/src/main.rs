// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `Fono --mcp` is the local MCP server an agent starts over stdio; no window opens.
    if std::env::args().any(|arg| arg == "--mcp") {
        fono_lib::mcp::run();
        return;
    }
    if std::env::args().any(|arg| arg == "--record-test") {
        fono_lib::record_test_cli();
        return;
    }
    if std::env::args().any(|arg| arg == "--check") {
        fono_lib::check_cli();
        return;
    }
    fono_lib::run();
}

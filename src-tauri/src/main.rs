// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `Fono --mcp` is the local MCP server an agent starts over stdio; no window opens.
    if std::env::args().any(|arg| arg == "--mcp") {
        fono_lib::mcp::run();
        return;
    }
    fono_lib::run();
}

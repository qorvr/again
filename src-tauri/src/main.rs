// Entry point for the Tauri v2 build of Again (delegates everything to `lib.rs`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    again_lib::run()
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    padmate_lite::webui::run();
}

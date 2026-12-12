// A release build on Windows opens no console; output redirected by
// `vizctl launch` still arrives.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    vizdaw_gpui::run();
}

// No console window beside the app on Windows, except in development builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    memories_app::main();
}

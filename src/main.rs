#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;

fn main() {
    pulse_ui::run("Cinema", app::Cinema::new);
}

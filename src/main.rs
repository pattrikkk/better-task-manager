// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod diag;
mod engine;
mod fps;
mod hw;
mod netlimit;
mod settings;
mod ui;
mod win;

slint::include_modules!();

fn main() {
    diag::init(core::log_dir());
    let core = core::Core::new(core::config_dir().join("settings.json"), core::resource_dir());
    if let Err(e) = ui::run(core) {
        diag::log(&format!("interface failed: {e}"));
        eprintln!("Task Manager could not start its window: {e}");
    }
}

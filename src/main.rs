// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;
mod diag;
mod engine;
mod fps;
mod history;
mod hw;
mod i18n;
mod netlimit;
mod settings;
mod ui;
mod update;
mod win;

slint::include_modules!();

fn main() {
    // Started by an update: let the old copy finish exiting first.
    update::wait_for_previous();
    // Already running (maybe hidden in the tray)? Show that one instead.
    // TM_SECOND_INSTANCE=1 runs a test copy next to the installed one.
    if std::env::var_os("TM_SECOND_INSTANCE").is_none() && !ui::tray::claim_single_instance() {
        return;
    }
    diag::init(core::log_dir());
    update::clean_up_old_files();
    let core = core::Core::new(core::config_dir().join("settings.json"), core::resource_dir());
    if let Err(e) = ui::run(core) {
        diag::log(&format!("interface failed: {e}"));
        eprintln!("Task Manager could not start its window: {e}");
    }
    if update::RESTART.load(std::sync::atomic::Ordering::SeqCst) {
        if let Err(e) = update::restart(false) {
            diag::log(&e);
        }
    }
}

//! Tauri shell around the monitoring engine.
//!
//! Background threads own all system access:
//! - the sampler pushes a `taskmgr://snapshot` to the main window and a small
//!   `taskmgr://overlay` payload to the game overlay;
//! - the hardware thread drives the sensor helper, applies fan modes and
//!   pushes `taskmgr://sensors`.
//! The interface only displays data and calls the commands below.

pub mod diag;
mod engine;
pub mod fps;
pub mod hw;
pub mod netlimit;
pub mod settings;
#[cfg(windows)]
pub mod win;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use engine::model::{ProcessDetails, Snapshot, SystemInfo};
use engine::Engine;
use hw::{FanController, FanMode, Hardware, HwHelper};
use netlimit::{Limit, LimitStatus, NetLimiter};
use serde::Serialize;
use settings::{OverlaySettings, Settings};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use win::proc::Priority;

pub const SNAPSHOT_EVENT: &str = "taskmgr://snapshot";
pub const SENSORS_EVENT: &str = "taskmgr://sensors";
pub const THEME_EVENT: &str = "taskmgr://theme";
pub const OVERLAY_EVENT: &str = "taskmgr://overlay";
const MIN_INTERVAL_MS: u64 = 500;
const MAX_INTERVAL_MS: u64 = 5000;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HwStatus {
    /// starting | running | error | missing
    pub state: String,
    pub error: Option<String>,
    pub elevated: bool,
    pub pawnio_installed: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorsPayload {
    pub status: HwStatus,
    pub hardware: Vec<Hardware>,
    pub fans: HashMap<String, FanMode>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayPayload {
    pub fps: Option<f32>,
    pub fps_app: Option<String>,
    pub fps_error: Option<String>,
    pub cpu: f32,
    pub gpu: Option<f32>,
    pub ram: f32,
    pub ram_used: u64,
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub vram_used: Option<u64>,
    pub net_rx: u64,
    pub net_tx: u64,
    pub settings: OverlaySettings,
}

pub struct AppState {
    engine: Mutex<Engine>,
    latest: Mutex<Option<Snapshot>>,
    interval_ms: AtomicU64,
    paused: AtomicBool,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    icons: Mutex<win::icons::IconCache>,
    limiter: Mutex<NetLimiter>,
    sensors: Mutex<SensorsPayload>,
    helper: Mutex<Option<HwHelper>>,
    restart_hw: AtomicBool,
    shutting_down: AtomicBool,
    suspended: Mutex<HashSet<(u32, u64)>>,
    frames: Mutex<Option<fps::FrameCounter>>,
    fps_error: Mutex<Option<String>>,
    resources: PathBuf,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A panic in one thread must not take the whole app down with it.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type S<'a> = State<'a, Arc<AppState>>;

// ------------------------------------------------------------- processes --

#[tauri::command]
fn get_system_info(state: S<'_>) -> SystemInfo {
    lock(&state.engine).system_info()
}

#[tauri::command]
fn get_snapshot(state: S<'_>) -> Option<Snapshot> {
    lock(&state.latest).clone()
}

#[tauri::command]
fn get_process_details(state: S<'_>, pid: u32) -> Result<ProcessDetails, String> {
    lock(&state.engine).process_details(pid).ok_or_else(|| "The process has already exited.".to_string())
}

#[tauri::command]
fn end_process(state: S<'_>, pid: u32, start_time: u64) -> Result<(), String> {
    lock(&state.engine).end_process(pid, start_time).map_err(|e| e.to_string())
}

/// End a process and everything it started. Protected descendants are skipped.
#[tauri::command]
fn end_process_tree(state: S<'_>, pid: u32, start_time: u64) -> Result<u32, String> {
    let mut engine = lock(&state.engine);
    engine.check_target(pid, start_time).map_err(|e| e.to_string())?;
    let parents = engine.parents();
    let mut ended = 0;
    for child in win::proc::descendants(pid, &parents) {
        if let Some(st) = engine.start_time(child) {
            if engine.end_process(child, st).is_ok() {
                ended += 1;
            }
        }
    }
    engine.end_process(pid, start_time).map_err(|e| e.to_string())?;
    Ok(ended + 1)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcessFlags {
    priority: Option<Priority>,
    efficiency: bool,
    suspended: bool,
}

#[tauri::command]
fn get_process_flags(state: S<'_>, pid: u32, start_time: u64) -> ProcessFlags {
    ProcessFlags {
        priority: win::proc::get_priority(pid),
        efficiency: win::proc::get_efficiency(pid),
        suspended: lock(&state.suspended).contains(&(pid, start_time)),
    }
}

#[tauri::command]
fn set_priority(state: S<'_>, pid: u32, start_time: u64, priority: Priority) -> Result<(), String> {
    lock(&state.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
    win::proc::set_priority(pid, priority)
}

#[tauri::command]
fn set_efficiency(state: S<'_>, pid: u32, start_time: u64, on: bool) -> Result<(), String> {
    lock(&state.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
    win::proc::set_efficiency(pid, on)
}

#[tauri::command]
fn set_suspended(state: S<'_>, pid: u32, start_time: u64, suspend: bool) -> Result<(), String> {
    lock(&state.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
    win::proc::set_suspended(pid, suspend)?;
    let mut s = lock(&state.suspended);
    if suspend {
        s.insert((pid, start_time));
    } else {
        s.remove(&(pid, start_time));
    }
    Ok(())
}

#[tauri::command]
fn open_file_location(path: String) -> Result<(), String> {
    win::proc::open_location(&path)
}

#[tauri::command]
fn show_properties(path: String) -> Result<(), String> {
    win::proc::show_properties(&path)
}

#[tauri::command]
fn search_online(name: String) -> Result<(), String> {
    let q: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    win::proc::open_url(&format!("https://www.bing.com/search?q={q}"))
}

#[tauri::command]
async fn get_icons(state: S<'_>, paths: Vec<String>) -> Result<HashMap<String, Option<String>>, String> {
    Ok(lock(&state.icons).get(&paths))
}

#[tauri::command]
fn get_default_icon() -> Option<String> {
    win::icons::default_icon()
}

#[tauri::command]
fn set_update_interval(state: S<'_>, ms: u64) -> u64 {
    let ms = ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    state.interval_ms.store(ms, Ordering::Relaxed);
    let mut s = lock(&state.settings);
    s.update_ms = ms;
    let _ = s.save(&state.settings_path);
    ms
}

#[tauri::command]
fn set_paused(state: S<'_>, paused: bool) {
    state.paused.store(paused, Ordering::Relaxed);
}

// ------------------------------------------------- services, startup, users --

#[tauri::command]
async fn list_services() -> Result<Vec<win::services::Service>, String> {
    win::services::list()
}

#[tauri::command]
async fn service_action(name: String, action: String) -> Result<(), String> {
    match action.as_str() {
        "start" => win::services::start(&name),
        "stop" => win::services::stop(&name),
        "restart" => win::services::restart(&name),
        _ => Err("Unknown action.".into()),
    }
}

#[tauri::command]
async fn list_startup() -> Vec<win::startup::StartupItem> {
    win::startup::list()
}

#[tauri::command]
fn set_startup_enabled(id: String, enabled: bool) -> Result<(), String> {
    win::startup::set_enabled(&id, enabled)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserRow {
    session: win::users::Session,
    cpu: f32,
    memory: u64,
    disk_per_sec: u64,
    processes: usize,
}

#[tauri::command]
fn list_users(state: S<'_>) -> Vec<UserRow> {
    let latest = lock(&state.latest);
    win::users::sessions()
        .into_iter()
        .map(|session| {
            let procs: Vec<_> = latest
                .as_ref()
                .map(|s| s.processes.iter().filter(|p| p.session == Some(session.id)).collect())
                .unwrap_or_default();
            UserRow {
                cpu: procs.iter().map(|p| p.cpu).sum::<f32>().min(100.0),
                memory: procs.iter().map(|p| p.memory).sum(),
                disk_per_sec: procs.iter().map(|p| p.disk_per_sec).sum(),
                processes: procs.len(),
                session,
            }
        })
        .collect()
}

#[tauri::command]
fn is_elevated() -> bool {
    win::proc::is_elevated()
}

// ------------------------------------------------------------------ fans --

#[tauri::command]
fn get_sensors(state: S<'_>) -> SensorsPayload {
    lock(&state.sensors).clone()
}

#[tauri::command]
fn set_fan_mode(state: S<'_>, control: String, mode: Option<FanMode>) -> Result<(), String> {
    let mut s = lock(&state.settings);
    match mode {
        Some(m) if m != FanMode::Auto => {
            s.fans.insert(control, m);
        }
        _ => {
            s.fans.remove(&control);
        }
    }
    lock(&state.sensors).fans = s.fans.clone();
    s.save(&state.settings_path)
}

#[tauri::command]
fn restart_hardware_helper(state: S<'_>) {
    state.restart_hw.store(true, Ordering::SeqCst);
}

/// Run the bundled PawnIO installer (it shows its own window), then restart
/// the helper so it picks up the driver.
#[tauri::command]
async fn install_pawnio(state: S<'_>) -> Result<bool, String> {
    let exe = state.resources.join("PawnIO_setup.exe");
    if !exe.exists() {
        return Err(format!("The PawnIO installer is missing ({}).", exe.display()));
    }
    // Stop the helper first so the installer can replace the driver.
    lock(&state.helper).take();
    win::proc::run_and_wait(&exe, &[])?;
    state.restart_hw.store(true, Ordering::SeqCst);
    Ok(win::services::exists("PawnIO"))
}

// ------------------------------------------------------- network limits --

#[tauri::command]
fn get_net_limits(state: S<'_>) -> (Vec<LimitStatus>, Option<String>) {
    let mut l = lock(&state.limiter);
    (l.limits(), l.error.clone())
}

/// Limit an app (all processes with this executable name). Rates in bytes/s; null = unlimited.
#[tauri::command]
fn set_net_limit(state: S<'_>, app: String, down: Option<u64>, up: Option<u64>) -> Result<(), String> {
    let min = 1024; // below 1 KB/s nothing useful gets through
    let limit = Limit { down: down.map(|d| d.max(min)), up: up.map(|u| u.max(min)) };
    lock(&state.limiter).set_limit(&app, limit)
}

// --------------------------------------------------------------- overlay --

#[tauri::command]
fn get_system_theme() -> win::theme::SystemTheme {
    win::theme::current()
}

/// Follows Settings > Personalization: light/dark and accent changes reach the UI
/// within about a second, without a restart.
fn spawn_theme_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("theme".into())
        .spawn(move || {
            let mut last = win::theme::current();
            loop {
                std::thread::sleep(Duration::from_millis(1000));
                let now = win::theme::current();
                if now != last {
                    let _ = app.emit(THEME_EVENT, &now);
                    last = now;
                }
            }
        })
        .expect("theme thread");
}

#[tauri::command]
fn get_settings(state: S<'_>) -> Settings {
    lock(&state.settings).clone()
}

#[tauri::command]
fn set_overlay_settings(app: AppHandle, state: S<'_>, overlay: OverlaySettings) -> Result<(), String> {
    let old_hotkey = lock(&state.settings).overlay.hotkey.clone();
    if overlay.hotkey != old_hotkey {
        let gs = app.global_shortcut();
        let _ = gs.unregister_all();
        if let Err(e) = gs.register(overlay.hotkey.as_str()) {
            let _ = gs.register(old_hotkey.as_str());
            return Err(format!("Could not use {} as a shortcut: {e}", overlay.hotkey));
        }
    }
    {
        let mut s = lock(&state.settings);
        s.overlay = overlay.clone();
        s.save(&state.settings_path)?;
    }
    apply_overlay(&app, &state, &overlay);
    Ok(())
}

#[tauri::command]
fn toggle_overlay(app: AppHandle, state: S<'_>) -> bool {
    toggle_overlay_inner(&app, &state)
}

fn toggle_overlay_inner(app: &AppHandle, state: &AppState) -> bool {
    let overlay = {
        let mut s = lock(&state.settings);
        s.overlay.visible = !s.overlay.visible;
        let _ = s.save(&state.settings_path);
        s.overlay.clone()
    };
    apply_overlay(app, state, &overlay);
    let _ = app.emit("taskmgr://overlay-visible", overlay.visible);
    overlay.visible
}

/// The overlay window exists only while it is shown: a hidden WebView would
/// still keep a renderer process (and its memory) alive.
fn apply_overlay(app: &AppHandle, state: &AppState, o: &OverlaySettings) {
    if !o.visible {
        lock(&state.frames).take();
        if let Some(win) = app.get_webview_window("overlay") {
            let _ = win.destroy();
        }
        return;
    }
    if o.metrics.iter().any(|m| m == "fps") && lock(&state.frames).is_none() {
        match fps::FrameCounter::start() {
            Ok(f) => {
                *lock(&state.frames) = Some(f);
                *lock(&state.fps_error) = None;
            }
            Err(e) => *lock(&state.fps_error) = Some(e),
        }
    }
    // Creating a window from the thread that handles a command or a shortcut
    // can deadlock on Windows, so build and place it from a helper thread.
    let app = app.clone();
    let o = o.clone();
    thread::spawn(move || place_overlay(&app, &o));
}

fn place_overlay(app: &AppHandle, o: &OverlaySettings) {
    let win = match app.get_webview_window("overlay") {
        Some(w) => w,
        None => {
            let built = tauri::WebviewWindowBuilder::new(app, "overlay", tauri::WebviewUrl::App("index.html#overlay".into()))
                .title("Overlay")
                .inner_size(260.0, 180.0)
                .decorations(false)
                .transparent(true)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .focusable(false)
                .shadow(false)
                .visible(false)
                .build();
            match built {
                Ok(w) => w,
                Err(e) => {
                    diag::log(&format!("overlay window: {e}"));
                    return;
                }
            }
        }
    };
    // Size from the number of rows; position in the chosen corner of the
    // monitor the main window is on.
    let scale_ui = o.scale.clamp(0.75, 2.0) as f64;
    let monitor = app
        .get_webview_window("main")
        .and_then(|m| m.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let dpi = m.scale_factor() * scale_ui;
        let w = (210.0 * dpi) as u32;
        let has = |m: &str| o.metrics.iter().any(|x| x == m);
        let rows = o
            .metrics
            .iter()
            .filter(|m| !(m.as_str() == "cpuTemp" && has("cpu")) && !(m.as_str() == "gpuTemp" && has("gpu")))
            .count()
            .max(1);
        let h = ((20.0 + 23.0 * rows as f64) * dpi) as u32;
        let margin = (16.0 * m.scale_factor()) as i32;
        let (mx, my) = (m.position().x, m.position().y);
        let (mw, mh) = (m.size().width as i32, m.size().height as i32);
        let x = if o.position.ends_with("Right") { mx + mw - w as i32 - margin } else { mx + margin };
        let y = if o.position.starts_with("bottom") { my + mh - h as i32 - margin * 3 } else { my + margin };
        let _ = win.set_size(PhysicalSize::new(w, h));
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
    let _ = win.set_ignore_cursor_events(true);
    let _ = win.set_always_on_top(true);
    let _ = win.show();
}

/// WebView2's memory target: Low while minimized (caches dropped, working set
/// trimmed, nothing visible changes), Normal again when the window comes back.
fn set_memory_target(win: &tauri::WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;
    let _ = win.with_webview(move |wv| unsafe {
        let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
                let _ = c19.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

// --------------------------------------------------------------- threads --

fn spawn_sampler(app: AppHandle, state: Arc<AppState>) {
    thread::Builder::new()
        .name("sampler".into())
        .spawn(move || loop {
            let started = Instant::now();
            if !state.paused.load(Ordering::Relaxed) {
                diag::sample_started();
                // A panic in one sample must not stop sampling for good.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let snapshot = lock(&state.engine).sample();
                    diag::stage("limiter names");
                    let names: HashMap<u32, String> =
                        snapshot.processes.iter().map(|p| (p.pid, p.name.to_ascii_lowercase())).collect();
                    lock(&state.limiter).set_names(names);
                    diag::stage("emit");
                    let _ = app.emit_to("main", SNAPSHOT_EVENT, &snapshot);
                    diag::stage("overlay");
                    emit_overlay(&app, &state, &snapshot);
                    *lock(&state.latest) = Some(snapshot);
                }));
                diag::sample_finished();
                if result.is_err() {
                    // The engine may be mid-update: start it over.
                    *lock(&state.engine) = Engine::new();
                }
            }
            let interval = Duration::from_millis(state.interval_ms.load(Ordering::Relaxed));
            thread::sleep(interval.saturating_sub(started.elapsed()));
        })
        .expect("failed to start sampler thread");
}

fn emit_overlay(app: &AppHandle, state: &AppState, s: &Snapshot) {
    let settings = lock(&state.settings).overlay.clone();
    if !settings.visible {
        return;
    }
    let fps_by_pid = lock(&state.frames).as_mut().map(|f| f.take());
    // The game is the foreground window; fall back to the busiest presenter.
    let (fps, fps_pid) = match (&fps_by_pid, s.foreground_pid) {
        (Some(m), Some(fg)) if m.contains_key(&fg) => (m.get(&fg).copied(), Some(fg)),
        (Some(m), _) => m
            .iter()
            .filter(|(_, v)| **v >= 1.0)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or((None, None), |(p, v)| (Some(*v), Some(*p))),
        _ => (None, None),
    };
    let (cpu_temp, gpu_temp) = hw::key_temps(&lock(&state.sensors).hardware);
    let payload = OverlayPayload {
        fps,
        fps_app: fps_pid.and_then(|p| s.processes.iter().find(|x| x.pid == p)).map(|p| p.name.clone()),
        fps_error: lock(&state.fps_error).clone(),
        cpu: s.cpu.usage,
        gpu: s.gpu.as_ref().map(|g| g.usage),
        ram: if s.memory.total > 0 { s.memory.used as f32 / s.memory.total as f32 * 100.0 } else { 0.0 },
        ram_used: s.memory.used,
        cpu_temp,
        gpu_temp,
        vram_used: s.gpu.as_ref().map(|g| g.dedicated_used),
        net_rx: s.network.rx_per_sec,
        net_tx: s.network.tx_per_sec,
        settings,
    };
    let _ = app.emit_to("overlay", OVERLAY_EVENT, &payload);
}

fn spawn_hardware(app: AppHandle, state: Arc<AppState>) {
    let exe = state.resources.join("hwhelper").join("HwHelper.exe");
    thread::Builder::new()
        .name("hardware".into())
        .spawn(move || {
            let mut fans = FanController::default();
            let mut retry_at = Instant::now();
            let set_status = |state: &AppState, st: &str, err: Option<String>| {
                let mut s = lock(&state.sensors);
                s.status.state = st.into();
                s.status.error = err;
                s.status.elevated = win::proc::is_elevated();
                s.status.pawnio_installed = win::services::exists("PawnIO");
            };
            loop {
                if state.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                if state.restart_hw.swap(false, Ordering::SeqCst) {
                    lock(&state.helper).take();
                    fans = FanController::default();
                    retry_at = Instant::now();
                }
                let running = lock(&state.helper).is_some();
                if !running {
                    if Instant::now() < retry_at {
                        thread::sleep(Duration::from_millis(250));
                        continue;
                    }
                    if !exe.exists() {
                        set_status(&state, "missing", Some(format!("Sensor helper not found at {}", exe.display())));
                        let _ = app.emit_to("main", SENSORS_EVENT, &*lock(&state.sensors));
                        retry_at = Instant::now() + Duration::from_secs(30);
                        continue;
                    }
                    set_status(&state, "starting", None);
                    let _ = app.emit_to("main", SENSORS_EVENT, &*lock(&state.sensors));
                    match HwHelper::start(&exe) {
                        Ok(h) => *lock(&state.helper) = Some(h),
                        Err(e) => {
                            set_status(&state, "error", Some(e));
                            let _ = app.emit_to("main", SENSORS_EVENT, &*lock(&state.sensors));
                            retry_at = Instant::now() + Duration::from_secs(15);
                            continue;
                        }
                    }
                }
                let tick = Instant::now();
                let modes = lock(&state.settings).fans.clone();
                let result = {
                    let mut guard = lock(&state.helper);
                    match guard.as_mut() {
                        None => continue,
                        Some(h) => match h.poll() {
                            Ok(hardware) => {
                                for (control, duty) in fans.plan(&modes, &hardware) {
                                    let _ = match duty {
                                        Some(d) => h.set(&control, d),
                                        None => h.default(&control),
                                    };
                                }
                                Ok(hardware)
                            }
                            Err(e) => {
                                guard.take();
                                Err(e)
                            }
                        },
                    }
                };
                match result {
                    Ok(hardware) => {
                        set_status(&state, "running", None);
                        let mut s = lock(&state.sensors);
                        s.hardware = hardware;
                        s.fans = modes;
                        let _ = app.emit_to("main", SENSORS_EVENT, &*s);
                    }
                    Err(e) => {
                        set_status(&state, "error", Some(e));
                        let _ = app.emit_to("main", SENSORS_EVENT, &*lock(&state.sensors));
                        retry_at = Instant::now() + Duration::from_secs(5);
                    }
                }
                thread::sleep(Duration::from_secs(1).saturating_sub(tick.elapsed()));
            }
        })
        .expect("failed to start hardware thread");
}

fn resource_dir(app: &AppHandle) -> PathBuf {
    let bundled = app.path().resource_dir().unwrap_or_default();
    if bundled.join("hwhelper").exists() {
        return bundled;
    }
    // `tauri dev` runs from the target folder; use the source tree instead.
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if let Some(state) = app.try_state::<Arc<AppState>>() {
                            toggle_overlay_inner(app, &state);
                        }
                    }
                })
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();
            let config_dir = handle.path().app_config_dir().unwrap_or_else(|_| std::env::temp_dir());
            let settings_path = config_dir.join("settings.json");
            let settings = Settings::load(&settings_path);
            diag::init(handle.path().app_log_dir().unwrap_or_else(|_| std::env::temp_dir()));
            let resources = resource_dir(&handle);
            let state = Arc::new(AppState {
                engine: Mutex::new(Engine::new()),
                latest: Mutex::new(None),
                interval_ms: AtomicU64::new(settings.update_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)),
                paused: AtomicBool::new(false),
                icons: Mutex::new(Default::default()),
                limiter: Mutex::new(NetLimiter::new(resources.join("windivert").join("WinDivert.dll"))),
                sensors: Mutex::new(SensorsPayload { fans: settings.fans.clone(), ..Default::default() }),
                helper: Mutex::new(None),
                restart_hw: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                suspended: Mutex::new(HashSet::new()),
                frames: Mutex::new(None),
                fps_error: Mutex::new(None),
                resources,
                settings: Mutex::new(settings.clone()),
                settings_path,
            });
            app.manage(state.clone());
            if let Err(e) = handle.global_shortcut().register(settings.overlay.hotkey.as_str()) {
                eprintln!("overlay shortcut unavailable: {e}");
            }
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.set_always_on_top(settings.always_on_top);
            }
            apply_overlay(&handle, &state, &settings.overlay);
            spawn_theme_watcher(handle.clone());
            spawn_sampler(handle.clone(), state.clone());
            spawn_hardware(handle, state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_system_info,
            get_snapshot,
            get_process_details,
            end_process,
            end_process_tree,
            get_process_flags,
            set_priority,
            set_efficiency,
            set_suspended,
            open_file_location,
            show_properties,
            search_online,
            get_icons,
            get_default_icon,
            set_update_interval,
            set_paused,
            list_services,
            service_action,
            list_startup,
            set_startup_enabled,
            list_users,
            is_elevated,
            get_sensors,
            set_fan_mode,
            restart_hardware_helper,
            install_pawnio,
            get_net_limits,
            set_net_limit,
            get_settings,
            get_system_theme,
            set_overlay_settings,
            toggle_overlay,
            set_always_on_top,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Task Manager");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            // Hand the fans back to the BIOS and stop diverting packets.
            if let Some(state) = handle.try_state::<Arc<AppState>>() {
                state.shutting_down.store(true, Ordering::SeqCst);
                lock(&state.helper).take();
                let _ = lock(&state.limiter).set_limit("", Limit::default());
                lock(&state.frames).take();
            }
        }
        // Minimized: let WebView2 drop caches and trim its working set.
        if let RunEvent::WindowEvent { label, event: tauri::WindowEvent::Resized(_), .. } = &event {
            if label == "main" {
                if let Some(w) = handle.get_webview_window("main") {
                    let minimized = w.is_minimized().unwrap_or(false);
                    set_memory_target(&w, minimized);
                }
            }
        }
        // Closing the main window quits the app, overlay included.
        if let RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { .. }, .. } = &event {
            if label == "main" {
                handle.exit(0);
            }
        }
    });
}

#[tauri::command]
fn set_always_on_top(app: AppHandle, state: S<'_>, on: bool) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        w.set_always_on_top(on).map_err(|e| e.to_string())?;
    }
    let mut s = lock(&state.settings);
    s.always_on_top = on;
    s.save(&state.settings_path)
}

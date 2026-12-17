//! Everything that touches the system, independent of the interface.
//!
//! Background threads own all system access:
//! - the sampler takes a snapshot every interval (and the overlay payload);
//! - the hardware thread drives the sensor helper and applies fan modes;
//! - the theme thread follows Windows' light/dark mode and accent color.
//! They hand their results to the interface through a [`Push`] callback; the
//! interface calls the methods below for every user action.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::diag;
use crate::engine::model::{ProcessDetails, Snapshot, SystemInfo};
use crate::engine::Engine;
use crate::fps;
use crate::hw::{self, FanController, FanMode, Hardware, HwHelper};
use crate::netlimit::{Limit, LimitStatus, NetLimiter};
use crate::settings::{OverlaySettings, Settings};
use crate::win;
use crate::win::proc::Priority;

pub const MIN_INTERVAL_MS: u64 = 500;
pub const MAX_INTERVAL_MS: u64 = 5000;

#[derive(Debug, Clone, Default)]
pub struct HwStatus {
    /// starting | running | error | missing
    pub state: String,
    pub error: Option<String>,
    pub elevated: bool,
    pub pawnio_installed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SensorsPayload {
    pub status: HwStatus,
    pub hardware: Vec<Hardware>,
    pub fans: HashMap<String, FanMode>,
}

#[derive(Debug, Clone, Default)]
pub struct OverlayPayload {
    pub fps: Option<f32>,
    pub fps_low: Option<f32>,
    pub frame_ms: Option<f32>,
    pub frame_times: Vec<f32>,
    pub cpu_mhz: u64,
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
}

/// What the background threads hand to the interface.
pub enum Push {
    Snapshot(Arc<Snapshot>),
    Sensors(SensorsPayload),
    Overlay(OverlayPayload),
    Theme(win::theme::SystemTheme),
}

pub struct ProcessFlags {
    pub priority: Option<Priority>,
    pub efficiency: bool,
    pub suspended: bool,
}

pub struct UserRow {
    pub session: win::users::Session,
    pub cpu: f32,
    pub memory: u64,
    pub disk_per_sec: u64,
    pub processes: usize,
}

pub struct Core {
    engine: Mutex<Engine>,
    latest: Mutex<Option<Arc<Snapshot>>>,
    interval_ms: AtomicU64,
    paused: AtomicBool,
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    limiter: Mutex<NetLimiter>,
    sensors: Mutex<SensorsPayload>,
    helper: Mutex<Option<HwHelper>>,
    restart_hw: AtomicBool,
    ui_wants_hw: AtomicBool,
    shutting_down: AtomicBool,
    suspended: Mutex<HashSet<(u32, u64)>>,
    frames: Mutex<Option<fps::FrameCounter>>,
    fps_error: Mutex<Option<String>>,
    history: Mutex<crate::history::Recorder>,
    /// The process the overlay last measured as the game, and when its
    /// frame sources were last written to the log.
    fps_game: Mutex<Option<u32>>,
    fps_logged: Mutex<Option<std::time::Instant>>,
    resources: PathBuf,
}

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // A panic in one thread must not take the whole app down with it.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type Sink = Arc<dyn Fn(Push) + Send + Sync>;

impl Core {
    pub fn new(settings_path: PathBuf, resources: PathBuf) -> Arc<Self> {
        let settings = Settings::load(&settings_path);
        Arc::new(Core {
            engine: Mutex::new(Engine::new()),
            latest: Mutex::new(None),
            interval_ms: AtomicU64::new(settings.update_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)),
            paused: AtomicBool::new(false),
            limiter: Mutex::new(NetLimiter::new(resources.join("windivert").join("WinDivert.dll"))),
            sensors: Mutex::new(SensorsPayload { fans: settings.fans.clone(), ..Default::default() }),
            helper: Mutex::new(None),
            restart_hw: AtomicBool::new(false),
            // Until the interface says otherwise (it starts on Processes).
            ui_wants_hw: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            suspended: Mutex::new(HashSet::new()),
            frames: Mutex::new(None),
            fps_error: Mutex::new(None),
            fps_game: Mutex::new(None),
            fps_logged: Mutex::new(None),
            history: Mutex::new(crate::history::Recorder::load(settings_path.parent().map(|d| d.join("history.json")))),
            resources,
            settings: Mutex::new(settings),
            settings_path,
        })
    }

    /// Start the background threads. `sink` is called from those threads.
    pub fn start(self: &Arc<Self>, sink: impl Fn(Push) + Send + Sync + 'static) {
        let sink: Sink = Arc::new(sink);
        self.spawn_sampler(sink.clone());
        self.spawn_hardware(sink.clone());
        spawn_theme_watcher(sink);
    }

    /// Hand the fans back to the BIOS and stop diverting packets.
    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        lock(&self.helper).take();
        let _ = lock(&self.limiter).set_limit("", Limit::default());
        lock(&self.frames).take();
        lock(&self.history).save();
    }

    // ----------------------------------------------------- app history --

    pub fn app_history(&self) -> crate::history::AppHistory {
        lock(&self.history).history()
    }

    pub fn clear_app_history(&self) {
        lock(&self.history).clear();
    }

    // ------------------------------------------------------- processes --

    pub fn system_info(&self) -> SystemInfo {
        lock(&self.engine).system_info()
    }

    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        lock(&self.latest).clone()
    }

    pub fn process_details(&self, pid: u32) -> Result<ProcessDetails, String> {
        lock(&self.engine).process_details(pid).ok_or_else(|| "The process has already exited.".to_string())
    }

    pub fn end_process(&self, pid: u32, start_time: u64) -> Result<(), String> {
        lock(&self.engine).end_process(pid, start_time).map_err(|e| e.to_string())
    }

    /// End a process and everything it started. Protected descendants are skipped.
    pub fn end_process_tree(&self, pid: u32, start_time: u64) -> Result<u32, String> {
        let mut engine = lock(&self.engine);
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

    pub fn process_flags(&self, pid: u32, start_time: u64) -> ProcessFlags {
        ProcessFlags {
            priority: win::proc::get_priority(pid),
            efficiency: win::proc::get_efficiency(pid),
            suspended: lock(&self.suspended).contains(&(pid, start_time)),
        }
    }

    /// Fails when `pid` is no longer the process the user picked.
    fn same_process(&self, pid: u32, start_time: u64) -> Result<(), String> {
        if lock(&self.engine).start_time(pid) == Some(start_time) {
            Ok(())
        } else {
            Err("The process has exited.".into())
        }
    }

    pub fn get_affinity(&self, pid: u32, start_time: u64) -> Result<(usize, usize), String> {
        self.same_process(pid, start_time)?;
        win::proc::get_affinity(pid)
    }

    pub fn set_affinity(&self, pid: u32, start_time: u64, mask: usize) -> Result<(), String> {
        lock(&self.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
        win::proc::set_affinity(pid, mask)
    }

    /// Full memory dump into the temp folder; returns the file's path.
    /// Slow for big processes, so call it off the interface thread.
    pub fn create_dump(&self, pid: u32, start_time: u64, name: &str) -> Result<PathBuf, String> {
        self.same_process(pid, start_time)?;
        let dir = std::env::temp_dir();
        let stem = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".EXE")).unwrap_or(name);
        let mut path = dir.join(format!("{stem}.DMP"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem} ({n}).DMP"));
            n += 1;
        }
        win::proc::write_dump(pid, &path)?;
        Ok(path)
    }

    pub fn is_suspended(&self, pid: u32, start_time: u64) -> bool {
        lock(&self.suspended).contains(&(pid, start_time))
    }

    pub fn set_priority(&self, pid: u32, start_time: u64, priority: Priority) -> Result<(), String> {
        lock(&self.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
        win::proc::set_priority(pid, priority)
    }

    pub fn set_efficiency(&self, pid: u32, start_time: u64, on: bool) -> Result<(), String> {
        lock(&self.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
        win::proc::set_efficiency(pid, on)
    }

    pub fn set_suspended(&self, pid: u32, start_time: u64, suspend: bool) -> Result<(), String> {
        lock(&self.engine).check_target(pid, start_time).map_err(|e| e.to_string())?;
        win::proc::set_suspended(pid, suspend)?;
        let mut s = lock(&self.suspended);
        if suspend {
            s.insert((pid, start_time));
        } else {
            s.remove(&(pid, start_time));
        }
        Ok(())
    }

    pub fn search_online(&self, name: &str) -> Result<(), String> {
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

    pub fn interval_ms(&self) -> u64 {
        self.interval_ms.load(Ordering::Relaxed)
    }

    pub fn set_update_interval(&self, ms: u64) -> u64 {
        let ms = ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
        self.interval_ms.store(ms, Ordering::Relaxed);
        let mut s = lock(&self.settings);
        s.update_ms = ms;
        let _ = s.save(&self.settings_path);
        ms
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn users(&self) -> Vec<UserRow> {
        let latest = self.latest();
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

    // ------------------------------------------------------------ fans --

    pub fn sensors(&self) -> SensorsPayload {
        lock(&self.sensors).clone()
    }

    pub fn set_fan_mode(&self, control: &str, mode: FanMode) -> Result<(), String> {
        let mut s = lock(&self.settings);
        if mode == FanMode::Auto {
            s.fans.remove(control);
        } else {
            s.fans.insert(control.to_string(), mode);
        }
        lock(&self.sensors).fans = s.fans.clone();
        s.save(&self.settings_path)
    }

    /// The interface shows something that needs sensor readings (Fans or Performance page).
    pub fn set_ui_wants_hardware(&self, on: bool) {
        self.ui_wants_hw.store(on, Ordering::SeqCst);
    }

    /// Whether the hardware helper should run: a page needs it, a fan is
    /// controlled, or the overlay shows temperatures.
    pub fn hardware_wanted(&self) -> bool {
        if self.ui_wants_hw.load(Ordering::SeqCst) {
            return true;
        }
        let s = lock(&self.settings);
        !s.effective_fans().is_empty()
            || (s.overlay.visible && s.overlay.metrics.iter().any(|m| m == "cpuTemp" || m == "gpuTemp"))
    }

    pub fn set_fan_groups(&self, groups: Vec<crate::settings::FanGroup>) -> Result<(), String> {
        let mut s = lock(&self.settings);
        s.fan_groups = groups;
        s.save(&self.settings_path)
    }

    /// Change any settings and save them.
    pub fn edit_settings(&self, f: impl FnOnce(&mut crate::settings::Settings)) -> Result<(), String> {
        let mut s = lock(&self.settings);
        f(&mut s);
        s.save(&self.settings_path)
    }

    pub fn set_check_updates(&self, on: bool) -> Result<(), String> {
        let mut s = lock(&self.settings);
        s.check_updates = on;
        s.save(&self.settings_path)
    }

    pub fn restart_hardware_helper(&self) {
        self.restart_hw.store(true, Ordering::SeqCst);
    }

    /// Run the bundled PawnIO installer (it shows its own window), then restart
    /// the helper so it picks up the driver. Blocks until the installer closes.
    pub fn install_pawnio(&self) -> Result<bool, String> {
        let exe = self.resources.join("PawnIO_setup.exe");
        if !exe.exists() {
            return Err(format!("The PawnIO installer is missing ({}).", exe.display()));
        }
        // Stop the helper first so the installer can replace the driver.
        lock(&self.helper).take();
        win::proc::run_and_wait(&exe, &[])?;
        self.restart_hw.store(true, Ordering::SeqCst);
        Ok(win::services::exists("PawnIO"))
    }

    // -------------------------------------------------- network limits --

    pub fn net_limits(&self) -> (Vec<LimitStatus>, Option<String>) {
        let mut l = lock(&self.limiter);
        (l.limits(), l.error.clone())
    }

    /// Limit an app (all processes with this executable name). Bytes/s; None = unlimited.
    pub fn set_net_limit(&self, app: &str, down: Option<u64>, up: Option<u64>) -> Result<(), String> {
        let min = 1024; // below 1 KB/s nothing useful gets through
        let limit = Limit { down: down.map(|d| d.max(min)), up: up.map(|u| u.max(min)) };
        lock(&self.limiter).set_limit(app, limit)
    }

    // -------------------------------------------------------- settings --

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn set_always_on_top(&self, on: bool) -> Result<(), String> {
        let mut s = lock(&self.settings);
        s.always_on_top = on;
        s.save(&self.settings_path)
    }

    pub fn set_run_in_background(&self, on: bool) -> Result<(), String> {
        let mut s = lock(&self.settings);
        s.run_in_background = on;
        s.save(&self.settings_path)
    }

    /// Save overlay settings and start or stop the FPS counter to match.
    pub fn set_overlay_settings(&self, overlay: OverlaySettings) -> Result<(), String> {
        {
            let mut s = lock(&self.settings);
            s.overlay = overlay.clone();
            s.save(&self.settings_path)?;
        }
        self.apply_frame_counter(&overlay);
        Ok(())
    }

    pub fn apply_frame_counter(&self, o: &OverlaySettings) {
        let wants = o.visible && o.metrics.iter().any(|m| matches!(m.as_str(), "fps" | "fpsLow" | "frametime" | "frameGraph"));
        let mut frames = lock(&self.frames);
        if !wants {
            frames.take();
        } else if frames.is_none() {
            match fps::FrameCounter::start() {
                Ok(f) => {
                    *frames = Some(f);
                    *lock(&self.fps_error) = None;
                }
                Err(e) => *lock(&self.fps_error) = Some(e),
            }
        }
    }

    // --------------------------------------------------------- threads --

    fn spawn_sampler(self: &Arc<Self>, sink: Sink) {
        let core = self.clone();
        thread::Builder::new()
            .name("sampler".into())
            .spawn(move || loop {
                if core.shutting_down.load(Ordering::SeqCst) {
                    return;
                }
                let started = Instant::now();
                if !core.paused.load(Ordering::Relaxed) {
                    diag::sample_started();
                    // A panic in one sample must not stop sampling for good.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let snapshot = Arc::new(lock(&core.engine).sample());
                        diag::stage("limiter names");
                        let names: HashMap<u32, String> =
                            snapshot.processes.iter().map(|p| (p.pid, p.name.to_ascii_lowercase())).collect();
                        lock(&core.limiter).set_names(names);
                        *lock(&core.latest) = Some(snapshot.clone());
                        diag::stage("app history");
                        lock(&core.history).record(&snapshot);
                        diag::stage("push");
                        if let Some(o) = core.overlay_payload(&snapshot) {
                            sink(Push::Overlay(o));
                        }
                        sink(Push::Snapshot(snapshot));
                    }));
                    diag::sample_finished();
                    if result.is_err() {
                        // The engine may be mid-update: start it over.
                        *lock(&core.engine) = Engine::new();
                    }
                }
                let interval = Duration::from_millis(core.interval_ms.load(Ordering::Relaxed));
                thread::sleep(interval.saturating_sub(started.elapsed()));
            })
            .expect("failed to start sampler thread");
    }

    /// The overlay's data now, from the latest snapshot (the overlay refreshes
    /// faster than the sampler so frame times stay live).
    pub fn overlay_now(&self) -> Option<OverlayPayload> {
        let s = self.latest()?;
        self.overlay_payload(&s)
    }

    fn overlay_payload(&self, s: &Snapshot) -> Option<OverlayPayload> {
        if !lock(&self.settings).overlay.visible {
            return None;
        }
        let counter = lock(&self.frames);
        let stats = counter.as_ref().map(|f| f.stats());
        let (frames, fps_pid) = match stats {
            Some(mut m) => {
                let name = |pid: u32| s.processes.iter().find(|p| p.pid == pid).map(|p| p.name.as_str());
                let mut last = lock(&self.fps_game);
                let pick = fps::pick_game(&m, s.foreground_pid, *last, std::process::id(), name);
                *last = pick.or(*last);
                // Every 30 s, which events the game's frames came from, so a
                // wrong frame rate can be traced in the log.
                if let (Some(pid), Some(c)) = (pick, counter.as_ref()) {
                    let mut logged = lock(&self.fps_logged);
                    if logged.is_none_or(|t| t.elapsed().as_secs() >= 30) {
                        *logged = Some(std::time::Instant::now());
                        diag::log(&format!("fps {} ({pid}): {}", name(pid).unwrap_or("?"), c.describe(pid)));
                    }
                }
                (pick.and_then(|p| m.remove(&p)), pick)
            }
            None => (None, None),
        };
        drop(counter);
        let frames = frames.unwrap_or_default();
        let fps = (frames.fps > 0.0).then_some(frames.fps);
        let (cpu_temp, gpu_temp) = hw::key_temps(&lock(&self.sensors).hardware);
        Some(OverlayPayload {
            fps,
            fps_low: frames.low1,
            frame_ms: frames.frame_ms,
            frame_times: frames.recent_ms,
            cpu_mhz: s.cpu.frequency_mhz,
            fps_app: fps_pid.and_then(|p| s.processes.iter().find(|x| x.pid == p)).map(|p| p.name.clone()),
            fps_error: lock(&self.fps_error).clone(),
            cpu: s.cpu.usage,
            gpu: s.gpu.as_ref().map(|g| g.usage),
            ram: if s.memory.total > 0 { s.memory.used as f32 / s.memory.total as f32 * 100.0 } else { 0.0 },
            ram_used: s.memory.used,
            cpu_temp,
            gpu_temp,
            vram_used: s.gpu.as_ref().map(|g| g.dedicated_used),
            net_rx: s.network.rx_per_sec,
            net_tx: s.network.tx_per_sec,
        })
    }

    fn spawn_hardware(self: &Arc<Self>, sink: Sink) {
        let core = self.clone();
        let resources = self.resources.clone();
        thread::Builder::new()
            .name("hardware".into())
            .spawn(move || {
                let mut fans = FanController::default();
                let mut retry_at = Instant::now();
                let mut idle_since: Option<Instant> = None;
                let set_status = |core: &Core, st: &str, err: Option<String>| {
                    let mut s = lock(&core.sensors);
                    s.status.state = st.into();
                    s.status.error = err;
                    s.status.elevated = win::proc::is_elevated();
                    s.status.pawnio_installed = win::services::exists("PawnIO");
                };
                let push = |core: &Core| sink(Push::Sensors(lock(&core.sensors).clone()));
                loop {
                    if core.shutting_down.load(Ordering::SeqCst) {
                        return;
                    }
                    if core.restart_hw.swap(false, Ordering::SeqCst) {
                        lock(&core.helper).take();
                        fans = FanController::default();
                        retry_at = Instant::now();
                    }
                    let running = lock(&core.helper).is_some();
                    // The helper (a .NET process, about 25 MB) runs only while something
                    // uses its readings; it stops 15 s after the last use.
                    if core.hardware_wanted() {
                        idle_since = None;
                    } else {
                        let since = *idle_since.get_or_insert_with(Instant::now);
                        if running && since.elapsed() >= Duration::from_secs(15) {
                            lock(&core.helper).take();
                            fans = FanController::default();
                            let mut sn = lock(&core.sensors);
                            sn.hardware.clear();
                            sn.status.state = "idle".into();
                            drop(sn);
                            push(&core);
                        }
                        if !running || since.elapsed() >= Duration::from_secs(15) {
                            thread::sleep(Duration::from_millis(500));
                            continue;
                        }
                    }
                    if !running {
                        if Instant::now() < retry_at {
                            thread::sleep(Duration::from_millis(250));
                            continue;
                        }
                        let exe = crate::hw::helper_exe(&resources);
                        if !exe.exists() {
                            set_status(&core, "missing", Some(format!("Sensor helper not found at {}", exe.display())));
                            push(&core);
                            retry_at = Instant::now() + Duration::from_secs(30);
                            continue;
                        }
                        set_status(&core, "starting", None);
                        push(&core);
                        match HwHelper::start(&exe) {
                            Ok(h) => *lock(&core.helper) = Some(h),
                            Err(e) => {
                                set_status(&core, "error", Some(e));
                                push(&core);
                                retry_at = Instant::now() + Duration::from_secs(15);
                                continue;
                            }
                        }
                    }
                    let tick = Instant::now();
                    let modes = lock(&core.settings).effective_fans();
                    let result = {
                        let mut guard = lock(&core.helper);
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
                            set_status(&core, "running", None);
                            {
                                let mut s = lock(&core.sensors);
                                s.hardware = hardware;
                                s.fans = lock(&core.settings).fans.clone();
                            }
                            push(&core);
                        }
                        Err(e) => {
                            set_status(&core, "error", Some(e));
                            push(&core);
                            retry_at = Instant::now() + Duration::from_secs(5);
                        }
                    }
                    thread::sleep(Duration::from_secs(1).saturating_sub(tick.elapsed()));
                }
            })
            .expect("failed to start hardware thread");
    }
}

/// Follows Settings > Personalization: light/dark and accent changes reach the
/// interface within about a second, without a restart.
fn spawn_theme_watcher(sink: Sink) {
    thread::Builder::new()
        .name("theme".into())
        .spawn(move || {
            let mut last = win::theme::current();
            loop {
                thread::sleep(Duration::from_millis(1000));
                let now = win::theme::current();
                if now != last {
                    sink(Push::Theme(now.clone()));
                    last = now;
                }
            }
        })
        .expect("theme thread");
}

/// Next to the executable when installed; the source tree's resources/ in development.
pub fn resource_dir() -> PathBuf {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("resources"))) {
        if dir.join("hwhelper").exists() {
            return dir;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources")
}

/// %APPDATA%\local.taskmanager.app (same place the earlier version used).
pub fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("local.taskmanager.app")
}

/// %LOCALAPPDATA%\local.taskmanager.app\logs
pub fn log_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("local.taskmanager.app")
        .join("logs")
}

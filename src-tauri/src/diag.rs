//! A small diagnostic log in the app's log folder: which sampling step hangs or
//! panics, so a stuck "Collecting first sample" can be traced on any machine.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static LOG: OnceLock<PathBuf> = OnceLock::new();
static STAGE: Mutex<&'static str> = Mutex::new("idle");
/// When the current sample started (ms since the epoch); 0 while idle.
static STARTED: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn log(msg: &str) {
    let Some(path) = LOG.get() else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {msg}", now_ms());
    }
}

/// Mark the step the sampler is in.
pub fn stage(name: &'static str) {
    if let Ok(mut s) = STAGE.lock() {
        *s = name;
    }
}

pub fn sample_started() {
    STARTED.store(now_ms(), Ordering::Relaxed);
    stage("start");
}

static FINISHED: AtomicU64 = AtomicU64::new(0);

pub fn sample_finished() {
    let started = STARTED.swap(0, Ordering::Relaxed);
    let n = FINISHED.fetch_add(1, Ordering::Relaxed);
    if n < 3 {
        log(&format!("sample {} took {} ms", n + 1, now_ms().saturating_sub(started)));
    }
    stage("idle");
}

/// Start logging to `dir/taskmgr.log`, record panics, and report any sample
/// that runs longer than five seconds together with the step it is stuck in.
pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("taskmgr.log");
    // Keep the log small: start fresh when it grows past 1 MB.
    if std::fs::metadata(&path).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let _ = LOG.set(path);
    log(&format!(
        "start v{} elevated={}",
        env!("CARGO_PKG_VERSION"),
        crate::win::proc::is_elevated()
    ));

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let stage = STAGE.lock().map(|s| *s).unwrap_or("?");
        log(&format!("panic in thread '{thread}' (stage {stage}): {info}"));
        default_hook(info);
    }));

    std::thread::Builder::new()
        .name("watchdog".into())
        .spawn(|| {
            let mut reported = 0;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let started = STARTED.load(Ordering::Relaxed);
                if started != 0 && started != reported && now_ms().saturating_sub(started) > 5000 {
                    let stage = STAGE.lock().map(|s| *s).unwrap_or("?");
                    log(&format!("sample running for over 5 s, stuck in: {stage}"));
                    reported = started;
                }
            }
        })
        .ok();
}

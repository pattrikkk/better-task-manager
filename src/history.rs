//! App history: what each app used while Task Manager was running.
//!
//! Windows keeps its own app history in a locked system database, so Task
//! Manager records its own from every sample and keeps it in
//! %APPDATA%\local.taskmanager.app\history.json.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::model::{ProcessRow, Snapshot};

/// How often the totals are written to disk.
const SAVE_EVERY_SECS: u64 = 300;
/// A gap longer than this (sleep, paused sampling) is not counted.
const MAX_STEP_SECS: f64 = 10.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsage {
    pub name: String,
    pub exe: Option<String>,
    /// CPU time in seconds, summed over all of the app's processes.
    pub cpu_secs: f64,
    /// GPU time in seconds (busiest engine), summed over its processes.
    pub gpu_secs: f64,
    /// Bytes read and written.
    pub disk_bytes: f64,
    /// Seconds the app had at least one process running.
    pub run_secs: f64,
    /// Seconds since the epoch when it was last seen running.
    pub last_seen: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppHistory {
    /// Seconds since the epoch when recording started (or was last cleared).
    pub since: u64,
    pub apps: HashMap<String, AppUsage>,
}

pub struct Recorder {
    history: AppHistory,
    path: Option<PathBuf>,
    last_sample: Option<u64>,
    last_save: Instant,
    dirty: bool,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One entry per program: its path when known, else its name.
fn key_of(name: &str, exe: Option<&str>) -> String {
    exe.unwrap_or(name).to_lowercase()
}

impl Recorder {
    pub fn load(path: Option<PathBuf>) -> Self {
        let history = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<AppHistory>(&b).ok())
            .unwrap_or_else(|| AppHistory { since: now_secs(), apps: HashMap::new() });
        Recorder { history, path, last_sample: None, last_save: Instant::now(), dirty: false }
    }

    /// Add what each app used since the previous sample.
    pub fn record(&mut self, s: &Snapshot) {
        self.record_rows(s.timestamp, s.cpu.per_core.len(), &s.processes);
    }

    fn record_rows(&mut self, timestamp: u64, cores: usize, processes: &[ProcessRow]) {
        let previous = self.last_sample.replace(timestamp);
        let Some(previous) = previous else { return };
        let step = timestamp.saturating_sub(previous) as f64 / 1000.0;
        if step <= 0.0 || step > MAX_STEP_SECS {
            return;
        }
        let cores = cores.max(1) as f64;
        let seen = now_secs();
        let mut running: HashMap<String, ()> = HashMap::new();
        for p in processes {
            if p.pid == 0 || p.pid == 4 {
                continue;
            }
            let key = key_of(&p.name, p.exe.as_deref());
            let e = self.history.apps.entry(key.clone()).or_insert_with(|| AppUsage {
                name: p.name.clone(),
                exe: p.exe.clone(),
                ..Default::default()
            });
            e.cpu_secs += p.cpu as f64 / 100.0 * cores * step;
            e.gpu_secs += p.gpu.unwrap_or(0.0) as f64 / 100.0 * step;
            e.disk_bytes += p.disk_per_sec as f64 * step;
            e.last_seen = seen;
            if running.insert(key, ()).is_none() {
                e.run_secs += step;
            }
        }
        self.dirty = true;
        if self.last_save.elapsed().as_secs() >= SAVE_EVERY_SECS {
            self.save();
        }
    }

    pub fn save(&mut self) {
        self.last_save = Instant::now();
        if !self.dirty {
            return;
        }
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Write a temporary file first so a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        if let Ok(bytes) = serde_json::to_vec(&self.history) {
            if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_ok() {
                self.dirty = false;
            }
        }
    }

    pub fn history(&self) -> AppHistory {
        self.history.clone()
    }

    /// Forget everything and start counting again from now.
    pub fn clear(&mut self) {
        self.history = AppHistory { since: now_secs(), apps: HashMap::new() };
        self.dirty = true;
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, name: &str, cpu: f32, disk: u64) -> ProcessRow {
        ProcessRow {
            pid,
            parent_pid: None,
            name: name.into(),
            cpu,
            memory: 0,
            disk_per_sec: disk,
            gpu: Some(50.0),
            status: String::new(),
            start_time: 0,
            protected: false,
            exe: Some(format!("C:\\Apps\\{name}")),
            window_title: None,
            session: None,
            user: None,
            threads: None,
        }
    }

    #[test]
    fn adds_usage_per_app_between_samples() {
        let mut r = Recorder::load(None);
        let rows = vec![proc(10, "a.exe", 25.0, 1000), proc(11, "a.exe", 25.0, 1000), proc(12, "b.exe", 0.0, 0)];
        r.record_rows(10_000, 4, &rows);
        assert!(r.history().apps.is_empty(), "the first sample only sets the clock");
        r.record_rows(12_000, 4, &rows);
        let h = r.history();
        let a = &h.apps["c:\\apps\\a.exe"];
        // 2 processes × 25 % of 4 cores × 2 s = 4 s of CPU time.
        assert!((a.cpu_secs - 4.0).abs() < 1e-6);
        assert!((a.disk_bytes - 4000.0).abs() < 1e-6);
        assert!((a.run_secs - 2.0).abs() < 1e-6, "running time counts once per app");
        assert!((a.gpu_secs - 2.0).abs() < 1e-6);
        // A long gap (sleep) is skipped.
        r.record_rows(60_000, 4, &rows);
        assert!((r.history().apps["c:\\apps\\a.exe"].run_secs - 2.0).abs() < 1e-6);
        r.clear();
        assert!(r.history().apps.is_empty());
    }
}

//! Temperatures, fan speeds and fan control through the bundled hardware
//! helper (LibreHardwareMonitor). The helper is a separate process: if it
//! crashes or is closed, it hands every fan back to the BIOS on its way out.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub sensors: Vec<Sensor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sensor {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: Option<f32>,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub control: Option<ControlInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlInfo {
    pub mode: String,
    pub software: Option<f32>,
    pub min_value: Option<f32>,
    pub max_value: Option<f32>,
}

#[derive(Deserialize)]
struct PollReply {
    hardware: Option<Vec<Hardware>>,
    error: Option<String>,
}

/// How one fan control is driven.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum FanMode {
    /// BIOS / driver default curve.
    Auto,
    Fixed { percent: f32 },
    /// Piecewise-linear curve over a temperature sensor: [[°C, %], ...].
    Curve { sensor: String, points: Vec<[f32; 2]> },
}

/// Duty for a temperature on a curve; flat beyond the ends.
pub fn curve_value(points: &[[f32; 2]], temp: f32) -> f32 {
    let mut pts: Vec<[f32; 2]> = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    match pts.as_slice() {
        [] => 100.0,
        [only] => only[1],
        _ => {
            if temp <= pts[0][0] {
                return pts[0][1];
            }
            for w in pts.windows(2) {
                let ([t0, v0], [t1, v1]) = (w[0], w[1]);
                if temp <= t1 {
                    let f = if t1 > t0 { (temp - t0) / (t1 - t0) } else { 1.0 };
                    return v0 + f * (v1 - v0);
                }
            }
            pts[pts.len() - 1][1]
        }
    }
}

/// Speed up quickly, slow down gently, so fans do not hunt.
pub fn smooth(current: f32, target: f32) -> f32 {
    const UP: f32 = 15.0;
    const DOWN: f32 = 4.0;
    if target > current {
        (current + UP).min(target)
    } else {
        (current - DOWN).max(target)
    }
}

/// Path of the helper to run. .NET Framework cannot load libraries from paths of
/// 260 characters or more, so a helper in a deep folder runs from a copy under
/// %LOCALAPPDATA%\local.taskmanager.app\hwhelper (refreshed when the files change).
pub fn helper_exe(resources: &std::path::Path) -> PathBuf {
    let src = resources.join("hwhelper");
    let exe = src.join("HwHelper.exe");
    let longest = std::fs::read_dir(&src)
        .map(|d| d.flatten().map(|e| e.path().as_os_str().len()).max().unwrap_or(0))
        .unwrap_or(0);
    if longest < 240 {
        return exe;
    }
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return exe };
    let dst = PathBuf::from(base).join("local.taskmanager.app").join("hwhelper");
    if mirror(&src, &dst).is_ok() {
        dst.join("HwHelper.exe")
    } else {
        exe
    }
}

fn mirror(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let from = e.path();
        if !from.is_file() {
            continue;
        }
        let to = dst.join(e.file_name());
        let same = match (std::fs::metadata(&from), std::fs::metadata(&to)) {
            (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() <= b.modified().ok(),
            _ => false,
        };
        if !same {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub struct HwHelper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl HwHelper {
    pub fn start(exe: &PathBuf) -> Result<Self, String> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Could not start the hardware helper: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut stderr = child.stderr.take();
        let mut first = String::new();
        stdout.read_line(&mut first).map_err(|e| e.to_string())?;
        if !first.contains("\"ready\"") {
            let reported = serde_json::from_str::<serde_json::Value>(&first)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from));
            let _ = child.kill();
            let _ = child.wait();
            // A crash before "ready" (for example a missing library) only shows on stderr.
            let crash = stderr.take().and_then(|mut e| {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut e, &mut text).ok()?;
                text.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.trim_start_matches("Unhandled Exception: ").to_string())
            });
            return Err(match (reported, crash) {
                (Some(m), _) => m,
                (None, Some(c)) => format!("The hardware helper did not start: {c}"),
                (None, None) => "The hardware helper did not start.".into(),
            });
        }
        // Nothing reads stderr while it runs; close our end so a write can never block it.
        drop(stderr);
        Ok(Self { child, stdin, stdout })
    }

    fn request(&mut self, line: &str) -> Result<String, String> {
        writeln!(self.stdin, "{line}").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;
        let mut reply = String::new();
        let n = self.stdout.read_line(&mut reply).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("The hardware helper stopped.".into());
        }
        Ok(reply)
    }

    pub fn poll(&mut self) -> Result<Vec<Hardware>, String> {
        let r: PollReply = serde_json::from_str(&self.request("poll")?).map_err(|e| e.to_string())?;
        match (r.hardware, r.error) {
            (Some(h), _) => Ok(h),
            (None, Some(e)) => Err(e),
            _ => Err("Empty reply from the hardware helper.".into()),
        }
    }

    pub fn set(&mut self, control: &str, percent: f32) -> Result<(), String> {
        self.request(&format!("set {control} {percent:.1}")).map(|_| ())
    }

    pub fn default(&mut self, control: &str) -> Result<(), String> {
        self.request(&format!("default {control}")).map(|_| ())
    }
}

impl Drop for HwHelper {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        // Give it a moment to restore the fans, then make sure it is gone.
        for _ in 0..20 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.child.kill();
    }
}

/// Fan modes applied to live sensor readings.
#[derive(Default)]
pub struct FanController {
    /// Last duty sent per control.
    sent: HashMap<String, f32>,
}

impl FanController {
    /// Work out what to send this tick: (control, Some(duty)) to set, (control, None) to release.
    pub fn plan(&mut self, modes: &HashMap<String, FanMode>, hw: &[Hardware]) -> Vec<(String, Option<f32>)> {
        let values: HashMap<&str, f32> = hw
            .iter()
            .flat_map(|h| h.sensors.iter())
            .filter_map(|s| s.value.map(|v| (s.id.as_str(), v)))
            .collect();
        let controls: HashMap<&str, &ControlInfo> = hw
            .iter()
            .flat_map(|h| h.sensors.iter())
            .filter_map(|s| s.control.as_ref().map(|c| (s.id.as_str(), c)))
            .collect();
        let mut out = Vec::new();
        for (id, mode) in modes {
            let Some(ctl) = controls.get(id.as_str()) else { continue };
            let (lo, hi) = (ctl.min_value.unwrap_or(0.0), ctl.max_value.unwrap_or(100.0));
            let target = match mode {
                FanMode::Auto => {
                    if self.sent.remove(id).is_some() || ctl.mode == "Software" {
                        out.push((id.clone(), None));
                    }
                    continue;
                }
                FanMode::Fixed { percent } => *percent,
                // Sensor missing: run the fan flat out rather than guess.
                FanMode::Curve { sensor, points } => values.get(sensor.as_str()).map_or(100.0, |t| curve_value(points, *t)),
            }
            .clamp(lo, hi);
            let current = self.sent.get(id).copied().or(ctl.software).unwrap_or(target);
            let next = if matches!(mode, FanMode::Curve { .. }) { smooth(current, target) } else { target };
            if self.sent.get(id).map_or(true, |s| (s - next).abs() >= 0.5) {
                self.sent.insert(id.clone(), next);
                out.push((id.clone(), Some(next)));
            }
        }
        // Controls no longer configured go back to the BIOS.
        let gone: Vec<String> = self.sent.keys().filter(|k| !modes.contains_key(*k)).cloned().collect();
        for id in gone {
            self.sent.remove(&id);
            out.push((id, None));
        }
        out
    }
}

/// CPU package and GPU core temperatures, for the overlay and summaries.
pub fn key_temps(hw: &[Hardware]) -> (Option<f32>, Option<f32>) {
    let pick = |kind_prefix: &str, prefer: &[&str]| {
        let temps: Vec<&Sensor> = hw
            .iter()
            .filter(|h| h.kind.starts_with(kind_prefix))
            .flat_map(|h| h.sensors.iter())
            .filter(|s| s.kind == "Temperature" && s.value.is_some())
            .collect();
        prefer
            .iter()
            .find_map(|p| temps.iter().find(|s| s.name.contains(p)))
            .or_else(|| temps.first())
            .and_then(|s| s.value)
    };
    (pick("Cpu", &["Package", "Tctl", "Core Average", "Core Max"]), pick("Gpu", &["GPU Core", "Core"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_interpolates_and_clamps() {
        let pts = [[60.0, 50.0], [30.0, 20.0], [80.0, 100.0]];
        assert_eq!(curve_value(&pts, 20.0), 20.0);
        assert_eq!(curve_value(&pts, 45.0), 35.0);
        assert_eq!(curve_value(&pts, 70.0), 75.0);
        assert_eq!(curve_value(&pts, 95.0), 100.0);
        assert_eq!(curve_value(&[], 50.0), 100.0);
    }

    #[test]
    fn smoothing_is_asymmetric() {
        assert_eq!(smooth(30.0, 90.0), 45.0);
        assert_eq!(smooth(90.0, 30.0), 86.0);
        assert_eq!(smooth(40.0, 42.0), 42.0);
    }

    fn hw(temp: Option<f32>) -> Vec<Hardware> {
        vec![Hardware {
            id: "/mb".into(),
            name: "Board".into(),
            kind: "SuperIO".into(),
            sensors: vec![
                Sensor { id: "/t".into(), name: "CPU".into(), kind: "Temperature".into(), value: temp, min: None, max: None, control: None },
                Sensor {
                    id: "/c1".into(),
                    name: "Fan #1".into(),
                    kind: "Control".into(),
                    value: Some(40.0),
                    min: None,
                    max: None,
                    control: Some(ControlInfo { mode: "Default".into(), software: None, min_value: Some(0.0), max_value: Some(100.0) }),
                },
            ],
        }]
    }

    #[test]
    fn controller_plans_sets_failsafe_and_release() {
        let mut c = FanController::default();
        let mut modes = HashMap::new();
        modes.insert("/c1".to_string(), FanMode::Curve { sensor: "/t".into(), points: vec![[30.0, 30.0], [70.0, 100.0]] });
        // First tick has no previous duty: goes straight to the curve value.
        assert_eq!(c.plan(&modes, &hw(Some(50.0))), vec![("/c1".to_string(), Some(65.0))]);
        // Sensor lost: ramps toward 100%.
        assert_eq!(c.plan(&modes, &hw(None)), vec![("/c1".to_string(), Some(80.0))]);
        // Nothing changes when at target.
        modes.insert("/c1".to_string(), FanMode::Fixed { percent: 80.0 });
        assert!(c.plan(&modes, &hw(Some(50.0))).is_empty());
        // Removing the mode releases the fan.
        modes.clear();
        assert_eq!(c.plan(&modes, &hw(Some(50.0))), vec![("/c1".to_string(), None)]);
    }
}

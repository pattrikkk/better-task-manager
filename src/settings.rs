//! User settings, stored as JSON in the app's config folder.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::hw::FanMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverlaySettings {
    /// Shown when the app starts.
    pub visible: bool,
    pub hotkey: String,
    /// topLeft | topRight | bottomLeft | bottomRight
    pub position: String,
    /// fps, fpsLow, frametime, frameGraph, cpu, cpuTemp, cpuClock, gpu, gpuTemp, vram, ram, net, time
    pub metrics: Vec<String>,
    pub opacity: f32,
    pub scale: f32,
    /// list | bar
    pub layout: String,
    /// Colors as #rrggbb.
    pub background: String,
    pub value_color: String,
    pub label_color: String,
    /// FPS and the frame-time graph.
    pub accent_color: String,
    /// Temperatures.
    pub warn_color: String,
    /// compact | normal | roomy
    pub spacing: String,
    /// The game's name next to FPS.
    pub show_app: bool,
    /// Background opacity, 0 (none, only the text) to 1.
    pub background_opacity: f32,
    /// Dark outline around the text (for a see-through background).
    pub text_outline: bool,
}

impl OverlaySettings {
    /// Back to the default look, keeping what is shown, where and the shortcut.
    pub fn reset_look(&mut self) {
        let d = Self::default();
        self.background = d.background;
        self.value_color = d.value_color;
        self.label_color = d.label_color;
        self.accent_color = d.accent_color;
        self.warn_color = d.warn_color;
        self.spacing = d.spacing;
        self.background_opacity = d.background_opacity;
        self.text_outline = d.text_outline;
        self.opacity = d.opacity;
        self.scale = d.scale;
    }
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            visible: false,
            hotkey: "Ctrl+Shift+O".into(),
            position: "topLeft".into(),
            metrics: ["fps", "cpu", "cpuTemp", "gpu", "gpuTemp", "ram"].map(String::from).to_vec(),
            opacity: 0.85,
            scale: 1.0,
            layout: "list".into(),
            background: "#0a0a0c".into(),
            value_color: "#f5f5f7".into(),
            label_color: "#a1a1a6".into(),
            accent_color: "#3fb950".into(),
            warn_color: "#fbb315".into(),
            spacing: "normal".into(),
            show_app: true,
            background_opacity: 1.0,
            text_outline: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub overlay: OverlaySettings,
    /// Fan control id -> mode. Missing = BIOS default.
    pub fans: HashMap<String, FanMode>,
    pub always_on_top: bool,
    pub update_ms: u64,
    /// Closing the window keeps Task Manager running in the tray
    /// (fan curves, network limits and the overlay keep working).
    pub run_in_background: bool,
    /// Fans controlled together: the group's mode overrides each member's own.
    pub fan_groups: Vec<FanGroup>,
    /// Look for a newer release on GitHub when Task Manager starts.
    pub check_updates: bool,
    /// Fans page: leave out fans that report no speed and nothing controls.
    pub hide_inactive_fans: bool,
    /// Names the user gave fan controls (the chip only knows "Fan #2").
    pub fan_names: HashMap<String, String>,
    /// Interface language code; "" follows Windows.
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FanGroup {
    pub id: String,
    pub name: String,
    /// Fan control ids.
    pub members: Vec<String>,
    pub mode: FanMode,
}

impl Settings {
    /// The mode each control runs in: its group's, else its own. Auto is left out.
    pub fn effective_fans(&self) -> HashMap<String, FanMode> {
        let mut out = self.fans.clone();
        for g in &self.fan_groups {
            for m in &g.members {
                if g.mode == FanMode::Auto {
                    out.remove(m);
                } else {
                    out.insert(m.clone(), g.mode.clone());
                }
            }
        }
        out
    }

    pub fn group_of(&self, control: &str) -> Option<&FanGroup> {
        self.fan_groups.iter().find(|g| g.members.iter().any(|m| m == control))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            overlay: OverlaySettings::default(),
            fans: HashMap::new(), always_on_top: false,
            update_ms: 1000,
            run_in_background: true,
            fan_groups: Vec::new(),
            check_updates: true,
            hide_inactive_fans: false,
            fan_names: HashMap::new(),
            language: String::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &PathBuf) -> Self {
        std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &PathBuf) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_missing_fields() {
        let dir = std::env::temp_dir().join(format!("tm-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.fans.insert("/c".into(), FanMode::Fixed { percent: 40.0 });
        s.save(&path).unwrap();
        let back = Settings::load(&path);
        assert_eq!(back.fans["/c"], FanMode::Fixed { percent: 40.0 });
        std::fs::write(&path, r#"{"alwaysOnTop":true}"#).unwrap();
        let partial = Settings::load(&path);
        assert!(partial.always_on_top);
        assert_eq!(partial.overlay.hotkey, "Ctrl+Shift+O");
        let _ = std::fs::remove_dir_all(dir);
    }
}

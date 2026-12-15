//! Startup apps: Run registry keys and Startup folders, enabled/disabled the
//! same way Windows does it (Explorer\StartupApproved), so the Windows Settings
//! app and Task Manager agree with us.

use serde::Serialize;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY};
use winreg::{RegKey, RegValue};

use super::Wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupItem {
    /// Stable id: "<source>|<name>".
    pub id: String,
    pub name: String,
    pub command: String,
    /// Executable (or shortcut) used for the icon and publisher.
    pub path: Option<String>,
    pub publisher: String,
    pub enabled: bool,
    pub source: String,
}

#[derive(Clone, Copy)]
enum Source {
    UserRun,
    MachineRun,
    MachineRun32,
    UserFolder,
    MachineFolder,
}

impl Source {
    fn all() -> [Source; 5] {
        [Source::UserRun, Source::MachineRun, Source::MachineRun32, Source::UserFolder, Source::MachineFolder]
    }
    fn tag(self) -> &'static str {
        match self {
            Source::UserRun => "HKCU Run",
            Source::MachineRun => "HKLM Run",
            Source::MachineRun32 => "HKLM Run (32-bit)",
            Source::UserFolder => "Startup folder",
            Source::MachineFolder => "Startup folder (all users)",
        }
    }
    fn from_tag(t: &str) -> Option<Source> {
        Source::all().into_iter().find(|s| s.tag() == t)
    }
    fn hive(self) -> RegKey {
        match self {
            Source::UserRun | Source::UserFolder => RegKey::predef(HKEY_CURRENT_USER),
            _ => RegKey::predef(HKEY_LOCAL_MACHINE),
        }
    }
    fn approved_key(self) -> String {
        match self {
            Source::UserRun | Source::MachineRun => format!(r"{APPROVED}\Run"),
            Source::MachineRun32 => format!(r"{APPROVED}\Run32"),
            Source::UserFolder | Source::MachineFolder => format!(r"{APPROVED}\StartupFolder"),
        }
    }
}

/// Enabled unless StartupApproved holds an odd first byte (0x03 / 0x07).
pub fn is_enabled(approved: Option<&[u8]>) -> bool {
    approved.and_then(|b| b.first()).map_or(true, |b| b & 1 == 0)
}

/// Executable path from a command line (quoted or bare).
pub fn exe_from_command(cmd: &str) -> Option<String> {
    let c = cmd.trim();
    let path = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next()?.to_string()
    } else {
        let lower = c.to_ascii_lowercase();
        match lower.find(".exe") {
            Some(i) => c[..i + 4].to_string(),
            None => c.split_whitespace().next()?.to_string(),
        }
    };
    let expanded = expand_env(&path);
    (!expanded.is_empty()).then_some(expanded)
}

fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) => {
                let var = &after[..b];
                out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
                rest = &after[b + 1..];
            }
            None => {
                out.push_str(&rest[a..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn approved_value(src: Source, name: &str) -> Option<Vec<u8>> {
    src.hive()
        .open_subkey_with_flags(src.approved_key(), KEY_READ | KEY_WOW64_64KEY)
        .ok()?
        .get_raw_value(name)
        .ok()
        .map(|v| v.bytes)
}

fn startup_folder(src: Source) -> Option<std::path::PathBuf> {
    let base = match src {
        Source::UserFolder => std::env::var("APPDATA").ok()?,
        Source::MachineFolder => std::env::var("ProgramData").ok()?,
        _ => return None,
    };
    Some(std::path::Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}

/// CompanyName from an executable's version resource.
pub fn publisher(path: &str) -> String {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let w = Wide::new(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(w.pcwstr(), None);
        if size == 0 {
            return String::new();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(w.pcwstr(), None, size, data.as_mut_ptr() as *mut _).is_err() {
            return String::new();
        }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let tr = Wide::new(r"\VarFileInfo\Translation");
        let mut lang = "040904B0".to_string();
        if VerQueryValueW(data.as_ptr() as *const _, tr.pcwstr(), &mut ptr, &mut len).as_bool() && len >= 4 {
            let p = ptr as *const u16;
            lang = format!("{:04X}{:04X}", *p, *p.add(1));
        }
        let q = Wide::new(&format!(r"\StringFileInfo\{lang}\CompanyName"));
        if VerQueryValueW(data.as_ptr() as *const _, q.pcwstr(), &mut ptr, &mut len).as_bool() && len > 0 {
            return super::from_pwstr(ptr as *const u16).trim().to_string();
        }
        let _ = PCWSTR::null();
        String::new()
    }
}

pub fn list() -> Vec<StartupItem> {
    let mut out = Vec::new();
    for src in Source::all() {
        match src {
            Source::UserRun | Source::MachineRun | Source::MachineRun32 => {
                let path = if matches!(src, Source::MachineRun32) { RUN32 } else { RUN };
                let Ok(key) = src.hive().open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY) else { continue };
                for (name, value) in key.enum_values().flatten() {
                    let command: String =
                        winreg::types::FromRegValue::from_reg_value(&value).unwrap_or_default();
                    if command.trim().is_empty() {
                        continue; // an empty (Default) value starts nothing
                    }
                    let exe = exe_from_command(&command);
                    // The unnamed (Default) value: show the program's file name.
                    let display = if name.is_empty() {
                        exe.as_deref()
                            .and_then(|e| std::path::Path::new(e).file_stem())
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "(Default)".into())
                    } else {
                        name.clone()
                    };
                    out.push(StartupItem {
                        id: format!("{}|{}", src.tag(), name),
                        enabled: is_enabled(approved_value(src, &name).as_deref()),
                        publisher: exe.as_deref().map(publisher).unwrap_or_default(),
                        path: exe,
                        name: display,
                        command,
                        source: src.tag().into(),
                    });
                }
            }
            Source::UserFolder | Source::MachineFolder => {
                let Some(dir) = startup_folder(src) else { continue };
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let file = e.file_name().to_string_lossy().to_string();
                    if file.eq_ignore_ascii_case("desktop.ini") {
                        continue;
                    }
                    let full = e.path().display().to_string();
                    let display = file.trim_end_matches(".lnk").trim_end_matches(".url").to_string();
                    out.push(StartupItem {
                        id: format!("{}|{}", src.tag(), file),
                        enabled: is_enabled(approved_value(src, &file).as_deref()),
                        publisher: String::new(),
                        path: Some(full.clone()),
                        name: display,
                        command: full,
                        source: src.tag().into(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    let (tag, name) = id.split_once('|').ok_or("Unknown startup item.")?;
    let src = Source::from_tag(tag).ok_or("Unknown startup item.")?;
    let (key, _) = src
        .hive()
        .create_subkey_with_flags(src.approved_key(), KEY_SET_VALUE | KEY_WOW64_64KEY)
        .map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; 12];
    if enabled {
        bytes[0] = 0x02;
    } else {
        bytes[0] = 0x03;
        // FILETIME of when it was disabled, as Windows records it.
        let ft = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_nanos() / 100) as u64 + 116_444_736_000_000_000)
            .unwrap_or(0);
        bytes[4..12].copy_from_slice(&ft.to_le_bytes());
    }
    key.set_raw_value(name, &RegValue { bytes, vtype: winreg::enums::RegType::REG_BINARY })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_bytes() {
        assert!(is_enabled(None));
        assert!(is_enabled(Some(&[2, 0, 0])));
        assert!(is_enabled(Some(&[6])));
        assert!(!is_enabled(Some(&[3, 0])));
        assert!(!is_enabled(Some(&[7])));
    }

    #[test]
    fn exe_paths_from_commands() {
        assert_eq!(exe_from_command(r#""C:\A B\app.exe" --min"#).as_deref(), Some(r"C:\A B\app.exe"));
        assert_eq!(exe_from_command(r"C:\Tools\x.exe /s").as_deref(), Some(r"C:\Tools\x.exe"));
        std::env::set_var("TM_TEST_DIR", r"C:\T");
        assert_eq!(exe_from_command(r"%TM_TEST_DIR%\y.exe").as_deref(), Some(r"C:\T\y.exe"));
    }

    #[test]
    fn lists_without_error() {
        let _ = list();
    }
}

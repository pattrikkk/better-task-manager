//! "Run at startup" for Task Manager itself.
//!
//! The installed app runs as administrator, and Windows skips Run-key entries
//! that need elevation at sign-in, so an elevated copy registers a scheduled
//! task that starts at sign-in with highest privileges (no UAC prompt). A copy
//! without administrator rights falls back to the per-user Run key.

use std::os::windows::process::CommandExt;
use std::process::Command;

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
use winreg::RegKey;

const TASK: &str = "Task Manager (better-task-manager)";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "BetterTaskManager";
const NO_WINDOW: u32 = 0x0800_0000;

/// Started at sign-in: stay in the notification area instead of opening the window.
pub const BACKGROUND_ARG: &str = "--background";

fn schtasks(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("schtasks.exe").args(args).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())
}

fn task_exists() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_ok_and(|o| o.status.success())
}

fn run_key_exists() -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_READ).is_ok_and(|k| k.get_value::<String, _>(VALUE).is_ok())
}

pub fn enabled() -> bool {
    task_exists() || run_key_exists()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Task definition: at this user's sign-in, highest privileges, no time limit,
/// also on battery.
fn task_xml(exe: &str, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Task Manager in the notification area when you sign in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT5S</Delay></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>{BACKGROUND_ARG}</Arguments></Exec></Actions>
</Task>"#,
        exe = xml_escape(exe),
        user = xml_escape(user),
    )
}

pub fn set(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().to_string();
    // Clear both kinds first so a copy that moved, or lost or gained
    // administrator rights, leaves nothing stale behind.
    if task_exists() {
        let o = schtasks(&["/Delete", "/TN", TASK, "/F"])?;
        if !o.status.success() && on {
            return Err(format!("Could not replace the startup task: {}", String::from_utf8_lossy(&o.stderr).trim()));
        }
    }
    if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN, KEY_SET_VALUE) {
        let _ = k.delete_value(VALUE);
    }
    if !on {
        return if task_exists() { Err("Removing the startup task needs administrator rights.".into()) } else { Ok(()) };
    }
    if super::proc::is_elevated() {
        let user = std::env::var("USERDOMAIN").ok().zip(std::env::var("USERNAME").ok()).map(|(d, u)| format!("{d}\\{u}")).unwrap_or_default();
        // schtasks reads task XML as UTF-16 with a byte-order mark.
        let mut bytes = vec![0xFF, 0xFE];
        for u in task_xml(&exe, &user).encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let path = std::env::temp_dir().join("taskmanager-startup.xml");
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        let o = schtasks(&["/Create", "/TN", TASK, "/XML", &path.to_string_lossy(), "/F"]);
        let _ = std::fs::remove_file(&path);
        let o = o?;
        if !o.status.success() {
            return Err(format!("Could not create the startup task: {}", String::from_utf8_lossy(&o.stderr).trim()));
        }
        Ok(())
    } else {
        let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN).map_err(|e| e.to_string())?;
        k.set_value(VALUE, &format!("\"{exe}\" {BACKGROUND_ARG}")).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn task_xml_is_escaped() {
        let x = super::task_xml(r"C:\A & B\task-manager.exe", r"PC\me");
        assert!(x.contains(r"C:\A &amp; B\task-manager.exe"));
        assert!(x.contains("<Arguments>--background</Arguments>"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }
}

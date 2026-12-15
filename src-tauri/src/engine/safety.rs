//! Rules for which processes Task Manager refuses to terminate.
//!
//! The interface shows these rules but never enforces them: every termination
//! request is checked here, in Rust, against the live process table.

/// Processes whose termination crashes, logs off or destabilises Windows.
const CRITICAL: &[&str] = &[
    "system",
    "system idle process",
    "idle",
    "registry",
    "memory compression",
    "secure system",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "spoolsv.exe",
    "msmpeng.exe",
    "audiodg.exe",
];

/// Why a process must not be terminated, or `None` when it may be.
pub fn protection_reason(pid: u32, name: &str, self_pid: u32) -> Option<&'static str> {
    if pid == 0 || pid == 4 {
        return Some("Kernel process. Windows cannot run without it.");
    }
    if pid == self_pid {
        return Some("This is Task Manager itself.");
    }
    let lower = name.trim().to_ascii_lowercase();
    if CRITICAL.contains(&lower.as_str()) {
        return Some("Critical Windows process. Ending it can crash or sign out the system.");
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
pub enum KillError {
    NotFound,
    /// The PID now belongs to a different process than the one the user chose.
    Recycled,
    Protected(&'static str),
    Denied,
}

impl std::fmt::Display for KillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KillError::NotFound => write!(f, "The process has already exited."),
            KillError::Recycled => write!(
                f,
                "That process exited and its ID now belongs to another process. Nothing was ended."
            ),
            KillError::Protected(why) => write!(f, "Task Manager will not touch this process. {why}"),
            KillError::Denied => write!(
                f,
                "Windows denied access. The process may belong to another user or need administrator rights."
            ),
        }
    }
}

/// Check a termination request against what is running now.
pub fn check_kill(
    pid: u32,
    expected_start: u64,
    current: Option<(&str, u64)>,
    self_pid: u32,
) -> Result<(), KillError> {
    let (name, start) = current.ok_or(KillError::NotFound)?;
    if start != expected_start {
        return Err(KillError::Recycled);
    }
    if let Some(why) = protection_reason(pid, name, self_pid) {
        return Err(KillError::Protected(why));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_and_self_are_protected() {
        assert!(protection_reason(0, "Idle", 99).is_some());
        assert!(protection_reason(4, "System", 99).is_some());
        assert!(protection_reason(99, "task-manager.exe", 99).is_some());
    }

    #[test]
    fn critical_names_match_case_insensitively() {
        assert!(protection_reason(700, "CSRSS.EXE", 1).is_some());
        assert!(protection_reason(700, " lsass.exe ", 1).is_some());
        assert!(protection_reason(700, "notepad.exe", 1).is_none());
    }

    #[test]
    fn kill_check_rejects_recycled_pid() {
        assert_eq!(check_kill(42, 100, Some(("notepad.exe", 200)), 1), Err(KillError::Recycled));
        assert_eq!(check_kill(42, 100, None, 1), Err(KillError::NotFound));
        assert_eq!(check_kill(42, 100, Some(("notepad.exe", 100)), 1), Ok(()));
        assert!(matches!(
            check_kill(42, 100, Some(("winlogon.exe", 100)), 1),
            Err(KillError::Protected(_))
        ));
    }
}

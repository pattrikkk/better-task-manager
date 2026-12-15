//! Looks for a newer release on GitHub.

use std::os::windows::process::CommandExt;
use std::process::Command;

pub const RELEASES: &str = "https://github.com/pattrikkk/better-task-manager/releases";
const LATEST: &str = "https://api.github.com/repos/pattrikkk/better-task-manager/releases/latest";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// "v0.3.10" -> [0, 3, 10]; anything else after the numbers is ignored.
fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (a, b) = (parts(candidate), parts(current));
    let n = a.len().max(b.len());
    let get = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    (0..n).map(|i| get(&a, i).cmp(&get(&b, i))).find(|o| o.is_ne()) == Some(std::cmp::Ordering::Greater)
}

/// The latest published release. Uses Windows' own curl.exe, so the app needs
/// no HTTP or TLS library of its own.
pub fn latest() -> Result<Release, String> {
    let out = Command::new("curl.exe")
        .args(["-s", "-f", "-m", "15", "-H", "Accept: application/vnd.github+json", "-A", "TaskManager-update-check", LATEST])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    if !out.status.success() {
        return Err("Could not reach GitHub to check for updates.".into());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let version = v["tag_name"].as_str().ok_or("GitHub did not say which version is the latest.")?.trim_start_matches('v').to_string();
    let url = v["html_url"].as_str().unwrap_or(RELEASES).to_string();
    Ok(Release { version, url })
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("v0.3.10", "0.3.9"));
        assert!(is_newer("0.4.0", "0.3.8"));
        assert!(!is_newer("v0.3.8", "0.3.8"));
        assert!(!is_newer("0.3.7", "0.3.8"));
        assert!(is_newer("1.0", "0.9.9"));
    }
}

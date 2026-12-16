//! Looks for a newer release on GitHub and installs it in place.
//!
//! Installing: download the release zip with Windows' curl.exe, check its size
//! and the SHA-256 digest GitHub publishes for it, unpack it with Windows'
//! tar.exe, then swap the changed files into the app folder. Files in use (the
//! running exe, a running sensor helper) cannot be overwritten but can be
//! renamed, so each old file is renamed to `*.tm-old` first and removed on the
//! next start. Any failure puts the old files back.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const RELEASES: &str = "https://github.com/pattrikkk/better-task-manager/releases";
const LATEST: &str = "https://api.github.com/repos/pattrikkk/better-task-manager/releases/latest";

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// Release page, for "What's new".
    pub url: String,
    /// The release zip, if the release has one.
    pub asset: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub url: String,
    pub size: u64,
    /// Lowercase hex SHA-256 from GitHub's `digest` field ("sha256:…").
    pub sha256: Option<String>,
}

/// Command-line flag of a copy started by an update: `--after-update <pid>`.
pub const AFTER_UPDATE_ARG: &str = "--after-update";
const OLD_SUFFIX: &str = ".tm-old";
const NO_WINDOW: u32 = 0x0800_0000;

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
/// TM_UPDATE_FEED replaces the GitHub address (a file:// URL in tests).
pub fn latest() -> Result<Release, String> {
    let feed = std::env::var("TM_UPDATE_FEED").unwrap_or_else(|_| LATEST.into());
    let out = Command::new("curl.exe")
        .args(["-s", "-f", "-m", "15", "-H", "Accept: application/vnd.github+json", "-A", "TaskManager-update-check", &feed])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("Could not check for updates: {e}"))?;
    if !out.status.success() {
        return Err("Could not reach GitHub to check for updates.".into());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let version = v["tag_name"].as_str().ok_or("GitHub did not say which version is the latest.")?.trim_start_matches('v').to_string();
    let url = v["html_url"].as_str().unwrap_or(RELEASES).to_string();
    let asset = v["assets"].as_array().and_then(|list| {
        list.iter().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("TaskManager-") && n.ends_with(".zip")))
    });
    let asset = asset.and_then(|a| {
        Some(Asset {
            url: a["browser_download_url"].as_str()?.to_string(),
            size: a["size"].as_u64().unwrap_or(0),
            sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|d| d.to_ascii_lowercase()),
        })
    });
    Ok(Release { version, url, asset })
}

/// Folder the running copy was started from.
pub fn app_dir() -> Result<PathBuf, String> {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).ok_or_else(|| "Could not find the Task Manager folder.".into())
}

/// Only a copy unpacked from a release zip (exe next to resources\) is updated
/// in place; a development build is not.
pub fn can_install() -> bool {
    app_dir().is_ok_and(|d| d.join("resources").join("hwhelper").is_dir())
}

/// Download, check and install `rel` over the running copy. `progress` gets the
/// downloaded share (0..1) while downloading. Returns once the new files are in
/// place; the caller then restarts with [`restart`].
pub fn install(rel: &Release, progress: impl Fn(f32)) -> Result<(), String> {
    let asset = rel.asset.as_ref().ok_or("This release has no download for Windows.")?;
    let app = app_dir()?;
    if !can_install() {
        return Err("This copy of Task Manager is not an installed release, so it cannot update itself.".into());
    }
    let work = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("local.taskmanager.app").join("update");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("Could not prepare the update: {e}"))?;
    let result = (|| {
        let zip = work.join("update.zip");
        download(asset, &zip, &progress)?;
        progress(1.0);
        verify(asset, &zip)?;
        let unpacked = work.join("files");
        unpack(&zip, &unpacked)?;
        let root = find_root(&unpacked).ok_or("The download does not contain Task Manager.")?;
        replace_files(&root, &app)
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn download(asset: &Asset, to: &Path, progress: &impl Fn(f32)) -> Result<(), String> {
    let mut child = Command::new("curl.exe")
        .args(["-s", "-f", "-L", "-m", "900", "-A", "TaskManager-update", "-o"])
        .arg(to)
        .arg(&asset.url)
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Could not start the download: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("The download failed. Check the internet connection and try again.".into()),
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        if asset.size > 0 {
            let got = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
            progress((got as f32 / asset.size as f32).min(1.0));
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}

fn verify(asset: &Asset, zip: &Path) -> Result<(), String> {
    let data = std::fs::read(zip).map_err(|e| e.to_string())?;
    if asset.size > 0 && data.len() as u64 != asset.size {
        return Err("The download is incomplete. Try again.".into());
    }
    if let Some(expected) = &asset.sha256 {
        if sha256_hex(&data)? != *expected {
            return Err("The download does not match the release published on GitHub, so it was not installed.".into());
        }
    }
    Ok(())
}

pub fn sha256_hex(data: &[u8]) -> Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    if status.is_err() {
        return Err(format!("Could not check the download (0x{:08x}).", status.0));
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

fn unpack(zip: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let tar = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join(r"System32\tar.exe");
    let out = Command::new(tar).arg("-xf").arg(zip).arg("-C").arg(to).creation_flags(NO_WINDOW).output().map_err(|e| format!("Could not unpack the update: {e}"))?;
    if !out.status.success() {
        return Err(format!("Could not unpack the update: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

/// The folder in the zip that holds task-manager.exe (the zip has one top folder).
fn find_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("task-manager.exe").is_file() {
        return Some(dir.to_path_buf());
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| {
        let p = e.path();
        p.join("task-manager.exe").is_file().then_some(p)
    })
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

fn old_name(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(format!(".{}{OLD_SUFFIX}", std::process::id()));
    PathBuf::from(s)
}

/// Copy every file of `new` into `app` that differs, renaming the old one
/// aside first. All or nothing: on an error the old files come back.
pub fn replace_files(new: &Path, app: &Path) -> Result<(), String> {
    let changed: Vec<PathBuf> = files_under(new)
        .into_iter()
        .filter(|rel| {
            let (a, b) = (new.join(rel), app.join(rel));
            match (std::fs::metadata(&a), std::fs::metadata(&b)) {
                (Ok(ma), Ok(mb)) if ma.len() == mb.len() => std::fs::read(&a).ok() != std::fs::read(&b).ok(),
                _ => true,
            }
        })
        .collect();
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut written: Vec<PathBuf> = Vec::new();
    let mut step = || -> Result<(), String> {
        for rel in &changed {
            let dest = app.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            if dest.exists() {
                let aside = old_name(&dest);
                let _ = std::fs::remove_file(&aside);
                std::fs::rename(&dest, &aside).map_err(|e| format!("{}: {e}", dest.display()))?;
                moved.push((dest.clone(), aside));
            }
            std::fs::copy(new.join(rel), &dest).map_err(|e| format!("{}: {e}", dest.display()))?;
            written.push(dest);
        }
        Ok(())
    };
    if let Err(e) = step() {
        for w in &written {
            let _ = std::fs::remove_file(w);
        }
        for (dest, aside) in moved.iter().rev() {
            let _ = std::fs::rename(aside, dest);
        }
        return Err(format!("Could not install the update, nothing was changed. {e}"));
    }
    Ok(())
}

/// Remove the `*.tm-old` files a previous update left behind (they were in use then).
pub fn clean_up_old_files() {
    let Ok(app) = app_dir() else { return };
    if !can_install() {
        return;
    }
    for rel in files_under(&app) {
        if rel.to_string_lossy().ends_with(OLD_SUFFIX) {
            let _ = std::fs::remove_file(app.join(rel));
        }
    }
}

/// Start the freshly installed copy. It waits for this process to end before
/// taking over, so call this right before exiting.
pub fn restart(background: bool) -> Result<(), String> {
    let exe = app_dir()?.join("task-manager.exe");
    let mut cmd = Command::new(exe);
    cmd.arg(AFTER_UPDATE_ARG).arg(std::process::id().to_string());
    if background {
        cmd.arg(crate::win::autostart::BACKGROUND_ARG);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("Could not start the new version: {e}"))
}

/// In a copy started by [`restart`]: wait (up to 30 s) for the old one to exit,
/// so the single-instance check and the tray icon are free.
pub fn wait_for_previous() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let Some(pid) = args.iter().position(|a| a == AFTER_UPDATE_ARG).and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, 30_000);
            let _ = CloseHandle(h);
        }
    }
    UPDATED.store(true, std::sync::atomic::Ordering::SeqCst);
    true
}

/// This copy was started by an update (show "Updated to …" once).
pub static UPDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set after a successful install: start the new copy once this one has shut down.
pub static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    use super::{is_newer, replace_files, sha256_hex};

    #[test]
    fn sha256_of_abc() {
        assert_eq!(sha256_hex(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn replace_swaps_changed_files_and_keeps_the_rest() {
        let base = std::env::temp_dir().join(format!("tm-update-test-{}", std::process::id()));
        let (new, app) = (base.join("new"), base.join("app"));
        let _ = std::fs::remove_dir_all(&base);
        for d in [new.join("resources"), app.join("resources")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(new.join("task-manager.exe"), "v2").unwrap();
        std::fs::write(new.join("resources").join("same.dll"), "same").unwrap();
        std::fs::write(new.join("resources").join("added.txt"), "new").unwrap();
        std::fs::write(app.join("task-manager.exe"), "v1").unwrap();
        std::fs::write(app.join("resources").join("same.dll"), "same").unwrap();
        std::fs::write(app.join("mine.txt"), "user file").unwrap();
        replace_files(&new, &app).unwrap();
        assert_eq!(std::fs::read_to_string(app.join("task-manager.exe")).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(app.join("resources").join("added.txt")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(app.join("mine.txt")).unwrap(), "user file");
        // The old exe was set aside, the unchanged dll was not touched.
        let aside: Vec<_> = std::fs::read_dir(&app).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tm-old")).collect();
        assert_eq!(aside.len(), 1);
        assert!(!std::fs::read_dir(app.join("resources")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tm-old")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("v0.3.10", "0.3.9"));
        assert!(is_newer("0.4.0", "0.3.8"));
        assert!(!is_newer("v0.3.8", "0.3.8"));
        assert!(!is_newer("0.3.7", "0.3.8"));
        assert!(is_newer("1.0", "0.9.9"));
    }
}

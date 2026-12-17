//! Process controls beyond terminate: priority, efficiency mode, suspend,
//! plus per-process facts sysinfo does not give (windows, session, owner).

use std::collections::{HashMap, HashSet};
use std::mem::size_of;

use serde::Serialize;
use windows::core::{BOOL, PCSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, TokenUser, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetPriorityClass, GetProcessInformation, OpenProcess, OpenProcessToken, ProcessPowerThrottling,
    SetPriorityClass, SetProcessInformation, ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS,
    HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS,
    PROCESS_CREATION_FLAGS, PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SUSPEND_RESUME, REALTIME_PRIORITY_CLASS,
};
use windows::Win32::UI::Shell::{SHObjectProperties, ShellExecuteW, SHOP_FILEPATH};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongW, InternalGetWindowText,
    GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, SW_SHOWNORMAL, WS_EX_TOOLWINDOW,
};

use super::{describe, OwnedHandle, Wide};

/// The CPUs a process may run on, and the CPUs that exist (bit masks).
pub fn get_affinity(pid: u32) -> Result<(usize, usize), String> {
    use windows::Win32::System::Threading::GetProcessAffinityMask;
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let (mut process, mut system) = (0usize, 0usize);
    unsafe { GetProcessAffinityMask(h.0, &mut process, &mut system) }.map_err(|e| describe(&e))?;
    Ok((process, system))
}

pub fn set_affinity(pid: u32, mask: usize) -> Result<(), String> {
    use windows::Win32::System::Threading::SetProcessAffinityMask;
    if mask == 0 {
        return Err("Pick at least one CPU.".into());
    }
    let h = open(pid, PROCESS_SET_INFORMATION)?;
    unsafe { SetProcessAffinityMask(h.0, mask) }.map_err(|e| describe(&e))
}

/// Write a full memory dump of a process to `path`, as Windows Task
/// Manager's "Create memory dump file" does.
pub fn write_dump(pid: u32, path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::Diagnostics::Debug::{
        MiniDumpWithFullMemory, MiniDumpWithFullMemoryInfo, MiniDumpWithHandleData, MiniDumpWithThreadInfo,
        MiniDumpWithUnloadedModules, MiniDumpWriteDump,
    };
    use windows::Win32::System::Threading::{PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
    let h = open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE)?;
    let kind = MiniDumpWithFullMemory
        | MiniDumpWithHandleData
        | MiniDumpWithUnloadedModules
        | MiniDumpWithFullMemoryInfo
        | MiniDumpWithThreadInfo;
    // A process that frees memory while it is being read fails the dump
    // ("only part of a ReadProcessMemory request was completed"); try again.
    let mut error = String::new();
    for attempt in 1..=4 {
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let r = unsafe { MiniDumpWriteDump(h.0, pid, HANDLE(file.as_raw_handle()), kind, None, None, None) };
        drop(file);
        match r {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(path);
                error = describe(&e);
                std::thread::sleep(std::time::Duration::from_millis(150 * attempt));
            }
        }
    }
    Err(error)
}

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<OwnedHandle, String> {
    unsafe { OpenProcess(access, false, pid) }.map(OwnedHandle).map_err(|e| describe(&e))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Priority {
    Realtime,
    High,
    AboveNormal,
    Normal,
    BelowNormal,
    Low,
}

impl Priority {
    fn class(self) -> PROCESS_CREATION_FLAGS {
        match self {
            Priority::Realtime => REALTIME_PRIORITY_CLASS,
            Priority::High => HIGH_PRIORITY_CLASS,
            Priority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            Priority::Normal => NORMAL_PRIORITY_CLASS,
            Priority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            Priority::Low => IDLE_PRIORITY_CLASS,
        }
    }

    fn from_class(c: u32) -> Option<Self> {
        [
            Priority::Realtime,
            Priority::High,
            Priority::AboveNormal,
            Priority::Normal,
            Priority::BelowNormal,
            Priority::Low,
        ]
        .into_iter()
        .find(|p| p.class().0 == c)
    }
}

pub fn get_priority(pid: u32) -> Option<Priority> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    Priority::from_class(unsafe { GetPriorityClass(h.0) })
}

pub fn set_priority(pid: u32, p: Priority) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION)?;
    unsafe { SetPriorityClass(h.0, p.class()) }.map_err(|e| describe(&e))
}

/// Efficiency mode = EcoQoS execution-speed throttling + low priority,
/// which is what Windows Task Manager's toggle does.
pub fn set_efficiency(pid: u32, on: bool) -> Result<(), String> {
    let h = open(pid, PROCESS_SET_INFORMATION)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        SetProcessInformation(
            h.0,
            ProcessPowerThrottling,
            &state as *const _ as *const _,
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
        .map_err(|e| describe(&e))?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(|e| describe(&e))
    }
}

pub fn get_efficiency(pid: u32) -> bool {
    let Ok(h) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ..Default::default()
    };
    unsafe {
        GetProcessInformation(
            h.0,
            ProcessPowerThrottling,
            &mut state as *mut _ as *mut _,
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
        .is_ok()
            && state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
    }
}

type NtProcFn = unsafe extern "system" fn(HANDLE) -> i32;

fn nt_fn(name: &[u8]) -> Option<NtProcFn> {
    let ntdll = Wide::new("ntdll.dll");
    unsafe {
        let m = GetModuleHandleW(ntdll.pcwstr()).ok()?;
        GetProcAddress(m, PCSTR(name.as_ptr())).map(|f| std::mem::transmute::<_, NtProcFn>(f))
    }
}

type NtQuerySystemInformationFn = unsafe extern "system" fn(u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;

/// Private working set of every process, the "Memory" Windows Task Manager
/// shows: memory only that process uses, without shared DLLs. One call
/// (SystemProcessInformation) covers all processes.
pub fn private_working_sets() -> HashMap<u32, u64> {
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    // x64 SYSTEM_PROCESS_INFORMATION offsets.
    const OFF_WS_PRIVATE: usize = 0x08;
    const OFF_PID: usize = 0x50;
    let mut out = HashMap::new();
    let ntdll = Wide::new("ntdll.dll");
    let Some(f) = (unsafe {
        GetModuleHandleW(ntdll.pcwstr()).ok().and_then(|m| GetProcAddress(m, PCSTR(b"NtQuerySystemInformation\0".as_ptr())))
    }) else {
        return out;
    };
    let f: NtQuerySystemInformationFn = unsafe { std::mem::transmute(f) };
    let mut buf: Vec<u64> = vec![0; 256 * 1024]; // 2 MB, 8-byte aligned
    for _ in 0..4 {
        let mut needed = 0u32;
        let bytes = (buf.len() * 8) as u32;
        let status = unsafe { f(SYSTEM_PROCESS_INFORMATION, buf.as_mut_ptr().cast(), bytes, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buf = vec![0; (needed as usize + 64 * 1024) / 8 + 1];
            continue;
        }
        if status < 0 {
            return out;
        }
        let base = buf.as_ptr() as *const u8;
        let len = buf.len() * 8;
        let mut offset = 0usize;
        loop {
            if offset + OFF_PID + 8 > len {
                break;
            }
            unsafe {
                let entry = base.add(offset);
                let next = std::ptr::read_unaligned(entry as *const u32) as usize;
                let ws = std::ptr::read_unaligned(entry.add(OFF_WS_PRIVATE) as *const i64);
                let pid = std::ptr::read_unaligned(entry.add(OFF_PID) as *const usize) as u32;
                out.insert(pid, ws.max(0) as u64);
                if next == 0 {
                    break;
                }
                offset += next;
            }
        }
        break;
    }
    out
}

/// Suspend or resume every thread of a process (NtSuspendProcess).
pub fn set_suspended(pid: u32, suspend: bool) -> Result<(), String> {
    let h = open(pid, PROCESS_SUSPEND_RESUME)?;
    let f = nt_fn(if suspend { b"NtSuspendProcess\0" } else { b"NtResumeProcess\0" })
        .ok_or("This version of Windows does not support it.")?;
    let status = unsafe { f(h.0) };
    if status >= 0 {
        Ok(())
    } else {
        Err(format!("Windows refused (status 0x{:08X}).", status as u32))
    }
}

pub fn session_of(pid: u32) -> Option<u32> {
    let mut s = 0u32;
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}

/// DOMAIN\user that owns a process.
pub fn owner_of(pid: u32) -> Option<String> {
    let h = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(h.0, TOKEN_QUERY, &mut token) }.ok()?;
    let token = OwnedHandle(token);
    let mut buf = vec![0u8; 256];
    let mut len = 0u32;
    unsafe {
        GetTokenInformation(token.0, TokenUser, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, &mut len).ok()?;
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut name = vec![0u16; 256];
        let mut dom = vec![0u16; 256];
        let (mut nl, mut dl) = (name.len() as u32, dom.len() as u32);
        let mut use_ = SID_NAME_USE::default();
        LookupAccountSidW(
            None,
            tu.User.Sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut nl,
            Some(PWSTR(dom.as_mut_ptr())),
            &mut dl,
            &mut use_,
        )
        .ok()?;
        Some(super::from_wide(&name))
    }
}

#[derive(Default)]
struct WindowScan {
    titles: HashMap<u32, String>,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let scan = &mut *(lparam.0 as *mut WindowScan);
    if !IsWindowVisible(hwnd).as_bool() {
        return true.into();
    }
    if GetWindow(hwnd, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false) {
        return true.into();
    }
    if (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOOLWINDOW.0 != 0 {
        return true.into();
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0 {
        return true.into();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    // Never our own windows: Task Manager lists itself without a title.
    if pid == 0 || pid == std::process::id() {
        return true.into();
    }
    // InternalGetWindowText reads the stored title without sending WM_GETTEXT,
    // so a hung app (or a busy UI thread) can never block the sampler.
    let mut buf = [0u16; 512];
    let n = InternalGetWindowText(hwnd, &mut buf);
    if n > 0 {
        scan.titles.entry(pid).or_insert_with(|| String::from_utf16_lossy(&buf[..n as usize]));
    }
    true.into()
}

/// Processes with a visible top-level window ("Apps" in Task Manager), and
/// each one's main window title.
pub fn app_windows() -> HashMap<u32, String> {
    let mut scan = WindowScan::default();
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut scan as *mut _ as isize));
    }
    // Our own window is skipped above (reading it could wait on our UI thread).
    scan.titles.insert(std::process::id(), "Task Manager".into());
    scan.titles
}

pub fn foreground_pid() -> Option<u32> {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

/// Every descendant of `root`, deepest first, from a parent map.
pub fn descendants(root: u32, parents: &HashMap<u32, Option<u32>>) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, &parent) in parents {
        if let Some(pp) = parent {
            if pp != pid {
                children.entry(pp).or_default().push(pid);
            }
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    fn walk(p: u32, ch: &HashMap<u32, Vec<u32>>, out: &mut Vec<u32>, seen: &mut HashSet<u32>) {
        if let Some(kids) = ch.get(&p) {
            for &k in kids {
                if seen.insert(k) {
                    walk(k, ch, out, seen);
                    out.push(k);
                }
            }
        }
    }
    walk(root, &children, &mut out, &mut seen);
    out
}

pub fn open_location(path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn show_properties(path: &str) -> Result<(), String> {
    let p = Wide::new(path);
    let ok = unsafe { SHObjectProperties(None, SHOP_FILEPATH, p.pcwstr(), None) };
    ok.as_bool().then_some(()).ok_or_else(|| "Windows could not open the properties.".into())
}

pub fn open_url(url: &str) -> Result<(), String> {
    let (op, u) = (Wide::new("open"), Wide::new(url));
    let r = unsafe { ShellExecuteW(None, op.pcwstr(), u.pcwstr(), None, None, SW_SHOWNORMAL) };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err("Could not open the browser.".into())
    }
}

/// Run a program (e.g. a bundled installer) and wait for it.
pub fn run_and_wait(exe: &std::path::Path, args: &[&str]) -> Result<i32, String> {
    std::process::Command::new(exe)
        .args(args)
        .status()
        .map(|s| s.code().unwrap_or(-1))
        .map_err(|e| e.to_string())
}

/// True when this process runs elevated (as administrator).
pub fn is_elevated() -> bool {
    use windows::Win32::Security::{TokenElevation, TOKEN_ELEVATION};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut token = HANDLE::default();
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = OwnedHandle(token);
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut e as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok()
            && e.TokenIsElevated != 0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn private_working_set_of_this_process() {
        let m = super::private_working_sets();
        assert!(m.len() > 20, "only {} processes", m.len());
        let own = m[&std::process::id()];
        assert!(own > 100_000 && own < 2_000_000_000, "own private WS {own}");
    }

    use super::*;

    #[test]
    fn descendants_are_deepest_first_and_cycle_safe() {
        let parents: HashMap<u32, Option<u32>> =
            [(1, None), (2, Some(1)), (3, Some(2)), (4, Some(1)), (5, Some(5)), (6, Some(7)), (7, Some(6))]
                .into_iter()
                .collect();
        let d = descendants(1, &parents);
        assert_eq!(d.len(), 3);
        assert!(d.iter().position(|&x| x == 3) < d.iter().position(|&x| x == 2));
        assert!(descendants(6, &parents).len() <= 2);
    }

    #[test]
    fn affinity_and_dump_on_a_child_process() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "ping", "-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (mask, system) = get_affinity(pid).unwrap();
        assert!(system != 0 && mask & !system == 0);
        let lowest = system & system.wrapping_neg();
        set_affinity(pid, lowest).unwrap();
        assert_eq!(get_affinity(pid).unwrap().0, lowest);
        assert!(set_affinity(pid, 0).is_err());
        let path = std::env::temp_dir().join(format!("tm-dump-test-{pid}.dmp"));
        write_dump(pid, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let _ = child.kill();
        assert_eq!(&bytes[..4], b"MDMP", "minidump signature");
        assert!(bytes.len() > 100_000, "a full dump holds the process memory ({} bytes)", bytes.len());
    }

    #[test]
    fn priority_round_trips() {
        for p in [Priority::High, Priority::Low, Priority::Normal] {
            assert_eq!(Priority::from_class(p.class().0), Some(p));
        }
        let me = std::process::id();
        assert!(get_priority(me).is_some());
        assert!(session_of(me).is_some());
        assert!(owner_of(me).is_some());
    }
}

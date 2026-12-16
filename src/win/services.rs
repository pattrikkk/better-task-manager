//! Windows services: list, start, stop, restart.

use std::time::{Duration, Instant};

use serde::Serialize;
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QueryServiceConfigW,
    QueryServiceStatus, StartServiceW, ENUM_SERVICE_STATUS_PROCESSW, QUERY_SERVICE_CONFIGW, SC_ENUM_PROCESS_INFO,
    SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_CONTROL_STOP, SERVICE_QUERY_CONFIG,
    SERVICE_QUERY_STATUS, SERVICE_START, SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
    SERVICE_WIN32,
};

use super::{describe, from_pwstr, Wide};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub display_name: String,
    pub state: String,
    pub pid: u32,
    pub start_type: String,
}

struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn state_name(s: u32) -> &'static str {
    match s {
        1 => "Stopped",
        2 => "Starting",
        3 => "Stopping",
        4 => "Running",
        5 => "Resuming",
        6 => "Pausing",
        7 => "Paused",
        _ => "Unknown",
    }
}

fn start_name(t: u32) -> &'static str {
    match t {
        0 => "Boot",
        1 => "System",
        2 => "Automatic",
        3 => "Manual",
        4 => "Disabled",
        _ => "Unknown",
    }
}

fn manager(access: u32) -> Result<Sc, String> {
    unsafe { OpenSCManagerW(None, None, access) }.map(Sc).map_err(|e| describe(&e))
}

pub fn list() -> Result<Vec<Service>, String> {
    let scm = manager(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT)?;
    let mut needed = 0u32;
    let mut count = 0u32;
    let mut resume = 0u32;
    unsafe {
        let _ = EnumServicesStatusExW(
            scm.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            &mut needed,
            &mut count,
            Some(&mut resume),
            None,
        );
    }
    let mut buf = vec![0u8; needed as usize + 4096];
    resume = 0;
    unsafe {
        EnumServicesStatusExW(
            scm.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            Some(&mut buf),
            &mut needed,
            &mut count,
            Some(&mut resume),
            None,
        )
        .map_err(|e| describe(&e))?;
    }
    let items =
        unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) };
    let mut cfg = vec![0u8; 8192];
    let mut out: Vec<Service> = items
        .iter()
        .map(|s| unsafe {
            let name = from_pwstr(s.lpServiceName.0);
            let mut start_type = "Unknown".to_string();
            if let Ok(h) = OpenServiceW(scm.0, s.lpServiceName, SERVICE_QUERY_CONFIG) {
                let h = Sc(h);
                let mut n = 0u32;
                if QueryServiceConfigW(h.0, Some(cfg.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), cfg.len() as u32, &mut n)
                    .is_ok()
                {
                    let c = &*(cfg.as_ptr() as *const QUERY_SERVICE_CONFIGW);
                    start_type = start_name(c.dwStartType.0).into();
                }
            }
            Service {
                name,
                display_name: from_pwstr(s.lpDisplayName.0),
                state: state_name(s.ServiceStatusProcess.dwCurrentState.0).into(),
                pid: s.ServiceStatusProcess.dwProcessId,
                start_type,
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

fn open(name: &str, access: u32) -> Result<(Sc, Sc), String> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let n = Wide::new(name);
    let h = unsafe { OpenServiceW(scm.0, n.pcwstr(), access) }.map_err(|e| describe(&e))?;
    Ok((scm, Sc(h)))
}

/// Whether a service is installed (e.g. the PawnIO driver).
pub fn exists(name: &str) -> bool {
    open(name, SERVICE_QUERY_STATUS).is_ok()
}

pub fn start(name: &str) -> Result<(), String> {
    let (_scm, h) = open(name, SERVICE_START)?;
    unsafe { StartServiceW(h.0, None) }.map_err(|e| describe(&e))
}

pub fn stop(name: &str) -> Result<(), String> {
    let (_scm, h) = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut st) }.map_err(|e| describe(&e))?;
    // Wait (bounded) for it to actually stop.
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if unsafe { QueryServiceStatus(h.0, &mut st) }.is_ok() && st.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("The service did not stop within 15 seconds.".into())
}

/// Ask a service or driver to stop without waiting for it.
pub fn request_stop(name: &str) -> Result<(), String> {
    let (_scm, h) = open(name, SERVICE_STOP)?;
    let mut st = SERVICE_STATUS::default();
    unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut st) }.map_err(|e| describe(&e))
}

pub fn restart(name: &str) -> Result<(), String> {
    stop(name)?;
    start(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_services() {
        let s = super::list().expect("list services");
        assert!(s.len() > 50);
        assert!(s.iter().any(|x| x.state == "Running" && x.pid > 0));
    }
}

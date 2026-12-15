//! Signed-in user sessions.

use serde::Serialize;
use windows::core::PWSTR;
use windows::Win32::System::RemoteDesktop::{
    WTSEnumerateSessionsW, WTSFreeMemory, WTSQuerySessionInformationW, WTSUserName, WTS_SESSION_INFOW,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: u32,
    pub user: String,
    pub station: String,
    pub state: String,
}

fn state_name(s: i32) -> &'static str {
    match s {
        0 => "Active",
        1 => "Connected",
        4 => "Disconnected",
        _ => "Other",
    }
}

pub fn sessions() -> Vec<Session> {
    let mut out = Vec::new();
    unsafe {
        let mut ptr: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
        let mut count = 0u32;
        if WTSEnumerateSessionsW(None, 0, 1, &mut ptr, &mut count).is_err() {
            return out;
        }
        for s in std::slice::from_raw_parts(ptr, count as usize) {
            let mut buf = PWSTR::null();
            let mut bytes = 0u32;
            let user = if WTSQuerySessionInformationW(None, s.SessionId, WTSUserName, &mut buf, &mut bytes).is_ok() {
                let u = super::from_pwstr(buf.0);
                WTSFreeMemory(buf.0 as *mut _);
                u
            } else {
                String::new()
            };
            if user.is_empty() {
                continue; // services session, listener sessions
            }
            out.push(Session {
                id: s.SessionId,
                user,
                station: super::from_pwstr(s.pWinStationName.0),
                state: state_name(s.State.0).into(),
            });
        }
        WTSFreeMemory(ptr as *mut _);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn current_user_has_a_session() {
        assert!(!super::sessions().is_empty());
    }
}

//! Direct Windows API access: disks, icons, process control, services,
//! startup apps and sessions. Each module wraps one area and returns plain
//! Rust data; nothing here knows about Tauri.

pub mod autostart;
pub mod disks;
pub mod icons;
pub mod proc;
pub mod services;
pub mod startup;
pub mod theme;
pub mod users;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};

/// NUL-terminated UTF-16 for Win32 calls. Keep the Vec alive while the
/// PCWSTR is in use.
pub struct Wide(Vec<u16>);

impl Wide {
    pub fn new(s: &str) -> Self {
        Wide(s.encode_utf16().chain(std::iter::once(0)).collect())
    }
    pub fn pcwstr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}

/// UTF-16 buffer (possibly NUL-terminated) to String.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Closes a kernel handle on drop.
pub struct OwnedHandle(pub HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Error text for the last Win32 failure, phrased for people.
pub fn describe(e: &windows::core::Error) -> String {
    match e.code().0 as u32 {
        0x8007_0005 => "Access denied.".into(),
        0x8007_0057 => "The process is no longer running.".into(),
        _ => e.message().trim().to_string(),
    }
}

/// Seconds since the Unix epoch as local date and time, in the user's own
/// Windows format (short date + time with seconds).
pub fn local_time_string(epoch_secs: u64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_FORMAT_FLAGS};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    // FILETIME counts 100 ns intervals since 1601-01-01.
    let ft_value = (epoch_secs + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: ft_value as u32, dwHighDateTime: (ft_value >> 32) as u32 };
    unsafe {
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err() {
            return String::new();
        }
        let mut date = [0u16; 64];
        let mut time = [0u16; 64];
        let dn = GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(&local), PCWSTR::null(), Some(&mut date), PCWSTR::null());
        let tn = GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), Some(&local), PCWSTR::null(), Some(&mut time));
        let d = String::from_utf16_lossy(&date[..(dn.max(1) - 1) as usize]);
        let t = String::from_utf16_lossy(&time[..(tn.max(1) - 1) as usize]);
        format!("{d} {t}")
    }
}

/// The current local time in the user's short format, without seconds (e.g. "17:42").
pub fn local_clock() -> String {
    use windows::Win32::Globalization::{GetTimeFormatEx, TIME_FORMAT_FLAGS};
    const TIME_NOSECONDS: u32 = 0x2;
    let mut time = [0u16; 64];
    unsafe {
        let n = GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(TIME_NOSECONDS), None, PCWSTR::null(), Some(&mut time));
        String::from_utf16_lossy(&time[..(n.max(1) - 1) as usize])
    }
}

/// Windows' "Animation effects" setting (Settings > Accessibility > Visual effects).
pub fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut on: i32 = 1;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on != 0
}

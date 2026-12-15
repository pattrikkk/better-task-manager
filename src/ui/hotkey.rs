//! The overlay's global shortcut (works while a game has focus). A small
//! thread owns the registration and its message loop.

use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};

use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, PostThreadMessageW, MSG, WM_APP, WM_HOTKEY};

const ID: i32 = 1;

struct Ctl {
    thread: u32,
    requests: mpsc::Sender<(String, mpsc::Sender<Result<(), String>>)>,
}

static CTL: OnceLock<Mutex<Ctl>> = OnceLock::new();

/// "Ctrl+Shift+O" -> (modifiers, virtual key).
pub fn parse(combo: &str) -> Result<(HOT_KEY_MODIFIERS, u32), String> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut vk = None;
    for part in combo.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => vk = Some(k.to_ascii_uppercase().as_bytes()[0] as u32),
            k if k.starts_with('f') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => {
                vk = Some(0x70 + k[1..].parse::<u32>().unwrap() - 1)
            }
            _ => return Err(format!("{combo} is not a shortcut Task Manager can use.")),
        }
    }
    match vk {
        Some(v) if mods.0 != 0 => Ok((mods, v)),
        _ => Err(format!("{combo} needs Ctrl, Alt or Shift and one key.")),
    }
}

/// Start listening for `combo`; `pressed` runs on the hotkey thread.
pub fn init(combo: &str, pressed: impl Fn() + Send + 'static) {
    let (tx, rx) = mpsc::channel::<(String, mpsc::Sender<Result<(), String>>)>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let first = combo.to_string();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || unsafe {
            let _ = ready_tx.send(GetCurrentThreadId());
            let mut current = first;
            let mut registered = register(&current).is_ok();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_HOTKEY && msg.wParam.0 == ID as usize {
                    pressed();
                } else if msg.message == WM_APP {
                    while let Ok((combo, reply)) = rx.try_recv() {
                        if registered {
                            let _ = UnregisterHotKey(None, ID);
                        }
                        let r = register(&combo);
                        registered = r.is_ok();
                        if r.is_ok() {
                            current = combo;
                        } else {
                            // Keep the old one working if the new one is taken.
                            registered = register(&current).is_ok();
                        }
                        let _ = reply.send(r);
                    }
                }
            }
        })
        .expect("hotkey thread");
    if let Ok(thread) = ready_rx.recv() {
        let _ = CTL.set(Mutex::new(Ctl { thread, requests: tx }));
    }
}

unsafe fn register(combo: &str) -> Result<(), String> {
    let (mods, vk) = parse(combo)?;
    RegisterHotKey(None, ID, mods | MOD_NOREPEAT, vk)
        .map_err(|_| format!("{combo} is already used by another program. Pick a different shortcut."))
}

/// Switch to a new shortcut; the old one stays if the new one is taken.
pub fn set(combo: &str) -> Result<(), String> {
    parse(combo)?;
    let ctl = CTL.get().ok_or("The shortcut listener is not running.")?;
    let ctl = ctl.lock().unwrap_or_else(|e| e.into_inner());
    let (reply_tx, reply_rx) = mpsc::channel();
    ctl.requests.send((combo.to_string(), reply_tx)).map_err(|e| e.to_string())?;
    unsafe {
        PostThreadMessageW(ctl.thread, WM_APP, Default::default(), Default::default()).map_err(|e| e.to_string())?;
    }
    reply_rx.recv_timeout(std::time::Duration::from_secs(2)).map_err(|_| "The shortcut listener did not answer.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        let (m, vk) = parse("Ctrl+Shift+O").unwrap();
        assert_eq!(m, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(vk, 'O' as u32);
        assert_eq!(parse("Alt+F9").unwrap().1, 0x78);
        assert!(parse("O").is_err());
        assert!(parse("Ctrl+Space").is_err());
    }
}

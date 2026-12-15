//! Running in the background: a notification-area (tray) icon with a menu,
//! and a single running instance (starting the app again shows the window).
//!
//! The tray icon lives on its own thread with a hidden window that receives
//! the icon's clicks; actions go to the interface thread.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, MSGFLT_ALLOW, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    FindWindowW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu, TranslateMessage, HICON, IDI_APPLICATION,
    MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};

const CLASS: PCWSTR = w!("TaskManagerLocalTray");
/// The tray icon's click notifications.
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second instance: show the window.
const WM_SHOW: u32 = WM_APP + 2;

const CMD_OPEN: usize = 1;
const CMD_OVERLAY: usize = 2;
const CMD_EXIT: usize = 3;

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Show,
    ToggleOverlay,
    Exit,
}

static HANDLER: OnceLock<Box<dyn Fn(Action) + Send + Sync>> = OnceLock::new();
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

/// Claim the single instance. If Task Manager already runs, ask it to show its
/// window and return false: this process should exit.
pub fn claim_single_instance() -> bool {
    unsafe {
        // Kept for the life of the process (never closed on purpose).
        let _ = CreateMutexW(None, false, w!("Local\\TaskManager.local.singleton"));
        // An elevated instance's mutex can deny us access: it still means "already running".
        let err = GetLastError();
        if err == ERROR_ALREADY_EXISTS || err == ERROR_ACCESS_DENIED {
            if let Ok(hwnd) = FindWindowW(CLASS, PCWSTR::null()) {
                let _ = PostMessageW(Some(hwnd), WM_SHOW, WPARAM(0), LPARAM(0));
            }
            return false;
        }
    }
    true
}

/// Show the tray icon. `on` runs on the tray thread; hand work to the interface thread.
pub fn start(on: impl Fn(Action) + Send + Sync + 'static) {
    if HANDLER.set(Box::new(on)).is_err() {
        return; // already running
    }
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(|| unsafe { run() })
        .expect("tray thread");
}

/// Remove the tray icon (on exit).
pub fn stop() {
    let h = TRAY_HWND.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        // Give the thread a moment to delete the icon, so no ghost stays behind.
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    let tip: Vec<u16> = "Task Manager".encode_utf16().collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    nid
}

unsafe fn app_icon() -> HICON {
    // Resource 1 is the app icon (app.rc).
    let module = GetModuleHandleW(None).ok();
    module
        .and_then(|m| LoadIconW(Some(m.into()), PCWSTR(1 as _)).ok())
        .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
        .unwrap_or_default()
}

unsafe fn add_icon(hwnd: HWND) {
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = app_icon();
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn run() {
    let Ok(module) = GetModuleHandleW(None) else { return };
    let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() };
    RegisterClassW(&wc);
    let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    // A hidden top-level window (not message-only: those miss TaskbarCreated
    // and cannot be found by a second instance).
    let Ok(hwnd) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        CLASS,
        w!("Task Manager tray"),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(module.into()),
        None,
    ) else {
        return;
    };
    TRAY_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
    // Let a second, unelevated start reach this (possibly elevated) window.
    let _ = ChangeWindowMessageFilterEx(hwnd, WM_SHOW, MSGFLT_ALLOW, None);
    add_icon(hwnd);
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

fn fire(a: Action) {
    if let Some(h) = HANDLER.get() {
        h(a);
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let Ok(menu) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, w!("Open Task Manager"));
    let _ = AppendMenuW(menu, MF_STRING, CMD_OVERLAY, w!("Show or hide game overlay"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, w!("Exit"));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // Needed so the menu closes when the user clicks elsewhere.
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), hwnd, None);
    let _ = DestroyMenu(menu);
    match cmd.0 as usize {
        CMD_OPEN => fire(Action::Show),
        CMD_OVERLAY => fire(Action::ToggleOverlay),
        CMD_EXIT => fire(Action::Exit),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lp.0 as u32 & 0xFFFF {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => fire(Action::Show),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_SHOW => {
            fire(Action::Show);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
            PostQuitMessage(0);
            LRESULT(0)
        }
        // Explorer restarted: the icon is gone, add it again.
        m if Some(&m) == TASKBAR_CREATED.get() => {
            add_icon(hwnd);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

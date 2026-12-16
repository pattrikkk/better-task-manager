//! The overlay's background, as its own window under the text.
//!
//! The overlay text window is click-through, which needs a layered window, and
//! layered windows have one opacity for the whole window. So the text window is
//! fully see-through except its text (a color key), and this plain window
//! behind it draws the background with its own opacity and rounded corners.

use std::cell::Cell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, SetWindowRgn, HDC,
    PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetWindow, GetWindowLongPtrW, RegisterClassW,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, GW_HWNDNEXT, HTTRANSPARENT,
    LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS: PCWSTR = w!("TaskManagerOverlayBackground");

thread_local! {
    static HWND_BG: Cell<isize> = const { Cell::new(0) };
    /// (x, y, w, h, radius) last applied.
    static GEOM: Cell<(i32, i32, i32, i32, i32)> = const { Cell::new((0, 0, 0, 0, -1)) };
    /// (COLORREF, alpha 0-255) last applied.
    static LOOK: Cell<(u32, u8)> = const { Cell::new((0, 255)) };
}

fn colorref(c: slint::Color) -> u32 {
    c.red() as u32 | (c.green() as u32) << 8 | (c.blue() as u32) << 16
}

unsafe fn fill(hwnd: HWND, dc: HDC) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let brush = CreateSolidBrush(COLORREF(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32));
    FillRect(dc, &rc, brush);
    let _ = DeleteObject(brush.into());
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            fill(hwnd, HDC(wp.0 as _));
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            fill(hwnd, dc);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn window() -> Option<HWND> {
    let h = HWND_BG.with(|c| c.get());
    if h != 0 {
        return Some(HWND(h as _));
    }
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            CLASS,
            w!("Task Manager overlay background"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
        .ok()?;
        super::no_frame(hwnd);
        HWND_BG.with(|c| c.set(hwnd.0 as isize));
        GEOM.with(|g| g.set((0, 0, 0, 0, -1)));
        LOOK.with(|l| l.set((u32::MAX, 0)));
        Some(hwnd)
    }
}

/// Color and opacity (0 hides it).
pub fn set_look(color: slint::Color, opacity: f32) {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let look = (colorref(color), alpha);
    if alpha == 0 {
        hide();
        LOOK.with(|l| l.set(look));
        return;
    }
    let Some(hwnd) = window() else { return };
    if LOOK.with(|l| l.get()) == look {
        return;
    }
    LOOK.with(|l| l.set(look));
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, look.0 as isize);
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
}

/// Keep the background exactly under the overlay window `over`.
pub fn place(over: HWND, x: i32, y: i32, w: i32, h: i32, radius: i32) {
    if LOOK.with(|l| l.get()).1 == 0 {
        return;
    }
    let Some(hwnd) = window() else { return };
    unsafe {
        let geom = (x, y, w, h, radius);
        if GEOM.with(|g| g.get()) != geom {
            GEOM.with(|g| g.set(geom));
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, radius * 2, radius * 2);
            SetWindowRgn(hwnd, Some(rgn), true);
            let _ = SetWindowPos(hwnd, Some(over), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        } else if GetWindow(over, GW_HWNDNEXT).ok() != Some(hwnd) {
            // Another always-on-top window got between them: back under the text.
            let _ = SetWindowPos(hwnd, Some(over), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        }
    }
}

pub fn hide() {
    let h = HWND_BG.with(|c| c.get());
    if h != 0 {
        unsafe {
            let _ = ShowWindow(HWND(h as _), SW_HIDE);
        }
        GEOM.with(|g| g.set((0, 0, 0, 0, -1)));
    }
}

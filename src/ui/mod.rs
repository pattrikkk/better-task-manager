//! The native interface. Owns the Slint window, receives engine data from the
//! background threads and turns it into models; user commands go to `Core`.

pub mod format;
pub mod grouping;
mod hotkey;
mod icons;
mod perf;
mod processes;
mod tables;
mod tools;
pub mod tray;
mod backplate;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::core::{Core, Push};
use crate::engine::model::Snapshot;
use crate::netlimit::LimitStatus;
use crate::win;
use crate::{AppWindow, MenuEntry, Procs, Shell, Theme};

pub const INTERVALS_MS: [u64; 4] = [500, 1000, 2000, 5000];

/// Interface state that lives on the UI thread.
#[derive(Default)]
pub struct State {
    pub snap: Option<Arc<Snapshot>>,
    pub page: String,
    // Processes
    pub sort_key: String,
    pub sort_desc: bool,
    pub query: String,
    pub grouped: bool,
    pub expanded: HashSet<String>,
    pub selected: Option<String>,
    pub panel: Option<(u32, u64)>,
    pub panel_details: Option<crate::engine::model::ProcessDetails>,
    pub panel_error: Option<String>,
    pub hovering: bool,
    pub order: HashMap<String, usize>,
    pub rows: Vec<grouping::Row>,
    /// Efficiency mode set from this app, keyed (pid, start time).
    pub efficiency: HashSet<(u32, u64)>,
    pub limits: HashMap<String, LimitStatus>,
    // Performance
    pub perf_selected: String,
    pub sensors: crate::core::SensorsPayload,
    pub system_info: Option<crate::engine::model::SystemInfo>,
    // Startup apps, Users, Details, Services
    pub tables: HashMap<String, tables::TableState>,
    pub tables_data: tables::Data,
    // Fans and limits
    pub fan_edits: tools::FanEdits,
    pub installing_pawnio: bool,
    pub limits_error: Option<String>,
}

type Action = Rc<dyn Fn(&Rc<Ui>)>;

pub struct MenuItem {
    pub label: String,
    pub hint: String,
    pub enabled: bool,
    pub danger: bool,
    pub checked: bool,
    pub separator: bool,
    pub icon: Option<Image>,
    pub submenu: Vec<MenuItem>,
    pub action: Option<Action>,
}

impl MenuItem {
    pub fn new(label: impl Into<String>, action: impl Fn(&Rc<Ui>) + 'static) -> Self {
        MenuItem {
            label: crate::i18n::tr(&label.into()),
            hint: String::new(),
            enabled: true,
            danger: false,
            checked: false,
            separator: false,
            icon: None,
            submenu: vec![],
            action: Some(Rc::new(action)),
        }
    }
    pub fn separator() -> Self {
        MenuItem { separator: true, ..MenuItem::new("", |_| {}) }
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = h.into();
        self
    }
    pub fn icon(mut self, img: Image) -> Self {
        self.icon = Some(img);
        self
    }
    pub fn submenu(mut self, items: Vec<MenuItem>) -> Self {
        self.submenu = items;
        self.action = None;
        self
    }
    fn entry(&self, id: String) -> MenuEntry {
        MenuEntry {
            id: id.into(),
            label: self.label.clone().into(),
            hint: self.hint.clone().into(),
            enabled: self.enabled,
            danger: self.danger,
            checkable: false,
            checked: self.checked,
            separator: self.separator,
            submenu: !self.submenu.is_empty(),
            has_icon: self.icon.is_some(),
            icon: self.icon.clone().unwrap_or_default(),
        }
    }
}

pub struct Ui {
    pub core: Arc<Core>,
    pub win: slint::Weak<AppWindow>,
    pub st: RefCell<State>,
    pub proc_model: Rc<VecModel<crate::ProcRow>>,
    pub table_model: Rc<VecModel<crate::TableRow>>,
    pub overlay: RefCell<Option<crate::OverlayWindow>>,
    menu_actions: RefCell<HashMap<String, Action>>,
    dialog_action: RefCell<Option<Action>>,
    toast_timer: Timer,
    timers: RefCell<Vec<Timer>>,
}

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

/// Run `f` with the interface, if it is still alive (UI thread only).
pub fn with_ui(f: impl FnOnce(&Rc<Ui>)) {
    let ui = UI.with(|u| u.borrow().clone());
    if let Some(ui) = ui {
        f(&ui);
    }
}

pub fn svg(name: &str) -> Image {
    let data: &[u8] = match name {
        "leaf" => include_bytes!("../../ui/icons/leaf.svg"),
        "pause" => include_bytes!("../../ui/icons/pause.svg"),
        "play" => include_bytes!("../../ui/icons/play.svg"),
        "limit" => include_bytes!("../../ui/icons/limit.svg"),
        "trash" => include_bytes!("../../ui/icons/trash.svg"),
        "folder" => include_bytes!("../../ui/icons/folder.svg"),
        "search" => include_bytes!("../../ui/icons/search.svg"),
        "info" => include_bytes!("../../ui/icons/info.svg"),
        "details" => include_bytes!("../../ui/icons/details.svg"),
        "edit" => include_bytes!("../../ui/icons/edit.svg"),
        _ => include_bytes!("../../ui/icons/info.svg"),
    };
    Image::load_from_svg_data(data).unwrap_or_default()
}

impl Ui {
    pub fn window(&self) -> AppWindow {
        self.win.upgrade().expect("window alive on the UI thread")
    }

    pub fn toast(self: &Rc<Self>, text: impl Into<String>, error: bool) {
        let w = self.window();
        let shell = w.global::<Shell>();
        // Messages built with trf are already translated; fixed ones are looked up here.
        shell.set_toast_text(crate::i18n::tr(&text.into()).into());
        shell.set_toast_error(error);
        shell.set_toast_visible(true);
        let weak = self.win.clone();
        self.toast_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(if error { 6000 } else { 3500 }),
            move || {
                if let Some(w) = weak.upgrade() {
                    w.global::<Shell>().set_toast_visible(false);
                }
            },
        );
    }

    pub fn confirm(
        self: &Rc<Self>,
        title: impl Into<String>,
        body: impl Into<String>,
        confirm_label: impl Into<String>,
        danger: bool,
        action: impl Fn(&Rc<Ui>) + 'static,
    ) {
        self.close_menu();
        let w = self.window();
        let shell = w.global::<Shell>();
        // Fixed texts are looked up here; ones built with trf are already translated.
        shell.set_dialog_title(crate::i18n::tr(&title.into()).into());
        shell.set_dialog_body(crate::i18n::tr(&body.into()).into());
        shell.set_dialog_confirm(crate::i18n::tr(&confirm_label.into()).into());
        shell.set_dialog_danger(danger);
        shell.set_dialog_busy(false);
        *self.dialog_action.borrow_mut() = Some(Rc::new(action));
        shell.set_dialog_open(true);
    }

    pub fn show_menu(self: &Rc<Self>, items: Vec<MenuItem>, x: f32, y: f32) {
        let mut actions = HashMap::new();
        let mut entries = Vec::new();
        let mut sub_entries = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let id = format!("m{i}");
            entries.push(it.entry(id.clone()));
            if let Some(a) = &it.action {
                actions.insert(id.clone(), a.clone());
            }
            // One submenu per menu is all the app needs (Set priority).
            if !it.submenu.is_empty() {
                for (j, s) in it.submenu.iter().enumerate() {
                    let sid = format!("{id}.{j}");
                    sub_entries.push(s.entry(sid.clone()));
                    if let Some(a) = &s.action {
                        actions.insert(sid, a.clone());
                    }
                }
            }
        }
        *self.menu_actions.borrow_mut() = actions;
        let w = self.window();
        let shell = w.global::<Shell>();
        shell.set_menu_items(ModelRc::new(VecModel::from(entries)));
        shell.set_submenu_items(ModelRc::new(VecModel::from(sub_entries)));
        shell.set_submenu_index(-1);
        shell.set_menu_x(x);
        shell.set_menu_y(y);
        shell.set_menu_open(true);
    }

    /// The window's close button (or Alt+F4): hide to the tray when running in
    /// the background, otherwise exit.
    pub fn close_window(self: &Rc<Self>) {
        if self.core.settings().run_in_background {
            self.close_menu();
            let _ = self.window().hide();
            self.update_hardware_need();
        } else {
            let _ = slint::quit_event_loop();
        }
    }

    /// Bring the window back (tray click, or Task Manager started again).
    pub fn show_window(self: &Rc<Self>) {
        use slint::winit_030::WinitWindowAccessor;
        let w = self.window();
        let was_hidden = !w.window().is_visible();
        let _ = w.show();
        self.update_hardware_need();
        if w.window().is_minimized() {
            w.window().set_minimized(false);
        }
        w.window().with_winit_window(|ww| ww.focus_window());
        if was_hidden {
            // The window skipped updates while hidden.
            apply_theme(&w, &win::theme::current());
            self.refresh_page();
        }
    }

    pub fn close_menu(&self) {
        if let Some(w) = self.win.upgrade() {
            w.global::<Shell>().set_menu_open(false);
        }
    }

    pub fn navigate(self: &Rc<Self>, page: &str) {
        self.close_menu();
        let changed = self.st.borrow().page != page;
        self.st.borrow_mut().page = page.to_string();
        if changed && tables::PAGES.contains(&page) {
            // Rows from the previous table page must not flash on this one.
            self.table_model.set_vec(Vec::new());
            tables::load(self, page);
        }
        self.window().global::<Shell>().set_page(page.into());
        self.update_hardware_need();
        self.refresh_page();
    }

    /// Fans and Performance show sensor readings; tell the core so it runs the helper.
    pub fn update_hardware_need(&self) {
        let page = self.st.borrow().page.clone();
        let visible = self.window().window().is_visible();
        self.core.set_ui_wants_hardware(visible && (page == "fans" || page == "performance"));
    }

    /// Re-render whatever page is showing from the latest data.
    /// The language changed: rebuild texts that Rust set once (table columns and the like).
    pub fn relabel(self: &Rc<Self>) {
        let page = self.st.borrow().page.clone();
        if tables::PAGES.contains(&page.as_str()) {
            tables::load(self, &page);
        }
        tools::refresh_settings(self);
        self.refresh_page();
    }

    pub fn refresh_page(self: &Rc<Self>) {
        // Follows the window to a monitor with another scale; icons reload at the new size.
        icons::set_scale(self.window().window().scale_factor());
        let page = self.st.borrow().page.clone();
        match page.as_str() {
            "processes" => processes::refresh(self),
            "performance" => perf::refresh(self),
            p if tables::PAGES.contains(&p) => tables::refresh(self),
            "fans" => tools::refresh_fans(self),
            "limits" => tools::refresh_limits_page(self),
            "overlay" => tools::refresh_overlay_page(self),
            "settings" => tools::refresh_settings(self),
            _ => {}
        }
    }

    pub fn open_limit(self: &Rc<Self>, app: &str) {
        tools::open_limit_dialog(self, app);
    }

    fn on_push(self: &Rc<Self>, push: Push) {
        match push {
            Push::Snapshot(s) => self.on_snapshot(s),
            Push::Theme(t) => {
                apply_theme(&self.window(), &t);
                self.refresh_page();
            }
            Push::Sensors(s) => self.on_sensors(s),
            Push::Overlay(d) => tools::on_overlay_data(self, &d),
        }
    }

    fn on_snapshot(self: &Rc<Self>, snap: Arc<Snapshot>) {
        let w = self.window();
        let shell = w.global::<Shell>();
        shell.set_loading(false);
        shell.set_maximized(w.window().is_maximized());
        let mem_pct = snap.memory.used as f64 / snap.memory.total.max(1) as f64 * 100.0;
        shell.set_status_processes(crate::i18n::trf("Processes {}", &[&snap.processes.len()]).into());
        let hw = self.st.borrow().sensors.hardware.clone();
        let t = |v: Option<f32>| v.map(|t| format!(" · {}", format::temp(t))).unwrap_or_default();
        shell.set_status_cpu(format!("CPU {}{}", format::pct(snap.cpu.usage), t(perf::cpu_temp(&hw))).into());
        shell.set_status_mem(crate::i18n::trf("Memory {}", &[&format::pct(mem_pct as f32)]).into());
        shell.set_status_gpu(match &snap.gpu {
            Some(g) => format!("GPU {}{}", format::pct(g.usage), t(perf::gpu_temp(&hw))).into(),
            None => SharedString::new(),
        });
        let limited = self.st.borrow().limits.len();
        shell.set_status_limits(if limited > 0 { crate::i18n::trf("Limited apps {}", &[&limited]).into() } else { SharedString::new() });
        self.st.borrow_mut().snap = Some(snap);
        // Hidden in the tray: keep the data, skip the drawing work.
        if w.window().is_visible() {
            self.refresh_page();
        }
    }

    fn on_sensors(self: &Rc<Self>, s: crate::core::SensorsPayload) {
        let hw = s.hardware.clone();
        self.st.borrow_mut().sensors = s;
        if self.st.borrow().page == "fans" {
            tools::refresh_fans(self);
        }
        // Temperatures in the status bar.
        if let Some(snap) = self.st.borrow().snap.clone() {
            let w = self.window();
            let shell = w.global::<Shell>();
            let t = |v: Option<f32>| v.map(|t| format!(" · {}", format::temp(t))).unwrap_or_default();
            shell.set_status_cpu(format!("CPU {}{}", format::pct(snap.cpu.usage), t(perf::cpu_temp(&hw))).into());
            if let Some(g) = &snap.gpu {
                shell.set_status_gpu(format!("GPU {}{}", format::pct(g.usage), t(perf::gpu_temp(&hw))).into());
            }
        }
    }

    fn refresh_limits(self: &Rc<Self>) {
        let (list, err) = self.core.net_limits();
        {
            let mut st = self.st.borrow_mut();
            st.limits = list.into_iter().map(|l| (l.app.to_lowercase(), l)).collect();
            st.limits_error = err;
        }
        if self.st.borrow().page == "limits" {
            tools::refresh_limits_page(self);
        }
    }
}

fn parse_hex(s: &str) -> Option<slint::Color> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn apply_theme(w: &AppWindow, t: &win::theme::SystemTheme) {
    let theme = w.global::<Theme>();
    theme.set_dark(t.dark);
    if let Some(c) = parse_hex(&t.accent) {
        theme.set_accent(c);
        // Text on an accent fill: black on light accents, white on dark ones.
        let lum = 0.2126 * c.red() as f32 + 0.7152 * c.green() as f32 + 0.0722 * c.blue() as f32;
        theme.set_on_accent(if lum > 140.0 { slint::Color::from_rgb_u8(0, 0, 0) } else { slint::Color::from_rgb_u8(255, 255, 255) });
    }
    set_dark_title(w, t.dark);
}

/// The winit window behind `w` exists (it can be styled before it is shown).
pub fn has_native_window(w: &slint::Window) -> bool {
    use slint::winit_030::WinitWindowAccessor;
    w.has_winit_window() && hwnd_of(w).is_some()
}

fn hwnd_of(w: &slint::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = w.window_handle();
    let h = handle.window_handle().ok()?;
    match h.as_raw() {
        RawWindowHandle::Win32(h) => Some(windows::Win32::Foundation::HWND(h.hwnd.get() as _)),
        _ => None,
    }
}

/// Dark or light window border and system menu, matching the theme, and
/// Windows 11's rounded corners (a frameless window does not get them by itself).
fn set_dark_title(w: &AppWindow, dark: bool) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    use slint::winit_030::winit::platform::windows::{CornerPreference, WindowExtWindows};
    use slint::winit_030::WinitWindowAccessor;
    // A frameless window only gets rounded corners (and a shadow) when DWM draws its frame.
    w.window().with_winit_window(|ww| {
        ww.set_undecorated_shadow(true);
        ww.set_corner_preference(CornerPreference::Round);
    });
    let Some(hwnd) = hwnd_of(w.window()) else { return };
    let v: i32 = dark as i32;
    let round = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, std::mem::size_of_val(&round) as u32);
    }
}

/// The overlay: click-through, never focused, no taskbar button, rounded,
/// and see-through by `opacity`.
/// Apply the overlay style once its native window exists. Slint creates it lazily,
/// so at startup `overlay_style` can run before there is a window to style.
pub fn ensure_overlay_style(w: &slint::Window, opacity: f32, key: slint::Color) {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_LAYERED};
    let Some(hwnd) = hwnd_of(w) else { return };
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    if ex & WS_EX_LAYERED.0 as isize == 0 {
        overlay_style(w, opacity, key);
    }
}

/// `key`: pixels of exactly this color are see-through (the background; the
/// visible background is a separate window behind, see `backplate`).
pub fn overlay_style(w: &slint::Window, opacity: f32, key: slint::Color) {
    use slint::winit_030::winit::platform::windows::WindowExtWindows;
    use slint::winit_030::WinitWindowAccessor;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA, LWA_COLORKEY, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    w.with_winit_window(|ww| ww.set_skip_taskbar(true));
    let Some(hwnd) = hwnd_of(w) else { return };
    unsafe {
        make_popup(hwnd);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let add = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | add);
        let alpha = (opacity.clamp(0.3, 1.0) * 255.0) as u8;
        let k = key.red() as u32 | (key.green() as u32) << 8 | (key.blue() as u32) << 16;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(k), alpha, LWA_ALPHA | LWA_COLORKEY);
        no_frame(hwnd);
    }
}

/// No Windows 11 frame: no rounding and no 1 px border. The overlay's rounded
/// background comes from its own region (see backplate); a system border would
/// draw a gray outline around it.
pub(crate) unsafe fn no_frame(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND};
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    let square = DWMWCP_DONOTROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &square as *const _ as _, std::mem::size_of_val(&square) as u32);
    let none = DWMWA_COLOR_NONE;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
}

/// Styles that give a window a caption. winit always sets WS_CAPTION and hides
/// it while computing the frame, but a window with a region (the overlay's
/// rounded corners) gets that caption painted the old way, over its content.
const CAPTION_STYLES: u32 = 0x00C0_0000 | 0x0004_0000 | 0x0008_0000 | 0x0002_0000 | 0x0001_0000; // CAPTION THICKFRAME SYSMENU MIN MAX
const WS_POPUP_BITS: u32 = 0x8000_0000;

/// Turn the overlay into a plain popup and keep it one (winit rewrites the style
/// whenever it changes a window setting).
unsafe fn make_popup(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::Shell::SetWindowSubclass;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER,
    };
    let _ = SetWindowSubclass(hwnd, Some(popup_proc), 1, 0);
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    let popup = (style & !CAPTION_STYLES) | WS_POPUP_BITS;
    if popup != style {
        SetWindowLongPtrW(hwnd, GWL_STYLE, popup as i32 as isize);
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }

}

unsafe extern "system" fn popup_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, STYLESTRUCT, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WM_STYLECHANGING};
    match msg {
        WM_STYLECHANGING if wp.0 as i32 == GWL_STYLE.0 => {
            let ss = &mut *(lp.0 as *mut STYLESTRUCT);
            ss.styleNew = (ss.styleNew & !CAPTION_STYLES) | WS_POPUP_BITS;
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        // The whole window is client area. winit keeps a 1 px frame strip at the
        // top of borderless windows, which showed as a gray line over the overlay.
        WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
        // There is no frame to paint.
        WM_NCPAINT => LRESULT(0),
        WM_NCACTIVATE => LRESULT(1),
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

pub fn overlay_background(color: slint::Color, opacity: f32) {
    backplate::set_look(color, opacity);
}

pub fn place_overlay_background(w: &slint::Window, x: i32, y: i32, width: i32, height: i32, radius: i32) {
    if let Some(hwnd) = hwnd_of(w) {
        backplate::place(hwnd, x, y, width, height, radius);
    }
}

pub fn hide_overlay_background() {
    backplate::hide();
}

pub fn set_always_on_top(w: &AppWindow, on: bool) {
    use slint::winit_030::winit::window::WindowLevel;
    use slint::winit_030::WinitWindowAccessor;
    w.window().with_winit_window(|ww| ww.set_window_level(if on { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
}

fn wire_shell(ui: &Rc<Ui>) {
    let w = ui.window();
    let shell = w.global::<Shell>();

    let u = ui.clone();
    shell.on_navigate(move |p| u.navigate(&p));

    let weak = ui.win.clone();
    shell.on_minimize(move || {
        if let Some(w) = weak.upgrade() {
            w.window().set_minimized(true);
        }
    });
    let weak = ui.win.clone();
    shell.on_toggle_maximize(move || {
        if let Some(w) = weak.upgrade() {
            let max = !w.window().is_maximized();
            w.window().set_maximized(max);
            w.global::<Shell>().set_maximized(max);
        }
    });
    let u = ui.clone();
    shell.on_close(move || u.close_window());
    let weak = ui.win.clone();
    shell.on_start_drag(move || {
        use slint::winit_030::WinitWindowAccessor;
        if let Some(w) = weak.upgrade() {
            w.window().with_winit_window(|ww| {
                let _ = ww.drag_window();
            });
        }
    });
    let weak = ui.win.clone();
    shell.on_start_resize(move |dir| {
        use slint::winit_030::winit::window::ResizeDirection as D;
        use slint::winit_030::WinitWindowAccessor;
        let d = match dir {
            0 => D::North,
            1 => D::South,
            2 => D::East,
            3 => D::West,
            4 => D::NorthEast,
            5 => D::NorthWest,
            6 => D::SouthEast,
            _ => D::SouthWest,
        };
        if let Some(w) = weak.upgrade() {
            w.window().with_winit_window(|ww| {
                let _ = ww.drag_resize_window(d);
            });
        }
    });

    let u = ui.clone();
    shell.on_set_interval(move |i| {
        let ms = INTERVALS_MS[(i.max(0) as usize).min(INTERVALS_MS.len() - 1)];
        u.core.set_update_interval(ms);
    });
    let u = ui.clone();
    shell.on_toggle_pause(move || {
        let w = u.window();
        let shell = w.global::<Shell>();
        let paused = !shell.get_paused();
        u.core.set_paused(paused);
        shell.set_paused(paused);
    });

    let u = ui.clone();
    shell.on_menu_activated(move |id| {
        let action = u.menu_actions.borrow().get(id.as_str()).cloned();
        u.close_menu();
        if let Some(a) = action {
            a(&u);
        }
    });
    let u = ui.clone();
    shell.on_menu_closed(move || u.close_menu());

    let u = ui.clone();
    shell.on_dialog_accept(move || {
        let action = u.dialog_action.borrow_mut().take();
        u.window().global::<Shell>().set_dialog_open(false);
        if let Some(a) = action {
            a(&u);
        }
    });
    let u = ui.clone();
    shell.on_dialog_cancel(move || {
        u.dialog_action.borrow_mut().take();
        u.window().global::<Shell>().set_dialog_open(false);
    });
}

pub fn run(core: Arc<Core>) -> Result<(), slint::PlatformError> {
    // Skia drawing on the CPU: hinted, sharp text, and about the same memory as
    // Slint's own software renderer (the GPU renderers cost 150+ MB of driver memory).
    // SLINT_BACKEND still overrides it.
    // Opaque windows: Slint asks for transparent (DWM blur-behind) ones, and
    // Windows 11 does not round the corners of those.
    let opaque = || {
        // (The main window's shadow and corners are set once it exists: see set_dark_title.
        // The overlay must not get them, or DWM draws a caption on it.)
        // The overlay (the only always-on-top window at creation) stays transparent:
        // its background can be see-through, down to just the text.
        slint::BackendSelector::new().with_winit_window_attributes_hook(|a| {
            use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
            if a.window_level == slint::winit_030::winit::window::WindowLevel::AlwaysOnTop {
                // The overlay: no system frame from the start (no border, shadow or rounding).
                // (`None` is "no border" in winit.)
                a.with_skip_taskbar(true)
                    .with_undecorated_shadow(false)
                    .with_border_color(None)
                    .with_corner_preference(CornerPreference::DoNotRound)
                    .with_active(false)
            } else {
                // The system frame (shadow, 1 px border, rounded corners) has to be
                // there when the window is created; turning it on later has no effect.
                a.with_transparent(false).with_undecorated_shadow(true).with_corner_preference(CornerPreference::Round)
            }
        })
    };
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let picked = opaque().backend_name("winit".into()).renderer_name("skia-software".into()).select();
        if picked.is_err() {
            let _ = opaque().backend_name("winit".into()).renderer_name("software".into()).select();
        }
    } else {
        let _ = opaque().select();
    }
    let w = AppWindow::new()?;
    crate::i18n::set(crate::i18n::resolve(&core.settings().language));
    let ui = Rc::new(Ui {
        core: core.clone(),
        win: w.as_weak(),
        st: RefCell::new(State {
            page: "processes".into(),
            perf_selected: "cpu".into(),
            system_info: Some(core.system_info()),
            sort_key: "name".into(),
            grouped: true,
            ..Default::default()
        }),
        proc_model: Rc::new(VecModel::default()),
        table_model: Rc::new(VecModel::default()),
        overlay: RefCell::new(None),
        menu_actions: RefCell::new(HashMap::new()),
        dialog_action: RefCell::new(None),
        toast_timer: Timer::default(),
        timers: RefCell::new(Vec::new()),
    });
    UI.with(|u| *u.borrow_mut() = Some(ui.clone()));

    w.global::<Theme>().set_motion(win::animations_enabled());
    let shell = w.global::<Shell>();
    shell.set_elevated(win::proc::is_elevated());
    let ms = core.interval_ms();
    shell.set_interval_options(ModelRc::new(VecModel::from(
        INTERVALS_MS.iter().map(|&m| SharedString::from(format::interval_label(m))).collect::<Vec<_>>(),
    )));
    shell.set_interval_index(INTERVALS_MS.iter().position(|&m| m == ms).unwrap_or(1) as i32);
    w.global::<Procs>().set_rows(ModelRc::from(ui.proc_model.clone()));

    wire_shell(&ui);
    processes::wire(&ui);
    processes::wire_affinity(&ui);
    perf::wire(&ui);
    tables::wire(&ui);
    tools::wire(&ui);
    hotkey::init(&core.settings().overlay.hotkey, || {
        let _ = slint::invoke_from_event_loop(|| with_ui(tools::toggle_overlay));
    });
    icons::init(|| with_ui(|ui| ui.refresh_page()));

    // Network limits change outside the snapshot; poll them like before.
    let limits_timer = Timer::default();
    limits_timer.start(TimerMode::Repeated, Duration::from_secs(2), || with_ui(|ui| ui.refresh_limits()));
    ui.timers.borrow_mut().push(limits_timer);
    ui.refresh_limits();

    core.start(|push| {
        let _ = slint::invoke_from_event_loop(move || with_ui(|ui| ui.on_push(push)));
    });

    // Alt+F4 and the taskbar's Close behave like the window's own close button.
    let u = ui.clone();
    w.window().on_close_requested(move || {
        u.close_window();
        slint::CloseRequestResponse::KeepWindowShown
    });
    tray::start(|action| {
        let _ = slint::invoke_from_event_loop(move || {
            with_ui(|ui| match action {
                tray::Action::Show => ui.show_window(),
                tray::Action::ToggleOverlay => tools::toggle_overlay(ui),
                tray::Action::Exit => {
                    let _ = slint::quit_event_loop();
                }
            })
        });
    });

    // Started at sign-in: stay in the notification area until opened.
    let background = std::env::args().any(|a| a == win::autostart::BACKGROUND_ARG);
    if !background {
        w.show()?;
    }
    if crate::update::UPDATED.load(std::sync::atomic::Ordering::SeqCst) {
        ui.toast(crate::i18n::trf("Updated to Task Manager {}", &[&env!("CARGO_PKG_VERSION")]), false);
    }
    // Test copies: TM_START_PAGE=fans opens that page (screenshots without clicking).
    if let Ok(page) = std::env::var("TM_START_PAGE") {
        ui.navigate(&page);
    }
    ui.update_hardware_need();
    tools::check_for_updates(&ui, false);
    if core.settings().always_on_top {
        set_always_on_top(&w, true);
    }
    let overlay = core.settings().overlay;
    if overlay.visible {
        core.apply_frame_counter(&overlay);
        tools::apply_overlay(&ui, &overlay);
    }
    // The theme needs the native window, which exists once shown.
    apply_theme(&w, &win::theme::current());
    // Keeps running with the window hidden; only Exit (or the close button
    // with background mode off) ends it.
    slint::run_event_loop_until_quit()?;
    tray::stop();
    w.hide()?;

    core.shutdown();
    if let Some(o) = ui.overlay.borrow_mut().take() {
        let _ = o.hide();
    }
    backplate::hide();
    UI.with(|u| u.borrow_mut().take());
    Ok(())
}

/// Keep `model` equal to `rows`, touching only what changed so the list
/// keeps its scroll position and redraws as little as possible.
pub fn sync_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (i, r) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&r) {
            model.set_row_data(i, r);
        }
    }
}

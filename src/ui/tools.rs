//! Fans, Network limits, Game overlay and Settings pages, the limit dialog,
//! the overlay window and its global shortcut.

use std::collections::HashMap;
use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{format, icons, Ui};
use crate::core::{OverlayPayload, SensorsPayload};
use crate::hw::{FanMode, Hardware, Sensor as HwSensor};
use crate::settings::OverlaySettings;
use crate::{
    BannerData, ColorChoice, CurvePoint, FanCard, Fans, LimitRow, Limits, OverlayCfg, OverlayLine, OverlayWindow, Sensor, SettingsCfg, Shell,
    Toggle,
};

const T_MIN: f32 = 20.0;
const T_MAX: f32 = 100.0;

const PRESETS: [(&str, [[f32; 2]; 5]); 3] = [
    ("Silent", [[30.0, 20.0], [50.0, 30.0], [65.0, 45.0], [78.0, 70.0], [88.0, 100.0]]),
    ("Balanced", [[30.0, 30.0], [50.0, 40.0], [62.0, 55.0], [74.0, 80.0], [85.0, 100.0]]),
    ("Performance", [[30.0, 45.0], [45.0, 55.0], [58.0, 70.0], [70.0, 90.0], [80.0, 100.0]]),
];

pub const METRICS: [(&str, &str); 13] = [
    ("fps", "Frames per second"),
    ("fpsLow", "1% low FPS"),
    ("frametime", "Frame time"),
    ("frameGraph", "Frame time graph"),
    ("cpu", "CPU usage"),
    ("cpuTemp", "CPU temperature"),
    ("cpuClock", "CPU clock speed"),
    ("gpu", "GPU usage"),
    ("gpuTemp", "GPU temperature"),
    ("vram", "GPU memory"),
    ("ram", "Memory"),
    ("net", "Network"),
    ("time", "Clock"),
];
const LAYOUTS: [&str; 2] = ["list", "bar"];
const SPACINGS: [&str; 3] = ["compact", "normal", "roomy"];

/// (id, label, preset swatches) of the overlay's color settings.
const COLORS: [(&str, &str, &[&str]); 5] = [
    ("background", "Background", &["#0a0a0c", "#1c1c1e", "#0d1b2a", "#1b1030", "#2a0d0d", "#000000", "#ffffff"]),
    ("value", "Values", &["#f5f5f7", "#ffffff", "#3fb950", "#58a6ff", "#fbb315", "#ff7b72", "#000000"]),
    ("label", "Labels", &["#a1a1a6", "#6e6e73", "#ffffff", "#58a6ff", "#3fb950", "#000000"]),
    ("accent", "FPS and graph", &["#3fb950", "#58a6ff", "#bc8cff", "#fbb315", "#ff7b72", "#ffffff"]),
    ("warn", "Temperatures", &["#fbb315", "#f0883e", "#ff7b72", "#3fb950", "#ffffff"]),
];

fn color_slot<'a>(o: &'a mut OverlaySettings, id: &str) -> Option<&'a mut String> {
    Some(match id {
        "background" => &mut o.background,
        "value" => &mut o.value_color,
        "label" => &mut o.label_color,
        "accent" => &mut o.accent_color,
        "warn" => &mut o.warn_color,
        _ => return None,
    })
}

/// "#rrggbb" or "rrggbb" (also "#rgb") to a color.
pub fn parse_hex(s: &str) -> Option<slint::Color> {
    let h = s.trim().trim_start_matches('#');
    let h = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect::<String>() } else { h.to_string() };
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(&h, 16).ok()?;
    Some(slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn to_hex(c: slint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

fn color_or(hex: &str, fallback: &str) -> slint::Color {
    parse_hex(hex).or_else(|| parse_hex(fallback)).unwrap_or_default()
}

const POSITIONS: [&str; 4] = ["topLeft", "topRight", "bottomLeft", "bottomRight"];

fn kind_label(kind: &str) -> String {
    crate::i18n::tr(match kind {
        "Cpu" => "Processor",
        "GpuAmd" | "GpuNvidia" | "GpuIntel" => "Graphics",
        "SuperIO" | "Motherboard" => "Motherboard",
        "Storage" => "Storage",
        "Memory" => "Memory",
        "Cooler" => "Cooler",
        "EmbeddedController" => "Embedded controller",
        k => k,
    })
}

// ------------------------------------------------------------------ fans

/// The RPM sensor that belongs to a control (LibreHardwareMonitor numbers them alike).
fn fan_for<'a>(hw: &'a Hardware, control: &HwSensor) -> Option<&'a HwSensor> {
    let n = control.id.rsplit('/').next()?;
    hw.sensors.iter().find(|s| s.kind == "Fan" && s.id.rsplit('/').next() == Some(n))
}

fn temps(hw: &[Hardware]) -> Vec<(&Hardware, &HwSensor)> {
    hw.iter()
        // "Distance to TjMax" counts down as the CPU heats, so it is no use to a curve.
        .flat_map(|h| h.sensors.iter().filter(|s| s.kind == "Temperature" && s.value.is_some() && !s.name.contains("Distance to TjMax")).map(move |s| (h, s)))
        .collect()
}

fn curve_path(points: &[[f32; 2]]) -> String {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out = String::new();
    for (i, [t, v]) in pts.iter().enumerate() {
        let x = (t - T_MIN) / (T_MAX - T_MIN) * 100.0;
        let y = 100.0 - v;
        out.push_str(&format!("{}{x:.2} {y:.2} ", if i == 0 { "M " } else { "L " }));
    }
    out
}

/// Test builds: TM_FAKE_FANS=1 shows a motherboard with seven fans (three of
/// them unplugged), to try the Fans page without administrator rights.
fn fake_fans() -> Vec<Hardware> {
    let mut sensors = vec![HwSensor {
        id: "/fake/temperature/0".into(),
        name: "CPU Package".into(),
        kind: "Temperature".into(),
        value: Some(48.0),
        min: Some(35.0),
        max: Some(71.0),
        control: None,
    }];
    // Enough sensors to make the sensor list scroll, plus one that is filtered out.
    for i in 1..=14 {
        sensors.push(HwSensor {
            id: format!("/fake/temperature/{i}"),
            name: if i == 14 { "CPU Core #1 Distance to TjMax".into() } else { format!("Temperature #{i}") },
            kind: "Temperature".into(),
            value: Some(30.0 + i as f32 * 2.5),
            min: None,
            max: None,
            control: None,
        });
    }
    for (i, rpm) in [612.0, 1043.0, 0.0, 787.0, 0.0, 0.0, 1650.0].into_iter().enumerate() {
        sensors.push(HwSensor {
            id: format!("/fake/control/{i}"),
            name: format!("Fan #{}", i + 1),
            kind: "Control".into(),
            value: Some(if rpm > 0.0 { 45.0 } else { 100.0 }),
            min: None,
            max: None,
            control: Some(crate::hw::ControlInfo { mode: "Default".into(), software: None, min_value: Some(0.0), max_value: Some(100.0) }),
        });
        sensors.push(HwSensor {
            id: format!("/fake/fan/{i}"),
            name: format!("Fan #{}", i + 1),
            kind: "Fan".into(),
            value: Some(rpm),
            min: None,
            max: Some(rpm),
            control: None,
        });
    }
    vec![Hardware { id: "/fake".into(), name: "Test board".into(), kind: "SuperIO".into(), sensors }]
}

/// Group cards use ids "group:<id>".
fn group_id(id: &str) -> Option<&str> {
    id.strip_prefix("group:")
}

fn mode_of(ui: &Ui, id: &str) -> FanMode {
    if let Some(edit) = ui.st.borrow().fan_edits.get(id).cloned() {
        return edit;
    }
    if let Some(gid) = group_id(id) {
        return ui.core.settings().fan_groups.iter().find(|g| g.id == gid).map(|g| g.mode.clone()).unwrap_or(FanMode::Auto);
    }
    ui.st.borrow().sensors.fans.get(id).cloned().unwrap_or(FanMode::Auto)
}

thread_local! {
    /// Models kept for the life of the page, so cards (and a slider or curve
    /// point being dragged) are updated in place instead of rebuilt.
    static FAN_MODELS: (Rc<VecModel<FanCard>>, Rc<VecModel<FanCard>>) = (Rc::new(VecModel::default()), Rc::new(VecModel::default()));
    static SENSOR_MODEL: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    static POINT_MODELS: std::cell::RefCell<HashMap<String, Rc<VecModel<CurvePoint>>>> = Default::default();
}

fn points_model(id: &str, pts: Vec<CurvePoint>) -> ModelRc<CurvePoint> {
    POINT_MODELS.with(|m| {
        let model = m.borrow_mut().entry(id.to_string()).or_insert_with(|| Rc::new(VecModel::default())).clone();
        super::sync_model(&model, pts);
        ModelRc::from(model)
    })
}

/// Card fields that depend on the mode: (mode, fixed %, sensor index, points, path, temp x, temp label, has temp).
type ModeFields = (i32, f32, i32, Vec<CurvePoint>, String, f32, String, bool);

fn mode_fields(mode: &FanMode, current_duty: Option<f32>, temp_list: &[(&Hardware, &HwSensor)], sensor_ids: &[String]) -> ModeFields {
    match mode {
        FanMode::Auto => (0, current_duty.unwrap_or(50.0), -1, vec![], String::new(), 0.0, String::new(), false),
        FanMode::Fixed { percent } => (1, *percent, -1, vec![], String::new(), 0.0, String::new(), false),
        FanMode::Curve { sensor, points } => {
            let idx = sensor_ids.iter().position(|x| x == sensor).map(|i| i as i32).unwrap_or(-1);
            let cur = temp_list.iter().find(|(_, s)| &s.id == sensor).and_then(|(_, s)| s.value);
            let pts = points.iter().map(|[t, v]| CurvePoint { x: (t - T_MIN) / (T_MAX - T_MIN), y: v / 100.0 }).collect::<Vec<_>>();
            let label = cur.map(|t| format!("{} → {:.0}%", format::temp(t), crate::hw::curve_value(points, t))).unwrap_or_default();
            (
                2,
                0.0,
                idx,
                pts,
                curve_path(points),
                cur.map(|t| ((t - T_MIN) / (T_MAX - T_MIN)).clamp(0.0, 1.0)).unwrap_or(0.0),
                label,
                cur.is_some(),
            )
        }
    }
}

pub fn refresh_fans(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<Fans>();
    let st = ui.st.borrow();
    let sensors = st.sensors.clone();
    let installing = st.installing_pawnio;
    let snap = st.snap.clone();
    drop(st);
    let mut sensors = sensors;
    if std::env::var_os("TM_FAKE_FANS").is_some() {
        sensors.hardware.extend(fake_fans());
    }
    let SensorsPayload { status, hardware, fans } = &sensors;
    let fancontrol = snap.as_ref().is_some_and(|s| s.processes.iter().any(|p| p.name.eq_ignore_ascii_case("fancontrol.exe")));

    let mut banners = vec![];
    if status.state.is_empty() {
        // Helper not started yet.
    } else if !status.elevated {
        banners.push(BannerData {
            id: "".into(),
            kind: "warn".into(),
            title: crate::i18n::tr("Not running as administrator.").into(),
            text: crate::i18n::tr("Temperatures and fan control on the motherboard need administrator rights. The installed app always starts as administrator.").into(),
            button: SharedString::new(),
            busy: false,
        });
    } else if !status.pawnio_installed {
        banners.push(BannerData {
            id: "pawnio".into(),
            kind: "warn".into(),
            title: crate::i18n::tr("The PawnIO driver is not installed.").into(),
            text: crate::i18n::tr("It lets Task Manager read the motherboard's sensor chip and set fan speeds. It is open source and signed by its author (namazso).").into(),
            button: if installing { crate::i18n::tr("Installing…").into() } else { crate::i18n::tr("Install PawnIO").into() },
            busy: installing,
        });
    }
    if fancontrol && !fans.is_empty() {
        banners.push(BannerData {
            id: "".into(),
            kind: "warn".into(),
            title: crate::i18n::tr("FanControl is running.").into(),
            text: crate::i18n::tr("Two programs setting the same fans will fight over them. Close FanControl, or set every fan here to Auto.").into(),
            button: SharedString::new(),
            busy: false,
        });
    }
    if status.state == "starting" {
        banners.push(BannerData {
            id: "".into(),
            kind: "info".into(),
            title: SharedString::new(),
            text: crate::i18n::tr("Starting the hardware helper…").into(),
            button: SharedString::new(),
            busy: true,
        });
    }
    if status.state == "error" || status.state == "missing" {
        banners.push(BannerData {
            id: if status.state == "error" { "retry".into() } else { "".into() },
            kind: "error".into(),
            title: SharedString::new(),
            text: status.error.clone().unwrap_or_default().into(),
            button: if status.state == "error" { crate::i18n::tr("Retry").into() } else { SharedString::new() },
            busy: false,
        });
    }

    let temp_list = temps(hardware);
    let sensor_ids: Vec<String> = temp_list.iter().map(|(_, s)| s.id.clone()).collect();
    let sensor_options: Vec<SharedString> = temp_list
        .iter()
        .map(|(h, s)| format!("{} · {} ({:.0} °C)", kind_label(&h.kind), s.name, s.value.unwrap_or(0.0)).into())
        .collect();

    let settings = ui.core.settings();
    let groups = &settings.fan_groups;
    let chip_name = |h: &Hardware, c: &HwSensor| format!("{} · {}", kind_label(&h.kind), c.name);
    let display_name = |h: &Hardware, c: &HwSensor| settings.fan_names.get(&c.id).cloned().unwrap_or_else(|| chip_name(h, c));
    let fan_name = |id: &str| -> Option<String> { hardware.iter().find_map(|h| h.sensors.iter().find(|c| c.id == id).map(|c| display_name(h, c))) };
    let value_of = |id: &str| hardware.iter().flat_map(|h| h.sensors.iter()).find(|c| c.id == id).and_then(|c| c.value);

    let mut group_cards = vec![];
    for (gi, g) in groups.iter().enumerate() {
        let id = format!("group:{}", g.id);
        let mode = mode_of(ui, &id);
        let first = g.members.first().and_then(|m| value_of(m));
        let (mode_i, fixed, sensor_index, points, path, temp_x, temp_label, has_temp) = mode_fields(&mode, first, &temp_list, &sensor_ids);
        let names: Vec<String> = g.members.iter().filter_map(|m| fan_name(m)).collect();
        group_cards.push(FanCard {
            id: id.clone().into(),
            name: g.name.clone().into(),
            hw: SharedString::new(),
            rpm: SharedString::new(),
            duty: match names.len() {
                0 => "No fans yet. Add fans with the Group menu on their cards.".to_string(),
                1 => crate::i18n::trf("1 fan: {}", &[&names[0]]),
                n => crate::i18n::trf("{} fans: {}", &[&n, &names.join(", ")]),
            }
            .into(),
            applying: false,
            mode: mode_i,
            fixed,
            sensor_index,
            points: points_model(&id, points),
            path: path.into(),
            temp_x,
            temp_label: temp_label.into(),
            has_temp,
            is_group: true,
            group_index: gi as i32 + 1,
            group_name: SharedString::new(),
            chip_name: SharedString::new(),
        });
    }

    let mut cards = vec![];
    let mut hidden = 0;
    for h in hardware.iter() {
        for c in h.sensors.iter().filter(|s| s.control.is_some()) {
            let group = groups.iter().position(|g| g.members.contains(&c.id));
            let mode = match group {
                Some(gi) => mode_of(ui, &format!("group:{}", groups[gi].id)),
                None => mode_of(ui, &c.id),
            };
            let rpm = fan_for(h, c).and_then(|r| r.value);
            // Inactive: has not turned since the sensors started (nothing on the
            // header), and nothing controls it. A fan that stops at idle (zero-RPM
            // mode) stays, because it has turned before.
            let ever_turned = fan_for(h, c).and_then(|r| r.max.or(r.value)).unwrap_or(0.0) >= 1.0;
            if settings.hide_inactive_fans && !ever_turned && group.is_none() && mode == FanMode::Auto {
                hidden += 1;
                continue;
            }
            let software = c.control.as_ref().is_some_and(|ci| ci.mode == "Software");
            let (mode_i, fixed, sensor_index, points, path, temp_x, temp_label, has_temp) = mode_fields(&mode, c.value, &temp_list, &sensor_ids);
            cards.push(FanCard {
                id: c.id.clone().into(),
                name: display_name(h, c).into(),
                hw: h.name.clone().into(),
                rpm: rpm.map(|r| format!("{} RPM", r.round())).unwrap_or_default().into(),
                duty: c.value.map(|v| format!("{}%", v.round())).unwrap_or_else(|| "—".into()).into(),
                applying: mode_i != 0 && !software,
                mode: mode_i,
                fixed,
                sensor_index,
                points: points_model(&c.id, if group.is_some() { vec![] } else { points }),
                path: if group.is_some() { SharedString::new() } else { path.into() },
                temp_x,
                temp_label: temp_label.into(),
                has_temp,
                is_group: false,
                group_index: group.map(|i| i as i32 + 1).unwrap_or(0),
                group_name: group.map(|i| groups[i].name.clone()).unwrap_or_default().into(),
                chip_name: if settings.fan_names.contains_key(&c.id) { chip_name(h, c).into() } else { SharedString::new() },
            });
        }
    }
    let mut group_options: Vec<SharedString> = vec![crate::i18n::tr("No group").into()];
    group_options.extend(groups.iter().map(|g| SharedString::from(g.name.as_str())));

    let sensor_row = |h: &Hardware, s: &HwSensor, unit: &dyn Fn(Option<f32>) -> String| Sensor {
        label: s.name.clone().into(),
        hw: kind_label(&h.kind).into(),
        value: unit(s.value).into(),
        min: unit(s.min).into(),
        max: unit(s.max).into(),
    };
    let t_unit = |v: Option<f32>| v.map(format::temp).unwrap_or_else(|| "—".into());
    let r_unit = |v: Option<f32>| v.map(|r| format!("{} RPM", r.round())).unwrap_or_else(|| "—".into());
    let temp_rows: Vec<Sensor> = temp_list.iter().map(|(h, s)| sensor_row(h, s, &t_unit)).collect();
    let speed_rows: Vec<Sensor> = hardware
        .iter()
        .flat_map(|h| h.sensors.iter().filter(|s| s.kind == "Fan").map(move |s| (h, s)))
        .map(|(h, s)| sensor_row(h, s, &r_unit))
        .collect();

    g.set_banners(ModelRc::new(VecModel::from(banners)));
    FAN_MODELS.with(|(gm, fm)| {
        super::sync_model(gm, group_cards);
        super::sync_model(fm, cards);
        if g.get_group_cards().row_count() != gm.row_count() || g.get_cards().row_count() != fm.row_count() || !fans_bound(&g) {
            g.set_group_cards(ModelRc::from(gm.clone()));
            g.set_cards(ModelRc::from(fm.clone()));
        }
    });
    g.set_group_options(ModelRc::new(VecModel::from(group_options)));
    g.set_hide_inactive(settings.hide_inactive_fans);
    g.set_hidden_count(hidden);
    // Same model every tick, so an open sensor list updates its °C in place.
    SENSOR_MODEL.with(|m| {
        if m.row_count() != sensor_options.len() {
            m.set_vec(sensor_options);
        } else {
            for (i, o) in sensor_options.into_iter().enumerate() {
                if m.row_data(i).as_ref() != Some(&o) {
                    m.set_row_data(i, o);
                }
            }
        }
        g.set_sensor_options(ModelRc::from(m.clone()));
    });
    g.set_empty_text(
        crate::i18n::tr(if status.state == "running" {
            "No controllable fans found. On most desktops the motherboard fans appear once Task Manager runs as administrator with PawnIO installed."
        } else {
            "Waiting for sensors…"
        })
        .into(),
    );
    g.set_temps(ModelRc::new(VecModel::from(temp_rows)));
    g.set_speeds(ModelRc::new(VecModel::from(speed_rows)));
}

/// Whether the page shows our kept models (set once).
fn fans_bound(g: &Fans) -> bool {
    FAN_MODELS.with(|(gm, fm)| {
        let a = g.get_group_cards();
        let b = g.get_cards();
        a.as_any().downcast_ref::<VecModel<FanCard>>().is_some_and(|m| std::ptr::eq(m, gm.as_ref()))
            && b.as_any().downcast_ref::<VecModel<FanCard>>().is_some_and(|m| std::ptr::eq(m, fm.as_ref()))
    })
}

fn save_groups(ui: &Rc<Ui>, groups: Vec<crate::settings::FanGroup>) {
    if let Err(e) = ui.core.set_fan_groups(groups) {
        ui.toast(e, true);
    }
    refresh_fans(ui);
}

fn save_fan(ui: &Rc<Ui>, id: &str, mode: FanMode) {
    ui.st.borrow_mut().fan_edits.remove(id);
    if let Some(gid) = group_id(id) {
        let mut groups = ui.core.settings().fan_groups;
        if let Some(g) = groups.iter_mut().find(|g| g.id == gid) {
            g.mode = mode;
        }
        save_groups(ui, groups);
        return;
    }
    if let Err(e) = ui.core.set_fan_mode(id, mode.clone()) {
        ui.toast(e, true);
    }
    ui.st.borrow_mut().sensors.fans = ui.core.sensors().fans;
    refresh_fans(ui);
}

fn default_sensor(ui: &Ui) -> String {
    let st = ui.st.borrow();
    let list = temps(&st.sensors.hardware);
    list.iter()
        .find(|(h, s)| h.kind == "Cpu" && (s.name.contains("Package") || s.name.contains("Tctl")))
        .or(list.first())
        .map(|(_, s)| s.id.clone())
        .unwrap_or_default()
}

fn control_value(ui: &Ui, id: &str) -> Option<f32> {
    let id = match group_id(id) {
        Some(gid) => ui.core.settings().fan_groups.iter().find(|g| g.id == gid)?.members.first()?.clone(),
        None => id.to_string(),
    };
    let id = id.as_str();
    ui.st.borrow().sensors.hardware.iter().flat_map(|h| h.sensors.iter()).find(|s| s.id == id).and_then(|s| s.value)
}

fn wire_fans(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<Fans>();
    let u = ui.clone();
    g.on_banner_action(move |id| match id.as_str() {
        "pawnio" => {
            u.st.borrow_mut().installing_pawnio = true;
            refresh_fans(&u);
            let core = u.core.clone();
            // The installer shows its own window and blocks until it closes.
            std::thread::spawn(move || {
                let r = core.install_pawnio();
                let _ = slint::invoke_from_event_loop(move || {
                    super::with_ui(|ui| {
                        ui.st.borrow_mut().installing_pawnio = false;
                        match r {
                            Ok(true) => ui.toast("PawnIO installed. Reading the motherboard now.", false),
                            Ok(false) => ui.toast("PawnIO was not installed.", true),
                            Err(e) => ui.toast(e, true),
                        }
                        refresh_fans(ui);
                    })
                });
            });
        }
        "retry" => u.core.restart_hardware_helper(),
        _ => {}
    });
    let u = ui.clone();
    g.on_set_mode(move |id, i| {
        let mode = match i {
            0 => FanMode::Auto,
            1 => FanMode::Fixed { percent: control_value(&u, &id).unwrap_or(50.0).round() },
            _ => FanMode::Curve { sensor: default_sensor(&u), points: PRESETS[1].1.to_vec() },
        };
        save_fan(&u, &id, mode);
    });
    let u = ui.clone();
    g.on_fixed_changed(move |id, v| {
        u.st.borrow_mut().fan_edits.insert(id.to_string(), FanMode::Fixed { percent: v.round() });
        refresh_fans(&u);
    });
    let u = ui.clone();
    g.on_fixed_commit(move |id, v| save_fan(&u, &id, FanMode::Fixed { percent: v.round() }));
    let u = ui.clone();
    g.on_set_sensor(move |id, i| {
        let sensor = temps(&u.st.borrow().sensors.hardware).get(i as usize).map(|(_, s)| s.id.clone());
        if let (Some(sensor), FanMode::Curve { points, .. }) = (sensor, mode_of(&u, &id)) {
            save_fan(&u, &id, FanMode::Curve { sensor, points });
        }
    });
    let u = ui.clone();
    g.on_preset(move |id, name| {
        if let Some((_, pts)) = PRESETS.iter().find(|(n, _)| *n == name.as_str()) {
            let sensor = match mode_of(&u, &id) {
                FanMode::Curve { sensor, .. } => sensor,
                _ => default_sensor(&u),
            };
            save_fan(&u, &id, FanMode::Curve { sensor, points: pts.to_vec() });
        }
    });
    let u = ui.clone();
    g.on_point_moved(move |id, i, x, y| {
        if let FanMode::Curve { sensor, mut points } = mode_of(&u, &id) {
            if let Some(p) = points.get_mut(i as usize) {
                *p = [(T_MIN + x * (T_MAX - T_MIN)).round(), (y * 100.0).round()];
            }
            u.st.borrow_mut().fan_edits.insert(id.to_string(), FanMode::Curve { sensor, points });
            refresh_fans(&u);
        }
    });
    let u = ui.clone();
    g.on_add_group(move || {
        let mut groups = u.core.settings().fan_groups;
        let n = (1..).find(|n| !groups.iter().any(|g| g.name == crate::i18n::trf("Group {}", &[n]))).unwrap_or(1);
        let id = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
        groups.push(crate::settings::FanGroup { id, name: crate::i18n::trf("Group {}", &[&n]), members: vec![], mode: FanMode::Auto });
        save_groups(&u, groups);
    });
    let u = ui.clone();
    g.on_remove_group(move |id| {
        let mut groups = u.core.settings().fan_groups;
        // Members keep running as the group did until set otherwise.
        if let Some(gid) = group_id(&id) {
            if let Some(g) = groups.iter().find(|g| g.id == gid) {
                for m in &g.members {
                    let _ = u.core.set_fan_mode(m, g.mode.clone());
                }
            }
            groups.retain(|g| g.id != gid);
        }
        u.st.borrow_mut().sensors.fans = u.core.sensors().fans;
        save_groups(&u, groups);
    });
    let u = ui.clone();
    g.on_rename_group(move |id, name| {
        let name = name.trim().to_string();
        if name.is_empty() {
            refresh_fans(&u);
            return;
        }
        let mut groups = u.core.settings().fan_groups;
        if let Some(g) = group_id(&id).and_then(|gid| groups.iter_mut().find(|g| g.id == gid)) {
            g.name = name;
        }
        save_groups(&u, groups);
    });
    let u = ui.clone();
    g.on_set_group(move |fan, index| {
        let mut groups = u.core.settings().fan_groups;
        for g in groups.iter_mut() {
            g.members.retain(|m| m != fan.as_str());
        }
        if index > 0 {
            if let Some(g) = groups.get_mut(index as usize - 1) {
                g.members.push(fan.to_string());
            }
        }
        save_groups(&u, groups);
    });
    let u = ui.clone();
    g.on_set_hide_inactive(move |on| {
        if let Err(e) = u.core.edit_settings(|s| s.hide_inactive_fans = on) {
            u.toast(e, true);
        }
        refresh_fans(&u);
    });
    let u = ui.clone();
    g.on_rename_fan(move |id, name| {
        let name = name.trim().to_string();
        let id = id.to_string();
        if let Err(e) = u.core.edit_settings(|s| {
            if name.is_empty() {
                s.fan_names.remove(&id);
            } else {
                s.fan_names.insert(id, name);
            }
        }) {
            u.toast(e, true);
        }
        refresh_fans(&u);
    });
    let u = ui.clone();
    g.on_curve_commit(move |id| {
        let edit = u.st.borrow().fan_edits.get(id.as_str()).cloned();
        if let Some(m) = edit {
            save_fan(&u, &id, m);
        }
    });
}

// ---------------------------------------------------------- network limits

pub fn refresh_limits_page(ui: &Rc<Ui>) {
    let st = ui.st.borrow();
    let snap = st.snap.clone();
    let mut list: Vec<_> = st.limits.values().cloned().collect();
    let error = st.limits_error.clone();
    drop(st);
    list.sort_by(|a, b| a.app.to_lowercase().cmp(&b.app.to_lowercase()));
    let rows: Vec<LimitRow> = list
        .iter()
        .map(|l| {
            let procs: Vec<_> = snap
                .as_ref()
                .map(|s| s.processes.iter().filter(|p| p.name.eq_ignore_ascii_case(&l.app)).collect())
                .unwrap_or_default();
            let icon = icons::get(procs.first().and_then(|p| p.exe.as_deref()));
            let (letter, tile) = icons::letter_tile(&l.app);
            LimitRow {
                app: l.app.clone().into(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                letter,
                tile,
                processes: procs.len().to_string().into(),
                down_limit: l.limit.down.map(format::rate).unwrap_or_else(|| "—".into()).into(),
                up_limit: l.limit.up.map(format::rate).unwrap_or_else(|| "—".into()).into(),
                down_rate: format::rate(l.down_rate).into(),
                up_rate: format::rate(l.up_rate).into(),
                dropped: l.dropped.to_string().into(),
            }
        })
        .collect();
    let w = ui.window();
    let g = w.global::<Limits>();
    g.set_rows(ModelRc::new(VecModel::from(rows)));
    g.set_error(error.unwrap_or_default().into());
}

/// Bytes per second as the dialog's amount and unit (0 = KB/s, 1 = MB/s).
fn split(v: Option<u64>) -> (bool, String, i32) {
    match v {
        None | Some(0) => (false, "1".into(), 1),
        Some(v) if v >= 1024 * 1024 && (v * 10) % (1024 * 1024) == 0 => (true, format!("{}", (v as f64 / 1048576.0 * 10.0).round() / 10.0), 1),
        Some(v) => (true, format!("{}", (v as f64 / 1024.0).round()), 0),
    }
}

fn amount(on: bool, text: &str, unit: i32) -> Option<u64> {
    if !on {
        return None;
    }
    let n: f64 = text.trim().replace(',', ".").parse().ok()?;
    (n > 0.0).then(|| (n * if unit == 1 { 1048576.0 } else { 1024.0 }).round() as u64)
}

pub fn open_limit_dialog(ui: &Rc<Ui>, app: &str) {
    ui.close_menu();
    let current = ui.st.borrow().limits.get(&app.to_lowercase()).cloned();
    let (d_on, d_n, d_u) = match &current {
        Some(c) => split(c.limit.down),
        // A new limit starts with download ticked: that is what people usually cap.
        None => (true, "1".into(), 1),
    };
    let (u_on, u_n, u_u) = split(current.as_ref().and_then(|c| c.limit.up));
    let w = ui.window();
    let s = w.global::<Shell>();
    s.set_limit_app(current.as_ref().map(|c| c.app.clone()).unwrap_or_else(|| app.to_string()).into());
    s.set_limit_has_current(current.is_some());
    s.set_limit_busy(false);
    s.set_limit_down_on(d_on);
    s.set_limit_down(d_n.into());
    s.set_limit_down_unit(d_u);
    s.set_limit_up_on(u_on);
    s.set_limit_up(u_n.into());
    s.set_limit_up_unit(u_u);
    s.set_limit_open(true);
}

fn apply_limit(ui: &Rc<Ui>, down: Option<u64>, up: Option<u64>) {
    let w = ui.window();
    let s = w.global::<Shell>();
    let app = s.get_limit_app().to_string();
    match ui.core.set_net_limit(&app, down, up) {
        Ok(()) => {
            ui.toast(if down.is_some() || up.is_some() { crate::i18n::trf("Limited {}", &[&app]) } else { crate::i18n::trf("Removed the limit on {}", &[&app]) }, false);
            s.set_limit_open(false);
        }
        Err(e) => ui.toast(e, true),
    }
    ui.refresh_limits();
    ui.refresh_page();
}

fn wire_limits(ui: &Rc<Ui>) {
    let w = ui.window();
    let s = w.global::<Shell>();
    let u = ui.clone();
    s.on_limit_apply(move || {
        let w = u.window();
        let s = w.global::<Shell>();
        let down = amount(s.get_limit_down_on(), &s.get_limit_down(), s.get_limit_down_unit());
        let up = amount(s.get_limit_up_on(), &s.get_limit_up(), s.get_limit_up_unit());
        if down.is_none() && up.is_none() {
            u.toast("Enter a speed above zero.", true);
            return;
        }
        apply_limit(&u, down, up);
    });
    let u = ui.clone();
    s.on_limit_remove(move || apply_limit(&u, None, None));
    let u = ui.clone();
    s.on_limit_cancel(move || u.window().global::<Shell>().set_limit_open(false));

    let g = w.global::<Limits>();
    let u = ui.clone();
    g.on_edit(move |app| open_limit_dialog(&u, &app));
    let u = ui.clone();
    g.on_remove(move |app| {
        match u.core.set_net_limit(&app, None, None) {
            Ok(()) => u.toast(crate::i18n::trf("Removed the limit on {}", &[&app]), false),
            Err(e) => u.toast(e, true),
        }
        u.refresh_limits();
        refresh_limits_page(&u);
    });
}

// ---------------------------------------------------------------- overlay

pub fn refresh_overlay_page(ui: &Rc<Ui>) {
    let o = ui.core.settings().overlay;
    let w = ui.window();
    let g = w.global::<OverlayCfg>();
    // Shown items in the overlay's order, then the rest in the default order.
    let label = |id: &str| crate::i18n::tr(METRICS.iter().find(|(m, _)| *m == id).map(|(_, l)| *l).unwrap_or(id));
    let mut metrics: Vec<Toggle> = o
        .metrics
        .iter()
        .filter(|m| METRICS.iter().any(|(id, _)| id == m))
        .map(|m| Toggle { id: m.as_str().into(), label: label(m).into(), on: true })
        .collect();
    metrics.extend(
        METRICS
            .iter()
            .filter(|(id, _)| !o.metrics.iter().any(|m| m == id))
            .map(|(id, l)| Toggle { id: (*id).into(), label: crate::i18n::tr(l).into(), on: false }),
    );
    g.set_metrics(ModelRc::new(VecModel::from(metrics)));
    g.set_position(POSITIONS.iter().position(|p| *p == o.position).unwrap_or(1) as i32);
    g.set_layout(LAYOUTS.iter().position(|l| *l == o.layout).unwrap_or(0) as i32);
    g.set_spacing(SPACINGS.iter().position(|l| *l == o.spacing).unwrap_or(1) as i32);
    g.set_scale(o.scale);
    g.set_opacity(o.opacity);
    g.set_show_app(o.show_app);
    g.set_shown(o.metrics.iter().filter(|m| METRICS.iter().any(|(id, _)| id == m)).count() as i32);
    g.set_bg_opacity(o.background_opacity);
    g.set_outline(o.text_outline);
    g.set_hotkey(o.hotkey.clone().into());
    g.set_visible(o.visible);
    let mut copy = o.clone();
    let colors: Vec<ColorChoice> = COLORS
        .iter()
        .map(|(id, label, swatches)| {
            let hex = color_slot(&mut copy, id).cloned().unwrap_or_default();
            ColorChoice {
                id: (*id).into(),
                label: crate::i18n::tr(label).into(),
                current: color_or(&hex, swatches[0]),
                hex: hex.into(),
                swatches: ModelRc::new(VecModel::from(swatches.iter().map(|h| color_or(h, h)).collect::<Vec<_>>())),
            }
        })
        .collect();
    g.set_colors(ModelRc::new(VecModel::from(colors)));
}

fn save_overlay(ui: &Rc<Ui>, o: OverlaySettings) {
    if let Err(e) = ui.core.set_overlay_settings(o.clone()) {
        ui.toast(e, true);
    }
    apply_overlay(ui, &o);
    refresh_overlay_page(ui);
}

pub fn toggle_overlay(ui: &Rc<Ui>) {
    let mut o = ui.core.settings().overlay;
    o.visible = !o.visible;
    save_overlay(ui, o);
}

thread_local! {
    /// Refreshes the overlay 4× a second while it is shown, so frame times stay live.
    static OVERLAY_TIMER: slint::Timer = slint::Timer::default();
}

/// Create, place or drop the overlay window. It exists only while shown.
pub fn apply_overlay(ui: &Rc<Ui>, o: &OverlaySettings) {
    if !o.visible {
        OVERLAY_TIMER.with(|t| t.stop());
        if let Some(ow) = ui.overlay.borrow_mut().take() {
            let _ = ow.hide();
        }
        super::hide_overlay_background();
        return;
    }
    {
        let mut slot = ui.overlay.borrow_mut();
        if slot.is_none() {
            match OverlayWindow::new() {
                Ok(ow) => *slot = Some(ow),
                Err(e) => {
                    drop(slot);
                    ui.toast(crate::i18n::trf("Could not open the overlay: {}", &[&e]), true);
                    return;
                }
            }
        }
        let ow = slot.as_ref().unwrap();
        ow.set_ui_scale(o.scale.clamp(0.5, 2.5));
        ow.set_horizontal(o.layout == "bar");
        apply_look(ow, o);
        ow.set_show_graph(o.metrics.iter().any(|m| m == "frameGraph"));
        if !ow.window().is_visible() {
            // Style the native window before it first appears, so it never shows
            // with a frame. It exists once the event loop runs; at start-up, try
            // again from the loop.
            if !super::has_native_window(ow.window()) {
                let tries = OVERLAY_TRIES.with(|t| { t.set(t.get() + 1); t.get() });
                if tries <= 20 {
                    drop(slot);
                    slint::Timer::single_shot(std::time::Duration::from_millis(25), || {
                        super::with_ui(|ui| apply_overlay(ui, &ui.core.settings().overlay));
                    });
                    return;
                }
            }
            OVERLAY_TRIES.with(|t| t.set(0));
            super::overlay_style(ow.window(), o.opacity, overlay_key(o));
            let _ = ow.show();
        }
        super::overlay_style(ow.window(), o.opacity, overlay_key(o));
    }
    OVERLAY_TIMER.with(|t| {
        if !t.running() {
            t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(250), || {
                super::with_ui(|ui| {
                    if let Some(d) = ui.core.overlay_now() {
                        on_overlay_data(ui, &d);
                    }
                })
            });
        }
    });
    if let Some(d) = ui.core.overlay_now() {
        on_overlay_data(ui, &d);
    }
}

/// Colors and sizes of the overlay window.
/// The see-through color of the text window: the background color one step off,
/// so the text's smoothed edges blend toward the background, not a fringe.
fn overlay_key(o: &OverlaySettings) -> slint::Color {
    let bg = color_or(&o.background, &OverlaySettings::default().background);
    let b = bg.blue();
    slint::Color::from_rgb_u8(bg.red(), bg.green(), if b < 255 { b + 1 } else { b - 1 })
}

fn apply_look(ow: &OverlayWindow, o: &OverlaySettings) {
    let d = OverlaySettings::default();
    let bg = color_or(&o.background, &d.background);
    ow.set_bg(bg);
    ow.set_key_color(overlay_key(o));
    super::overlay_background(bg, o.opacity.clamp(0.3, 1.0) * o.background_opacity.clamp(0.0, 1.0));
    if ow.window().is_visible() {
        super::overlay_style(ow.window(), o.opacity, overlay_key(o));
    }
    ow.set_bg_alpha(o.background_opacity.clamp(0.0, 1.0));
    ow.set_outline(o.text_outline);
    ow.set_value_color(color_or(&o.value_color, &d.value_color));
    ow.set_label_color(color_or(&o.label_color, &d.label_color));
    ow.set_accent(color_or(&o.accent_color, &d.accent_color));
    ow.set_warn(color_or(&o.warn_color, &d.warn_color));
    ow.set_line_h(match o.spacing.as_str() {
        "compact" => 18.0,
        "roomy" => 28.0,
        _ => 22.0,
    });
}

/// Put the overlay in its corner of the monitor the main window is on.
fn place_overlay(ui: &Ui, ow: &OverlayWindow, o: &OverlaySettings) {
    use slint::winit_030::WinitWindowAccessor;
    let main = ui.window();
    let monitor = main.window().with_winit_window(|w| w.current_monitor().or_else(|| w.primary_monitor())).flatten();
    let Some(m) = monitor else { return };
    let size = ow.window().size();
    let (w, h) = (size.width as i32, size.height as i32);
    let margin = (16.0 * m.scale_factor()) as i32;
    let (mx, my) = (m.position().x, m.position().y);
    let (mw, mh) = (m.size().width as i32, m.size().height as i32);
    let x = if o.position.ends_with("Right") { mx + mw - w - margin } else { mx + margin };
    let y = if o.position.starts_with("bottom") { my + mh - h - margin * 3 } else { my + margin };
    let pos = slint::PhysicalPosition::new(x, y);
    if ow.window().position() != pos {
        ow.window().set_position(pos);
    }
    // Fixed 8 px corners (scaled with the overlay).
    let r = (8.0 * o.scale.clamp(0.5, 2.5) as f64 * m.scale_factor()).round() as i32;
    super::place_overlay_background(ow.window(), x, y, w, h, r);
}

/// Frame-time graph: path in a 100×100 box, the scale's top in ms.
fn frame_graph(times: &[f32]) -> (String, f32) {
    let peak = times.iter().copied().fold(0.0f32, f32::max);
    // Steps that read well for frame times: 60, 30, 20, 10 fps and slower.
    let top = [16.7f32, 33.3, 50.0, 100.0, 200.0, 500.0].into_iter().find(|t| peak <= *t).unwrap_or(1000.0);
    if times.len() < 2 {
        return (String::new(), top);
    }
    let last = (times.len() - 1) as f32;
    let mut path = String::with_capacity(times.len() * 14);
    for (i, t) in times.iter().enumerate() {
        let x = i as f32 / last * 100.0;
        let y = 100.0 - (t / top).clamp(0.0, 1.0) * 100.0;
        path.push_str(&format!("{}{x:.2} {y:.2} ", if i == 0 { "M " } else { "L " }));
    }
    (path, top)
}

pub fn on_overlay_data(ui: &Rc<Ui>, d: &OverlayPayload) {
    let Some(ow) = ui.overlay.borrow().as_ref().map(|o| o.as_weak()) else { return };
    let Some(ow) = ow.upgrade() else { return };
    let o = ui.core.settings().overlay;
    super::ensure_overlay_style(ow.window(), o.opacity, overlay_key(&o));
    let lines = overlay_lines(&o.metrics, d, o.show_app);
    // Redraw only what changed: this runs 4× a second.
    let cur = ow.get_lines();
    let same = cur.row_count() == lines.len() && lines.iter().enumerate().all(|(i, l)| cur.row_data(i).as_ref() == Some(l));
    if !same {
        ow.set_lines(ModelRc::new(VecModel::from(lines)));
    }
    if o.metrics.iter().any(|m| m == "frameGraph") {
        let (path, top) = frame_graph(&d.frame_times);
        ow.set_graph_path(path.into());
        ow.set_graph_max(format!("{top:.0} ms").into());
        ow.set_graph_label(d.frame_ms.map(|m| format!("{m:.1} ms")).unwrap_or_else(|| "—".into()).into());
    }
    place_overlay(ui, &ow, &o);
}

fn overlay_lines(metrics: &[String], d: &OverlayPayload, show_app: bool) -> Vec<OverlayLine> {
    let has = |m: &str| metrics.iter().any(|x| x == m);
    let temp = |v: Option<f32>| v.map(format::temp).unwrap_or_else(|| "—".into());
    let dash = || "—".to_string();
    let mut lines = vec![];
    for m in metrics {
        let line = |key: &str, value: String, extra: String, tone: i32| OverlayLine { key: key.into(), value: value.into(), extra: extra.into(), tone };
        let l = match m.as_str() {
            "fps" => line(
                "FPS",
                d.fps.map(|f| format!("{}", f.round())).unwrap_or_else(dash),
                if d.fps.is_none() && d.fps_error.is_some() {
                    "needs admin".into()
                } else if show_app {
                    d.fps_app.clone().unwrap_or_default()
                } else {
                    String::new()
                },
                1,
            ),
            "fpsLow" => line("1% LOW", d.fps_low.map(|f| format!("{}", f.round())).unwrap_or_else(dash), String::new(), 0),
            "frametime" => line("FRAME", d.frame_ms.map(|m| format!("{m:.1}")).unwrap_or_else(dash), "ms".into(), 0),
            "frameGraph" => continue, // drawn as a graph
            "cpu" => line("CPU", format::pct(d.cpu), if has("cpuTemp") { temp(d.cpu_temp) } else { String::new() }, 3),
            "cpuTemp" if has("cpu") => continue,
            "cpuTemp" => line("CPU", temp(d.cpu_temp), String::new(), 2),
            "cpuClock" => line("CLK", format::ghz(d.cpu_mhz), String::new(), 0),
            "gpu" => line("GPU", d.gpu.map(format::pct).unwrap_or_else(dash), if has("gpuTemp") { temp(d.gpu_temp) } else { String::new() }, 3),
            "gpuTemp" if has("gpu") => continue,
            "gpuTemp" => line("GPU", temp(d.gpu_temp), String::new(), 2),
            "vram" => line("VRAM", d.vram_used.map(format::bytes).unwrap_or_else(dash), String::new(), 0),
            "ram" => line("RAM", format::pct(d.ram), format::bytes(d.ram_used), 0),
            "net" => line("NET", format!("↓ {}", format::bits(d.net_rx)), format!("↑ {}", format::bits(d.net_tx)), 0),
            "time" => line("TIME", crate::win::local_clock(), String::new(), 0),
            _ => continue,
        };
        lines.push(l);
    }
    lines
}

/// Key name for a recorded shortcut, e.g. "O", "5", "F9".
fn key_name(text: &str) -> Option<String> {
    let c = text.chars().next()?;
    let code = c as u32;
    if (0xF704..=0xF70F).contains(&code) {
        return Some(format!("F{}", code - 0xF704 + 1));
    }
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    None
}

fn wire_overlay(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<OverlayCfg>();
    let u = ui.clone();
    g.on_toggle_metric(move |id| {
        let mut o = u.core.settings().overlay;
        if o.metrics.iter().any(|m| m == id.as_str()) {
            o.metrics.retain(|m| m != id.as_str());
        } else {
            // A newly shown item goes to the end; the arrows move it.
            o.metrics.push(id.to_string());
        }
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_position(move |i| {
        let mut o = u.core.settings().overlay;
        o.position = POSITIONS[(i.max(0) as usize).min(3)].into();
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_move_metric_to(move |id, to| {
        let mut o = u.core.settings().overlay;
        o.metrics.retain(|m| METRICS.iter().any(|(k, _)| k == m));
        let Some(from) = o.metrics.iter().position(|m| m == id.as_str()) else { return };
        let item = o.metrics.remove(from);
        let to = (to.max(0) as usize).min(o.metrics.len());
        o.metrics.insert(to, item);
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_bg_opacity(move |v| {
        let mut o = u.core.settings().overlay;
        o.background_opacity = v;
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_outline(move |v| {
        let mut o = u.core.settings().overlay;
        o.text_outline = v;
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_preview_color(move |id, c| {
        let mut o = u.core.settings().overlay;
        if let Some(slot) = color_slot(&mut o, &id) {
            *slot = to_hex(c);
        }
        if let Some(ow) = u.overlay.borrow().as_ref() {
            apply_look(ow, &o);
        }
    });
    let u = ui.clone();
    g.on_set_spacing(move |i| {
        let mut o = u.core.settings().overlay;
        o.spacing = SPACINGS[(i.max(0) as usize).min(SPACINGS.len() - 1)].into();
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_show_app(move |v| {
        let mut o = u.core.settings().overlay;
        o.show_app = v;
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_color(move |id, text| {
        let Some(c) = parse_hex(&text) else {
            u.toast(format!("\"{text}\" is not a color. Use #rrggbb, for example #1c1c1e."), true);
            refresh_overlay_page(&u);
            return;
        };
        let mut o = u.core.settings().overlay;
        if let Some(slot) = color_slot(&mut o, &id) {
            *slot = to_hex(c);
        }
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_pick_color(move |id, c| {
        let mut o = u.core.settings().overlay;
        if let Some(slot) = color_slot(&mut o, &id) {
            *slot = to_hex(c);
        }
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_reset_look(move || {
        let mut o = u.core.settings().overlay;
        o.reset_look();
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_layout(move |i| {
        let mut o = u.core.settings().overlay;
        o.layout = LAYOUTS[(i.max(0) as usize).min(LAYOUTS.len() - 1)].into();
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_scale(move |v| {
        let mut o = u.core.settings().overlay;
        o.scale = v;
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_set_opacity(move |v| {
        let mut o = u.core.settings().overlay;
        o.opacity = v;
        save_overlay(&u, o);
    });
    let u = ui.clone();
    g.on_toggle_visible(move || toggle_overlay(&u));
    let u = ui.clone();
    g.on_hotkey_pressed(move |text, ctrl, alt, shift| {
        let Some(key) = key_name(&text) else { return };
        if !(ctrl || alt || shift) {
            return; // A shortcut needs a modifier, or it would swallow typing.
        }
        let mods: Vec<&str> = [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift")].iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
        let combo = format!("{}+{key}", mods.join("+"));
        match super::hotkey::set(&combo) {
            Ok(()) => {
                let mut o = u.core.settings().overlay;
                o.hotkey = combo;
                save_overlay(&u, o);
                u.window().global::<OverlayCfg>().set_recording(false);
            }
            Err(e) => u.toast(e, true),
        }
    });
}

// --------------------------------------------------------------- settings

thread_local! {
    /// Result of the last update check: newer release, status text, check running.
    static UPDATE: std::cell::RefCell<(Option<crate::update::Release>, String, bool)> = Default::default();
    /// Attempts to find the overlay's native window before showing it.
    static OVERLAY_TRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Installing an update: Some(download share, or -1 while unpacking and copying).
    static INSTALL: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// Download and install the release found by the last check, then restart into it.
fn install_update(ui: &Rc<Ui>) {
    let Some(rel) = UPDATE.with(|u| u.borrow().0.clone()) else { return };
    if INSTALL.with(|i| i.get()).is_some() {
        return;
    }
    INSTALL.with(|i| i.set(Some(0.0)));
    refresh_settings(ui);
    let set_progress = |p: Option<f32>| {
        let _ = slint::invoke_from_event_loop(move || {
            INSTALL.with(|i| i.set(p));
            super::with_ui(|ui| refresh_settings(ui));
        });
    };
    std::thread::spawn(move || {
        let r = crate::update::install(&rel, |p| set_progress(Some(if p >= 1.0 { -1.0 } else { p })));
        let version = rel.version.clone();
        let _ = slint::invoke_from_event_loop(move || {
            super::with_ui(|ui| match r {
                Ok(()) => {
                    crate::diag::log(&format!("installed update {version}; restarting"));
                    crate::update::RESTART.store(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = slint::quit_event_loop();
                }
                Err(e) => {
                    crate::diag::log(&format!("update failed: {e}"));
                    INSTALL.with(|i| i.set(None));
                    UPDATE.with(|u| u.borrow_mut().1 = crate::i18n::tr(&e));
                    ui.toast(crate::i18n::tr(&e), true);
                    refresh_settings(ui);
                }
            })
        });
    });
}

/// Look for a newer release in the background. `manual` = the Check now button
/// (always runs, and says when there is nothing new).
pub fn check_for_updates(ui: &Rc<Ui>, manual: bool) {
    if !manual && !ui.core.settings().check_updates {
        return;
    }
    if UPDATE.with(|u| u.borrow().2) {
        return;
    }
    UPDATE.with(|u| u.borrow_mut().2 = true);
    refresh_settings(ui);
    std::thread::spawn(move || {
        let r = crate::update::latest();
        let _ = slint::invoke_from_event_loop(move || {
            super::with_ui(|ui| {
                let current = env!("CARGO_PKG_VERSION");
                let (release, text) = match r {
                    Ok(rel) if crate::update::is_newer(&rel.version, current) => {
                        let text = crate::i18n::trf("Version {} is available (you have {}).", &[&rel.version, &current]);
                        ui.toast(crate::i18n::trf("Task Manager {} is available. Update it in Settings.", &[&rel.version]), false);
                        (Some(rel), text)
                    }
                    Ok(_) => (None, if manual { crate::i18n::trf("You have the latest version ({}).", &[&current]) } else { String::new() }),
                    Err(e) => (None, if manual { crate::i18n::tr(&e) } else { String::new() }),
                };
                UPDATE.with(|u| *u.borrow_mut() = (release, text, false));
                refresh_settings(ui);
            })
        });
    });
}

pub fn refresh_settings(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<SettingsCfg>();
    let s = ui.core.settings();
    g.set_check_updates(s.check_updates);
    // "Windows language (…)" first, then each language by its own name.
    let system = crate::i18n::system_language();
    let system_name = crate::i18n::LANGUAGES.iter().find(|(c, _)| *c == system).map(|(_, n)| *n).unwrap_or("English");
    let mut langs: Vec<SharedString> = vec![crate::i18n::trf("Windows language ({})", &[&system_name]).into()];
    langs.extend(crate::i18n::LANGUAGES.iter().map(|(_, n)| SharedString::from(*n)));
    g.set_language_options(ModelRc::new(VecModel::from(langs)));
    g.set_language_index(crate::i18n::LANGUAGES.iter().position(|(c, _)| *c == s.language).map(|i| i as i32 + 1).unwrap_or(0));
    UPDATE.with(|u| {
        let u = u.borrow();
        g.set_update_available(u.0.is_some());
        g.set_update_text(u.1.clone().into());
        g.set_checking(u.2);
    });
    let install = INSTALL.with(|i| i.get());
    g.set_installing(install.is_some());
    g.set_install_progress(install.unwrap_or(0.0));
    g.set_can_install(crate::update::can_install());
    g.set_always_on_top(ui.core.settings().always_on_top);
    g.set_run_in_background(ui.core.settings().run_in_background);
    g.set_admin_text(crate::i18n::tr(if crate::win::proc::is_elevated() { "Running as administrator" } else { "Not running as administrator" }).into());
    g.set_version(format!("Task Manager {}", env!("CARGO_PKG_VERSION")).into());
}

fn wire_settings(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<SettingsCfg>();
    // Reading the task list takes a moment; once per start is enough.
    g.set_run_at_startup(crate::win::autostart::enabled());
    let u = ui.clone();
    g.on_set_run_at_startup(move |on| {
        let r = crate::win::autostart::set(on);
        if let Err(e) = &r {
            u.toast(e.clone(), true);
        }
        u.window().global::<SettingsCfg>().set_run_at_startup(crate::win::autostart::enabled());
    });
    let u = ui.clone();
    g.on_set_language(move |i| {
        let code = if i <= 0 { String::new() } else { crate::i18n::LANGUAGES.get(i as usize - 1).map(|(c, _)| c.to_string()).unwrap_or_default() };
        crate::i18n::set(crate::i18n::resolve(&code));
        if let Err(e) = u.core.edit_settings(|s| s.language = code) {
            u.toast(e, true);
        }
        // Texts built in Rust are rebuilt now; the rest follow on their own.
        u.relabel();
    });
    let u = ui.clone();
    g.on_set_check_updates(move |on| {
        if let Err(e) = u.core.set_check_updates(on) {
            u.toast(e, true);
        }
        refresh_settings(&u);
    });
    let u = ui.clone();
    g.on_check_now(move || check_for_updates(&u, true));
    let u = ui.clone();
    g.on_install_update(move || install_update(&u));
    let u = ui.clone();
    g.on_open_update(move || {
        let url = UPDATE.with(|x| x.borrow().0.as_ref().map(|r| r.url.clone())).unwrap_or_else(|| crate::update::RELEASES.into());
        if let Err(e) = crate::win::proc::open_url(&url) {
            u.toast(e, true);
        }
    });
    let u = ui.clone();
    ui.window().global::<SettingsCfg>().on_set_run_in_background(move |on| {
        if let Err(e) = u.core.set_run_in_background(on) {
            u.toast(e, true);
        }
        refresh_settings(&u);
    });
    let u = ui.clone();
    ui.window().global::<SettingsCfg>().on_set_always_on_top(move |on| {
        match u.core.set_always_on_top(on) {
            Ok(()) => super::set_always_on_top(&u.window(), on),
            Err(e) => u.toast(e, true),
        }
        refresh_settings(&u);
    });
}

pub fn wire(ui: &Rc<Ui>) {
    wire_fans(ui);
    wire_limits(ui);
    wire_overlay(ui);
    wire_settings(ui);
}

/// Keep `HashMap` in scope for State's field type.
pub type FanEdits = HashMap<String, FanMode>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_amounts_round_trip() {
        assert_eq!(split(Some(1024 * 1024)), (true, "1".into(), 1));
        assert_eq!(split(Some(500 * 1024)), (true, "500".into(), 0));
        assert_eq!(amount(true, "1,5", 1), Some(1_572_864));
        assert_eq!(amount(true, "0", 0), None);
        assert_eq!(amount(false, "5", 0), None);
        assert_eq!(key_name("o"), Some("O".into()));
        assert_eq!(key_name("\u{F70C}"), Some("F9".into()));
    }
}

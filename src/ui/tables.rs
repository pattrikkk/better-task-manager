//! Startup apps, Users, Details and Services: one shared table, filled for
//! whichever of these pages is showing.

use std::cmp::Ordering;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{format, icons, processes, svg, MenuItem, Ui};
use crate::win::services::{self, Service};
use crate::win::startup::{self, StartupItem};
use crate::{SortState, Table, TableColumn, TableRow};

pub const PAGES: [&str; 5] = ["startup", "users", "details", "services", "history"];

const KEY_UP: &str = "\u{F700}";
const KEY_DOWN: &str = "\u{F701}";
const KEY_DELETE: &str = "\u{7F}";
const KEY_RETURN: &str = "\n";
const KEY_MENU: &str = "\u{F735}";
const KEY_F10: &str = "\u{F70D}";

/// Per-page table state.
#[derive(Default, Clone)]
pub struct TableState {
    pub sort_key: String,
    pub sort_desc: bool,
    pub query: String,
    pub selected: Option<String>,
    /// Row keys in display order (parallel to the model).
    pub keys: Vec<String>,
}

#[derive(Default)]
pub struct Data {
    pub startup: Option<Result<Vec<StartupItem>, String>>,
    pub services: Option<Result<Vec<Service>, String>>,
    pub loading_startup: bool,
    pub loading_services: bool,
}

struct Col {
    key: &'static str,
    label: &'static str,
    width: f32,
    right: bool,
    sortable: bool,
}

const fn col(key: &'static str, label: &'static str, width: f32, right: bool) -> Col {
    Col { key, label, width, right, sortable: true }
}

/// One table line before it becomes a model row.
struct Line {
    key: String,
    cells: Vec<String>,
    /// Sort values per column (numbers sort numerically).
    sort: Vec<SortVal>,
    heat: Vec<f32>,
    icon_path: Option<String>,
    letter_from: Option<String>,
    dim: bool,
}

#[derive(Clone)]
enum SortVal {
    Num(f64),
    Text(String),
}

fn cmp(a: &SortVal, b: &SortVal) -> Ordering {
    match (a, b) {
        (SortVal::Num(x), SortVal::Num(y)) => x.total_cmp(y),
        (SortVal::Text(x), SortVal::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        _ => Ordering::Equal,
    }
}

fn t(s: impl Into<String>) -> SortVal {
    SortVal::Text(s.into())
}
fn n(v: impl Into<f64>) -> SortVal {
    SortVal::Num(v.into())
}

fn columns(page: &str, has_gpu: bool) -> Vec<Col> {
    match page {
        "startup" => vec![
            col("name", "Name", 0.0, false),
            col("publisher", "Publisher", 220.0, false),
            col("status", "Status", 110.0, false),
            col("source", "Source", 200.0, false),
        ],
        "users" => vec![
            col("user", "User", 0.0, false),
            col("session", "Session", 150.0, false),
            col("state", "Status", 110.0, false),
            col("processes", "Processes", 100.0, true),
            col("cpu", "CPU", 80.0, true),
            col("memory", "Memory", 100.0, true),
            col("disk", "Disk", 100.0, true),
        ],
        "details" => {
            // The path takes what is left, so the table fits without sideways
            // scrolling; session and disk are on the Users and Processes pages.
            let mut v = vec![
                col("name", "Name", 200.0, false),
                col("pid", "PID", 68.0, true),
                Col { sortable: false, ..col("status", "Status", 88.0, false) },
                col("user", "User name", 130.0, false),
                col("cpu", "CPU", 68.0, true),
                col("memory", "Memory", 92.0, true),
            ];
            if has_gpu {
                v.push(col("gpu", "GPU", 64.0, true));
            }
            v.push(col("exe", "Image path", 0.0, false));
            v
        }
        "history" => vec![
            col("name", "Name", 0.0, false),
            col("cpu", "CPU time", 110.0, true),
            col("gpu", "GPU time", 110.0, true),
            col("disk", "Disk", 100.0, true),
            col("run", "Running time", 120.0, true),
            col("seen", "Last used", 170.0, false),
        ],
        _ => vec![
            col("name", "Name", 220.0, false),
            col("pid", "PID", 72.0, true),
            col("display", "Description", 0.0, false),
            col("state", "Status", 110.0, false),
            col("start", "Startup type", 130.0, false),
        ],
    }
}

fn lines(ui: &Ui, page: &str) -> (Vec<Line>, Option<String>, String) {
    let st = ui.st.borrow();
    let data = &st.tables_data;
    match page {
        "startup" => match &data.startup {
            None => (vec![], None, crate::i18n::tr("Loading…").into()),
            Some(Err(e)) => (vec![], Some(e.clone()), String::new()),
            Some(Ok(items)) => {
                let lines = items
                    .iter()
                    .map(|it| Line {
                        key: it.id.clone(),
                        cells: vec![
                            it.name.clone(),
                            if it.publisher.is_empty() { "—".into() } else { it.publisher.clone() },
                            if it.enabled { crate::i18n::tr("Enabled").into() } else { crate::i18n::tr("Disabled").into() },
                            it.source.clone(),
                        ],
                        sort: vec![t(&it.name), t(&it.publisher), n(it.enabled as u8), t(&it.source)],
                        heat: vec![],
                        icon_path: it.path.clone(),
                        letter_from: Some(it.name.clone()),
                        dim: !it.enabled,
                    })
                    .collect();
                (lines, None, crate::i18n::tr("No startup apps.").into())
            }
        },
        "users" => {
            let users = ui.core.users();
            let lines = users
                .iter()
                .map(|u| Line {
                    key: u.session.id.to_string(),
                    cells: vec![
                        u.session.user.clone(),
                        format!("{} ({})", u.session.id, u.session.station),
                        u.session.state.clone(),
                        u.processes.to_string(),
                        format::pct1(u.cpu),
                        format::bytes(u.memory),
                        format::rate(u.disk_per_sec),
                    ],
                    sort: vec![
                        t(&u.session.user),
                        n(u.session.id),
                        t(&u.session.state),
                        n(u.processes as f64),
                        n(u.cpu),
                        n(u.memory as f64),
                        n(u.disk_per_sec as f64),
                    ],
                    heat: vec![],
                    icon_path: None,
                    letter_from: Some(u.session.user.clone()),
                    dim: false,
                })
                .collect();
            (lines, None, crate::i18n::tr("Loading…").into())
        }
        "details" => {
            let Some(snap) = st.snap.clone() else { return (vec![], None, String::new()) };
            let has_gpu = snap.gpu.is_some();
            let lines = snap
                .processes
                .iter()
                .map(|p| {
                    let suspended = ui.core.is_suspended(p.pid, p.start_time);
                    let status = if suspended { "Suspended" } else if st.efficiency.contains(&(p.pid, p.start_time)) { "Efficiency" } else { "Running" };
                    let mut cells = vec![
                        p.name.clone(),
                        p.pid.to_string(),
                        crate::i18n::tr(status),
                        p.user.clone().unwrap_or_else(|| "—".into()),
                        format::pct1(p.cpu),
                        format::bytes(p.memory),
                    ];
                    let mut sort = vec![
                        t(&p.name),
                        n(p.pid),
                        t(status),
                        t(p.user.clone().unwrap_or_default()),
                        n(p.cpu),
                        n(p.memory as f64),
                    ];
                    let mut heat = vec![0.0; 4];
                    heat.push((p.cpu / 25.0).clamp(0.0, 1.0));
                    heat.push((p.memory as f32 / (1024.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0));
                    if has_gpu {
                        cells.push(format::pct1(p.gpu.unwrap_or(0.0)));
                        sort.push(n(p.gpu.unwrap_or(0.0)));
                        heat.push((p.gpu.unwrap_or(0.0) / 50.0).clamp(0.0, 1.0));
                    }
                    cells.push(p.exe.clone().unwrap_or_else(|| "—".into()));
                    sort.push(t(p.exe.clone().unwrap_or_default()));
                    Line {
                        key: format!("{}-{}", p.pid, p.start_time),
                        cells,
                        sort,
                        heat,
                        icon_path: p.exe.clone(),
                        letter_from: Some(p.name.clone()),
                        dim: false,
                    }
                })
                .collect();
            (lines, None, crate::i18n::tr("No processes match.").into())
        }
        "history" => {
            let h = ui.core.app_history();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let lines = h
                .apps
                .iter()
                // Apps that never used anything measurable are noise.
                .filter(|(_, a)| a.cpu_secs >= 1.0 || a.gpu_secs >= 1.0 || a.disk_bytes >= 1_048_576.0)
                .map(|(k, a)| Line {
                    key: k.clone(),
                    cells: vec![
                        a.name.clone(),
                        format::duration(a.cpu_secs as u64),
                        format::duration(a.gpu_secs as u64),
                        format::bytes(a.disk_bytes as u64),
                        format::duration(a.run_secs as u64),
                        if now.saturating_sub(a.last_seen) < 15 { crate::i18n::tr("Running now").into() } else { format::date_time(a.last_seen) },
                    ],
                    sort: vec![t(&a.name), n(a.cpu_secs), n(a.gpu_secs), n(a.disk_bytes), n(a.run_secs), n(a.last_seen as f64)],
                    heat: vec![],
                    icon_path: a.exe.clone(),
                    letter_from: Some(a.name.clone()),
                    dim: now.saturating_sub(a.last_seen) >= 15,
                })
                .collect();
            (lines, None, crate::i18n::tr("Nothing recorded yet. Apps appear here once they have used the CPU, GPU or disk while Task Manager was running.").into())
        }
        _ => match &data.services {
            None => (vec![], None, crate::i18n::tr("Loading…").into()),
            Some(Err(e)) => (vec![], Some(e.clone()), String::new()),
            Some(Ok(list)) => {
                let lines = list
                    .iter()
                    .map(|s| Line {
                        key: s.name.clone(),
                        cells: vec![
                            s.name.clone(),
                            if s.pid > 0 { s.pid.to_string() } else { String::new() },
                            s.display_name.clone(),
                            crate::i18n::tr(&s.state),
                            crate::i18n::tr(&s.start_type),
                        ],
                        sort: vec![t(&s.name), n(s.pid), t(&s.display_name), t(&s.state), t(&s.start_type)],
                        heat: vec![],
                        icon_path: None,
                        letter_from: None,
                        dim: s.state != "Running",
                    })
                    .collect();
                (lines, None, crate::i18n::tr("No services match.").into())
            }
        },
    }
}

pub fn refresh(ui: &Rc<Ui>) {
    let page = ui.st.borrow().page.clone();
    if !PAGES.contains(&page.as_str()) {
        return;
    }
    let has_gpu = ui.st.borrow().snap.as_ref().is_some_and(|s| s.gpu.is_some());
    let cols = columns(&page, has_gpu);
    let (mut lines, error, empty) = lines(ui, &page);
    let ts = ui.st.borrow_mut().tables.entry(page.clone()).or_insert_with(|| default_state(&page)).clone();

    // Filter
    let q = ts.query.trim().to_lowercase();
    if !q.is_empty() {
        lines.retain(|l| l.cells.iter().any(|c| c.to_lowercase().contains(&q)));
    }
    // Sort
    if let Some(ci) = cols.iter().position(|c| c.key == ts.sort_key) {
        lines.sort_by(|a, b| {
            let c = cmp(&a.sort[ci], &b.sort[ci]);
            if ts.sort_desc {
                c.reverse()
            } else {
                c
            }
        });
    }

    let w = ui.window();
    let g = w.global::<Table>();
    let fixed: f32 = cols.iter().map(|c| c.width).sum();
    let col_models: Vec<TableColumn> = cols
        .iter()
        .map(|c| TableColumn {
            key: c.key.into(),
            label: crate::i18n::tr(c.label).into(),
            total: SharedString::new(),
            width: c.width,
            align: c.right as i32,
            sortable: c.sortable,
        })
        .collect();
    let rows: Vec<TableRow> = lines
        .iter()
        .map(|l| {
            let icon = icons::get(l.icon_path.as_deref());
            let (letter, tile) = match &l.letter_from {
                Some(name) => icons::letter_tile(name),
                None => (SharedString::new(), slint::Color::default()),
            };
            TableRow {
                key: l.key.clone().into(),
                cells: ModelRc::new(VecModel::from(l.cells.iter().map(|c| SharedString::from(c.as_str())).collect::<Vec<_>>())),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                letter,
                tile,
                dim: l.dim,
                selected: ts.selected.as_deref() == Some(l.key.as_str()),
                heat: ModelRc::new(VecModel::from(l.heat.clone())),
            }
        })
        .collect();
    let count = rows.len();

    let (title, subtitle, placeholder) = match page.as_str() {
        "startup" => ("Startup apps", crate::i18n::trf("{} apps", &[&count]), "Search startup apps"),
        "users" => ("Users", crate::i18n::trf("{} signed in", &[&count]), ""),
        "details" => ("Details", crate::i18n::trf("{} processes", &[&count]), "Search name, PID, user or path"),
        "history" => (
            "App history",
            crate::i18n::trf("{} apps · recorded since {}", &[&count, &format::date_time(ui.core.app_history().since)]),
            "Search apps",
        ),
        _ => ("Services", crate::i18n::trf("{} services", &[&count]), "Search services"),
    };
    g.set_title(crate::i18n::tr(title).into());
    g.set_subtitle(subtitle.into());
    g.set_has_search(page != "users");
    g.set_search_placeholder(crate::i18n::tr(placeholder).into());
    g.set_empty_text(empty.into());
    g.set_error(error.unwrap_or_default().into());
    g.set_fixed_width(fixed);
    g.set_columns(ModelRc::new(VecModel::from(col_models)));
    g.set_sort(SortState { key: ts.sort_key.clone().into(), desc: ts.sort_desc });
    if g.get_query().as_str() != ts.query {
        g.set_query(ts.query.clone().into());
    }
    // Rows: reuse the model so the list keeps its scroll position.
    super::sync_model(&ui.table_model, rows);

    // Page buttons follow the selection.
    let sel = ts.selected.clone();
    let st = ui.st.borrow();
    let (a1, a1_on, a1_danger, a2, a2_on) = match page.as_str() {
        "startup" => {
            let item = selected_startup(&st.tables_data, sel.as_deref());
            match item {
                Some(it) if it.enabled => ("Disable".to_string(), true, false, String::new(), false),
                Some(_) => ("Enable".to_string(), true, false, String::new(), false),
                None => ("Disable".to_string(), false, false, String::new(), false),
            }
        }
        "details" => ("End task".to_string(), sel.is_some(), true, String::new(), false),
        "history" => ("Delete usage history".to_string(), count > 0, true, String::new(), false),
        "services" => {
            let svc = selected_service(&st.tables_data, sel.as_deref());
            let running = svc.is_some_and(|s| s.state == "Running");
            let busy = st.tables_data.loading_services;
            ("Stop".to_string(), running && !busy, false, "Start".to_string(), svc.is_some() && !running && !busy)
        }
        _ => (String::new(), false, false, String::new(), false),
    };
    drop(st);
    g.set_action1(crate::i18n::tr(&a1).into());
    g.set_action1_enabled(a1_on);
    g.set_action1_danger(a1_danger);
    g.set_action2(crate::i18n::tr(&a2).into());
    g.set_action2_enabled(a2_on);
    ui.st.borrow_mut().tables.entry(page).or_default().keys = lines.into_iter().map(|l| l.key).collect();
}

fn selected_startup<'a>(d: &'a Data, key: Option<&str>) -> Option<&'a StartupItem> {
    d.startup.as_ref()?.as_ref().ok()?.iter().find(|i| Some(i.id.as_str()) == key)
}

fn selected_service<'a>(d: &'a Data, key: Option<&str>) -> Option<&'a Service> {
    d.services.as_ref()?.as_ref().ok()?.iter().find(|s| Some(s.name.as_str()) == key)
}

/// Load the slow lists (registry, service manager) off the interface thread.
pub fn load(ui: &Rc<Ui>, page: &str) {
    match page {
        "startup" => {
            if ui.st.borrow().tables_data.loading_startup {
                return;
            }
            ui.st.borrow_mut().tables_data.loading_startup = true;
            std::thread::spawn(|| {
                let list = startup::list();
                let _ = slint::invoke_from_event_loop(move || {
                    super::with_ui(|ui| {
                        {
                            let mut st = ui.st.borrow_mut();
                            st.tables_data.startup = Some(Ok(list));
                            st.tables_data.loading_startup = false;
                        }
                        ui.refresh_page();
                    })
                });
            });
        }
        "services" => {
            if ui.st.borrow().tables_data.loading_services {
                return;
            }
            ui.st.borrow_mut().tables_data.loading_services = true;
            std::thread::spawn(|| {
                let list = services::list();
                let _ = slint::invoke_from_event_loop(move || {
                    super::with_ui(|ui| {
                        {
                            let mut st = ui.st.borrow_mut();
                            st.tables_data.services = Some(list);
                            st.tables_data.loading_services = false;
                        }
                        ui.refresh_page();
                    })
                });
            });
        }
        _ => {}
    }
}

fn default_state(page: &str) -> TableState {
    match page {
        "users" => TableState { sort_key: "user".into(), ..Default::default() },
        // Busiest first, like Windows' own App history.
        "history" => TableState { sort_key: "cpu".into(), sort_desc: true, ..Default::default() },
        _ => TableState { sort_key: "name".into(), ..Default::default() },
    }
}

fn current(ui: &Ui) -> (String, TableState) {
    let st = ui.st.borrow();
    let page = st.page.clone();
    let ts = st.tables.get(&page).cloned().unwrap_or_default();
    (page, ts)
}

fn with_state(ui: &Rc<Ui>, f: impl FnOnce(&mut TableState)) {
    {
        let mut st = ui.st.borrow_mut();
        let page = st.page.clone();
        f(st.tables.entry(page.clone()).or_insert_with(|| default_state(&page)));
    }
    refresh(ui);
}

fn process_for(ui: &Ui, key: &str) -> Option<crate::engine::model::ProcessRow> {
    let st = ui.st.borrow();
    let snap = st.snap.as_ref()?;
    snap.processes.iter().find(|p| format!("{}-{}", p.pid, p.start_time) == key).cloned()
}

fn toggle_startup(ui: &Rc<Ui>, key: &str) {
    let item = selected_startup(&ui.st.borrow().tables_data, Some(key)).cloned();
    let Some(it) = item else { return };
    match startup::set_enabled(&it.id, !it.enabled) {
        Ok(()) => {
            ui.toast(
                if it.enabled {
                    crate::i18n::trf("{} won't start with Windows", &[&it.name])
                } else {
                    crate::i18n::trf("{} will start with Windows", &[&it.name])
                },
                false,
            );
            if let Some(Ok(list)) = &mut ui.st.borrow_mut().tables_data.startup {
                if let Some(x) = list.iter_mut().find(|x| x.id == it.id) {
                    x.enabled = !it.enabled;
                }
            }
        }
        Err(e) => ui.toast(e, true),
    }
    refresh(ui);
}

fn service_action(ui: &Rc<Ui>, name: String, action: &'static str) {
    let svc = selected_service(&ui.st.borrow().tables_data, Some(&name)).cloned();
    let Some(s) = svc else { return };
    let go = move |ui: &Rc<Ui>| {
        ui.st.borrow_mut().tables_data.loading_services = true;
        refresh(ui);
        let (name, display) = (s.name.clone(), s.display_name.clone());
        // Starting and stopping can take seconds; keep the window responsive.
        std::thread::spawn(move || {
            let r = match action {
                "start" => services::start(&name),
                "stop" => services::stop(&name),
                _ => services::restart(&name),
            };
            let list = services::list();
            let _ = slint::invoke_from_event_loop(move || {
                super::with_ui(|ui| {
                    match r {
                        Ok(()) => ui.toast(
                            crate::i18n::trf(match action { "start" => "{}: started", "stop" => "{}: stopped", _ => "{}: restarted" }, &[&display]),
                            false,
                        ),
                        Err(e) => ui.toast(e, true),
                    }
                    {
                        let mut st = ui.st.borrow_mut();
                        st.tables_data.services = Some(list);
                        st.tables_data.loading_services = false;
                    }
                    ui.refresh_page();
                })
            });
        });
    };
    if action == "start" {
        go(ui);
        return;
    }
    let display = s_display(&ui.st.borrow().tables_data, &name);
    ui.confirm(
        crate::i18n::trf(if action == "stop" { "Stop {}?" } else { "Restart {}?" }, &[&display]),
        "Apps and Windows features that depend on this service may stop working until it runs again.",
        if action == "stop" { "Stop service" } else { "Restart service" },
        action == "stop",
        go,
    );
}

fn s_display(d: &Data, name: &str) -> String {
    selected_service(d, Some(name)).map(|s| s.display_name.clone()).unwrap_or_else(|| name.to_string())
}

fn menu_for(ui: &Rc<Ui>, page: &str, key: &str) -> Vec<MenuItem> {
    match page {
        "startup" => {
            let Some(it) = selected_startup(&ui.st.borrow().tables_data, Some(key)).cloned() else { return vec![] };
            let k = key.to_string();
            let mut items = vec![MenuItem::new(if it.enabled { "Disable" } else { "Enable" }, move |ui| toggle_startup(ui, &k)), MenuItem::separator()];
            let path = it.path.clone();
            items.push(
                MenuItem::new("Open file location", move |ui| {
                    if let Some(p) = &path {
                        if let Err(e) = crate::win::proc::open_location(p) {
                            ui.toast(e, true);
                        }
                    }
                })
                .icon(svg("folder"))
                .enabled(it.path.is_some()),
            );
            let name = it.name.clone();
            items.push(
                MenuItem::new("Search online", move |ui| {
                    if let Err(e) = ui.core.search_online(&name) {
                        ui.toast(e, true);
                    }
                })
                .icon(svg("search")),
            );
            let path = it.path.clone();
            items.push(
                MenuItem::new("Properties", move |ui| {
                    if let Some(p) = &path {
                        if let Err(e) = crate::win::proc::show_properties(p) {
                            ui.toast(e, true);
                        }
                    }
                })
                .icon(svg("info"))
                .enabled(it.path.is_some()),
            );
            items
        }
        "details" => match process_for(ui, key) {
            Some(p) => processes::process_menu(ui, vec![p.clone()], p.name.clone()),
            None => vec![],
        },
        "services" => {
            let Some(s) = selected_service(&ui.st.borrow().tables_data, Some(key)).cloned() else { return vec![] };
            let running = s.state == "Running";
            let busy = ui.st.borrow().tables_data.loading_services;
            let mut items = vec![];
            for (label, action, on) in [("Start", "start", !running), ("Stop", "stop", running), ("Restart", "restart", running)] {
                let name = s.name.clone();
                items.push(MenuItem::new(label, move |ui| service_action(ui, name.clone(), action)).enabled(on && !busy));
            }
            items.push(MenuItem::separator());
            let pid = s.pid;
            items.push(
                MenuItem::new("Go to details", move |ui| go_to_details(ui, pid)).icon(svg("details")).enabled(s.pid > 0),
            );
            let q = format!("{} service", s.name);
            items.push(
                MenuItem::new("Search online", move |ui| {
                    if let Err(e) = ui.core.search_online(&q) {
                        ui.toast(e, true);
                    }
                })
                .icon(svg("search")),
            );
            items
        }
        "history" => {
            let exe = ui.core.app_history().apps.get(key).and_then(|a| a.exe.clone());
            vec![MenuItem::new("Open file location", move |ui| {
                if let Some(e) = &exe {
                    if let Err(err) = crate::win::proc::open_location(e) {
                        ui.toast(err, true);
                    }
                }
            })
            .icon(svg("folder"))]
        }
        _ => vec![],
    }
}

/// Show the Details page with this process selected and scrolled into view.
pub fn go_to_details(ui: &Rc<Ui>, pid: u32) {
    let key = {
        let st = ui.st.borrow();
        st.snap.as_ref().and_then(|s| s.processes.iter().find(|p| p.pid == pid).map(|p| format!("{}-{}", p.pid, p.start_time)))
    };
    {
        let mut st = ui.st.borrow_mut();
        let ts = st.tables.entry("details".into()).or_insert_with(|| default_state("details"));
        ts.query.clear();
        ts.selected = key.clone();
    }
    ui.navigate("details");
    if let Some(k) = key {
        if let Some(i) = ui.st.borrow().tables.get("details").and_then(|t| t.keys.iter().position(|x| *x == k)) {
            ui.window().global::<Table>().set_reveal(i as i32);
        }
    }
}

fn activate(ui: &Rc<Ui>, page: &str, key: &str) {
    match page {
        "startup" => toggle_startup(ui, key),
        "details" => {
            if let Some(p) = process_for(ui, key) {
                ui.navigate("processes");
                processes::show(ui, &p);
            }
        }
        _ => {}
    }
}

fn action1(ui: &Rc<Ui>) {
    let (page, ts) = current(ui);
    if page == "history" {
        ui.confirm(
            "Delete usage history?",
            "Task Manager forgets what every app used and starts counting again from now.",
            "Delete",
            true,
            |ui| {
                ui.core.clear_app_history();
                ui.toast(crate::i18n::tr("Usage history deleted"), false);
                refresh(ui);
            },
        );
        return;
    }
    let Some(key) = ts.selected else { return };
    match page.as_str() {
        "startup" => toggle_startup(ui, &key),
        "details" => {
            if let Some(p) = process_for(ui, &key) {
                let label = p.name.clone();
                processes::confirm_end(ui, vec![p], label);
            }
        }
        "services" => service_action(ui, key, "stop"),
        _ => {}
    }
}

pub fn wire(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<Table>();
    g.set_rows(ModelRc::from(ui.table_model.clone()));

    let u = ui.clone();
    g.on_sort_by(move |key| {
        with_state(&u, |ts| {
            if ts.sort_key == key.as_str() {
                ts.sort_desc = !ts.sort_desc;
            } else {
                ts.sort_key = key.to_string();
                ts.sort_desc = matches!(key.as_str(), "cpu" | "memory" | "disk" | "gpu" | "processes");
            }
        })
    });
    let u = ui.clone();
    g.on_search(move |q| with_state(&u, |ts| ts.query = q.to_string()));
    let u = ui.clone();
    g.on_select(move |i| {
        let key = current(&u).1.keys.get(i as usize).cloned();
        with_state(&u, |ts| ts.selected = key);
    });
    let u = ui.clone();
    g.on_activate(move |i| {
        let (page, ts) = current(&u);
        if let Some(k) = ts.keys.get(i as usize) {
            activate(&u, &page, k);
        }
    });
    let u = ui.clone();
    g.on_context(move |i, x, y| {
        let (page, ts) = current(&u);
        if let Some(k) = ts.keys.get(i as usize) {
            let items = menu_for(&u, &page, k);
            if !items.is_empty() {
                u.show_menu(items, x, y);
            }
        }
    });
    let u = ui.clone();
    g.on_key(move |k, shift| {
        let (page, ts) = current(&u);
        let cur = ts.selected.as_ref().and_then(|s| ts.keys.iter().position(|k| k == s));
        match k.as_str() {
            KEY_UP | KEY_DOWN => {
                if ts.keys.is_empty() {
                    return true;
                }
                let i = match (cur, k.as_str() == KEY_DOWN) {
                    (None, true) => 0,
                    (None, false) => ts.keys.len() - 1,
                    (Some(c), true) => (c + 1).min(ts.keys.len() - 1),
                    (Some(c), false) => c.saturating_sub(1),
                };
                let key = ts.keys[i].clone();
                with_state(&u, |t| t.selected = Some(key));
                u.window().global::<Table>().set_reveal(i as i32);
                true
            }
            KEY_RETURN => {
                if let Some(s) = &ts.selected {
                    activate(&u, &page, s);
                }
                true
            }
            KEY_DELETE if page == "details" => {
                action1(&u);
                true
            }
            KEY_MENU | KEY_F10 if k.as_str() == KEY_MENU || shift => {
                if let Some(s) = &ts.selected {
                    let items = menu_for(&u, &page, s);
                    if !items.is_empty() {
                        u.show_menu(items, 280.0, 200.0);
                    }
                }
                true
            }
            _ => false,
        }
    });
    let u = ui.clone();
    g.on_do_action1(move || action1(&u));
    let u = ui.clone();
    g.on_do_action2(move || {
        let (page, ts) = current(&u);
        if page == "services" {
            if let Some(k) = ts.selected {
                service_action(&u, k, "start");
            }
        }
    });

    // Services change state on their own; refresh them while the page is open.
    let t = slint::Timer::default();
    t.start(slint::TimerMode::Repeated, Duration::from_secs(5), || {
        super::with_ui(|ui| {
            if ui.st.borrow().page == "services" {
                load(ui, "services");
            }
        })
    });
    ui.timers.borrow_mut().push(t);
}

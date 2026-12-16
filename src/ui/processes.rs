//! Processes page: rows, keyboard, context menu and the details panel.

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::format;
use super::grouping::{self, Options, Row};
use super::icons;
use super::{svg, MenuItem, Ui};
use crate::engine::model::ProcessRow;
use crate::win::proc::Priority;
use crate::{Metric, Procs, ProcRow, Prop, SortState};

const MB: f32 = 1024.0 * 1024.0;

// Slint key codes.
const KEY_UP: &str = "\u{F700}";
const KEY_DOWN: &str = "\u{F701}";
const KEY_LEFT: &str = "\u{F702}";
const KEY_RIGHT: &str = "\u{F703}";
const KEY_F10: &str = "\u{F70D}";
const KEY_MENU: &str = "\u{F735}";
const KEY_DELETE: &str = "\u{7F}";
const KEY_RETURN: &str = "\n";
const KEY_ESCAPE: &str = "\u{1B}";

fn heat(v: f32, reference: f32) -> f32 {
    (v / reference).clamp(0.0, 1.0)
}

fn limit_text(l: &crate::netlimit::LimitStatus) -> String {
    let mut parts = vec![];
    if let Some(d) = l.limit.down {
        parts.push(format!("↓ {}", format::rate(d)));
    }
    if let Some(u) = l.limit.up {
        parts.push(format!("↑ {}", format::rate(u)));
    }
    parts.join("  ")
}

pub fn refresh(ui: &Rc<Ui>) {
    let w = ui.window();
    let procs_g = w.global::<Procs>();
    let mut st = ui.st.borrow_mut();
    let Some(snap) = st.snap.clone() else { return };
    let frozen = if st.hovering { Some(st.order.clone()) } else { None };
    let (rows, order) = grouping::build(
        &snap.processes,
        &Options {
            query: &st.query,
            grouped: st.grouped,
            sort_key: &st.sort_key,
            sort_desc: st.sort_desc,
            expanded: &st.expanded,
            frozen: frozen.as_ref(),
        },
    );
    if !st.hovering {
        st.order = order;
    }
    let has_gpu = snap.gpu.is_some();
    let selected = st.selected.clone();
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(to_row(ui, &st, r, selected.as_deref() == Some(r.key().as_str()), has_gpu));
    }
    st.rows = rows;
    let q = st.query.clone();
    let panel = st.panel;
    drop(st);

    super::sync_model(&ui.proc_model, out);
    procs_g.set_running(snap.processes.len() as i32);
    procs_g.set_has_gpu(has_gpu);
    procs_g.set_total_cpu(format::pct(snap.cpu.usage).into());
    let mem_pct = snap.memory.used as f64 / snap.memory.total.max(1) as f64 * 100.0;
    procs_g.set_total_mem(format::pct(mem_pct as f32).into());
    procs_g.set_total_disk(format::rate(snap.disk_io.read_per_sec + snap.disk_io.write_per_sec).into());
    procs_g.set_total_gpu(snap.gpu.as_ref().map(|g| format::pct(g.usage)).unwrap_or_default().into());
    procs_g.set_empty_text(if q.is_empty() { "".into() } else { crate::i18n::trf("No processes match “{}”.", &[&q]).into() });

    if let Some((pid, start)) = panel {
        let row = snap.processes.iter().find(|p| p.pid == pid && p.start_time == start).cloned();
        render_panel(ui, pid, row.as_ref());
    }
}

fn to_row(ui: &Ui, st: &super::State, r: &Row, selected: bool, has_gpu: bool) -> ProcRow {
    match r {
        Row::Heading { section, count } => ProcRow {
            kind: 0,
            key: r.key().into(),
            label: crate::i18n::tr(section.label()).into(),
            count: *count as i32,
            ..Default::default()
        },
        Row::Group(g) => {
            let first = &g.procs[0];
            let icon = icons::get(g.exe.as_deref());
            let (letter, tile) = icons::letter_tile(&g.label);
            let suspended = g.procs.iter().any(|p| ui.core.is_suspended(p.pid, p.start_time));
            let efficiency = g.procs.iter().any(|p| st.efficiency.contains(&(p.pid, p.start_time)));
            let lim = st.limits.get(&first.name.to_lowercase());
            ProcRow {
                kind: 1,
                key: g.key.clone().into(),
                label: g.label.clone().into(),
                tooltip: g.label.clone().into(),
                count: g.procs.len() as i32,
                expandable: g.procs.len() > 1,
                expanded: st.expanded.contains(&g.key) || !st.query.is_empty(),
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                letter,
                tile,
                pid: if g.procs.len() == 1 { first.pid.to_string().into() } else { SharedString::new() },
                status: crate::i18n::tr(status_text(suspended, efficiency)).into(),
                suspended,
                efficiency,
                limited: lim.is_some(),
                cpu: format::pct1(g.cpu).into(),
                mem: format::bytes(g.memory).into(),
                disk: format::rate(g.disk_per_sec).into(),
                gpu: if has_gpu { format::pct1(g.gpu.unwrap_or(0.0)).into() } else { SharedString::new() },
                cpu_heat: heat(g.cpu, 25.0),
                mem_heat: heat(g.memory as f32, 1024.0 * MB),
                disk_heat: heat(g.disk_per_sec as f32, 10.0 * MB),
                gpu_heat: heat(g.gpu.unwrap_or(0.0), 50.0),
                protected: g.protected,
                selected,
            }
        }
        Row::Child { key, p } => {
            let icon = icons::get(p.exe.as_deref());
            let (letter, tile) = icons::letter_tile(&p.name);
            let suspended = ui.core.is_suspended(p.pid, p.start_time);
            let efficiency = st.efficiency.contains(&(p.pid, p.start_time));
            let label = p.window_title.clone().unwrap_or_else(|| p.name.clone());
            ProcRow {
                kind: 2,
                key: key.clone().into(),
                tooltip: format!("{}{}", p.name, p.window_title.as_ref().map(|t| format!(" — {t}")).unwrap_or_default()).into(),
                label: label.into(),
                count: 1,
                has_icon: icon.is_some(),
                icon: icon.unwrap_or_default(),
                letter,
                tile,
                pid: p.pid.to_string().into(),
                status: crate::i18n::tr(status_text(suspended, efficiency)).into(),
                suspended,
                efficiency,
                limited: st.limits.contains_key(&p.name.to_lowercase()),
                cpu: format::pct1(p.cpu).into(),
                mem: format::bytes(p.memory).into(),
                disk: format::rate(p.disk_per_sec).into(),
                gpu: if has_gpu { format::pct1(p.gpu.unwrap_or(0.0)).into() } else { SharedString::new() },
                cpu_heat: heat(p.cpu, 25.0),
                mem_heat: heat(p.memory as f32, 1024.0 * MB),
                disk_heat: heat(p.disk_per_sec as f32, 10.0 * MB),
                gpu_heat: heat(p.gpu.unwrap_or(0.0), 50.0),
                protected: p.protected,
                selected,
                ..Default::default()
            }
        }
    }
}

fn status_text(suspended: bool, efficiency: bool) -> &'static str {
    if suspended {
        "Suspended"
    } else if efficiency {
        "Efficiency"
    } else {
        ""
    }
}

// ------------------------------------------------------------ details panel

fn render_panel(ui: &Rc<Ui>, pid: u32, row: Option<&ProcessRow>) {
    let w = ui.window();
    let g = w.global::<Procs>();
    let st = ui.st.borrow();
    let details = st.panel_details.as_ref().filter(|d| d.pid == pid);
    let name = row.map(|r| r.name.clone()).or_else(|| details.map(|d| d.name.clone())).unwrap_or_else(|| format!("PID {pid}"));
    let exe = row.and_then(|r| r.exe.clone()).or_else(|| details.and_then(|d| d.exe.clone()));
    let icon = icons::get_large(exe.as_deref());
    let (letter, tile) = icons::letter_tile(&name);
    g.set_panel_title(row.and_then(|r| r.window_title.clone()).unwrap_or_else(|| name.clone()).into());
    g.set_panel_subtitle(format!("{name} · PID {pid}").into());
    g.set_panel_has_icon(icon.is_some());
    g.set_panel_icon(icon.unwrap_or_default());
    g.set_panel_letter(letter);
    g.set_panel_tile(tile);
    g.set_panel_exited(row.is_none());
    let protected = row.map(|r| r.protected).or(details.map(|d| d.protected)).unwrap_or(false);
    g.set_panel_protected(protected);
    g.set_panel_protected_note(
        details
            .and_then(|d| d.protected_reason.clone())
            .unwrap_or_else(|| crate::i18n::tr("Task Manager protects this process.").into())
            .into(),
    );
    g.set_panel_note(st.panel_error.clone().unwrap_or_default().into());
    if let Some(r) = row {
        let metrics = vec![
            Metric { label: "CPU".into(), value: format::pct1(r.cpu).into() },
            Metric { label: crate::i18n::tr("Memory").into(), value: format::bytes(r.memory).into() },
            Metric { label: crate::i18n::tr("Disk").into(), value: format::rate(r.disk_per_sec).into() },
            Metric { label: "GPU".into(), value: r.gpu.map(format::pct1).unwrap_or_else(|| "—".into()).into() },
        ];
        g.set_panel_metrics(ModelRc::new(VecModel::from(metrics)));
    }
    let mut props = Vec::new();
    let mut cmd = String::new();
    if let Some(d) = details {
        let heading = |s: &str| Prop { label: crate::i18n::tr(s).into(), value: SharedString::new(), heading: true };
        let prop = |l: &str, v: String| Prop { label: crate::i18n::tr(l).into(), value: v.into(), heading: false };
        props.push(heading("General"));
        props.push(prop("Started", format::date_time(d.start_time)));
        props.push(prop("Running for", format::duration(d.run_time)));
        props.push(prop(
            "Parent",
            match d.parent_pid {
                Some(pp) => format!("{} ({pp})", d.parent_name.clone().unwrap_or_else(|| crate::i18n::tr("Unknown").into())),
                None => crate::i18n::tr("None").into(),
            },
        ));
        props.push(prop("Children", d.children.to_string()));
        props.push(prop("User", row.and_then(|r| r.user.clone()).or(d.user.clone()).unwrap_or_else(|| crate::i18n::tr("Unavailable").into())));
        props.push(prop("Session", row.and_then(|r| r.session).map(|s| s.to_string()).unwrap_or_else(|| "—".into())));
        props.push(heading("Resources"));
        props.push(prop("Virtual memory", format::bytes(d.virtual_memory)));
        props.push(prop("Total read", format::bytes(d.disk_read_total)));
        props.push(prop("Total written", format::bytes(d.disk_write_total)));
        props.push(heading("Location"));
        props.push(prop("Image", d.exe.clone().unwrap_or_else(|| crate::i18n::tr("Access denied").into())));
        props.push(prop("Working dir", d.cwd.clone().unwrap_or_else(|| crate::i18n::tr("Access denied").into())));
        cmd = d.command_line.join(" ");
    }
    g.set_panel_props(ModelRc::new(VecModel::from(props)));
    g.set_panel_command_line(cmd.into());
}

fn load_details(ui: &Rc<Ui>) {
    let Some((pid, start)) = ui.st.borrow().panel else { return };
    let result = ui.core.process_details(pid);
    let mut st = ui.st.borrow_mut();
    match result {
        Ok(d) if d.start_time == start => {
            st.panel_details = Some(d);
            st.panel_error = None;
        }
        Ok(_) => {}
        Err(e) => st.panel_error = Some(e),
    }
}

fn open_panel(ui: &Rc<Ui>, p: &ProcessRow) {
    {
        let mut st = ui.st.borrow_mut();
        st.panel = Some((p.pid, p.start_time));
        st.panel_details = None;
        st.panel_error = None;
    }
    load_details(ui);
    ui.window().global::<Procs>().set_panel_open(true);
    refresh(ui);
}

/// Select a process on the Processes page and open its details.
pub fn show(ui: &Rc<Ui>, p: &ProcessRow) {
    {
        let mut st = ui.st.borrow_mut();
        st.query.clear();
        st.selected = Some(grouping::proc_key(p));
    }
    open_panel(ui, p);
}

fn close_panel(ui: &Rc<Ui>) {
    ui.st.borrow_mut().panel = None;
    ui.window().global::<Procs>().set_panel_open(false);
}

// ------------------------------------------------------------- actions

/// Run `f` on every process that is not protected and report the outcome.
fn each(ui: &Rc<Ui>, procs: &[ProcessRow], what: &str, label: &str, f: impl Fn(&ProcessRow) -> Result<(), String>) -> bool {
    let mut ok = 0;
    let mut errors = vec![];
    for p in procs.iter().filter(|p| !p.protected) {
        match f(p) {
            Ok(()) => ok += 1,
            Err(e) => errors.push(e),
        }
    }
    if ok == 0 && !errors.is_empty() {
        ui.toast(errors[0].clone(), true);
        false
    } else {
        if errors.is_empty() {
            ui.toast(format!("{}: {label}", crate::i18n::tr(what)), false);
        } else {
            ui.toast(crate::i18n::trf("{}: {} done, {} refused by Windows", &[&crate::i18n::tr(what), &ok, &errors.len()]), false);
        }
        true
    }
}

pub fn confirm_end(ui: &Rc<Ui>, procs: Vec<ProcessRow>, label: String) {
    let killable = procs.iter().filter(|p| !p.protected).count();
    if killable == 0 {
        return;
    }
    let body = if procs.len() > 1 {
        crate::i18n::trf("{} processes will stop immediately. Unsaved work in them will be lost.", &[&killable])
    } else {
        crate::i18n::trf("Process {} will stop immediately. Unsaved work in it will be lost.", &[&procs[0].pid])
    };
    ui.confirm(crate::i18n::trf("End {}?", &[&label]), body, "End task", true, move |ui| {
        each(ui, &procs, "Ended", &label, |p| ui.core.end_process(p.pid, p.start_time));
    });
}

const PRIORITIES: [(Priority, &str); 6] = [
    (Priority::Realtime, "Realtime"),
    (Priority::High, "High"),
    (Priority::AboveNormal, "Above normal"),
    (Priority::Normal, "Normal"),
    (Priority::BelowNormal, "Below normal"),
    (Priority::Low, "Low"),
];

pub fn process_menu(ui: &Rc<Ui>, procs: Vec<ProcessRow>, label: String) -> Vec<MenuItem> {
    let primary = procs[0].clone();
    let many = procs.len() > 1;
    let all_protected = procs.iter().all(|p| p.protected);
    let flags = ui.core.process_flags(primary.pid, primary.start_time);
    let suspended = flags.suspended || ui.core.is_suspended(primary.pid, primary.start_time);
    let efficiency = flags.efficiency || ui.st.borrow().efficiency.contains(&(primary.pid, primary.start_time));
    let lim = ui.st.borrow().limits.get(&primary.name.to_lowercase()).map(limit_text);

    let mut items = Vec::new();
    {
        let (procs, label) = (procs.clone(), label.clone());
        items.push(
            MenuItem::new(if many { crate::i18n::trf("End task ({} processes)", &[&procs.len()]) } else { crate::i18n::tr("End task").into() }, move |ui| {
                confirm_end(ui, procs.clone(), label.clone())
            })
            .danger()
            .hint("Del")
            .icon(svg("trash"))
            .enabled(!all_protected),
        );
    }
    {
        let (p, label) = (primary.clone(), label.clone());
        items.push(
            MenuItem::new("End process tree", move |ui| {
                let p = p.clone();
                ui.confirm(
                    crate::i18n::trf("End {} and everything it started?", &[&label]),
                    "The process and all of its child processes will stop immediately. Protected Windows processes are skipped.",
                    "End process tree",
                    true,
                    move |ui| match ui.core.end_process_tree(p.pid, p.start_time) {
                        Ok(n) => ui.toast(if n == 1 { crate::i18n::tr("Ended 1 process") } else { crate::i18n::trf("Ended {} processes", &[&n]) }, false),
                        Err(e) => ui.toast(e, true),
                    },
                );
            })
            .enabled(!all_protected && !many),
        );
    }
    items.push(MenuItem::separator());
    let mut prio = Vec::new();
    for (pr, name) in PRIORITIES {
        let (procs, label) = (procs.clone(), label.clone());
        let apply = move |ui: &Rc<Ui>| {
            each(ui, &procs, &crate::i18n::trf("Priority {}", &[&crate::i18n::tr(name)]), &label, |p| ui.core.set_priority(p.pid, p.start_time, pr));
        };
        prio.push(
            MenuItem::new(name, move |ui| {
                if pr == Priority::Realtime {
                    let apply = apply.clone();
                    ui.confirm(
                        "Set realtime priority?",
                        "A realtime process can starve Windows itself of CPU time, making the mouse and keyboard stop responding. Use High unless you are sure.",
                        "Set realtime",
                        true,
                        move |ui| apply(ui),
                    );
                } else {
                    apply(ui);
                }
            })
            .checked(flags.priority == Some(pr)),
        );
    }
    items.push(MenuItem::new("Set priority", |_| {}).submenu(prio).enabled(!all_protected));
    {
        let (procs, label) = (procs.clone(), label.clone());
        items.push(
            MenuItem::new("Efficiency mode", move |ui| {
                let on = !efficiency;
                let what = if on { "Efficiency mode on" } else { "Efficiency mode off" };
                if each(ui, &procs, what, &label, |p| ui.core.set_efficiency(p.pid, p.start_time, on)) {
                    let mut st = ui.st.borrow_mut();
                    for p in &procs {
                        if on {
                            st.efficiency.insert((p.pid, p.start_time));
                        } else {
                            st.efficiency.remove(&(p.pid, p.start_time));
                        }
                    }
                }
                ui.refresh_page();
            })
            .checked(efficiency)
            .icon(svg("leaf"))
            .enabled(!all_protected),
        );
    }
    {
        let (procs, label) = (procs.clone(), label.clone());
        items.push(
            MenuItem::new(if suspended { "Resume" } else { "Suspend" }, move |ui| {
                let (procs, label) = (procs.clone(), label.clone());
                let title = crate::i18n::trf("Suspend {}?", &[&label]);
                let apply = move |ui: &Rc<Ui>| {
                    let what = if suspended { "Resumed" } else { "Suspended" };
                    each(ui, &procs, what, &label, |p| ui.core.set_suspended(p.pid, p.start_time, !suspended));
                    ui.refresh_page();
                };
                if suspended {
                    apply(ui);
                } else {
                    ui.confirm(
                        title,
                        "The app freezes until you resume it from this menu. Windows may show it as not responding.",
                        "Suspend",
                        false,
                        apply,
                    );
                }
            })
            .icon(svg(if suspended { "play" } else { "pause" }))
            .enabled(!all_protected),
        );
    }
    {
        let (procs, label) = (procs.clone(), label.clone());
        items.push(MenuItem::new("Set affinity…", move |ui| open_affinity(ui, procs.clone(), label.clone())).enabled(!all_protected));
    }
    {
        let app = primary.name.clone();
        items.push(
            MenuItem::new(if lim.is_some() { "Change network limit…" } else { "Limit network speed…" }, move |ui| ui.open_limit(&app))
                .hint(lim.unwrap_or_default())
                .icon(svg("limit")),
        );
    }
    items.push(MenuItem::separator());
    {
        let exe = primary.exe.clone();
        items.push(
            MenuItem::new("Open file location", move |ui| {
                if let Some(e) = &exe {
                    if let Err(err) = crate::win::proc::open_location(e) {
                        ui.toast(err, true);
                    }
                }
            })
            .icon(svg("folder"))
            .enabled(primary.exe.is_some()),
        );
    }
    {
        let p = primary.clone();
        items.push(MenuItem::new("Create memory dump file", move |ui| create_dump(ui, p.clone())).enabled(!many));
    }
    {
        let name = primary.name.clone();
        items.push(
            MenuItem::new("Search online", move |ui| {
                if let Err(e) = ui.core.search_online(&name) {
                    ui.toast(e, true);
                }
            })
            .icon(svg("search")),
        );
    }
    {
        let exe = primary.exe.clone();
        items.push(
            MenuItem::new("Properties", move |ui| {
                if let Some(e) = &exe {
                    if let Err(err) = crate::win::proc::show_properties(e) {
                        ui.toast(err, true);
                    }
                }
            })
            .icon(svg("info"))
            .enabled(primary.exe.is_some()),
        );
    }
    {
        let p = primary.clone();
        items.push(MenuItem::new("Show details", move |ui| show(ui, &p)).icon(svg("details")).hint("Enter"));
        let pid = primary.pid;
        items.push(MenuItem::new("Go to details", move |ui| super::tables::go_to_details(ui, pid)));
    }
    items
}

// --------------------------------------------------------------- wiring

fn row_at(ui: &Ui, i: i32) -> Option<Row> {
    ui.st.borrow().rows.get(i.max(0) as usize).cloned()
}

fn select_index(ui: &Rc<Ui>, i: i32) {
    let Some(r) = row_at(ui, i) else { return };
    if matches!(r, Row::Heading { .. }) {
        return;
    }
    let panel_open = {
        let mut st = ui.st.borrow_mut();
        st.selected = Some(r.key());
        st.panel.is_some()
    };
    if panel_open {
        if let Some(p) = r.procs().first() {
            open_panel(ui, p);
            return;
        }
    }
    refresh(ui);
}

fn selected_index(ui: &Ui) -> Option<usize> {
    let st = ui.st.borrow();
    let key = st.selected.as_ref()?;
    st.rows.iter().position(|r| &r.key() == key)
}

fn toggle(ui: &Rc<Ui>, i: i32) {
    let Some(Row::Group(g)) = row_at(ui, i) else { return };
    {
        let mut st = ui.st.borrow_mut();
        if !st.expanded.remove(&g.key) {
            st.expanded.insert(g.key);
        }
    }
    refresh(ui);
}

fn on_key(ui: &Rc<Ui>, key: &str, shift: bool) -> bool {
    let n = ui.st.borrow().rows.len();
    let cur = selected_index(ui);
    let w = ui.window();
    match key {
        KEY_UP | KEY_DOWN => {
            let down = key == KEY_DOWN;
            let mut i = match cur {
                Some(c) => c as i64,
                None if down => -1,
                None => n as i64,
            };
            loop {
                i += if down { 1 } else { -1 };
                if i < 0 || i >= n as i64 {
                    return true;
                }
                if !matches!(row_at(ui, i as i32), Some(Row::Heading { .. })) {
                    break;
                }
            }
            select_index(ui, i as i32);
            w.global::<Procs>().set_reveal(i as i32);
            true
        }
        KEY_RETURN => {
            if let Some(r) = cur.and_then(|c| row_at(ui, c as i32)) {
                if let Some(p) = r.procs().first() {
                    open_panel(ui, p);
                }
            }
            true
        }
        KEY_DELETE => {
            if let Some(r) = cur.and_then(|c| row_at(ui, c as i32)) {
                let procs = r.procs();
                if !procs.is_empty() {
                    confirm_end(ui, procs, r.label());
                }
            }
            true
        }
        KEY_RIGHT | KEY_LEFT => {
            if let Some(c) = cur {
                if let Some(Row::Group(g)) = row_at(ui, c as i32) {
                    let open = ui.st.borrow().expanded.contains(&g.key);
                    if g.procs.len() > 1 && open != (key == KEY_RIGHT) {
                        toggle(ui, c as i32);
                    }
                }
            }
            true
        }
        KEY_MENU | KEY_F10 if key == KEY_MENU || shift => {
            if let Some(r) = cur.and_then(|c| row_at(ui, c as i32)) {
                let procs = r.procs();
                if !procs.is_empty() {
                    let items = process_menu(ui, procs, r.label());
                    ui.show_menu(items, 260.0, 200.0);
                }
            }
            true
        }
        KEY_ESCAPE => {
            ui.st.borrow_mut().selected = None;
            close_panel(ui);
            refresh(ui);
            true
        }
        _ => false,
    }
}

pub fn wire(ui: &Rc<Ui>) {
    let w = ui.window();
    let g = w.global::<Procs>();

    let u = ui.clone();
    g.on_sort_by(move |key| {
        {
            let mut st = u.st.borrow_mut();
            if st.sort_key == key.as_str() {
                st.sort_desc = !st.sort_desc;
            } else {
                st.sort_desc = key != "name" && key != "pid";
                st.sort_key = key.to_string();
            }
            // A new sort order always applies, even under the pointer.
            st.order.clear();
            let s = SortState { key: st.sort_key.clone().into(), desc: st.sort_desc };
            u.window().global::<Procs>().set_sort(s);
        }
        refresh(&u);
    });
    let u = ui.clone();
    g.on_search(move |t| {
        {
            let mut st = u.st.borrow_mut();
            st.query = t.to_string();
            st.order.clear();
        }
        refresh(&u);
    });
    let u = ui.clone();
    g.on_set_grouped(move |v| {
        {
            let mut st = u.st.borrow_mut();
            st.grouped = v;
            st.order.clear();
        }
        u.window().global::<Procs>().set_grouped(v);
        refresh(&u);
    });
    let u = ui.clone();
    g.on_select(move |i| select_index(&u, i));
    let u = ui.clone();
    g.on_activate(move |i| {
        if let Some(r) = row_at(&u, i) {
            if let Some(p) = r.procs().first() {
                u.st.borrow_mut().selected = Some(r.key());
                open_panel(&u, p);
            }
        }
    });
    let u = ui.clone();
    g.on_toggle(move |i| toggle(&u, i));
    let u = ui.clone();
    g.on_context(move |i, x, y| {
        let Some(r) = row_at(&u, i) else { return };
        let procs = r.procs();
        if procs.is_empty() {
            return;
        }
        let items = process_menu(&u, procs, r.label());
        u.show_menu(items, x, y);
    });
    let u = ui.clone();
    g.on_hover(move |h| {
        u.st.borrow_mut().hovering = h;
        if !h {
            refresh(&u);
        }
    });
    let u = ui.clone();
    g.on_key(move |k, shift| on_key(&u, k.as_str(), shift));
    let u = ui.clone();
    g.on_close_panel(move || close_panel(&u));
    let u = ui.clone();
    g.on_panel_more(move |x, y| {
        let Some((pid, start)) = u.st.borrow().panel else { return };
        let row = u.st.borrow().snap.as_ref().and_then(|s| s.processes.iter().find(|p| p.pid == pid && p.start_time == start).cloned());
        if let Some(p) = row {
            let label = p.window_title.clone().unwrap_or_else(|| p.name.clone());
            let items = process_menu(&u, vec![p], label);
            // Open upward from the button.
            u.show_menu(items, x, (y - 380.0).max(8.0));
        }
    });
    let u = ui.clone();
    g.on_panel_end(move || {
        let Some((pid, start)) = u.st.borrow().panel else { return };
        let row = u.st.borrow().snap.as_ref().and_then(|s| s.processes.iter().find(|p| p.pid == pid && p.start_time == start).cloned());
        if let Some(p) = row {
            let label = p.window_title.clone().unwrap_or_else(|| p.name.clone());
            confirm_end(&u, vec![p], label);
        }
    });

    // Details refresh every 3 s while the panel is open.
    let t = Timer::default();
    t.start(TimerMode::Repeated, Duration::from_secs(3), || {
        super::with_ui(|ui| {
            if ui.st.borrow().panel.is_some() {
                load_details(ui);
            }
        })
    });
    ui.timers.borrow_mut().push(t);
}

// ------------------------------------------------------------ affinity --

thread_local! {
    /// Processes the open affinity dialog applies to, and one tick per CPU.
    static AFFINITY: std::cell::RefCell<Vec<ProcessRow>> = const { std::cell::RefCell::new(Vec::new()) };
    static AFFINITY_CPUS: Rc<slint::VecModel<bool>> = Rc::new(slint::VecModel::default());
}

/// Most CPUs one affinity mask can name (one processor group).
const MASK_BITS: usize = usize::BITS as usize;

fn open_affinity(ui: &Rc<Ui>, procs: Vec<ProcessRow>, label: String) {
    ui.close_menu();
    let primary = &procs[0];
    let (mask, system) = match ui.core.get_affinity(primary.pid, primary.start_time) {
        Ok(m) => m,
        Err(e) => return ui.toast(e, true),
    };
    let cpus: Vec<bool> = (0..MASK_BITS).filter(|i| system >> i & 1 == 1).map(|i| mask >> i & 1 == 1).collect();
    AFFINITY.with(|a| *a.borrow_mut() = procs);
    let w = ui.window();
    let s = w.global::<crate::Shell>();
    AFFINITY_CPUS.with(|m| {
        m.set_vec(cpus);
        s.set_affinity_cpus(slint::ModelRc::from(m.clone()));
    });
    s.set_affinity_app(label.into());
    s.set_affinity_open(true);
}

/// The ticked CPUs as a mask over the CPUs that exist.
fn affinity_mask(system: usize) -> usize {
    let ticks: Vec<bool> = AFFINITY_CPUS.with(|m| m.iter().collect());
    let present: Vec<usize> = (0..MASK_BITS).filter(|i| system >> i & 1 == 1).collect();
    present.iter().zip(ticks).filter(|(_, on)| *on).fold(0, |m, (bit, _)| m | 1 << bit)
}

fn apply_affinity(ui: &Rc<Ui>) {
    let procs = AFFINITY.with(|a| a.borrow().clone());
    let Some(primary) = procs.first() else { return };
    let system = match ui.core.get_affinity(primary.pid, primary.start_time) {
        Ok((_, s)) => s,
        Err(e) => return ui.toast(e, true),
    };
    let mask = affinity_mask(system);
    if mask == 0 {
        return ui.toast(crate::i18n::tr("Pick at least one CPU."), true);
    }
    let label = ui.window().global::<crate::Shell>().get_affinity_app().to_string();
    let n = mask.count_ones();
    if each(ui, &procs, &crate::i18n::trf("Runs on {} CPUs", &[&n]), &label, |p| ui.core.set_affinity(p.pid, p.start_time, mask)) {
        ui.window().global::<crate::Shell>().set_affinity_open(false);
    }
}

fn create_dump(ui: &Rc<Ui>, p: ProcessRow) {
    ui.toast(crate::i18n::trf("Creating a memory dump of {}…", &[&p.name]), false);
    let core = ui.core.clone();
    std::thread::spawn(move || {
        let result = core.create_dump(p.pid, p.start_time, &p.name);
        let _ = slint::invoke_from_event_loop(move || {
            super::with_ui(|ui| match result {
                Ok(path) => {
                    let shown = path.display().to_string();
                    ui.confirm(
                        crate::i18n::tr("Memory dump created"),
                        crate::i18n::trf("The dump of {} was saved to {}", &[&p.name, &shown]),
                        "Open file location",
                        false,
                        move |ui| {
                            if let Err(e) = crate::win::proc::open_location(&shown) {
                                ui.toast(e, true);
                            }
                        },
                    );
                }
                Err(e) => ui.toast(crate::i18n::trf("Could not create the dump: {}", &[&e]), true),
            });
        });
    });
}

pub fn wire_affinity(ui: &Rc<Ui>) {
    let w = ui.window();
    let s = w.global::<crate::Shell>();
    s.on_affinity_toggle(|i| {
        AFFINITY_CPUS.with(|m| {
            let i = i as usize;
            if let Some(v) = m.row_data(i) {
                m.set_row_data(i, !v);
            }
        })
    });
    // A new vector rebuilds the ticks; a tick clicked earlier no longer
    // follows its row, so changing rows in place would not show.
    s.on_affinity_all(|on| AFFINITY_CPUS.with(|m| m.set_vec(vec![on; m.row_count()])));
    let u = ui.clone();
    s.on_affinity_apply(move || apply_affinity(&u));
    let u = ui.clone();
    s.on_affinity_cancel(move || u.window().global::<crate::Shell>().set_affinity_open(false));
}

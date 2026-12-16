//! Performance page: resource tiles and the detail view for the selected one.

use std::rc::Rc;

use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};

use super::format;
use super::Ui;
use crate::hw::Hardware;
use crate::{BarItem, Chart, CoreBar, Metric, Perf, PerfTile, Theme};

const KB: f64 = 1024.0;
const MB: f64 = 1024.0 * 1024.0;

/// Round a chart maximum up to 1, 2 or 5 × 10ⁿ, never below `floor`.
pub fn nice_max(v: f64, floor: f64) -> f64 {
    let m = v.max(floor);
    let p = 10f64.powf(m.log10().floor());
    for s in [1.0, 2.0, 5.0, 10.0] {
        if m <= s * p {
            return s * p;
        }
    }
    10.0 * p
}

/// Line and area paths in a 100×100 box, newest sample at the right edge.
fn paths(values: &[f64], max: f64) -> (String, String) {
    if values.is_empty() {
        return (String::new(), String::new());
    }
    // The samples so far always span the whole chart, from the left edge to the right.
    let single = [values[0], values[0]];
    let values = if values.len() == 1 { &single[..] } else { values };
    let last = (values.len() - 1) as f64;
    let mut line = String::with_capacity(values.len() * 14);
    for (i, &v) in values.iter().enumerate() {
        let x = i as f64 / last * 100.0;
        let y = 100.0 - (v.clamp(0.0, max) / max) * 100.0;
        line.push_str(&format!("{}{x:.2} {y:.2} ", if i == 0 { "M " } else { "L " }));
    }
    let fill = format!("{line}L 100 100 L 0 100 Z");
    (line, fill)
}

/// First temperature on hardware of `kind` whose name contains one of `prefer`.
pub fn find_temp(hw: &[Hardware], kind: &str, prefer: &[&str]) -> Option<f32> {
    let temps: Vec<_> = hw
        .iter()
        .filter(|h| h.kind.starts_with(kind))
        .flat_map(|h| h.sensors.iter().filter(|s| s.kind == "Temperature" && s.value.is_some()))
        .collect();
    for p in prefer {
        if let Some(s) = temps.iter().find(|t| t.name.contains(p)) {
            return s.value;
        }
    }
    temps.first().and_then(|t| t.value)
}

pub fn cpu_temp(hw: &[Hardware]) -> Option<f32> {
    find_temp(hw, "Cpu", &["Package", "Tctl", "Core Average", "Core Max"])
}

pub fn gpu_temp(hw: &[Hardware]) -> Option<f32> {
    find_temp(hw, "Gpu", &["GPU Core", "Core"])
}

struct Colors {
    cpu: Color,
    mem: Color,
    disk: Color,
    alt: Color,
    net: Color,
    gpu: Color,
}

struct TileData {
    id: String,
    title: String,
    subtitle: String,
    a: Vec<f64>,
    b: Option<Vec<f64>>,
    max: f64,
    color: Color,
    color2: Color,
}

fn metric(label: &str, value: impl Into<SharedString>) -> Metric {
    Metric { label: crate::i18n::tr(label).into(), value: value.into() }
}

#[allow(clippy::too_many_arguments)]
fn chart(
    title: &str,
    max_label: String,
    a: &[f64],
    b: Option<&[f64]>,
    max: f64,
    color: Color,
    color2: Color,
    legend: (&str, &str),
    fmt: &dyn Fn(f64) -> String,
    height: f32,
) -> Chart {
    let (path, fill) = paths(a, max);
    let path2 = b.map(|b| paths(b, max).0).unwrap_or_default();
    let hover: Vec<SharedString> = a
        .iter()
        .enumerate()
        .map(|(i, &v)| match b {
            Some(b) => format!("{} {}\n{} {}", crate::i18n::tr(legend.0), fmt(v), crate::i18n::tr(legend.1), fmt(b.get(i).copied().unwrap_or(0.0))).into(),
            None => fmt(v).into(),
        })
        .collect();
    Chart {
        title: crate::i18n::tr(title).into(),
        max_label: max_label.into(),
        path: path.into(),
        fill_path: fill.into(),
        path2: path2.into(),
        color,
        color2,
        legend: crate::i18n::tr(legend.0).into(),
        legend2: crate::i18n::tr(legend.1).into(),
        count: a.len() as i32,
        hover: ModelRc::new(VecModel::from(hover)),
        height: height,
    }
}

pub fn refresh(ui: &Rc<Ui>) {
    let w = ui.window();
    let st = ui.st.borrow();
    let Some(s) = st.snap.clone() else { return };
    let hw = st.sensors.hardware.clone();
    let selected = st.perf_selected.clone();
    let info = st.system_info.clone();
    drop(st);

    let th = w.global::<Theme>();
    let c = Colors {
        cpu: th.get_series_cpu(),
        mem: th.get_series_mem(),
        disk: th.get_series_disk(),
        alt: th.get_series_alt(),
        net: th.get_series_net(),
        gpu: th.get_series_gpu(),
    };
    let ser = |k: &str| s.series.get(k).cloned().unwrap_or_default();
    let h = &s.history;
    let cpu_t = cpu_temp(&hw);
    let gpu_t = gpu_temp(&hw);
    let mem_pct = s.memory.used as f64 / s.memory.total.max(1) as f64 * 100.0;

    let mut tiles = vec![
        TileData {
            id: "cpu".into(),
            title: "CPU".into(),
            subtitle: format!(
                "{}  {}{}",
                format::pct(s.cpu.usage),
                format::ghz(s.cpu.frequency_mhz),
                cpu_t.map(|t| format!("  {}", format::temp(t))).unwrap_or_default()
            ),
            a: h.cpu.iter().map(|&v| v as f64).collect(),
            b: None,
            max: 100.0,
            color: c.cpu,
            color2: c.cpu,
        },
        TileData {
            id: "memory".into(),
            title: crate::i18n::tr("Memory").into(),
            subtitle: format!("{} / {} ({})", format::bytes(s.memory.used), format::bytes(s.memory.total), format::pct(mem_pct as f32)),
            a: h.memory.iter().map(|&v| v as f64).collect(),
            b: None,
            max: 100.0,
            color: c.mem,
            color2: c.mem,
        },
    ];
    for d in &s.physical_disks {
        tiles.push(TileData {
            id: format!("disk{}", d.index),
            title: if d.volumes.is_empty() { crate::i18n::trf("Disk {}", &[&d.index]) } else { crate::i18n::trf("Disk {} ({})", &[&d.index, &d.volumes.join(" ")]) },
            subtitle: format!("{}  {}", d.kind, format::pct(d.active)),
            a: ser(&format!("disk{}.active", d.index)),
            b: None,
            max: 100.0,
            color: c.disk,
            color2: c.disk,
        });
    }
    for i in &s.network.interfaces {
        let rx = ser(&format!("net:{}.rx", i.name));
        let tx = ser(&format!("net:{}.tx", i.name));
        let peak = rx.iter().chain(tx.iter()).cloned().fold(0.0, f64::max);
        tiles.push(TileData {
            id: format!("net:{}", i.name),
            title: i.name.clone(),
            subtitle: format!("↓ {}  ↑ {}", format::bits(i.rx_per_sec), format::bits(i.tx_per_sec)),
            a: rx,
            b: Some(tx),
            max: nice_max(peak, 100.0 * KB),
            color: c.net,
            color2: c.cpu,
        });
    }
    if let Some(g) = &s.gpu {
        tiles.push(TileData {
            id: "gpu".into(),
            title: "GPU".into(),
            subtitle: format!(
                "{}{}  {}",
                format::pct(g.usage),
                gpu_t.map(|t| format!("  {}", format::temp(t))).unwrap_or_default(),
                g.name
            ),
            a: h.gpu.iter().map(|&v| v as f64).collect(),
            b: None,
            max: 100.0,
            color: c.gpu,
            color2: c.gpu,
        });
    }
    let current = tiles.iter().find(|t| t.id == selected).unwrap_or(&tiles[0]);
    let cur_id = current.id.clone();

    let perf = w.global::<Perf>();
    let tile_models: Vec<PerfTile> = tiles
        .iter()
        .map(|t| {
            let (path, fill) = paths(&t.a, t.max);
            PerfTile {
                id: t.id.clone().into(),
                title: t.title.clone().into(),
                subtitle: t.subtitle.clone().into(),
                path: path.into(),
                fill_path: fill.into(),
                path2: t.b.as_ref().map(|b| paths(b, t.max).0).unwrap_or_default().into(),
                color: t.color,
                color2: t.color2,
            }
        })
        .collect();
    perf.set_tiles(ModelRc::new(VecModel::from(tile_models)));
    perf.set_selected(cur_id.clone().into());
    perf.set_note(if s.gpu.is_none() { crate::i18n::tr("GPU counters are not available on this system.").into() } else { SharedString::new() });

    let pct_fmt = |v: f64| format::pct(v as f32);
    let mut charts = vec![];
    let mut stats = vec![];
    let mut bars = vec![];
    let mut bars_title = "";
    let mut cores = vec![];
    let mut title = current.title.clone();
    let mut subtitle = String::new();

    if cur_id == "cpu" {
        subtitle = info.as_ref().map(|i| i.cpu_brand.clone()).unwrap_or_default();
        charts.push(chart("% Utilization", "100%".into(), &current.a, None, 100.0, c.cpu, c.cpu, ("", ""), &pct_fmt, 220.0));
        stats.push(metric("Utilization", format::pct(s.cpu.usage)));
        stats.push(metric("Speed", format::ghz(s.cpu.frequency_mhz)));
        if let Some(t) = cpu_t {
            stats.push(metric("Temperature", format::temp(t)));
        }
        stats.push(metric("Processes", s.cpu.process_count.to_string()));
        let uptime = info.as_ref().map(|i| (s.timestamp / 1000).saturating_sub(i.boot_time));
        stats.push(metric("Up time", uptime.map(format::duration).unwrap_or_else(|| "—".into())));
        stats.push(metric("Cores", info.as_ref().and_then(|i| i.physical_cores).map(|n| n.to_string()).unwrap_or_else(|| "—".into())));
        stats.push(metric("Logical processors", s.cpu.per_core.len().to_string()));
        cores = s.cpu.per_core.iter().enumerate().map(|(i, &v)| CoreBar { label: i.to_string().into(), value: v / 100.0 }).collect();
    } else if cur_id == "memory" {
        subtitle = crate::i18n::trf("{} installed", &[&format::bytes(s.memory.total)]);
        charts.push(chart("Memory usage", "100%".into(), &current.a, None, 100.0, c.mem, c.mem, ("", ""), &pct_fmt, 220.0));
        stats.push(metric("In use", format::bytes(s.memory.used)));
        stats.push(metric("Available", format::bytes(s.memory.available)));
        stats.push(metric("Total", format::bytes(s.memory.total)));
        stats.push(metric("Page file in use", format::bytes(s.memory.swap_used)));
        let swap = if s.memory.swap_total > 0 { s.memory.swap_used as f32 / s.memory.swap_total as f32 } else { 0.0 };
        bars.push(BarItem {
            label: crate::i18n::tr("Physical memory").into(),
            sub: SharedString::new(),
            right: format!("{} of {}", format::bytes(s.memory.used), format::bytes(s.memory.total)).into(),
            value: (mem_pct / 100.0) as f32,
            color: c.mem,
        });
        bars.push(BarItem {
            label: crate::i18n::tr("Page file").into(),
            sub: SharedString::new(),
            right: format!("{} of {}", format::bytes(s.memory.swap_used), format::bytes(s.memory.swap_total)).into(),
            value: swap,
            color: c.mem,
        });
    } else if let Some(d) = s.physical_disks.iter().find(|d| format!("disk{}", d.index) == cur_id) {
        title = crate::i18n::trf("Disk {}", &[&d.index]);
        subtitle = d.model.clone();
        let r = ser(&format!("disk{}.read", d.index));
        let wr = ser(&format!("disk{}.write", d.index));
        let peak = r.iter().chain(wr.iter()).cloned().fold(0.0, f64::max);
        let max = nice_max(peak, MB);
        charts.push(chart("Active time", "100%".into(), &current.a, None, 100.0, c.disk, c.disk, ("", ""), &pct_fmt, 150.0));
        let rate_fmt = |v: f64| format::rate(v as u64);
        charts.push(chart("Transfer rate", format::rate(max as u64), &r, Some(&wr), max, c.disk, c.alt, ("Read", "Write"), &rate_fmt, 150.0));
        stats.push(metric("Active time", format::pct(d.active)));
        stats.push(metric("Average response", format!("{:.1} ms", d.avg_response_ms)));
        stats.push(metric("Read speed", format::rate(d.read_per_sec)));
        stats.push(metric("Write speed", format::rate(d.write_per_sec)));
        stats.push(metric("Capacity", format::bytes(d.size)));
        stats.push(metric("Type", format!("{} · {}", d.kind, d.bus)));
        let model = d.model.to_lowercase();
        let disk_temp = hw
            .iter()
            .filter(|x| x.kind == "Storage")
            .find(|x| {
                let words: Vec<&str> = x.name.split_whitespace().collect();
                let tail = words[words.len().saturating_sub(2)..].join(" ").to_lowercase();
                !tail.is_empty() && model.contains(&tail)
            })
            .and_then(|x| x.sensors.iter().find(|s| s.kind == "Temperature").and_then(|s| s.value));
        if let Some(t) = disk_temp {
            stats.push(metric("Temperature", format::temp(t)));
        }
        bars_title = "Volumes";
        for v in s.disks.iter().filter(|v| d.volumes.iter().any(|l| v.mount_point.to_uppercase().starts_with(&l.to_uppercase()))) {
            bars.push(BarItem {
                label: v.mount_point.clone().into(),
                sub: format!("{} · {}", if v.name.is_empty() { crate::i18n::tr("Local Disk") } else { v.name.clone() }, v.file_system).into(),
                right: crate::i18n::trf("{} free of {}", &[&format::bytes(v.available), &format::bytes(v.total)]).into(),
                value: if v.total > 0 { (v.total - v.available) as f32 / v.total as f32 } else { 0.0 },
                color: c.disk,
            });
        }
    } else if let Some(i) = s.network.interfaces.iter().find(|i| format!("net:{}", i.name) == cur_id) {
        subtitle = i.mac.clone();
        let bits_fmt = |v: f64| format::bits(v as u64);
        charts.push(chart(
            "Throughput",
            format::bits(current.max as u64),
            &current.a,
            current.b.as_deref(),
            current.max,
            c.net,
            c.cpu,
            ("Receive", "Send"),
            &bits_fmt,
            220.0,
        ));
        stats.push(metric("Receive", format::bits(i.rx_per_sec)));
        stats.push(metric("Send", format::bits(i.tx_per_sec)));
        stats.push(metric("Received since boot", format::bytes(i.total_rx)));
        stats.push(metric("Sent since boot", format::bytes(i.total_tx)));
    } else if let (true, Some(g)) = (cur_id == "gpu", &s.gpu) {
        subtitle = g.name.clone();
        charts.push(chart("Busiest engine utilization", "100%".into(), &current.a, None, 100.0, c.gpu, c.gpu, ("", ""), &pct_fmt, 220.0));
        let gpu_hw: Vec<_> = hw.iter().filter(|x| x.kind.starts_with("Gpu")).flat_map(|x| x.sensors.iter()).collect();
        let hot = gpu_hw.iter().find(|x| x.kind == "Temperature" && x.name.to_lowercase().replace(' ', "").contains("hotspot")).and_then(|x| x.value);
        let fan = gpu_hw.iter().find(|x| x.kind == "Fan").and_then(|x| x.value);
        stats.push(metric("Utilization", format::pct(g.usage)));
        if let Some(t) = gpu_t {
            stats.push(metric("Temperature", format::temp(t)));
        }
        if let Some(t) = hot {
            stats.push(metric("Hot spot", format::temp(t)));
        }
        if let Some(f) = fan {
            stats.push(metric("Fan", format!("{} RPM", f.round())));
        }
        stats.push(metric(
            "Dedicated memory",
            match g.dedicated_total {
                Some(t) => format!("{} / {}", format::bytes(g.dedicated_used), format::bytes(t)),
                None => format::bytes(g.dedicated_used),
            },
        ));
        stats.push(metric("Shared memory", format::bytes(g.shared_used)));
        bars_title = "Engines";
        for e in &g.engines {
            bars.push(BarItem {
                label: e.name.clone().into(),
                sub: SharedString::new(),
                right: format::pct(e.usage).into(),
                value: e.usage / 100.0,
                color: c.gpu,
            });
        }
    }

    perf.set_title(title.into());
    perf.set_subtitle(subtitle.into());
    perf.set_charts(ModelRc::new(VecModel::from(charts)));
    perf.set_stats(ModelRc::new(VecModel::from(stats)));
    perf.set_bars_title(crate::i18n::tr(bars_title).into());
    perf.set_bars(ModelRc::new(VecModel::from(bars)));
    perf.set_cores(ModelRc::new(VecModel::from(cores)));
}

pub fn wire(ui: &Rc<Ui>) {
    let u = ui.clone();
    ui.window().global::<Perf>().on_select(move |id| {
        u.st.borrow_mut().perf_selected = id.to_string();
        refresh(&u);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_scale_and_paths() {
        assert_eq!(nice_max(0.0, 100.0), 100.0);
        assert_eq!(nice_max(130.0, 100.0), 200.0);
        assert_eq!(nice_max(4_100_000.0, 1.0), 5_000_000.0);
        let (line, fill) = paths(&[0.0, 50.0, 100.0], 100.0);
        assert!(line.starts_with("M "));
        assert!(line.trim_end().ends_with("100.00 0.00"));
        assert!(fill.ends_with('Z'));
    }
}

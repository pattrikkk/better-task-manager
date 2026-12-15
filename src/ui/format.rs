//! Number formatting for the interface (same rules as Windows Task Manager:
//! binary units for sizes, bits per second for network).

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

pub fn bytes(n: u64) -> String {
    if n == 0 {
        return "0 B".into();
    }
    let i = ((n as f64).ln() / 1024f64.ln()).floor().clamp(0.0, 4.0) as usize;
    let v = n as f64 / 1024f64.powi(i as i32);
    if i == 0 {
        format!("{v:.0} {}", UNITS[i])
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

pub fn rate(n: u64) -> String {
    format!("{}/s", bytes(n))
}

/// Network rates are conventionally bits per second.
pub fn bits(bytes_per_sec: u64) -> String {
    let b = bytes_per_sec as f64 * 8.0;
    if b < 1000.0 {
        return format!("{} bps", b.round() as u64);
    }
    let units = ["Kbps", "Mbps", "Gbps"];
    let mut v = b / 1000.0;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

pub fn pct(v: f32) -> String {
    format!("{v:.0}%")
}

pub fn pct1(v: f32) -> String {
    format!("{v:.1}%")
}

pub fn temp(c: f32) -> String {
    format!("{c:.0} °C")
}

pub fn ghz(mhz: u64) -> String {
    format!("{:.2} GHz", mhz as f64 / 1000.0)
}

pub fn duration(secs: u64) -> String {
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}:{h:02}:{m:02}:{s:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

/// Local date and time, e.g. "15. 12. 2026 14:03:22" style via Windows' own formatting.
pub fn date_time(epoch_secs: u64) -> String {
    crate::win::local_time_string(epoch_secs)
}

pub fn interval_label(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_task_manager() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(200 * 1024 * 1024), "200 MB");
        assert_eq!(rate(2048), "2.0 KB/s");
        assert_eq!(bits(100), "800 bps");
        assert_eq!(bits(125), "1.0 Kbps");
        assert_eq!(bits(1_250_000), "10.0 Mbps");
        assert_eq!(duration(3661), "01:01:01");
        assert_eq!(duration(90061), "1:01:01:01");
        assert_eq!(interval_label(500), "500 ms");
        assert_eq!(interval_label(2000), "2 s");
    }
}

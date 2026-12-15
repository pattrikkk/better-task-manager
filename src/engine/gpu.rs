//! GPU metrics from the Windows performance counters Task Manager reads
//! (`GPU Engine` and `GPU Adapter Memory`, available on WDDM 2.0+ drivers).
//! When the counters are missing, the GPU is reported as unavailable rather
//! than guessed.

use std::collections::HashMap;

use super::model::{GpuEngine, GpuStats};

/// One parsed `GPU Engine` counter instance, e.g.
/// `pid_1234_luid_0x00000000_0x0000C5D2_phys_0_eng_3_engtype_VideoDecode`.
#[derive(Debug, PartialEq)]
pub struct EngineInstance<'a> {
    pub pid: u32,
    pub adapter: &'a str,
    pub engine: &'a str,
    pub engine_type: &'a str,
}

pub fn parse_engine_instance(name: &str) -> Option<EngineInstance<'_>> {
    let rest = name.strip_prefix("pid_")?;
    let (pid, rest) = rest.split_once('_')?;
    let pid = pid.parse().ok()?;
    let eng_at = rest.find("_eng_")?;
    let adapter = &rest[..eng_at];
    let after = &rest[eng_at + 5..];
    let (engine, engine_type) = after.split_once("_engtype_")?;
    if !adapter.starts_with("luid_") {
        return None;
    }
    Some(EngineInstance { pid, adapter, engine, engine_type })
}

/// Friendly label for an engine type counter suffix.
fn engine_label(raw: &str) -> String {
    match raw {
        "3D" => "3D".into(),
        "VideoDecode" => "Video Decode".into(),
        "VideoEncode" => "Video Encode".into(),
        "VideoProcessing" => "Video Processing".into(),
        "Copy" => "Copy".into(),
        "Compute_0" | "Compute_1" | "Compute" => "Compute".into(),
        other => other.replace('_', " "),
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct EngineSummary {
    /// Busiest single engine, 0–100.
    pub overall: f32,
    /// Busiest engine of each type, sorted by label.
    pub by_type: Vec<(String, f32)>,
    /// Each process's busiest engine.
    pub by_pid: HashMap<u32, f32>,
}

/// Fold per-process engine samples into Task Manager-style figures: an
/// engine's load is the sum of every process on it; the GPU's load is its
/// busiest engine; a process's load is its busiest engine.
pub fn summarize_engines<'a>(samples: impl IntoIterator<Item = (&'a str, f64)>) -> EngineSummary {
    let mut per_engine: HashMap<(&str, &str, &str), f64> = HashMap::new();
    let mut by_pid: HashMap<u32, f32> = HashMap::new();
    for (name, value) in samples {
        let Some(inst) = parse_engine_instance(name) else { continue };
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        *per_engine.entry((inst.adapter, inst.engine, inst.engine_type)).or_default() += value;
        let slot = by_pid.entry(inst.pid).or_default();
        *slot = slot.max(value.min(100.0) as f32);
    }
    let mut types: HashMap<String, f32> = HashMap::new();
    let mut overall = 0f32;
    for ((_, _, ty), total) in per_engine {
        let v = total.min(100.0) as f32;
        overall = overall.max(v);
        let slot = types.entry(engine_label(ty)).or_default();
        *slot = slot.max(v);
    }
    let mut by_type: Vec<_> = types.into_iter().collect();
    by_type.sort_by(|a, b| a.0.cmp(&b.0));
    by_pid.retain(|_, v| *v > 0.0);
    EngineSummary { overall, by_type, by_pid }
}

pub struct GpuReading {
    pub stats: GpuStats,
    pub by_pid: HashMap<u32, f32>,
}

#[cfg(windows)]
pub use win::GpuSampler;

#[cfg(not(windows))]
pub struct GpuSampler;

#[cfg(not(windows))]
impl GpuSampler {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn sample(&mut self) -> Option<GpuReading> {
        None
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::engine::pdh::{from_wide, wide, Counter, Query};
    use std::ffi::c_void;

    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_BINARY: u32 = 0x0000_0008;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    const RRF_RT_REG_QWORD: u32 = 0x0000_0040;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            value_type: *mut u32,
            data: *mut c_void,
            data_len: *mut u32,
        ) -> i32;
    }

    pub struct GpuSampler {
        query: Query,
        engine: Counter,
        dedicated: Counter,
        shared: Counter,
        name: String,
        dedicated_total: Option<u64>,
    }

    impl GpuSampler {
        pub fn new() -> Option<Self> {
            let query = Query::open()?;
            let engine = query.add(r"\GPU Engine(*)\Utilization Percentage")?;
            let dedicated = query.add(r"\GPU Adapter Memory(*)\Dedicated Usage")?;
            let shared = query.add(r"\GPU Adapter Memory(*)\Shared Usage")?;
            // Utilization is a rate counter: take the baseline sample now.
            query.collect();
            let (name, dedicated_total) = primary_adapter();
            Some(Self { query, engine, dedicated, shared, name, dedicated_total })
        }

        pub fn sample(&mut self) -> Option<GpuReading> {
            if !self.query.collect() {
                return None;
            }
            let engines = self.query.read(self.engine)?;
            let summary = summarize_engines(engines.iter().map(|(n, v)| (n.as_str(), *v)));
            // The adapter holding the most dedicated memory is the one doing the
            // work (the discrete GPU on hybrid laptops).
            let dedicated = self.query.read(self.dedicated).unwrap_or_default();
            let shared = self.query.read(self.shared).unwrap_or_default();
            let (adapter, dedicated_used) = dedicated
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(n, v)| (n.clone(), *v as u64))
                .unwrap_or_default();
            let shared_used =
                shared.iter().find(|(n, _)| *n == adapter).map(|(_, v)| *v as u64).unwrap_or(0);
            Some(GpuReading {
                stats: GpuStats {
                    name: self.name.clone(),
                    usage: summary.overall,
                    engines: summary
                        .by_type
                        .into_iter()
                        .map(|(name, usage)| GpuEngine { name, usage })
                        .collect(),
                    dedicated_used,
                    dedicated_total: self.dedicated_total,
                    shared_used,
                },
                by_pid: summary.by_pid,
            })
        }
    }

    fn reg_string(key: &str, value: &str) -> Option<String> {
        let (k, v) = (wide(key), wide(value));
        let mut buf = vec![0u16; 512];
        let mut len = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut c_void,
                &mut len,
            )
        };
        (rc == 0).then(|| unsafe { from_wide(buf.as_ptr()) })
    }

    fn reg_u64(key: &str, value: &str) -> Option<u64> {
        let (k, v) = (wide(key), wide(value));
        let mut data = 0u64;
        let mut len = 8u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_QWORD | RRF_RT_REG_DWORD | RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                &mut data as *mut u64 as *mut c_void,
                &mut len,
            )
        };
        (rc == 0 && len <= 8).then_some(data)
    }

    /// Name and dedicated memory of the display adapter with the most VRAM,
    /// from the display adapter class key in the registry.
    fn primary_adapter() -> (String, Option<u64>) {
        const CLASS: &str =
            r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
        let mut best: Option<(String, u64)> = None;
        for i in 0..16 {
            let key = format!(r"{CLASS}\{i:04}");
            let Some(name) = reg_string(&key, "DriverDesc") else { continue };
            if name.contains("Basic Render") || name.contains("Basic Display") {
                continue;
            }
            let mem = reg_u64(&key, "HardwareInformation.qwMemorySize")
                .or_else(|| reg_u64(&key, "HardwareInformation.MemorySize"))
                .unwrap_or(0);
            if best.as_ref().map_or(true, |(_, m)| mem > *m) {
                best = Some((name, mem));
            }
        }
        match best {
            Some((name, mem)) => (name, (mem > 0).then_some(mem)),
            None => ("GPU".into(), None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_engine_instance_names() {
        let i = parse_engine_instance("pid_1234_luid_0x00000000_0x0000C5D2_phys_0_eng_3_engtype_VideoDecode")
            .unwrap();
        assert_eq!(i.pid, 1234);
        assert_eq!(i.adapter, "luid_0x00000000_0x0000C5D2_phys_0");
        assert_eq!(i.engine, "3");
        assert_eq!(i.engine_type, "VideoDecode");
        assert!(parse_engine_instance("luid_0x0_phys_0").is_none());
        assert!(parse_engine_instance("pid_x_luid_0_eng_0_engtype_3D").is_none());
    }

    #[test]
    fn engine_load_sums_processes_and_gpu_takes_busiest_engine() {
        let a = "luid_0x00000000_0x0000C5D2_phys_0";
        let n = |pid: u32, eng: u32, ty: &str| format!("pid_{pid}_{a}_eng_{eng}_engtype_{ty}");
        let names = [n(10, 0, "3D"), n(20, 0, "3D"), n(10, 1, "Copy"), n(30, 2, "VideoDecode")];
        let values = [30.0, 25.0, 70.0, 5.0];
        let s = summarize_engines(names.iter().map(|s| s.as_str()).zip(values));
        assert_eq!(s.overall, 70.0);
        assert_eq!(s.by_pid[&10], 70.0);
        assert_eq!(s.by_pid[&20], 25.0);
        let three_d = s.by_type.iter().find(|(n, _)| n == "3D").unwrap().1;
        assert_eq!(three_d, 55.0);
        assert!(s.by_type.iter().any(|(n, _)| n == "Video Decode"));
    }

    #[test]
    fn engine_load_is_capped_and_ignores_garbage() {
        let a = "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D";
        let b = "pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D";
        let s = summarize_engines([(a, 80.0), (b, 60.0), ("junk", 99.0), (a, f64::NAN)]);
        assert_eq!(s.overall, 100.0);
    }
}

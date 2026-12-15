//! The monitoring engine. It owns every system query and process operation;
//! the Tauri layer only schedules it and forwards its results.

pub mod gpu;
pub mod history;
pub mod model;
#[cfg(windows)]
mod pdh;
pub mod safety;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{DiskKind, Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, System, Users};

use gpu::GpuSampler;
use history::{rate, Ring};
use model::*;
use safety::{check_kill, protection_reason, KillError};

/// Samples kept for charts: one minute at the default 1 s interval.
pub const HISTORY_LEN: usize = 60;
/// Volumes change rarely; list them every N samples.
const DISK_LIST_EVERY: u32 = 5;

fn text<S: AsRef<OsStr>>(s: S) -> String {
    s.as_ref().to_string_lossy().into_owned()
}

/// Per-core utilization from `Processor Information` instance values, whose
/// names are `"<group>,<core>"` plus `"_Total"` / `"<group>,_Total"`.
/// Returns (total, per core in group/core order). Values above 100 (turbo)
/// are capped, as Task Manager does.
pub fn processor_utilization(values: &[(String, f64)]) -> (Option<f32>, Vec<f32>) {
    let cap = |v: f64| v.clamp(0.0, 100.0) as f32;
    let total = values.iter().find(|(n, _)| n == "_Total").map(|(_, v)| cap(*v));
    let mut cores: Vec<((u32, u32), f32)> = values
        .iter()
        .filter_map(|(n, v)| {
            let (g, c) = n.split_once(',')?;
            Some(((g.parse().ok()?, c.parse().ok()?), cap(*v)))
        })
        .collect();
    cores.sort_by_key(|(k, _)| *k);
    (total, cores.into_iter().map(|(_, v)| v).collect())
}

/// Whole-system CPU from the `Processor Information` counters, the source
/// Task Manager uses. `sysinfo` reads the legacy `Processor` object, which
/// is missing on systems whose legacy counter registration is damaged.
#[cfg(windows)]
struct CpuCounters {
    query: pdh::Query,
    utility: pdh::Counter,
    frequency: Option<pdh::Counter>,
    performance: Option<pdh::Counter>,
}

#[cfg(windows)]
impl CpuCounters {
    fn new() -> Option<Self> {
        let query = pdh::Query::open()?;
        let utility = query.add(r"\Processor Information(*)\% Processor Utility")?;
        let frequency = query.add(r"\Processor Information(_Total)\Processor Frequency");
        let performance = query.add(r"\Processor Information(_Total)\% Processor Performance");
        query.collect();
        Some(Self { query, utility, frequency, performance })
    }

    /// (total %, per-core %, current speed in MHz)
    fn sample(&self) -> Option<(f32, Vec<f32>, Option<u64>)> {
        if !self.query.collect() {
            return None;
        }
        let (total, cores) = processor_utilization(&self.query.read(self.utility)?);
        // Live speed = base frequency x performance %, as Task Manager shows it.
        let base = self.frequency.and_then(|c| self.query.read_sum(c));
        let perf = self.performance.and_then(|c| self.query.read_sum(c));
        let mhz = match (base, perf) {
            (Some(b), Some(p)) if b > 0.0 && p > 0.0 => Some((b * p / 100.0) as u64),
            (Some(b), _) if b > 0.0 => Some(b as u64),
            _ => None,
        };
        Some((total?, cores, mhz))
    }
}

/// Whole-system disk throughput. Prefers the `PhysicalDisk` counters (which
/// also give active time), then the newer `FileSystem Disk Activity` set;
/// without either the engine falls back to summed process I/O.
#[cfg(windows)]
struct DiskCounters {
    query: pdh::Query,
    read: pdh::Counter,
    write: pdh::Counter,
    idle: Option<pdh::Counter>,
}

#[cfg(windows)]
impl DiskCounters {
    fn new() -> Option<Self> {
        Self::physical().or_else(Self::file_system)
    }

    fn physical() -> Option<Self> {
        let query = pdh::Query::open()?;
        let read = query.add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec")?;
        let write = query.add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec")?;
        let idle = Some(query.add(r"\PhysicalDisk(_Total)\% Idle Time")?);
        query.collect();
        Some(Self { query, read, write, idle })
    }

    fn file_system() -> Option<Self> {
        let query = pdh::Query::open()?;
        let read = query.add(r"\FileSystem Disk Activity(_Total)\FileSystem Bytes Read")?;
        let write = query.add(r"\FileSystem Disk Activity(_Total)\FileSystem Bytes Written")?;
        query.collect();
        Some(Self { query, read, write, idle: None })
    }

    /// (read B/s, write B/s, active time % when known)
    fn sample(&self) -> Option<(u64, u64, Option<f32>)> {
        if !self.query.collect() {
            return None;
        }
        let r = self.query.read_sum(self.read)?;
        let w = self.query.read_sum(self.write)?;
        let active = self
            .idle
            .and_then(|c| self.query.read_sum(c))
            .map(|idle| (100.0 - idle).clamp(0.0, 100.0) as f32);
        Some((r.max(0.0) as u64, w.max(0.0) as u64, active))
    }
}

#[cfg(not(windows))]
struct CpuCounters;

#[cfg(not(windows))]
impl CpuCounters {
    fn new() -> Option<Self> {
        None
    }
    fn sample(&self) -> Option<(f32, Vec<f32>, Option<u64>)> {
        None
    }
}

#[cfg(not(windows))]
struct DiskCounters;

#[cfg(not(windows))]
impl DiskCounters {
    fn new() -> Option<Self> {
        None
    }
    fn sample(&self) -> Option<(u64, u64, Option<f32>)> {
        None
    }
}

struct Rings {
    cpu: Ring<f32>,
    memory: Ring<f32>,
    disk_read: Ring<u64>,
    disk_write: Ring<u64>,
    net_rx: Ring<u64>,
    net_tx: Ring<u64>,
    gpu: Ring<f32>,
}

impl Rings {
    fn new() -> Self {
        Self {
            cpu: Ring::new(HISTORY_LEN),
            memory: Ring::new(HISTORY_LEN),
            disk_read: Ring::new(HISTORY_LEN),
            disk_write: Ring::new(HISTORY_LEN),
            net_rx: Ring::new(HISTORY_LEN),
            net_tx: Ring::new(HISTORY_LEN),
            gpu: Ring::new(HISTORY_LEN),
        }
    }

    fn snapshot(&self) -> History {
        History {
            cpu: self.cpu.to_vec(),
            memory: self.memory.to_vec(),
            disk_read: self.disk_read.to_vec(),
            disk_write: self.disk_write.to_vec(),
            net_rx: self.net_rx.to_vec(),
            net_tx: self.net_tx.to_vec(),
            gpu: self.gpu.to_vec(),
        }
    }
}

pub struct Engine {
    sys: System,
    users: Users,
    gpu: Option<GpuSampler>,
    cpu_counters: Option<CpuCounters>,
    disk_counters: Option<DiskCounters>,
    net_prev: HashMap<String, (u64, u64)>,
    disks: Vec<DiskStats>,
    ticks: u32,
    last: Instant,
    rings: Rings,
    self_pid: u32,
    physical: crate::win::disks::DiskMonitor,
    series: HashMap<String, SeriesRing>,
    owners: HashMap<(u32, u64), (Option<u32>, Option<String>)>,
}

enum SeriesRing {
    F(Ring<f64>),
}

impl Engine {
    fn push_series(&mut self, key: String, v: f64) {
        let SeriesRing::F(r) = self.series.entry(key).or_insert_with(|| SeriesRing::F(Ring::new(HISTORY_LEN)));
        r.push(v);
    }

    /// The (pid, start time) the user picked is still that process and is not protected.
    pub fn check_target(&mut self, pid: u32, start_time: u64) -> Result<String, KillError> {
        let key = Pid::from_u32(pid);
        self.sys.refresh_processes(ProcessesToUpdate::Some(&[key]), false);
        let p = self.sys.process(key);
        let name = p.map(|p| text(p.name()));
        check_kill(pid, start_time, p.zip(name.as_deref()).map(|(p, n)| (n, p.start_time())), self.self_pid)?;
        Ok(name.unwrap_or_default())
    }

    /// pid -> parent pid for every process from the last refresh.
    pub fn parents(&self) -> HashMap<u32, Option<u32>> {
        self.sys.processes().iter().map(|(pid, p)| (pid.as_u32(), p.parent().map(|x| x.as_u32()))).collect()
    }

    pub fn start_time(&self, pid: u32) -> Option<u64> {
        self.sys.process(Pid::from_u32(pid)).map(|p| p.start_time())
    }
}

impl Engine {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        Self {
            sys,
            users: Users::new_with_refreshed_list(),
            gpu: GpuSampler::new(),
            cpu_counters: CpuCounters::new(),
            disk_counters: DiskCounters::new(),
            net_prev: HashMap::new(),
            disks: Vec::new(),
            ticks: 0,
            last: Instant::now(),
            rings: Rings::new(),
            self_pid: std::process::id(),
            physical: crate::win::disks::DiskMonitor::new(),
            series: HashMap::new(),
            owners: HashMap::new(),
        }
    }

    pub fn system_info(&self) -> SystemInfo {
        let cpus = self.sys.cpus();
        SystemInfo {
            host_name: System::host_name().unwrap_or_default(),
            os_name: System::long_os_version().or_else(System::name).unwrap_or_else(|| "Windows".into()),
            os_version: System::os_version().unwrap_or_default(),
            kernel_version: System::kernel_version().unwrap_or_default(),
            cpu_brand: cpus.first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            logical_cores: cpus.len(),
            physical_cores: self.sys.physical_core_count(),
            boot_time: System::boot_time(),
        }
    }

    /// Refresh everything and produce one snapshot.
    pub fn sample(&mut self) -> Snapshot {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;

        // Total CPU comes from our own counters when they work: sysinfo's
        // refresh can take ~0.5 s per call where the legacy Processor counter
        // is broken. Per-process CPU does not depend on it.
        crate::diag::stage("cpu counters");
        let counters = self.cpu_counters.as_ref().and_then(|c| c.sample()).filter(|c| !c.1.is_empty());
        if counters.is_none() {
            self.sys.refresh_cpu_usage();
        }
        crate::diag::stage("memory and processes");
        self.sys.refresh_memory();
        self.sys.refresh_processes(ProcessesToUpdate::All, true);

        crate::diag::stage("gpu");
        let gpu = self.gpu.as_mut().and_then(|g| g.sample());
        let gpu_by_pid = gpu.as_ref().map(|g| &g.by_pid);

        // Processes
        crate::diag::stage("app windows");
        let windows = crate::win::proc::app_windows();
        let private_ws = crate::win::proc::private_working_sets();
        let mut owners = std::mem::take(&mut self.owners);
        let mut live_keys = std::collections::HashSet::new();
        crate::diag::stage("process rows (owners)");
        let cores = self.sys.cpus().len().max(1) as f32;
        let mut proc_read = 0u64;
        let mut proc_write = 0u64;
        let processes: Vec<ProcessRow> = self
            .sys
            .processes()
            .iter()
            .map(|(pid, p)| {
                let pid = pid.as_u32();
                let io = p.disk_usage();
                proc_read += io.read_bytes;
                proc_write += io.written_bytes;
                let name = text(p.name());
                let okey = (pid, p.start_time());
                live_keys.insert(okey);
                let (session, user) = owners
                    .entry(okey)
                    .or_insert_with(|| (crate::win::proc::session_of(pid), crate::win::proc::owner_of(pid)))
                    .clone();
                ProcessRow {
                    exe: p.exe().map(|e| e.display().to_string()).filter(|e| !e.is_empty()),
                    window_title: windows.get(&pid).cloned(),
                    session,
                    user,
                    threads: p.tasks().map(|t| t.len() as u32),
                    pid,
                    parent_pid: p.parent().map(|pp| pp.as_u32()),
                    protected: protection_reason(pid, &name, self.self_pid).is_some(),
                    name,
                    // sysinfo reports per-core percent; Windows tools show share of all cores.
                    cpu: (p.cpu_usage() / cores).clamp(0.0, 100.0),
                    // Private working set, as Windows Task Manager shows it; the
                    // full working set (shared DLLs included) only as a fallback.
                    memory: private_ws.get(&pid).copied().unwrap_or_else(|| p.memory()),
                    disk_per_sec: ((io.read_bytes + io.written_bytes) as f64 / elapsed) as u64,
                    gpu: gpu_by_pid.map(|m| m.get(&pid).copied().unwrap_or(0.0)),
                    status: p.status().to_string(),
                    start_time: p.start_time(),
                }
            })
            .collect();
        owners.retain(|k, _| live_keys.contains(k));
        self.owners = owners;

        // CPU and memory
        let base_mhz = self.sys.cpus().first().map(|c| c.frequency()).unwrap_or(0);
        let cpu = match counters {
            Some((usage, per_core, mhz)) => CpuStats {
                usage,
                per_core,
                frequency_mhz: mhz.unwrap_or(base_mhz),
                process_count: processes.len(),
            },
            None => CpuStats {
                usage: self.sys.global_cpu_usage(),
                per_core: self.sys.cpus().iter().map(|c| c.cpu_usage()).collect(),
                frequency_mhz: base_mhz,
                process_count: processes.len(),
            },
        };
        let memory = MemoryStats {
            total: self.sys.total_memory(),
            used: self.sys.used_memory(),
            available: self.sys.available_memory(),
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
        };

        // Disks
        if self.ticks % DISK_LIST_EVERY == 0 {
            self.disks = Disks::new_with_refreshed_list()
                .list()
                .iter()
                .map(|d| DiskStats {
                    name: text(d.name()),
                    mount_point: d.mount_point().display().to_string(),
                    file_system: text(d.file_system()),
                    kind: match d.kind() {
                        DiskKind::SSD => "SSD".into(),
                        DiskKind::HDD => "HDD".into(),
                        _ => "Disk".into(),
                    },
                    total: d.total_space(),
                    available: d.available_space(),
                    removable: d.is_removable(),
                })
                .collect();
        }
        let (disk_io, disk_active) = match self.disk_counters.as_ref().and_then(|d| d.sample()) {
            Some((r, w, active)) => (IoRate { read_per_sec: r, write_per_sec: w }, active),
            None => (
                IoRate {
                    read_per_sec: (proc_read as f64 / elapsed) as u64,
                    write_per_sec: (proc_write as f64 / elapsed) as u64,
                },
                None,
            ),
        };

        crate::diag::stage("physical disks");
        let physical_disks = self.physical.sample();
        // With working per-drive counters, the totals and active time come from them.
        let (disk_io, disk_active) = if physical_disks.is_empty() {
            (disk_io, disk_active)
        } else {
            (
                IoRate {
                    read_per_sec: physical_disks.iter().map(|d| d.read_per_sec).sum(),
                    write_per_sec: physical_disks.iter().map(|d| d.write_per_sec).sum(),
                },
                physical_disks.iter().map(|d| d.active).reduce(f32::max),
            )
        };
        for d in &physical_disks {
            self.push_series(format!("disk{}.read", d.index), d.read_per_sec as f64);
            self.push_series(format!("disk{}.write", d.index), d.write_per_sec as f64);
            self.push_series(format!("disk{}.active", d.index), d.active as f64);
        }

        // Network: rates from cumulative adapter counters.
        crate::diag::stage("network");
        let networks = Networks::new_with_refreshed_list();
        let mut interfaces = Vec::new();
        let mut next_prev = HashMap::new();
        for (name, data) in networks.list() {
            let (rx, tx) = (data.total_received(), data.total_transmitted());
            next_prev.insert(name.clone(), (rx, tx));
            if rx == 0 && tx == 0 || is_filter_binding(name) {
                continue; // never-used virtual adapters, and driver copies of real ones
            }
            let (prx, ptx) = self.net_prev.get(name).copied().unwrap_or((rx, tx));
            interfaces.push(InterfaceStats {
                name: name.clone(),
                rx_per_sec: rate(prx, rx, elapsed),
                tx_per_sec: rate(ptx, tx, elapsed),
                total_rx: rx,
                total_tx: tx,
                mac: data.mac_address().to_string(),
            });
        }
        self.net_prev = next_prev;
        for i in &interfaces {
            self.push_series(format!("net:{}.rx", i.name), i.rx_per_sec as f64);
            self.push_series(format!("net:{}.tx", i.name), i.tx_per_sec as f64);
        }
        // A fixed order, so the Performance list never reshuffles with traffic:
        // physical adapters first, then virtual ones, each alphabetical.
        interfaces.sort_by_cached_key(|i| (is_virtual_adapter(&i.name), i.name.to_lowercase()));
        let network = NetworkStats {
            rx_per_sec: interfaces.iter().map(|i| i.rx_per_sec).sum(),
            tx_per_sec: interfaces.iter().map(|i| i.tx_per_sec).sum(),
            interfaces,
        };

        // History
        let mem_pct = if memory.total > 0 { memory.used as f32 / memory.total as f32 * 100.0 } else { 0.0 };
        self.rings.cpu.push(cpu.usage);
        self.rings.memory.push(mem_pct);
        self.rings.disk_read.push(disk_io.read_per_sec);
        self.rings.disk_write.push(disk_io.write_per_sec);
        self.rings.net_rx.push(network.rx_per_sec);
        self.rings.net_tx.push(network.tx_per_sec);
        self.rings.gpu.push(gpu.as_ref().map_or(0.0, |g| g.stats.usage));
        self.ticks = self.ticks.wrapping_add(1);

        Snapshot {
            timestamp: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            cpu,
            memory,
            disks: self.disks.clone(),
            disk_io,
            disk_active,
            network,
            gpu: gpu.map(|g| g.stats),
            processes,
            history: self.rings.snapshot(),
            physical_disks,
            series: self
                .series
                .iter()
                .map(|(k, SeriesRing::F(r))| (k.clone(), r.to_vec()))
                .collect(),
            foreground_pid: crate::win::proc::foreground_pid(),
        }
    }

    pub fn process_details(&mut self, pid: u32) -> Option<ProcessDetails> {
        let key = Pid::from_u32(pid);
        // Fill in fields the periodic refresh skips (user, command line, cwd).
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[key]),
            false,
            ProcessRefreshKind::everything(),
        );
        let p = self.sys.process(key)?;
        let name = text(p.name());
        let parent_pid = p.parent().map(|pp| pp.as_u32());
        let parent_name = p.parent().and_then(|pp| self.sys.process(pp)).map(|pp| text(pp.name()));
        let children = self.sys.processes().values().filter(|c| c.parent() == Some(key)).count();
        let user = p
            .user_id()
            .and_then(|uid| self.users.get_user_by_id(uid))
            .map(|u| u.name().to_string());
        let io = p.disk_usage();
        let reason = protection_reason(pid, &name, self.self_pid);
        let cores = self.sys.cpus().len().max(1) as f32;
        Some(ProcessDetails {
            pid,
            parent_pid,
            parent_name,
            exe: p.exe().map(|e| e.display().to_string()),
            cwd: p.cwd().map(|c| c.display().to_string()),
            command_line: p.cmd().iter().map(text).collect(),
            user,
            status: p.status().to_string(),
            start_time: p.start_time(),
            run_time: p.run_time(),
            cpu: (p.cpu_usage() / cores).clamp(0.0, 100.0),
            memory: p.memory(),
            virtual_memory: p.virtual_memory(),
            disk_read_total: io.total_read_bytes,
            disk_write_total: io.total_written_bytes,
            children,
            protected: reason.is_some(),
            protected_reason: reason.map(str::to_string),
            name,
        })
    }

    /// End one process instance. `start_time` must match the process the user
    /// chose, so a PID that Windows reused is never terminated by mistake.
    pub fn end_process(&mut self, pid: u32, start_time: u64) -> Result<(), KillError> {
        let key = Pid::from_u32(pid);
        self.sys.refresh_processes(ProcessesToUpdate::Some(&[key]), true);
        let p = self.sys.process(key);
        let name = p.map(|p| text(p.name()));
        check_kill(pid, start_time, p.zip(name.as_deref()).map(|(p, n)| (n, p.start_time())), self.self_pid)?;
        if p.map(|p| p.kill()).unwrap_or(false) {
            Ok(())
        } else {
            Err(KillError::Denied)
        }
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor_instances_sort_numerically_and_cap() {
        let v: Vec<(String, f64)> = [("0,10", 5.0), ("0,2", 150.0), ("0,_Total", 40.0), ("_Total", 40.0), ("1,0", 7.0), ("0,0", 1.0)]
            .iter()
            .map(|(n, x)| (n.to_string(), *x))
            .collect();
        let (total, cores) = processor_utilization(&v);
        assert_eq!(total, Some(40.0));
        assert_eq!(cores, vec![1.0, 100.0, 5.0, 7.0]);
    }

    /// Samples the real machine: catches broken bindings and impossible values.
    #[test]
    fn live_sample_is_sane() {
        let mut e = Engine::new();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        e.sample();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let s = e.sample();
        assert!(s.memory.total > 0 && s.memory.used <= s.memory.total);
        assert!((0.0..=100.0).contains(&s.cpu.usage));
        assert_eq!(s.cpu.per_core.len(), e.sys.cpus().len());
        assert!(s.processes.len() > 10);
        assert!(s.processes.iter().all(|p| (0.0..=100.0).contains(&p.cpu)));
        assert!(s.processes.iter().any(|p| p.pid == std::process::id()));
        assert!(!s.disks.is_empty());
        assert_eq!(s.history.cpu.len(), 2);
        if let Some(g) = &s.gpu {
            assert!((0.0..=100.0).contains(&g.usage));
        }
        let info = e.system_info();
        eprintln!(
            "cpu {:.1}% on {} ({} logical) | mem {}/{} MB | {} procs | disks {} | disk io {:?} active {:?} | net rx {} tx {} ({} ifaces) | gpu {:?}",
            s.cpu.usage, info.cpu_brand, info.logical_cores,
            s.memory.used >> 20, s.memory.total >> 20, s.processes.len(), s.disks.len(),
            s.disk_io, s.disk_active, s.network.rx_per_sec, s.network.tx_per_sec, s.network.interfaces.len(),
            s.gpu.as_ref().map(|g| (&g.name, g.usage, g.engines.len(), g.dedicated_used >> 20, g.dedicated_total.map(|t| t >> 20))),
        );

        // Details for our own process, and refusal to end ourselves.
        let me = s.processes.iter().find(|p| p.pid == std::process::id()).unwrap();
        let d = e.process_details(me.pid).expect("details for own process");
        assert!(d.exe.is_some());
        assert!(matches!(e.end_process(me.pid, me.start_time), Err(KillError::Protected(_))));
        assert!(matches!(e.end_process(me.pid, me.start_time + 1), Err(KillError::Recycled)));
    }
}

/// Packet-capture and filter drivers (Npcap, WFP, QoS) show up as extra copies of
/// a real adapter named "<adapter>-<driver>-0000". They carry the same traffic.
fn is_filter_binding(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 5
        && b[b.len() - 5] == b'-'
        && b[b.len() - 4..].iter().all(u8::is_ascii_digit)
}

/// Hyper-V/WSL switches, VPN tunnels and loopback adapters.
fn is_virtual_adapter(name: &str) -> bool {
    let n = name.to_lowercase();
    ["vethernet", "virtual", "vpn", "tap", "tun", "wireguard", "loopback", "vmware", "virtualbox", "hyper-v", "bluetooth"]
        .iter()
        .any(|k| n.contains(k))
}

#[cfg(test)]
mod filter_tests {
    #[test]
    fn filter_bindings() {
        assert!(super::is_filter_binding("Ethernet-Npcap Packet Driver (NPCAP)-0000"));
        assert!(super::is_filter_binding("Wi-Fi-WFP Native MAC Layer LightWeight Filter-0001"));
        assert!(!super::is_filter_binding("Ethernet"));
        assert!(!super::is_filter_binding("vEthernet (WSL (Hyper-V firewall))"));
        assert!(!super::is_filter_binding("Ethernet 2"));
        assert!(super::is_virtual_adapter("vEthernet (WSL (Hyper-V firewall))"));
        assert!(!super::is_virtual_adapter("Ethernet"));
        assert!(!super::is_virtual_adapter("Wi-Fi"));
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::time::Instant;

    /// `cargo test --release sample_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sample_cost() {
        let mut e = Engine::new();
        let mut t = |label: &str, f: &mut dyn FnMut(&mut Engine)| {
            let n = 10;
            let s = Instant::now();
            for _ in 0..n {
                f(&mut e);
            }
            eprintln!("{label:28} {:>8.2} ms", s.elapsed().as_secs_f64() * 1000.0 / n as f64);
        };
        t("refresh_cpu_usage", &mut |e| e.sys.refresh_cpu_usage());
        t("refresh_memory", &mut |e| e.sys.refresh_memory());
        t("refresh_processes", &mut |e| {
            e.sys.refresh_processes(ProcessesToUpdate::All, true);
        });
        t("refresh_processes(cpu+mem+disk)", &mut |e| {
            e.sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory().with_disk_usage(),
            );
        });
        t("gpu sample", &mut |e| {
            e.gpu.as_mut().map(|g| g.sample());
        });
        t("cpu counters", &mut |e| {
            e.cpu_counters.as_ref().map(|c| c.sample());
        });
        t("disk counters", &mut |e| {
            e.disk_counters.as_ref().map(|c| c.sample());
        });
        t("networks new", &mut |_| {
            Networks::new_with_refreshed_list();
        });
        t("disks new", &mut |_| {
            Disks::new_with_refreshed_list();
        });
        t("app windows", &mut |_| {
            crate::win::proc::app_windows();
        });
        t("physical disks", &mut |e| {
            e.physical.sample();
        });
        t("full sample", &mut |e| {
            e.sample();
        });
        t("full sample + json", &mut |e| {
            let s = e.sample();
            serde_json::to_string(&s).unwrap();
        });
    }
}

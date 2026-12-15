//! Data shapes sent to the interface. Everything is serialized camelCase and
//! measured in raw units (bytes, bytes/second, percent 0–100); the interface
//! only formats.

use std::collections::HashMap;

use serde::Serialize;

pub use crate::win::disks::PhysicalDisk;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// Milliseconds since the Unix epoch when the sample was taken.
    pub timestamp: u64,
    pub cpu: CpuStats,
    pub memory: MemoryStats,
    pub disks: Vec<DiskStats>,
    pub disk_io: IoRate,
    /// Percent of time any physical disk was busy; `None` without counters.
    pub disk_active: Option<f32>,
    /// One entry per physical drive, with its own rates and active time.
    pub physical_disks: Vec<PhysicalDisk>,
    pub network: NetworkStats,
    pub gpu: Option<GpuStats>,
    pub processes: Vec<ProcessRow>,
    pub history: History,
    /// Extra rolling series keyed by id: "disk{n}.read|write|active",
    /// "net:{adapter}.rx|tx".
    pub series: HashMap<String, Vec<f64>>,
    pub foreground_pid: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuStats {
    pub usage: f32,
    pub per_core: Vec<f32>,
    /// MHz of the first logical core, as reported by Windows.
    pub frequency_mhz: u64,
    pub process_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStats {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskStats {
    pub name: String,
    pub mount_point: String,
    pub file_system: String,
    pub kind: String,
    pub total: u64,
    pub available: u64,
    pub removable: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IoRate {
    pub read_per_sec: u64,
    pub write_per_sec: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStats {
    pub rx_per_sec: u64,
    pub tx_per_sec: u64,
    pub interfaces: Vec<InterfaceStats>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceStats {
    pub name: String,
    pub rx_per_sec: u64,
    pub tx_per_sec: u64,
    pub total_rx: u64,
    pub total_tx: u64,
    pub mac: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuStats {
    pub name: String,
    /// Busiest engine's utilization, the same rule Task Manager uses.
    pub usage: f32,
    pub engines: Vec<GpuEngine>,
    pub dedicated_used: u64,
    pub dedicated_total: Option<u64>,
    pub shared_used: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuEngine {
    pub name: String,
    pub usage: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessRow {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
    pub disk_per_sec: u64,
    pub gpu: Option<f32>,
    pub status: String,
    /// Seconds since the epoch. Together with `pid` this identifies a process
    /// instance, so a recycled PID is never mistaken for the one the user saw.
    pub start_time: u64,
    pub protected: bool,
    pub exe: Option<String>,
    /// Has a visible top-level window ("Apps" group).
    pub window_title: Option<String>,
    pub session: Option<u32>,
    pub user: Option<String>,
    pub threads: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessDetails {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub parent_name: Option<String>,
    pub name: String,
    pub exe: Option<String>,
    pub cwd: Option<String>,
    pub command_line: Vec<String>,
    pub user: Option<String>,
    pub status: String,
    pub start_time: u64,
    pub run_time: u64,
    pub cpu: f32,
    pub memory: u64,
    pub virtual_memory: u64,
    pub disk_read_total: u64,
    pub disk_write_total: u64,
    pub children: usize,
    pub protected: bool,
    pub protected_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub host_name: String,
    pub os_name: String,
    pub os_version: String,
    pub kernel_version: String,
    pub cpu_brand: String,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub boot_time: u64,
}

/// Rolling series kept by the engine so a freshly opened view has a full chart.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub cpu: Vec<f32>,
    pub memory: Vec<f32>,
    pub disk_read: Vec<u64>,
    pub disk_write: Vec<u64>,
    pub net_rx: Vec<u64>,
    pub net_tx: Vec<u64>,
    pub gpu: Vec<f32>,
}

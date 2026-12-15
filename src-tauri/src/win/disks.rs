//! Per physical disk statistics straight from the disk driver
//! (IOCTL_DISK_PERFORMANCE), so they work even where the PhysicalDisk
//! performance counters are broken or disabled.

use std::collections::HashMap;
use std::mem::size_of;

use serde::Serialize;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetLogicalDrives, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR,
    DISK_GEOMETRY_EX, DISK_PERFORMANCE, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_PERFORMANCE,
    IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::IO::DeviceIoControl;

use super::{OwnedHandle, Wide};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalDisk {
    pub index: u32,
    pub model: String,
    pub kind: String,
    pub bus: String,
    pub size: u64,
    /// Drive letters on this disk, e.g. ["C:", "E:"].
    pub volumes: Vec<String>,
    pub read_per_sec: u64,
    pub write_per_sec: u64,
    /// Percent of the interval the disk was busy (Task Manager's "Active time").
    pub active: f32,
    pub avg_response_ms: f32,
}

#[derive(Clone, Copy, Default)]
struct Counters {
    read: i64,
    written: i64,
    idle: i64,
    query_time: i64,
    read_time: i64,
    write_time: i64,
    ops: u64,
}

struct DiskInfo {
    model: String,
    kind: String,
    bus: String,
    size: u64,
}

pub struct DiskMonitor {
    info: HashMap<u32, DiskInfo>,
    prev: HashMap<u32, Counters>,
    volumes: HashMap<u32, Vec<String>>,
    ticks: u32,
}

fn open(path: &str) -> Option<OwnedHandle> {
    let w = Wide::new(path);
    // Access 0: query-only, works without administrator rights.
    unsafe {
        CreateFileW(
            w.pcwstr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()
        .map(OwnedHandle)
    }
}

fn ioctl<T>(h: &OwnedHandle, code: u32, input: Option<&[u8]>, out: &mut [u8]) -> Option<u32> {
    let _ = std::marker::PhantomData::<T>;
    let mut returned = 0u32;
    unsafe {
        DeviceIoControl(
            h.0,
            code,
            input.map(|i| i.as_ptr() as *const _),
            input.map_or(0, |i| i.len() as u32),
            Some(out.as_mut_ptr() as *mut _),
            out.len() as u32,
            Some(&mut returned),
            None,
        )
        .ok()?;
    }
    Some(returned)
}

fn read_struct<T: Copy>(buf: &[u8]) -> T {
    assert!(buf.len() >= size_of::<T>());
    unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const T) }
}

fn cstr_at(buf: &[u8], offset: u32) -> String {
    let o = offset as usize;
    if o == 0 || o >= buf.len() {
        return String::new();
    }
    let end = buf[o..].iter().position(|&b| b == 0).map_or(buf.len(), |p| o + p);
    String::from_utf8_lossy(&buf[o..end]).trim().to_string()
}

fn bus_name(b: i32) -> &'static str {
    match b {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        15 => "File-backed",
        16 => "Storage Spaces",
        17 => "NVMe",
        _ => "Other",
    }
}

fn query_info(h: &OwnedHandle) -> DiskInfo {
    let mut model = String::new();
    let mut bus = String::from("Other");
    let mut q = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let q_bytes =
        unsafe { std::slice::from_raw_parts(&q as *const _ as *const u8, size_of::<STORAGE_PROPERTY_QUERY>()) }
            .to_vec();
    let mut buf = vec![0u8; 1024];
    if ioctl::<()>(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q_bytes), &mut buf).is_some() {
        let d: STORAGE_DEVICE_DESCRIPTOR = read_struct(&buf);
        let vendor = cstr_at(&buf, d.VendorIdOffset);
        let product = cstr_at(&buf, d.ProductIdOffset);
        model = if vendor.is_empty() || product.starts_with(&vendor) { product } else { format!("{vendor} {product}") };
        bus = bus_name(d.BusType.0).into();
    }
    q.PropertyId = StorageDeviceSeekPenaltyProperty;
    let q_bytes =
        unsafe { std::slice::from_raw_parts(&q as *const _ as *const u8, size_of::<STORAGE_PROPERTY_QUERY>()) }
            .to_vec();
    let mut sp = vec![0u8; size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()];
    let kind = match ioctl::<()>(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q_bytes), &mut sp) {
        Some(_) => {
            let d: DEVICE_SEEK_PENALTY_DESCRIPTOR = read_struct(&sp);
            if d.IncursSeekPenalty { "HDD" } else { "SSD" }
        }
        None => "Disk",
    };
    let kind = if bus == "NVMe" { "SSD (NVMe)".to_string() } else { kind.to_string() };
    let mut g = vec![0u8; 256];
    let size = ioctl::<()>(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut g)
        .map(|_| read_struct::<DISK_GEOMETRY_EX>(&g).DiskSize as u64)
        .unwrap_or(0);
    DiskInfo { model, kind, bus, size }
}

fn performance(h: &OwnedHandle) -> Option<Counters> {
    let mut buf = vec![0u8; size_of::<DISK_PERFORMANCE>()];
    ioctl::<()>(h, IOCTL_DISK_PERFORMANCE, None, &mut buf)?;
    let p: DISK_PERFORMANCE = read_struct(&buf);
    Some(Counters {
        read: p.BytesRead,
        written: p.BytesWritten,
        idle: p.IdleTime,
        query_time: p.QueryTime,
        read_time: p.ReadTime,
        write_time: p.WriteTime,
        ops: p.ReadCount as u64 + p.WriteCount as u64,
    })
}

/// Drive letter -> physical disk numbers it spans.
fn volume_map() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = format!("{}:", (b'A' + i as u8) as char);
        let Some(h) = open(&format!(r"\\.\{letter}")) else { continue };
        let mut buf = vec![0u8; 1024];
        if ioctl::<()>(&h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut buf).is_none() {
            continue;
        }
        let v: VOLUME_DISK_EXTENTS = read_struct(&buf);
        let first = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
        let ext_size = size_of::<windows::Win32::System::Ioctl::DISK_EXTENT>();
        for n in 0..v.NumberOfDiskExtents as usize {
            let off = first + n * ext_size;
            if off + ext_size > buf.len() {
                break;
            }
            let e: windows::Win32::System::Ioctl::DISK_EXTENT = read_struct(&buf[off..]);
            let list = map.entry(e.DiskNumber).or_default();
            if !list.contains(&letter) {
                list.push(letter.clone());
            }
        }
    }
    map
}

/// Per-interval rates from two cumulative samples.
fn rates(prev: &Counters, cur: &Counters) -> (u64, u64, f32, f32) {
    let dt = (cur.query_time - prev.query_time).max(1) as f64; // 100 ns units
    let secs = dt / 1e7;
    let read = ((cur.read - prev.read).max(0) as f64 / secs) as u64;
    let write = ((cur.written - prev.written).max(0) as f64 / secs) as u64;
    let idle = (cur.idle - prev.idle).max(0) as f64;
    let active = (100.0 * (1.0 - idle / dt)).clamp(0.0, 100.0) as f32;
    let ops = cur.ops.saturating_sub(prev.ops);
    let busy = ((cur.read_time - prev.read_time) + (cur.write_time - prev.write_time)).max(0) as f64;
    let resp = if ops > 0 { (busy / ops as f64 / 1e4) as f32 } else { 0.0 };
    (read, write, active, resp)
}

impl DiskMonitor {
    pub fn new() -> Self {
        Self { info: HashMap::new(), prev: HashMap::new(), volumes: HashMap::new(), ticks: 0 }
    }

    pub fn sample(&mut self) -> Vec<PhysicalDisk> {
        if self.ticks % 10 == 0 {
            self.volumes = volume_map();
        }
        self.ticks = self.ticks.wrapping_add(1);
        let mut out = Vec::new();
        let mut misses = 0;
        for index in 0..32u32 {
            let Some(h) = open(&format!(r"\\.\PhysicalDrive{index}")) else {
                misses += 1;
                if misses > 4 {
                    break;
                }
                continue;
            };
            let info = self.info.entry(index).or_insert_with(|| query_info(&h));
            let Some(cur) = performance(&h) else { continue };
            let (read, write, active, resp) = match self.prev.get(&index) {
                Some(p) => rates(p, &cur),
                None => (0, 0, 0.0, 0.0),
            };
            self.prev.insert(index, cur);
            let mut volumes = self.volumes.get(&index).cloned().unwrap_or_default();
            volumes.sort();
            out.push(PhysicalDisk {
                index,
                model: if info.model.is_empty() { format!("Disk {index}") } else { info.model.clone() },
                kind: info.kind.clone(),
                bus: info.bus.clone(),
                size: info.size,
                volumes,
                read_per_sec: read,
                write_per_sec: write,
                active,
                avg_response_ms: resp,
            });
        }
        out
    }
}

impl Default for DiskMonitor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_from_counters() {
        let a = Counters { query_time: 0, ..Default::default() };
        // One second later: 2 MB read, 1 MB written, idle for 0.25 s, 10 ops taking 50 ms.
        let b = Counters {
            query_time: 10_000_000,
            read: 2_000_000,
            written: 1_000_000,
            idle: 2_500_000,
            read_time: 300_000,
            write_time: 200_000,
            ops: 10,
        };
        let (r, w, active, resp) = rates(&a, &b);
        assert_eq!((r, w), (2_000_000, 1_000_000));
        assert!((active - 75.0).abs() < 0.01);
        assert!((resp - 5.0).abs() < 0.01);
    }
}

#[cfg(test)]
mod live {
    #[test]
    fn sees_physical_disks() {
        let mut m = super::DiskMonitor::new();
        m.sample();
        std::thread::sleep(std::time::Duration::from_millis(500));
        let d = m.sample();
        for x in &d {
            eprintln!("disk {} {} {} {} {}GB vols {:?} r {} w {} active {:.1}% resp {:.1}ms", x.index, x.model, x.kind, x.bus, x.size >> 30, x.volumes, x.read_per_sec, x.write_per_sec, x.active, x.avg_response_ms);
        }
        assert!(!d.is_empty());
    }
}

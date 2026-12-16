//! Per-app download/upload limits through WinDivert.
//!
//! While at least one limit is active, non-loopback TCP/UDP packets pass
//! through user mode. Each packet's local port is mapped to its owning
//! process (from the system TCP/UDP tables); packets of a limited app wait
//! in a per-app, per-direction queue and are released by a token bucket.
//! When the queue is full, new packets are dropped, which makes TCP slow
//! down to the limit. With no limits, the driver handle is closed and
//! traffic is untouched.
//!
//! WinDivert.dll is loaded at runtime from the bundled resources, so the
//! app builds without it and runs without it (the limiter then reports why).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- packets --

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Proto {
    Tcp,
    Udp,
}

/// (protocol, source port, destination port) of an IPv4/IPv6 packet.
pub fn parse_ports(pkt: &[u8]) -> Option<(Proto, u16, u16)> {
    let (proto, off) = match pkt.first()? >> 4 {
        4 => {
            let ihl = ((pkt[0] & 0x0f) as usize) * 4;
            (*pkt.get(9)?, ihl)
        }
        6 => {
            // Walk the common extension headers to the transport header.
            let mut next = *pkt.get(6)?;
            let mut off = 40;
            for _ in 0..8 {
                match next {
                    0 | 43 | 60 => {
                        next = *pkt.get(off)?;
                        off += (*pkt.get(off + 1)? as usize + 1) * 8;
                    }
                    44 => {
                        next = *pkt.get(off)?;
                        off += 8;
                    }
                    _ => break,
                }
            }
            (next, off)
        }
        _ => return None,
    };
    let proto = match proto {
        6 => Proto::Tcp,
        17 => Proto::Udp,
        _ => return None,
    };
    let sp = u16::from_be_bytes([*pkt.get(off)?, *pkt.get(off + 1)?]);
    let dp = u16::from_be_bytes([*pkt.get(off + 2)?, *pkt.get(off + 3)?]);
    Some((proto, sp, dp))
}

/// Token bucket in bytes.
#[derive(Debug, Clone)]
pub struct Bucket {
    pub rate: f64,
    tokens: f64,
    last: Instant,
}

impl Bucket {
    pub fn new(rate: f64, now: Instant) -> Self {
        Self { rate, tokens: Self::burst(rate), last: now }
    }
    /// Allow a short burst (~50 ms of traffic, at least one full packet).
    fn burst(rate: f64) -> f64 {
        (rate * 0.05).max(3000.0)
    }
    pub fn refill(&mut self, now: Instant) {
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.rate).min(Self::burst(self.rate));
    }
    pub fn try_take(&mut self, n: usize) -> bool {
        if self.tokens >= n as f64 {
            self.tokens -= n as f64;
            true
        } else {
            false
        }
    }
}

// -------------------------------------------------------------- WinDivert --

#[repr(C)]
#[derive(Clone, Copy)]
struct Address {
    timestamp: i64,
    bits: u32,
    reserved2: u32,
    data: [u8; 64],
}

impl Address {
    fn outbound(&self) -> bool {
        self.bits & (1 << 17) != 0
    }
}

type OpenFn = unsafe extern "C" fn(*const u8, i32, i16, u64) -> isize;
type RecvFn = unsafe extern "C" fn(isize, *mut u8, u32, *mut u32, *mut Address) -> i32;
type SendFn = unsafe extern "C" fn(isize, *const u8, u32, *mut u32, *const Address) -> i32;
type HandleFn = unsafe extern "C" fn(isize) -> i32;
type ShutdownFn = unsafe extern "C" fn(isize, i32) -> i32;

#[derive(Clone, Copy)]
struct Api {
    open: OpenFn,
    recv: RecvFn,
    send: SendFn,
    shutdown: ShutdownFn,
    close: HandleFn,
}

fn load_api(dll: &Path) -> Result<Api, String> {
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let w = crate::win::Wide::new(&dll.display().to_string());
    unsafe {
        let m = LoadLibraryW(w.pcwstr()).map_err(|_| format!("WinDivert.dll not found at {}", dll.display()))?;
        let f = |n: &[u8]| GetProcAddress(m, PCSTR(n.as_ptr())).ok_or("WinDivert.dll is incomplete.".to_string());
        Ok(Api {
            open: std::mem::transmute::<_, OpenFn>(f(b"WinDivertOpen\0")?),
            recv: std::mem::transmute::<_, RecvFn>(f(b"WinDivertRecv\0")?),
            send: std::mem::transmute::<_, SendFn>(f(b"WinDivertSend\0")?),
            shutdown: std::mem::transmute::<_, ShutdownFn>(f(b"WinDivertShutdown\0")?),
            close: std::mem::transmute::<_, HandleFn>(f(b"WinDivertClose\0")?),
        })
    }
}

// ------------------------------------------------------------ port owners --

/// (protocol, local port) -> owning PID, from the system socket tables.
fn port_owners() -> HashMap<(Proto, u16), u32> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let mut map = HashMap::new();
    // Row layouts (bytes): local port offset, pid offset, row size.
    let tables: [(Proto, u32, usize, usize, usize); 4] = [
        (Proto::Tcp, AF_INET.0 as u32, 8, 20, 24),
        (Proto::Tcp, AF_INET6.0 as u32, 20, 52, 56),
        (Proto::Udp, AF_INET.0 as u32, 4, 8, 12),
        (Proto::Udp, AF_INET6.0 as u32, 20, 24, 28),
    ];
    for (proto, af, port_off, pid_off, row) in tables {
        let mut size = 0u32;
        let get = |buf: Option<*mut core::ffi::c_void>, size: &mut u32| unsafe {
            match proto {
                Proto::Tcp => GetExtendedTcpTable(buf, size, false, af, TCP_TABLE_OWNER_PID_ALL, 0),
                Proto::Udp => GetExtendedUdpTable(buf, size, false, af, UDP_TABLE_OWNER_PID, 0),
            }
        };
        get(None, &mut size);
        let mut buf = vec![0u8; size as usize + 4096];
        size = buf.len() as u32;
        if get(Some(buf.as_mut_ptr() as *mut _), &mut size) != 0 {
            continue;
        }
        let n = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
        for i in 0..n {
            let base = 4 + i * row;
            if base + row > buf.len() {
                break;
            }
            let port = u16::from_be_bytes([buf[base + port_off], buf[base + port_off + 1]]);
            let pid = u32::from_le_bytes(buf[base + pid_off..base + pid_off + 4].try_into().unwrap());
            if pid != 0 {
                map.insert((proto, port), pid);
            }
        }
    }
    map
}

// ---------------------------------------------------------------- limiter --

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    /// Bytes per second; None = unlimited.
    pub down: Option<u64>,
    pub up: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitStatus {
    pub app: String,
    pub limit: Limit,
    /// Measured through the limiter, bytes per second.
    pub down_rate: u64,
    pub up_rate: u64,
    pub dropped: u64,
}

struct Queue {
    bucket: Bucket,
    packets: VecDeque<(Vec<u8>, Address)>,
    bytes: usize,
    passed: u64,
    dropped: u64,
}

impl Queue {
    fn new(rate: u64) -> Self {
        Self { bucket: Bucket::new(rate as f64, Instant::now()), packets: VecDeque::new(), bytes: 0, passed: 0, dropped: 0 }
    }
    /// Hold at most ~0.5 s of traffic (at least 64 KB).
    fn capacity(&self) -> usize {
        ((self.bucket.rate * 0.5) as usize).max(64 * 1024)
    }
}

#[derive(Default)]
struct Shared {
    /// app name (lower case) -> limit
    limits: HashMap<String, Limit>,
    /// pid -> app name (lower case), refreshed by the sampler
    names: HashMap<u32, String>,
    owners: HashMap<(Proto, u16), u32>,
    owners_at: Option<Instant>,
    /// (app, outbound) -> queue
    queues: HashMap<(String, bool), Queue>,
    rates: HashMap<String, (u64, u64)>,
}

pub struct NetLimiter {
    dll: PathBuf,
    shared: Arc<Mutex<Shared>>,
    running: Option<(isize, Arc<AtomicBool>, Vec<std::thread::JoinHandle<()>>)>,
    api: Option<Api>,
    last_rates: Instant,
    pub error: Option<String>,
}

fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl NetLimiter {
    pub fn new(dll: PathBuf) -> Self {
        Self { dll, shared: Arc::default(), running: None, api: None, last_rates: Instant::now(), error: None }
    }

    pub fn set_names(&self, names: HashMap<u32, String>) {
        lock(&self.shared).names = names;
    }

    pub fn set_limit(&mut self, app: &str, limit: Limit) -> Result<(), String> {
        let key = app.to_ascii_lowercase();
        {
            let mut s = lock(&self.shared);
            if limit.down.is_none() && limit.up.is_none() {
                s.limits.remove(&key);
            } else {
                s.limits.insert(key.clone(), limit);
            }
            // Rebuild this app's queues with the new rates (queued packets are released).
            for outbound in [false, true] {
                s.queues.remove(&(key.clone(), outbound));
                if let Some(rate) = if outbound { limit.up } else { limit.down } {
                    s.queues.insert((key.clone(), outbound), Queue::new(rate));
                }
            }
        }
        let any = !lock(&self.shared).limits.is_empty();
        if any && self.running.is_none() {
            self.start()?;
        } else if !any {
            self.stop();
        }
        Ok(())
    }

    pub fn limits(&mut self) -> Vec<LimitStatus> {
        let secs = self.last_rates.elapsed().as_secs_f64().max(0.2);
        self.last_rates = Instant::now();
        let mut s = lock(&self.shared);
        let mut out: Vec<LimitStatus> = s
            .limits
            .iter()
            .map(|(app, l)| {
                let q = |o: bool| s.queues.get(&(app.clone(), o));
                let rate = |o: bool| q(o).map_or(0, |q| q.passed);
                let dropped = q(false).map_or(0, |q| q.dropped) + q(true).map_or(0, |q| q.dropped);
                LimitStatus {
                    app: app.clone(),
                    limit: *l,
                    down_rate: (rate(false) as f64 / secs) as u64,
                    up_rate: (rate(true) as f64 / secs) as u64,
                    dropped,
                }
            })
            .collect();
        for q in s.queues.values_mut() {
            q.passed = 0;
        }
        s.rates.clear();
        out.sort_by(|a, b| a.app.cmp(&b.app));
        out
    }

    fn start(&mut self) -> Result<(), String> {
        let api = match self.api {
            Some(a) => a,
            None => {
                let a = load_api(&self.dll).inspect_err(|e| self.error = Some(e.clone()))?;
                self.api = Some(a);
                a
            }
        };
        let filter = b"!loopback and (tcp or udp)\0";
        let h = unsafe { (api.open)(filter.as_ptr(), 0, 0, 0) };
        if h == -1 {
            let e = std::io::Error::last_os_error();
            let msg = match e.raw_os_error() {
                Some(5) => "The network limiter needs administrator rights.".to_string(),
                Some(577) => "Windows blocked the WinDivert driver (signature check).".to_string(),
                _ => format!("Could not start the network limiter: {e}"),
            };
            self.error = Some(msg.clone());
            return Err(msg);
        }
        self.error = None;
        let stop = Arc::new(AtomicBool::new(false));
        lock(&self.shared).owners = port_owners();
        let recv = {
            let (shared, stop) = (self.shared.clone(), stop.clone());
            std::thread::Builder::new()
                .name("netlimit-recv".into())
                .spawn(move || recv_loop(api, h, shared, stop))
                .map_err(|e| e.to_string())?
        };
        let send = {
            let (shared, stop) = (self.shared.clone(), stop.clone());
            std::thread::Builder::new()
                .name("netlimit-send".into())
                .spawn(move || send_loop(api, h, shared, stop))
                .map_err(|e| e.to_string())?
        };
        self.running = Some((h, stop, vec![recv, send]));
        Ok(())
    }

    fn stop(&mut self) {
        if let (Some((h, stop, threads)), Some(api)) = (self.running.take(), self.api) {
            stop.store(true, Ordering::SeqCst);
            unsafe {
                (api.shutdown)(h, 3);
            }
            for t in threads {
                let _ = t.join();
            }
            // Release anything still queued before closing.
            let mut s = lock(&self.shared);
            for q in s.queues.values_mut() {
                for (pkt, addr) in q.packets.drain(..) {
                    let mut n = 0;
                    unsafe {
                        (api.send)(h, pkt.as_ptr(), pkt.len() as u32, &mut n, &addr);
                    }
                }
                q.bytes = 0;
            }
            unsafe {
                (api.close)(h);
            }
            // Unload the driver as well, so nothing of it stays in the kernel
            // while no limit is set: some anti-cheat software refuses to start
            // a game while a packet driver is loaded. Windows keeps it loaded
            // if another program still has it open.
            let _ = crate::win::services::request_stop("WinDivert");
        }
    }
}

impl Drop for NetLimiter {
    fn drop(&mut self) {
        self.stop();
    }
}

fn app_for(s: &mut Shared, proto: Proto, port: u16) -> Option<String> {
    let mut pid = s.owners.get(&(proto, port)).copied();
    if pid.is_none() && s.owners_at.map_or(true, |t| t.elapsed() > Duration::from_millis(250)) {
        s.owners = port_owners();
        s.owners_at = Some(Instant::now());
        pid = s.owners.get(&(proto, port)).copied();
    }
    let name = s.names.get(&pid?)?;
    s.limits.contains_key(name).then(|| name.clone())
}

fn recv_loop(api: Api, h: isize, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    let mut buf = vec![0u8; 65535];
    let mut last_refresh = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let mut len = 0u32;
        let mut addr = Address { timestamp: 0, bits: 0, reserved2: 0, data: [0; 64] };
        let ok = unsafe { (api.recv)(h, buf.as_mut_ptr(), buf.len() as u32, &mut len, &mut addr) };
        if ok == 0 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            continue;
        }
        let pkt = &buf[..len as usize];
        let outbound = addr.outbound();
        let mut s = lock(&shared);
        if last_refresh.elapsed() > Duration::from_secs(1) {
            s.owners = port_owners();
            last_refresh = Instant::now();
        }
        let app = parse_ports(pkt).and_then(|(proto, sp, dp)| app_for(&mut s, proto, if outbound { sp } else { dp }));
        let queued = match app.and_then(|a| s.queues.get_mut(&(a, outbound))) {
            Some(q) => {
                if q.bytes + pkt.len() > q.capacity() {
                    q.dropped += 1; // over the limit: drop, TCP backs off
                } else {
                    q.bytes += pkt.len();
                    q.packets.push_back((pkt.to_vec(), addr));
                }
                true
            }
            None => false,
        };
        drop(s);
        if !queued {
            let mut n = 0;
            unsafe {
                (api.send)(h, pkt.as_ptr(), len, &mut n, &addr);
            }
        }
    }
}

fn send_loop(api: Api, h: isize, shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let mut ready = Vec::new();
        {
            let mut s = lock(&shared);
            for q in s.queues.values_mut() {
                q.bucket.refill(now);
                while let Some((pkt, _)) = q.packets.front() {
                    if !q.bucket.try_take(pkt.len()) {
                        break;
                    }
                    let (pkt, addr) = q.packets.pop_front().unwrap();
                    q.bytes -= pkt.len();
                    q.passed += pkt.len() as u64;
                    ready.push((pkt, addr));
                }
            }
        }
        for (pkt, addr) in ready {
            let mut n = 0;
            unsafe {
                (api.send)(h, pkt.as_ptr(), pkt.len() as u32, &mut n, &addr);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_is_80_bytes() {
        assert_eq!(std::mem::size_of::<Address>(), 80);
    }

    #[test]
    fn parses_ipv4_and_ipv6_ports() {
        let mut v4 = vec![0u8; 28];
        v4[0] = 0x45;
        v4[9] = 17;
        v4[20..24].copy_from_slice(&[0x13, 0x88, 0x00, 0x35]); // 5000 -> 53
        assert_eq!(parse_ports(&v4), Some((Proto::Udp, 5000, 53)));
        let mut v6 = vec![0u8; 60];
        v6[0] = 0x60;
        v6[6] = 6;
        v6[40..44].copy_from_slice(&[0x01, 0xbb, 0xc3, 0x50]); // 443 -> 50000
        assert_eq!(parse_ports(&v6), Some((Proto::Tcp, 443, 50000)));
        v6[6] = 58; // ICMPv6
        assert_eq!(parse_ports(&v6), None);
        assert_eq!(parse_ports(&[]), None);
    }

    #[test]
    fn bucket_limits_rate() {
        let t0 = Instant::now();
        let mut b = Bucket::new(100_000.0, t0);
        assert!(b.try_take(5000)); // burst
        assert!(!b.try_take(1000));
        b.refill(t0 + Duration::from_millis(100)); // +10 KB, capped at 5 KB burst
        assert!(b.try_take(5000));
        assert!(!b.try_take(1));
    }

    #[test]
    fn socket_tables_include_listeners() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(port_owners().get(&(Proto::Tcp, port)), Some(&std::process::id()));
    }
}

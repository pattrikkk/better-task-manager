//! Frames per second and frame times per process, from Direct3D present events
//! (ETW: Microsoft-Windows-DXGI and -D3D9). Needs administrator rights.
//! Covers DirectX 9-12 games; Vulkan/OpenGL titles that present through
//! DXGI interop are counted too, pure Vulkan/OpenGL ones are not.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use ferrisetw::provider::Provider;
use ferrisetw::trace::{stop_trace_by_name, UserTrace};
use ferrisetw::{EventRecord, SchemaLocator};

const SESSION: &str = "TaskManagerFrameCounter";
const DXGI: &str = "CA11C036-0102-4A2D-A6AD-F03CFED5D3C9";
const D3D9: &str = "783ACA0A-790E-4D7F-8451-AA850511C6B9";
/// Present_Start event ids.
const DXGI_PRESENT_START: u16 = 42;
const D3D9_PRESENT_START: u16 = 1;

/// ETW timestamps are FILETIME: 100 ns units.
const TICKS_PER_MS: f64 = 10_000.0;
const SECOND: i64 = 10_000_000;
/// How much history each process keeps (for the 1% low).
const KEEP: i64 = 10 * SECOND;
/// A process that has not presented for this long has no frame rate any more.
/// (A real-time ETW session delivers events in batches up to about a second late.)
const STALE: i64 = 5 * SECOND / 2;
/// Frame times shown in the overlay's graph.
pub const GRAPH_FRAMES: usize = 240;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameStats {
    /// Frames in the last second of this process's presents.
    pub fps: f32,
    /// 1% low: the frame rate the slowest 1% of the last 10 s of frames run at.
    pub low1: Option<f32>,
    /// Average frame time over that last second, in ms.
    pub frame_ms: Option<f32>,
    /// The latest frame times in ms, oldest first (at most GRAPH_FRAMES).
    pub recent_ms: Vec<f32>,
}

#[derive(Default)]
struct History {
    /// (timestamp, ms since the previous present); the first present has no interval.
    frames: VecDeque<(i64, Option<f32>)>,
}

impl History {
    fn push(&mut self, ts: i64) {
        let ms = self.frames.back().map(|(prev, _)| ((ts - prev) as f64 / TICKS_PER_MS) as f32).filter(|m| *m > 0.0 && *m < 2000.0);
        self.frames.push_back((ts, ms));
        let cutoff = ts - KEEP;
        while self.frames.front().is_some_and(|(t, _)| *t < cutoff) {
            self.frames.pop_front();
        }
    }

    fn stats(&self) -> Option<FrameStats> {
        let &(last, _) = self.frames.back()?;
        let second: Vec<f32> = self.frames.iter().filter(|(t, _)| *t > last - SECOND).filter_map(|(_, m)| *m).collect();
        let fps = self.frames.iter().filter(|(t, _)| *t > last - SECOND).count() as f32;
        let frame_ms = (!second.is_empty()).then(|| second.iter().sum::<f32>() / second.len() as f32);
        let mut all: Vec<f32> = self.frames.iter().filter_map(|(_, m)| *m).collect();
        let recent_ms = all[all.len().saturating_sub(GRAPH_FRAMES)..].to_vec();
        let low1 = (all.len() >= 30).then(|| {
            all.sort_by(|a, b| b.total_cmp(a));
            // Mean of the slowest 1% of frames, as a frame rate.
            let n = (all.len() / 100).max(1);
            let slow = all[..n].iter().sum::<f32>() / n as f32;
            1000.0 / slow
        });
        Some(FrameStats { fps, low1, frame_ms, recent_ms })
    }
}

pub struct FrameCounter {
    _trace: UserTrace,
    history: Arc<Mutex<HashMap<u32, History>>>,
}

impl FrameCounter {
    pub fn start() -> Result<Self, String> {
        let _ = stop_trace_by_name(SESSION); // a session left over from a crash
        let history: Arc<Mutex<HashMap<u32, History>>> = Arc::default();
        let make = |guid: &str, id: u16| {
            let h = history.clone();
            Provider::by_guid(guid)
                .add_callback(move |r: &EventRecord, _: &SchemaLocator| {
                    if r.event_id() == id {
                        if let Ok(mut m) = h.lock() {
                            m.entry(r.process_id()).or_default().push(r.raw_timestamp());
                        }
                    }
                })
                .build()
        };
        let trace = UserTrace::new()
            .named(SESSION.to_string())
            .enable(make(DXGI, DXGI_PRESENT_START))
            .enable(make(D3D9, D3D9_PRESENT_START))
            .start_and_process()
            .map_err(|e| format!("Could not start the frame counter ({e:?}). It needs administrator rights."))?;
        Ok(Self { _trace: trace, history })
    }

    /// Frame statistics for every process that presented recently.
    pub fn stats(&self) -> HashMap<u32, FrameStats> {
        let now = filetime_now();
        let mut m = self.history.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|_, h| h.frames.back().is_some_and(|(t, _)| *t > now - KEEP));
        m.iter()
            .filter(|(_, h)| h.frames.back().is_some_and(|(t, _)| *t > now - STALE))
            .filter_map(|(pid, h)| Some((*pid, h.stats()?)))
            .collect()
    }
}

fn filetime_now() -> i64 {
    const UNIX_TO_FILETIME: i64 = 116_444_736_000_000_000;
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    d.as_nanos() as i64 / 100 + UNIX_TO_FILETIME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_stats_from_presents() {
        let mut h = History::default();
        // 2 s at 100 fps (10 ms), with one 50 ms hitch.
        let mut t = 0i64;
        for i in 0..200 {
            t += if i == 150 { 50 } else { 10 } * 10_000;
            h.push(t);
        }
        let s = h.stats().unwrap();
        assert!((s.fps - 97.0).abs() <= 4.0, "fps {}", s.fps);
        assert!(s.frame_ms.unwrap() > 9.9 && s.frame_ms.unwrap() < 11.0);
        // Slowest 1% of 199 intervals = the 50 ms hitch → 20 fps.
        assert!((s.low1.unwrap() - 20.0).abs() < 0.5, "low {:?}", s.low1);
        assert_eq!(s.recent_ms.len(), 199.min(GRAPH_FRAMES));
        assert_eq!(*s.recent_ms.last().unwrap(), 10.0);
    }
}

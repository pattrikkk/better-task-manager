//! Frames per second and frame times per process, from present events (ETW).
//! Needs administrator rights.
//!
//! DirectX 9-12 games are counted from their runtime's own events
//! (Microsoft-Windows-DXGI and -D3D9). Every other game (Vulkan, OpenGL) still
//! hands its frames to the Windows graphics kernel, so those are counted from
//! Microsoft-Windows-DxgKrnl's present events, as PresentMon does.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use ferrisetw::provider::Provider;
use ferrisetw::trace::{stop_trace_by_name, UserTrace};
use ferrisetw::{EventRecord, SchemaLocator};

const SESSION: &str = "TaskManagerFrameCounter";
const DXGI: &str = "CA11C036-0102-4A2D-A6AD-F03CFED5D3C9";
const D3D9: &str = "783ACA0A-790E-4D7F-8451-AA850511C6B9";
const DXGKRNL: &str = "802EC45A-1E99-4B83-9920-87C98277BA9D";
/// Present_Start event ids.
const DXGI_PRESENT_START: u16 = 42;
const D3D9_PRESENT_START: u16 = 1;
/// DxgKrnl's "Present" keyword.
const DXGKRNL_PRESENT_KEYWORD: u64 = 0x800_0000;
/// DxgKrnl events that each mark one frame on one present path, logged on the
/// game's own thread when it hands a frame over: Blit, PresentHistory_Start,
/// Present_Info, PresentHistoryDetailed_Start (ids from the provider's
/// manifest). A game uses one path at a time, and some paths fire two of these
/// per frame, so the busiest single event is the frame count.
///
/// Flip (168) and FlipMultiPlaneOverlay (252) are left out: they are also
/// logged as the display flips, once per refresh, under whichever process the
/// CPU happens to be running, usually the busy game, which made a 78 fps game
/// read as the monitor's 180 Hz.
const DXGKRNL_FRAME_EVENTS: [u16; 4] = [166, 171, 184, 215];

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

/// Where a process's frames were seen: its DirectX runtime, or one of the
/// kernel's present events.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Runtime,
    Kernel(u16),
}

type Histories = Arc<Mutex<HashMap<(u32, Source), History>>>;

pub struct FrameCounter {
    _trace: UserTrace,
    history: Histories,
}

/// Frames in the second before the newest one.
fn frames_last_second(h: &History) -> usize {
    let Some(&(last, _)) = h.frames.back() else { return 0 };
    h.frames.iter().filter(|(t, _)| *t > last - SECOND).count()
}

impl FrameCounter {
    pub fn start() -> Result<Self, String> {
        let _ = stop_trace_by_name(SESSION); // a session left over from a crash
        let history: Histories = Arc::default();
        let make = |guid: &str, id: u16| {
            let h = history.clone();
            Provider::by_guid(guid)
                .add_callback(move |r: &EventRecord, _: &SchemaLocator| {
                    if r.event_id() == id {
                        if let Ok(mut m) = h.lock() {
                            m.entry((r.process_id(), Source::Runtime)).or_default().push(r.raw_timestamp());
                        }
                    }
                })
                .build()
        };
        let kernel = {
            let h = history.clone();
            Provider::by_guid(DXGKRNL)
                .any(DXGKRNL_PRESENT_KEYWORD)
                .add_callback(move |r: &EventRecord, _: &SchemaLocator| {
                    let id = r.event_id();
                    if DXGKRNL_FRAME_EVENTS.contains(&id) {
                        if let Ok(mut m) = h.lock() {
                            m.entry((r.process_id(), Source::Kernel(id))).or_default().push(r.raw_timestamp());
                        }
                    }
                })
                .build()
        };
        let trace = UserTrace::new()
            .named(SESSION.to_string())
            .enable(make(DXGI, DXGI_PRESENT_START))
            .enable(make(D3D9, D3D9_PRESENT_START))
            .enable(kernel)
            .start_and_process()
            .map_err(|e| format!("Could not start the frame counter ({e:?}). It needs administrator rights."))?;
        Ok(Self { _trace: trace, history })
    }

    /// Frames in the last second from each source a process presented
    /// through, e.g. "dx 78, k184 78, k215 78" (for the diagnostic log).
    pub fn describe(&self, pid: u32) -> String {
        let m = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let mut parts: Vec<String> = m
            .iter()
            .filter(|((p, _), _)| *p == pid)
            .map(|((_, source), h)| match source {
                Source::Runtime => format!("dx {}", frames_last_second(h)),
                Source::Kernel(id) => format!("k{id} {}", frames_last_second(h)),
            })
            .collect();
        parts.sort();
        parts.join(", ")
    }

    /// Frame statistics for every process that presented recently.
    pub fn stats(&self) -> HashMap<u32, FrameStats> {
        let now = filetime_now();
        let mut m = self.history.lock().unwrap_or_else(|e| e.into_inner());
        m.retain(|_, h| h.frames.back().is_some_and(|(t, _)| *t > now - KEEP));
        pick_sources(&m, now).into_iter().filter_map(|(pid, h)| Some((pid, h.stats()?))).collect()
    }
}

/// One history per process: the DirectX runtime's when it presents (it is
/// exact), else the kernel event that saw the most frames in the last second.
fn pick_sources(m: &HashMap<(u32, Source), History>, now: i64) -> HashMap<u32, &History> {
    let mut best: HashMap<u32, (&History, bool, usize)> = HashMap::new();
    for ((pid, source), h) in m {
        if !h.frames.back().is_some_and(|(t, _)| *t > now - STALE) {
            continue;
        }
        let runtime = *source == Source::Runtime;
        let n = frames_last_second(h);
        let better = match best.get(pid) {
            None => true,
            Some(&(_, best_runtime, best_n)) => (runtime, n) > (best_runtime, best_n),
        };
        if better {
            best.insert(*pid, (h, runtime, n));
        }
    }
    best.into_iter().map(|(pid, (h, _, _))| (pid, h)).collect()
}

/// Processes that present frames but are never the game: the desktop
/// compositor redraws at the monitor's refresh rate whatever the game does.
const NOT_GAMES: [&str; 3] = ["dwm.exe", "csrss.exe", "explorer.exe"];

/// Which process the overlay measures. The game is the foreground window;
/// when focus moves away (a screenshot tool, Alt+Tab) the overlay stays on
/// the last game while it keeps presenting, and only then falls back to the
/// busiest presenter. Windows' compositor and Task Manager are never picked.
pub fn pick_game<'a>(
    stats: &HashMap<u32, FrameStats>,
    foreground: Option<u32>,
    last: Option<u32>,
    self_pid: u32,
    name: impl Fn(u32) -> Option<&'a str>,
) -> Option<u32> {
    let allowed = |pid: u32| pid != self_pid && !name(pid).is_some_and(|n| NOT_GAMES.iter().any(|x| n.eq_ignore_ascii_case(x)));
    let presenting = |pid: u32| allowed(pid) && stats.get(&pid).is_some_and(|f| f.fps >= 1.0);
    if let Some(fg) = foreground.filter(|&p| presenting(p)) {
        return Some(fg);
    }
    if let Some(l) = last.filter(|&p| presenting(p)) {
        return Some(l);
    }
    stats
        .iter()
        .filter(|(p, _)| presenting(**p))
        .max_by(|a, b| a.1.fps.total_cmp(&b.1.fps))
        .map(|(p, _)| *p)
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

    #[test]
    fn picks_the_game_not_the_compositor() {
        let at = |fps: f32| FrameStats { fps, ..Default::default() };
        let stats: HashMap<u32, FrameStats> = [(10, at(181.0)), (20, at(78.0)), (30, at(60.0)), (99, at(240.0))].into();
        let name = |pid: u32| match pid {
            10 => Some("dwm.exe"),
            20 => Some("game.exe"),
            30 => Some("browser.exe"),
            _ => Some("task-manager.exe"),
        };
        // The game in the foreground.
        assert_eq!(pick_game(&stats, Some(20), None, 99, name), Some(20));
        // Focus on a screenshot tool: stay on the last game, not DWM's 181.
        assert_eq!(pick_game(&stats, Some(555), Some(20), 99, name), Some(20));
        // No game known yet: busiest presenter, but never DWM or Task Manager.
        assert_eq!(pick_game(&stats, Some(555), None, 99, name), Some(20));
        // DWM in the foreground (desktop clicked) is skipped too.
        assert_eq!(pick_game(&stats, Some(10), Some(30), 99, name), Some(30));
        // Nothing but DWM presenting: no FPS rather than a wrong one.
        let only_dwm: HashMap<u32, FrameStats> = [(10, at(181.0))].into();
        assert_eq!(pick_game(&only_dwm, None, None, 99, name), None);
    }

    #[test]
    fn runtime_events_win_then_the_busiest_kernel_event() {
        let now = 100 * SECOND;
        let at = |fps: i64| {
            let mut h = History::default();
            for i in 0..fps {
                h.push(now - SECOND + i * SECOND / fps);
            }
            h
        };
        let mut m = HashMap::new();
        // A DirectX game: its runtime count wins even over a busier kernel event.
        m.insert((1, Source::Runtime), at(60));
        m.insert((1, Source::Kernel(184)), at(120));
        // A Vulkan game: only kernel events; the busiest one is its frame rate.
        m.insert((2, Source::Kernel(215)), at(144));
        m.insert((2, Source::Kernel(184)), at(30));
        let picked = pick_sources(&m, now);
        assert_eq!(frames_last_second(picked[&1]), 60);
        assert_eq!(frames_last_second(picked[&2]), 144);
    }
}

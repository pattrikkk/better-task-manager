//! Frames per second per process, counted from Direct3D present events
//! (ETW: Microsoft-Windows-DXGI and -D3D9). Needs administrator rights.
//! Covers DirectX 9-12 games; Vulkan/OpenGL titles that present through
//! DXGI interop are counted too, pure Vulkan/OpenGL ones are not.

use std::collections::HashMap;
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

pub struct FrameCounter {
    _trace: UserTrace,
    counts: Arc<Mutex<HashMap<u32, u32>>>,
    last: std::time::Instant,
}

impl FrameCounter {
    pub fn start() -> Result<Self, String> {
        let _ = stop_trace_by_name(SESSION); // a session left over from a crash
        let counts: Arc<Mutex<HashMap<u32, u32>>> = Arc::default();
        let make = |guid: &str, id: u16| {
            let c = counts.clone();
            Provider::by_guid(guid)
                .add_callback(move |r: &EventRecord, _: &SchemaLocator| {
                    if r.event_id() == id {
                        if let Ok(mut m) = c.lock() {
                            *m.entry(r.process_id()).or_default() += 1;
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
        Ok(Self { _trace: trace, counts, last: std::time::Instant::now() })
    }

    /// Frames per second for each process since the previous call.
    pub fn take(&mut self) -> HashMap<u32, f32> {
        let secs = self.last.elapsed().as_secs_f32().max(0.05);
        self.last = std::time::Instant::now();
        let drained = std::mem::take(&mut *self.counts.lock().unwrap_or_else(|e| e.into_inner()));
        drained.into_iter().map(|(pid, n)| (pid, n as f32 / secs)).collect()
    }
}

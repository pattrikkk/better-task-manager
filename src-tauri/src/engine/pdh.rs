//! Minimal Windows Performance Data Helper (pdh.dll) wrapper.
//!
//! Declared by hand rather than through a bindings crate so the signatures
//! never drift between crate versions. Counter paths use English names
//! (`PdhAddEnglishCounterW`), so they work on every Windows display language.

#![cfg(windows)]

type Handle = isize;

const ERROR_SUCCESS: u32 = 0;
const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
const PDH_CSTATUS_VALID_DATA: u32 = 0;
const PDH_CSTATUS_NEW_DATA: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct FmtCounterValue {
    status: u32,
    value: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FmtCounterValueItem {
    name: *const u16,
    value: FmtCounterValue,
}

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut Handle) -> u32;
    fn PdhAddEnglishCounterW(query: Handle, path: *const u16, user_data: usize, counter: *mut Handle) -> u32;
    fn PdhCollectQueryData(query: Handle) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: Handle,
        format: u32,
        buffer_size: *mut u32,
        item_count: *mut u32,
        items: *mut FmtCounterValueItem,
    ) -> u32;
    fn PdhCloseQuery(query: Handle) -> u32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// # Safety
/// `ptr` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

#[derive(Clone, Copy)]
pub struct Counter(Handle);

pub struct Query(Handle);

// PDH query handles may be used from any thread, one at a time; the engine
// owns its queries behind a mutex.
unsafe impl Send for Query {}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.0);
        }
    }
}

impl Query {
    pub fn open() -> Option<Self> {
        let mut h: Handle = 0;
        (unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut h) } == ERROR_SUCCESS).then(|| Self(h))
    }

    /// Add a counter by English path; wildcard instances (`(*)`) are expanded
    /// again on every collection, so new processes appear automatically.
    pub fn add(&self, path: &str) -> Option<Counter> {
        let w = wide(path);
        let mut c: Handle = 0;
        (unsafe { PdhAddEnglishCounterW(self.0, w.as_ptr(), 0, &mut c) } == ERROR_SUCCESS)
            .then_some(Counter(c))
    }

    pub fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.0) == ERROR_SUCCESS }
    }

    /// Every instance's current value. `None` until two collections have
    /// happened for rate counters, or when the counter is unavailable.
    pub fn read(&self, counter: Counter) -> Option<Vec<(String, f64)>> {
        unsafe {
            let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
            let mut size = 0u32;
            let mut count = 0u32;
            let status =
                PdhGetFormattedCounterArrayW(counter.0, fmt, &mut size, &mut count, std::ptr::null_mut());
            if status != PDH_MORE_DATA || size == 0 {
                return (status == ERROR_SUCCESS).then(Vec::new);
            }
            // u64 storage keeps the item array 8-byte aligned.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr() as *mut FmtCounterValueItem;
            if PdhGetFormattedCounterArrayW(counter.0, fmt, &mut size, &mut count, items) != ERROR_SUCCESS {
                return None;
            }
            let slice = std::slice::from_raw_parts(items, count as usize);
            Some(
                slice
                    .iter()
                    .filter(|i| matches!(i.value.status, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA))
                    .map(|i| (from_wide(i.name), i.value.value))
                    .collect(),
            )
        }
    }

    /// Sum of every instance (for a `_Total`-style single value).
    pub fn read_sum(&self, counter: Counter) -> Option<f64> {
        self.read(counter).map(|v| v.iter().map(|(_, x)| x).sum())
    }
}

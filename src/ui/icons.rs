//! Process icons: extracted on a worker thread (shell calls can be slow),
//! turned into images on the interface thread and cached by path.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc;

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::win::icons::{self, IconPixels};

enum Entry {
    Pending,
    Ready(Image),
    Missing,
}

/// Logical sizes the interface shows icons at (list rows, details panel).
pub const SMALL: f32 = 16.0;
pub const LARGE: f32 = 32.0;

thread_local! {
    static CACHE: RefCell<HashMap<(String, u32), Entry>> = RefCell::new(HashMap::new());
    static WORKER: RefCell<Option<mpsc::Sender<(String, u32)>>> = const { RefCell::new(None) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// The window's scale factor, so icons are extracted at their real pixel size.
pub fn set_scale(scale: f32) {
    if (SCALE.with(Cell::get) - scale).abs() > 0.01 {
        SCALE.with(|s| s.set(scale));
        CACHE.with(|c| c.borrow_mut().clear());
    }
}

/// Start the worker. `loaded` runs on the interface thread whenever new icons
/// arrive, so the lists can refresh.
pub fn init(loaded: impl Fn() + Clone + Send + 'static) {
    let (tx, rx) = mpsc::channel::<(String, u32)>();
    WORKER.with(|w| *w.borrow_mut() = Some(tx));
    std::thread::Builder::new()
        .name("icons".into())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                // Take everything queued, then hand the batch over at once.
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                let results: Vec<((String, u32), Option<IconPixels>)> =
                    batch.into_iter().map(|(p, size)| { let px = icons::icon_for(&p, size); ((p, size), px) }).collect();
                let loaded = loaded.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    CACHE.with(|c| {
                        let mut c = c.borrow_mut();
                        for ((path, size), px) in results {
                            let entry = match px {
                                Some(px) => Entry::Ready(to_image(&px)),
                                None => Entry::Missing,
                            };
                            c.insert((path.to_ascii_lowercase(), size), entry);
                        }
                    });
                    loaded();
                });
            }
        })
        .expect("icon thread");
}

fn to_image(px: &IconPixels) -> Image {
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px.rgba, px.width, px.height);
    Image::from_rgba8(buf)
}

/// The list-size icon for an executable path if it is ready; queues it otherwise.
pub fn get(path: Option<&str>) -> Option<Image> {
    get_sized(path, SMALL)
}

/// The details-panel icon.
pub fn get_large(path: Option<&str>) -> Option<Image> {
    get_sized(path, LARGE)
}

fn get_sized(path: Option<&str>, logical: f32) -> Option<Image> {
    let path = path?;
    let size = (logical * SCALE.with(Cell::get)).round() as u32;
    let key = (path.to_ascii_lowercase(), size);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        match c.get(&key) {
            Some(Entry::Ready(img)) => Some(img.clone()),
            Some(Entry::Pending) | Some(Entry::Missing) => None,
            None => {
                c.insert(key, Entry::Pending);
                WORKER.with(|w| {
                    if let Some(tx) = w.borrow().as_ref() {
                        let _ = tx.send((path.to_string(), size));
                    }
                });
                None
            }
        }
    })
}

/// Letter and tile color for a process without an icon (stable per name).
pub fn letter_tile(name: &str) -> (slint::SharedString, slint::Color) {
    let mut h: u32 = 0;
    for c in name.to_lowercase().chars() {
        h = h.wrapping_mul(31).wrapping_add(c as u32);
    }
    let letter = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    (letter.into(), hsl((h % 360) as f32, 0.40, 0.36))
}

fn hsl(h: f32, s: f32, l: f32) -> slint::Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    slint::Color::from_rgb_u8(to(r), to(g), to(b))
}

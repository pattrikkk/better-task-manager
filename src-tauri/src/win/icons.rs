//! Executable icons as PNG data URLs, cached by path.

use std::collections::HashMap;
use std::mem::size_of;

use base64::Engine as _;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

use super::Wide;

#[derive(Default)]
pub struct IconCache {
    cache: HashMap<String, Option<String>>,
}

impl IconCache {
    /// Data URL for each path; `None` where Windows has no icon for it.
    pub fn get(&mut self, paths: &[String]) -> HashMap<String, Option<String>> {
        unsafe {
            // Shell calls want COM initialised on the calling thread.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        paths
            .iter()
            .map(|p| {
                let v = self.cache.entry(p.to_ascii_lowercase()).or_insert_with(|| icon_data_url(p)).clone();
                (p.clone(), v)
            })
            .collect()
    }
}

/// Generic application icon (for processes without a readable image path).
pub fn default_icon() -> Option<String> {
    let w = Wide::new(".exe");
    let mut info = SHFILEINFOW::default();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let ok = SHGetFileInfoW(
            w.pcwstr(),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let png = hicon_to_png(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        png.map(to_data_url)
    }
}

fn icon_data_url(path: &str) -> Option<String> {
    let w = Wide::new(path);
    let mut info = SHFILEINFOW::default();
    unsafe {
        let ok = SHGetFileInfoW(
            w.pcwstr(),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let png = hicon_to_png(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        png.map(to_data_url)
    }
}

fn to_data_url(png: Vec<u8>) -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

/// # Safety
/// `icon` must be a valid icon handle.
unsafe fn hicon_to_png(icon: HICON) -> Option<Vec<u8>> {
    let mut ii = ICONINFO::default();
    GetIconInfo(icon, &mut ii).ok()?;
    let cleanup = |ii: &ICONINFO| {
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
        }
    };
    if ii.hbmColor.is_invalid() {
        cleanup(&ii);
        return None;
    }
    let mut bm = BITMAP::default();
    if GetObjectW(HGDIOBJ(ii.hbmColor.0), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
        cleanup(&ii);
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    let dc = CreateCompatibleDC(None);
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(dc, ii.hbmColor, 0, h as u32, Some(bgra.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
    // Old-style icons carry no alpha channel: take transparency from the mask.
    let has_alpha = bgra.chunks(4).any(|p| p[3] != 0);
    if lines != 0 && !has_alpha && !ii.hbmMask.is_invalid() {
        let mut mask = vec![0u8; (w * h * 4) as usize];
        let mut mbi = bi;
        if GetDIBits(dc, ii.hbmMask, 0, h as u32, Some(mask.as_mut_ptr() as *mut _), &mut mbi, DIB_RGB_COLORS) != 0 {
            for (px, m) in bgra.chunks_mut(4).zip(mask.chunks(4)) {
                px[3] = if m[0] == 0 { 255 } else { 0 };
            }
        } else {
            bgra.chunks_mut(4).for_each(|p| p[3] = 255);
        }
    }
    let _ = DeleteDC(dc);
    cleanup(&ii);
    if lines == 0 {
        return None;
    }
    for px in bgra.chunks_mut(4) {
        px.swap(0, 2); // BGRA -> RGBA
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(&bgra).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn extracts_own_icon_and_default() {
        let me = std::env::current_exe().unwrap().display().to_string();
        let explorer = r"C:\Windows\explorer.exe".to_string();
        let mut c = super::IconCache::default();
        let r = c.get(&[me, explorer.clone()]);
        let e = r[&explorer].as_ref().expect("explorer icon");
        assert!(e.starts_with("data:image/png;base64,") && e.len() > 500, "{}", e.len());
        assert!(super::default_icon().is_some());
    }
}

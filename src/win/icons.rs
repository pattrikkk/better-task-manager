//! Executable icons as RGBA pixels (32x32), for the process list.

use std::mem::size_of;

use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

use super::Wide;

/// Straight (not premultiplied) RGBA, row by row.
#[derive(Clone)]
pub struct IconPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The icon Explorer shows for this file; `None` where Windows has none.
pub fn icon_for(path: &str) -> Option<IconPixels> {
    shell_icon(path, false)
}

/// Generic application icon (for processes without a readable image path).
pub fn default_icon() -> Option<IconPixels> {
    shell_icon(".exe", true)
}

fn shell_icon(path: &str, generic: bool) -> Option<IconPixels> {
    let w = Wide::new(path);
    let mut info = SHFILEINFOW::default();
    unsafe {
        // Shell calls want COM initialised on the calling thread.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (attrs, extra) = if generic {
            (FILE_ATTRIBUTE_NORMAL, SHGFI_USEFILEATTRIBUTES)
        } else {
            (FILE_FLAGS_AND_ATTRIBUTES(0), Default::default())
        };
        let ok = SHGetFileInfoW(
            w.pcwstr(),
            attrs,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | extra,
        );
        if ok == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let px = hicon_to_rgba(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        px
    }
}

/// # Safety
/// `icon` must be a valid icon handle.
unsafe fn hicon_to_rgba(icon: HICON) -> Option<IconPixels> {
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
    Some(IconPixels { width: w as u32, height: h as u32, rgba: bgra })
}

#[cfg(test)]
mod tests {
    #[test]
    fn extracts_explorer_icon_and_default() {
        let e = super::icon_for(r"C:\Windows\explorer.exe").expect("explorer icon");
        assert_eq!(e.rgba.len(), (e.width * e.height * 4) as usize);
        assert!(e.width >= 16 && e.rgba.chunks(4).any(|p| p[3] > 0));
        assert!(super::default_icon().is_some());
    }
}

//! The user's Windows look: light or dark apps, and the accent color.
//! Read from the same registry values Settings > Personalization writes.

use serde::Serialize;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemTheme {
    pub dark: bool,
    /// The accent as Windows shows it on this background (lighter shade on dark,
    /// darker shade on light), as "#rrggbb".
    pub accent: String,
    /// The plain accent color the user picked.
    pub accent_base: String,
}

const DEFAULT_ACCENT: [u8; 3] = [0x00, 0x78, 0xd4];

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// AccentPalette holds 8 RGBA entries: Light3, Light2, Light1, Base, Dark1, Dark2, Dark3, spare.
fn palette_entry(palette: &[u8], index: usize) -> Option<[u8; 3]> {
    let e = palette.get(index * 4..index * 4 + 3)?;
    Some([e[0], e[1], e[2]])
}

/// DWM AccentColor is a DWORD laid out as 0xAABBGGRR.
fn from_abgr(v: u32) -> [u8; 3] {
    [(v & 0xff) as u8, (v >> 8 & 0xff) as u8, (v >> 16 & 0xff) as u8]
}

pub fn current() -> SystemTheme {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let dark = hkcu
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(true);
    let palette = hkcu
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent")
        .and_then(|k| k.get_raw_value("AccentPalette"))
        .map(|v| v.bytes)
        .unwrap_or_default();
    let base = palette_entry(&palette, 3).or_else(|| {
        hkcu.open_subkey(r"Software\Microsoft\Windows\DWM")
            .and_then(|k| k.get_value::<u32, _>("AccentColor"))
            .ok()
            .map(from_abgr)
    });
    let base = base.unwrap_or(DEFAULT_ACCENT);
    // Windows uses Light2 on dark surfaces and Dark1 on light ones.
    let shown = palette_entry(&palette, if dark { 1 } else { 4 }).unwrap_or(base);
    SystemTheme { dark, accent: hex(shown), accent_base: hex(base) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_registry_formats() {
        assert_eq!(from_abgr(0xffd47800), [0x00, 0x78, 0xd4]);
        let mut p = vec![0u8; 32];
        p[4..8].copy_from_slice(&[0x99, 0xeb, 0xff, 0]);
        assert_eq!(palette_entry(&p, 1), Some([0x99, 0xeb, 0xff]));
        assert_eq!(palette_entry(&p[..10], 3), None);
        assert_eq!(hex([0, 0x78, 0xd4]), "#0078d4");
    }

    #[test]
    fn reads_this_machine() {
        let t = current();
        assert!(t.accent.starts_with('#') && t.accent.len() == 7, "{t:?}");
    }
}

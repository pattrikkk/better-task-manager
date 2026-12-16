//! Interface language. Texts in the .slint files use @tr() and Slint's bundled
//! translations; texts built in Rust go through `tr` / `trf`, which read the
//! same .po files.

use std::collections::HashMap;
use std::sync::RwLock;

/// (code, name in that language). "" follows Windows.
pub const LANGUAGES: [(&str, &str); 2] = [("en", "English"), ("sk", "Slovenčina")];

const SK: &str = include_str!("../translations/sk/LC_MESSAGES/task-manager.po");

static TABLE: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// Windows' display language, if we have a translation for it; else English.
pub fn system_language() -> &'static str {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x3ff;
    match primary {
        0x1b => "sk",
        _ => "en",
    }
}

/// The language to use for a saved setting ("" = Windows' language).
pub fn resolve(setting: &str) -> &'static str {
    LANGUAGES.iter().find(|(c, _)| *c == setting).map(|(c, _)| *c).unwrap_or_else(system_language)
}

/// Switch both the Slint texts and the Rust texts.
pub fn set(lang: &str) {
    let table = match lang {
        "sk" => Some(parse_po(SK)),
        _ => None,
    };
    *TABLE.write().unwrap_or_else(|e| e.into_inner()) = table;
    let _ = slint::select_bundled_translation(if lang == "en" { "" } else { lang });
}

/// Unescape a .po string literal's contents.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// msgid -> msgstr for single-line entries (all of ours), skipping empty ones.
pub fn parse_po(po: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut id: Option<String> = None;
    for line in po.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("msgid \"") {
            id = rest.strip_suffix('"').map(unescape);
        } else if let Some(rest) = line.strip_prefix("msgstr \"") {
            if let (Some(i), Some(v)) = (id.take(), rest.strip_suffix('"').map(unescape)) {
                if !i.is_empty() && !v.is_empty() {
                    map.insert(i, v);
                }
            }
        }
    }
    map
}

/// The text in the current language (English when there is no translation).
pub fn tr(s: &str) -> String {
    TABLE.read().ok().and_then(|t| t.as_ref().and_then(|t| t.get(s).cloned())).unwrap_or_else(|| s.to_string())
}

/// Translate a template, then fill its `{}` in order.
pub fn trf(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let t = tr(template);
    let mut out = String::with_capacity(t.len() + 16);
    let mut args = args.iter();
    let mut rest = t.as_str();
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn po_parses_and_fills() {
        let m = parse_po("msgid \"\"\nmsgstr \"header\"\n\nmsgid \"{} running\"\nmsgstr \"{} spustených\"\n\nmsgid \"Say \\\"hi\\\"\"\nmsgstr \"Povedz \\\"ahoj\\\"\"\n");
        assert_eq!(m.get("{} running").map(String::as_str), Some("{} spustených"));
        assert_eq!(m.get("Say \"hi\"").map(String::as_str), Some("Povedz \"ahoj\""));
        assert!(!m.contains_key(""));
        assert_eq!(trf("{} of {}", &[&1, &"2"]), "1 of 2");
    }

    #[test]
    fn every_slovak_entry_keeps_its_placeholders() {
        for (id, s) in parse_po(SK) {
            assert_eq!(id.matches("{}").count(), s.matches("{}").count(), "{id}");
        }
    }
}

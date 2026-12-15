//! The app's words in other languages: `tr("Full screen")` gives them in the language picked (Look menu ›
//! Language), or as they are (English) when a table has no entry. The tables (i18n/*.rs) are keyed by the exact
//! English text. Firmware, sound and preset names, note names, port names and the spoken words stay as they are.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

mod de;
mod es;
mod fr;
mod it;
mod pt;

/// The languages, in their own names: (settings key, name). 0 is English.
pub const LANGS: [(&str, &str); 6] = [
    ("en", "English"),
    ("es", "Español"),
    ("pt", "Português"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
];

/// The language in use (an index into LANGS) and the one picked (AUTO: the computer's own).
static LANG: AtomicU8 = AtomicU8::new(0);
static CHOICE: AtomicU8 = AtomicU8::new(AUTO);
const AUTO: u8 = 255;

fn table(lang: u8) -> Option<&'static HashMap<&'static str, &'static str>> {
    static MAPS: [OnceLock<HashMap<&'static str, &'static str>>; 6] =
        [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let pairs: &'static [(&'static str, &'static str)] = match lang {
        1 => es::T,
        2 => pt::T,
        3 => fr::T,
        4 => de::T,
        5 => it::T,
        _ => return None,
    };
    Some(MAPS[lang as usize].get_or_init(|| pairs.iter().copied().collect()))
}

/// `s` in the language in use (as it is when there's no translation).
pub fn tr(s: &'static str) -> &'static str {
    match table(LANG.load(Ordering::Relaxed)) {
        Some(t) => t.get(s).copied().unwrap_or(s),
        None => s,
    }
}

/// Words made earlier (a step or an error kept as text): translated when they're one of the table's, else as they are.
pub fn tr_any(s: &str) -> String {
    match table(LANG.load(Ordering::Relaxed)) {
        Some(t) => t.get(s).map_or_else(|| s.to_string(), |t| t.to_string()),
        None => s.to_string(),
    }
}

/// A template with `{}` holes, translated, then filled in order: `trf("Keys: {}", &[&name])`.
pub fn trf(t: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    let t = tr(t);
    let mut out = String::with_capacity(t.len() + 16);
    let mut args = args.iter();
    let mut rest = t;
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

/// The setting: "auto" or a language's key.
pub fn choice() -> &'static str {
    match CHOICE.load(Ordering::Relaxed) {
        AUTO => "auto",
        i => LANGS[i as usize].0,
    }
}

/// The computer's own language (an index into LANGS): what "auto" picks.
pub fn system_lang() -> usize {
    system()
}

/// Picks the language: "auto" (the computer's own, English when it's none of these) or a key from LANGS.
pub fn set(choice: &str) {
    let i = LANGS.iter().position(|(k, _)| *k == choice);
    CHOICE.store(i.map_or(AUTO, |i| i as u8), Ordering::Relaxed);
    let lang = i.unwrap_or_else(system);
    LANG.store(lang as u8, Ordering::Relaxed);
}

/// The computer's language: LC_ALL, LC_MESSAGES or LANG ("es_CO.UTF-8"), else on a Mac its own setting
/// (AppleLanguages, then AppleLocale), looked up once. English when it's none of ours.
fn system() -> usize {
    static FOUND: OnceLock<usize> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let of = |s: &str| {
            let code = s.trim().trim_matches('"').to_lowercase();
            let code: String = code.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            LANGS.iter().position(|(k, _)| *k == code)
        };
        for var in ["FM1_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(v) = std::env::var(var) {
                if v.is_empty() || v == "C" || v.starts_with("C.") || v == "POSIX" {
                    continue;
                }
                return of(&v).unwrap_or(0);
            }
        }
        #[cfg(target_os = "macos")]
        for key in ["AppleLanguages", "AppleLocale"] {
            let Ok(out) = std::process::Command::new("defaults").args(["read", "-g", key]).output() else { continue };
            let text = String::from_utf8_lossy(&out.stdout);
            // AppleLanguages: ( "es-CO", "en-US" ), the first is the one in use; AppleLocale: es_CO
            let first = text.split(|c: char| c == '\n' || c == ',').map(|l| l.trim().trim_start_matches('(').trim()).find(|l| !l.is_empty() && *l != ")");
            if let Some(f) = first {
                return of(f).unwrap_or(0);
            }
        }
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_and_fills() {
        // (the language in use is left alone: other tests run at the same time, in English)
        assert_eq!(tr("no such words here"), "no such words here");
        assert_eq!(trf("Keys: {}", &[&"Keystation"]), "Keys: Keystation");
        assert!(table(1).unwrap().get("Full screen").is_some_and(|t| *t != "Full screen"));
    }

    #[test]
    fn knob_and_button_tips_in_every_language() {
        use crate::knobs::{BUTTONS, BUTTON_TIPS, KNOB_TIPS, NAMES};
        for (en, name) in KNOB_TIPS.iter().zip(NAMES).chain(BUTTON_TIPS.iter().zip(BUTTONS)) {
            assert!(en.starts_with(&format!("{name}: ")), "{en}");
            for lang in 1..LANGS.len() as u8 {
                let t = table(lang).unwrap().get(en).copied().unwrap_or_else(|| panic!("lang {lang}: no {en:?}"));
                assert!(t.starts_with(&format!("{name}")) && t != *en, "lang {lang}: {t:?}"); // the printed name first
            }
        }
    }

    #[test]
    fn tables_keep_their_holes() {
        for (i, t) in [es::T, pt::T, fr::T, de::T, it::T].iter().enumerate() {
            for (en, other) in t.iter() {
                assert_eq!(en.matches("{}").count(), other.matches("{}").count(), "lang {i}: {en:?} -> {other:?}");
                assert!(!other.is_empty(), "lang {i}: {en:?} is empty");
            }
        }
    }
}

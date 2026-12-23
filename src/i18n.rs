//! The app's words in other languages: `tr("Full screen")` gives them in the language picked (Look menu ›
//! Language), or as they are (English) when a table has no entry. The tables (i18n/*.rs) are keyed by the exact
//! English text. Firmware, sound and preset names, note names, port names and the spoken words stay as they are.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

mod es;
mod fr;

/// English, Spanish and French are in the app; the others are small files (lang/xx.json in the repo, English text →
/// translation) downloaded the first time one is picked, into the settings folder's lang/.
const BUILT_IN: [usize; 3] = [0, 1, 3];
const LANG_URL: &str = "https://raw.githubusercontent.com/pfkellogg/fm1-big-screen/master/lang";
static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
/// A download finished: (key, Ok or the error), for the app to say and keep.
pub static FETCHED: std::sync::Mutex<Option<(&'static str, Result<(), String>)>> = std::sync::Mutex::new(None);

/// A download is under way (the app keeps checking).
pub static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where downloaded languages go (the settings folder's lang/); set once at start.
pub fn set_dir(dir: std::path::PathBuf) {
    let _ = DIR.set(dir);
}

fn file(lang: usize) -> Option<std::path::PathBuf> {
    Some(DIR.get()?.join(format!("{}.json", LANGS.get(lang)?.0)))
}

/// In the app, or downloaded already.
pub fn have(lang: usize) -> bool {
    BUILT_IN.contains(&lang) || file(lang).is_some_and(|f| f.exists())
}

/// Downloads a language (a thread; FETCHED says how it went, and it's picked when it arrives).
pub fn fetch(key: &'static str) {
    FETCHING.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        let got = (|| -> Result<(), String> {
            let i = LANGS.iter().position(|(k, _)| *k == key).ok_or("no such language")?;
            let base = std::env::var("FM1_LANG_URL").unwrap_or_else(|_| LANG_URL.into());
            let body = ureq::get(&format!("{base}/{key}.json")).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
                .into_string().map_err(|e| e.to_string())?;
            let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
            if m.len() < 50 {
                return Err("the file is too short".into());
            }
            let f = file(i).ok_or("no settings folder")?;
            std::fs::create_dir_all(f.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::write(&f, body).map_err(|e| e.to_string())?;
            set(key);
            Ok(())
        })();
        *FETCHED.lock().unwrap() = Some((key, got));
        FETCHING.store(false, Ordering::Relaxed);
    });
}

/// A downloaded table, read once (its words kept for the app's life).
fn load(lang: usize) -> Option<HashMap<&'static str, &'static str>> {
    let text = std::fs::read_to_string(file(lang)?).ok()?;
    let m: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).ok()?;
    Some(m.into_iter().filter_map(|(k, v)| Some((&*Box::leak(k.into_boxed_str()), &*Box::leak(v.as_str()?.to_string().into_boxed_str())))).collect())
}

/// The languages, in their own names: (settings key, name). 0 is English.
pub const LANGS: [(&str, &str); 8] = [
    ("en", "English"),
    ("es", "Español"),
    ("pt", "Português"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ru", "Русский"),
];

/// The language in use (an index into LANGS) and the one picked (AUTO: the computer's own).
static LANG: AtomicU8 = AtomicU8::new(0);
static CHOICE: AtomicU8 = AtomicU8::new(AUTO);
const AUTO: u8 = 255;

fn table(lang: u8) -> Option<&'static HashMap<&'static str, &'static str>> {
    static MAPS: [OnceLock<HashMap<&'static str, &'static str>>; 8] = [const { OnceLock::new() }; 8];
    let slot = MAPS.get(lang as usize)?;
    if let Some(t) = slot.get() {
        return Some(t);
    }
    let t = match lang {
        0 => return None,
        1 => es::T.iter().copied().collect(),
        3 => fr::T.iter().copied().collect(),
        _ => load(lang as usize)?,   // (not downloaded yet: English, and asked again later)
    };
    Some(slot.get_or_init(|| t))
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

/// The language in use, as its key ("en", "ja"...).
pub fn current() -> &'static str {
    LANGS.get(LANG.load(Ordering::Relaxed) as usize).map_or("en", |l| l.0)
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
    LANG.store(if have(lang) { lang } else { 0 } as u8, Ordering::Relaxed);   // (not downloaded: English meanwhile)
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

    /// Every language: the built-in tables and the files in the repo's lang/ (the ones that get downloaded).
    fn all_tables() -> Vec<(&'static str, HashMap<String, String>)> {
        let mut all = vec![
            ("es", es::T.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()),
            ("fr", fr::T.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()),
        ];
        for (k, _) in LANGS.iter().enumerate().filter(|(i, _)| !BUILT_IN.contains(i)).map(|(_, l)| *l) {
            let text = std::fs::read_to_string(format!("{}/lang/{k}.json", env!("CARGO_MANIFEST_DIR"))).unwrap_or_else(|_| panic!("lang/{k}.json"));
            all.push((k, serde_json::from_str(&text).unwrap()));
        }
        all
    }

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
            for (lang, t) in all_tables() {
                let t = t.get(*en).cloned().unwrap_or_else(|| panic!("lang {lang}: no {en:?}"));
                assert!(t.starts_with(&format!("{name}")) && t != *en, "lang {lang}: {t:?}"); // the printed name first
            }
        }
    }

    #[test]
    fn tables_keep_their_holes() {
        for (i, t) in all_tables() {
            for (en, other) in t.iter() {
                assert_eq!(en.matches("{}").count(), other.matches("{}").count(), "lang {i}: {en:?} -> {other:?}");
                assert!(!other.is_empty(), "lang {i}: {en:?} is empty");
            }
        }
    }
}


#[cfg(test)]
mod fetch_test {
    use super::*;
    /// FM1_LANG_URL=http://127.0.0.1:8788/lang cargo test fetch_and_use -- --ignored
    #[test]
    #[ignore]
    fn fetch_and_use() {
        let dir = std::env::temp_dir().join(format!("fm1-lang-{}", std::process::id()));
        set_dir(dir.clone());
        assert!(!have(6));
        fetch("ja");
        for _ in 0..100 {
            if FETCHED.lock().unwrap().is_some() { break; }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let got = FETCHED.lock().unwrap().take();
        assert!(matches!(got, Some(("ja", Ok(())))), "{got:?}");
        assert!(have(6) && current() == "ja");
        println!("Full screen -> {}", tr("Full screen"));
        assert_ne!(tr("Full screen"), "Full screen");
        let _ = std::fs::remove_dir_all(dir);
    }
}

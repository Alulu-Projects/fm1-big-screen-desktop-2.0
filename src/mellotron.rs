//! A Mellotron built in (the "Mellotron" button), as in FM-1 Big Screen + Spyglass for Android 1.6.9: the FM-1's own
//! keys play tape strips out of this computer's own sound, never back over USB to the FM-1. Like the real one: one
//! recording per key over 35 keys, G2 (43) to F5 (77), each 8 seconds long, which simply runs out if held longer; no
//! velocity; a key let go stops its strip quickly. Notes outside the 35 keys are moved by octaves into them.
//! Flute, strings and choir are made from scratch by programs in the Android repo (tools/make_mellotron_*.py: no
//! recordings, so nothing anyone else owns), as FLAC in assets/mellotron, built into the app.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

const RATE: f64 = 44100.0;
const LOW: u8 = 43;
const HIGH: u8 = 77;
const VOICES: usize = 16;

/// The full version's built-in sounds, in the order the button steps through them (the lite version has none built
/// in; any sound can be downloaded from the list online, INDEX).
pub const BUILT_IN: [&str; 3] = ["flute", "strings", "choir"];

/// The list of sounds online (in the Android app's repo, shared by every version): each a zip of 35 strips on a
/// GitHub release. New sounds are added there, so the apps get them without an update.
pub const INDEX: &str = "https://raw.githubusercontent.com/pfkellogg/fm1-mirror-spyglass-android/main/sounds/sounds.json";

/// Windows and Linux: the strips built into the program.
#[cfg(all(not(target_os = "macos"), feature = "bundled-sounds"))]
static FILES: [(&str, [&[u8]; 35]); 3] = [
    ("flute", [
        include_bytes!("../assets/mellotron/flute/043.flac"),
        include_bytes!("../assets/mellotron/flute/044.flac"),
        include_bytes!("../assets/mellotron/flute/045.flac"),
        include_bytes!("../assets/mellotron/flute/046.flac"),
        include_bytes!("../assets/mellotron/flute/047.flac"),
        include_bytes!("../assets/mellotron/flute/048.flac"),
        include_bytes!("../assets/mellotron/flute/049.flac"),
        include_bytes!("../assets/mellotron/flute/050.flac"),
        include_bytes!("../assets/mellotron/flute/051.flac"),
        include_bytes!("../assets/mellotron/flute/052.flac"),
        include_bytes!("../assets/mellotron/flute/053.flac"),
        include_bytes!("../assets/mellotron/flute/054.flac"),
        include_bytes!("../assets/mellotron/flute/055.flac"),
        include_bytes!("../assets/mellotron/flute/056.flac"),
        include_bytes!("../assets/mellotron/flute/057.flac"),
        include_bytes!("../assets/mellotron/flute/058.flac"),
        include_bytes!("../assets/mellotron/flute/059.flac"),
        include_bytes!("../assets/mellotron/flute/060.flac"),
        include_bytes!("../assets/mellotron/flute/061.flac"),
        include_bytes!("../assets/mellotron/flute/062.flac"),
        include_bytes!("../assets/mellotron/flute/063.flac"),
        include_bytes!("../assets/mellotron/flute/064.flac"),
        include_bytes!("../assets/mellotron/flute/065.flac"),
        include_bytes!("../assets/mellotron/flute/066.flac"),
        include_bytes!("../assets/mellotron/flute/067.flac"),
        include_bytes!("../assets/mellotron/flute/068.flac"),
        include_bytes!("../assets/mellotron/flute/069.flac"),
        include_bytes!("../assets/mellotron/flute/070.flac"),
        include_bytes!("../assets/mellotron/flute/071.flac"),
        include_bytes!("../assets/mellotron/flute/072.flac"),
        include_bytes!("../assets/mellotron/flute/073.flac"),
        include_bytes!("../assets/mellotron/flute/074.flac"),
        include_bytes!("../assets/mellotron/flute/075.flac"),
        include_bytes!("../assets/mellotron/flute/076.flac"),
        include_bytes!("../assets/mellotron/flute/077.flac"),
    ]),
    ("strings", [
        include_bytes!("../assets/mellotron/strings/043.flac"),
        include_bytes!("../assets/mellotron/strings/044.flac"),
        include_bytes!("../assets/mellotron/strings/045.flac"),
        include_bytes!("../assets/mellotron/strings/046.flac"),
        include_bytes!("../assets/mellotron/strings/047.flac"),
        include_bytes!("../assets/mellotron/strings/048.flac"),
        include_bytes!("../assets/mellotron/strings/049.flac"),
        include_bytes!("../assets/mellotron/strings/050.flac"),
        include_bytes!("../assets/mellotron/strings/051.flac"),
        include_bytes!("../assets/mellotron/strings/052.flac"),
        include_bytes!("../assets/mellotron/strings/053.flac"),
        include_bytes!("../assets/mellotron/strings/054.flac"),
        include_bytes!("../assets/mellotron/strings/055.flac"),
        include_bytes!("../assets/mellotron/strings/056.flac"),
        include_bytes!("../assets/mellotron/strings/057.flac"),
        include_bytes!("../assets/mellotron/strings/058.flac"),
        include_bytes!("../assets/mellotron/strings/059.flac"),
        include_bytes!("../assets/mellotron/strings/060.flac"),
        include_bytes!("../assets/mellotron/strings/061.flac"),
        include_bytes!("../assets/mellotron/strings/062.flac"),
        include_bytes!("../assets/mellotron/strings/063.flac"),
        include_bytes!("../assets/mellotron/strings/064.flac"),
        include_bytes!("../assets/mellotron/strings/065.flac"),
        include_bytes!("../assets/mellotron/strings/066.flac"),
        include_bytes!("../assets/mellotron/strings/067.flac"),
        include_bytes!("../assets/mellotron/strings/068.flac"),
        include_bytes!("../assets/mellotron/strings/069.flac"),
        include_bytes!("../assets/mellotron/strings/070.flac"),
        include_bytes!("../assets/mellotron/strings/071.flac"),
        include_bytes!("../assets/mellotron/strings/072.flac"),
        include_bytes!("../assets/mellotron/strings/073.flac"),
        include_bytes!("../assets/mellotron/strings/074.flac"),
        include_bytes!("../assets/mellotron/strings/075.flac"),
        include_bytes!("../assets/mellotron/strings/076.flac"),
        include_bytes!("../assets/mellotron/strings/077.flac"),
    ]),
    ("choir", [
        include_bytes!("../assets/mellotron/choir/043.flac"),
        include_bytes!("../assets/mellotron/choir/044.flac"),
        include_bytes!("../assets/mellotron/choir/045.flac"),
        include_bytes!("../assets/mellotron/choir/046.flac"),
        include_bytes!("../assets/mellotron/choir/047.flac"),
        include_bytes!("../assets/mellotron/choir/048.flac"),
        include_bytes!("../assets/mellotron/choir/049.flac"),
        include_bytes!("../assets/mellotron/choir/050.flac"),
        include_bytes!("../assets/mellotron/choir/051.flac"),
        include_bytes!("../assets/mellotron/choir/052.flac"),
        include_bytes!("../assets/mellotron/choir/053.flac"),
        include_bytes!("../assets/mellotron/choir/054.flac"),
        include_bytes!("../assets/mellotron/choir/055.flac"),
        include_bytes!("../assets/mellotron/choir/056.flac"),
        include_bytes!("../assets/mellotron/choir/057.flac"),
        include_bytes!("../assets/mellotron/choir/058.flac"),
        include_bytes!("../assets/mellotron/choir/059.flac"),
        include_bytes!("../assets/mellotron/choir/060.flac"),
        include_bytes!("../assets/mellotron/choir/061.flac"),
        include_bytes!("../assets/mellotron/choir/062.flac"),
        include_bytes!("../assets/mellotron/choir/063.flac"),
        include_bytes!("../assets/mellotron/choir/064.flac"),
        include_bytes!("../assets/mellotron/choir/065.flac"),
        include_bytes!("../assets/mellotron/choir/066.flac"),
        include_bytes!("../assets/mellotron/choir/067.flac"),
        include_bytes!("../assets/mellotron/choir/068.flac"),
        include_bytes!("../assets/mellotron/choir/069.flac"),
        include_bytes!("../assets/mellotron/choir/070.flac"),
        include_bytes!("../assets/mellotron/choir/071.flac"),
        include_bytes!("../assets/mellotron/choir/072.flac"),
        include_bytes!("../assets/mellotron/choir/073.flac"),
        include_bytes!("../assets/mellotron/choir/074.flac"),
        include_bytes!("../assets/mellotron/choir/075.flac"),
        include_bytes!("../assets/mellotron/choir/076.flac"),
        include_bytes!("../assets/mellotron/choir/077.flac"),
    ]),
];

/// A built-in strip's FLAC (the full version): on a Mac from the app's Resources (make_app.sh copies them there once,
/// rather than into each of the program's two halves, Apple silicon and Intel), else from the program itself.
fn bundled_flac(sound: &str, key: u8) -> Option<std::borrow::Cow<'static, [u8]>> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().ok()?;
        let name = format!("mellotron/{sound}/{key:03}.flac");
        let res = exe.parent()?.parent()?.join("Resources").join(&name);
        if let Ok(b) = std::fs::read(res) {
            return Some(std::borrow::Cow::Owned(b));
        }
        #[cfg(feature = "bundled-sounds")]
        {
            let dev = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join(&name);   // (cargo run, tests)
            if let Ok(b) = std::fs::read(dev) {
                return Some(std::borrow::Cow::Owned(b));
            }
        }
        None
    }
    #[cfg(all(not(target_os = "macos"), feature = "bundled-sounds"))]
    {
        let files = FILES.iter().find(|(n, _)| *n == sound).map(|(_, f)| f)?;
        files.get((key - LOW) as usize).map(|b| std::borrow::Cow::Borrowed(*b))
    }
    #[cfg(all(not(target_os = "macos"), not(feature = "bundled-sounds")))]
    {
        let _ = (sound, key);
        None
    }
}

/// Where downloaded sounds are kept: next to the settings, one folder each.
pub(crate) fn sounds_dir() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join(crate::SETTINGS_DIR).join("sounds"))
}

fn flac(sound: &str, key: u8) -> Option<std::borrow::Cow<'static, [u8]>> {
    bundled_flac(sound, key).or_else(|| {
        std::fs::read(sounds_dir()?.join(sound).join(format!("{key:03}.flac"))).ok().map(std::borrow::Cow::Owned)
    })
}

/// Built into this version.
pub fn bundled(id: &str) -> bool {
    bundled_flac(id, LOW).is_some()
}

/// Downloaded to this computer.
pub fn downloaded(id: &str) -> bool {
    sounds_dir().is_some_and(|d| d.join(id).join("043.flac").is_file() && d.join(id).join("077.flac").is_file())
}

/// The sounds this computer has (built in or downloaded): the built-in order first, then the others by name.
pub fn installed() -> Vec<String> {
    let mut ids: Vec<String> = BUILT_IN.iter().filter(|s| bundled(s) || downloaded(s)).map(|s| s.to_string()).collect();
    if crate::rich::downloaded() {
        ids.push(crate::rich::ID.to_string());       // Rich: GeneralUser GS, the closest instrument to the FM-1's sound
    }
    ids.push(crate::bbd::ID.to_string());
    if crate::rich::downloaded() {
        ids.push(crate::orchestra::ID.to_string());  // Studio Orchestra: Rich's instruments, layered
        ids.push(crate::brass::ID.to_string());      // Studio Brass: Rich's brass with eight knobs
    }
    if crate::megafm::ENABLED {
        ids.push(crate::megafm::ID.to_string());    // MegaFM: built in too
    }            // BBD Resonator: built in (a synth, nothing to download)
    if crate::unleash::ENABLED && (crate::rich::downloaded() || crate::unleash::any()) {
        ids.push(crate::unleash::ID.to_string());    // Unleashed: hi-res versions of the FM-1's own sounds
    }
    let mut more: Vec<String> = sounds_dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .map(|r| r.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| !n.ends_with(".part") && n != crate::rich::ID && n != crate::unleash::ID && n != crate::bbd::ID && n != crate::megafm::ID && n != crate::orchestra::ID && n != crate::brass::ID && downloaded(n) && !ids.contains(n)).collect())
        .unwrap_or_default();
    more.sort();
    ids.extend(more);
    ids
}

/// Changes when a sound does (downloaded again): part of its cache key.
fn stamp(id: &str) -> String {
    if bundled(id) {
        return "app".into();
    }
    sounds_dir()
        .and_then(|d| std::fs::metadata(d.join(id).join("077.flac")).ok()?.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or("dl".into(), |t| format!("dl{}", t.as_secs()))
}

type Set = Arc<Vec<Option<Arc<Vec<i16>>>>>;

/// Sounds decoded before (a second or so each), kept for switching back instantly.
fn cache() -> &'static Mutex<HashMap<String, Set>> {
    static C: OnceLock<Mutex<HashMap<String, Set>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn decode(bytes: &[u8]) -> Option<Vec<i16>> {
    let mut r = claxon::FlacReader::new(std::io::Cursor::new(bytes)).ok()?;
    let ch = r.streaminfo().channels as usize;
    let bits = r.streaminfo().bits_per_sample;
    let shift = bits.saturating_sub(16);
    let samples: Vec<i32> = r.samples().filter_map(Result::ok).collect();
    Some(samples.chunks(ch.max(1)).map(|f| (f.iter().map(|&s| (s >> shift) as i64).sum::<i64>() / f.len() as i64) as i16).collect())
}

fn strips(sound: &str) -> Set {
    let key = format!("{sound}/{}", stamp(sound));
    if let Some(s) = cache().lock().unwrap().get(&key) {
        return s.clone();
    }
    let keys: Vec<u8> = (LOW..=HIGH).collect();
    let decoded: Vec<Option<Arc<Vec<i16>>>> = std::thread::scope(|sc| {
        let hs: Vec<_> = keys.chunks(9).map(|part| sc.spawn(move || part.iter().map(|&k| flac(sound, k).and_then(|b| decode(&b)).map(Arc::new)).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut all = vec![None; HIGH as usize + 1];
    for (i, s) in decoded.into_iter().enumerate() {
        all[LOW as usize + i] = s;
    }
    let set: Set = Arc::new(all);
    cache().lock().unwrap().insert(key, set.clone());
    set
}

// ---- the list of sounds online, and downloads

/// A sound on the list online.
#[derive(Clone)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub bytes: u64,
}

/// The list of sounds online (network: call it off the window's thread).
pub fn list() -> Result<Vec<Pack>, String> {
    let body = ureq::get(INDEX).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "the list of sounds can't be read".to_string())?;
    let ok = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    Ok(v["sounds"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|o| {
                    let id = o["id"].as_str()?.to_string();
                    ok(&id).then(|| Pack {
                        name: o["name"].as_str().unwrap_or(&id).to_string(),
                        url: o["url"].as_str().unwrap_or_default().to_string(),
                        sha256: o["sha256"].as_str().unwrap_or_default().to_string(),
                        bytes: o["bytes"].as_u64().unwrap_or(0),
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Downloads a sound, checks it, and puts it in place (network and disk: off the window's thread).
pub fn download(p: &Pack) -> Result<(), String> {
    use sha2::Digest;
    use std::io::Read;
    let mut zip = Vec::new();
    ureq::get(&p.url).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
        .into_reader().take(200 << 20).read_to_end(&mut zip).map_err(|e| e.to_string())?;
    if !p.sha256.is_empty() && !p.sha256.eq_ignore_ascii_case(&format!("{:x}", sha2::Sha256::digest(&zip))) {
        return Err("the download was damaged".into());
    }
    let n = install_zip(&p.id, zip, None)?;
    if n < 35 {
        return Err(crate::i18n::trf("the sound was incomplete ({} of 35 strips)", &[&n]));
    }
    Ok(())
}

/// A sound's zip into place: its 35 strips (043.flac .. 077.flac), from the zip's top or from the folder `folder`
/// inside it (the all-in-one download has a folder for each sound). Returns how many strips; under 35, nothing changes.
fn install_zip(id: &str, zip: Vec<u8>, folder: Option<&str>) -> Result<usize, String> {
    let dir = sounds_dir().ok_or("no folder for sounds")?;
    let part = dir.join(format!("{id}.part"));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    let mut a = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
    let mut n = 0;
    for i in 0..a.len() {
        let mut f = a.by_index(i).map_err(|e| e.to_string())?;
        let path = std::path::Path::new(f.name()).to_path_buf();
        if let Some(want) = folder {      // only that sound's folder
            let first = path.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
            if first != want {
                continue;
            }
        }
        // just the strips: no folders, no paths
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let strip = name.len() == 8 && name.ends_with(".flac") && name[..3].chars().all(|c| c.is_ascii_digit());
        if f.is_dir() || !strip {
            continue;
        }
        let mut out = std::fs::File::create(part.join(&name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
        n += 1;
    }
    if n < 35 {
        let _ = std::fs::remove_dir_all(&part);
        return Ok(n);
    }
    let dest = dir.join(id);
    // keep the note of the files already taken from the Downloads folder (import_downloads): or each would come again
    if let Ok(from) = std::fs::read(dest.join(".from")) {
        let _ = std::fs::write(part.join(".from"), from);
    }
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(n)
}

/// The Sound menu's families, in order (a sound not in them goes under "More").
pub const GROUPS: &[(&str, &[&str])] = &[
    ("Keys", &["piano", "vibraphone", "triangle", "tibetanbells", "trianglebells", "fmepiano", "fmtubular", "glassharmonica", "accordion"]),
    ("Strings and voices", &["strings", "crystalstrings", "violin", "choir", "glasschoir", "sitar"]),
    ("Brass", &["trumpet", "flugelhorn", "brass", "frenchhorn"]),
    ("Woodwinds", &["flute", "shakuhachi", "altosax", "clarinet", "oboe", "harmonica"]),
];

/// A sound's name as people read it: "shakuhachi" -> "Shakuhachi", "altosax" -> "Alto Sax".
pub fn pretty(id: &str) -> String {
    match id {
        "unleashed" => return "Unleashed".into(),
        "bbd" => return format!("BBD {}", crate::bbd::preset().name),
        "megafm" => return format!("MegaFM {}", crate::megafm::patch().name),
        "brass" => return "Studio Brass".into(),
        "orchestra" => return format!("Orchestra: {}", crate::orchestra::section().name),
        "piano" => return "AIK Grand Piano".into(),
        "altosax" => return "Alto Sax".into(),
        "frenchhorn" => return "French Horn".into(),
        "tibetanbells" => return "Tibetan Bells".into(),
        "trianglebells" => return "Triangle Bells (FM)".into(),
        "fmepiano" => return "FM Electric Piano".into(),
        "fmtubular" => return "FM Tubular Bells".into(),
        "glasschoir" => return "Glass Choir".into(),
        "crystalstrings" => return "Crystal Strings".into(),
        "glassharmonica" => return "Glass Harmonica".into(),
        "rich" => return "Rich".into(),
        _ => {}
    }
    let mut c = id.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default().replace(['-', '_'], " ")
}

/// Sounds downloaded with a web browser, found in this computer's Downloads folder and put in place by themselves:
/// a sound's own zip (mellotron-<id>.zip, mellotron-<id>-v2.zip …), the all-in-one download
/// (fm1-big-screen-sounds*.zip: a folder for each sound, and rich/GeneralUser-GS.sf2), or GeneralUser-GS.sf2 itself.
/// Each file is taken once (a note of it is kept beside the sound), and again only if it changes. Returns the sounds
/// added, by name.
pub fn import_downloads() -> Vec<String> {
    let (Some(dl), Some(dir)) = (dirs::download_dir(), sounds_dir()) else { return Vec::new() };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(rd) = std::fs::read_dir(&dl) else { return Vec::new() };
    let mut added = Vec::new();
    let ok_id = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()) else { continue };
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let stamp = format!("{name} {} {:?}", meta.len(), meta.modified().ok());
        let seen = |id: &str| std::fs::read_to_string(dir.join(id).join(".from")).is_ok_and(|s| s.lines().any(|l| l == stamp));
        let note = |id: &str| {
            let p = dir.join(id).join(".from");
            let mut s = std::fs::read_to_string(&p).unwrap_or_default();
            s.push_str(&stamp);
            s.push('\n');
            let _ = std::fs::write(p, s);
        };
        let lower = name.to_lowercase();
        if lower.starts_with("mellotron-") && lower.ends_with(".zip") {
            // mellotron-shakuhachi.zip, mellotron-flute-v7.zip, mellotron-flute (1).zip: the id is the first word
            let id: String = lower["mellotron-".len()..].chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect();
            if !ok_id(&id) || seen(&id) || meta.len() > (200 << 20) {
                continue;
            }
            if let Ok(zip) = std::fs::read(&path) {
                if matches!(install_zip(&id, zip, None), Ok(n) if n >= 35) {
                    note(&id);
                    added.push(pretty(&id));
                }
            }
        } else if lower.starts_with("fm1-big-screen-sounds") && lower.ends_with(".zip") && meta.len() < (600 << 20) {
            let Ok(zip) = std::fs::read(&path) else { continue };
            let folders: Vec<String> = match zip::ZipArchive::new(std::io::Cursor::new(&zip)) {
                Ok(mut a) => {
                    let mut f: Vec<String> = (0..a.len())
                        .filter_map(|i| a.by_index(i).ok().and_then(|z| z.name().split('/').next().map(|s| s.to_string())))
                        .collect();
                    f.sort();
                    f.dedup();
                    f
                }
                Err(_) => continue,
            };
            for id in folders {
                if id == crate::rich::ID {
                    if !crate::rich::downloaded() || !seen(&id) {
                        if crate::rich::install_from_zip(&zip).is_ok() {
                            note(&id);
                            added.push("Rich".into());
                        }
                    }
                } else if ok_id(&id) && !seen(&id) {
                    if matches!(install_zip(&id, zip.clone(), Some(&id)), Ok(n) if n >= 35) {
                        note(&id);
                        added.push(pretty(&id));
                    }
                }
            }
        } else if lower.starts_with("generaluser-gs") && lower.ends_with(".sf2") && !seen(crate::rich::ID) {
            if crate::rich::install_file(&path).is_ok() {
                note(crate::rich::ID);
                added.push("Rich".into());
            }
        }
    }
    added.dedup();
    added.sort();
    added.dedup();
    added
}

pub fn remove(id: &str) {
    if let Some(d) = sounds_dir() {
        let _ = std::fs::remove_dir_all(d.join(id));
    }
}

struct Voice {
    key: u8,
    data: Arc<Vec<i16>>,
    pos: f64,
    env: f32,
    released: bool,
    /// its layer's share when several sounds play together (1 / sqrt(layers))
    gain: f32,
    /// the AIK Grand Piano: tuned by the AIK Piano's flavor (cents now, and where it glides to)
    tuned: bool,
    cents: f64,
    target: f64,
}

/// One source's running status (each source has its own: bytes of two sources mixed would make up notes).
#[derive(Default)]
struct Parser {
    status: u8,
    d1: Option<u8>,
    sysex: bool,
}

struct Engine {
    /// the sounds playing, joined with commas ("brass,choir")
    sound: String,
    /// each strip sound's strips, as they finish loading
    layers: Vec<Set>,
    /// each layer's sound ("piano" is the AIK Grand Piano, tuned by the AIK Piano's flavor)
    layer_ids: Vec<String>,
    /// how many sounds play together (strip sounds and Rich): each layer's share is 1 / sqrt(this)
    count: usize,
    voices: Vec<Voice>,
    fm1: Parser,
    keys: Parser,
    /// Who played the last note ("FM-1", or the keyboard's name), for the spyglass.
    player: String,
    /// The last moment of what it played, for the spyglass's waveform.
    ring: crate::scope::Ring,
    /// Rich instead of strips: GeneralUser GS (rich.rs)
    rich: Option<crate::rich::Rich>,
    /// Unleashed: the library's hi-res versions of the FM-1's sounds (unleash.rs)
    unleashed: Option<crate::unleash::Player>,
    /// BBD Resonator (bbd.rs)
    bbd: Option<crate::bbd::Bbd>,
    /// MegaFM (megafm.rs)
    megafm: Option<crate::megafm::MegaFm>,
    /// Studio Orchestra (orchestra.rs)
    orchestra: Option<crate::orchestra::Orchestra>,
    /// Studio Brass (brass.rs)
    brass: Option<crate::brass::Brass>,
}

impl Engine {
    /// MIDI from the FM-1 (`keyboard` false) or from a keyboard plugged into the computer (true): each source keeps
    /// its own running status.
    fn parse_from(&mut self, keyboard: bool, m: &[u8]) {
        let mut p = std::mem::take(if keyboard { &mut self.keys } else { &mut self.fm1 });
        for &b in m {
            if b >= 0xf8 {
                continue;
            }
            if b == 0xf0 {
                p.sysex = true;
                p.status = 0;
                continue;
            }
            if b >= 0x80 {
                p.sysex = false;
                p.status = if b < 0xf0 { b } else { 0 };
                p.d1 = None;
                continue;
            }
            if p.sysex || p.status == 0 {
                continue;
            }
            let kind = p.status & 0xf0;
            if kind == 0xc0 || kind == 0xd0 {
                continue;
            }
            let Some(d1) = p.d1 else {
                p.d1 = Some(b);
                continue;
            };
            p.d1 = None;
            match kind {
                0x90 if b > 0 => self.note_on(d1, b),
                0x80 | 0x90 => self.note_off(d1),
                0xb0 if d1 == 120 || d1 == 123 => {
                    self.voices.iter_mut().for_each(|v| v.released = true);
                    if let Some(r) = &mut self.rich {
                        r.all_off();
                    }
                    if let Some(u) = &mut self.unleashed {
                        u.all_off();
                    }
                    if let Some(b) = &mut self.bbd {
                        b.all_off();
                    }
                    if let Some(m) = &mut self.megafm {
                        m.all_off();
                    }
                    if let Some(o) = &mut self.orchestra {
                        o.all_off();
                    }
                    if let Some(b) = &mut self.brass {
                        b.all_off();
                    }
                }
                _ => {}
            }
        }
        if keyboard { self.keys = p } else { self.fm1 = p }
    }

    fn parse(&mut self, m: &[u8]) {
        self.parse_from(false, m);
    }

    fn note_on(&mut self, note: u8, vel: u8) {
        if let Some(r) = &mut self.rich {
            r.note_on(note, vel);                    // Rich: every key as played, with its velocity
        }
        if let Some(u) = &mut self.unleashed {
            u.note_on(note, vel);
        }
        if let Some(b) = &mut self.bbd {
            b.note_on(note, vel);
        }
        if let Some(m) = &mut self.megafm {
            m.note_on(note, vel);
        }
        if let Some(o) = &mut self.orchestra {
            o.note_on(note, vel);
        }
        if let Some(b) = &mut self.brass {
            b.note_on(note, vel);
        }
        let key = fold(note);
        for v in self.voices.iter_mut().filter(|v| v.key == key) {
            v.released = true;                       // the same key again: its strip starts over
        }
        let gain = 1.0 / (self.count.max(1) as f32).sqrt();
        let datas: Vec<(Arc<Vec<i16>>, bool)> = self.layers.iter().enumerate()
            .filter_map(|(i, s)| s[key as usize].clone().map(|d| (d, self.layer_ids.get(i).is_some_and(|id| id == "piano")))).collect();
        let c = crate::lookout::cents(key);
        for (data, tuned) in datas {
            if self.voices.len() >= VOICES * self.layers.len().max(1) {
                self.voices.remove(0);
            }
            let c = if tuned { c } else { 0.0 };
            self.voices.push(Voice { key, data, pos: 0.0, env: 0.0, released: false, gain, tuned, cents: c, target: c });
        }
        self.retune(true);
    }

    /// Adaptive (the AIK Piano's flavor 3): the AIK Grand Piano's notes sounding, tuned pure from their chord's root;
    /// a new note starts there (`fresh`), held ones glide.
    fn retune(&mut self, fresh: bool) {
        if crate::lookout::TUNING.load(std::sync::atomic::Ordering::Relaxed) != 3 {
            return;
        }
        let keys: Vec<u8> = self.voices.iter().filter(|v| v.tuned && !v.released).map(|v| v.key).collect();
        let cents = crate::lookout::adaptive(&keys);
        let n = self.voices.len();
        for (v, c) in self.voices.iter_mut().filter(|v| v.tuned && !v.released).zip(cents) {
            v.target = c;
        }
        if fresh {
            if let Some(v) = self.voices.get_mut(n.wrapping_sub(1)).filter(|v| v.tuned) {
                v.cents = v.target;
            }
        }
    }

    fn note_off(&mut self, note: u8) {
        if let Some(r) = &mut self.rich {
            r.note_off(note);
        }
        if let Some(u) = &mut self.unleashed {
            u.note_off(note);
        }
        if let Some(b) = &mut self.bbd {
            b.note_off(note);
        }
        if let Some(m) = &mut self.megafm {
            m.note_off(note);
        }
        if let Some(o) = &mut self.orchestra {
            o.note_off(note);
        }
        if let Some(b) = &mut self.brass {
            b.note_off(note);
        }
        let key = fold(note);
        for v in self.voices.iter_mut().filter(|v| v.key == key) {
            v.released = true;
        }
        self.retune(false);
    }

    /// `out` mono at `rate`: the strips (44.1 kHz) stepped to it, a 4 ms start, 0.12 s fade when let go, headroom for
    /// chords and only squeezed near the top (Android 1.6.9's fixes).
    fn mix(&mut self, out: &mut [f32], rate: f32) {
        out.iter_mut().for_each(|s| *s = 0.0);
        let step = RATE / rate as f64;
        let attack = 1.0 / (0.004 * rate);
        let fade = 0.001f32.powf(1.0 / (0.12 * rate));
        let glide = 1.0 - (-(out.len() as f64) / (0.036 * rate as f64)).exp(); // about a tenth of a second
        self.voices.retain_mut(|v| {
            if v.cents != v.target {
                v.cents += (v.target - v.cents) * glide;
                if (v.target - v.cents).abs() < 0.05 {
                    v.cents = v.target;
                }
            }
            let step = if v.tuned { step * 2f64.powf(v.cents / 1200.0) } else { step };
            let d = &v.data[..];
            let last = d.len().saturating_sub(1);
            let (mut pos, mut env) = (v.pos, v.env);
            for o in out.iter_mut() {
                let p = pos as usize;
                if p >= last {
                    return false;
                }
                if v.released {
                    env *= fade;
                    if env < 0.0005 {
                        return false;
                    }
                } else if env < 1.0 {
                    env = (env + attack).min(1.0);
                }
                let f = (pos - p as f64) as f32;
                let a = d[p] as f32;
                *o += (a + (d[p + 1] as f32 - a) * f) * env * v.gain;
                pos += step;
            }
            v.pos = pos;
            v.env = env;
            true
        });
        out.iter_mut().for_each(|s| *s *= 0.3 / 32768.0);
        // Rich (GeneralUser GS) as one more layer, at its own level
        let knee = if self.layers.is_empty() { 0.8 } else { 0.6 };
        if let Some(r) = &mut self.rich {
            let mut tmp = vec![0.0f32; out.len()];
            r.render(&mut tmp);
            let g = 1.0 / (self.count.max(1) as f32).sqrt();
            out.iter_mut().zip(&tmp).for_each(|(o, t)| *o += t * g);
        }
        if let Some(u) = &mut self.unleashed {
            u.render(out, 1.0 / (self.count.max(1) as f32).sqrt());
        }
        if let Some(b) = &mut self.bbd {
            b.render(out, 1.0 / (self.count.max(1) as f32).sqrt());
        }
        if let Some(m) = &mut self.megafm {
            m.render(out, 1.0 / (self.count.max(1) as f32).sqrt());
        }
        if let Some(o) = &mut self.orchestra {
            o.render(out, 1.0 / (self.count.max(1) as f32).sqrt());
        }
        if let Some(b) = &mut self.brass {
            b.render(out, 1.0 / (self.count.max(1) as f32).sqrt());
        }
        // squeezed only near the top
        let mut loud = 0.0f32;
        for s in out.iter_mut() {
            let x = *s;
            let a = x.abs();
            *s = if a > knee { x.signum() * (knee + (1.0 - knee) * ((a - knee) / (1.0 - knee)).tanh()) } else { x };
            loud = loud.max(s.abs());
        }
        self.ring.take(out, rate, loud > 0.002);
    }
}

fn fold(mut n: u8) -> u8 {
    while n < LOW {
        n += 12;
    }
    while n > HIGH {
        n -= 12;
    }
    n
}

/// The Mellotron playing now (none: off).
pub struct Mellotron {
    engine: Arc<Mutex<Engine>>,
    _stream: cpal::Stream,
}

fn current() -> &'static Mutex<Option<Arc<Mutex<Engine>>>> {
    static C: OnceLock<Mutex<Option<Arc<Mutex<Engine>>>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// This computer's own sound: the default output, unless that's the FM-1 itself (then the first other one).
/// FM1_MELLOTRON_OUTPUT=name picks another output by (part of) its name, e.g. a loopback device for recording a
/// demo, without changing the computer's sound settings.
pub(crate) fn output() -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Ok(want) = std::env::var("FM1_MELLOTRON_OUTPUT") {
        let want = want.to_lowercase();
        if let Some(d) = host.output_devices().ok()?.find(|d| d.name().is_ok_and(|n| n.to_lowercase().contains(&want))) {
            return Some(d);
        }
    }
    let fm1 = |d: &cpal::Device| d.name().is_ok_and(|n| crate::scope::is_fm1(&n));
    match host.default_output_device() {
        Some(d) if !fm1(&d) => Some(d),
        _ => host.output_devices().ok()?.find(|d| !fm1(d)),
    }
}

impl Mellotron {
    /// Starts `sound`: one sound, or several joined with commas ("brass,choir", Rich among them) playing together.
    /// Their strips load on a thread of their own (from the cache when used before).
    pub fn start(sound: &str) -> Option<Mellotron> {
        let device = output()?;
        let config = device.default_output_config().ok()?;
        let (rate, channels) = (config.sample_rate().0 as f32, config.channels() as usize);
        let engine = Arc::new(Mutex::new(Engine { sound: sound.to_string(), layers: Vec::new(), layer_ids: Vec::new(), count: sound.split(',').filter(|n| !n.is_empty()).count(), voices: Vec::new(), fm1: Parser::default(), keys: Parser::default(), player: "FM-1".to_string(), ring: Default::default(), rich: None, unleashed: None, bbd: None, megafm: None, orchestra: None, brass: None }));
        let e = engine.clone();
        let names: Vec<String> = sound.split(',').filter(|n| !n.is_empty()).map(|n| n.to_string()).collect();
        std::thread::spawn(move || {
            for name in names {
                if name == crate::rich::ID {
                    let r = crate::rich::Rich::new(rate as u32);   // (the SoundFont read once: ~1 s the first time)
                    e.lock().unwrap().rich = r;
                } else if name == crate::unleash::ID {
                    e.lock().unwrap().unleashed = Some(crate::unleash::Player::new(rate));
                } else if name == crate::bbd::ID {
                    e.lock().unwrap().bbd = Some(crate::bbd::Bbd::new(rate));
                } else if name == crate::megafm::ID {
                    e.lock().unwrap().megafm = Some(crate::megafm::MegaFm::new(rate));
                } else if name == crate::orchestra::ID {
                    e.lock().unwrap().orchestra = crate::orchestra::Orchestra::new(rate as u32);
                } else if name == crate::brass::ID {
                    e.lock().unwrap().brass = crate::brass::Brass::new(rate as u32);
                } else {
                    let s = strips(&name);
                    let mut en = e.lock().unwrap();
                    en.layers.push(s);
                    en.layer_ids.push(name);
                }
            }
        });
        let e = engine.clone();
        let mut mono = Vec::new();
        let mut sweet = crate::sweeten::Sweeten::new(rate);
        // the mix, then Sweeten (stereo; straight through while it's off): left and right per frame
        let mut render = move |frames: usize| -> Vec<(f32, f32)> {
            mono.resize(frames, 0.0);
            if let Ok(mut en) = e.lock() {
                en.mix(&mut mono, rate);
            }
            mono.iter().map(|&x| sweet.run(x)).collect()
        };
        // a frame's channels: left, right, and any more the average (a mono output: the average)
        let put = move |f: &mut [f32], (l, r): (f32, f32)| match f.len() {
            1 => f[0] = (l + r) * 0.5,
            _ => f.iter_mut().enumerate().for_each(|(i, x)| *x = match i { 0 => l, 1 => r, _ => (l + r) * 0.5 }),
        };
        let err = |e| eprintln!("mellotron: {e}");
        let stream_config: cpal::StreamConfig = config.clone().into();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(&stream_config, move |d: &mut [f32], _: &_| {
                let m = render(d.len() / channels);
                for (f, s) in d.chunks_mut(channels).zip(m) { put(f, s); }
            }, err, None),
            cpal::SampleFormat::I16 => device.build_output_stream(&stream_config, move |d: &mut [i16], _: &_| {
                let m = render(d.len() / channels);
                let mut tmp = vec![0.0f32; channels];
                for (f, s) in d.chunks_mut(channels).zip(m) { put(&mut tmp, s); f.iter_mut().zip(&tmp).for_each(|(x, v)| *x = (v * 32767.0) as i16); }
            }, err, None),
            cpal::SampleFormat::I32 => device.build_output_stream(&stream_config, move |d: &mut [i32], _: &_| {
                let m = render(d.len() / channels);
                let mut tmp = vec![0.0f32; channels];
                for (f, s) in d.chunks_mut(channels).zip(m) { put(&mut tmp, s); f.iter_mut().zip(&tmp).for_each(|(x, v)| *x = (*v as f64 * 2147483647.0) as i32); }
            }, err, None),
            _ => return None,
        }
        .ok()?;
        stream.play().ok()?;
        *current().lock().unwrap() = Some(engine.clone());
        Some(Mellotron { engine, _stream: stream })
    }
}

impl Drop for Mellotron {
    fn drop(&mut self) {
        let mut c = current().lock().unwrap();
        if c.as_ref().is_some_and(|e| Arc::ptr_eq(e, &self.engine)) {
            *c = None;
        }
    }
}

/// The FM-1's MIDI (whole or partial messages; its screen's SysEx is skipped): played while the Mellotron is on.
pub fn feed(m: &[u8]) {
    let e = current().lock().unwrap().clone();
    if let Some(e) = e {
        let mut en = e.lock().unwrap();
        let before = en.voices.len();
        en.parse(m);
        if en.voices.len() > before && en.player != "FM-1" {
            en.player = "FM-1".to_string();
        }
    }
}

/// The Mellotron is on.
pub fn is_on() -> bool {
    current().lock().unwrap().is_some()
}

/// A keyboard's MIDI (the one FM-1 Big Screen passes on to the FM-1): it plays the Mellotron too.
pub fn feed_keys(name: &str, m: &[u8]) {
    let e = current().lock().unwrap().clone();
    if let Some(e) = e {
        let mut en = e.lock().unwrap();
        if m.iter().any(|&b| b & 0xf0 == 0x90) && en.player != name {
            en.player = name.to_string();
        }
        en.parse_from(true, m);
    }
}

/// For the spyglass: who plays what ("FM-1 → Mellotron flute", "Keystation 49 MK3 → Mellotron strings").
pub fn label() -> Option<String> {
    let e = current().lock().unwrap().clone()?;
    let en = e.lock().unwrap();
    let names: Vec<String> = en.sound.split(',').filter(|n| !n.is_empty()).map(|n| {
        if n == crate::rich::ID { format!("Rich {}", crate::rich::GM[crate::rich::program() as usize]) }
        else if n == crate::unleash::ID { format!("Unleashed {}", crate::rich::FM1_SOUND.lock().unwrap()) }
        else if n == "piano" { format!("{} \u{00B7} {}", pretty(n), crate::i18n::tr(crate::lookout::SHORT[crate::lookout::TUNING.load(std::sync::atomic::Ordering::Relaxed) as usize % crate::lookout::SHORT.len()])) }
        else { pretty(n) }
    }).collect();
    Some(names.join(" + "))   // (who plays it is the spyglass's first line: lookout::keyboard_line)
}

/// For the spyglass: the Mellotron's real sound while it plays.
pub fn wave(hz: Option<f64>) -> Option<Vec<f32>> {
    let e = current().lock().unwrap().clone()?;
    let en = e.lock().unwrap();
    if !en.ring.listening() {
        return None;
    }
    en.ring.wave(hz?)
}

#[cfg(all(test, feature = "bundled-sounds"))]
mod tests {
    use super::*;

    #[test]
    fn notes_fold_into_the_35_keys() {
        assert_eq!(fold(31), 43);
        assert_eq!(fold(60), 60);
        assert_eq!(fold(90), 78 - 12);
    }

    #[test]
    fn every_strip_decodes_to_8_seconds() {
        for s in BUILT_IN {
            let set = strips(s);
            for k in LOW..=HIGH {
                let n = set[k as usize].as_ref().map_or(0, |v| v.len());
                assert!(n > 44100 * 7, "{s} {k}: {n} samples");
            }
        }
    }

    #[test]
    fn bbd_plays_through_the_engine() {
        let _t = crate::bbd::tests::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut e = Engine { sound: "bbd".into(), layers: Vec::new(), layer_ids: Vec::new(), count: 1, voices: Vec::new(), fm1: Parser::default(), keys: Parser::default(), player: "FM-1".to_string(), ring: Default::default(), rich: None, unleashed: None, bbd: Some(crate::bbd::Bbd::new(48000.0)), megafm: None, orchestra: None, brass: None };
        e.parse(&[0x90, 60, 100]);                       // the FM-1's key
        let mut out = vec![0.0f32; 24000];
        e.mix(&mut out, 48000.0);
        assert!(out.iter().map(|x| x * x).sum::<f32>() > 1.0, "it sounds");
        e.parse(&[0x80, 60, 0]);
        e.parse_from(true, &[0x90, 67, 90]);             // a keyboard key plays it too
        let mut out = vec![0.0f32; 24000];
        e.mix(&mut out, 48000.0);
        assert!(out.iter().all(|x| x.is_finite()));
        assert!(installed().iter().any(|i| i == crate::bbd::ID), "in the Sound menu");
    }

    #[test]
    fn screen_sysex_between_notes_makes_no_notes() {
        let mut e = Engine { sound: "flute".into(), layers: vec![strips("flute")], layer_ids: vec!["flute".into()], count: 1, voices: Vec::new(), fm1: Parser::default(), keys: Parser::default(), player: "FM-1".to_string(), ring: Default::default(), rich: None, unleashed: None, bbd: None, megafm: None, orchestra: None, brass: None };
        // a note, then a screen message whose data looks like notes, then the note let go
        e.parse(&[0x90, 60, 100]);
        e.parse(&[0xf0, 0x7d, 0x46, 0x53, 0x01, 60, 0, 61, 100, 62]);
        e.parse(&[0x40, 0xf7]);
        assert_eq!(e.voices.len(), 1);
        assert!(!e.voices[0].released);
        e.parse(&[0x80, 60, 0]);
        assert!(e.voices[0].released);
    }

    #[test]
    fn a_keyboard_and_the_fm1_dont_mix_their_bytes() {
        let mut e = Engine { sound: "flute".into(), layers: vec![strips("flute")], layer_ids: vec!["flute".into()], count: 1, voices: Vec::new(), fm1: Parser::default(), keys: Parser::default(), player: "FM-1".to_string(), ring: Default::default(), rich: None, unleashed: None, bbd: None, megafm: None, orchestra: None, brass: None };
        e.parse_from(false, &[0xf0, 0x7d, 0x46]);     // the FM-1 is in the middle of a screen message
        e.parse_from(true, &[0x90, 64, 90]);         // a keyboard key
        e.parse_from(false, &[61, 100, 62, 0xf7]);   // the rest of the screen message: no notes
        assert_eq!(e.voices.len(), 1);
        assert_eq!(e.voices[0].key, 64);
    }

    #[test]
    fn a_chord_stays_clean() {
        let mut e = Engine { sound: "strings".into(), layers: vec![strips("strings")], layer_ids: vec!["strings".into()], count: 1, voices: Vec::new(), fm1: Parser::default(), keys: Parser::default(), player: "FM-1".to_string(), ring: Default::default(), rich: None, unleashed: None, bbd: None, megafm: None, orchestra: None, brass: None };
        e.parse(&[0x90, 48, 100, 0x90, 52, 100, 0x90, 55, 100, 0x90, 60, 100]);
        let mut out = vec![0.0f32; 48000];
        e.mix(&mut out, 48000.0);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05 && peak < 0.95, "peak {peak}");
    }
}

#[cfg(test)]
mod import_tests {
    /// Set FM1_IMPORT_TEST to a folder holding fm1-big-screen-sounds.zip and mellotron-flugelhorn.zip: they go into a
    /// throwaway home's Downloads, and import_downloads must put every sound in place once (and nothing the second time).
    #[test]
    fn finds_downloads() {
        let Ok(src) = std::env::var("FM1_IMPORT_TEST") else { return };
        let home = std::env::temp_dir().join(format!("fm1home{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("Downloads")).unwrap();
        for f in ["fm1-big-screen-sounds.zip", "mellotron-flugelhorn.zip"] {
            std::fs::copy(std::path::Path::new(&src).join(f), home.join("Downloads").join(f)).unwrap();
        }
        std::env::set_var("HOME", &home);
        let first = super::import_downloads();
        eprintln!("first: {first:?}");
        for id in ["flute", "strings", "choir", "shakuhachi", "flugelhorn"] {
            assert!(super::downloaded(id), "{id} not installed");
        }
        assert!(crate::rich::downloaded(), "rich not installed");
        let second = super::import_downloads();
        eprintln!("second: {second:?}");
        assert!(second.is_empty());
        eprintln!("installed: {:?}", super::installed());
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// A sound list's short name for a button ("violin" → "Violin", two layered → "Violin + Flute").
pub fn label_of(sound: &str) -> String {
    sound.split(',').filter(|n| !n.is_empty()).map(|n| if n == crate::rich::ID { "Rich".to_string() } else { pretty(n) }).collect::<Vec<_>>().join(" + ")
}

/// One sound playing on this computer: how much memory it holds and how it's made (for the bar's meter).
pub struct Usage {
    pub name: String,
    pub bytes: u64,
    pub how: &'static str,
    /// how it's made, in three or four words (on the bar)
    pub short: &'static str,
    pub sounding: usize,
}

/// The sounds playing now on this computer (empty: the FM-1 only).
pub fn usage() -> Vec<Usage> {
    let Some(e) = current().lock().unwrap().clone() else { return Vec::new() };
    let en = e.lock().unwrap();
    let sounding = en.voices.len();
    let mut out = Vec::new();
    for id in en.sound.split(',').filter(|n| !n.is_empty()) {
        if id == crate::brass::ID {
            out.push(Usage { name: label_of(id), bytes: 0, how: "Rich's hi-res brass, layered, with eight knobs", short: "brass", sounding });
            continue;
        }
        if id == crate::orchestra::ID {
            out.push(Usage { name: label_of(id), bytes: 0, how: "Rich's hi-res instruments, layered into orchestral sections in a big hall", short: "orchestra", sounding });
            continue;
        }
        if id == crate::megafm::ID {
            out.push(Usage { name: label_of(id), bytes: 0, how: "a synth: the Sega Genesis chip's four-operator FM", short: "FM synth", sounding });
            continue;
        }
        if id == crate::bbd::ID {
            out.push(Usage { name: label_of(id), bytes: 0, how: "a synth: six voices ringing bucket-brigade delay lines", short: "BBD synth", sounding });
            continue;
        }
        if id == crate::unleash::ID {
            out.push(Usage { name: label_of(id), bytes: 0, how: "hi-res versions of the FM-1's own sounds, made by Unleash", short: "Unleashed samples", sounding });
            continue;
        }
        if id == crate::rich::ID {
            out.push(Usage { name: label_of(id), bytes: crate::rich::bytes(), how: "a SoundFont: recordings of 128 instruments, played by a small synth", short: "SoundFont + synth", sounding });
            continue;
        }
        let bytes = en.layer_ids.iter().position(|l| l == id).and_then(|i| en.layers.get(i))
            .map(|set| set.iter().flatten().map(|d| d.len() as u64 * 2).sum()).unwrap_or(0);
        let (how, short) = if id == "piano" { ("35 recorded piano notes, tuned as you play", "recorded piano, tuned") }
            else if id.starts_with("fm") { ("FM synthesis, recorded ahead into 35 notes", "FM, recorded ahead") }
            else { ("35 recorded notes, one per key, played like tape", "recorded notes, like tape") };
        out.push(Usage { name: pretty(id), bytes, how, short, sounding });
    }
    out
}

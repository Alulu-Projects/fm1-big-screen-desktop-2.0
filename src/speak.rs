//! Speak the screen: for blind and low-vision players. The FM-1's screen comes over USB as a picture, which a
//! screen reader can't read, so the app reads it: the words on it are found (on a Mac with Apple's own text
//! recognition, Vision, on this computer, nothing sent anywhere), and what's new is said out loud: through
//! VoiceOver when it's running (its own voice and speed), else in the computer's own voice. Firmware that names
//! its sound (F0 7D FS 02) has the name said at once. Key V turns it on and off, R reads the whole screen again.
//!
//! Only what changes is said, and only once it holds still: a word has to be seen in two readings in a row, so a
//! clock or a meter that never stops isn't read over and over.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// How long the screen waits, still, before it's read; and how often at most while it keeps moving.
const QUIET: Duration = Duration::from_millis(350);
const AT_MOST: Duration = Duration::from_millis(1200);
/// A line off the screen this long is forgotten (said again if it comes back); shorter, it only blinked.
const FORGET: Duration = Duration::from_secs(4);
/// The sound's name, once said, isn't said again in the screen's lines for this long.
const NAMED_FOR: Duration = Duration::from_secs(4);

pub struct Speaker {
    pub on: bool,
    /// the lines read last time, top to bottom
    lines: Vec<String>,
    /// lines seen once (waiting for a second reading)
    seen: Vec<String>,
    /// what's been said, so it isn't said twice, and when it was last on the screen
    said: Vec<(String, Instant)>,
    /// when the sound's name was said; when the whole screen was
    named_at: Option<Instant>,
    full_at: Option<Instant>,
    /// each line said, and since when readings haven't found it on the screen
    missing: Vec<(String, Option<Instant>)>,
    sound: Option<String>,
    reading: bool,
    last_read: Option<Instant>,
    dirty: bool,
    tx: Sender<Vec<String>>,
    rx: Receiver<Vec<String>>,
    /// the whole screen asked for (R): said when the next reading comes back
    read_all: bool,
    /// when the screen was last painted, as last seen
    seen_paint: Option<Instant>,
    /// "getting ready" said (the Mac's first reading can take a minute while it prepares its text reader)
    told_wait: bool,
}

impl Default for Speaker {
    fn default() -> Self {
        let (tx, rx) = channel();
        Speaker { on: false, lines: vec![], seen: vec![], said: vec![], named_at: None, full_at: None, missing: vec![], sound: None, reading: false, last_read: None,
                  dirty: true, tx, rx, read_all: false, seen_paint: None, told_wait: false }
    }
}

impl Speaker {
    /// Turns it on or off, and says so.
    pub fn toggle(&mut self) {
        self.on = !self.on;
        self.said.clear();
        self.seen.clear();
        self.dirty = true;
        if self.on {
            self.read_all = true;
            say(crate::i18n::tr("Speak the screen on."));
        } else {
            say(crate::i18n::tr("Speak the screen off."));
        }
    }

    /// Reads the whole screen again (R).
    pub fn again(&mut self) {
        self.read_all = true;
        self.dirty = true;
        self.last_read = None;
    }

    /// The firmware named its sound: said at once.
    pub fn sound(&mut self, name: Option<&str>) {
        let name = name.map(str::to_string);
        if name == self.sound {
            return;
        }
        self.sound = name.clone();
        if self.on {
            if let Some(n) = name.filter(|n| !n.is_empty()) {
                // the whole screen about to be read, or just read, with it: said there
                if self.read_all || (self.full_at.is_some_and(|t| t.elapsed() < NAMED_FOR) && self.said.iter().any(|(l, _)| l.contains(&norm(&n)))) {
                    return;
                }
                say(&spoken(&n));
                self.named_at = Some(Instant::now());
            }
        }
    }



    /// Each frame: starts a reading when it's time, and says what's new. `last_paint`: when the screen last changed.
    /// `pixels`: RGB565, `size` × `size`. True while it's waiting on something (keep repainting).
    pub fn tick(&mut self, last_paint: Option<Instant>, pixels: &[u16], size: usize) -> bool {
        if !self.on {
            return false;
        }
        if last_paint != self.seen_paint {
            self.seen_paint = last_paint; // painted since the last look
            self.dirty = true;
        }
        while let Ok(lines) = self.rx.try_recv() {
            self.reading = false;
            self.heard(lines);
        }
        if self.reading && !self.told_wait && self.last_read.is_some_and(|t| t.elapsed() >= Duration::from_secs(4)) {
            self.told_wait = true; // once: the very first reading on this Mac is slow, later ones take a moment
            say(crate::i18n::tr("Getting ready to read the screen. The first time takes about a minute."));
        }
        if self.reading || !self.dirty || !can_read() {
            if !can_read() && self.read_all {
                self.read_all = false;
                let s = self.sound.clone().unwrap_or_default();
                say(&if s.is_empty() { if cfg!(target_os = "linux") { crate::i18n::tr("Reading the screen needs Tesseract: install tesseract-ocr.").into() } else { crate::i18n::tr("This computer can't read the screen.").into() } } else { spoken(&s) });
            }
            return self.reading;
        }
        if pixels.iter().all(|&p| p == 0) {
            return true; // no screen yet (or a black one): nothing to read
        }
        let now = Instant::now();
        let still = last_paint.is_none_or(|t| now.duration_since(t) >= QUIET);
        let due = self.last_read.is_none_or(|t| now.duration_since(t) >= AT_MOST);
        if !(still || (due && !self.read_all)) {   // the whole screen only once it's drawn and still
            return true;
        }
        self.dirty = false;
        self.reading = true;
        self.last_read = Some(now);
        if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
            eprintln!("speak: (reading; lit pixels {})", pixels.iter().filter(|&&p| p != 0).count());
        }
        let px = pixels.to_vec();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let got = read(&px, size);
            if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
                eprintln!("speak: (thread done: {got:?})");
            }
            let _ = tx.send(got.unwrap_or_default());
        });
        true
    }

    fn heard(&mut self, lines: Vec<String>) {
        if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
            eprintln!("speak: (read {lines:?})");
        }
        if self.read_all {
            self.read_all = false;
            let mut all: Vec<String> = Vec::new();
            if let Some(s) = self.sound.as_deref().filter(|s| !s.is_empty()) {
                if !lines.iter().any(|l| norm(l).contains(&norm(s))) {
                    all.push(spoken(s));
                }
            }
            all.extend(lines.iter().map(|l| spoken(l)));
            say(&if all.is_empty() { crate::i18n::tr("No words on the screen.").to_string() } else { all.join(". ") });
            let now = Instant::now();
            self.full_at = Some(now);
            self.said = lines.iter().map(|l| (norm(l), now)).collect();
            self.seen.clear();
            self.lines = lines;
            return;
        }
        // new lines, seen in two readings in a row, not said already
        let now = Instant::now();
        let mut new = Vec::new();
        for l in &lines {
            let n = norm(l);
            if self.said.iter().any(|(s, _)| *s == n) {
                continue;
            }
            if self.seen.contains(&n) {
                new.push(l.clone());
            }
        }
        self.seen = lines.iter().map(|l| norm(l)).filter(|n| !self.said.iter().any(|(s, _)| s == n)).collect();
        if !new.is_empty() {
            // of a line that changed, only its new words; and not the sound's name, just said
            let old: Vec<String> = self.said.iter().map(|(s, _)| s.clone()).collect();
            let named: Vec<String> = self.sound.as_deref().filter(|_| self.named_at.is_some_and(|t| now.duration_since(t) < NAMED_FOR))
                .map(|s| s.split_whitespace().map(str::to_lowercase).collect()).unwrap_or_default();
            let parts: Vec<String> = new.iter().filter_map(|l| {
                let words = changed_words(l, &old, &named);
                (!words.is_empty()).then(|| spoken(&words))
            }).collect();
            if !parts.is_empty() {
                say(&parts.join(". "));
            }
            self.said.extend(new.iter().map(|l| (norm(l), now)));
        }
        // a line gone from the screen a while may be said again when it comes back (not one that only blinked)
        // (the time a line is said is also when it was first missed: reset while it's on, so it measures time off it)
        let on: Vec<String> = lines.iter().map(|l| norm(l)).collect();
        for (s, missed) in self.missing.iter_mut() {
            if on.contains(s) {
                *missed = None;
            } else if missed.is_none() {
                *missed = Some(now);
            }
        }
        self.missing.retain(|(s, _)| self.said.iter().any(|(t, _)| t == s));
        for (s, _) in &self.said {
            if !self.missing.iter().any(|(t, _)| t == s) {
                self.missing.push((s.clone(), (!on.contains(s)).then_some(now)));
            }
        }
        let gone: Vec<String> = self.missing.iter().filter(|(_, m)| m.is_some_and(|m| now.duration_since(m) >= FORGET)).map(|(s, _)| s.clone()).collect();
        self.said.retain(|(s, _)| !gone.contains(s));
        if !self.seen.is_empty() {
            self.dirty = true; // read again soon, to confirm them
        }
        self.lines = lines;
    }
}

/// The words of a new line worth saying: if it shares words with a line said before (the same line, changed), only
/// the words that are new; and never the words of the sound's name, just said.
fn changed_words(line: &str, old: &[String], named: &[String]) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    // the words of every line said that shares a word with this one (it's one of them, changed or half drawn)
    let shared: Vec<&str> = old.iter().filter(|o| o.split_whitespace().any(|w| lower.iter().any(|l| l == w)))
        .flat_map(|o| o.split_whitespace()).collect();
    let changed = !shared.is_empty();
    words.iter().zip(&lower)
        .filter(|(_, w)| !(changed && shared.contains(&w.as_str())) && !named.contains(w))
        .map(|(w, _)| *w).collect::<Vec<_>>().join(" ")
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Screen words as words to say: abbreviations with no vowel spelled ("BPM" -> "B P M", "T1" -> "T 1"), "=" as
/// "equals", underscores as spaces. Words with a vowel ("SOLO", "ODE") are read as words.
fn spoken(s: &str) -> String {
    s.replace('=', " equals ").replace(['_', '|'], " ")
        .split_whitespace()
        .map(|w| {
            let letters: Vec<char> = w.chars().filter(|c| c.is_ascii_alphabetic()).collect();
            let vowel = letters.iter().any(|c| "AEIOUYaeiouy".contains(*c));
            if !letters.is_empty() && letters.len() <= 4 && !vowel && letters.iter().all(|c| c.is_ascii_uppercase()) {
                let mut out = String::new();
                for c in w.chars() {
                    if !out.is_empty() && (c.is_ascii_alphabetic() || out.ends_with(|p: char| p.is_ascii_alphabetic())) {
                        out.push(' ');
                    }
                    out.push(c);
                }
                out
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn can_read() -> bool {
    true
}
/// Linux: the screen is read with Tesseract (free) when it's installed (`sudo apt install tesseract-ocr`).
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn can_read() -> bool {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(|| std::process::Command::new("tesseract").arg("--version").output().is_ok_and(|o| o.status.success()))
}

/// The words on the screen, line by line from the top. (Mac: Vision.)
#[cfg(target_os = "macos")]
#[allow(unused_unsafe)] // some of Vision's calls are safe in objc2-vision, some not
fn read(px: &[u16], size: usize) -> Option<Vec<String>> {
    // the screen four times bigger (crisp pixels), as a BMP file Vision opens
    let path = std::env::temp_dir().join(format!("fm1-speak-{}.bmp", std::process::id()));
    std::fs::write(&path, bmp(px, size, 4)).ok()?;
    let got = read_image(&path);
    let _ = std::fs::remove_file(&path);
    got
}

/// The words in a picture file, line by line from the top (Vision).
#[cfg(target_os = "macos")]
#[allow(unused_unsafe)]
fn read_image(path: &std::path::Path) -> Option<Vec<String>> {
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};
    let mut found: Vec<(f64, f64, String)> = Vec::new();
    objc2::rc::autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
        let handler = unsafe { VNImageRequestHandler::initWithURL_options(VNImageRequestHandler::alloc(), &url, &NSDictionary::new()) };
        let req = unsafe { VNRecognizeTextRequest::new() };
        unsafe {
            req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            req.setUsesLanguageCorrection(false);
            req.setMinimumTextHeight(0.02);
            req.setRecognitionLanguages(&NSArray::from_retained_slice(&[NSString::from_str("en-US")]));
        }
        let as_req: Retained<VNRequest> = Retained::into_super(Retained::into_super(req.clone()));
        let reqs = NSArray::from_retained_slice(&[as_req]);
        unsafe { handler.performRequests_error(&reqs) }.ok()?;
        for obs in unsafe { req.results() }?.iter() {
            let Some(best) = unsafe { obs.topCandidates(1) }.firstObject() else { continue };
            if unsafe { best.confidence() } < 0.35 {
                continue;
            }
            let text = latin(&unsafe { best.string() }.to_string());
            let r = unsafe { obs.boundingBox() };
            found.push((1.0 - (r.origin.y + r.size.height), r.origin.x, text));
        }
        Some(())
    })?;
    Some(lines(found))
}

/// The words on the screen, line by line from the top. (Windows: its own text recognition, Windows.Media.Ocr.)
#[cfg(target_os = "windows")]
fn read(px: &[u16], size: usize) -> Option<Vec<String>> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    // this thread speaks to Windows Runtime objects
    let _ = unsafe { windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED) };
    let k = 4;
    let w = size * k;
    let mut bgra = Vec::with_capacity(w * w * 4);
    for y in 0..w {
        for x in 0..w {
            let [r, g, b] = crate::screen::rgb(px[(y / k) * size + x / k]);
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    let go = || -> windows::core::Result<Vec<(f64, f64, String)>> {
        let dw = DataWriter::new()?;
        dw.WriteBytes(&bgra)?;
        let buf = dw.DetachBuffer()?;
        let bmp = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buf, BitmapPixelFormat::Bgra8, w as i32, w as i32,
                                                                BitmapAlphaMode::Premultiplied)?;
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let res = engine.RecognizeAsync(&bmp)?.get()?;
        let mut found = Vec::new();
        for line in res.Lines()? {
            let text = latin(&line.Text()?.to_string());
            let first = line.Words()?.GetAt(0)?.BoundingRect()?;
            found.push((first.Y as f64 / w as f64, first.X as f64 / w as f64, text));
        }
        Ok(found)
    };
    go().ok().map(lines)
}

/// The words on the screen, line by line from the top. (Linux: Tesseract, when it's installed.)
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn read(px: &[u16], size: usize) -> Option<Vec<String>> {
    let path = std::env::temp_dir().join(format!("fm1-speak-{}.bmp", std::process::id()));
    std::fs::write(&path, bmp(px, size, 4)).ok()?;
    let out = std::process::Command::new("tesseract").arg(&path).arg("stdout").args(["--psm", "6", "-l", "eng"])
        .output();
    let _ = std::fs::remove_file(&path);
    let text = String::from_utf8_lossy(&out.ok()?.stdout).to_string();
    Some(text.lines().map(|l| latin(l.trim()))
        .filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() >= 2).collect())
}

/// Look-alike letters (Cyrillic, Greek) as the Latin ones the FM-1 shows: "ВРМ" -> "BPM".
fn latin(s: &str) -> String {
    s.chars().map(|c| match c {
        'А' | 'Α' => 'A', 'В' | 'Β' => 'B', 'С' => 'C', 'Е' | 'Ε' => 'E', 'Н' | 'Η' => 'H', 'І' | 'Ι' => 'I', 'К' | 'Κ' => 'K',
        'М' | 'Μ' => 'M', 'О' | 'Ο' => 'O', 'Р' | 'Ρ' => 'P', 'Т' | 'Τ' => 'T', 'Х' | 'Χ' => 'X', 'У' => 'Y', 'Ѕ' => 'S',
        'а' => 'a', 'е' => 'e', 'о' => 'o', 'р' => 'p', 'с' => 'c', 'х' => 'x', 'у' => 'y', 'И' => 'N', 'Л' => 'A', 'Э' => 'E',
        'Ø' => '0', 'Ł' => 'L', 'Ç' => 'C',
        c => c,
    }).collect()
}

/// Pieces of text (top, left, text: 0..1 from the top-left) into lines, top to bottom, left to right; marks and
/// single letters dropped (the FM-1's icons read as stray letters).
fn lines(mut found: Vec<(f64, f64, String)>) -> Vec<String> {
    found.retain(|(_, _, t)| t.chars().filter(|c| c.is_alphanumeric()).count() >= 2);
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rows: Vec<(f64, Vec<(f64, String)>)> = Vec::new();
    for (top, left, t) in found {
        match rows.last_mut() {
            Some((y, row)) if (top - *y).abs() < 0.03 => row.push((left, t)),
            _ => rows.push((top, vec![(left, t)])),
        }
    }
    rows.into_iter()
        .map(|(_, mut row)| {
            row.sort_by(|a, b| a.0.total_cmp(&b.0));
            row.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("  ")
        })
        .collect()
}

/// RGB565 pixels as a 24-bit BMP, each pixel `k` × `k`.
fn bmp(px: &[u16], size: usize, k: usize) -> Vec<u8> {
    let w = size * k;
    let row = (w * 3 + 3) & !3;
    let data = row * w;
    let mut b = Vec::with_capacity(54 + data);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&((54 + data) as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(-(w as i32)).to_le_bytes()); // top-down
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&(data as u32).to_le_bytes());
    b.extend_from_slice(&[0; 16]);
    for y in 0..w {
        let start = b.len();
        for x in 0..w {
            let [r, g, bl] = crate::screen::rgb(px[(y / k) * size + x / k]);
            b.extend_from_slice(&[bl, g, r]);
        }
        b.resize(start + row, 0);
    }
    b
}

/// Says a line: through VoiceOver when it's on (an announcement, in its own voice), else the computer's voice.
pub fn say(text: &str) {
    if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
        eprintln!("speak: {text}");
    }
    if std::env::var("FM1_SPEAK_MUTE").is_ok_and(|v| v == "1") {
        return; // testing: the log only
    }
    if cfg!(test) {
        return; // the tests never speak out loud (a_line_is_said_once_it_holds_still said "piano" each run)
    }
    #[cfg(target_os = "macos")]
    if voiceover_announce(text) {
        if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
            eprintln!("speak: (VoiceOver)");
        }
        return;
    }
    #[cfg(not(target_os = "macos"))]
    if screen_reader_on() {
        // Narrator, NVDA, JAWS (Windows) or Orca (Linux): the app's live region (see `live_region`) says it
        let mut l = LIVE.lock().unwrap();
        l.0 += 1;
        l.1 = text.to_string();
        if std::env::var("FM1_SPEAK_LOG").is_ok_and(|v| v == "1") {
            eprintln!("speak: (screen reader)");
        }
        return;
    }
    crate::shuttle::say(text);
}

/// What the screen reader is to say next, and how many times something has been given it.
static LIVE: std::sync::Mutex<(u64, String)> = std::sync::Mutex::new((0, String::new()));

/// Each frame: an invisible "live region" in the app's accessibility tree holding the last thing said, so that the
/// screen reader running (Narrator, NVDA, JAWS, Orca) reads it out in its own voice, as soon as it changes.
pub fn live_region(ctx: &eframe::egui::Context) {
    let (n, text) = LIVE.lock().unwrap().clone();
    if n == 0 {
        return;
    }
    // the same words said twice still have to change: a space after every other one
    let value = if n % 2 == 0 { format!("{text} ") } else { text };
    ctx.accesskit_node_builder(eframe::egui::Id::new("fm1-speak-live"), |node| {
        node.set_role(eframe::egui::accesskit::Role::Status);
        node.set_live(eframe::egui::accesskit::Live::Assertive);
        node.set_label(value.clone());
        node.set_value(value);
    });
}

/// Is a screen reader running? Windows: the system's screen reader flag (Narrator, NVDA and JAWS set it).
#[cfg(target_os = "windows")]
fn screen_reader_on() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut on: i32 = 0;
    unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some(&mut on as *mut i32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }
        .is_ok() && on != 0
}
/// Linux: Orca running.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn screen_reader_on() -> bool {
    std::process::Command::new("pgrep").args(["-x", "orca"]).output().is_ok_and(|o| o.status.success())
}

/// macOS can go on saying VoiceOver is on after VoiceOver has quit: then nothing would be heard. Checks it's running.
#[cfg(target_os = "macos")]
fn voiceover_running() -> bool {
    std::process::Command::new("/usr/bin/pgrep").args(["-x", "VoiceOver"]).output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(target_os = "macos")]
fn voiceover_announce(text: &str) -> bool {
    use objc2::runtime::AnyObject;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAccessibilityAnnouncementKey, NSAccessibilityAnnouncementRequestedNotification,
                        NSAccessibilityPostNotificationWithUserInfo, NSAccessibilityPriorityKey, NSApplication, NSWorkspace};
    use objc2_foundation::{NSDictionary, NSNumber, NSString};
    let Some(mtm) = MainThreadMarker::new() else { return false };
    if !NSWorkspace::sharedWorkspace().isVoiceOverEnabled() || !voiceover_running() {
        return false;
    }
    let app = NSApplication::sharedApplication(mtm);
    let msg = NSString::from_str(text);
    let high = NSNumber::new_isize(90); // NSAccessibilityPriorityHigh: interrupts what VoiceOver is saying
    unsafe {
        let info = NSDictionary::<NSString, AnyObject>::from_slices(
            &[NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey],
            &[&*msg as &AnyObject, &*high as &AnyObject],
        );
        NSAccessibilityPostNotificationWithUserInfo(&app, NSAccessibilityAnnouncementRequestedNotification, Some(&info));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_make_lines_top_to_bottom() {
        let l = lines(vec![(0.52, 0.6, "76".into()), (0.10, 0.1, "T1 GRAND PNO".into()), (0.51, 0.1, "LEVEL".into()), (0.8, 0.5, "*".into())]);
        assert_eq!(l, vec!["T1 GRAND PNO".to_string(), "LEVEL  76".to_string()]);
    }

    #[test]
    fn look_alikes_become_latin() {
        assert_eq!(latin("118 ВPМ"), "118 BPM");
    }

    #[test]
    fn short_capitals_are_spelled() {
        assert_eq!(spoken("BPM 64"), "B P M 64");
        assert_eq!(spoken("PLAY SONG"), "PLAY SONG");
        assert_eq!(spoken("SOLO ODE TO JOY VIB"), "SOLO ODE TO JOY VIB");
        assert_eq!(spoken("T1 CPU A=440"), "T 1 CPU A equals 440");
    }

    #[test]
    fn a_line_is_said_once_it_holds_still() {
        let mut s = Speaker { on: true, ..Default::default() };
        s.heard(vec!["PIANO".into()]);
        assert!(s.said.is_empty(), "seen once: not yet");
        s.heard(vec!["PIANO".into()]);
        let said = |s: &Speaker| s.said.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
        assert_eq!(said(&s), vec!["piano".to_string()]);
        s.heard(vec!["PIANO".into(), "0:01".into()]);
        s.heard(vec!["PIANO".into(), "0:02".into()]);
        assert_eq!(said(&s), vec!["piano".to_string()], "a clock that keeps changing isn't said");
    }

    #[test]
    fn only_the_changed_words() {
        let old = vec!["strings solo violin".to_string(), "bigscreen classical".to_string()];
        assert_eq!(changed_words("STRINGS CELLO", &old, &["cello".into()]), "");
        assert_eq!(changed_words("STRINGS CELLO", &old, &[]), "CELLO");
        assert_eq!(changed_words("ANDANTE 96", &old, &[]), "ANDANTE 96");
    }

    /// FM1_SPEAK_SCREENS=<folder of FM-1 screen pictures>: prints what Vision reads on each.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn reads_real_screens() {
        let dir = std::env::var("FM1_SPEAK_SCREENS").expect("FM1_SPEAK_SCREENS");
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            println!("{}: {:?}", f.file_name().unwrap().to_string_lossy(), read_image(&f));
        }
    }

    /// FM1_SPEAK_RAW=<240x240 RGB565 file>: read() on it, and on a black screen (must not hang).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn reads_raw_pixels() {
        let raw = std::fs::read(std::env::var("FM1_SPEAK_RAW").expect("FM1_SPEAK_RAW")).unwrap();
        let px: Vec<u16> = raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        println!("black: {:?}", read(&vec![0; 240 * 240], 240));
        println!("screen: {:?}", read(&px, 240));
    }

    #[test]
    fn bmp_is_the_right_size() {
        assert_eq!(bmp(&vec![0; 4], 2, 2).len(), 54 + 4 * 12);
    }
}

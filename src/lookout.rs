//! The Lookout: nobody waits. With no FM-1 (and no other hardware synth) the built-in AIK Piano plays what the
//! keyboard plays, at once; with no MIDI keyboard there's one on the screen. Meanwhile the app keeps a lookout:
//! a hardware synth or a keyboard plugged in later is found at once, a big flash says so, and a synth is added to
//! what the keyboard plays. As in FM-1 Big Screen + Spyglass for Android 1.6.22 (Inputs.java, Synth.java).
//!
//! The AIK Piano: the Salamander Grand Piano (Alexander Holm, CC BY 3.0), 30 notes three semitones apart from A0 to
//! C8 (assets/piano, 5 s each, mono FLAC): each note played is the nearest one, pitched up or down, as loud as it was
//! hit; the sustain pedal holds, a key let go fades out. Up to 32 at once. Built into the program.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, StreamTrait};
use midir::{MidiOutput, MidiOutputConnection};

const VOICES: usize = 32;
const SRC_RATE: f64 = 32000.0;

/// The AIK Piano's flavors: 0 Regular (equal temperament, today's tuning), 1 Stretched (as a piano tuner leaves a real
/// piano: the highs a little sharp, the lows a little flat, the Railsback curve, about -35 cents at A0 and +23 at C8),
/// 2 Rick's flavor (quarter-comma meantone on C, for Rick Doss, whose favorite it is: fifths a quarter of a syntonic
/// comma narrow so the major thirds are pure; sweet in C, G, D, F, B-flat; the wolf between G-sharp and E-flat),
/// 3 Adaptive (it follows what you play, like Rick's Roland: the notes held are found as a chord and tuned pure from its
/// root, thirds and fifths pure in every key, no wolf; the root stays where equal temperament has it, so the piano never
/// drifts; a held note glides the few cents to its new place when the chord changes). A4 at 440.
pub static TUNING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub const TUNINGS: [&str; 10] = ["Regular", "Stretched (like a piano tuner)", "Rick's flavor (quarter-comma meantone)", "Adaptive (pure in every key)",
    // BIG SCREEN CLASSICAL's temperaments (fm1-classical app/engine.c TEMP_CENTS), the same cents
    "Werckmeister III (Bach's day, 1691)", "Kirnberger III (Bach's pupil, 1779)", "Vallotti (Italy, 1750s)",
    "Meantone (Renaissance: pure thirds)", "Pythagorean (medieval: pure fifths)", "Just in C (pure chords in C)"];
/// BIG SCREEN CLASSICAL's concert pitches (CONCERT_A), low to high: A4 in Hz.
pub const CONCERT: [u16; 7] = [415, 430, 432, 440, 442, 443, 466];
/// The app's own (tuned) sounds are what's heard: the Spyglass shows their Hz; else the FM-1's (equal, A 440).
pub static TUNED_HEARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The Hz the Spyglass shows for a note: the tuned one when the app's sounds play.
pub fn shown_hz(note: u8) -> f64 {
    if TUNED_HEARD.load(std::sync::atomic::Ordering::Relaxed) { hz(note) } else { crate::chord::note_hz(note) }
}
/// A4 now (Hz): every tuning is measured from it.
pub static A4: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(440);
/// Each Classical temperament's offsets from equal temperament, in cents, C .. B, with A at 0 (TUNINGS 4..9).
const TEMP_CENTS: [[f64; 12]; 6] = [
    [11.7, 1.9, 3.9, 5.8, 1.9, 9.7, 0.0, 7.8, 3.9, 0.0, 7.8, 3.9],
    [10.3, 0.5, 3.5, 4.4, -3.4, 8.3, 0.5, 6.9, 2.5, 0.0, 6.4, -1.4],
    [5.9, 0.0, 2.0, 3.9, -2.0, 7.8, -2.0, 3.9, 2.0, 0.0, 5.9, -3.9],
    [10.3, -13.7, 3.4, 20.5, -3.4, 13.7, -10.3, 6.8, -17.1, 0.0, 17.1, -6.8],
    [-5.9, 7.8, -2.0, -11.7, 2.0, -7.8, 5.9, -3.9, 9.8, 0.0, -9.8, 3.9],
    [15.6, 27.3, 19.5, 31.2, 1.9, 13.6, 5.8, 17.6, 29.3, 0.0, 33.2, 3.9],
];
/// The frequency a note plays at now: the tuning's cents and the concert pitch (the Spyglass shows it).
pub fn hz(note: u8) -> f64 {
    let a4 = A4.load(std::sync::atomic::Ordering::Relaxed).clamp(400, 480) as f64;
    a4 * 2f64.powf((note as f64 - 69.0) / 12.0 + cents_tuning(note) / 1200.0)
}
/// The flavors' short names, for the spyglass ("AIK Piano · Rick's flavor").
pub const SHORT: [&str; 10] = ["Regular", "Stretched", "Rick's flavor", "Adaptive", "Werckmeister III", "Kirnberger III", "Vallotti",
    "Meantone", "Pythagorean", "Just in C"];
/// An FM-1 is linked (set every frame): the AIK Piano is quiet then.
pub static FM1_HERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Adaptive, for any set of notes sounding (the AIK Grand Piano in the Sound menu too): each one's cents, pure from
/// their chord's root.
pub fn adaptive(notes: &[u8]) -> Vec<f64> {
    let Some(&low) = notes.iter().min() else { return vec![] };
    let mut pcs = [false; 12];
    notes.iter().for_each(|n| pcs[(n % 12) as usize] = true);
    let r = root_of(&pcs, (low % 12) as usize).unwrap_or((low % 12) as usize);
    let c = concert_cents();
    notes.iter().map(|n| JUST[((n % 12) as usize + 12 - r) % 12] + c).collect()
}

/// The keyboard playing (the spyglass's first line): its name, "FM-1's own keys", or "Keyboard on the screen"; set by the
/// app every frame.
pub fn keyboard_line() -> String {
    KEYBOARD.lock().unwrap().clone()
}
pub static KEYBOARD: Mutex<String> = Mutex::new(String::new());

/// The spyglass's header on two lines: the keyboard, then the synth ("♪ AIK Grand Piano · Adaptive").
pub fn header(synth: Option<String>) -> Option<String> {
    let synth = synth?;
    let kb = keyboard_line();
    Some(if kb.is_empty() { format!("\u{266a}  {synth}") } else { format!("{kb}\n\u{266a}  {synth}") })
}

/// For the spyglass: "AIK Piano · Rick's flavor" while the AIK Piano is what plays (no FM-1, no synth found, no Mellotron).
pub fn label() -> Option<String> {
    if FM1_HERE.load(std::sync::atomic::Ordering::Relaxed) || !synths().lock().unwrap().is_empty() || crate::mellotron::is_on() {
        return None;
    }
    Some(format!("AIK Piano \u{00B7} {}", crate::i18n::tr(SHORT[TUNING.load(std::sync::atomic::Ordering::Relaxed) as usize % SHORT.len()])))
}

/// Adaptive: cents from equal temperament of a pure interval n half steps above the root (16/15, 9/8, 6/5, 5/4, 4/3,
/// 45/32, 3/2, 8/5, 5/3, 16/9, 15/8).
const JUST: [f64; 12] = [0.0, 11.73, 3.91, 15.64, -13.69, -1.96, -9.78, 1.96, 13.69, -15.64, -3.91, -11.73];
/// How much a note n half steps above a would-be root says "that's the root" (fifth, third, seventh…).
const ROOTNESS: [f64; 12] = [0.0, -1.0, 0.5, 2.0, 3.0, 0.0, 0.0, 3.0, 0.5, 1.0, 1.0, 1.0];

/// The root (0..11) of the pitch classes held: the one the others fit best, the lowest note's on a tie.
fn root_of(pcs: &[bool; 12], lowest: usize) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for k in 0..12 {
        let r = (lowest + k) % 12; // from the lowest note up: it wins ties
        if !pcs[r] {
            continue;
        }
        let sc: f64 = (0..12).filter(|&p| pcs[p] && p != r).map(|p| ROOTNESS[(p + 12 - r) % 12]).sum();
        if best.map_or(true, |(_, b)| sc > b) {
            best = Some((r, sc));
        }
    }
    best.map(|(r, _)| r)
}

/// How many cents to move a recording of `note` so it sounds exactly at A 440 equal (its pitch measured past the
/// strike; 0 if it can't be read, e.g. the lowest notes, or it's more than 40 cents out: a wrong read).
fn recording_fix(note: u8, s: &[f32]) -> f64 {
    let want = 440.0 * 2f64.powf((note as f64 - 69.0) / 12.0);
    let reads: Vec<f64> = [0.15, 0.25, 0.35].iter().filter_map(|&t| {
        let at = (t * SRC_RATE) as usize;
        s.get(at..at + 4096).and_then(|w| crate::pitch::detect(w, SRC_RATE as f32)).map(|h| 1200.0 * (want / h as f64).log2())
    }).filter(|c| c.abs() < 40.0).collect();
    if reads.is_empty() { 0.0 } else { reads.iter().sum::<f64>() / reads.len() as f64 }
}

/// The cents a note is moved from equal temperament at A4 = 440: the tuning and the concert pitch.
pub fn cents(note: u8) -> f64 {
    cents_tuning(note) + concert_cents()
}

/// The concert pitch's cents from A4 = 440.
pub fn concert_cents() -> f64 {
    let a4 = A4.load(std::sync::atomic::Ordering::Relaxed).clamp(400, 480) as f64;
    1200.0 * (a4 / 440.0).log2()
}

/// The cents the tuning alone moves a note (A stays where the concert pitch puts it).
fn cents_tuning(note: u8) -> f64 {
    match TUNING.load(std::sync::atomic::Ordering::Relaxed) {
        t @ 4..=9 => TEMP_CENTS[t as usize - 4][(note % 12) as usize],
        1 => {
            let d = (note as f64 - 69.0) / 12.0; // octaves from A4
            2.2 * d * d.abs()
        }
        2 => {
            // fifths from C: C G D A E B F# C# G#, and F Bb Eb the other way; each fifth 3.42 cents narrow
            const FIFTHS: [i32; 12] = [0, 7, 2, -3, 4, -1, 6, 1, 8, 3, -2, 5];
            -3.4215 * FIFTHS[(note % 12) as usize] as f64 + 3.4215 * 3.0 // A (3 fifths up) back to 440
        }
        _ => 0.0,
    }
}

static PIANO_FILES: [(&str, &[u8]); 30] = [
    ("A0", include_bytes!("../assets/piano/A0.flac")), ("C1", include_bytes!("../assets/piano/C1.flac")),
    ("Ds1", include_bytes!("../assets/piano/Ds1.flac")), ("Fs1", include_bytes!("../assets/piano/Fs1.flac")),
    ("A1", include_bytes!("../assets/piano/A1.flac")), ("C2", include_bytes!("../assets/piano/C2.flac")),
    ("Ds2", include_bytes!("../assets/piano/Ds2.flac")), ("Fs2", include_bytes!("../assets/piano/Fs2.flac")),
    ("A2", include_bytes!("../assets/piano/A2.flac")), ("C3", include_bytes!("../assets/piano/C3.flac")),
    ("Ds3", include_bytes!("../assets/piano/Ds3.flac")), ("Fs3", include_bytes!("../assets/piano/Fs3.flac")),
    ("A3", include_bytes!("../assets/piano/A3.flac")), ("C4", include_bytes!("../assets/piano/C4.flac")),
    ("Ds4", include_bytes!("../assets/piano/Ds4.flac")), ("Fs4", include_bytes!("../assets/piano/Fs4.flac")),
    ("A4", include_bytes!("../assets/piano/A4.flac")), ("C5", include_bytes!("../assets/piano/C5.flac")),
    ("Ds5", include_bytes!("../assets/piano/Ds5.flac")), ("Fs5", include_bytes!("../assets/piano/Fs5.flac")),
    ("A5", include_bytes!("../assets/piano/A5.flac")), ("C6", include_bytes!("../assets/piano/C6.flac")),
    ("Ds6", include_bytes!("../assets/piano/Ds6.flac")), ("Fs6", include_bytes!("../assets/piano/Fs6.flac")),
    ("A6", include_bytes!("../assets/piano/A6.flac")), ("C7", include_bytes!("../assets/piano/C7.flac")),
    ("Ds7", include_bytes!("../assets/piano/Ds7.flac")), ("Fs7", include_bytes!("../assets/piano/Fs7.flac")),
    ("A7", include_bytes!("../assets/piano/A7.flac")), ("C8", include_bytes!("../assets/piano/C8.flac")),
];

/// "C4" is MIDI 60, "Ds4" 63, "Fs4" 66, "A4" 69.
fn note_of(name: &str) -> u8 {
    let (pc, oct) = if let Some(o) = name.strip_prefix("Ds") { (3, o) } else if let Some(o) = name.strip_prefix("Fs") { (6, o) } else if let Some(o) = name.strip_prefix('A') { (9, o) } else { (0, &name[1..]) };
    (12 * (oct.parse::<i32>().unwrap_or(4) + 1) + pc) as u8
}

fn decode(bytes: &[u8]) -> Option<Vec<f32>> {
    let mut r = claxon::FlacReader::new(std::io::Cursor::new(bytes)).ok()?;
    let shift = r.streaminfo().bits_per_sample.saturating_sub(16);
    Some(r.samples().filter_map(Result::ok).map(|s| (s >> shift) as f32 / 32768.0).collect())
}

struct Voice {
    note: u8,
    root: usize,
    pos: f64,
    base_step: f64, // equal temperament
    cents: f64,     // the tuning now, and where it glides to
    target: f64,
    gain: f32,
    env: f32,
    held: bool,
    released: bool,
}

#[derive(Default)]
struct Piano {
    samples: Vec<(u8, Vec<f32>)>,
    /// Each recording's own error, in cents (measured when loaded): taken out, so a note plays at the Hz shown.
    fix: Vec<f64>,
    voices: Vec<Voice>,
    sustain: bool,
    status: u8,
    d1: Option<u8>,
    rate: f64,
}

impl Piano {
    fn parse(&mut self, m: &[u8]) {
        for &b in m {
            if b >= 0xf8 {
                continue;
            }
            if b >= 0x80 {
                self.status = if b < 0xf0 { b } else { 0 };
                self.d1 = None;
                continue;
            }
            if self.status == 0 || matches!(self.status & 0xf0, 0xc0 | 0xd0) {
                continue;
            }
            match self.d1.take() {
                None => self.d1 = Some(b),
                Some(a) => self.event(self.status & 0xf0, a, b),
            }
        }
    }

    fn event(&mut self, kind: u8, a: u8, b: u8) {
        match kind {
            0x90 if b > 0 => self.note_on(a, b),
            0x80 | 0x90 => {
                for v in self.voices.iter_mut().filter(|v| v.note == a && v.held) {
                    v.held = false;
                    if !self.sustain {
                        v.released = true;
                    }
                }
                self.retune();
            }
            0xb0 if a == 64 => {
                self.sustain = b >= 64;
                if !self.sustain {
                    self.voices.iter_mut().filter(|v| !v.held).for_each(|v| v.released = true);
                }
                self.retune();
            }
            0xb0 if a == 123 || a == 120 => self.voices.iter_mut().for_each(|v| v.released = true),
            _ => {}
        }
    }

    fn note_on(&mut self, note: u8, vel: u8) {
        let Some((root, (rn, _))) = self.samples.iter().enumerate().min_by_key(|(_, (n, _))| (*n as i32 - note as i32).abs()) else { return };
        let rn = *rn;
        self.voices.iter_mut().filter(|v| v.note == note).for_each(|v| v.released = true); // the same key again: the old one fades
        if self.voices.len() >= VOICES {
            self.voices.remove(0); // the oldest goes
        }
        let fix = self.fix.get(root).copied().unwrap_or(0.0);
        let base_step = 2f64.powf((note as f64 - rn as f64) / 12.0 + fix / 1200.0) * SRC_RATE / self.rate;
        let gain = (vel as f32 / 127.0).powf(1.6) * 0.55;
        let c = cents(note);
        self.voices.push(Voice { note, root, pos: 0.0, base_step, cents: c, target: c, gain, env: 1.0, held: true, released: false });
        self.retune();
        if let Some(v) = self.voices.last_mut() {
            v.cents = v.target; // a new note starts in tune; held ones glide
        }
    }

    /// Adaptive: the notes sounding (held or on the pedal) tuned pure from their chord's root.
    fn retune(&mut self) {
        if TUNING.load(std::sync::atomic::Ordering::Relaxed) != 3 {
            return;
        }
        let mut pcs = [false; 12];
        let Some(low) = self.voices.iter().filter(|v| !v.released).map(|v| v.note).min() else { return };
        self.voices.iter().filter(|v| !v.released).for_each(|v| pcs[(v.note % 12) as usize] = true);
        let Some(r) = root_of(&pcs, (low % 12) as usize) else { return };
        for v in self.voices.iter_mut().filter(|v| !v.released) {
            v.target = JUST[((v.note % 12) as usize + 12 - r) % 12] + concert_cents();
        }
    }

    fn mix(&mut self, out: &mut [f32]) {
        out.iter_mut().for_each(|x| *x = 0.0);
        let fade = 0.001f32.powf(1.0 / (0.35 * self.rate as f32)); // a let-go key: gone in about a third of a second
        let samples = &self.samples;
        let glide = 1.0 - (-(out.len() as f64) / (0.036 * self.rate)).exp(); // about a tenth of a second
        self.voices.retain_mut(|v| {
            let data = &samples[v.root].1;
            if v.cents != v.target {
                v.cents += (v.target - v.cents) * glide;
                if (v.target - v.cents).abs() < 0.05 {
                    v.cents = v.target;
                }
            }
            let step = v.base_step * 2f64.powf(v.cents / 1200.0);
            for x in out.iter_mut() {
                let p = v.pos as usize;
                if p + 1 >= data.len() || v.env < 0.0005 {
                    return false;
                }
                let f = (v.pos - p as f64) as f32;
                *x += (data[p] * (1.0 - f) + data[p + 1] * f) * v.gain * v.env;
                v.pos += step;
                if v.released {
                    v.env *= fade;
                }
            }
            true
        });
        out.iter_mut().for_each(|x| *x = *x / (1.0 + x.abs())); // soft, never clips
    }
}

fn piano() -> &'static Arc<Mutex<Piano>> {
    static P: OnceLock<Arc<Mutex<Piano>>> = OnceLock::new();
    P.get_or_init(|| Arc::new(Mutex::new(Piano::default())))
}

/// Starts the AIK Piano (the samples load on a thread of their own; the output stream lives as long as the app).
pub fn start_piano() -> Option<cpal::Stream> {
    // The samples load on a thread of their own; the sound output is opened HERE, on the caller's (main) thread: macOS
    // can deadlock when two threads open audio outputs at once (this one and the Mellotron's at the start, 1.3.43).
    std::thread::spawn(|| {
        let samples: Vec<(u8, Vec<f32>)> = PIANO_FILES.iter().filter_map(|(n, b)| decode(b).map(|s| (note_of(n), s))).collect();
        let fix = samples.iter().map(|(n, s)| recording_fix(*n, s)).collect();
        let mut p = piano().lock().unwrap();
        p.samples = samples;
        p.fix = fix;
    });
    let device = crate::mellotron::output()?;
    let config = device.default_output_config().ok()?;
    let channels = config.channels() as usize;
    piano().lock().unwrap().rate = config.sample_rate().0 as f64;
    let p = piano().clone();
    let mut mono = Vec::new();
    let mut render = move |frames: usize| -> Vec<f32> {
        mono.resize(frames, 0.0);
        if let Ok(mut pi) = p.lock() {
            pi.mix(&mut mono);
        }
        mono.clone()
    };
    let err = |e| eprintln!("piano: {e}");
    let sc: cpal::StreamConfig = config.clone().into();
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(&sc, move |d: &mut [f32], _: &_| {
            let m = render(d.len() / channels);
            for (f, s) in d.chunks_mut(channels).zip(m) { f.iter_mut().for_each(|x| *x = s); }
        }, err, None),
        cpal::SampleFormat::I16 => device.build_output_stream(&sc, move |d: &mut [i16], _: &_| {
            let m = render(d.len() / channels);
            for (f, s) in d.chunks_mut(channels).zip(m) { f.iter_mut().for_each(|x| *x = (s * 32767.0) as i16); }
        }, err, None),
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some(stream)   // kept by the app for good (silent while nothing plays)
}

/// Notes for the AIK Piano.
pub fn piano_feed(m: &[u8]) {
    if let Ok(mut p) = piano().lock() {
        p.parse(m);
    }
}

// ---- the lookout: hardware synths and keyboards plugged in later

/// Controllers: keyboards and pads that only send (their names), never called a synth.
const CONTROLLERS: [&str; 16] = ["minilab", "keystation", "launchkey", "launchpad", "oxygen", "keystep", "keylab", "nektar", "impact", "mpk", "midiplus",
    "kontrol", "controller", "shuttle", "pad", "keyboard"];

/// A hardware synth: a MIDI out port that isn't an FM-1 (the link has that), a controller, or another app's or a virtual port.
pub fn is_synth(name: &str) -> bool {
    let n = name.to_lowercase();
    !crate::scope::is_fm1(&n) && crate::keys::plugged(name) && !CONTROLLERS.iter().any(|c| n.contains(c))
        && !["microsoft gs", "wavetable", "fm-1 big screen", "midi through", "bus "].iter().any(|h| n.contains(h))
}

/// The synths the keyboard plays besides the FM-1, open now (by name).
fn synths() -> &'static Mutex<Vec<(String, MidiOutputConnection)>> {
    static S: OnceLock<Mutex<Vec<(String, MidiOutputConnection)>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Vec::new()))
}

/// The names of the synths the keyboard plays now.
pub fn synth_names() -> Vec<String> {
    synths().lock().unwrap().iter().map(|(n, _)| n.clone()).collect()
}

/// Stops playing a synth (it stays found: Sound menu ticks it again).
pub fn drop_synth(name: &str) {
    let mut s = synths().lock().unwrap();
    if let Some(i) = s.iter().position(|(n, _)| n == name) {
        let (_, mut c) = s.remove(i);
        for ch in 0..16u8 {
            let _ = c.send(&[0xB0 | ch, 123, 0]);
        }
    }
}

/// Plays a synth (opens its port).
pub fn add_synth(name: &str) -> bool {
    if synths().lock().unwrap().iter().any(|(n, _)| n == name) {
        return true;
    }
    let Ok(out) = MidiOutput::new(crate::APP_NAME) else { return false };
    let Some(port) = out.ports().into_iter().find(|p| out.port_name(p).is_ok_and(|n| n == name)) else { return false };
    match out.connect(&port, "FM-1 Big Screen lookout") {
        Ok(c) => {
            synths().lock().unwrap().push((name.to_string(), c));
            true
        }
        Err(_) => false,
    }
}

/// What a keyboard plays besides the FM-1 (or the keyboard on the screen): every synth found and, when neither the
/// FM-1 (`fm1_here`) nor any of them is here (and the Mellotron is off), the AIK Piano.
pub fn others(m: &[u8], fm1_here: bool) {
    let mut heard = fm1_here;
    for (_, c) in synths().lock().unwrap().iter_mut() {
        let _ = c.send(m);
        heard = true;
    }
    if !heard && !crate::mellotron::is_on() {
        piano_feed(m);
    }
}

/// A notice for a few seconds: something new was plugged in.
#[derive(Clone)]
pub struct Flash {
    pub title: String,
    pub name: String,
    pub note: String,
    pub at: Instant,
}

/// Watches the MIDI ports (every second): new synths are played and flashed, new keyboards flashed.
pub struct Lookout {
    outs: HashSet<String>,
    ins: HashSet<String>,
    looked: Option<Instant>,
    pub flash: Option<Flash>,
    /// Flashes waiting their turn (two things plugged in at once: each gets its full time).
    queue: std::collections::VecDeque<Flash>,
}

impl Lookout {
    /// The ports already here aren't "new".
    pub fn new() -> Lookout {
        let outs = MidiOutput::new(crate::APP_NAME).map(|o| o.ports().iter().filter_map(|p| o.port_name(p).ok()).collect()).unwrap_or_default();
        let ins = crate::keys::sources().into_iter().collect();
        Lookout { outs, ins, looked: Some(Instant::now()), flash: None, queue: Default::default() }
    }

    pub fn show(&mut self, title: &str, name: &str, note: &str) {
        let f = Flash { title: title.into(), name: name.into(), note: note.into(), at: Instant::now() };
        if self.flash.is_some() {
            self.queue.push_back(f);
        } else {
            self.flash = Some(f);
        }
    }

    /// The flash while it's up (4 s).
    pub fn current(&mut self) -> Option<Flash> {
        if self.flash.as_ref().is_some_and(|f| f.at.elapsed() > Duration::from_secs(4)) {
            self.flash = self.queue.pop_front().map(|mut f| {
                f.at = Instant::now();
                f
            });
        }
        self.flash.clone()
    }

    pub fn look(&mut self) {
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.looked = Some(Instant::now());
        let short = |n: &str| n.split(" (").next().unwrap_or(n).to_string();
        let outs: HashSet<String> = MidiOutput::new(crate::APP_NAME).map(|o| o.ports().iter().filter_map(|p| o.port_name(p).ok()).collect()).unwrap_or_default();
        let ins: HashSet<String> = crate::keys::sources().into_iter().collect();
        let mut new_synth = false;
        let fresh: Vec<String> = outs.difference(&self.outs).cloned().collect();
        for n in &fresh {
            if is_synth(n) && add_synth(n) {
                self.show(crate::i18n::tr("New hardware synth found"), &short(n), crate::i18n::tr("Added: your keyboard plays it now (Sound menu to change)"));
                new_synth = true;
            }
        }
        for n in synth_names() {
            if !outs.contains(&n) {
                drop_synth(&n); // unplugged
            }
        }
        if !new_synth {
            let fresh_in: Vec<String> = ins.difference(&self.ins).cloned().collect();
            for n in &fresh_in {
                if crate::keys::plugged(n) && !is_synth(n) && !crate::scope::is_fm1(n) {
                    self.show(crate::i18n::tr("New MIDI keyboard found"), &short(n), crate::i18n::tr("It plays now"));
                }
            }
        }
        self.outs = outs;
        self.ins = ins;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(notes: &[u8]) -> usize {
        let mut pcs = [false; 12];
        notes.iter().for_each(|n| pcs[(n % 12) as usize] = true);
        root_of(&pcs, (*notes.iter().min().unwrap() % 12) as usize).unwrap()
    }

    #[test]
    fn adaptive_finds_the_root() {
        assert_eq!(root(&[60, 64, 67]), 0); // C major
        assert_eq!(root(&[64, 67, 72]), 0); // C major, first inversion
        assert_eq!(root(&[57, 60, 64]), 9); // A minor
        assert_eq!(root(&[55, 59, 62, 65]), 7); // G7
        assert_eq!(root(&[54, 58, 61]), 6); // F# major
        assert_eq!(root(&[56, 63]), 8); // G#-Eb: a fifth on G#
        // C major: the third 13.7 cents low, the fifth 2 high, the root where it was
        assert!((JUST[4] + 13.69).abs() < 0.01 && (JUST[7] - 1.96).abs() < 0.01 && JUST[0] == 0.0);
    }

    #[test]
    fn classical_tunings_and_concert_pitch() {
        use std::sync::atomic::Ordering::Relaxed;
        let (t0, a0) = (TUNING.load(Relaxed), A4.load(Relaxed));
        TUNING.store(0, Relaxed);
        A4.store(440, Relaxed);
        assert!((hz(69) - 440.0).abs() < 1e-9 && (hz(60) - 261.6256).abs() < 1e-3);
        TUNING.store(8, Relaxed); // Pythagorean: E is 2.0 cents sharp of equal
        assert!((hz(64) - 329.6276 * 2f64.powf(2.0 / 1200.0)).abs() < 1e-3);
        assert!((hz(69) - 440.0).abs() < 1e-9); // A stays at the concert pitch in every temperament
        A4.store(415, Relaxed);
        assert!((hz(69) - 415.0).abs() < 1e-9 && (hz(81) - 830.0).abs() < 1e-9);
        assert!((cents(69) - 1200.0 * (415.0f64 / 440.0).log2()).abs() < 1e-9);
        TUNING.store(t0, Relaxed);
        A4.store(a0, Relaxed);
    }

    /// The AIK Piano plays at the Hz the Spyglass shows, in every tuning and concert pitch (measured from its sound).
    #[test]
    #[ignore] // decodes the piano samples: cargo test --release -- --ignored piano_plays_at_the_hz_shown
    fn piano_plays_at_the_hz_shown() {
        use std::sync::atomic::Ordering::Relaxed;
        let samples: Vec<(u8, Vec<f32>)> = PIANO_FILES.iter().filter_map(|(n, b)| decode(b).map(|s| (note_of(n), s))).collect();
        let fix: Vec<f64> = samples.iter().map(|(n, s)| recording_fix(*n, s)).collect();
        println!("recording fixes (cents): {:?}", fix.iter().map(|c| (c * 10.0).round() / 10.0).collect::<Vec<_>>());
        let mut worst = 0.0f64;
        for &f in &[220.0f32, 329.63, 440.0, 466.16] {
            let x: Vec<f32> = (0..4096).map(|i| { let t = i as f32 / 48000.0; (std::f32::consts::TAU * f * t).sin() + 0.5 * (std::f32::consts::TAU * 2.0 * f * t).sin() }).collect();
            println!("meter check: {f} Hz read as {:.2}", crate::pitch::detect(&x, 48000.0).unwrap());
        }
        for t in 0..TUNINGS.len() as u8 {
            if t == 3 { continue; } // adaptive moves with the chord
            for &a4 in &[440u16, 415, 466] {
                TUNING.store(t, Relaxed);
                A4.store(a4, Relaxed);
                for &n in &[57u8, 60, 64, 66, 69, 70] {
                    let mut p = Piano { samples: samples.clone(), fix: fix.clone(), rate: 48000.0, ..Default::default() };
                    p.parse(&[0x90, n, 100]);
                    let mut out = vec![0f32; 48000 / 2];
                    p.mix(&mut out);
                    let heard = crate::pitch::detect(&out[9600..9600 + 4096], 48000.0).expect("a pitch") as f64;
                    let off = 1200.0 * (heard / hz(n)).log2();
                    println!("{:<40} A{a4} note {n}: shown {:.2} Hz, heard {:.2} Hz ({:+.1} cents)", TUNINGS[t as usize], hz(n), heard, off);
                    worst = worst.max(off.abs());
                }
            }
        }
        TUNING.store(0, Relaxed);
        A4.store(440, Relaxed);
        println!("worst: {worst:.1} cents");
        assert!(worst < 5.0, "the piano is {worst:.1} cents from the Hz shown");
    }
}

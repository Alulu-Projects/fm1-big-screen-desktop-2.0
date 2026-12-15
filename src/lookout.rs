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
pub const TUNINGS: [&str; 4] = ["Regular", "Stretched (like a piano tuner)", "Rick's flavor (quarter-comma meantone)", "Adaptive (pure in every key)"];
/// The flavors' short names, for the spyglass ("AIK Piano · Rick's flavor").
pub const SHORT: [&str; 4] = ["Regular", "Stretched", "Rick's flavor", "Adaptive"];
/// An FM-1 is linked (set every frame): the AIK Piano is quiet then.
pub static FM1_HERE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Adaptive, for any set of notes sounding (the AIK Grand Piano in the Sound menu too): each one's cents, pure from
/// their chord's root.
pub fn adaptive(notes: &[u8]) -> Vec<f64> {
    let Some(&low) = notes.iter().min() else { return vec![] };
    let mut pcs = [false; 12];
    notes.iter().for_each(|n| pcs[(n % 12) as usize] = true);
    let r = root_of(&pcs, (low % 12) as usize).unwrap_or((low % 12) as usize);
    notes.iter().map(|n| JUST[((n % 12) as usize + 12 - r) % 12]).collect()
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

/// The cents a note is moved from equal temperament.
pub fn cents(note: u8) -> f64 {
    match TUNING.load(std::sync::atomic::Ordering::Relaxed) {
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
        let base_step = 2f64.powf((note as f64 - rn as f64) / 12.0) * SRC_RATE / self.rate;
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
            v.target = JUST[((v.note % 12) as usize + 12 - r) % 12];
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
        piano().lock().unwrap().samples = samples;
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
}

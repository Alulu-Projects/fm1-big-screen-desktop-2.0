//! Jimmy, Carlos and Jeff: the FM-1's sound played as a lead guitar, in three players' styles. One guitar rig, three
//! voicings. The FM-1's USB sound comes in (as Studio's) and comes out of this computer through the rig:
//! a compressor for sustain, then (by voicing) an octave-up, a wah, one or two drive stages, a swirl, a whammy bar,
//! an amp's tone, a speaker cabinet, an echo and a small room. A gate keeps the drive from hissing between notes.
//! - Jimmy, in the style of Jimi Hendrix: a Fuzz Face, the Octavia an octave up, the Uni-Vibe, a wah that opens
//!   with each note, into a loud stack.
//! - Carlos, in the style of Carlos Santana: long singing sustain, a warm cascading tube amp, a half-open
//!   ("cocked") wah that makes it sing, a long echo.
//! - Jeff, in the style of Jeff Beck: a biting crunch, notes that scoop up to pitch and shimmer with the whammy bar,
//!   a touch of echo.
//! - George, in the style of George Harrison: a chiming 12-string, clean and squeezed, the octave strings ringing.
//! - Keith, in the style of Keith Richards: a raw, dry crunch with a twangy bite, for riffs.
//! - Page, in the style of Jimmy Page: a big Les Paul into a cranked plexi stack, an Echoplex behind it, a big room.
//! - Edge, in the style of U2's The Edge: ringing, lightly driven notes multiplied by a dotted-eighth echo, a wide room.
//! - Buddy, in the style of Buddy Holly: a bright, twangy single-coil into a small amp just starting to break up,
//!   a short slapback.
//! - Chuck, in the style of Chuck Berry: a warm hollow-body into a small amp pushed into a growl, a slapback, a room.
//! - Eric, in the style of Eric Clapton: the "woman tone", a cranked amp with the guitar's tone knob rolled back, smooth
//!   and singing.
//! - Stevie, in the style of Stevie Ray Vaughan: a Tube Screamer into a loud Fender amp, a fat midrange, spring
//!   reverb, a touch of a spinning Vibratone.
//! - Segovia, in the style of Andrés Segovia: a classical nylon-string guitar, clean and warm, a wooden body, each
//!   note plucked and dying away as a string does, in a concert hall.
//! - B.B., in the style of B.B. King (the Baker's Dozen): Lucille's stinging, mid-forward notes, an amp just
//!   breaking up, and a wide finger vibrato that grows on every held note.
//! - Pete, in the style of Pete Townshend: big ringing power chords from a loud stack, and held notes that bloom into
//!   feedback.
//! These are our own code, written from how the gear works.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

const fn s5(v: [u32; 5]) -> [AtomicU32; 5] {
    [AtomicU32::new(v[0]), AtomicU32::new(v[1]), AtomicU32::new(v[2]), AtomicU32::new(v[3]), AtomicU32::new(v[4])]
}
/// Each guitar's sliders (percent; the last is LEVEL, up to 150).
/// Jimmy: FUZZ, OCTAVIA, VIBE, WAH. Carlos: DRIVE, SUSTAIN, SING, ECHO. Jeff: CRUNCH, BAR, BITE, ECHO.
/// George: JANGLE, CHIME, SQUEEZE, ECHO. Keith: DIRT, TWANG, BITE, ROOM. Page: DRIVE, ECHOPLEX, ROOM, TONE.
/// Edge: DRIVE, ECHO, REPEATS, ROOM. Buddy: TWANG, GRIT, SLAP, ROOM. Chuck: DRIVE, WARM, SLAP, ROOM.
/// Eric: DRIVE, WOMAN, SUSTAIN, ROOM. Stevie: SCREAMER, FAT, VIBRATONE, SPRING. Segovia: WARMTH, BODY, PLUCK, HALL.
/// B.B.: STING, VIBRATO, LUCILLE, ROOM. Pete: CRUNCH, POWER, FEEDBACK, ROOM.
pub const KINDS: usize = 14;
pub const DEFAULTS: [[u32; 5]; KINDS] = [[70, 35, 40, 50, 100], [55, 70, 60, 35, 100], [50, 50, 55, 25, 100],
    [70, 60, 60, 20, 100], [45, 55, 50, 20, 100], [65, 35, 50, 55, 100], [25, 60, 55, 50, 100],
    [60, 30, 40, 25, 100], [50, 50, 40, 25, 100], [65, 60, 60, 30, 100], [60, 60, 20, 40, 100],
    [55, 55, 50, 50, 100], [50, 60, 60, 35, 100],
    [60, 60, 50, 40, 100]];
pub static SLIDERS: [[AtomicU32; 5]; KINDS] = [s5(DEFAULTS[0]), s5(DEFAULTS[1]), s5(DEFAULTS[2]), s5(DEFAULTS[3]),
    s5(DEFAULTS[4]), s5(DEFAULTS[5]), s5(DEFAULTS[6]), s5(DEFAULTS[7]), s5(DEFAULTS[8]), s5(DEFAULTS[9]), s5(DEFAULTS[10]), s5(DEFAULTS[11]), s5(DEFAULTS[12]), s5(DEFAULTS[13])];
/// Each guitar's output trimmed (dB) so all come out about as loud on a real FM-1 lead line (Segovia a little under: its plucks peak high).
const TRIM_DB: [f32; KINDS] = [-3.1, -2.8, -5.4, 10.4, -0.4, -3.7, 5.1, 2.9, 2.6, -0.3, -4.4, 20.8, -0.7, -4.0];
pub const NAMES: [&str; KINDS] = ["Jimmy", "Carlos", "Jeff", "George", "Keith", "Page", "Edge", "Buddy", "Chuck", "Eric", "Stevie", "Segovia", "B.B.", "Pete"];

fn pc(kind: usize, i: usize) -> f32 { SLIDERS[kind][i].load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level(kind: usize) -> f32 { SLIDERS[kind][4].load(Ordering::Relaxed).min(150) as f32 / 100.0 }

/// A soft ceiling: plain under 0.6, then bending smoothly toward 0.95 (never a hard clip).
fn soft(x: f32) -> f32 {
    let a = x.abs();
    if a < 0.6 { x } else { x.signum() * (0.6 + 0.35 * ((a - 0.6) / 0.35).tanh()) }
}

/// One-pole filter coefficient for a corner frequency.
fn coef(hz: f32, rate: f32) -> f32 { 1.0 - (-TAU * hz / rate).exp() }

/// A biquad (RBJ's cookbook), direct form I.
#[derive(Clone, Copy, Default)]
struct Bq { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32, x1: f32, x2: f32, y1: f32, y2: f32 }
impl Bq {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        self.b0 = b[0] / a[0]; self.b1 = b[1] / a[0]; self.b2 = b[2] / a[0]; self.a1 = a[1] / a[0]; self.a2 = a[2] / a[0];
    }
    fn lowpass(&mut self, hz: f32, q: f32, rate: f32) {
        let w = TAU * hz / rate; let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        self.set([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]);
    }
    fn highpass(&mut self, hz: f32, q: f32, rate: f32) {
        let w = TAU * hz / rate; let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        self.set([(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0], [1.0 + al, -2.0 * c, 1.0 - al]);
    }
    fn bandpass(&mut self, hz: f32, q: f32, rate: f32) {
        let w = TAU * hz / rate; let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        self.set([al, 0.0, -al], [1.0 + al, -2.0 * c, 1.0 - al]);
    }
    fn peak(&mut self, hz: f32, q: f32, db: f32, rate: f32) {
        let w = TAU * hz / rate; let (c, al) = (w.cos(), w.sin() / (2.0 * q)); let a = 10f32.powf(db / 40.0);
        self.set([1.0 + al * a, -2.0 * c, 1.0 - al * a], [1.0 + al / a, -2.0 * c, 1.0 - al / a]);
    }
    fn next(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1; self.x1 = x; self.y2 = self.y1; self.y1 = y;
        y
    }
}

struct Comb { buf: Vec<f32>, at: usize, lp: f32 }
impl Comb {
    fn new(n: usize) -> Comb { Comb { buf: vec![0.0; n.max(2)], at: 0, lp: 0.0 } }
    fn next(&mut self, x: f32, fb: f32, damp: f32) -> f32 {
        let y = self.buf[self.at];
        self.lp = y * (1.0 - damp) + self.lp * damp;
        self.buf[self.at] = x + self.lp * fb;
        self.at = (self.at + 1) % self.buf.len();
        y
    }
}
struct Allpass { buf: Vec<f32>, at: usize }
impl Allpass {
    fn new(n: usize) -> Allpass { Allpass { buf: vec![0.0; n.max(2)], at: 0 } }
    fn next(&mut self, x: f32) -> f32 {
        let d = self.buf[self.at];
        let y = d - x * 0.5;
        self.buf[self.at] = x + d * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        y
    }
}

/// How a voicing sets the rig (from its four sliders, 0..1).
#[derive(Clone, Copy)]
struct Voice {
    squash: f32,      // compressor amount (sustain)
    octave: f32,      // the Octavia: rectified octave-up mixed in
    auto_wah: f32,    // a wah that opens with each note (depth)
    cocked: f32,      // a half-open wah standing still (mix)
    gain: f32,        // into the drive
    stages: u8,       // one drive stage (fuzz) or two (a cascading tube amp)
    bias: f32,        // asymmetry: even harmonics, a fuzz's grit
    vibe: f32,        // the Uni-Vibe's swirl (depth)
    vibe_hz: f32,     // how fast it swirls (fast and shallow: a 12-string's chorus)
    bar: f32,         // the whammy bar: scoops and vibrato (depth)
    mid_db: f32, mid_hz: f32,
    treble_db: f32,
    cab_hz: f32,      // the speaker's top
    echo: f32, echo_ms: f32, echo_back: f32,
    room: f32,
}

fn voice(kind: usize) -> Voice {
    let (a, b, c, d) = (pc(kind, 0), pc(kind, 1), pc(kind, 2), pc(kind, 3));
    match kind {
        0 => Voice { squash: 0.6, octave: b, auto_wah: d, cocked: 0.0, gain: 3.0 + 40.0 * a.powf(1.5), stages: 1, bias: 0.25,
                     vibe: c, vibe_hz: 1.3, bar: 0.0, mid_db: 3.0, mid_hz: 800.0, treble_db: 2.0, cab_hz: 4600.0, echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.22 },
        1 => Voice { squash: 0.45 + 0.55 * b, octave: 0.0, auto_wah: 0.0, cocked: 0.75 * c, gain: 2.5 + 22.0 * a.powf(1.3), stages: 2, bias: 0.06,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 2.0 + 6.0 * c, mid_hz: 700.0, treble_db: -3.0, cab_hz: 3800.0, echo: 0.45 * d, echo_ms: 390.0, echo_back: 0.38, room: 0.28 },
        3 => Voice { squash: 0.7 + 0.3 * c, octave: 0.55 * a, auto_wah: 0.0, cocked: 0.0, gain: 1.2, stages: 1, bias: 0.0,
                     vibe: 0.35 * a, vibe_hz: 4.5, bar: 0.0, mid_db: -2.0, mid_hz: 500.0, treble_db: 1.0 + 9.0 * b, cab_hz: 7500.0,
                     echo: 0.35 * d, echo_ms: 180.0, echo_back: 0.2, room: 0.25 },
        4 => Voice { squash: 0.3, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 1.5 + 8.0 * a.powf(1.2), stages: 1, bias: 0.15,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 4.0 * c, mid_hz: 1200.0, treble_db: 1.0 + 8.0 * b, cab_hz: 5200.0,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.6 * d },
        5 => Voice { squash: 0.45, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 3.0 + 22.0 * a.powf(1.3), stages: 2, bias: 0.1,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 3.0, mid_hz: 650.0, treble_db: -4.0 + 9.0 * d, cab_hz: 4800.0,
                     echo: 0.5 * b, echo_ms: 330.0, echo_back: 0.35, room: 0.15 + 0.85 * c },
        6 => Voice { squash: 0.6, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 1.0 + 4.0 * a, stages: 1, bias: 0.05,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: -1.0, mid_hz: 700.0, treble_db: 5.0, cab_hz: 6500.0,
                     echo: 0.85 * b, echo_ms: 375.0, echo_back: 0.25 + 0.5 * c, room: 0.15 + 0.85 * d },
        7 => Voice { squash: 0.35, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 1.0 + 4.0 * b, stages: 1, bias: 0.05,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: -1.0, mid_hz: 600.0, treble_db: 2.0 + 8.0 * a, cab_hz: 6200.0,
                     echo: 0.5 * c, echo_ms: 110.0, echo_back: 0.1, room: 0.6 * d },
        8 => Voice { squash: 0.35, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 1.5 + 8.0 * a, stages: 1, bias: 0.12,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 2.0 + 4.0 * b, mid_hz: 600.0, treble_db: 1.0 - 6.0 * b, cab_hz: 4600.0,
                     echo: 0.4 * c, echo_ms: 120.0, echo_back: 0.12, room: 0.6 * d },
        9 => Voice { squash: 0.45 + 0.5 * c, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 3.0 + 22.0 * a.powf(1.3), stages: 2, bias: 0.05,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 4.0, mid_hz: 600.0, treble_db: -2.0 - 9.0 * b, cab_hz: 4800.0 - 1800.0 * b,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.1 + 0.6 * d },
        10 => Voice { squash: 0.4, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 2.5 + 14.0 * a.powf(1.3), stages: 2, bias: 0.08,
                     vibe: 0.45 * c, vibe_hz: 5.5, bar: 0.0, mid_db: 2.0 + 7.0 * b, mid_hz: 720.0, treble_db: 3.0, cab_hz: 5400.0,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.1 + 0.8 * d },
        11 => Voice { squash: 0.5, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 0.6, stages: 1, bias: 0.0,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 2.0 + 8.0 * b, mid_hz: 210.0, treble_db: -1.0 - 8.0 * a, cab_hz: 5200.0 - 2400.0 * a,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.2 + 0.8 * d },
        12 => Voice { squash: 0.5, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 1.2 + 6.0 * a, stages: 1, bias: 0.06,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: 2.0 + 6.0 * c, mid_hz: 1000.0, treble_db: 1.0 + 3.0 * a, cab_hz: 5000.0,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.1 + 0.7 * d },
        13 => Voice { squash: 0.35 + 0.5 * b, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 2.5 + 15.0 * a.powf(1.2), stages: 2, bias: 0.08,
                     vibe: 0.0, vibe_hz: 1.3, bar: 0.0, mid_db: -1.0 + 3.0 * b, mid_hz: 500.0, treble_db: 4.0, cab_hz: 5600.0,
                     echo: 0.0, echo_ms: 300.0, echo_back: 0.0, room: 0.1 + 0.7 * d },
        _ => Voice { squash: 0.4, octave: 0.0, auto_wah: 0.0, cocked: 0.0, gain: 3.0 + 45.0 * a.powf(1.3), stages: 1, bias: 0.12,
                     vibe: 0.0, vibe_hz: 1.3, bar: b, mid_db: 1.0, mid_hz: 1000.0, treble_db: 2.0 + 8.0 * c, cab_hz: 5600.0, echo: 0.4 * d, echo_ms: 290.0, echo_back: 0.38, room: 0.2 },
    }
}

/// The whole rig at the FM-1's rate: one mono sample in, (left, right) out.
pub struct Rig {
    kind: usize,
    rate: f32,
    n: u64,
    hp_in: Bq,
    env: f32,      // the compressor's follower
    gate: f32,     // 0 closed .. 1 open
    oct_dc: f32,
    wah_env: f32,
    wah: Bq,
    pre: Bq,       // before the drive: the lows thinned (a guitar's tight bottom)
    tone1: Bq,     // between the stages
    vibe_x: [[f32; 4]; 2], vibe_y: [[f32; 4]; 2],
    bar_buf: Vec<f32>, bar_at: usize, bar_d: f32, bar_last_env: f32,
    pluck: f32, // a plucked string's fade since the note began (1 at the pluck)
    mid: Bq, treble: Bq, cab_hp: Bq, cab_lp1: Bq, cab_lp2: Bq,
    echo: Vec<f32>, echo_at: usize, echo_lp: f32,
    combs: [Vec<Comb>; 2], alls: [Vec<Allpass>; 2],
    v: Voice,
    last: (f32, f32, f32), // the last voicing's (mid_db, treble_db, cab_hz): filters re-set when they change
}

impl Rig {
    pub fn new(kind: usize, rate: f32) -> Rig {
        let k = rate / 44100.0;
        let side = |off: f32| [742.0, 811.0, 877.0, 947.0].iter().map(|&l: &f32| Comb::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        let alls = |off: f32| [225.0, 341.0].iter().map(|&l: &f32| Allpass::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        let mut r = Rig {
            kind, rate, n: 0, hp_in: Bq::default(), env: 0.0, gate: 0.0, oct_dc: 0.0, wah_env: 0.0, wah: Bq::default(),
            pre: Bq::default(), tone1: Bq::default(), vibe_x: [[0.0; 4]; 2], vibe_y: [[0.0; 4]; 2],
            bar_buf: vec![0.0; (rate * 0.05) as usize], bar_at: 0, bar_d: 1.0, bar_last_env: 0.0, pluck: 1.0,
            mid: Bq::default(), treble: Bq::default(), cab_hp: Bq::default(), cab_lp1: Bq::default(), cab_lp2: Bq::default(),
            echo: vec![0.0; (rate * 0.5) as usize], echo_at: 0, echo_lp: 0.0,
            combs: [side(0.0), side(23.0)], alls: [alls(0.0), alls(23.0)], v: voice(kind), last: (f32::NAN, 0.0, 0.0),
        };
        r.hp_in.highpass(110.0, 0.7, rate);
        r.pre.highpass(160.0, 0.7, rate);
        r.tone1.lowpass(5200.0, 0.7, rate);
        r.cab_hp.highpass(85.0, 0.8, rate);
        r
    }

    fn filters(&mut self, mid_db: f32, mid_hz: f32, treble_db: f32, cab_hz: f32) {
        let now = (mid_db, treble_db, cab_hz);
        if now == self.last { return; }
        self.last = now;
        let r = self.rate;
        self.mid.peak(mid_hz, 0.9, mid_db, r);
        self.treble.peak(2800.0, 0.8, treble_db, r);
        self.cab_lp1.lowpass(cab_hz, 0.75, r);
        self.cab_lp2.lowpass(cab_hz * 1.15, 0.6, r);
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let r = self.rate;
        if self.n % 64 == 0 {
            // the voicing, worked out again every 64 samples (the sliders move slowly)
            self.v = voice(self.kind);
            let (mid_db, mid_hz, treble_db, cab_hz) = (self.v.mid_db, self.v.mid_hz, self.v.treble_db, self.v.cab_hz);
            self.filters(mid_db, mid_hz, treble_db, cab_hz);
        }
        let v = self.v;
        self.n += 1;
        // --- in: the lowest lows off; a follower for the compressor and the gate
        let x = self.hp_in.next(x);
        let a = if x.abs() > self.env { coef(1.0 / 0.004, r) } else { coef(1.0 / 0.25, r) };
        self.env += a * (x.abs() - self.env);
        let open = if self.env > 0.004 { 1.0 } else if self.env < 0.0015 { 0.0 } else { self.gate.round() };
        self.gate += (open - self.gate) * coef(if open > self.gate { 200.0 } else { 6.0 }, r);
        // --- compressor: brings every note toward one level (sustain), more with squash
        let g = (0.22 / (self.env + 1e-4)).clamp(0.3, 12.0).powf(v.squash);
        let mut y = x * g;
        // --- the Octavia: the wave folded (|y|) is an octave up; its DC taken out
        if v.octave > 0.0 {
            let f = y.abs();
            self.oct_dc += coef(20.0, r) * (f - self.oct_dc);
            y = y * (1.0 - 0.6 * v.octave) + (f - self.oct_dc) * 1.6 * v.octave;
        }
        // --- the wah: a resonant band sweeping 450 Hz .. 2.2 kHz with each note (auto), or standing half open (cocked)
        if v.auto_wah > 0.0 || v.cocked > 0.0 {
            let a = if y.abs() > self.wah_env { coef(1.0 / 0.01, r) } else { coef(1.0 / 0.3, r) };
            self.wah_env += a * (y.abs() - self.wah_env);
            let hz = if v.auto_wah > 0.0 { 450.0 + 1750.0 * (self.wah_env / 0.35).min(1.0).powf(0.7) } else { 950.0 };
            if self.n % 16 == 0 { self.wah.bandpass(hz, 4.5, r); }
            let w = self.wah.next(y) * 3.0;
            let mix = v.auto_wah.max(v.cocked);
            y = y * (1.0 - mix) + w * mix;
        }
        // --- feedback (Pete): a held note blooms into a singing octave a second or so after it's struck
        if self.kind == 13 {
            if self.env > self.bar_last_env * 1.8 + 0.01 { self.pluck = 1.0; }
            self.pluck *= (-1.0 / (1.1 * r)).exp();
            let bloom = (1.0 - self.pluck) * pc(13, 2);
            let f = y.abs();
            self.oct_dc += coef(20.0, r) * (f - self.oct_dc);
            y = y * (1.0 + 0.8 * bloom) + (f - self.oct_dc) * 1.8 * bloom;
        }
        // --- the drive: one fuzz stage (asymmetric, gritty) or two tube stages (smooth, singing)
        y = self.pre.next(y) * v.gain;
        y = (y + v.bias).tanh() - v.bias.tanh();
        if v.stages > 1 {
            y = self.tone1.next(y) * 1.8;   // (a second, gentler tube stage: smooth, not crushed)
            y = (y + 0.04).tanh() - 0.04f32.tanh();
        }
        y *= 0.5;
        // --- a plucked string (Segovia): each new note starts loud and dies away, 2.5 s .. 0.6 s as PLUCK rises
        if self.kind == 11 {
            if self.env > self.bar_last_env * 1.8 + 0.01 { self.pluck = 1.0; }
            let secs = 2.5 - 1.9 * pc(11, 2);
            self.pluck *= (-1.0 / (secs * r)).exp();
            y *= 0.15 + 0.85 * self.pluck;
        }
        // --- the whammy bar (Jeff): each new note scoops up from below its pitch, held notes shimmer
        if v.bar > 0.0 {
            if self.env > self.bar_last_env * 1.8 + 0.01 { self.bar_d = 1.0 + r * 0.012 * v.bar; } // a new note: start late
            let lfo = (TAU * 5.2 * self.n as f32 / r).sin() * r * 0.0011 * v.bar;
            let base = 1.0 + r * 0.0015;
            self.bar_d += (base - self.bar_d) * coef(7.0, r);   // the scoop: the delay shrinks, the pitch comes up
            let len = self.bar_buf.len();
            self.bar_buf[self.bar_at] = y;
            let d = (self.bar_d + lfo).clamp(1.0, len as f32 - 2.0);
            let pos = self.bar_at as f32 + len as f32 - d;
            let (i, f) = (pos.floor() as usize, pos - pos.floor());
            let (s0, s1) = (self.bar_buf[i % len], self.bar_buf[(i + 1) % len]);
            self.bar_at = (self.bar_at + 1) % len;
            y = s0 + (s1 - s0) * f;
        }
        if self.kind == 12 {
            if self.env > self.bar_last_env * 1.8 + 0.01 { self.pluck = 1.0; }   // a new note: the vibrato starts again
            self.pluck *= (-1.0 / (0.45 * r)).exp();
            let grow = 1.0 - self.pluck;                                     // 0 at the pick, 1 once the note is held
            let depth = r * 0.0016 * pc(12, 1) * grow;
            let lfo = (TAU * 6.0 * self.n as f32 / r).sin() * depth;
            let len = self.bar_buf.len();
            self.bar_buf[self.bar_at] = y;
            let d = (r * 0.002 + lfo).clamp(1.0, len as f32 - 2.0);
            let pos = self.bar_at as f32 + len as f32 - d;
            let (i, f) = (pos.floor() as usize, pos - pos.floor());
            let (s0, s1) = (self.bar_buf[i % len], self.bar_buf[(i + 1) % len]);
            self.bar_at = (self.bar_at + 1) % len;
            y = s0 + (s1 - s0) * f;
        }
        if v.bar > 0.0 || self.kind == 11 || self.kind == 12 || self.kind == 13 {
            self.bar_last_env += coef(8.0, r) * (self.env - self.bar_last_env);
        }
        // --- the amp's tone and the cabinet (a 4x12: no deep lows, no fizz on top)
        y = self.mid.next(y);
        y = self.treble.next(y);
        y = (y * 1.4).tanh() / 1.4;
        y = self.cab_lp2.next(self.cab_lp1.next(self.cab_hp.next(y)));
        y *= self.gate;
        // --- the Uni-Vibe: four allpasses swept by a slow throb, opposite on the two sides; half mixed in (chorus)
        let mut lr = [y, y];
        if v.vibe > 0.0 {
            for s in 0..2 {
                let ph = TAU * v.vibe_hz * self.n as f32 / r + s as f32 * PI;
                let sweep = 0.5 + 0.5 * ph.sin();
                let mut z = y;
                for (st, base) in [220.0f32, 480.0, 1100.0, 2400.0].iter().enumerate() {
                    let hz = base * (0.5 + 1.5 * sweep * v.vibe + (1.0 - v.vibe));
                    let t = (PI * hz / r).tan();
                    let c = (t - 1.0) / (t + 1.0);
                    let out = c * z + self.vibe_x[s][st] - c * self.vibe_y[s][st];
                    self.vibe_x[s][st] = z;
                    self.vibe_y[s][st] = out;
                    z = out;
                }
                lr[s] = y * (1.0 - 0.5 * v.vibe) + z * 0.5 * v.vibe;
            }
        }
        // --- the echo (darkened repeats) and a small room
        let n = self.echo.len();
        let d = ((v.echo_ms / 1000.0 * r) as usize).clamp(1, n - 1);
        let rep = self.echo[(self.echo_at + n - d) % n];
        self.echo_lp += coef(2800.0, r) * (rep - self.echo_lp);
        self.echo[self.echo_at] = (lr[0] + lr[1]) * 0.5 + self.echo_lp * v.echo_back;
        self.echo_at = (self.echo_at + 1) % n;
        let into = ((lr[0] + lr[1]) * 0.5 + self.echo_lp * v.echo) * 0.02 * v.room;
        let mut out = [0.0f32; 2];
        for s in 0..2 {
            let mut w: f32 = self.combs[s].iter_mut().map(|c| c.next(into, 0.8, 0.3)).sum();
            for ap in self.alls[s].iter_mut() { w = ap.next(w); }
            out[s] = lr[s] + w + self.echo_lp * v.echo * if s == 0 { 1.0 } else { 0.8 };
        }
        let t = 10f32.powf(TRIM_DB[self.kind] / 20.0);
        (soft(out[0] * t), soft(out[1] * t))
    }
}

#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped. One engine plays every guitar picked, layered.
pub struct Guitar {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

/// The mix out of this computer: 0 the FM-1 plain, 100 the guitars only (the default), between a blend.
pub static MIX: AtomicU32 = AtomicU32::new(100);

/// How loud the FM-1's USB sound is coming in (peak of the last block, f32 bits): Mute FM-1's safety looks at it.
pub static IN_PEAK: AtomicU32 = AtomicU32::new(0);

/// Which guitars are picked (any number at once: B.B. and George together, say).
pub static PICKED: [AtomicBool; KINDS] = [const { AtomicBool::new(false) }; KINDS];
static RUNNING: AtomicBool = AtomicBool::new(false);

/// That guitar (an index into NAMES) is playing now.
pub fn is_on(kind: usize) -> bool {
    RUNNING.load(Ordering::Relaxed) && PICKED[kind].load(Ordering::Relaxed)
}
/// The guitars playing now, by name ("B.B. + George").
pub fn label() -> Option<String> {
    let on: Vec<&str> = (0..KINDS).filter(|&k| is_on(k)).map(|k| NAMES[k]).collect();
    (!on.is_empty()).then(|| on.join(" + "))
}

impl Drop for Guitar {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        RUNNING.store(false, Ordering::Relaxed);
    }
}

/// Every guitar's rig, made when it's first picked and started fresh each time it's picked again.
pub struct Rigs {
    rate: f32,
    rigs: Vec<Option<Rig>>,
    was: [bool; KINDS],
}
impl Rigs {
    pub fn new(rate: f32) -> Rigs { Rigs { rate, rigs: (0..KINDS).map(|_| None).collect(), was: [false; KINDS] } }
    /// One sample through every picked guitar, mixed (a little quieter as more play, so the sum stays clean).
    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let (mut l, mut r, mut n) = (0.0, 0.0, 0);
        for k in 0..KINDS {
            let on = PICKED[k].load(Ordering::Relaxed);
            if on && !self.was[k] {
                self.rigs[k] = Some(Rig::new(k, self.rate));
            }
            self.was[k] = on;
            if on {
                if let Some(g) = self.rigs[k].as_mut() {
                    let (a, b) = g.next(x);
                    let lv = level(k);
                    l += a * lv;
                    r += b * lv;
                    n += 1;
                }
            }
        }
        if n > 1 {
            let m = 1.0 / (n as f32).sqrt();
            l *= m;
            r *= m;
        }
        // the FM-1 plain, mixed in as MIX comes down (equal-power, so the middle isn't a dip)
        let mix = MIX.load(Ordering::Relaxed).min(100) as f32 / 100.0;
        let (wet, dry) = if mix >= 1.0 { (1.0, 0.0) } else { ((mix * PI / 2.0).sin(), (mix * PI / 2.0).cos()) };
        let plain = x * 0.9;
        (soft(l * wet + plain * dry), soft(r * wet + plain * dry))
    }
}

fn take<T: Copy>(cab: &Mutex<Rigs>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut c), Ok(mut p)) = (cab.lock(), pipe.lock()) else { return };
    let mut peak = 0.0f32;
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        peak = peak.max(mono.abs());
        p.q.push_back(c.next(mono));
    }
    IN_PEAK.store(peak.to_bits(), Ordering::Relaxed);
    // never more than ~200 ms behind (the output stopped or runs slow): drop the oldest
    let most = (c.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Guitar {
    /// Starts the guitar engine (it plays whichever guitars are PICKED); none (with why) when the FM-1 sends no sound
    /// to this computer or there's nowhere to play.
    pub fn start() -> Result<Guitar, &'static str> {
        let host = cpal::default_host();
        let device = host
            .input_devices()
            .ok()
            .and_then(|mut d| d.find(|d| d.name().is_ok_and(|n| crate::scope::is_fm1(&n))))
            .ok_or("This FM-1 sends no sound to this computer over USB")?;
        let out = crate::mellotron::output().ok_or("No sound output on this computer")?;
        let ic = device.default_input_config().map_err(|_| "Can't hear the FM-1's USB sound")?;
        let oc = out.default_output_config().map_err(|_| "Can't open this computer's sound")?;
        let (in_rate, in_ch) = (ic.sample_rate().0 as f32, ic.channels() as usize);
        let (out_rate, out_ch) = (oc.sample_rate().0 as f32, oc.channels() as usize);
        let cab = Arc::new(Mutex::new(Rigs::new(in_rate)));
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let (c, p) = (cab.clone(), pipe.clone());
        let icfg = ic.config();
        let input = match ic.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(&icfg, move |d: &[f32], _: &_| take(&c, &p, d, in_ch, |s| s), |_| {}, None),
            cpal::SampleFormat::I16 => device.build_input_stream(&icfg, move |d: &[i16], _: &_| take(&c, &p, d, in_ch, |s| s as f32 / 32768.0), |_| {}, None),
            cpal::SampleFormat::I32 => device.build_input_stream(&icfg, move |d: &[i32], _: &_| take(&c, &p, d, in_ch, |s| s as f32 / 2147483648.0), |_| {}, None),
            _ => return Err("The FM-1's USB sound is in a format this can't read"),
        }
        .map_err(|_| "Can't hear the FM-1's USB sound (is the microphone allowed?)")?;
        // the output reads the pairs at the FM-1's rate (linear), ~10 ms in hand so the clocks' drift never runs it dry
        let step = in_rate / out_rate;
        let hand = in_rate * 0.010;
        let p = pipe.clone();
        let fill = move |frames: usize, put: &mut dyn FnMut(usize, f32, f32)| {
            let Ok(mut p) = p.lock() else { return };
            let lv = 1.0;
            for i in 0..frames {
                let have = p.q.len() as f32 - p.pos;
                let (l, r) = if have < 2.0 {
                    (0.0, 0.0)
                } else {
                    let speed = step * (1.0 + ((have - hand) / hand * 0.002).clamp(-0.005, 0.005));
                    let j = p.pos.floor() as usize;
                    let f = p.pos - p.pos.floor();
                    let (a, b) = (p.q[j], p.q[j + 1]);
                    p.pos += speed;
                    let gone = (p.pos.floor() as usize).min(p.q.len());
                    p.q.drain(..gone);
                    p.pos -= gone as f32;
                    ((a.0 + (b.0 - a.0) * f) * lv, (a.1 + (b.1 - a.1) * f) * lv)
                };
                put(i, l, r);
            }
        };
        let ocfg = oc.config();
        let output = match oc.sample_format() {
            cpal::SampleFormat::F32 => out.build_output_stream(
                &ocfg,
                move |d: &mut [f32], _: &_| {
                    let n = d.len() / out_ch.max(1);
                    fill(n, &mut |i, l, r| {
                        for c in 0..out_ch {
                            d[i * out_ch + c] = if out_ch == 1 { (l + r) * 0.5 } else if c % 2 == 0 { l } else { r };
                        }
                    });
                },
                |_| {},
                None,
            ),
            cpal::SampleFormat::I16 => out.build_output_stream(
                &ocfg,
                move |d: &mut [i16], _: &_| {
                    let n = d.len() / out_ch.max(1);
                    fill(n, &mut |i, l, r| {
                        for c in 0..out_ch {
                            let v = if out_ch == 1 { (l + r) * 0.5 } else if c % 2 == 0 { l } else { r };
                            d[i * out_ch + c] = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
                        }
                    });
                },
                |_| {},
                None,
            ),
            _ => return Err("This computer's sound is in a format this can't write"),
        }
        .map_err(|_| "Can't open this computer's sound")?;
        input.play().map_err(|_| "Can't hear the FM-1's USB sound")?;
        output.play().map_err(|_| "Can't open this computer's sound")?;
        RUNNING.store(true, Ordering::Relaxed);
        Ok(Guitar { _input: input, _output: output })
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    static TURN: Mutex<()> = Mutex::new(());
    pub(super) fn turn() -> std::sync::MutexGuard<'static, ()> { TURN.lock().unwrap_or_else(|e| e.into_inner()) }

    fn run(kind: usize, hz: f32, amp: f32, secs: f32) -> Vec<(f32, f32)> {
        let mut g = Rig::new(kind, 48000.0);
        let n = (48000.0 * secs) as usize;
        (0..n).map(|i| g.next(amp * (TAU * hz * i as f32 / 48000.0).sin())).collect()
    }
    fn mag(v: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for (i, x) in v.iter().enumerate() {
            let ph = TAU * hz * i as f32 / 48000.0;
            re += x * ph.cos(); im += x * ph.sin();
        }
        (re * re + im * im).sqrt()
    }
    fn reset() { for k in 0..KINDS { for (a, x) in SLIDERS[k].iter().zip(DEFAULTS[k]) { a.store(x, Ordering::Relaxed); } } }

    #[test]
    fn every_guitar_stays_finite_and_under_full_scale() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for k in 0..KINDS {
            for set in [[0u32, 0, 0, 0], [100, 100, 100, 100], DEFAULTS[k][..4].try_into().unwrap()] {
                for (a, x) in SLIDERS[k].iter().zip(set) { a.store(x, Ordering::Relaxed); }
                for amp in [0.02, 0.3, 1.0] {
                    let out = run(k, 330.0, amp, 1.0);
                    assert!(out.iter().all(|(l, r)| l.is_finite() && r.is_finite() && l.abs() < 0.96 && r.abs() < 0.96), "{k} {set:?} {amp}");
                    let peak = out[24000..].iter().fold(0.0f32, |m, (l, _)| m.max(l.abs()));
                    assert!(peak > 0.015, "{k} {set:?} {amp}: too quiet {peak}"); // (a quiet note, clean: quiet is right)
                }
            }
        }
        reset();
    }

    #[test]
    fn silence_stays_silent() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        for k in 0..KINDS {
            let mut g = Rig::new(k, 48000.0);
            let mut seed = 1u32;
            let tail: f32 = (0..48000).map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let hiss = ((seed >> 9) as f32 / 8388608.0 - 1.0) * 0.0005; // a quiet hiss, under the gate
                g.next(hiss).0.abs()
            }).skip(24000).fold(0.0, f32::max);
            assert!(tail < 0.01, "{k}: {tail}");
        }
    }

    #[test]
    fn fuzz_adds_harmonics_and_the_octavia_an_octave() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let set = |v: [u32; 4]| for (a, x) in SLIDERS[0].iter().zip(v) { a.store(x, Ordering::Relaxed); };
        set([0, 0, 0, 0]);
        let clean: Vec<f32> = run(0, 300.0, 0.3, 0.6)[9600..].iter().map(|p| p.0).collect();
        set([100, 0, 0, 0]);
        let fuzz: Vec<f32> = run(0, 300.0, 0.3, 0.6)[9600..].iter().map(|p| p.0).collect();
        let h = |v: &[f32]| (mag(v, 900.0) + mag(v, 1500.0)) / mag(v, 300.0);
        assert!(h(&fuzz) > h(&clean) * 1.5, "clean {} fuzz {}", h(&clean), h(&fuzz));
        set([0, 100, 0, 0]);
        let oct: Vec<f32> = run(0, 300.0, 0.3, 0.6)[9600..].iter().map(|p| p.0).collect();
        assert!(mag(&oct, 600.0) / mag(&oct, 300.0) > 2.0 * mag(&clean, 600.0) / mag(&clean, 300.0), "octave");
        reset();
    }

    #[test]
    fn the_three_sound_different() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let v: Vec<Vec<f32>> = (0..KINDS).map(|k| run(k, 440.0, 0.3, 0.5)[12000..].iter().map(|p| p.0).collect()).collect();
        for a in 0..KINDS { for b in a + 1..KINDS {
            let d: f32 = v[a].iter().zip(&v[b]).map(|(x, y)| (x - y).abs()).sum::<f32>() / v[a].len() as f32;
            assert!(d > 0.01, "{a} vs {b}: {d}");
        } }
    }
}

#[cfg(test)]
mod offline {
    /// How loud each guitar is at its defaults (a 330 Hz tone at 0.3): cargo test --release guitar_loudness -- --ignored --nocapture
    #[test]
    #[ignore]
    fn guitar_loudness() {
        use std::f32::consts::TAU;
        for k in 0..super::KINDS {
            let mut g = super::Rig::new(k, 48000.0);
            let v: Vec<f32> = (0..96000).map(|i| g.next(0.3 * (TAU * 330.0 * i as f32 / 48000.0).sin()).0).skip(48000).collect();
            let rms = (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
            eprintln!("{} {:.1} dB", super::NAMES[k], 20.0 * rms.log10());
        }
    }

    /// GUITAR_IN raw f32le mono 48 kHz through one guitar (GUITAR_KIND 0 Jimmy, 1 Carlos, 2 Jeff), to GUITAR_OUT
    /// f32le stereo. GUITAR_SET "a b c d" (percent). cargo test --release offline_guitar -- --ignored
    #[test]
    #[ignore]
    fn offline_guitar() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("GUITAR_IN").unwrap(), std::env::var("GUITAR_OUT").unwrap());
        let kind: usize = std::env::var("GUITAR_KIND").unwrap().parse().unwrap();
        if let Ok(set) = std::env::var("GUITAR_SET") {
            for (a, x) in super::SLIDERS[kind].iter().zip(set.split_whitespace().filter_map(|x| x.parse::<u32>().ok())) {
                a.store(x, Ordering::Relaxed);
            }
        }
        let raw = std::fs::read(i).unwrap();
        let mut d = super::Rig::new(kind, 48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for b in raw.chunks_exact(4) {
            let (l, r) = d.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

#[cfg(test)]
mod layering {
    use super::*;
    #[test]
    fn two_guitars_at_once_stay_clean() {
        let _t = super::tests::turn();
        let mut r = Rigs::new(48000.0);
        for k in 0..KINDS { PICKED[k].store(k == 12 || k == 3, Ordering::Relaxed); }
        let out: Vec<(f32, f32)> = (0..48000).map(|i| r.next(0.3 * (TAU * 330.0 * i as f32 / 48000.0).sin())).collect();
        for k in 0..KINDS { PICKED[k].store(false, Ordering::Relaxed); }
        assert!(out.iter().all(|(l, r)| l.is_finite() && l.abs() < 0.96 && r.abs() < 0.96));
        assert!(out[24000..].iter().fold(0.0f32, |m, (l, _)| m.max(l.abs())) > 0.1);
        let none: f32 = (0..4800).map(|_| r.next(0.3).0.abs()).sum();
        assert_eq!(none, 0.0, "nothing picked, guitars only: nothing heard");
        MIX.store(0, Ordering::Relaxed);
        PICKED[12].store(true, Ordering::Relaxed);
        let plain: Vec<f32> = (0..4800).map(|i| r.next(0.3 * (TAU * 330.0 * i as f32 / 48000.0).sin()).0).collect();
        PICKED[12].store(false, Ordering::Relaxed);
        MIX.store(100, Ordering::Relaxed);
        let want = 0.27 * (TAU * 330.0 * 4000.0 / 48000.0).sin();
        assert!((plain[4000] - want).abs() < 0.02, "mix at 0: the FM-1 plain ({} vs {want})", plain[4000]);
    }
}

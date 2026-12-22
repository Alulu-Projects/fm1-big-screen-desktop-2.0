//! Studio Brass: a brass section with eight big knobs, inspired by Arturia Analog Lab's "Abbey Road Brass" (its Brass
//! & Winds instrument). The players are Rich's hi-res brass (GeneralUser GS: trumpets, trombones, French horns,
//! a brass section), layered; the knobs shape them as that panel does:
//! BRIGHTNESS how bright (a tone control), TIMBRE mellow horns <-> bright trumpets, TIME how slowly each phrase swells
//! in, MOVEMENT vibrato, then CHORUS, PHASER, DELAY and REVERB mixes, and a three-band master EQ and level.
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicU32, Ordering};

pub const ID: &str = "brass";

/// The knobs (0..100), in the panel's order, and where they start (the preset's own settings).
pub static KNOBS: [AtomicU32; 12] = [
    AtomicU32::new(55), // Brightness
    AtomicU32::new(35), // Timbre
    AtomicU32::new(30), // Time
    AtomicU32::new(20), // Movement
    AtomicU32::new(25), // Chorus Mix
    AtomicU32::new(10), // Phaser Mix
    AtomicU32::new(15), // Delay Volume
    AtomicU32::new(35), // Reverb Volume
    AtomicU32::new(50), // Master Bass
    AtomicU32::new(50), // Master Mid
    AtomicU32::new(50), // Master Treble
    AtomicU32::new(80), // Master
];
pub const DEFAULTS: [u32; 12] = [55, 35, 30, 20, 25, 10, 15, 35, 50, 50, 50, 80];
pub const NAMES: [&str; 12] = ["Brightness", "Timbre", "Time", "Movement", "Chorus Mix", "Phaser Mix", "Delay Volume", "Reverb Volume", "Master Bass", "Master Mid", "Master Treble", "Master"];
pub const TIPS: [&str; 12] = [
    "How bright the brass is: dark and round, or bright and brassy",
    "Mellow French horns, or bright trumpets in front",
    "How slowly each phrase swells in (0: straight in)",
    "Vibrato: the players' pitch moving gently",
    "Chorus: more players, a little out of step",
    "Phaser: a slow sweep through the sound",
    "Echoes, in time and fading",
    "The hall around the section",
    "The master low end",
    "The master middle",
    "The master top",
    "How loud it all is",
];

fn k(i: usize) -> f32 {
    KNOBS[i].load(Ordering::Relaxed).min(100) as f32 / 100.0
}

/// The layers: (General MIDI program, which end of Timbre it belongs to: 0 horns, 1 trumpets, 0.5 both).
const LAYERS: [(u8, f32); 4] = [(60, 0.0), (61, 0.5), (57, 0.5), (56, 1.0)];

fn coef(hz: f32, rate: f32) -> f32 {
    1.0 - (-TAU * hz / rate).exp()
}

struct Line {
    buf: Vec<f32>,
    at: usize,
}
impl Line {
    fn new(n: usize) -> Line { Line { buf: vec![0.0; n.max(4)], at: 0 } }
    fn push(&mut self, x: f32) { self.buf[self.at] = x; self.at = (self.at + 1) % self.buf.len(); }
    fn read(&self, back: f32) -> f32 {
        let n = self.buf.len();
        let back = back.clamp(1.0, (n - 2) as f32);
        let pos = self.at as f32 + n as f32 - back;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        self.buf[i % n] + (self.buf[(i + 1) % n] - self.buf[i % n]) * f
    }
}

struct Comb { buf: Vec<f32>, at: usize, lp: f32 }
struct Allpass { buf: Vec<f32>, at: usize }

pub struct Brass {
    rate: f32,
    synth: rustysynth::Synthesizer,
    held: Vec<u8>,
    left: Vec<f32>,
    right: Vec<f32>,
    timbre_sent: f32,
    t: f32,
    swell: f32,
    // tone and EQ
    tone_lp: f32,
    eq_low: f32,
    eq_high_lp: f32,
    // effects
    chorus: Line,
    phaser: [f32; 8],
    echo: Line,
    combs: Vec<Comb>,
    alls: Vec<Allpass>,
}

impl Brass {
    /// None until Rich (GeneralUser GS) is downloaded.
    pub fn new(rate: u32) -> Option<Brass> {
        let mut settings = rustysynth::SynthesizerSettings::new(rate as i32);
        settings.maximum_polyphony = 64;
        let mut synth = rustysynth::Synthesizer::new(&crate::rich::font()?, &settings).ok()?;
        for (ch, (p, _)) in LAYERS.iter().enumerate() {
            synth.process_midi_message(ch as i32, 0xC0, *p as i32, 0);
            synth.process_midi_message(ch as i32, 0xB0, 91, 0);   // our own hall, not the font's
            let pan = [52, 70, 60, 76][ch];
            synth.process_midi_message(ch as i32, 0xB0, 10, pan);
        }
        let r = rate as f32;
        let kk = r / 44100.0 * 1.3;
        Some(Brass {
            rate: r,
            synth,
            held: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
            timbre_sent: -1.0,
            t: 0.0,
            swell: 1.0,
            tone_lp: 0.0,
            eq_low: 0.0,
            eq_high_lp: 0.0,
            chorus: Line::new((r * 0.04) as usize),
            phaser: [0.0; 8],
            echo: Line::new((r * 0.8) as usize),
            combs: [1116.0, 1188.0, 1277.0, 1356.0, 1422.0, 1491.0, 1557.0, 1617.0].iter().map(|&n| Comb { buf: vec![0.0; (n * kk) as usize], at: 0, lp: 0.0 }).collect(),
            alls: [556.0, 441.0, 341.0, 225.0].iter().map(|&n| Allpass { buf: vec![0.0; (n * kk) as usize], at: 0 }).collect(),
        })
    }

    /// Timbre: each layer's level, horns at one end, trumpets at the other.
    fn timbre(&mut self) {
        let t = k(1);
        if (t - self.timbre_sent).abs() < 0.01 {
            return;
        }
        self.timbre_sent = t;
        for (ch, (_, at)) in LAYERS.iter().enumerate() {
            let near = 1.0 - (t - at).abs();
            let vol = (0.25 + 0.75 * near.clamp(0.0, 1.0)) * 110.0;
            self.synth.process_midi_message(ch as i32, 0xB0, 7, vol as i32);
        }
    }

    pub fn note_on(&mut self, key: u8, vel: u8) {
        self.timbre();
        if self.held.is_empty() {
            self.swell = 0.0;          // a new phrase swells in (Time); notes added to a held one join it
        }
        self.held.retain(|&h| h != key);
        self.held.push(key);
        for ch in 0..LAYERS.len() {
            self.synth.note_on(ch as i32, key as i32, vel.max(1) as i32);
        }
    }

    pub fn note_off(&mut self, key: u8) {
        self.held.retain(|&h| h != key);
        for ch in 0..LAYERS.len() {
            self.synth.note_off(ch as i32, key as i32);
        }
    }

    pub fn all_off(&mut self) {
        self.synth.note_off_all(false);
        self.held.clear();
    }

    /// Added into `out` (mono), times `g`.
    pub fn render(&mut self, out: &mut [f32], g: f32) {
        self.timbre();
        let r = self.rate;
        // Movement: vibrato, by pitch bend once a block (about 5.5 Hz, up to ~25 cents)
        self.t += out.len() as f32 / r;
        let depth = k(3) * 25.0;
        let bend = 8192 + ((TAU * 5.5 * self.t).sin() * depth * 41.0) as i32;
        for ch in 0..LAYERS.len() {
            self.synth.process_midi_message(ch as i32, 0xE0, bend & 0x7f, (bend >> 7) & 0x7f);
        }
        self.left.resize(out.len(), 0.0);
        self.right.resize(out.len(), 0.0);
        self.synth.render(&mut self.left, &mut self.right);
        let (bright, time) = (k(0), k(2));
        let (cho, pha, dly, rev) = (k(4), k(5), k(6), k(7));
        let db = |v: f32| 10f32.powf((v - 0.5) * 24.0 / 20.0);      // EQ: -12..+12 dB
        let (gl, gm, gh) = (db(k(8)), db(k(9)), db(k(10)));
        let master = k(11) * 1.25;
        let tone_a = coef(1500.0 + 14000.0 * bright * bright, r);
        let swell_step = 1.0 / (time * 1.5 * r).max(1.0);
        let (la, ha) = (coef(200.0, r), coef(4000.0, r));
        let echo_back = 0.375 * r;
        for (i, o) in out.iter_mut().enumerate() {
            let mut x = (self.left[i] + self.right[i]) * 0.5 * 4.0;
            // Time: the phrase's swell
            self.swell = (self.swell + swell_step).min(1.0);
            x *= self.swell * self.swell;
            // Brightness
            self.tone_lp += tone_a * (x - self.tone_lp);
            x = self.tone_lp;
            // Chorus: a copy wandering 8..18 ms behind
            self.chorus.push(x);
            let cd = (0.013 + 0.005 * (TAU * 0.6 * (self.t + i as f32 / r)).sin()) * r;
            x = x * (1.0 - 0.35 * cho) + self.chorus.read(cd) * 0.7 * cho;
            // Phaser: four allpasses swept slowly
            let sweep = 0.5 + 0.5 * (TAU * 0.25 * (self.t + i as f32 / r)).sin();
            let fc = 300.0 + 2500.0 * sweep;
            let tn = (PI * fc / r).tan();
            let a = (tn - 1.0) / (tn + 1.0);
            let mut y = x;
            for s in 0..4 {
                let (xi, yi) = (self.phaser[s * 2], self.phaser[s * 2 + 1]);
                let out_s = a * y + xi - a * yi;
                self.phaser[s * 2] = y;
                self.phaser[s * 2 + 1] = out_s;
                y = out_s;
            }
            x = x * (1.0 - 0.5 * pha) + y * 0.5 * pha;
            // Delay: 375 ms echoes, fading
            let e = self.echo.read(echo_back);
            self.echo.push(x + e * 0.4);
            x += e * dly * 0.6;
            // Reverb: a hall
            let into = x * 0.018;
            let mut v = 0.0;
            for c in self.combs.iter_mut() {
                let yv = c.buf[c.at];
                c.lp = yv * 0.6 + c.lp * 0.4;
                c.buf[c.at] = into + c.lp * 0.87;
                c.at = (c.at + 1) % c.buf.len();
                v += yv;
            }
            for ap in self.alls.iter_mut() {
                let d = ap.buf[ap.at];
                ap.buf[ap.at] = v + d * 0.5;
                ap.at = (ap.at + 1) % ap.buf.len();
                v = d - v * 0.5;
            }
            x = x * (1.0 - 0.25 * rev) + v * rev;
            // Master EQ: low, mid and high bands, each with its own level
            self.eq_low += la * (x - self.eq_low);
            self.eq_high_lp += ha * (x - self.eq_high_lp);
            let (low, high) = (self.eq_low, x - self.eq_high_lp);
            let mid = x - low - high;
            x = low * gl + mid * gm + high * gh;
            *o += (x * master).clamp(-1.5, 1.5) * g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    static TURN: Mutex<()> = Mutex::new(());

    fn reset() {
        for (a, d) in KNOBS.iter().zip(DEFAULTS) {
            a.store(d, Ordering::Relaxed);
        }
    }

    fn play(b: &mut Brass, secs: f32) -> Vec<f32> {
        b.note_on(60, 100);
        let mut v = vec![0.0f32; (48000.0 * secs) as usize];
        for c in v.chunks_mut(512) {
            b.render(c, 1.0);
        }
        b.note_off(60);
        v
    }

    #[test]
    fn it_plays_and_the_knobs_do_what_they_say() {
        if !crate::rich::downloaded() {
            return;
        }
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let rms = |v: &[f32]| (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt();
        let v = play(&mut Brass::new(48000).unwrap(), 1.5);
        let peak = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05 && peak <= 1.5, "peak {peak}");
        // Time: slow, and the first 0.2 s are much quieter than with Time at 0
        KNOBS[2].store(100, Ordering::Relaxed);
        let slow = play(&mut Brass::new(48000).unwrap(), 1.5);
        KNOBS[2].store(0, Ordering::Relaxed);
        let fast = play(&mut Brass::new(48000).unwrap(), 1.5);
        assert!(rms(&slow[..9600]) < rms(&fast[..9600]) * 0.5, "Time swells");
        // Master at 0: silence
        KNOBS[11].store(0, Ordering::Relaxed);
        let none = play(&mut Brass::new(48000).unwrap(), 0.5);
        assert!(none.iter().all(|x| x.abs() < 1e-6));
        reset();
    }
}

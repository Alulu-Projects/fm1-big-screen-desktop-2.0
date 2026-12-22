//! BBD Resonator: a 6-voice sound inspired by the Morphor ECHON 6 (an analog polysynth whose voices ring a
//! bucket-brigade delay line). Each voice: an exciter (a burst of noise, a saw or a pulse, with its own short
//! envelope) feeds a delay line one period of the note long; what comes out is fed back through a BBD's darkening
//! (its anti-alias and reconstruction filters), a little grit (soft saturation, as BBD chips do when driven) and a
//! touch of clock hiss, so it rings like a string, a pipe or a struck bar. Plays what the FM-1's keys and a
//! keyboard play, out of this computer's sound, like the Mellotron sounds.
use std::f32::consts::PI;
use std::sync::atomic::{AtomicU8, Ordering};

pub const ID: &str = "bbd";
pub const VOICES: usize = 6;

#[derive(Clone, Copy)]
pub struct Preset {
    pub name: &'static str,
    /// 0 noise, 1 saw, 2 pulse
    pub exciter: u8,
    /// how long the exciter sounds (s); a held one (bowed, blown) keeps going while the key is down
    pub burst: f32,
    pub held: bool,
    /// feedback: how long it rings (0..1)
    pub feedback: f32,
    /// BBD darkening: the loop's low-pass (Hz)
    pub tone: f32,
    /// grit: drive into the loop's soft saturation
    pub grit: f32,
    /// clock hiss level
    pub hiss: f32,
    /// evens out the loudness between presets
    pub level: f32,
}

pub const PRESETS: [Preset; 5] = [
    Preset { name: "Pluck", exciter: 0, burst: 0.012, held: false, feedback: 0.996, tone: 6000.0, grit: 1.2, hiss: 0.0006, level: 1.0 },
    Preset { name: "Airy Flute", exciter: 0, burst: 0.0, held: true, feedback: 0.985, tone: 3500.0, grit: 1.0, hiss: 0.002, level: 3.0 },
    Preset { name: "Bowed Strings", exciter: 1, burst: 0.0, held: true, feedback: 0.99, tone: 4500.0, grit: 1.4, hiss: 0.0008, level: 0.5 },
    Preset { name: "Struck Bar", exciter: 2, burst: 0.004, held: false, feedback: 0.992, tone: 9000.0, grit: 1.1, hiss: 0.0004, level: 1.0 },
    Preset { name: "Dark Drone", exciter: 1, burst: 0.0, held: true, feedback: 0.998, tone: 1800.0, grit: 2.2, hiss: 0.0015, level: 1.4 },
];

/// The preset playing (picked in the Sound menu).
pub static PRESET: AtomicU8 = AtomicU8::new(0);

pub fn preset() -> Preset {
    PRESETS[PRESET.load(Ordering::Relaxed) as usize % PRESETS.len()]
}

struct Voice {
    note: u8,
    line: Vec<f32>,
    pos: usize,
    /// fractional part of the period (an all-pass keeps the tuning true)
    ap_c: f32,
    ap_x: f32,
    ap_y: f32,
    lp: f32,
    lp2: f32,
    age: usize,
    held: bool,
    released: usize,
    vel: f32,
    phase: f32,
    inc: f32,
    seed: u32,
    env: f32,
}

pub struct Bbd {
    rate: f32,
    voices: Vec<Voice>,
    seed: u32,
}

impl Bbd {
    pub fn new(rate: f32) -> Bbd {
        Bbd { rate, voices: Vec::new(), seed: 0x9e37_79b9 }
    }

    pub fn note_on(&mut self, note: u8, vel: u8) {
        self.voices.retain(|v| v.note != note);
        if self.voices.len() >= VOICES {
            self.voices.remove(0);                  // six voices, like the ECHON 6: the oldest gives way
        }
        let f = 440.0 * 2f32.powf((note as f32 - 69.0) / 12.0);
        let period = self.rate / f - 0.5;           // (the loop's filters add about half a sample)
        let n = period.floor().max(2.0) as usize;
        let frac = period - n as f32;
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.voices.push(Voice {
            note,
            line: vec![0.0; n],
            pos: 0,
            ap_c: (1.0 - frac) / (1.0 + frac),
            ap_x: 0.0,
            ap_y: 0.0,
            lp: 0.0,
            lp2: 0.0,
            age: 0,
            held: true,
            released: 0,
            vel: (vel as f32 / 127.0).powf(0.7),
            phase: 0.0,
            inc: f / self.rate,
            seed: self.seed | 1,
            env: 0.0,
        });
    }

    pub fn note_off(&mut self, note: u8) {
        for v in self.voices.iter_mut().filter(|v| v.note == note && v.held) {
            v.held = false;
        }
    }

    pub fn all_off(&mut self) {
        self.voices.iter_mut().for_each(|v| v.held = false);
    }

    /// Added into `out` (mono), times `g`.
    pub fn render(&mut self, out: &mut [f32], g: f32) {
        let p = preset();
        let rate = self.rate;
        let a = 1.0 - (-2.0 * PI * p.tone / rate).exp();       // the BBD's darkening, two poles
        let burst = (p.burst * rate) as usize;
        let rel = (0.25 * rate) as usize;
        self.voices.retain_mut(|v| {
            for o in out.iter_mut() {
                // the exciter
                v.seed ^= v.seed << 13;
                v.seed ^= v.seed >> 17;
                v.seed ^= v.seed << 5;
                let noise = (v.seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
                let sounding = if p.held { v.held } else { v.age < burst };
                let target = if sounding { 1.0 } else { 0.0 };
                v.env += (target - v.env) * if p.held { 0.002 } else { 0.5 };
                v.phase = (v.phase + v.inc).fract();
                let src = match p.exciter {
                    1 => 2.0 * v.phase - 1.0,
                    2 => if v.phase < 0.3 { 1.0 } else { -0.43 },
                    _ => noise,
                };
                let drive = if p.held { 0.06 } else { 0.9 };
                let x = src * v.env * v.vel * drive;
                // the loop: delay line, fractional all-pass, darkening, grit, hiss
                let out_s = v.line[v.pos];
                let y = v.ap_c * (out_s - v.ap_y) + v.ap_x;
                v.ap_x = out_s;
                v.ap_y = y;
                v.lp += a * (y - v.lp);
                v.lp2 += a * (v.lp - v.lp2);
                let fb = if v.held || !p.held { p.feedback } else { p.feedback * 0.97 };
                let fb = if !v.held { fb.min(0.985) } else { fb };
                let sat = (v.lp2 * p.grit).tanh() / p.grit;
                let hiss = if v.held || v.env > 0.01 { p.hiss } else { 0.0 }; // the clock hiss stops with the note
                v.line[v.pos] = x + sat * fb + noise * hiss;
                v.pos = (v.pos + 1) % v.line.len();
                *o += out_s * g * 0.5 * p.level;
                v.age += 1;
                if !v.held {
                    v.released += 1;
                }
            }
            // gone once let go and quiet
            !(v.released > rel && v.line.iter().fold(0.0f32, |m, x| m.max(x.abs())) < 1e-4)
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    /// The tests share PRESET: they take turns.
    pub(crate) static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn play(preset: u8, note: u8, secs: f32) -> Vec<f32> {
        PRESET.store(preset, Ordering::Relaxed);
        let rate = 48000.0;
        let mut b = Bbd::new(rate);
        b.note_on(note, 100);
        let mut out = vec![0.0; (rate * secs) as usize];
        b.render(&mut out, 1.0);
        out
    }

    #[test]
    fn pluck_rings_in_tune_and_dies_away() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let rate = 48000.0;
        let v = play(0, 57, 1.5); // A3, 220 Hz
        // its pitch: zero crossings over a quarter second after the attack
        let seg = &v[(0.3 * rate) as usize..(0.55 * rate) as usize];
        let ac = |lag: usize| seg.iter().zip(&seg[lag..]).map(|(a, b)| a * b).sum::<f32>();
        let lag = (100..400).max_by(|&a, &b| ac(a).partial_cmp(&ac(b)).unwrap()).unwrap();
        let f = rate / lag as f32;
        assert!((f - 220.0).abs() < 4.0, "{f} Hz");
        let e = |a: f32, b: f32| v[(a * rate) as usize..(b * rate) as usize].iter().map(|x| x * x).sum::<f32>();
        assert!(e(0.0, 0.2) > e(1.2, 1.4) * 4.0, "it dies away");
        assert!(v.iter().all(|x| x.is_finite() && x.abs() < 2.0));
    }

    #[test]
    fn six_voices_at_most() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        PRESET.store(0, Ordering::Relaxed);
        let mut b = Bbd::new(48000.0);
        for n in 60..70 {
            b.note_on(n, 100);
        }
        assert_eq!(b.voices.len(), VOICES);
    }

    #[test]
    fn held_flute_keeps_sounding_then_stops() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        PRESET.store(1, Ordering::Relaxed);
        let rate = 48000.0;
        let mut b = Bbd::new(rate);
        b.note_on(69, 100);
        let mut out = vec![0.0; rate as usize];
        b.render(&mut out, 1.0);
        let late = out[(0.8 * rate) as usize..].iter().map(|x| x * x).sum::<f32>();
        assert!(late > 1e-4, "still sounding while held");
        b.note_off(69);
        let mut tail = vec![0.0; (2.0 * rate) as usize];
        b.render(&mut tail, 1.0);
        assert!(b.voices.is_empty(), "gone after letting go");
    }
}

#[cfg(test)]
mod demo {
    use super::*;
    /// Writes each preset playing a little phrase to $BBD_DEMO/<n>.wav (cargo test bbd_demo -- --ignored)
    #[test]
    #[ignore]
    fn bbd_demo() {
        let _t = super::tests::TURN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::var("BBD_DEMO").unwrap();
        let rate = 48000u32;
        for (i, p) in PRESETS.iter().enumerate() {
            PRESET.store(i as u8, Ordering::Relaxed);
            let mut b = Bbd::new(rate as f32);
            let mut out = Vec::new();
            let notes: &[(&[u8], f32)] = &[(&[48], 0.6), (&[55], 0.6), (&[60, 64, 67], 1.6), (&[72], 0.8)];
            for (chord, secs) in notes {
                for &n in *chord { b.note_on(n, 100); }
                let mut buf = vec![0.0f32; (rate as f32 * secs * 0.8) as usize];
                b.render(&mut buf, 0.6);
                out.extend(buf);
                for &n in *chord { b.note_off(n); }
                let mut buf = vec![0.0f32; (rate as f32 * secs * 0.2) as usize];
                b.render(&mut buf, 0.6);
                out.extend(buf);
            }
            let mut buf = vec![0.0f32; rate as usize * 2];
            b.render(&mut buf, 0.6);
            out.extend(buf);
            let bytes: Vec<u8> = out.iter().flat_map(|s| s.to_le_bytes()).collect();
            std::fs::write(format!("{dir}/{i}.f32"), bytes).unwrap();
            println!("{} {}", i, p.name);
        }
    }
}

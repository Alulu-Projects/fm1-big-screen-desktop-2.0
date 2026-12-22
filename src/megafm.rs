//! MegaFM: the Sega Genesis / Mega Drive sound, inspired by the Twisted Electrons MEGAfm (a synth built on two of the
//! console's YM2612 FM chips: 12 voices, 4 operators each, 8 ways to wire them). Like the chip: four sine operators,
//! each with its own envelope (attack, decay, sustain, release), the first one fed back into itself for grit, one of
//! the chip's 8 algorithms, and its famously "dirty" 9-bit output, with the small step around zero (the "ladder
//! effect") that gives Genesis music its edge. Plays what the FM-1's keys and a keyboard play, out of this computer.
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicU8, Ordering};

pub const ID: &str = "megafm";
/// Off for now (user, 2026-12-21: to look at later): hidden from the app.
pub const ENABLED: bool = false;

/// Two chips, six voices each.
pub const VOICES: usize = 12;

/// One operator: frequency ratio, level (how loud a carrier is, how deep a modulator bends), envelope.
#[derive(Clone, Copy)]
pub struct Op {
    pub ratio: f32,
    pub level: f32,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

const fn op(ratio: f32, level: f32, attack: f32, decay: f32, sustain: f32, release: f32) -> Op {
    Op { ratio, level, attack, decay, sustain, release }
}

#[derive(Clone, Copy)]
pub struct Patch {
    pub name: &'static str,
    /// The YM2612's algorithm, 0..7.
    pub algo: u8,
    /// Operator 1 fed back into itself (0..1).
    pub feedback: f32,
    pub ops: [Op; 4],
    /// Evens out the loudness between patches.
    pub level: f32,
}

pub const PATCHES: [Patch; 6] = [
    Patch { name: "Genesis Bass", algo: 0, feedback: 0.55, level: 0.45,
        ops: [op(1.0, 0.55, 0.001, 0.25, 0.3, 0.08), op(0.5, 0.45, 0.001, 0.3, 0.4, 0.08), op(1.0, 0.35, 0.001, 0.2, 0.5, 0.08), op(0.5, 1.0, 0.001, 0.6, 0.7, 0.08)] },
    Patch { name: "Brass Stab", algo: 4, feedback: 0.4, level: 0.55,
        ops: [op(1.0, 0.7, 0.03, 0.3, 0.6, 0.15), op(1.0, 1.0, 0.02, 0.4, 0.8, 0.15), op(1.0, 0.6, 0.04, 0.3, 0.6, 0.15), op(1.0, 0.9, 0.02, 0.4, 0.8, 0.15)] },
    Patch { name: "FM Piano", algo: 4, feedback: 0.1, level: 1.2,
        ops: [op(14.0, 0.25, 0.001, 0.15, 0.0, 0.2), op(1.0, 1.0, 0.001, 1.6, 0.0, 0.3), op(1.0, 0.45, 0.001, 0.9, 0.1, 0.2), op(1.0, 0.8, 0.001, 2.2, 0.0, 0.3)] },
    Patch { name: "Chip Lead", algo: 3, feedback: 0.7, level: 0.35,
        ops: [op(2.0, 0.4, 0.005, 0.2, 0.7, 0.1), op(1.0, 0.3, 0.005, 0.2, 0.8, 0.1), op(3.0, 0.2, 0.005, 0.2, 0.7, 0.1), op(1.0, 1.0, 0.005, 0.1, 0.9, 0.12)] },
    Patch { name: "Crystal Bell", algo: 4, feedback: 0.0, level: 1.0,
        ops: [op(3.5, 0.5, 0.001, 1.5, 0.0, 0.8), op(1.0, 1.0, 0.001, 2.5, 0.0, 1.0), op(7.0, 0.3, 0.001, 0.8, 0.0, 0.6), op(2.0, 0.6, 0.001, 1.8, 0.0, 0.9)] },
    Patch { name: "Mega Strings", algo: 6, feedback: 0.3, level: 1.2,
        ops: [op(1.0, 0.3, 0.25, 0.5, 0.8, 0.5), op(1.002, 0.9, 0.3, 0.5, 0.9, 0.6), op(0.998, 0.8, 0.3, 0.5, 0.9, 0.6), op(2.0, 0.4, 0.35, 0.5, 0.8, 0.6)] },
];

/// The patch playing (picked in the Sound menu).
pub static PATCH: AtomicU8 = AtomicU8::new(0);

pub fn patch() -> Patch {
    PATCHES[PATCH.load(Ordering::Relaxed) as usize % PATCHES.len()]
}

/// Who modulates whom in each algorithm: for operator i (0..4), the operators feeding it; and which ones are heard.
const fn wiring(algo: u8) -> ([&'static [usize]; 4], &'static [usize]) {
    match algo {
        0 => ([&[], &[0], &[1], &[2]], &[3]),           // 1 > 2 > 3 > 4
        1 => ([&[], &[], &[0, 1], &[2]], &[3]),         // (1 + 2) > 3 > 4
        2 => ([&[], &[], &[1], &[0, 2]], &[3]),         // (1 + (2 > 3)) > 4
        3 => ([&[], &[0], &[], &[1, 2]], &[3]),         // ((1 > 2) + 3) > 4
        4 => ([&[], &[0], &[], &[2]], &[1, 3]),         // (1 > 2) + (3 > 4)
        5 => ([&[], &[0], &[0], &[0]], &[1, 2, 3]),     // 1 > (2, 3, 4)
        6 => ([&[], &[0], &[], &[]], &[1, 2, 3]),       // (1 > 2) + 3 + 4
        _ => ([&[], &[], &[], &[]], &[0, 1, 2, 3]),     // 1 + 2 + 3 + 4
    }
}

/// How far a modulator at full level bends its carrier's phase (radians), about the chip's range.
const DEPTH: f32 = 4.0 * PI;

#[derive(Clone, Copy, Default)]
struct OpState {
    phase: f32,
    env: f32,
    /// 0 attack, 1 decay/sustain, 2 release
    stage: u8,
}

struct Voice {
    note: u8,
    freq: f32,
    vel: f32,
    held: bool,
    ops: [OpState; 4],
    fb: [f32; 2],
}

pub struct MegaFm {
    rate: f32,
    voices: Vec<Voice>,
}

impl MegaFm {
    pub fn new(rate: f32) -> MegaFm {
        MegaFm { rate, voices: Vec::new() }
    }

    pub fn note_on(&mut self, note: u8, vel: u8) {
        self.voices.retain(|v| v.note != note);
        if self.voices.len() >= VOICES {
            self.voices.remove(0);
        }
        self.voices.push(Voice {
            note,
            freq: 440.0 * 2f32.powf((note as f32 - 69.0) / 12.0),
            vel: (vel as f32 / 127.0).powf(0.8),
            held: true,
            ops: [OpState::default(); 4],
            fb: [0.0; 2],
        });
    }

    pub fn note_off(&mut self, note: u8) {
        for v in self.voices.iter_mut().filter(|v| v.note == note && v.held) {
            v.held = false;
            v.ops.iter_mut().for_each(|o| o.stage = 2);
        }
    }

    pub fn all_off(&mut self) {
        for v in self.voices.iter_mut() {
            v.held = false;
            v.ops.iter_mut().for_each(|o| o.stage = 2);
        }
    }

    /// Added into `out` (mono), times `g`.
    pub fn render(&mut self, out: &mut [f32], g: f32) {
        let p = patch();
        let (feeds, heard) = wiring(p.algo);
        let rate = self.rate;
        // per-sample envelope rates
        let rates: Vec<(f32, f32, f32)> = p.ops.iter().map(|o| (1.0 / (o.attack.max(0.0005) * rate), (1.0 / (o.decay.max(0.001) * rate)) * 5.0, (1.0 / (o.release.max(0.001) * rate)) * 5.0)).collect();
        let carriers = heard.len() as f32;
        for o in out.iter_mut() {
            let mut mix = 0.0;
            for v in self.voices.iter_mut() {
                let mut outs = [0.0f32; 4];
                for i in 0..4 {
                    let spec = p.ops[i];
                    let st = &mut v.ops[i];
                    // the envelope: a straight attack, then an exponential fall to sustain, and on release to zero
                    match st.stage {
                        0 => {
                            st.env += rates[i].0;
                            if st.env >= 1.0 {
                                st.env = 1.0;
                                st.stage = 1;
                            }
                        }
                        1 => st.env += (spec.sustain - st.env) * rates[i].1,
                        _ => st.env -= st.env * rates[i].2,
                    }
                    let mut m: f32 = feeds[i].iter().map(|&k| outs[k]).sum::<f32>() * DEPTH;
                    if i == 0 {
                        m += (v.fb[0] + v.fb[1]) * 0.5 * p.feedback * PI;
                    }
                    let y = (st.phase * TAU + m).sin() * st.env * spec.level;
                    st.phase = (st.phase + v.freq * spec.ratio / rate).fract();
                    if i == 0 {
                        v.fb = [v.fb[1], y];
                    }
                    outs[i] = y;
                }
                mix += heard.iter().map(|&k| outs[k]).sum::<f32>() / carriers * v.vel;
            }
            // the chip's 9-bit output, with its little step around zero (the "ladder effect")
            let x = (mix * 0.35 * p.level).clamp(-1.0, 1.0);
            let q = (x * 255.0).round() / 255.0;
            let ladder = if q.abs() > 1e-6 { q.signum() * 1.5 / 255.0 } else { 0.0 };
            *o += (q + ladder * x.abs().min(0.05) * 20.0) * g;
        }
        // gone once let go and quiet
        self.voices.retain(|v| v.held || v.ops.iter().any(|o| o.env > 1e-4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    static TURN: Mutex<()> = Mutex::new(());

    fn play(patch: u8, note: u8, hold: f32, tail: f32) -> Vec<f32> {
        PATCH.store(patch, Ordering::Relaxed);
        let rate = 48000.0;
        let mut m = MegaFm::new(rate);
        m.note_on(note, 100);
        let mut a = vec![0.0; (rate * hold) as usize];
        m.render(&mut a, 1.0);
        m.note_off(note);
        let mut b = vec![0.0; (rate * tail) as usize];
        m.render(&mut b, 1.0);
        a.extend(b);
        a
    }

    #[test]
    fn every_patch_sounds_in_tune_and_stops() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let rate = 48000.0;
        for i in 0..PATCHES.len() {
            let v = play(i as u8, 57, 1.0, 3.0); // A3, 220 Hz
            let peak = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.05 && peak <= 1.0, "{}: peak {peak}", PATCHES[i].name);
            assert!(v.iter().all(|x| x.is_finite()));
            // its pitch: autocorrelation over the held part (a bell rings out of tune on purpose: skipped)
            if PATCHES[i].name != "Crystal Bell" {
                let seg = &v[(0.35 * rate) as usize..(0.6 * rate) as usize];
                let ac = |lag: usize| seg.iter().zip(&seg[lag..]).map(|(a, b)| a * b).sum::<f32>();
                let lag = (150..300).max_by(|&a, &b| ac(a).partial_cmp(&ac(b)).unwrap()).unwrap();
                let f = rate / lag as f32;
                assert!((f - 220.0).abs() < 6.0 || (f - 110.0).abs() < 4.0, "{}: {f} Hz", PATCHES[i].name);
            }
            let end = v[v.len() - 4800..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(end < 0.01, "{}: still {end} at the end", PATCHES[i].name);
        }
    }

    #[test]
    fn twelve_voices_at_most() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = MegaFm::new(48000.0);
        for n in 40..60 {
            m.note_on(n, 100);
        }
        assert_eq!(m.voices.len(), VOICES);
    }

    #[test]
    fn modulation_adds_overtones() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // the bass (four operators in a chain) is far brighter than a plain sine: count sign changes
        let v = play(0, 45, 0.5, 0.0);
        let crossings = v.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f32 / 0.5;
        assert!(crossings > 2.0 * 110.0 * 1.5, "{crossings}");
    }
}

#[cfg(test)]
mod demo {
    use super::*;
    /// Each patch playing a little phrase to $MEGA_DEMO/<n>.f32 (cargo test --release megafm_demo -- --ignored)
    #[test]
    #[ignore]
    fn megafm_demo() {
        let dir = std::env::var("MEGA_DEMO").unwrap();
        let rate = 48000.0;
        for i in 0..PATCHES.len() {
            PATCH.store(i as u8, Ordering::Relaxed);
            let mut m = MegaFm::new(rate);
            let mut out = Vec::new();
            let low = if i == 0 { 36 } else { 48 };
            let notes: [(&[u8], f32); 4] = [(&[low], 0.5), (&[low + 7], 0.5), (&[low + 12, low + 16, low + 19], 1.5), (&[low + 24], 0.8)];
            for (chord, secs) in notes {
                for &n in chord { m.note_on(n, 100); }
                let mut b = vec![0.0f32; (rate * secs * 0.8) as usize];
                m.render(&mut b, 0.8);
                out.extend(b);
                for &n in chord { m.note_off(n); }
                let mut b = vec![0.0f32; (rate * secs * 0.2) as usize];
                m.render(&mut b, 0.8);
                out.extend(b);
            }
            let mut b = vec![0.0f32; (rate * 1.5) as usize];
            m.render(&mut b, 0.8);
            out.extend(b);
            std::fs::write(format!("{dir}/{i}.f32"), out.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        }
    }
}

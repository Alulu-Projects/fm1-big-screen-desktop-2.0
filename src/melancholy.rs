//! Melancholy: the FM-1's sound made wistful, inspired by the FRAKnoise Melancholytron (a Mellotron-like instrument
//! whose knobs are named after feelings, not circuits). Any firmware: the FM-1's USB sound comes in (as Leslie's) and
//! comes out of this computer changed, with four feelings to turn:
//! NOSTALGIA an old tape machine: a slow wow and a quick flutter in the pitch, the top rolled off, a warm push;
//! FRAGILE the sound can't hold steady: its pitch wanders, and it fades a little now and then, like worn tape;
//! DISTANCE far away: a dark room around it, the sound itself further back and dimmer;
//! MEMORY an old record: hiss, and a crackle now and then.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Off for now (user, 2026-12-21: to look at later): hidden from the app.
pub const ENABLED: bool = false;

/// The sliders (percent): NOSTALGIA, FRAGILE, DISTANCE, MEMORY, LEVEL.
pub static NOSTALGIA: AtomicU32 = AtomicU32::new(60);
pub static FRAGILE: AtomicU32 = AtomicU32::new(35);
pub static DISTANCE: AtomicU32 = AtomicU32::new(40);
pub static MEMORY: AtomicU32 = AtomicU32::new(30);
pub static LEVEL: AtomicU32 = AtomicU32::new(100);
pub const DEFAULTS: [u32; 5] = [60, 35, 40, 30, 100];

fn pc(a: &AtomicU32) -> f32 { a.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed).min(150) as f32 / 100.0 }

/// The slowest wow and the flutter (turns a second), as on a tired cassette deck.
const WOW_HZ: f32 = 0.55;
const FLUTTER_HZ: f32 = 6.3;
/// The room: four damped combs and two allpasses a side (a small Freeverb), lengths at 44.1 kHz.
const COMBS: [f32; 4] = [1116.0, 1277.0, 1422.0, 1557.0];
const SPREAD: f32 = 23.0;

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

/// The whole effect at the FM-1's rate: one mono sample in, (left, right) out.
pub struct Mood {
    rate: f32,
    tape: Vec<f32>,
    at: usize,
    t: f32,
    wander: f32,
    wander_to: f32,
    fade: f32,
    fade_to: f32,
    tone: f32,
    seed: u32,
    hiss_lp: f32,
    crackle: f32,
    combs: [Vec<Comb>; 2],
    alls: [Vec<Allpass>; 2],
    pre: Vec<f32>,
    pre_at: usize,
}

impl Mood {
    pub fn new(rate: f32) -> Mood {
        let k = rate / 44100.0;
        let side = |off: f32| COMBS.iter().map(|&l| Comb::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        let alls = |off: f32| [556.0, 341.0].iter().map(|&l| Allpass::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        Mood {
            rate,
            tape: vec![0.0; (rate * 0.05) as usize],
            at: 0,
            t: 0.0,
            wander: 0.0,
            wander_to: 0.0,
            fade: 1.0,
            fade_to: 1.0,
            tone: 0.0,
            seed: 0x2545_f491,
            hiss_lp: 0.0,
            crackle: 0.0,
            combs: [side(0.0), side(SPREAD)],
            alls: [alls(0.0), alls(SPREAD)],
            pre: vec![0.0; (rate * 0.03) as usize],
            pre_at: 0,
        }
    }

    fn rand(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let (nos, fra, dis, mem) = (pc(&NOSTALGIA), pc(&FRAGILE), pc(&DISTANCE), pc(&MEMORY));
        let r = self.rate;
        self.t += 1.0 / r;
        // --- the tape: a delay whose length wobbles (wow, flutter, and Fragile's wandering) bends the pitch
        if self.rand() < 1.2 / r {
            self.wander_to = (self.rand() * 2.0 - 1.0) * fra;     // somewhere new to drift to, about once a second
        }
        self.wander += (self.wander_to - self.wander) * (2.0 / r);
        if self.rand() < 0.35 * fra / r {
            self.fade_to = 1.0 - 0.45 * fra * self.rand();        // worn tape: it dips now and then
        } else if self.rand() < 3.0 / r {
            self.fade_to = 1.0;
        }
        self.fade += (self.fade_to - self.fade) * (8.0 / r);
        let ms = 12.0
            + nos * (3.2 * (TAU * WOW_HZ * self.t).sin() + 0.35 * (TAU * FLUTTER_HZ * self.t).sin())
            + 6.0 * self.wander;
        let n = self.tape.len();
        self.tape[self.at] = x;
        let back = (ms * r / 1000.0).clamp(1.0, (n - 2) as f32);
        let pos = self.at as f32 + n as f32 - back;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        let mut y = self.tape[i % n] + (self.tape[(i + 1) % n] - self.tape[i % n]) * f;
        self.at = (self.at + 1) % n;
        // --- warmth: the top rolled off (from bright to about 2.5 kHz), a gentle push; Distance darkens it more
        let fc = 14000.0 * (1.0 - 0.82 * nos) * (1.0 - 0.5 * dis);
        let a = 1.0 - (-TAU * fc.max(800.0) / r).exp();
        self.tone += a * (y - self.tone);
        let push = 1.0 + 1.5 * nos;
        y = (self.tone * push).tanh() / push * self.fade;          // (as loud as before for quiet notes, rounder when loud)
        // --- far away: the sound further back, a dark room around it
        let dry = y * (1.0 - 0.55 * dis);
        let pn = self.pre.len();
        let into = self.pre[self.pre_at] * 0.12;
        self.pre[self.pre_at] = y;
        self.pre_at = (self.pre_at + 1) % pn;
        let fb = 0.80 + 0.16 * dis;
        let mut wet = [0.0f32; 2];
        for s in 0..2 {
            let mut v: f32 = self.combs[s].iter_mut().map(|c| c.next(into, fb, 0.45)).sum();
            for ap in self.alls[s].iter_mut() {
                v = ap.next(v);
            }
            wet[s] = v * dis * 0.3;
        }
        // --- an old record: hiss and the odd crackle (only Memory's own sound, at any level)
        let noise = self.rand() * 2.0 - 1.0;
        self.hiss_lp += (noise - self.hiss_lp) * 0.35;
        let mut rec = self.hiss_lp * 0.010 * mem;
        if self.rand() < mem * 9.0 / r {
            self.crackle = (self.rand() * 2.0 - 1.0) * (0.04 + 0.12 * self.rand()) * mem;
        }
        rec += self.crackle;
        self.crackle *= 0.55;
        (dry + wet[0] + rec, dry + wet[1] + rec)
    }
}

#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct Melancholy {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: AtomicBool = AtomicBool::new(false);

/// Melancholy is playing now.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Melancholy {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(cab: &Mutex<Mood>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut c), Ok(mut p)) = (cab.lock(), pipe.lock()) else { return };
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        p.q.push_back(c.next(mono));
    }
    // never more than ~200 ms behind (the output stopped or runs slow): drop the oldest
    let most = (c.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Melancholy {
    /// Starts Melancholy; none (with why) when the FM-1 sends no sound to this computer or there's nowhere
    /// to play.
    pub fn start() -> Result<Melancholy, &'static str> {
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
        let cab = Arc::new(Mutex::new(Mood::new(in_rate)));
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
            let lv = level();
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
        ON.store(true, Ordering::Relaxed);
        Ok(Melancholy { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The tests share the sliders: they take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn set(v: [u32; 4]) {
        for (a, x) in [&NOSTALGIA, &FRAGILE, &DISTANCE, &MEMORY].iter().zip(v) {
            a.store(x, Ordering::Relaxed);
        }
    }
    fn tone(m: &mut Mood, hz: f32, secs: f32) -> Vec<(f32, f32)> {
        let n = (m.rate * secs) as usize;
        (0..n).map(|i| m.next(0.3 * (TAU * hz * i as f32 / m.rate).sin())).collect()
    }
    /// The pitch in each 50 ms block, by counting upward zero crossings.
    fn pitches(out: &[(f32, f32)], rate: f32) -> Vec<f32> {
        let blk = (rate * 0.05) as usize;
        out.chunks(blk).filter(|b| b.len() == blk).map(|b| b.windows(2).filter(|w| w[0].0 <= 0.0 && w[1].0 > 0.0).count() as f32 / 0.05).collect()
    }

    #[test]
    fn nostalgia_makes_the_pitch_waver() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let rate = 48000.0;
        set([0, 0, 0, 0]);
        let steady = pitches(&tone(&mut Mood::new(rate), 440.0, 3.0)[4800..], rate);
        set([100, 0, 0, 0]);
        let wavy = pitches(&tone(&mut Mood::new(rate), 440.0, 3.0)[4800..], rate);
        let spread = |p: &[f32]| p.iter().cloned().fold(f32::MIN, f32::max) - p.iter().cloned().fold(f32::MAX, f32::min);
        assert!(spread(&steady) <= 20.0, "steady {}", spread(&steady));
        assert!(spread(&wavy) >= 40.0, "wavy {}", spread(&wavy));
        set([60, 35, 40, 30]);
    }

    #[test]
    fn it_stays_about_as_loud_as_the_fm1() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for v in [[0, 0, 0, 0], [60, 35, 40, 30], [100, 100, 100, 100]] {
            set(v);
            let out = tone(&mut Mood::new(48000.0), 440.0, 2.0);
            let peak = out.iter().fold(0.0f32, |m, (l, r)| m.max(l.abs()).max(r.abs()));
            assert!(peak > 0.1 && peak < 0.6, "{v:?}: {peak}");
            assert!(out.iter().all(|(l, r)| l.is_finite() && r.is_finite()));
        }
        set([60, 35, 40, 30]);
    }

    #[test]
    fn memory_crackles_even_in_silence_and_only_memory_does() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let quiet = |v| {
            set(v);
            let mut m = Mood::new(48000.0);
            (0..48000).map(|_| m.next(0.0).0.abs()).fold(0.0f32, f32::max)
        };
        assert!(quiet([100, 100, 100, 0]) < 1e-6, "no sound in, none out without Memory");
        assert!(quiet([0, 0, 0, 100]) > 0.02, "Memory crackles");
        set([60, 35, 40, 30]);
    }

    #[test]
    fn distance_leaves_a_tail() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let tail = |d| {
            set([0, 0, d, 0]);
            let mut m = Mood::new(48000.0);
            tone(&mut m, 440.0, 0.5);
            (0..24000).map(|_| m.next(0.0).0.abs()).skip(4800).fold(0.0f32, f32::max)
        };
        assert!(tail(0) < 1e-4 && tail(100) > 0.005, "{} {}", tail(0), tail(100));
        set([60, 35, 40, 30]);
    }
}

#[cfg(test)]
mod offline {
    /// MEL_IN raw f32le mono 48 kHz through the same Mood as the button, to MEL_OUT f32le stereo.
    /// MEL_SET "nostalgia fragile distance memory" (percent). cargo test --release offline_melancholy -- --ignored
    #[test]
    #[ignore]
    fn offline_melancholy() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("MEL_IN").unwrap(), std::env::var("MEL_OUT").unwrap());
        let set: Vec<u32> = std::env::var("MEL_SET").unwrap().split_whitespace().filter_map(|x| x.parse().ok()).collect();
        for (a, x) in [&super::NOSTALGIA, &super::FRAGILE, &super::DISTANCE, &super::MEMORY].iter().zip(set) {
            a.store(x, Ordering::Relaxed);
        }
        let raw = std::fs::read(i).unwrap();
        let mut m = super::Mood::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for b in raw.chunks_exact(4) {
            let (l, r) = m.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

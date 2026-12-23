//! Sieve: a spectral gate, inspired by BLEASS Spectral Gate (a free plugin, "subtract to create"). The sound is cut
//! into frequencies (an FFT, 2048 points, four overlaps); each frequency passes only while it's louder than the
//! THRESHOLD, so hiss, hum and the quiet in-between go, and what's left is the loud part of the sound, or with AUTO,
//! only what's near the loudest frequency now. TILT makes the highs (right) or the lows (left) pass more easily,
//! SHARP lets each open frequency take its neighbours along (lower: less pitch-focused), ATTACK and RELEASE fade each
//! frequency in and out (a long release rings on like a reverb), LOW and HIGH leave the frequencies outside them alone.
//! FREEZE keeps the frequencies open now, whatever comes in; DELTA plays the opposite: only what the gate takes away.
//! MIX the gate against the sound as it was, LEVEL. Our own code, written from what the controls do.
//! Any firmware: the FM-1's USB sound comes in (as Floyd's) and comes out of this computer through the gate.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The sliders (percent): THRESHOLD, TILT (50 = even), SHARP, ATTACK, RELEASE, LOW, HIGH (0 and 100 = none), MIX, LEVEL.
pub static THRESHOLD: AtomicU32 = AtomicU32::new(45);
pub static TILT: AtomicU32 = AtomicU32::new(50);
pub static SHARP: AtomicU32 = AtomicU32::new(100);
pub static ATTACK: AtomicU32 = AtomicU32::new(10);
pub static RELEASE: AtomicU32 = AtomicU32::new(30);
pub static LOW: AtomicU32 = AtomicU32::new(0);
pub static HIGH: AtomicU32 = AtomicU32::new(100);
pub static MIX: AtomicU32 = AtomicU32::new(100);
pub static LEVEL: AtomicU32 = AtomicU32::new(100);
pub const DEFAULTS: [u32; 9] = [45, 50, 100, 10, 30, 0, 100, 100, 100];
/// The switches: AUTO (the threshold follows the loudest frequency), FREEZE, DELTA.
pub static AUTO: AtomicBool = AtomicBool::new(false);
pub static FREEZE: AtomicBool = AtomicBool::new(false);
pub static DELTA: AtomicBool = AtomicBool::new(false);

pub fn sliders() -> [&'static AtomicU32; 9] {
    [&THRESHOLD, &TILT, &SHARP, &ATTACK, &RELEASE, &LOW, &HIGH, &MIX, &LEVEL]
}
pub fn switches() -> [&'static AtomicBool; 3] {
    [&AUTO, &FREEZE, &DELTA]
}

fn pc(a: &AtomicU32) -> f32 { a.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed).min(150) as f32 / 100.0 }
/// The threshold in dB: manual -90 .. -10 dB (full scale); AUTO, how far below the loudest: 0 .. 60 dB.
fn threshold_db() -> f32 { if AUTO.load(Ordering::Relaxed) { pc(&THRESHOLD) * 60.0 } else { -90.0 + pc(&THRESHOLD) * 80.0 } }
/// Tilt, dB per octave around 1 kHz: -6 (lows pass more easily) .. +6 (highs do).
fn tilt_db() -> f32 { (pc(&TILT) - 0.5) * 12.0 }
/// Low and High: 20 Hz .. 20 kHz, on a log scale.
fn cut_hz(a: &AtomicU32) -> f32 { 20.0 * 1000f32.powf(pc(a)) }
fn attack_s() -> f32 { 0.001 * 300f32.powf(pc(&ATTACK)) }     // 1 ms .. 300 ms
fn release_s() -> f32 { 0.005 * 600f32.powf(pc(&RELEASE)) }   // 5 ms .. 3 s

const N: usize = 2048;
const HOP: usize = N / 4;

/// The gate: one sample in, a stereo pair out, N samples late.
pub struct Gate {
    pub rate: f32,
    win: Vec<f32>,
    inp: Vec<f32>,
    out: Vec<f32>,
    fill: usize,
    pos: usize,
    gain: Vec<f32>,
    open: Vec<bool>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Gate {
    pub fn new(rate: f32) -> Gate {
        // sqrt-Hann in and out: with four overlaps they add up to 2 everywhere
        let win = (0..N).map(|i| (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).sqrt()).collect();
        Gate { rate, win, inp: vec![0.0; N], out: vec![0.0; N], fill: 0, pos: 0, gain: vec![0.0; N / 2 + 1], open: vec![false; N / 2 + 1], re: vec![0.0; N], im: vec![0.0; N] }
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        self.inp[self.pos] = x;
        let y = self.out[self.pos];
        self.out[self.pos] = 0.0;
        self.pos = (self.pos + 1) % N;
        self.fill += 1;
        if self.fill == HOP {
            self.fill = 0;
            self.frame();
        }
        let y = y * level();
        (y, y)
    }

    fn frame(&mut self) {
        let n2 = N / 2;
        for i in 0..N {
            self.re[i] = self.inp[(self.pos + i) % N] * self.win[i];
            self.im[i] = 0.0;
        }
        crate::unleash::fft(&mut self.re, &mut self.im, false);
        let bin_hz = self.rate / N as f32;
        let (lo, hi) = (cut_hz(&LOW), cut_hz(&HIGH));
        let (lo, hi) = (if LOW.load(Ordering::Relaxed) == 0 { 0.0 } else { lo }, if HIGH.load(Ordering::Relaxed) >= 100 { f32::MAX } else { hi });
        if !FREEZE.load(Ordering::Relaxed) {
            // each frequency's loudness (dB, full-scale sine = 0), tilted
            let norm = 2.0 / self.win.iter().sum::<f32>();
            let tilt = tilt_db();
            let det: Vec<f32> = (0..=n2).map(|k| {
                let m = (self.re[k] * self.re[k] + self.im[k] * self.im[k]).sqrt() * norm;
                let f = (k as f32 * bin_hz).max(20.0);
                20.0 * (m + 1e-9).log10() + tilt * (f / 1000.0).log2()
            }).collect();
            let thr = if AUTO.load(Ordering::Relaxed) {
                det.iter().skip(1).cloned().fold(f32::MIN, f32::max) - threshold_db()
            } else {
                threshold_db()
            };
            let raw: Vec<bool> = det.iter().map(|&d| d > thr).collect();
            // SHARP below 100: an open frequency opens its neighbours too (up to 12 each side)
            let w = ((1.0 - pc(&SHARP)) * 12.0).round() as usize;
            for k in 0..=n2 {
                self.open[k] = (k.saturating_sub(w)..=(k + w).min(n2)).any(|j| raw[j]);
            }
        }
        let dt = HOP as f32 / self.rate;
        let (ca, cr) = (1.0 - (-dt / attack_s()).exp(), 1.0 - (-dt / release_s()).exp());
        let (mix, delta) = (pc(&MIX), DELTA.load(Ordering::Relaxed));
        for k in 0..=n2 {
            let target = if self.open[k] != delta { 1.0 } else { 0.0 };
            let g = &mut self.gain[k];
            *g += (target - *g) * if target > *g { ca } else { cr };
            let f = k as f32 * bin_hz;
            let gate = if f < lo || f > hi { 1.0 } else { *g };
            let e = 1.0 - mix + mix * gate;
            self.re[k] *= e;
            self.im[k] *= e;
            if k > 0 && k < n2 {
                self.re[N - k] *= e;
                self.im[N - k] *= e;
            }
        }
        crate::unleash::fft(&mut self.re, &mut self.im, true);
        for i in 0..N {
            let j = (self.pos + i) % N;
            self.out[j] += self.re[i] * self.win[i] / 2.0;
        }
    }
}

struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

impl Default for Pipe {
    fn default() -> Pipe {
        Pipe { q: VecDeque::new(), pos: 0.0 }
    }
}

/// Running while kept: both streams stop when it's dropped.
pub struct Sieve {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: AtomicBool = AtomicBool::new(false);

/// Sieve is playing now.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Sieve {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(gate: &Mutex<Gate>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut g), Ok(mut p)) = (gate.lock(), pipe.lock()) else { return };
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        p.q.push_back(g.next(mono));
    }
    let most = (g.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Sieve {
    /// Starts Sieve; none (with why) when the FM-1 sends no sound to this computer or there's nowhere to play.
    pub fn start() -> Result<Sieve, &'static str> {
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
        let gate = Arc::new(Mutex::new(Gate::new(in_rate)));
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let (c, p) = (gate.clone(), pipe.clone());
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
                    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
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
        Ok(Sieve { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    static TURN: Mutex<()> = Mutex::new(());

    fn reset() {
        for (a, x) in sliders().iter().zip(DEFAULTS) {
            a.store(x, Ordering::Relaxed);
        }
        for s in switches() {
            s.store(false, Ordering::Relaxed);
        }
    }
    /// A loud tone at `f` plus a quiet one at `q`, through the gate: each tone's level in the last half second.
    fn run(f: f32, q: f32) -> (f32, f32) {
        let mut g = Gate::new(48000.0);
        let (mut out, mut x) = (Vec::new(), Vec::new());
        for i in 0..48000 * 2 {
            let t = i as f32 / 48000.0;
            let s = 0.5 * (TAU * f * t).sin() + 0.003 * (TAU * q * t).sin();
            x.push(s);
            out.push(g.next(s).0);
        }
        let tail = &out[out.len() - 24000..];
        let amp = |hz: f32| {
            let (mut c, mut s) = (0.0f32, 0.0f32);
            for (i, v) in tail.iter().enumerate() {
                let p = TAU * hz * i as f32 / 48000.0;
                c += v * p.cos();
                s += v * p.sin();
            }
            2.0 * (c * c + s * s).sqrt() / tail.len() as f32
        };
        (amp(f), amp(q))
    }

    #[test]
    fn mix_at_zero_is_the_sound_as_it_was() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        MIX.store(0, Ordering::Relaxed);
        let (a, b) = run(440.0, 3000.0);
        assert!((a - 0.5).abs() < 0.01 && (b - 0.003).abs() < 0.0005, "{a} {b}");
        reset();
    }

    #[test]
    fn the_loud_tone_passes_and_the_quiet_one_goes() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        THRESHOLD.store(60, Ordering::Relaxed); // -42 dB: the 0.5 tone (-6 dB) passes, the 0.003 one (-50 dB) doesn't
        let (a, b) = run(440.0, 3000.0);
        assert!((a - 0.5).abs() < 0.02, "loud {a}");
        assert!(b < 0.0003, "quiet {b}");
        // DELTA: the opposite
        DELTA.store(true, Ordering::Relaxed);
        let (a, b) = run(440.0, 3000.0);
        assert!(a < 0.02, "delta loud {a}");
        assert!((b - 0.003).abs() < 0.0008, "delta quiet {b}");
        reset();
    }

    #[test]
    fn auto_keeps_only_what_is_near_the_loudest() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        AUTO.store(true, Ordering::Relaxed);
        THRESHOLD.store(50, Ordering::Relaxed); // 30 dB below the loudest: the quiet tone is 44 dB below
        let (a, b) = run(440.0, 3000.0);
        assert!((a - 0.5).abs() < 0.02 && b < 0.0003, "{a} {b}");
        reset();
    }

    #[test]
    fn frequencies_above_high_are_left_alone() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        THRESHOLD.store(60, Ordering::Relaxed);
        HIGH.store(60, Ordering::Relaxed); // about 1.3 kHz: the 3 kHz tone is outside the gate
        let (_, b) = run(440.0, 3000.0);
        assert!((b - 0.003).abs() < 0.0005, "{b}");
        reset();
    }
}

#[cfg(test)]
mod offline {
    /// SIEVE_IN raw f32le mono 48 kHz through the same Gate as the button, to SIEVE_OUT f32le stereo.
    /// SIEVE_SET "threshold tilt sharp attack release low high mix level auto freeze delta".
    /// cargo test --release offline_sieve -- --ignored
    #[test]
    #[ignore]
    fn offline_sieve() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("SIEVE_IN").unwrap(), std::env::var("SIEVE_OUT").unwrap());
        let v: Vec<u32> = std::env::var("SIEVE_SET").unwrap().split_whitespace().filter_map(|x| x.parse().ok()).collect();
        for (a, x) in super::sliders().iter().zip(&v) {
            a.store(*x, Ordering::Relaxed);
        }
        for (s, x) in super::switches().iter().zip(v.iter().skip(9)) {
            s.store(*x != 0, Ordering::Relaxed);
        }
        let raw = std::fs::read(i).unwrap();
        let mut g = super::Gate::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for b in raw.chunks_exact(4) {
            let (l, r) = g.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

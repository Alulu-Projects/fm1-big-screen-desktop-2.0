//! Shimmer: the FM-1's sound in a big, glowing space, with any firmware, nothing to buy. A shimmer reverb (its tail
//! rises an octave as it fades, the sound people get from Valhalla Shimmer) and a ping-pong delay (the echoes bounce
//! left and right), the "Blade Runner" sound a player made in Logic with two paid plug-ins, here out of the box.
//! Like Double: the FM-1's USB audio comes in (as the scope hears it) and only the effect goes out on this computer's
//! sound, so you still hear the FM-1 itself, dry, and the space around it.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The four sliders, read while it plays: SPACE how long the tail lasts (tenths of a second), SHIMMER how much of the
/// tail climbs an octave (percent), ECHO the delay between bounces (ms; 0: no echoes), LEVEL how loud it all is (percent).
pub static SPACE: AtomicU32 = AtomicU32::new(60);
pub static SHIMMER: AtomicU32 = AtomicU32::new(50);
pub static ECHO: AtomicU32 = AtomicU32::new(380);
pub static LEVEL: AtomicU32 = AtomicU32::new(80);
pub const DEFAULTS: [u32; 4] = [60, 50, 380, 80];

fn space_s() -> f32 { (SPACE.load(Ordering::Relaxed) as f32 / 10.0).clamp(0.5, 20.0) }
fn shimmer() -> f32 { SHIMMER.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn echo_ms() -> f32 { ECHO.load(Ordering::Relaxed).min(MOST_ECHO_MS as u32) as f32 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed) as f32 / 100.0 }

const MOST_ECHO_MS: f32 = 900.0;
/// How strongly the tail an octave up goes back into the hall (it fades at every setting: see the tests).
const SHIMMER_BACK: f32 = 0.5;
/// How much of each echo comes back as the next one (about six you can hear).
const ECHO_BACK: f32 = 0.45;
/// The reverb's eight lines (Freeverb's lengths at 44.1 kHz, made longer for a big hall).
const LINES: [f32; 8] = [1557.0, 1617.0, 1491.0, 1422.0, 1277.0, 1356.0, 1188.0, 1116.0];
const HALL: f32 = 1.7;
/// The octave-up shifter's window (ms): long enough to be smooth, short enough not to smear.
const GRAIN_MS: f32 = 60.0;

/// A plain delay line, read some samples back (linear between samples).
struct Line {
    buf: Vec<f32>,
    at: usize,
}
impl Line {
    fn new(n: usize) -> Line { Line { buf: vec![0.0; n.max(4)], at: 0 } }
    fn push(&mut self, x: f32) { self.buf[self.at] = x; self.at = (self.at + 1) % self.buf.len(); }
    /// `back` samples ago (1 = the one just pushed).
    fn read(&self, back: f32) -> f32 {
        let n = self.buf.len();
        let back = back.clamp(1.0, (n - 2) as f32);
        let pos = self.at as f32 + n as f32 - back;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        let a = self.buf[i % n];
        let b = self.buf[(i + 1) % n];
        a + (b - a) * f
    }
}

/// An allpass: smears an attack into many small reflections without colouring it (the reverb's front end).
struct Allpass {
    line: Line,
    len: f32,
    g: f32,
}
impl Allpass {
    fn new(len: usize, g: f32) -> Allpass { Allpass { line: Line::new(len + 2), len: len as f32, g } }
    fn next(&mut self, x: f32) -> f32 {
        let d = self.line.read(self.len);
        let v = x + self.g * d;
        self.line.push(v);
        d - self.g * v
    }
}

/// Octave up: two read points sliding through a short delay at twice speed, each faded in and out (sin²) half a
/// window apart, so one is always loud while the other jumps back.
struct Octave {
    line: Line,
    grain: f32,
    phase: f32,
}
impl Octave {
    fn new(rate: f32) -> Octave {
        let grain = GRAIN_MS * rate / 1000.0;
        Octave { line: Line::new(grain as usize + 8), grain, phase: 0.0 }
    }
    fn next(&mut self, x: f32) -> f32 {
        self.line.push(x);
        // ratio 2: the delay shrinks one sample a sample
        self.phase = (self.phase + 1.0 / self.grain) % 1.0;
        let mut y = 0.0;
        for k in 0..2 {
            let p = (self.phase + k as f32 * 0.5) % 1.0;
            let back = 2.0 + (1.0 - p) * (self.grain - 2.0);
            let w = (p * std::f32::consts::PI).sin();
            y += self.line.read(back) * w * w;
        }
        y
    }
}

/// The whole effect at the FM-1's rate: one mono sample in, the space out (left, right).
pub struct Engine {
    rate: f32,
    echo_l: Line,
    echo_r: Line,
    echo_lp: (f32, f32),
    diffuse: [Allpass; 3],
    lines: Vec<Line>,
    lens: [f32; 8],
    damp: [f32; 8],
    last: [f32; 8],
    octave: Octave,
    octave_lp: f32,
    shimmer_back: f32,
}

impl Engine {
    pub fn new(rate: f32) -> Engine {
        let k = rate / 44100.0;
        let lens = LINES.map(|l| (l * k * HALL).round());
        let echo = (MOST_ECHO_MS * rate / 1000.0) as usize + 4;
        Engine {
            rate,
            echo_l: Line::new(echo),
            echo_r: Line::new(echo),
            echo_lp: (0.0, 0.0),
            diffuse: [Allpass::new((142.0 * k) as usize, 0.7), Allpass::new((379.0 * k) as usize, 0.7), Allpass::new((107.0 * k) as usize, 0.7)],
            lines: lens.iter().map(|&l| Line::new(l as usize + 4)).collect(),
            lens,
            damp: [0.0; 8],
            last: [0.0; 8],
            octave: Octave::new(rate),
            octave_lp: 0.0,
            shimmer_back: 0.0,
        }
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        // --- ping-pong: the sound goes into the left, each echo crosses to the other side
        let (mut el, mut er) = (0.0, 0.0);
        let ms = echo_ms();
        if ms >= 20.0 {
            let back = ms * self.rate / 1000.0;
            el = self.echo_l.read(back);
            er = self.echo_r.read(back);
            // a little darker each time round, like tape
            self.echo_lp.0 += (el - self.echo_lp.0) * 0.35;
            self.echo_lp.1 += (er - self.echo_lp.1) * 0.35;
            self.echo_l.push(x + self.echo_lp.1 * ECHO_BACK);
            self.echo_r.push(self.echo_lp.0 * ECHO_BACK);
        } else {
            self.echo_l.push(0.0);
            self.echo_r.push(0.0);
        }
        // --- the hall: what goes in (the sound, a little of the echoes, and the tail an octave up)
        let mut v = x * 0.6 + (el + er) * 0.25 + self.shimmer_back;
        v = v.tanh();                                 // never runs away, however it's set
        for a in self.diffuse.iter_mut() {
            v = a.next(v);
        }
        let t60 = space_s();
        let mut outs = [0.0f32; 8];
        for i in 0..8 {
            outs[i] = self.lines[i].read(self.lens[i]);
        }
        // Hadamard mix (8 lines: three butterfly stages), energy kept
        let mut m = outs;
        let mut h = 1;
        while h < 8 {
            for i in (0..8).step_by(h * 2) {
                for j in i..i + h {
                    let (a, b) = (m[j], m[j + h]);
                    m[j] = a + b;
                    m[j + h] = a - b;
                }
            }
            h *= 2;
        }
        let norm = 1.0 / (8f32).sqrt();
        for i in 0..8 {
            let g = 10f32.powf(-3.0 * self.lens[i] / (self.rate * t60));
            // the highs fade sooner than the lows, as in a real room
            self.damp[i] += (m[i] * norm * g - self.damp[i]) * 0.55;
            let into = self.damp[i] + v * 0.35 * if i % 2 == 0 { 1.0 } else { -1.0 };
            self.lines[i].push(into);
            self.last[i] = outs[i];
        }
        let rl = (outs[0] + outs[2] + outs[4] + outs[6]) * 0.35;
        let rr = (outs[1] + outs[3] + outs[5] + outs[7]) * 0.35;
        // --- the shimmer: the tail an octave up, fed back into the hall, so each pass climbs again
        let up = self.octave.next((rl + rr) * 0.5);
        self.octave_lp += (up - self.octave_lp) * 0.6;
        self.shimmer_back = self.octave_lp * shimmer() * SHIMMER_BACK;
        (el * 0.55 + rl, er * 0.55 + rr)
    }
}

/// The space as made, waiting for the output (FM-1 rate), and where the output reads.
#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct Shimmer {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shimmer is playing now (the spyglass header says so).
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Shimmer {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(eng: &Mutex<Engine>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut e), Ok(mut p)) = (eng.lock(), pipe.lock()) else { return };
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        p.q.push_back(e.next(mono));
    }
    let most = (e.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Shimmer {
    /// Starts it; none (with why) when the FM-1 sends no sound to this computer or there's nowhere to play.
    pub fn start() -> Result<Shimmer, &'static str> {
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
        let eng = Arc::new(Mutex::new(Engine::new(in_rate)));
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let (e, p) = (eng.clone(), pipe.clone());
        let icfg = ic.config();
        let input = match ic.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(&icfg, move |d: &[f32], _: &_| take(&e, &p, d, in_ch, |s| s), |_| {}, None),
            cpal::SampleFormat::I16 => device.build_input_stream(&icfg, move |d: &[i16], _: &_| take(&e, &p, d, in_ch, |s| s as f32 / 32768.0), |_| {}, None),
            cpal::SampleFormat::I32 => device.build_input_stream(&icfg, move |d: &[i32], _: &_| take(&e, &p, d, in_ch, |s| s as f32 / 2147483648.0), |_| {}, None),
            _ => return Err("The FM-1's USB sound is in a format this can't read"),
        }
        .map_err(|_| "Can't hear the FM-1's USB sound (is the microphone allowed?)")?;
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
                    let v = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                    p.pos += speed;
                    let gone = (p.pos.floor() as usize).min(p.q.len());
                    p.q.drain(..gone);
                    p.pos -= gone as f32;
                    (v.0 * level(), v.1 * level())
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
        Ok(Shimmer { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RATE: f32 = 48000.0;
    /// The sliders are shared: one test at a time touches them.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn run(e: &mut Engine, input: impl Fn(usize) -> f32, n: usize) -> Vec<(f32, f32)> {
        (0..n).map(|i| e.next(input(i))).collect()
    }

    /// The strength of one frequency in a stretch of sound (Goertzel).
    fn power(x: &[f32], hz: f32) -> f32 {
        let w = std::f32::consts::TAU * hz / RATE;
        let c = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for &v in x {
            let s = v + c * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        (s1 * s1 + s2 * s2 - c * s1 * s2) / x.len() as f32
    }

    #[test]
    fn the_first_echo_is_on_the_left_the_second_on_the_right() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut e = Engine::new(RATE);
        let out = run(&mut e, |i| if i == 0 { 1.0 } else { 0.0 }, (RATE * 1.0) as usize);
        let d = (echo_ms() * RATE / 1000.0) as usize;
        let near = |k: usize, right: bool| out[k - 30..k + 30].iter().map(|v| if right { v.1.abs() } else { v.0.abs() }).fold(0.0f32, f32::max);
        // around one delay the left echo stands out over the right; around two, the right over the left
        assert!(near(d, false) > near(d, true) * 1.5, "first echo {} vs {}", near(d, false), near(d, true));
        assert!(near(2 * d, true) > near(2 * d, false) * 1.2, "second echo {} vs {}", near(2 * d, true), near(2 * d, false));
    }

    #[test]
    fn the_tail_lasts_and_then_dies_away() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let mut e = Engine::new(RATE);
        let out = run(&mut e, |i| if i < 480 { ((i as f32) * 0.3).sin() * 0.8 } else { 0.0 }, (RATE * 14.0) as usize);
        let loud = |a: f32, b: f32| out[(a * RATE) as usize..(b * RATE) as usize].iter().map(|v| v.0.abs().max(v.1.abs())).fold(0.0f32, f32::max);
        assert!(loud(1.0, 1.5) > 0.002, "still ringing at 1 s: {}", loud(1.0, 1.5));
        assert!(loud(12.0, 14.0) < loud(1.0, 1.5) * 0.1, "fades: {} then {}", loud(1.0, 1.5), loud(12.0, 14.0));
    }

    #[test]
    fn it_never_runs_away_even_turned_all_the_way_up() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        SPACE.store(200, Ordering::Relaxed);
        SHIMMER.store(100, Ordering::Relaxed);
        let mut e = Engine::new(RATE);
        let out = run(&mut e, |i| if i < (RATE * 3.0) as usize { ((i as f32) * 0.06).sin() * 0.9 } else { 0.0 }, (RATE * 20.0) as usize);
        SPACE.store(DEFAULTS[0], Ordering::Relaxed);
        SHIMMER.store(DEFAULTS[1], Ordering::Relaxed);
        let most = out.iter().fold(0.0f32, |m, v| m.max(v.0.abs()).max(v.1.abs()));
        let end = out[out.len() - 4800..].iter().fold(0.0f32, |m, v| m.max(v.0.abs()).max(v.1.abs()));
        assert!(out.iter().all(|v| v.0.is_finite() && v.1.is_finite()) && most < 2.0 && end < most, "loudest {most}, at the end {end}");
    }

    #[test]
    fn the_shimmer_puts_the_octave_above_in_the_tail() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // A 440 Hz note for half a second, then listen to the tail: with Shimmer the 880 Hz octave is there,
        // far stronger than with Shimmer at 0
        let tail = |amount: u32| {
            SHIMMER.store(amount, Ordering::Relaxed);
            let mut e = Engine::new(RATE);
            let out = run(&mut e, |i| if i < (RATE * 0.5) as usize { (std::f32::consts::TAU * 440.0 * i as f32 / RATE).sin() * 0.5 } else { 0.0 }, (RATE * 3.0) as usize);
            let mono: Vec<f32> = out[(RATE * 1.0) as usize..(RATE * 2.5) as usize].iter().map(|v| v.0 + v.1).collect();
            power(&mono, 880.0) / (power(&mono, 440.0) + 1e-12)
        };
        let (with, without) = (tail(80), tail(0));
        SHIMMER.store(DEFAULTS[1], Ordering::Relaxed);
        assert!(with > without * 4.0, "octave over the note: {with} with shimmer, {without} without");
    }
}

#[cfg(test)]
mod offline {
    /// The effect on a recording, as the button does it: SHIMMER_IN raw f32le mono 48 kHz, SHIMMER_OUT f32le stereo
    /// (the dry sound mixed in, as you'd hear it with the FM-1). cargo test --release offline_shimmer -- --ignored
    #[test]
    #[ignore]
    fn offline_shimmer() {
        let (i, o) = (std::env::var("SHIMMER_IN").unwrap(), std::env::var("SHIMMER_OUT").unwrap());
        let raw = std::fs::read(i).unwrap();
        let mut e = super::Engine::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        let tail = vec![0u8; 48000 * 4 * 6];
        for c in raw.chunks_exact(4).chain(tail.chunks_exact(4)) {
            let x = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let (l, r) = e.next(x);
            let lv = super::level();
            out.extend_from_slice(&(x + l * lv).to_le_bytes());
            out.extend_from_slice(&(x + r * lv).to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

#[cfg(test)]
mod live {
    /// With a real FM-1 plugged in: cargo test live_shimmer -- --ignored (plays on this computer's sound)
    #[test]
    #[ignore]
    fn live_shimmer() {
        let s = super::Shimmer::start().expect("start");
        assert!(super::is_on());
        std::thread::sleep(std::time::Duration::from_secs(4));
        drop(s);
        assert!(!super::is_on());
    }
}

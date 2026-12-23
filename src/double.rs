//! Double: the FM-1's sound double-tracked, with any firmware. Abbey Road's ADT (1966): the copy a few milliseconds
//! late, its delay slowly wandering so it is a hair out of tune, like a second take. The FM-1's USB audio comes in
//! (as the scope hears it), and only the copy goes out on this computer's sound (as the Mellotron plays), a little
//! to the right: you still hear the FM-1 itself, so the two together are the double.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use std::sync::atomic::{AtomicU32, Ordering};

/// The four sliders, read while it plays (tenths of a ms, tenths of a ms, percent, percent):
/// DELAY how late the copy is (on top of the trip through USB), DRIFT how far its delay wanders (how out of tune),
/// LEVEL how loud it is, WIDTH from the middle (0) to hard right (100).
pub static DELAY: AtomicU32 = AtomicU32::new(250);
pub static DRIFT: AtomicU32 = AtomicU32::new(25);
pub static LEVEL: AtomicU32 = AtomicU32::new(120);
pub static WIDTH: AtomicU32 = AtomicU32::new(80);
pub const DEFAULTS: [u32; 4] = [250, 25, 120, 80];
/// The longest delay a slider allows, plus wander: the delay line's room.
const MOST_MS: f32 = 50.0 + 5.0 * 2.0 + 5.0;
const WANDER_HZ: f32 = 0.45;

fn delay_ms() -> f32 { DELAY.load(Ordering::Relaxed) as f32 / 10.0 }
fn drift_ms() -> f32 { DRIFT.load(Ordering::Relaxed) as f32 / 10.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed) as f32 / 100.0 }
/// The copy's left and right gains: equal-power, from the middle to hard right.
fn sides() -> (f32, f32) {
    let w = WIDTH.load(Ordering::Relaxed).min(100) as f32 / 100.0;
    let a = (0.5 + 0.5 * w) * std::f32::consts::FRAC_PI_2;
    (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2)
}

/// The copy as it is made (at the FM-1's rate): a delay line, read at a wandering point.
pub struct Adt {
    rate: f32,
    line: Vec<f32>,
    at: usize,
    phase: f32,
    drift: f32,
    seed: u32,
}

impl Adt {
    pub fn new(rate: f32) -> Adt {
        let n = (MOST_MS * rate / 1000.0) as usize + 4;
        Adt { rate, line: vec![0.0; n], at: 0, phase: 0.0, drift: 0.0, seed: 0x1234_5678 }
    }

    /// One sample in (mono), the copy out.
    pub fn next(&mut self, x: f32) -> f32 {
        let n = self.line.len();
        self.line[self.at] = x;
        // a slow sine plus a slower random walk: a person's second take, never exactly the same twice
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = (self.seed >> 8) as f32 / 16_777_216.0 - 0.5;
        self.drift = (self.drift + r * 0.002).clamp(-0.5, 0.5) * 0.99995;
        self.phase = (self.phase + WANDER_HZ / self.rate) % 1.0;
        let ms = delay_ms() + drift_ms() * (0.7 * (self.phase * std::f32::consts::TAU).sin() + 0.6 * self.drift);
        let back = ms * self.rate / 1000.0;
        let pos = self.at as f32 + n as f32 - back;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        let a = self.line[i % n];
        let b = self.line[(i + 1) % n];
        self.at = (self.at + 1) % n;
        a + (b - a) * f
    }
}

/// The copies waiting for the output (FM-1 rate), and where the output reads (it may run at another rate).
#[derive(Default)]
struct Pipe {
    q: VecDeque<f32>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct Double {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The copy as made, for the spyglass (its second, gold wave: the second take).
pub static HEARD: std::sync::LazyLock<Mutex<crate::scope::Ring>> = std::sync::LazyLock::new(Default::default);

/// Double is playing now (the spyglass says so and shows the copy's wave).
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Double {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

/// FM1_DOUBLE_REC=file: the FM-1's sound and the copy, as made, side by side (f32 little-endian pairs at the FM-1's
/// rate), for filming a demo: what Double does, without a loopback recorder.
fn rec_file() -> Option<std::io::BufWriter<std::fs::File>> {
    let path = std::env::var("FM1_DOUBLE_REC").ok()?;
    std::fs::File::create(path).ok().map(std::io::BufWriter::new)
}

fn take<T: Copy>(adt: &Mutex<Adt>, pipe: &Mutex<Pipe>, rec: &Mutex<Option<std::io::BufWriter<std::fs::File>>>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut a), Ok(mut p)) = (adt.lock(), pipe.lock()) else { return };
    let mut r = rec.lock().ok();
    let mut copies = Vec::with_capacity(data.len() / channels.max(1));
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        let y = a.next(mono);
        p.q.push_back(y);
        copies.push(y);
        if let Some(Some(w)) = r.as_deref_mut() {
            use std::io::Write;
            let _ = w.write_all(&mono.to_le_bytes());
            let _ = w.write_all(&(y * level()).to_le_bytes());
        }
    }
    if let Some(Some(w)) = r.as_deref_mut() {
        use std::io::Write;
        let _ = w.flush();
    }
    if let Ok(mut h) = HEARD.try_lock() {
        let loud = copies.iter().fold(0.0f32, |m, v| m.max(v.abs())) > 0.002;
        h.take(&copies, a.rate, loud);
    }
    // never more than ~200 ms behind (the output stopped or runs slow): drop the oldest
    let most = (a.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Double {
    /// Starts doubling; none (with why) when the FM-1 sends no sound to this computer or there's nowhere to play.
    pub fn start() -> Result<Double, &'static str> {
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
        let adt = Arc::new(Mutex::new(Adt::new(in_rate)));
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let (a, p) = (adt.clone(), pipe.clone());
        let rec = Arc::new(Mutex::new(rec_file()));
        let icfg = ic.config();
        let input = match ic.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(&icfg, move |d: &[f32], _: &_| take(&a, &p, &rec, d, in_ch, |s| s), |_| {}, None),
            cpal::SampleFormat::I16 => device.build_input_stream(&icfg, move |d: &[i16], _: &_| take(&a, &p, &rec, d, in_ch, |s| s as f32 / 32768.0), |_| {}, None),
            cpal::SampleFormat::I32 => device.build_input_stream(&icfg, move |d: &[i32], _: &_| take(&a, &p, &rec, d, in_ch, |s| s as f32 / 2147483648.0), |_| {}, None),
            _ => return Err("The FM-1's USB sound is in a format this can't read"),
        }
        .map_err(|_| "Can't hear the FM-1's USB sound (is the microphone allowed?)")?;
        // the output: read the copies at the FM-1's rate (linear), keeping ~10 ms in hand so the clocks' drift
        // never runs it dry
        let step = in_rate / out_rate;
        let hand = in_rate * 0.010;
        let p = pipe.clone();
        let fill = move |frames: usize, put: &mut dyn FnMut(usize, f32, f32)| {
            let Ok(mut p) = p.lock() else { return };
            for i in 0..frames {
                let have = p.q.len() as f32 - p.pos;
                let y = if have < 2.0 {
                    0.0
                } else {
                    // a little faster when too much is waiting, slower when too little (inaudible: under 0.5 %)
                    let speed = step * (1.0 + ((have - hand) / hand * 0.002).clamp(-0.005, 0.005));
                    let j = p.pos.floor() as usize;
                    let f = p.pos - p.pos.floor();
                    let v = p.q[j] + (p.q[j + 1] - p.q[j]) * f;
                    p.pos += speed;
                    let gone = (p.pos.floor() as usize).min(p.q.len());
                    p.q.drain(..gone);
                    p.pos -= gone as f32;
                    v * level()
                };
                let (l, r) = sides();
                put(i, y * l, y * r);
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
        Ok(Double { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_is_the_input_as_late_as_the_delay_slider() {
        let rate = 48000.0;
        let mut a = Adt::new(rate);
        let mut out = Vec::new();
        for i in 0..4800 {
            out.push(a.next(if i == 100 { 1.0 } else { 0.0 }));
        }
        let peak = out.iter().enumerate().fold((0, 0.0f32), |m, (i, &v)| if v > m.1 { (i, v) } else { m }).0;
        let ms = (peak - 100) as f32 / rate * 1000.0;
        assert!(ms > delay_ms() - drift_ms() * 1.4 && ms < delay_ms() + drift_ms() * 1.4, "{ms} ms");
    }

    #[test]
    fn its_pitch_wanders_only_a_few_cents() {
        // the delay's slope sets the pitch: (drift * 2π * WANDER_HZ) ms a second: at the default ~12 cents
        let slope = drift_ms() / 1000.0 * std::f32::consts::TAU * WANDER_HZ;
        let cents = 1200.0 * (1.0 + slope).log2();
        assert!(cents > 5.0 && cents < 20.0, "{cents}");
    }

    #[test]
    fn width_goes_from_the_middle_to_hard_right() {
        WIDTH.store(0, Ordering::Relaxed);
        let (l, r) = sides();
        assert!((l - r).abs() < 1e-4 && (l - 1.0).abs() < 1e-3);
        WIDTH.store(100, Ordering::Relaxed);
        let (l, r) = sides();
        assert!(l.abs() < 1e-4 && (r - std::f32::consts::SQRT_2).abs() < 1e-3);
        WIDTH.store(DEFAULTS[3], Ordering::Relaxed);
    }
}

#[cfg(test)]
mod live {
    /// With a real FM-1 playing: FM1_MELLOTRON_OUTPUT=BlackHole cargo test live_double -- --ignored
    #[test]
    #[ignore]
    fn live_double() {
        let d = super::Double::start().expect("start");
        std::thread::sleep(std::time::Duration::from_secs(6));
        drop(d);
    }
}

#[cfg(test)]
mod offline {
    /// The copy of a recording, with the same Adt as the button: DOUBLE_IN / DOUBLE_OUT raw f32le mono at 48 kHz.
    /// DOUBLE_IN=a.f32 DOUBLE_OUT=b.f32 cargo test --release offline_double -- --ignored
    #[test]
    #[ignore]
    fn offline_double() {
        let (i, o) = (std::env::var("DOUBLE_IN").unwrap(), std::env::var("DOUBLE_OUT").unwrap());
        let raw = std::fs::read(i).unwrap();
        let mut a = super::Adt::new(48000.0);
        let mut out = Vec::with_capacity(raw.len());
        // DOUBLE_AUTO (optional): lines "seconds delay drift level width" (the sliders' own units), moved between
        // them in straight lines, as a hand on the sliders would
        let keys: Vec<[f32; 5]> = std::env::var("DOUBLE_AUTO").ok().map(|f| std::fs::read_to_string(f).unwrap()).unwrap_or_default()
            .lines().filter_map(|l| { let v: Vec<f32> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect(); (v.len() == 5).then(|| [v[0], v[1], v[2], v[3], v[4]]) }).collect();
        let sliders = [&super::DELAY, &super::DRIFT, &super::LEVEL, &super::WIDTH];
        let scale = [10.0, 10.0, 1.0, 1.0];
        for (k, c) in raw.chunks_exact(4).enumerate() {
            if !keys.is_empty() && k % 48 == 0 {
                let t = k as f32 / 48000.0;
                let j = keys.iter().rposition(|x| x[0] <= t).unwrap_or(0);
                let (p, q) = (keys[j], keys[(j + 1).min(keys.len() - 1)]);
                let f = if q[0] > p[0] { ((t - p[0]) / (q[0] - p[0])).clamp(0.0, 1.0) } else { 0.0 };
                for s in 0..4 {
                    sliders[s].store(((p[s + 1] + (q[s + 1] - p[s + 1]) * f) * scale[s]).round() as u32, std::sync::atomic::Ordering::Relaxed);
                }
            }
            let y = a.next(f32::from_le_bytes([c[0], c[1], c[2], c[3]])) * super::level();
            out.extend_from_slice(&y.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

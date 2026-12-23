//! Floyd: a 1960s British tape echo, inspired by the WEM Copicat IC300 (Charlie Watkins's machine) and Knightsnare's
//! Knightcat, which models it. A loop of tape runs past a record head and three playback heads, Short, Medium and Long; each head heard is
//! an echo, and SWELL sends the heads back to the record head, so the repeats go on, darker and grainier each time,
//! until the machine sings by itself. SPEED runs the tape from half to double (the echoes closer or further apart,
//! and while it moves, the pitch slides, as on the real machine); WEAR is the tape's age: wow, flutter, hiss and a
//! duller top. Our own code, written from how the machine works.
//! Any firmware: the FM-1's USB sound comes in (as Leslie's) and comes out of this computer through the machine.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The sliders (percent): SPEED (50 = the machine's own speed), SWELL, WEAR, ECHO (how loud the echoes), LEVEL.
pub static SPEED: AtomicU32 = AtomicU32::new(50);
pub static SWELL: AtomicU32 = AtomicU32::new(40);
pub static WEAR: AtomicU32 = AtomicU32::new(35);
pub static ECHO: AtomicU32 = AtomicU32::new(50);
pub static LEVEL: AtomicU32 = AtomicU32::new(100);
pub const DEFAULTS: [u32; 5] = [50, 40, 35, 50, 100];
/// The playback heads: Short, Medium, Long (on or off).
pub static HEADS: [AtomicBool; 3] = [AtomicBool::new(true), AtomicBool::new(false), AtomicBool::new(true)];

fn pc(a: &AtomicU32) -> f32 { a.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed).min(150) as f32 / 100.0 }

/// Where the heads sit, as echo times at the machine's own speed (ms).
pub const HEAD_MS: [f32; 3] = [110.0, 220.0, 330.0];
/// Longest echo: Long at half speed, plus room for the wow.
const MAX_S: f32 = 0.75;

fn coef(hz: f32, rate: f32) -> f32 { 1.0 - (-TAU * hz / rate).exp() }

/// The tape speed the slider asks for (0.5x to 2x; 50 = 1x).
pub fn speed() -> f32 { 2f32.powf((pc(&SPEED) - 0.5) * 2.0) }

/// The machine at the FM-1's rate: one mono sample in, (left, right) out.
pub struct Machine {
    rate: f32,
    tape: Vec<f32>,
    at: usize,
    /// the speed the tape really runs at (it follows the slider slowly, as a motor does)
    speed: f32,
    wow_t: f32,
    flut_t: f32,
    drift: f32,
    seed: u32,
    // the replay chain: highs and lows lost each pass
    lp: f32,
    hp: f32,
    // the record amp's warmth on the way in
    in_lp: f32,
}

impl Machine {
    pub fn new(rate: f32) -> Machine {
        Machine { rate, tape: vec![0.0; (rate * MAX_S) as usize + 8], at: 0, speed: speed(), wow_t: 0.0, flut_t: 0.0, drift: 0.0, seed: 22222, lp: 0.0, hp: 0.0, in_lp: 0.0 }
    }

    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// The tape `back` samples behind the record head (between samples: linear).
    fn read(&self, back: f32) -> f32 {
        let n = self.tape.len();
        let back = back.clamp(1.0, (n - 3) as f32);
        let pos = self.at as f32 + n as f32 - back;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        let (a, b) = (self.tape[i % n], self.tape[(i + 1) % n]);
        a + (b - a) * f
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let (swell, wear, echo) = (pc(&SWELL), pc(&WEAR), pc(&ECHO));
        let r = self.rate;
        // the motor: about half a second to reach a new speed (the pitch slides meanwhile)
        self.speed += (speed() - self.speed) * coef(2.0, r);
        // wow (slow, ~0.7 Hz, and a wandering drift) and flutter (~9 Hz), more with wear
        self.wow_t = (self.wow_t + 0.7 / r) % 1.0;
        self.flut_t = (self.flut_t + 9.0 / r) % 1.0;
        let n = self.noise();
        self.drift += (n * 0.5 - self.drift) * coef(0.3, r);
        let wobble = 1.0 + wear * (0.0035 * (TAU * self.wow_t).sin() + 0.0012 * (TAU * self.flut_t).sin() + 0.004 * self.drift);
        // the heads: each one heard is an echo; Short a little left, Medium in the middle, Long a little right
        let mut sum = 0.0;
        let (mut l, mut rr) = (0.0, 0.0);
        let mut on = 0;
        for (h, ms) in HEAD_MS.iter().enumerate() {
            if !HEADS[h].load(Ordering::Relaxed) {
                continue;
            }
            on += 1;
            let v = self.read(ms / 1000.0 * r / self.speed * wobble);
            sum += v;
            let pan = [0.3, 0.5, 0.7][h];
            l += v * (1.0 - pan) * 2.0;
            rr += v * pan * 2.0;
        }
        // what goes back on the tape: the input, warmed, plus the heads (SWELL), each pass losing highs and lows and
        // squashed by the tape (so it sings, never explodes); hiss with wear
        self.in_lp += coef(9000.0, r) * (x - self.in_lp);
        // (the heads averaged on the way back: three heads sing no sooner than one)
        let back = sum / (on.max(1) as f32) * swell * 1.08;
        self.lp += coef(5200.0 - 3200.0 * wear, r) * (back - self.lp);
        self.hp += coef(90.0, r) * (self.lp - self.hp);
        let fed = self.lp - self.hp;
        let hiss = self.noise() * 0.0015 * wear;
        let rec = self.in_lp + fed;
        self.tape[self.at] = (rec * 1.4).tanh() / 1.4 + hiss;
        self.at = (self.at + 1) % self.tape.len();
        let k = echo * 0.6 / (on.max(1) as f32).sqrt();
        (x + l * k, x + rr * k)
    }
}

#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct TapeEcho {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: AtomicBool = AtomicBool::new(false);

/// Floyd is playing now.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for TapeEcho {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(cab: &Mutex<Machine>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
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

impl TapeEcho {
    /// Starts Floyd; none (with why) when the FM-1 sends no sound to this computer or there's nowhere
    /// to play.
    pub fn start() -> Result<TapeEcho, &'static str> {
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
        let cab = Arc::new(Mutex::new(Machine::new(in_rate)));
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
        Ok(TapeEcho { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static TURN: Mutex<()> = Mutex::new(());

    fn set(speed: u32, swell: u32, wear: u32, heads: [bool; 3]) {
        SPEED.store(speed, Ordering::Relaxed);
        SWELL.store(swell, Ordering::Relaxed);
        WEAR.store(wear, Ordering::Relaxed);
        ECHO.store(50, Ordering::Relaxed);
        for (h, on) in HEADS.iter().zip(heads) {
            h.store(on, Ordering::Relaxed);
        }
    }
    fn reset() { set(50, 40, 35, [true, false, true]); }
    /// A click, then silence: where the first echo comes back (seconds).
    fn first_echo(m: &mut Machine) -> f32 {
        let mut out = vec![m.next(0.8).0];
        for _ in 0..(m.rate * 0.7) as usize { out.push(m.next(0.0).0); }
        let i = out.iter().skip(10).position(|v| v.abs() > 0.05).map(|i| i + 10).unwrap_or(0);
        i as f32 / m.rate
    }

    #[test]
    fn each_head_echoes_at_its_place_and_speed_moves_them() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for (h, ms) in HEAD_MS.iter().enumerate() {
            let mut heads = [false; 3];
            heads[h] = true;
            set(50, 0, 0, heads);
            let t = first_echo(&mut Machine::new(48000.0));
            assert!((t * 1000.0 - ms).abs() < 3.0, "head {h}: {t}");
        }
        set(100, 0, 0, [true, false, false]);      // double speed: half the time
        let t = first_echo(&mut Machine::new(48000.0));
        assert!((t * 1000.0 - 55.0).abs() < 3.0, "fast: {t}");
        set(0, 0, 0, [true, false, false]);        // half speed: twice
        let t = first_echo(&mut Machine::new(48000.0));
        assert!((t * 1000.0 - 220.0).abs() < 3.0, "slow: {t}");
        reset();
    }

    #[test]
    fn swell_makes_repeats_and_never_runs_away() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // no swell: one echo, then quiet
        set(50, 0, 0, [true, false, false]);
        let mut m = Machine::new(48000.0);
        m.next(0.8);
        let late: f32 = (0..48000).map(|_| m.next(0.0).0.abs()).skip(12000).fold(0.0, f32::max);
        assert!(late < 0.01, "no swell: {late}");
        // full swell, a loud chord for 5 s: it sings but stays bounded and finite
        set(50, 100, 100, [true, true, true]);
        let mut m = Machine::new(48000.0);
        let mut peak = 0.0f32;
        for i in 0..(48000 * 5) {
            let x = if i < 48000 { 0.6 * (TAU * 220.0 * i as f32 / 48000.0).sin() } else { 0.0 };
            let (l, r) = m.next(x);
            assert!(l.is_finite() && r.is_finite());
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(peak < 2.0, "peak {peak}");
        reset();
    }

    #[test]
    fn no_heads_is_the_fm1_alone() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        set(50, 80, 50, [false, false, false]);
        let mut m = Machine::new(48000.0);
        for i in 0..4800 {
            let x = 0.3 * (TAU * 440.0 * i as f32 / 48000.0).sin();
            let (l, r) = m.next(x);
            assert!((l - x).abs() < 1e-6 && (r - x).abs() < 1e-6);
        }
        reset();
    }
}

#[cfg(test)]
mod offline {
    /// TAPE_IN raw f32le mono 48 kHz through the same Machine as the button, to TAPE_OUT f32le stereo.
    /// TAPE_SET "speed swell wear echo s m l" (percent, heads 0/1). cargo test --release offline_tape -- --ignored
    #[test]
    #[ignore]
    fn offline_tape() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("TAPE_IN").unwrap(), std::env::var("TAPE_OUT").unwrap());
        let v: Vec<u32> = std::env::var("TAPE_SET").unwrap().split_whitespace().filter_map(|x| x.parse().ok()).collect();
        for (a, x) in [&super::SPEED, &super::SWELL, &super::WEAR, &super::ECHO].iter().zip(&v) {
            a.store(*x, Ordering::Relaxed);
        }
        for (h, x) in super::HEADS.iter().zip(v.iter().skip(4)) {
            h.store(*x != 0, Ordering::Relaxed);
        }
        let raw = std::fs::read(i).unwrap();
        let mut d = super::Machine::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for b in raw.chunks_exact(4) {
            let (l, r) = d.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

//! Studio: the FM-1's sound through a 1960s London studio, inspired by the Waves Abbey Road Collection. The chain a
//! record went through there: a tube tape machine (J37-style: warm saturation, a bump in the lows, the top gently
//! rounded), a tube compressor (RS124-style: slow, soft, it pulls loud notes down and lifts the room), then the echo
//! chamber, fed by a tape echo (the STEED trick: a delayed, darkened, repeating feed into a real reverberant room).
//! Any firmware: the FM-1's USB sound comes in (as Leslie's) and comes out of this computer through the studio.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The sliders (percent): TAPE, COMPRESS, CHAMBER, ECHO, LEVEL.
pub static TAPE: AtomicU32 = AtomicU32::new(40);
pub static COMPRESS: AtomicU32 = AtomicU32::new(40);
pub static CHAMBER: AtomicU32 = AtomicU32::new(35);
pub static ECHO: AtomicU32 = AtomicU32::new(25);
pub static LEVEL: AtomicU32 = AtomicU32::new(100);
pub const DEFAULTS: [u32; 5] = [40, 40, 35, 25, 100];

fn pc(a: &AtomicU32) -> f32 { a.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed).min(150) as f32 / 100.0 }

/// The tape echo's delay (the STEED feed, ms) and how much of each repeat comes back.
const ECHO_MS: f32 = 110.0;
const ECHO_BACK: f32 = 0.42;
/// The chamber: eight damped combs and four allpasses a side (Freeverb's lengths at 44.1 kHz), a bright stone room.
const COMBS: [f32; 8] = [1116.0, 1188.0, 1277.0, 1356.0, 1422.0, 1491.0, 1557.0, 1617.0];
const ALLS: [f32; 4] = [556.0, 441.0, 341.0, 225.0];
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

/// One-pole filter coefficient for a corner frequency.
fn coef(hz: f32, rate: f32) -> f32 { 1.0 - (-TAU * hz / rate).exp() }

/// The whole studio at the FM-1's rate: one mono sample in, (left, right) out.
pub struct Desk {
    rate: f32,
    // tape
    bump_lp: f32,
    top_lp: f32,
    // compressor
    env: f32,
    gain: f32,
    // echo and chamber
    echo: Vec<f32>,
    echo_at: usize,
    echo_hp: f32,
    echo_lp: f32,
    combs: [Vec<Comb>; 2],
    alls: [Vec<Allpass>; 2],
    send_hp: f32,
}

impl Desk {
    pub fn new(rate: f32) -> Desk {
        let k = rate / 44100.0;
        let side = |off: f32| COMBS.iter().map(|&l| Comb::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        let alls = |off: f32| ALLS.iter().map(|&l| Allpass::new(((l + off) * k) as usize)).collect::<Vec<_>>();
        Desk {
            rate,
            bump_lp: 0.0,
            top_lp: 0.0,
            env: 0.0,
            gain: 1.0,
            echo: vec![0.0; (rate * ECHO_MS / 1000.0) as usize],
            echo_at: 0,
            echo_hp: 0.0,
            echo_lp: 0.0,
            combs: [side(0.0), side(SPREAD)],
            alls: [alls(0.0), alls(SPREAD)],
            send_hp: 0.0,
        }
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let (tape, comp, cham, echo) = (pc(&TAPE), pc(&COMPRESS), pc(&CHAMBER), pc(&ECHO));
        let r = self.rate;
        // --- tape: a bump around 80 Hz, a soft tube-and-tape saturation (a little even harmonic), the top rounded
        self.bump_lp += coef(110.0, r) * (x - self.bump_lp);
        let mut y = x + self.bump_lp * 0.4 * tape;
        let drive = 1.0 + 3.0 * tape;
        let biased = y * drive + 0.15 * tape;
        y = (biased.tanh() - (0.15 * tape).tanh()) / drive;
        self.top_lp += coef(18000.0 - 6000.0 * tape, r) * (y - self.top_lp);
        y = self.top_lp;
        // --- compressor: a slow tube compressor, soft knee; the threshold falls as the slider rises, made up after
        let a = if y.abs() > self.env { coef(1.0 / 0.012, r) } else { coef(1.0 / 0.35, r) };
        self.env += a * (y.abs() - self.env);
        let thr = 0.35 - 0.3 * comp;
        let over = (self.env / thr).max(1.0);
        let ratio = 1.0 + 4.0 * comp;
        let want = over.powf(1.0 / ratio - 1.0);
        self.gain += (want - self.gain) * coef(1.0 / 0.05, r);
        y *= self.gain * (1.0 + 1.2 * comp);
        // --- the tape echo (STEED): delayed, low and high cut, fed back, into the chamber's send
        let n = self.echo.len();
        let rep = self.echo[self.echo_at];
        self.echo_lp += coef(5000.0, r) * (rep - self.echo_lp);
        self.echo_hp += coef(300.0, r) * (self.echo_lp - self.echo_hp);
        let rep = self.echo_lp - self.echo_hp;
        self.echo[self.echo_at] = y + rep * ECHO_BACK * echo;
        self.echo_at = (self.echo_at + 1) % n;
        // --- the chamber: the send's lows cut (as the studio did), a bright stone room
        let send = y + rep * echo * 1.5;
        self.send_hp += coef(200.0, r) * (send - self.send_hp);
        let into = (send - self.send_hp) * 0.015 * cham;
        let mut wet = [0.0f32; 2];
        for s in 0..2 {
            let mut v: f32 = self.combs[s].iter_mut().map(|c| c.next(into, 0.86, 0.25)).sum();
            for ap in self.alls[s].iter_mut() {
                v = ap.next(v);
            }
            wet[s] = v;
        }
        let echo_heard = rep * echo * 0.35;
        (y + wet[0] + echo_heard, y + wet[1] + echo_heard)
    }
}

#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct Studio {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: AtomicBool = AtomicBool::new(false);

/// Studio is playing now.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Studio {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(cab: &Mutex<Desk>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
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

impl Studio {
    /// Starts Studio; none (with why) when the FM-1 sends no sound to this computer or there's nowhere
    /// to play.
    pub fn start() -> Result<Studio, &'static str> {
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
        let cab = Arc::new(Mutex::new(Desk::new(in_rate)));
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
        Ok(Studio { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The tests share the sliders: they take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn set(v: [u32; 4]) {
        for (a, x) in [&TAPE, &COMPRESS, &CHAMBER, &ECHO].iter().zip(v) {
            a.store(x, Ordering::Relaxed);
        }
    }
    fn tone(d: &mut Desk, hz: f32, amp: f32, secs: f32) -> Vec<(f32, f32)> {
        let n = (d.rate * secs) as usize;
        (0..n).map(|i| d.next(amp * (TAU * hz * i as f32 / d.rate).sin())).collect()
    }
    fn rms(v: &[(f32, f32)]) -> f32 { (v.iter().map(|(l, _)| l * l).sum::<f32>() / v.len() as f32).sqrt() }

    #[test]
    fn the_compressor_brings_loud_and_quiet_closer() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let spread = |c| {
            set([0, c, 0, 0]);
            let loud = rms(&tone(&mut Desk::new(48000.0), 440.0, 0.6, 1.0)[24000..]);
            let quiet = rms(&tone(&mut Desk::new(48000.0), 440.0, 0.06, 1.0)[24000..]);
            20.0 * (loud / quiet).log10()
        };
        let (off, on) = (spread(0), spread(100));
        assert!(off > 18.0 && on < off - 6.0, "off {off} dB, on {on} dB");
        set([40, 40, 35, 25]);
    }

    #[test]
    fn tape_adds_harmonics() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        // a 500 Hz tone: the 2nd and 3rd harmonics against the fundamental (Goertzel), more with tape
        let thd = |t| {
            set([t, 0, 0, 0]);
            let v: Vec<f32> = tone(&mut Desk::new(48000.0), 500.0, 0.5, 0.5)[4800..].iter().map(|(l, _)| *l).collect();
            let mag = |hz: f32| {
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for (i, x) in v.iter().enumerate() {
                    let ph = TAU * hz * i as f32 / 48000.0;
                    re += x * ph.cos();
                    im += x * ph.sin();
                }
                (re * re + im * im).sqrt()
            };
            (mag(1000.0) + mag(1500.0)) / mag(500.0)
        };
        let (dry, warm) = (thd(0), thd(100));
        assert!(warm > dry * 3.0 && warm > 0.02, "dry {dry} warm {warm}");
        set([40, 40, 35, 25]);
    }

    #[test]
    fn chamber_and_echo_leave_a_tail_only_when_up() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let tail = |v: [u32; 4]| {
            set(v);
            let mut d = Desk::new(48000.0);
            tone(&mut d, 440.0, 0.3, 0.3);
            (0..24000).map(|_| d.next(0.0).0.abs()).skip(2400).fold(0.0f32, f32::max)
        };
        assert!(tail([0, 0, 0, 0]) < 1e-3, "dry: {}", tail([0, 0, 0, 0]));
        assert!(tail([0, 0, 100, 0]) > 0.005, "chamber: {}", tail([0, 0, 100, 0]));
        assert!(tail([0, 0, 0, 100]) > 0.01, "echo: {}", tail([0, 0, 0, 100]));
        set([40, 40, 35, 25]);
    }

    #[test]
    fn it_stays_about_as_loud_as_the_fm1() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for v in [[0, 0, 0, 0], [40, 40, 35, 25], [100, 100, 100, 100]] {
            set(v);
            let out = tone(&mut Desk::new(48000.0), 440.0, 0.3, 2.0);
            let peak = out.iter().fold(0.0f32, |m, (l, r)| m.max(l.abs()).max(r.abs()));
            assert!(peak > 0.1 && peak < 0.9, "{v:?}: {peak}");
            assert!(out.iter().all(|(l, r)| l.is_finite() && r.is_finite()));
        }
        set([40, 40, 35, 25]);
    }
}

#[cfg(test)]
mod offline {
    /// STUDIO_IN raw f32le mono 48 kHz through the same Desk as the button, to STUDIO_OUT f32le stereo.
    /// STUDIO_SET "tape compress chamber echo" (percent). cargo test --release offline_studio -- --ignored
    #[test]
    #[ignore]
    fn offline_studio() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("STUDIO_IN").unwrap(), std::env::var("STUDIO_OUT").unwrap());
        let set: Vec<u32> = std::env::var("STUDIO_SET").unwrap().split_whitespace().filter_map(|x| x.parse().ok()).collect();
        for (a, x) in [&super::TAPE, &super::COMPRESS, &super::CHAMBER, &super::ECHO].iter().zip(set) {
            a.store(x, Ordering::Relaxed);
        }
        let raw = std::fs::read(i).unwrap();
        let mut d = super::Desk::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for b in raw.chunks_exact(4) {
            let (l, r) = d.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&l.to_le_bytes());
            out.extend_from_slice(&r.to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

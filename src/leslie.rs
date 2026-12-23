//! Leslie: the FM-1's sound through a spinning speaker, the 1960s organ sound (Hammond + Leslie 122: "Whiter Shade
//! of Pale", "Green Onions", the Doors). A real Leslie splits the sound: the highs go up into a spinning horn, the
//! lows down into a spinning drum. As each turns, the sound comes toward you and goes away: its pitch wavers (Doppler),
//! it swells and fades, and it sweeps from left to right. Two speeds: Slow ("chorale") and Fast ("tremolo"), and the
//! famous part: the switch between them, where the heavy drum takes seconds to catch up with the light horn.
//! Any firmware: the FM-1's USB sound comes in (as Double's), the spinning speaker plays on this computer's sound.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Fast (tremolo) or Slow (chorale): the half-moon switch on an organ.
pub static FAST: AtomicBool = AtomicBool::new(false);
/// The sliders: DRIVE how hard the Leslie's tube amp is pushed (percent), LEVEL how loud (percent), WIDTH how far it
/// sweeps left and right (percent).
pub static DRIVE: AtomicU32 = AtomicU32::new(30);
pub static LEVEL: AtomicU32 = AtomicU32::new(110);
pub static WIDTH: AtomicU32 = AtomicU32::new(80);
pub const DEFAULTS: [u32; 3] = [30, 110, 80];

/// Turns a second: (slow, fast). A Leslie 122: horn ~0.8 / ~6.7, drum ~0.7 / ~5.8.
const HORN_HZ: (f32, f32) = (0.83, 6.7);
const DRUM_HZ: (f32, f32) = (0.67, 5.8);
/// How long each takes to change speed (seconds, speeding up / slowing down): the horn is light, the drum heavy.
const HORN_TIME: (f32, f32) = (0.7, 1.2);
const DRUM_TIME: (f32, f32) = (3.5, 5.0);
/// Where the highs and lows split (the Leslie's crossover).
const CROSSOVER_HZ: f32 = 800.0;

fn drive() -> f32 { DRIVE.load(Ordering::Relaxed).min(100) as f32 / 100.0 }
fn level() -> f32 { LEVEL.load(Ordering::Relaxed) as f32 / 100.0 }
fn width() -> f32 { WIDTH.load(Ordering::Relaxed).min(100) as f32 / 100.0 }

/// A two-pole filter (RBJ biquad), for the crossover and the cabinet's colour.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    fn make(rate: f32, kind: u8, hz: f32, q: f32, db: f32) -> Biquad {
        let w = TAU * hz / rate;
        let (cw, sw) = (w.cos(), w.sin());
        let al = sw / (2.0 * q);
        let g = 10f32.powf(db / 40.0);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            0 => ((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + al, -2.0 * cw, 1.0 - al),          // low pass
            1 => ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + al, -2.0 * cw, 1.0 - al),       // high pass
            _ => (1.0 + al * g, -2.0 * cw, 1.0 - al * g, 1.0 + al / g, -2.0 * cw, 1.0 - al / g),         // peak
        };
        Biquad { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], z: [0.0; 2] }
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// One spinning part: its angle, its speed (which follows the switch slowly), and the delay line the microphones read
/// it from (each hears it at its own distance: the Doppler).
struct Rotor {
    angle: f32,
    hz: f32,
    line: Vec<f32>,
    at: usize,
}

impl Rotor {
    fn new(rate: f32, start: f32, hz: f32) -> Rotor {
        Rotor { angle: start, hz, line: vec![0.0; (rate * 0.012) as usize + 4], at: 0 }
    }

    /// Speed toward `target` (one-pole: `time` seconds to get most of the way), then one step around.
    fn spin(&mut self, rate: f32, target: f32, time: (f32, f32)) {
        let t = if target > self.hz { time.0 } else { time.1 };
        self.hz += (target - self.hz) * (1.0 / (t * rate)).min(1.0);
        self.angle = (self.angle + self.hz / rate) % 1.0;
    }

    fn write(&mut self, x: f32) {
        self.line[self.at] = x;
        self.at = (self.at + 1) % self.line.len();
    }

    /// The sound `ms` milliseconds ago (between samples: linear).
    fn read(&self, rate: f32, ms: f32) -> f32 {
        let n = self.line.len();
        let pos = self.at as f32 + 2.0 * n as f32 - 1.0 - ms * rate / 1000.0;
        let i = pos.floor() as usize;
        let f = pos - pos.floor();
        let (a, b) = (self.line[i % n], self.line[(i + 1) % n]);
        a + (b - a) * f
    }

    /// What a microphone at `mic` (a fraction of a turn round the cabinet) hears: the mouth's sound from as far away as
    /// it is now (base +- depth ms: the pitch rises as it comes, falls as it goes), louder the more it points at the
    /// microphone (`beam`: how narrow its beam is), plus its sound off the cabinet's back wall (the throb).
    fn mic(&self, rate: f32, mic: f32, base: f32, depth: f32, beam: f32, floor: f32) -> f32 {
        let a = (self.angle - mic) * TAU;
        let c = a.cos();
        let face = ((1.0 + c) * 0.5).powf(beam);
        let direct = self.read(rate, base - depth * c) * (floor + (1.0 - floor) * face);
        let back = self.read(rate, base + 1.6 - depth * 0.7 * (a + 2.4).cos()) * 0.16;
        direct + back
    }
}

/// The spinning speaker as it plays (at the FM-1's rate): mono in, left and right out.
pub struct Cabinet {
    rate: f32,
    /// The crossover (two two-pole filters each way: steep, as the Leslie's), and the colours: the horn's honk (its
    /// throat rings near 1.5 kHz, nothing much above 6 kHz) and the wooden box's thump (near 110 Hz).
    lo: [Biquad; 2],
    hi: [Biquad; 2],
    honk: Biquad,
    horn_top: Biquad,
    box_tone: Biquad,
    horn: Rotor,
    drum: Rotor,
}

impl Cabinet {
    pub fn new(rate: f32) -> Cabinet {
        let fast = FAST.load(Ordering::Relaxed);
        let pick = |p: (f32, f32)| if fast { p.1 } else { p.0 };
        let q = std::f32::consts::FRAC_1_SQRT_2;
        Cabinet {
            rate,
            lo: [Biquad::make(rate, 0, CROSSOVER_HZ, q, 0.0); 2],
            hi: [Biquad::make(rate, 1, CROSSOVER_HZ, q, 0.0); 2],
            honk: Biquad::make(rate, 2, 1500.0, 1.4, 6.0),
            horn_top: Biquad::make(rate, 0, 5500.0, 0.9, 0.0),
            box_tone: Biquad::make(rate, 2, 110.0, 1.2, 3.0),
            horn: Rotor::new(rate, 0.0, pick(HORN_HZ)),
            drum: Rotor::new(rate, 0.37, pick(DRUM_HZ)),
        }
    }

    /// How fast the horn and the drum turn now (turns a second).
    pub fn speeds(&self) -> (f32, f32) {
        (self.horn.hz, self.drum.hz)
    }

    pub fn next(&mut self, x: f32) -> (f32, f32) {
        let fast = FAST.load(Ordering::Relaxed);
        let pick = |p: (f32, f32)| if fast { p.1 } else { p.0 };
        // the tube amp: a little warm grit, pushed harder with Drive (the level stays about the same)
        let d = drive();
        let g = 1.0 + d * 6.0;
        let x = (x * g).tanh() / g;                   // (quiet sounds pass at the same level; loud ones round off)
        // the crossover: lows to the drum, highs to the horn (steep: each hears only its own)
        let lo = self.lo[0].run(x);
        let lo = self.lo[1].run(lo);
        let hi = self.hi[0].run(x);
        let hi = self.hi[1].run(hi);
        let hi = self.horn_top.run(self.honk.run(hi));
        let lo = self.box_tone.run(lo);
        self.horn.spin(self.rate, pick(HORN_HZ), HORN_TIME);
        self.drum.spin(self.rate, pick(DRUM_HZ), DRUM_TIME);
        self.horn.write(hi);
        self.drum.write(lo);
        // two microphones either side of the cabinet (Width: how far apart; none = one microphone in front).
        // The horn: about 0.45 ms nearer and farther (its mouth swings ~15 cm), a narrow beam; the drum's scoop: a
        // little Doppler and a wide beam (it's mostly the swell and fade you hear from it).
        let spread = 0.21 * width();
        let rate = self.rate;
        let ear = |m: f32, h: &Rotor, dr: &Rotor| h.mic(rate, m, 4.0, 0.45, 1.6, 0.18) * 1.15 + dr.mic(rate, m, 4.0, 0.25, 0.8, 0.45);
        let l = ear(-spread, &self.horn, &self.drum);
        let r = ear(spread, &self.horn, &self.drum);
        // (about as loud as the sound went in)
        (l * 0.95, r * 0.95)
    }
}

/// The left/right pairs waiting for the output (FM-1 rate), and where the output reads.
#[derive(Default)]
struct Pipe {
    q: VecDeque<(f32, f32)>,
    pos: f32,
}

/// Running while kept: both streams stop when it's dropped.
pub struct Leslie {
    _input: cpal::Stream,
    _output: cpal::Stream,
}

static ON: AtomicBool = AtomicBool::new(false);
/// The horn's speed now (thousandths of a turn a second), for the bar: you see it spin up and down.
pub static HORN_NOW: AtomicU32 = AtomicU32::new(0);

/// Leslie is playing now.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

impl Drop for Leslie {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
    }
}

fn take<T: Copy>(cab: &Mutex<Cabinet>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut c), Ok(mut p)) = (cab.lock(), pipe.lock()) else { return };
    for frame in data.chunks(channels.max(1)) {
        let mono = frame.iter().map(|&v| s(v)).sum::<f32>() / frame.len() as f32;
        p.q.push_back(c.next(mono));
    }
    HORN_NOW.store((c.speeds().0 * 1000.0) as u32, Ordering::Relaxed);
    // never more than ~200 ms behind (the output stopped or runs slow): drop the oldest
    let most = (c.rate * 0.2) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Leslie {
    /// Starts the spinning speaker; none (with why) when the FM-1 sends no sound to this computer or there's nowhere
    /// to play.
    pub fn start() -> Result<Leslie, &'static str> {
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
        let cab = Arc::new(Mutex::new(Cabinet::new(in_rate)));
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
        Ok(Leslie { _input: input, _output: output })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The tests share the Slow / Fast switch: they take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn tone(c: &mut Cabinet, hz: f32, secs: f32) -> Vec<(f32, f32)> {
        let n = (c.rate * secs) as usize;
        (0..n).map(|i| c.next(0.3 * (TAU * hz * i as f32 / c.rate).sin())).collect()
    }

    #[test]
    fn fast_sweeps_left_and_right_about_seven_times_a_second() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        FAST.store(true, Ordering::Relaxed);
        let mut c = Cabinet::new(48000.0);
        let out = tone(&mut c, 2000.0, 2.0);
        // the left-minus-right loudness in 10 ms blocks: count its swings
        let blocks: Vec<f32> = out.chunks(480).map(|b| b.iter().map(|(l, r)| l.abs() - r.abs()).sum::<f32>()).collect();
        let crossings = blocks.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        let hz = crossings as f32 / 2.0 / 2.0;
        assert!(hz > 5.5 && hz < 8.0, "{hz}");
        FAST.store(false, Ordering::Relaxed);
    }

    #[test]
    fn the_drum_catches_up_slower_than_the_horn() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        FAST.store(false, Ordering::Relaxed);
        let mut c = Cabinet::new(48000.0);
        FAST.store(true, Ordering::Relaxed);
        tone(&mut c, 440.0, 1.0);
        let (h, d) = c.speeds();
        let horn_way = (h - HORN_HZ.0) / (HORN_HZ.1 - HORN_HZ.0);
        let drum_way = (d - DRUM_HZ.0) / (DRUM_HZ.1 - DRUM_HZ.0);
        assert!(horn_way > 0.7 && drum_way < 0.4, "horn {horn_way} drum {drum_way}");
        FAST.store(false, Ordering::Relaxed);
    }

    #[test]
    fn it_stays_about_as_loud_as_the_fm1() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        FAST.store(false, Ordering::Relaxed);
        let mut c = Cabinet::new(48000.0);
        let out = tone(&mut c, 440.0, 1.0);
        let peak = out.iter().fold(0.0f32, |m, (l, r)| m.max(l.abs()).max(r.abs()));
        assert!(peak > 0.15 && peak < 0.45, "{peak}");
    }
}

#[cfg(test)]
mod offline {
    /// A recording through the same Cabinet as the button: LESLIE_IN raw f32le mono 48 kHz, LESLIE_OUT f32le stereo.
    /// LESLIE_SWITCH (optional): seconds at which the switch flips (Slow -> Fast -> Slow…), e.g. "3 8".
    /// LESLIE_IN=a.f32 LESLIE_OUT=b.f32 cargo test --release offline_leslie -- --ignored
    #[test]
    #[ignore]
    fn offline_leslie() {
        use std::sync::atomic::Ordering;
        let (i, o) = (std::env::var("LESLIE_IN").unwrap(), std::env::var("LESLIE_OUT").unwrap());
        let flips: Vec<f32> = std::env::var("LESLIE_SWITCH").unwrap_or_default().split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let raw = std::fs::read(i).unwrap();
        super::FAST.store(false, Ordering::Relaxed);
        let mut c = super::Cabinet::new(48000.0);
        let mut out = Vec::with_capacity(raw.len() * 2);
        for (k, b) in raw.chunks_exact(4).enumerate() {
            let t = k as f32 / 48000.0;
            super::FAST.store(flips.iter().filter(|&&f| f <= t).count() % 2 == 1, Ordering::Relaxed);
            let (l, r) = c.next(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            out.extend_from_slice(&(l * super::level()).to_le_bytes());
            out.extend_from_slice(&(r * super::level()).to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

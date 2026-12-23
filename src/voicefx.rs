//! Sweeten Voice: a singer's microphone, cleaned and polished, out of this computer's speakers (or headphones).
//! The all-in-one vocal chain a studio builds from many plugins, in one switch:
//! low rumble cut (80 Hz), noise removal (a gentle gate that learns the room's hiss), harsh-ring removal (a cut
//! around 2.5-4.5 kHz that only works when that band sticks out), two compressors (a fast one for peaks, a slow
//! one that evens loud and soft lines), a de-esser (the "s" band turned down only when it's sharp), warmth and air
//! (Sweeten's shelves), soft tape saturation, and a limiter so it never clips. Mono in, the same on both sides out.
//! The same recipe as the FM-1 Gig page's (aikellogg.com/gig, voice.js). Self-contained: the Lab uses this file too.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// On while the microphone is being sweetened.
pub static ON: AtomicBool = AtomicBool::new(false);
/// How loud the voice comes out, percent (the app's slider; remembered).
pub static LEVEL: AtomicU32 = AtomicU32::new(100);
/// The microphone picked by name in the app (the Lab's Sing menu); empty: FM1_VOICE_INPUT or the default.
pub static PICK: Mutex<String> = Mutex::new(String::new());
/// The last ~50 ms's loudest sample, x1000 (the app's meter).
pub static METER: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Default)]
struct Bq {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Bq {
    fn make(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Bq {
        Bq { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], z: [0.0; 2] }
    }
    /// RBJ cookbook filters.
    fn highpass(rate: f32, hz: f32, q: f32) -> Bq {
        let w = 2.0 * PI * hz / rate;
        let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        Bq::make((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al)
    }
    fn bandpass(rate: f32, hz: f32, q: f32) -> Bq {
        let w = 2.0 * PI * hz / rate;
        let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        Bq::make(al, 0.0, -al, 1.0 + al, -2.0 * c, 1.0 - al)
    }
    fn peak(rate: f32, hz: f32, q: f32, db: f32) -> Bq {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * hz / rate;
        let (c, al) = (w.cos(), w.sin() / (2.0 * q));
        Bq::make(1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a)
    }
    fn shelf(rate: f32, hz: f32, db: f32, high: bool) -> Bq {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * hz / rate;
        let (cw, sw) = (w.cos(), w.sin());
        let s = 2.0 * a.sqrt() * (sw / 2.0 * 2f32.sqrt());
        if high {
            Bq::make(a * ((a + 1.0) + (a - 1.0) * cw + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cw), a * ((a + 1.0) + (a - 1.0) * cw - s),
                     (a + 1.0) - (a - 1.0) * cw + s, 2.0 * ((a - 1.0) - (a + 1.0) * cw), (a + 1.0) - (a - 1.0) * cw - s)
        } else {
            Bq::make(a * ((a + 1.0) - (a - 1.0) * cw + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cw), a * ((a + 1.0) - (a - 1.0) * cw - s),
                     (a + 1.0) + (a - 1.0) * cw + s, -2.0 * ((a - 1.0) + (a + 1.0) * cw), (a + 1.0) + (a - 1.0) * cw - s)
        }
    }
    /// New coefficients, the filter's memory kept (a moving cut).
    fn retune(&mut self, o: Bq) {
        self.b = o.b;
        self.a = o.a;
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// A level follower: fast up (attack) and slow down (release), seconds.
#[derive(Clone, Copy)]
struct Env {
    up: f32,
    down: f32,
    v: f32,
}
impl Env {
    fn new(rate: f32, attack: f32, release: f32) -> Env {
        Env { up: 1.0 - (-1.0 / (attack * rate)).exp(), down: 1.0 - (-1.0 / (release * rate)).exp(), v: 0.0 }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let k = if x > self.v { self.up } else { self.down };
        self.v += (x - self.v) * k;
        self.v
    }
}

fn db(x: f32) -> f32 { 20.0 * x.max(1e-9).log10() }
fn gain(d: f32) -> f32 { 10f32.powf(d / 20.0) }

/// The chain, one sample at a time.
pub struct Chain {
    rate: f32,
    hp: Bq,
    // auto level: brings any microphone, quiet or hot, to a good singing level (slowly, only while singing)
    agc_env: Env,
    agc_db: f32,
    // noise removal: the room's floor, learnt from the quietest moments
    gate_env: Env,
    floor: f32,
    gate_g: f32,
    // harsh ring: the 2.5-4.5 kHz band against the whole
    harsh_bp: Bq,
    harsh_env: Env,
    all_env: Env,
    harsh_cut: Bq,
    harsh_db: f32,
    tick: u32,
    // two compressors
    c1: Env,
    c2: Env,
    // de-esser: the band over 5.5 kHz
    ess_bp: Bq,
    ess_env: Env,
    ess_all: Env,
    ess_cut: Bq,
    ess_db: f32,
    // tone
    warm: Bq,
    presence: Bq,
    air: Bq,
    // limiter
    lim: Env,
    /// 0 off .. 1 on (a crossfade, no click)
    mix: f32,
}

// the settings (dB, seconds)
const AGC_TARGET: f32 = -20.0; // the voice's level after auto level (its envelope, dBFS)
const AGC_MOST: f32 = 30.0;
const GATE_OPEN: f32 = 8.0; // dB over the room's floor where the gate is fully open
const GATE_MOST: f32 = 18.0; // the most it turns hiss down
const HARSH_OVER: f32 = -9.0; // the harsh band's level against the whole where the cut starts
const HARSH_MOST: f32 = 6.0;
const C1: (f32, f32) = (-14.0, 4.0); // fast: threshold, ratio
const C2: (f32, f32) = (-26.0, 2.0); // slow leveller
const MAKEUP: f32 = 11.0;
const ESS_OVER: f32 = -12.0; // the "s" band against the whole where it is turned down
const ESS_MOST: f32 = 10.0;
const SAT: f32 = 1.6;
const CEILING: f32 = 0.89; // -1 dBFS

impl Chain {
    pub fn new(rate: f32) -> Chain {
        Chain {
            rate,
            hp: Bq::highpass(rate, 80.0, 0.707),
            agc_env: Env::new(rate, 0.05, 0.3),
            agc_db: 0.0,
            gate_env: Env::new(rate, 0.002, 0.12),
            floor: 0.001,
            gate_g: 1.0,
            harsh_bp: Bq::bandpass(rate, 3400.0, 1.2),
            harsh_env: Env::new(rate, 0.005, 0.08),
            all_env: Env::new(rate, 0.005, 0.08),
            harsh_cut: Bq::peak(rate, 3400.0, 1.4, 0.0),
            harsh_db: 0.0,
            tick: 0,
            c1: Env::new(rate, 0.002, 0.06),
            c2: Env::new(rate, 0.03, 0.4),
            ess_bp: Bq::highpass(rate, 5500.0, 0.707),
            ess_env: Env::new(rate, 0.001, 0.05),
            ess_all: Env::new(rate, 0.001, 0.05),
            ess_cut: Bq::shelf(rate, 4500.0, 0.0, true),
            ess_db: 0.0,
            warm: Bq::shelf(rate, 180.0, 2.5, false),
            presence: Bq::peak(rate, 5000.0, 0.9, 1.5),
            air: Bq::shelf(rate, 10000.0, 3.0, true),
            lim: Env::new(rate, 0.0005, 0.08),
            mix: 1.0,
        }
    }

    /// One microphone sample in, the sweetened sample out.
    pub fn run(&mut self, x: f32) -> f32 {
        let x = self.hp.run(x);
        // auto level: while the voice is clearly over the room (not in pauses), move toward AGC_TARGET, ~3 s
        let lv = self.agc_env.run(x.abs() * gain(self.agc_db));
        if lv > self.floor * gain(GATE_OPEN + 4.0) {
            let err = AGC_TARGET - db(lv);
            self.agc_db = (self.agc_db + err.clamp(-6.0, 6.0) / (3.0 * self.rate)).clamp(-12.0, AGC_MOST);
        }
        let x = x * gain(self.agc_db);
        // noise removal: learn the floor (falls fast to the quietest level, rises very slowly), then a soft gate
        let e = self.gate_env.run(x.abs());
        self.floor = if e < self.floor { self.floor + (e - self.floor) * 0.01 } else { self.floor * (1.0 + 0.3 / self.rate) };
        self.floor = self.floor.clamp(0.00003, 0.03);
        let over = db(e) - db(self.floor);
        let want = gain(-GATE_MOST * (1.0 - (over / GATE_OPEN).clamp(0.0, 1.0)));
        let k = if want > self.gate_g { 0.01 } else { 0.0005 }; // opens in ~2 ms, closes in ~50 ms
        self.gate_g += (want - self.gate_g) * k;
        let x = x * self.gate_g;
        // harsh ring: retune the cut every 32 samples from how much the band sticks out
        let h = self.harsh_env.run(self.harsh_bp.run(x).abs());
        let a = self.all_env.run(x.abs());
        self.tick = self.tick.wrapping_add(1);
        if self.tick % 32 == 0 {
            let stick = db(h) - db(a) - HARSH_OVER;
            let target = -(stick * 0.6).clamp(0.0, HARSH_MOST);
            self.harsh_db += (target - self.harsh_db) * 0.3;
            self.harsh_cut.retune(Bq::peak(self.rate, 3400.0, 1.4, self.harsh_db));
        }
        let x = self.harsh_cut.run(x);
        // fast compressor (peaks), then the slow one (lines), then makeup
        let l1 = db(self.c1.run(x.abs()));
        let x = x * gain(-((l1 - C1.0).max(0.0) * (1.0 - 1.0 / C1.1)));
        let l2 = db(self.c2.run(x.abs()));
        let x = x * gain(-((l2 - C2.0).max(0.0) * (1.0 - 1.0 / C2.1)) + MAKEUP);
        // de-esser: a high shelf over ~4.5 kHz that dips only while the "s" band is sharp (retuned every 32 samples)
        let s = self.ess_env.run(self.ess_bp.run(x).abs());
        let a2 = self.ess_all.run(x.abs()); // the whole, at the same point
        if self.tick % 32 == 0 {
            let sharp = db(s) - db(a2) - ESS_OVER;
            let target = -(sharp * 0.8).clamp(0.0, ESS_MOST);
            self.ess_db += (target - self.ess_db) * if target < self.ess_db { 0.5 } else { 0.05 };
            self.ess_cut.retune(Bq::shelf(self.rate, 4500.0, self.ess_db, true));
        }
        let x = self.ess_cut.run(x);
        // warmth, presence and air, then tape
        let x = self.air.run(self.presence.run(self.warm.run(x)));
        let x = (SAT * x).tanh() / SAT.tanh() * 0.7 + x * 0.3;
        // limiter
        let p = self.lim.run(x.abs()).max(x.abs()); // never over the ceiling, even on the first sample of a peak
        if p > CEILING { x * CEILING / p } else { x }
    }

    /// With the crossfade: the input itself while off (heard as nothing, the stream is closed then anyway).
    pub fn process(&mut self, x: f32) -> f32 {
        let target = if ON.load(Ordering::Relaxed) { 1.0 } else { 0.0 };
        self.mix += (target - self.mix) * (1.0 / (0.03 * self.rate)).min(1.0);
        self.run(x) * self.mix
    }
}

/// The running microphone: dropped, it stops.
pub struct Voice {
    _input: cpal::Stream,
    _output: cpal::Stream,
    pub mic: String,
}

/// The microphone to use: the one PICKed, else FM1_VOICE_INPUT (part of its name) if set, else the computer's default input, but never
/// the FM-1's own USB sound.
fn mic() -> Option<cpal::Device> {
    let host = cpal::default_host();
    let is_fm1 = |n: &str| { let n = n.to_lowercase(); n.contains("fm-1") || n.contains("fm1") || n.contains("felucca") || n.contains("m-vave") };
    let picked = PICK.lock().map(|p| p.clone()).unwrap_or_default();
    if !picked.is_empty() {
        if let Some(d) = host.input_devices().ok()?.find(|d| d.name().is_ok_and(|n| n == picked)) {
            return Some(d);
        }
    }
    if let Ok(want) = std::env::var("FM1_VOICE_INPUT") {
        let want = want.to_lowercase();
        if let Some(d) = host.input_devices().ok()?.find(|d| d.name().is_ok_and(|n| n.to_lowercase().contains(&want))) {
            return Some(d);
        }
    }
    let d = host.default_input_device()?;
    if d.name().is_ok_and(|n| !is_fm1(&n)) {
        return Some(d);
    }
    host.input_devices().ok()?.find(|d| d.name().is_ok_and(|n| !is_fm1(&n)))
}

/// The computer's speakers: FM1_VOICE_OUTPUT (part of a name) if set, else the default output.
fn speakers() -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Ok(want) = std::env::var("FM1_VOICE_OUTPUT") {
        let want = want.to_lowercase();
        if let Some(d) = host.output_devices().ok()?.find(|d| d.name().is_ok_and(|n| n.to_lowercase().contains(&want))) {
            return Some(d);
        }
    }
    host.default_output_device()
}

#[derive(Default)]
struct Pipe {
    q: VecDeque<f32>,
    pos: f32,
}

fn take<T: Copy>(chain: &Mutex<Chain>, pipe: &Mutex<Pipe>, data: &[T], channels: usize, s: impl Fn(T) -> f32) {
    let (Ok(mut c), Ok(mut p)) = (chain.lock(), pipe.lock()) else { return };
    let mut peak = 0.0f32;
    for frame in data.chunks(channels.max(1)) {
        // the loudest channel (a mic in input 1 or 2 of a two-input box, the other silent)
        let v = frame.iter().map(|&v| s(v)).fold(0.0f32, |m, v| if v.abs() > m.abs() { v } else { m });
        let y = c.process(v);
        peak = peak.max(y.abs());
        p.q.push_back(y);
    }
    METER.store((peak * 1000.0) as u32, Ordering::Relaxed);
    // never more than ~40 ms behind (a voice must stay with the singer): drop the oldest
    let most = (c.rate * 0.04) as usize;
    while p.q.len() > most {
        p.q.pop_front();
    }
}

impl Voice {
    /// Starts listening to the microphone; none (with why) when there's no microphone or nowhere to play.
    pub fn start() -> Result<Voice, &'static str> {
        let device = mic().ok_or("No microphone found on this computer")?;
        let name = device.name().unwrap_or_default();
        let out = speakers().ok_or("No sound output on this computer")?;
        let ic = device.default_input_config().map_err(|_| "Can't open the microphone")?;
        let oc = out.default_output_config().map_err(|_| "Can't open this computer's sound")?;
        let (in_rate, in_ch) = (ic.sample_rate().0 as f32, ic.channels() as usize);
        let (out_rate, out_ch) = (oc.sample_rate().0 as f32, oc.channels() as usize);
        let chain = Arc::new(Mutex::new(Chain::new(in_rate)));
        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let (c, p) = (chain.clone(), pipe.clone());
        let mut icfg = ic.config();
        icfg.buffer_size = cpal::BufferSize::Fixed(256); // small buffers: little delay between singing and hearing
        let build_in = |cfg: &cpal::StreamConfig| match ic.sample_format() {
            cpal::SampleFormat::F32 => { let (c, p) = (c.clone(), p.clone()); device.build_input_stream(cfg, move |d: &[f32], _: &_| take(&c, &p, d, in_ch, |s| s), |_| {}, None) }
            cpal::SampleFormat::I16 => { let (c, p) = (c.clone(), p.clone()); device.build_input_stream(cfg, move |d: &[i16], _: &_| take(&c, &p, d, in_ch, |s| s as f32 / 32768.0), |_| {}, None) }
            cpal::SampleFormat::I32 => { let (c, p) = (c.clone(), p.clone()); device.build_input_stream(cfg, move |d: &[i32], _: &_| take(&c, &p, d, in_ch, |s| s as f32 / 2147483648.0), |_| {}, None) }
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        };
        let input = build_in(&icfg).or_else(|_| build_in(&ic.config())).map_err(|_| "Can't open the microphone (is it allowed in System Settings, Privacy, Microphone?)")?;
        // the output: read at the microphone's rate (linear), keeping ~5 ms in hand so the clocks' drift never runs it dry
        let step = in_rate / out_rate;
        let hand = in_rate * 0.005;
        let p = pipe.clone();
        let fill = move |frames: usize, put: &mut dyn FnMut(usize, f32)| {
            let Ok(mut p) = p.lock() else { return };
            let lv = LEVEL.load(Ordering::Relaxed) as f32 / 100.0;
            for i in 0..frames {
                let have = p.q.len() as f32 - p.pos;
                let y = if have < 2.0 {
                    0.0
                } else {
                    let speed = step * (1.0 + ((have - hand) / hand * 0.002).clamp(-0.005, 0.005));
                    let j = p.pos.floor() as usize;
                    let f = p.pos - p.pos.floor();
                    let v = p.q[j] + (p.q[j + 1] - p.q[j]) * f;
                    p.pos += speed;
                    let gone = (p.pos.floor() as usize).min(p.q.len());
                    p.q.drain(..gone);
                    p.pos -= gone as f32;
                    v * lv
                };
                put(i, y);
            }
        };
        let mut ocfg = oc.config();
        ocfg.buffer_size = cpal::BufferSize::Fixed(256);
        let fill = Arc::new(Mutex::new(fill));
        let build_out = |cfg: &cpal::StreamConfig| match oc.sample_format() {
            cpal::SampleFormat::F32 => {
                let fill = fill.clone();
                out.build_output_stream(cfg, move |d: &mut [f32], _: &_| {
                    let n = d.len() / out_ch.max(1);
                    if let Ok(f) = fill.lock() { f(n, &mut |i, y| for ch in 0..out_ch { d[i * out_ch + ch] = y; }); }
                }, |_| {}, None)
            }
            cpal::SampleFormat::I16 => {
                let fill = fill.clone();
                out.build_output_stream(cfg, move |d: &mut [i16], _: &_| {
                    let n = d.len() / out_ch.max(1);
                    if let Ok(f) = fill.lock() { f(n, &mut |i, y| for ch in 0..out_ch { d[i * out_ch + ch] = (y.clamp(-1.0, 1.0) * 32767.0) as i16; }); }
                }, |_| {}, None)
            }
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        };
        let output = build_out(&ocfg).or_else(|_| build_out(&oc.config())).map_err(|_| "Can't open this computer's sound")?;
        ON.store(true, Ordering::Relaxed);
        input.play().map_err(|_| "Can't open the microphone")?;
        output.play().map_err(|_| "Can't open this computer's sound")?;
        Ok(Voice { _input: input, _output: output, mic: name })
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._input);
        let _ = cpal::traits::StreamTrait::pause(&self._output);
        ON.store(false, Ordering::Relaxed);
        METER.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: f32, hz: f32, amp: f32, secs: f32) -> Vec<f32> {
        (0..(rate * secs) as usize).map(|i| amp * (2.0 * PI * hz * i as f32 / rate).sin()).collect()
    }
    fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() }

    #[test]
    fn never_clips() {
        let mut c = Chain::new(48000.0);
        let y: Vec<f32> = tone(48000.0, 220.0, 1.0, 1.0).into_iter().map(|v| c.run(v * 3.0)).collect();
        assert!(y[4800..].iter().all(|v| v.abs() <= 0.9), "{}", y.iter().fold(0.0f32, |m, v| m.max(v.abs())));
    }

    #[test]
    fn evens_loud_and_soft() {
        let r = 48000.0;
        let (mut a, mut b) = (Chain::new(r), Chain::new(r));
        let loud: Vec<f32> = tone(r, 220.0, 0.5, 1.5).into_iter().map(|v| a.run(v)).collect();
        let soft: Vec<f32> = tone(r, 220.0, 0.05, 1.5).into_iter().map(|v| b.run(v)).collect();
        let (l, s) = (db(rms(&loud[48000..])), db(rms(&soft[48000..])));
        assert!(l - s < 12.0, "in 20 dB apart, out {:.1} dB apart", l - s); // 20 dB in, much closer out
    }

    #[test]
    fn hiss_alone_is_turned_down() {
        let r = 48000.0;
        let mut c = Chain::new(r);
        let mut seed = 1u32;
        let mut noise = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 9) as f32 / 8388608.0 - 1.0 };
        let n: Vec<f32> = (0..96000).map(|_| 0.002 * noise()).collect();
        let y: Vec<f32> = n.iter().map(|&v| c.run(v)).collect();
        // the hiss would come out ~+11 dB (makeup): the gate must take most of that back
        assert!(db(rms(&y[72000..])) < db(rms(&n[72000..])) + 2.0, "{:.1} vs {:.1}", db(rms(&y[72000..])), db(rms(&n[72000..])));
    }

    #[test]
    fn a_sharp_s_is_turned_down_more_than_a_vowel() {
        let r = 48000.0;
        let (mut a, mut b) = (Chain::new(r), Chain::new(r));
        let vowel: Vec<f32> = tone(r, 300.0, 0.3, 1.0).into_iter().map(|v| a.run(v)).collect();
        let ess: Vec<f32> = tone(r, 7500.0, 0.3, 1.0).into_iter().map(|v| b.run(v)).collect();
        let (e, v) = (db(rms(&ess[24000..])), db(rms(&vowel[24000..])));
        assert!(e < v - 3.0, "ess {e:.1} vowel {v:.1}");
    }
}

#[cfg(test)]
mod live {
    /// A real microphone for 4 s (sound through FM1_VOICE_OUTPUT, e.g. BlackHole): the meter must move.
    /// FM1_VOICE_INPUT="AIR 192" FM1_VOICE_OUTPUT=BlackHole cargo test --release live_voice -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_voice() {
        let v = super::Voice::start().expect("start");
        println!("mic: {}", v.mic);
        let mut most = 0;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            most = most.max(super::METER.load(std::sync::atomic::Ordering::Relaxed));
        }
        println!("loudest out: {most}/1000");
        drop(v);
        assert!(!super::ON.load(std::sync::atomic::Ordering::Relaxed));
    }
}

#[cfg(test)]
mod offline {
    /// A recording through the chain: VOICE_IN / VOICE_OUT raw f32le mono at 48 kHz.
    /// VOICE_IN=a.f32 VOICE_OUT=b.f32 cargo test --release offline_voice -- --ignored
    #[test]
    #[ignore]
    fn offline_voice() {
        let (i, o) = (std::env::var("VOICE_IN").unwrap(), std::env::var("VOICE_OUT").unwrap());
        let raw = std::fs::read(i).unwrap();
        let mut c = super::Chain::new(48000.0);
        let mut out = Vec::with_capacity(raw.len());
        for b in raw.chunks_exact(4) {
            out.extend_from_slice(&c.run(f32::from_le_bytes([b[0], b[1], b[2], b[3]])).to_le_bytes());
        }
        std::fs::write(o, out).unwrap();
    }
}

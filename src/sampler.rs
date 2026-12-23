//! Sampler: 16 pads of sounds beside the FM-1, in a window of its own (the FM-1's screen never shrinks).
//! Each pad plays a sample four ways: One-shot (plays it through), Loop (a clip that loops in time with the tempo,
//! starting on the bar), Slice (cut into equal pieces, each its own note or step) and Keys (played up and down the
//! keyboard; Auto-sample fills it from the FM-1, note by note). A 16-step sequencer (four patterns, swing), a
//! mixer (level, pan, mute, solo, echo and room for each pad), an echo and a room, recording from the FM-1's USB
//! sound, WAV files dropped on the window, and the kit kept between runs. It plays on this computer's sound.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke};
use serde_json::{json, Value};

pub const PADS: usize = 16;
pub const STEPS: usize = 16;
pub const PATTERNS: usize = 4;
const VOICES: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    OneShot,
    Loop,
    Slice,
    Keys,
}

impl Mode {
    fn key(self) -> &'static str {
        match self {
            Mode::OneShot => "oneshot",
            Mode::Loop => "loop",
            Mode::Slice => "slice",
            Mode::Keys => "keys",
        }
    }
    fn from_key(s: &str) -> Mode {
        match s {
            "loop" => Mode::Loop,
            "slice" => Mode::Slice,
            "keys" => Mode::Keys,
            _ => Mode::OneShot,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Mode::OneShot => "One-shot",
            Mode::Loop => "Loop",
            Mode::Slice => "Slice",
            Mode::Keys => "Keys",
        }
    }
    fn color(self) -> Color32 {
        match self {
            Mode::OneShot => Color32::from_rgb(52, 120, 200),
            Mode::Loop => Color32::from_rgb(40, 160, 110),
            Mode::Slice => Color32::from_rgb(190, 70, 140),
            Mode::Keys => Color32::from_rgb(130, 90, 200),
        }
    }
}

/// A sound: left and right, at its own rate.
pub struct Sample {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
    pub rate: f32,
}

impl Sample {
    fn len(&self) -> usize {
        self.l.len()
    }
    fn mono(l: Vec<f32>, rate: f32) -> Sample {
        Sample { r: l.clone(), l, rate }
    }
    #[inline]
    fn at(&self, pos: f64) -> (f32, f32) {
        let n = self.l.len();
        if n < 2 || pos < 0.0 {
            return (0.0, 0.0);
        }
        let i = pos as usize;
        if i + 1 >= n {
            return (0.0, 0.0);
        }
        let f = (pos - i as f64) as f32;
        (self.l[i] + (self.l[i + 1] - self.l[i]) * f, self.r[i] + (self.r[i + 1] - self.r[i]) * f)
    }
    fn peak(&self) -> f32 {
        self.l.iter().chain(self.r.iter()).fold(0.0f32, |m, x| m.max(x.abs()))
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Step {
    pub on: bool,
    pub accent: bool,
    /// Slice: which slice. Keys: semitones from the pad's root.
    pub val: i8,
}

#[derive(Clone)]
pub struct Pad {
    pub name: String,
    pub sample: Option<Arc<Sample>>,
    pub mode: Mode,
    pub level: f32,
    pub pan: f32,
    pub pitch: f32,
    pub start: f32,
    pub end: f32,
    pub slices: u8,
    pub beats: u8,
    pub root: u8,
    pub attack: f32,
    pub release: f32,
    pub cutoff: f32,
    pub reso: f32,
    pub reverse: bool,
    pub choke: u8,
    pub echo: f32,
    pub room: f32,
    pub mute: bool,
    pub solo: bool,
    /// Keys: sounds at their own notes (Auto-sample's), the nearest one plays.
    pub zones: Vec<(u8, Arc<Sample>)>,
    pub seq: [[Step; STEPS]; PATTERNS],
}

impl Pad {
    fn empty(n: usize) -> Pad {
        Pad {
            name: format!("PAD {}", n + 1),
            sample: None,
            mode: Mode::OneShot,
            level: 0.8,
            pan: 0.0,
            pitch: 0.0,
            start: 0.0,
            end: 1.0,
            slices: 8,
            beats: 8,
            root: 60,
            attack: 0.0,
            release: 0.25,
            cutoff: 1.0,
            reso: 0.0,
            reverse: false,
            choke: 0,
            echo: 0.0,
            room: 0.0,
            mute: false,
            solo: false,
            zones: Vec::new(),
            seq: [[Step::default(); STEPS]; PATTERNS],
        }
    }
    fn has_sound(&self) -> bool {
        self.sample.is_some() || !self.zones.is_empty()
    }
}

/// A two-pole low pass (state-variable, stereo): the pad's Cutoff and Resonance.
#[derive(Clone, Copy, Default)]
struct Svf {
    a: [f32; 2],
    b: [f32; 2],
}

struct Voice {
    pad: usize,
    note: u8,
    smp: Arc<Sample>,
    pos: f64,
    inc: f64,
    begin: f64,
    end: f64,
    looping: bool,
    reverse: bool,
    env: f32,
    att: f32,
    rel: f32,
    releasing: bool,
    gated: bool,
    gate_left: Option<u64>,
    gain: f32,
    svf: Svf,
    dead: bool,
}

/// The echo: ping-pong left and right, in time with the tempo.
struct Echo {
    l: Vec<f32>,
    r: Vec<f32>,
    at: usize,
    damp: [f32; 2],
}

/// The room (four combs and two all-passes a side, Freeverb's way).
struct Room {
    combs: Vec<(Vec<f32>, usize, f32)>,
    alls: Vec<(Vec<f32>, usize)>,
}

impl Room {
    fn new(rate: f32) -> Room {
        let k = rate / 44100.0;
        let mut combs = Vec::new();
        for (i, n) in [1116, 1188, 1277, 1356, 1139, 1211, 1300, 1379].iter().enumerate() {
            let n = ((*n as f32 + if i >= 4 { 23.0 } else { 0.0 }) * k) as usize;
            combs.push((vec![0.0; n.max(8)], 0, 0.0));
        }
        let alls = [556, 441, 579, 464].iter().map(|n| (vec![0.0; ((*n as f32) * k) as usize], 0)).collect();
        Room { combs, alls }
    }
    fn run(&mut self, x: f32, size: f32) -> (f32, f32) {
        let fb = 0.7 + 0.27 * size;
        let damp = 0.3;
        let mut out = [0.0f32; 2];
        for (i, (buf, at, store)) in self.combs.iter_mut().enumerate() {
            let y = buf[*at];
            *store = y * (1.0 - damp) + *store * damp;
            buf[*at] = x + *store * fb;
            *at = (*at + 1) % buf.len();
            out[i / 4] += y;
        }
        for (i, (buf, at)) in self.alls.iter_mut().enumerate() {
            let c = i / 2;
            let b = buf[*at];
            let y = -out[c] + b;
            buf[*at] = out[c] + b * 0.5;
            *at = (*at + 1) % buf.len();
            out[c] = y;
        }
        (out[0] * 0.12, out[1] * 0.12)
    }
}

pub struct Engine {
    pub rate: f32,
    pub pads: Vec<Pad>,
    voices: Vec<Voice>,
    pub bpm: f32,
    pub swing: f32,
    pub playing: bool,
    pub pattern: usize,
    pub next_pattern: usize,
    step: usize,
    pub cur: Option<usize>,
    to_next: f64,
    pub bars: u64,
    pub clip_on: [bool; PADS],
    pub clip_q: [Option<bool>; PADS],
    pub hit_at: [u64; PADS],
    pub clock: u64,
    pub metronome: bool,
    click: (u32, f32, f32),
    pub rec_steps: bool,
    pub echo_beats: f32,
    pub echo_fb: f32,
    pub echo_level: f32,
    pub room_size: f32,
    pub room_level: f32,
    pub master: f32,
    pub peak: f32,
    echo: Echo,
    room: Room,
}

impl Engine {
    fn new(rate: f32) -> Engine {
        Engine {
            rate,
            pads: (0..PADS).map(Pad::empty).collect(),
            voices: Vec::with_capacity(VOICES + 4),
            bpm: 100.0,
            swing: 0.0,
            playing: false,
            pattern: 0,
            next_pattern: 0,
            step: 0,
            cur: None,
            to_next: 0.0,
            bars: 0,
            clip_on: [false; PADS],
            clip_q: [None; PADS],
            hit_at: [0; PADS],
            clock: 0,
            metronome: false,
            click: (0, 0.0, 0.0),
            rec_steps: false,
            echo_beats: 0.75,
            echo_fb: 0.4,
            echo_level: 0.6,
            room_size: 0.6,
            room_level: 0.7,
            master: 0.8,
            peak: 0.0,
            echo: Echo { l: vec![0.0; (rate * 3.0) as usize], r: vec![0.0; (rate * 3.0) as usize], at: 0, damp: [0.0; 2] },
            room: Room::new(rate),
        }
    }

    fn step_len(&self) -> f64 {
        60.0 / self.bpm.clamp(30.0, 300.0) as f64 / 4.0 * self.rate as f64
    }

    /// A clip's speed: its whole length lasts `beats` beats at the tempo.
    fn clip_inc(&self, p: usize) -> f64 {
        let pad = &self.pads[p];
        let Some(s) = &pad.sample else { return 1.0 };
        let region = (pad.end - pad.start).max(0.001) as f64 * s.len() as f64;
        let want = pad.beats.max(1) as f64 * 60.0 / self.bpm.clamp(30.0, 300.0) as f64 * self.rate as f64;
        region / want
    }

    pub fn play(&mut self) {
        if !self.playing {
            self.playing = true;
            self.step = 0;
            self.to_next = 0.0;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.cur = None;
        for p in 0..PADS {
            if self.clip_on[p] {
                self.release_pad(p, 0.02);
            }
        }
        self.clip_on = [false; PADS];
        self.clip_q = [None; PADS];
    }

    /// A pad pressed (on screen, a key, or a MIDI note): `note` for Keys (and pitched One-shot), `slice` for Slice.
    pub fn press(&mut self, p: usize, note: Option<u8>, slice: Option<usize>, vel: f32) {
        if p >= PADS || !self.pads[p].has_sound() {
            return;
        }
        if self.pads[p].mode == Mode::Loop {
            let want = !(self.clip_on[p] ^ self.clip_q[p].is_some_and(|q| q != self.clip_on[p]));
            if self.playing {
                self.clip_q[p] = if want == self.clip_on[p] { None } else { Some(want) };
            } else if want {
                self.play();
                self.clip_q[p] = Some(true);
            }
            return;
        }
        let root = self.pads[p].root;
        let note = note.unwrap_or(root);
        if self.rec_steps && self.playing {
            let len = self.step_len();
            let at = if self.to_next < len / 2.0 { self.step } else { self.cur.unwrap_or(0) };
            let val = match self.pads[p].mode {
                Mode::Keys => (note as i32 - root as i32).clamp(-48, 48) as i8,
                Mode::Slice => slice.unwrap_or(0) as i8,
                _ => 0,
            };
            self.pads[p].seq[self.pattern][at] = Step { on: true, accent: vel > 0.85, val };
            if at == self.step {
                // it's played by the step itself in a moment: not twice
                return;
            }
        }
        self.trigger(p, note, slice, vel, None);
    }

    pub fn unpress(&mut self, p: usize, note: Option<u8>) {
        if p >= PADS {
            return;
        }
        let note = note.unwrap_or(self.pads[p].root);
        let rel = self.pads[p].release;
        let rate = self.rate;
        for v in self.voices.iter_mut().filter(|v| v.pad == p && v.note == note && v.gated && !v.releasing) {
            v.releasing = true;
            v.rel = rel_coef(rel, rate);
        }
    }

    fn release_pad(&mut self, p: usize, secs: f32) {
        let rate = self.rate;
        for v in self.voices.iter_mut().filter(|v| v.pad == p) {
            v.releasing = true;
            v.rel = rel_coef(secs, rate);
        }
    }

    fn trigger(&mut self, p: usize, note: u8, slice: Option<usize>, vel: f32, gate: Option<u64>) {
        let pad = &self.pads[p];
        let (smp, semis) = if pad.mode == Mode::Keys && !pad.zones.is_empty() {
            let z = pad.zones.iter().min_by_key(|z| (z.0 as i32 - note as i32).abs()).unwrap();
            (z.1.clone(), note as f32 - z.0 as f32 + pad.pitch)
        } else if let Some(s) = &pad.sample {
            let off = if matches!(pad.mode, Mode::Keys | Mode::OneShot) { note as f32 - pad.root as f32 } else { 0.0 };
            (s.clone(), off + pad.pitch)
        } else {
            return;
        };
        let n = smp.len() as f64;
        if n < 64.0 {
            return;
        }
        let (mut b, mut e) = (pad.start.min(pad.end) as f64 * n, pad.end.max(pad.start) as f64 * n);
        if pad.mode == Mode::Keys && !pad.zones.is_empty() {
            (b, e) = (0.0, n);
        }
        if e - b < 64.0 {
            e = (b + 64.0).min(n);
        }
        if pad.mode == Mode::Slice {
            if let Some(k) = slice {
                let cnt = pad.slices.max(1) as usize;
                let w = (e - b) / cnt as f64;
                b += (k % cnt) as f64 * w;
                e = b + w;
            }
        }
        let looping = pad.mode == Mode::Loop;
        let inc = if looping { self.clip_inc(p) } else { smp.rate as f64 / self.rate as f64 * 2f64.powf(semis as f64 / 12.0) };
        let choke = pad.choke;
        if choke > 0 {
            let rate = self.rate;
            let others: Vec<usize> = (0..PADS).filter(|&q| q != p && self.pads[q].choke == choke).collect();
            for v in self.voices.iter_mut().filter(|v| others.contains(&v.pad)) {
                v.releasing = true;
                v.rel = rel_coef(0.01, rate);
            }
        }
        if looping {
            self.release_pad(p, 0.01);
        }
        // the oldest gives way past 24 at once
        let live = self.voices.iter().filter(|v| !v.releasing).count();
        if live >= VOICES {
            let rate = self.rate;
            if let Some(v) = self.voices.iter_mut().find(|v| !v.releasing) {
                v.releasing = true;
                v.rel = rel_coef(0.005, rate);
            }
        }
        let pad = &self.pads[p];
        let att = if pad.attack <= 0.002 { 1.0 / (0.002 * self.rate) } else { 1.0 / (pad.attack * self.rate) };
        self.voices.push(Voice {
            pad: p,
            note,
            smp,
            pos: if pad.reverse { e - 1.0 } else { b },
            inc,
            begin: b,
            end: e,
            looping,
            reverse: pad.reverse,
            env: 0.0,
            att,
            rel: 0.0,
            releasing: false,
            gated: pad.mode == Mode::Keys,
            gate_left: gate,
            gain: vel.clamp(0.0, 1.0).powf(1.4),
            svf: Svf::default(),
            dead: false,
        });
        self.hit_at[p] = self.clock;
    }

    fn tick(&mut self) {
        let s = self.step;
        if s == 0 {
            self.pattern = self.next_pattern;
            self.bars += 1;
            for p in 0..PADS {
                match self.clip_q[p].take() {
                    Some(true) => {
                        self.clip_on[p] = true;
                        let root = self.pads[p].root;
                        self.trigger(p, root, None, 0.9, None);
                    }
                    Some(false) => {
                        self.clip_on[p] = false;
                        self.release_pad(p, 0.02);
                    }
                    None => {}
                }
            }
        }
        self.cur = Some(s);
        let len = self.step_len();
        for p in 0..PADS {
            let st = self.pads[p].seq[self.pattern][s];
            if !st.on || self.pads[p].mode == Mode::Loop || !self.pads[p].has_sound() {
                continue;
            }
            let vel = if st.accent { 1.0 } else { 0.72 };
            let root = self.pads[p].root;
            match self.pads[p].mode {
                Mode::Keys => {
                    let note = (root as i32 + st.val as i32).clamp(0, 127) as u8;
                    self.trigger(p, note, None, vel, Some((len * 0.9) as u64));
                }
                Mode::Slice => self.trigger(p, root, Some(st.val.max(0) as usize), vel, None),
                _ => self.trigger(p, root, None, vel, None),
            }
        }
        if self.metronome && s % 4 == 0 {
            self.click = ((self.rate * 0.03) as u32, if s == 0 { 2400.0 } else { 1500.0 }, 0.0);
        }
        let sw = if s % 2 == 0 { 1.0 + self.swing as f64 } else { 1.0 - self.swing as f64 };
        self.to_next += len * sw;
        self.step = (s + 1) % STEPS;
    }

    /// `frames` left/right pairs.
    fn render(&mut self, frames: usize, put: &mut dyn FnMut(usize, f32, f32)) {
        // per block: who's heard (mute / solo), each pad's gains, the filters' settings, the clips' speeds
        let solo = self.pads.iter().any(|p| p.solo);
        let mut heard = [0f32; PADS];
        let mut pans = [(0f32, 0f32); PADS];
        let mut sends = [(0f32, 0f32); PADS];
        let mut filt = [(1f32, 2f32, false); PADS];
        for (i, p) in self.pads.iter().enumerate() {
            heard[i] = if (solo && !p.solo) || (!solo && p.mute) { 0.0 } else { p.level };
            let a = (p.pan.clamp(-1.0, 1.0) + 1.0) * PI / 4.0;
            pans[i] = (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2);
            sends[i] = (p.echo, p.room);
            if p.cutoff < 0.995 {
                let fc = (20.0 * 1000f32.powf(p.cutoff)).min(self.rate * 0.45);
                filt[i] = ((PI * fc / self.rate).tan(), 2.0 - 1.9 * p.reso.clamp(0.0, 1.0), true);
            }
        }
        let clip_incs: Vec<f64> = (0..PADS).map(|p| if self.pads[p].mode == Mode::Loop { self.clip_inc(p) } else { 0.0 }).collect();
        for v in self.voices.iter_mut().filter(|v| v.looping) {
            v.inc = clip_incs[v.pad];
        }
        let echo_len = ((60.0 / self.bpm.clamp(30.0, 300.0) * self.echo_beats * self.rate) as usize).clamp(16, self.echo.l.len() - 1);
        let fade = 0.003 * self.rate;
        let mut peak = 0f32;
        for i in 0..frames {
            self.clock += 1;
            if self.playing {
                self.to_next -= 1.0;
                while self.to_next <= 0.0 && self.playing {
                    self.tick();
                }
            }
            let (mut dl, mut dr, mut es, mut rs) = (0f32, 0f32, 0f32, 0f32);
            for v in self.voices.iter_mut() {
                if v.dead {
                    continue;
                }
                let (mut l, mut r) = v.smp.at(v.pos);
                // ends: a 3 ms fade so nothing clicks
                let left = if v.looping { f64::MAX } else if v.reverse { (v.pos - v.begin) / v.inc } else { (v.end - v.pos) / v.inc };
                let edge = if left < fade as f64 { (left / fade as f64) as f32 } else { 1.0 };
                if v.releasing {
                    v.env *= v.rel;
                    if v.env < 0.0005 {
                        v.dead = true;
                    }
                } else if v.env < 1.0 {
                    v.env = (v.env + v.att).min(1.0);
                }
                if let Some(g) = v.gate_left.as_mut() {
                    if *g == 0 {
                        v.gate_left = None;
                        v.releasing = true;
                        v.rel = rel_coef(0.08, self.rate);
                    } else {
                        *g -= 1;
                    }
                }
                let (g, k, on) = filt[v.pad];
                if on {
                    for (c, x) in [&mut l, &mut r].into_iter().enumerate() {
                        let (ic1, ic2) = (v.svf.a[c], v.svf.b[c]);
                        let a1 = 1.0 / (1.0 + g * (g + k));
                        let v1 = a1 * (ic1 + g * (*x - ic2));
                        let v2 = ic2 + g * v1;
                        v.svf.a[c] = 2.0 * v1 - ic1;
                        v.svf.b[c] = 2.0 * v2 - ic2;
                        *x = v2;
                    }
                }
                let amp = v.env * v.gain * edge * heard[v.pad];
                let (pl, pr) = pans[v.pad];
                let (ol, or) = (l * amp * pl, r * amp * pr);
                dl += ol;
                dr += or;
                let m = (ol + or) * 0.5;
                es += m * sends[v.pad].0;
                rs += m * sends[v.pad].1;
                // move on
                if v.reverse {
                    v.pos -= v.inc;
                    if v.pos <= v.begin {
                        if v.looping { v.pos += v.end - v.begin } else { v.dead = true }
                    }
                } else {
                    v.pos += v.inc;
                    if v.pos >= v.end - 1.0 {
                        if v.looping { v.pos -= v.end - v.begin } else { v.dead = true }
                    }
                }
            }
            // the echo (ping-pong), its repeats a little darker each time
            let n = self.echo.l.len();
            let rd = (self.echo.at + n - echo_len) % n;
            let (el, er) = (self.echo.l[rd], self.echo.r[rd]);
            self.echo.damp[0] += (er - self.echo.damp[0]) * 0.35;
            self.echo.damp[1] += (el - self.echo.damp[1]) * 0.35;
            self.echo.l[self.echo.at] = es + self.echo.damp[0] * self.echo_fb;
            self.echo.r[self.echo.at] = self.echo.damp[1] * self.echo_fb;
            self.echo.at = (self.echo.at + 1) % n;
            let (ral, rar) = self.room.run(rs, self.room_size);
            let mut l = dl + el * self.echo_level + ral * self.room_level;
            let mut r = dr + er * self.echo_level + rar * self.room_level;
            if self.click.0 > 0 {
                let c = (self.click.2 * TAU).sin() * 0.25 * (self.click.0 as f32 / (self.rate * 0.03));
                self.click.2 = (self.click.2 + self.click.1 / self.rate) % 1.0;
                self.click.0 -= 1;
                l += c;
                r += c;
            }
            l = (l * self.master).tanh();
            r = (r * self.master).tanh();
            peak = peak.max(l.abs()).max(r.abs());
            put(i, l, r);
        }
        self.voices.retain(|v| !v.dead);
        self.peak = self.peak.max(peak) * 0.9;
    }

    #[cfg(test)]
    pub fn audible(&self) -> bool {
        !self.voices.is_empty()
    }
}

fn rel_coef(secs: f32, rate: f32) -> f32 {
    (-6.9 / (secs.max(0.003) * rate)).exp()
}

// ---------------------------------------------------------------- the factory kit (made here, nothing to download)

const KIT_RATE: f32 = 44100.0;

fn noise(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn render(secs: f32, mut f: impl FnMut(f32, &mut u32) -> f32) -> Vec<f32> {
    let n = (secs * KIT_RATE) as usize;
    let mut seed = 0x1234_5678u32;
    (0..n).map(|i| f(i as f32 / KIT_RATE, &mut seed)).collect()
}

fn kick() -> Vec<f32> {
    let mut ph = 0.0f32;
    render(0.6, |t, _| {
        let hz = 45.0 + 110.0 * (-t * 28.0).exp();
        ph += hz / KIT_RATE;
        ((ph * TAU).sin() * (-t * 6.0).exp() * 1.4).tanh() * 0.9
    })
}

fn snare() -> Vec<f32> {
    let (mut lp, mut ph) = (0.0f32, 0.0f32);
    render(0.35, |t, s| {
        let n = noise(s);
        lp += (n - lp) * 0.25;
        ph += 185.0 / KIT_RATE;
        (n - lp) * (-t * 16.0).exp() * 0.7 + (ph * TAU).sin() * (-t * 30.0).exp() * 0.5
    })
}

fn hat(len: f32) -> Vec<f32> {
    let mut lp = 0.0f32;
    render(len, |t, s| {
        let n = noise(s);
        lp += (n - lp) * 0.6;
        (n - lp) * (-t * 4.0 / len).exp() * 0.55
    })
}

fn clap() -> Vec<f32> {
    let mut bp = (0.0f32, 0.0f32);
    render(0.4, |t, s| {
        let n = noise(s);
        bp.0 += (n - bp.0) * 0.3;
        bp.1 += (bp.0 - bp.1) * 0.3;
        let b = bp.0 - bp.1;
        let env = if t < 0.03 { (-(t % 0.01) * 300.0).exp() } else { (-(t - 0.03) * 14.0).exp() };
        b * env * 1.6
    })
}

fn tom(hi: f32) -> Vec<f32> {
    let mut ph = 0.0f32;
    render(0.5, |t, _| {
        ph += (hi * 0.66 + hi * 0.5 * (-t * 18.0).exp()) / KIT_RATE;
        (ph * TAU).sin() * (-t * 7.0).exp() * 0.8
    })
}

fn rim() -> Vec<f32> {
    render(0.08, |t, s| ((t * 1700.0 * TAU).sin() * 0.6 + noise(s) * 0.3) * (-t * 70.0).exp())
}

fn cowbell() -> Vec<f32> {
    render(0.4, |t, _| {
        let sq = |hz: f32| if (t * hz) % 1.0 < 0.5 { 1.0 } else { -1.0 };
        (sq(540.0) + sq(800.0)) * 0.18 * (-t * 9.0).exp()
    })
}

fn zap() -> Vec<f32> {
    let mut ph = 0.0f32;
    render(0.35, |t, _| {
        ph += (2400.0 * (-t * 14.0).exp() + 80.0) / KIT_RATE;
        (ph * TAU).sin() * (-t * 6.0).exp() * 0.6
    })
}

/// A saw note (A1 / chord), through a falling low pass.
fn saws(hz: &[f32], secs: f32, open: f32, att: f32) -> Vec<f32> {
    let mut phs = vec![0.0f32; hz.len() * 2];
    let mut lp = (0.0f32, 0.0f32);
    render(secs, |t, _| {
        let mut x = 0.0;
        for (i, h) in hz.iter().enumerate() {
            for d in 0..2 {
                let p = &mut phs[i * 2 + d];
                *p = (*p + h * (1.0 + 0.004 * d as f32) / KIT_RATE) % 1.0;
                x += *p * 2.0 - 1.0;
            }
        }
        x /= (hz.len() * 2) as f32;
        let k = (open * (-t * 3.0).exp() + 0.03).min(0.9);
        lp.0 += (x - lp.0) * k;
        lp.1 += (lp.0 - lp.1) * k;
        let env = (t / att.max(0.002)).min(1.0) * if t > secs - 0.15 { (secs - t) / 0.15 } else { 1.0 };
        lp.1 * env * 0.9
    })
}

/// Two bars at 100 BPM from the kit's own drums: the Loop and Slice pads' sound.
fn groove(k: &[f32], s: &[f32], h: &[f32], o: &[f32]) -> Vec<f32> {
    let step = (60.0 / 100.0 / 4.0 * KIT_RATE) as usize;
    let mut out = vec![0.0f32; step * 32];
    let mut put = |x: &[f32], at: usize, g: f32| {
        for (i, v) in x.iter().enumerate() {
            if at + i < out.len() {
                out[at + i] += v * g;
            }
        }
    };
    for st in [0, 6, 10, 16, 22, 27] {
        put(k, st * step, 0.9);
    }
    for st in [4, 12, 20, 28, 31] {
        put(s, st * step, if st == 31 { 0.35 } else { 0.8 });
    }
    for st in (0..32).step_by(2) {
        put(if st % 8 == 6 { o } else { h }, st * step, if st % 4 == 0 { 0.5 } else { 0.32 });
    }
    out
}

pub fn factory() -> Vec<Pad> {
    let mut pads: Vec<Pad> = (0..PADS).map(Pad::empty).collect();
    let (k, s, h, o) = (kick(), snare(), hat(0.06), hat(0.4));
    let g = groove(&k, &s, &h, &o);
    let set = |p: &mut Pad, name: &str, x: Vec<f32>| {
        p.name = name.to_string();
        p.sample = Some(Arc::new(Sample::mono(x, KIT_RATE)));
    };
    set(&mut pads[0], "KICK", k);
    set(&mut pads[1], "SNARE", s);
    set(&mut pads[2], "CLAP", clap());
    set(&mut pads[3], "CL HAT", h);
    set(&mut pads[4], "OP HAT", o);
    set(&mut pads[5], "TOM LO", tom(120.0));
    set(&mut pads[6], "TOM HI", tom(200.0));
    set(&mut pads[7], "RIM", rim());
    set(&mut pads[8], "COWBELL", cowbell());
    set(&mut pads[9], "ZAP", zap());
    set(&mut pads[10], "BASS", saws(&[55.0], 0.9, 0.25, 0.003));
    set(&mut pads[11], "STAB", saws(&[220.0, 261.63, 329.63], 0.9, 0.5, 0.003));
    set(&mut pads[12], "PAD", saws(&[220.0, 261.63, 329.63, 392.0], 3.5, 0.06, 0.8));
    set(&mut pads[13], "LOOP", g.clone());
    set(&mut pads[14], "SLICES", g);
    pads[3].choke = 1;
    pads[4].choke = 1;
    for p in [10, 11, 12] {
        pads[p].mode = Mode::Keys;
    }
    pads[10].root = 33;
    pads[11].root = 57;
    pads[12].root = 57;
    pads[12].release = 1.2;
    pads[12].room = 0.4;
    pads[11].echo = 0.3;
    pads[13].mode = Mode::Loop;
    pads[13].beats = 8;
    pads[14].mode = Mode::Slice;
    pads[14].slices = 16;
    pads[14].root = 48;
    pads[15].name = "EMPTY".into();
    pads[3].level = 0.6;
    pads[4].level = 0.55;
    // pattern A: a beat to start from; B: busier
    let on = |p: &mut Pad, pat: usize, steps: &[usize]| {
        for &s in steps {
            p.seq[pat][s] = Step { on: true, accent: s % 4 == 0, val: 0 };
        }
    };
    on(&mut pads[0], 0, &[0, 6, 8]);
    on(&mut pads[1], 0, &[4, 12]);
    on(&mut pads[3], 0, &[0, 2, 4, 6, 8, 10, 12]);
    on(&mut pads[4], 0, &[14]);
    on(&mut pads[0], 1, &[0, 3, 6, 8, 11]);
    on(&mut pads[1], 1, &[4, 12, 15]);
    on(&mut pads[2], 1, &[12]);
    on(&mut pads[3], 1, &[0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13]);
    on(&mut pads[4], 1, &[14]);
    for (s, v) in [(0usize, 0i8), (3, 0), (6, 12), (10, 10), (14, 7)] {
        pads[10].seq[1][s] = Step { on: true, accent: s == 0, val: v };
    }
    pads
}

// ---------------------------------------------------------------- WAV files

pub fn read_wav(path: &std::path::Path) -> Result<Sample, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("Not a WAV file".into());
    }
    let (mut fmt, mut ch, mut rate, mut bits) = (0u16, 0usize, 0u32, 0u16);
    let mut i = 12;
    let mut data: Option<&[u8]> = None;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]) as usize;
            rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            bits = u16::from_le_bytes([body[14], body[15]]);
            if fmt == 0xFFFE && body.len() >= 26 {
                fmt = u16::from_le_bytes([body[24], body[25]]);
            }
        } else if id == b"data" {
            data = Some(body);
        }
        i += 8 + len + (len & 1);
    }
    let data = data.ok_or("No sound in the file")?;
    if ch == 0 || rate == 0 {
        return Err("Broken WAV file".into());
    }
    let bps = (bits as usize / 8).max(1);
    let frames = data.len() / (bps * ch);
    let read = |k: usize| -> f32 {
        let s = &data[k * bps..k * bps + bps];
        match (fmt, bits) {
            (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            (1, 8) => (s[0] as f32 - 128.0) / 128.0,
            (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
            (1, 24) => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8388608.0,
            (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2147483648.0,
            _ => 0.0,
        }
    };
    if !matches!((fmt, bits), (3, 32) | (1, 8) | (1, 16) | (1, 24) | (1, 32)) {
        return Err(format!("This WAV's kind isn't read here ({bits}-bit, format {fmt})"));
    }
    let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    for f in 0..frames {
        l.push(read(f * ch));
        r.push(read(f * ch + if ch > 1 { 1 } else { 0 }));
    }
    Ok(Sample { l, r, rate: rate as f32 })
}

pub fn write_wav(path: &std::path::Path, s: &Sample) -> std::io::Result<()> {
    let n = s.len();
    let mut b = Vec::with_capacity(44 + n * 8);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&((36 + n * 8) as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&(s.rate as u32).to_le_bytes());
    b.extend_from_slice(&((s.rate as u32) * 8).to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&((n * 8) as u32).to_le_bytes());
    for i in 0..n {
        b.extend_from_slice(&s.l[i].to_le_bytes());
        b.extend_from_slice(&s.r[i].to_le_bytes());
    }
    std::fs::write(path, b)
}

// ---------------------------------------------------------------- the kit on disk

pub fn dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join(crate::SETTINGS_DIR).join("sampler"))
}

fn kit_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("kit"))
}

pub fn save_kit(e: &Engine) -> Result<(), String> {
    let d = kit_dir().ok_or("No settings folder")?;
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut pads = Vec::new();
    for (i, p) in e.pads.iter().enumerate() {
        let file = p.sample.as_ref().map(|s| {
            let f = format!("pad{:02}.wav", i + 1);
            let _ = write_wav(&d.join(&f), s);
            f
        });
        let zones: Vec<Value> = p.zones.iter().map(|(n, s)| {
            let f = format!("pad{:02}_n{}.wav", i + 1, n);
            let _ = write_wav(&d.join(&f), s);
            json!([n, f])
        }).collect();
        let seq: Vec<Value> = p.seq.iter().map(|pat| json!(pat.iter().map(|s| json!([s.on, s.accent, s.val])).collect::<Vec<_>>())).collect();
        pads.push(json!({ "name": p.name, "file": file, "mode": p.mode.key(), "level": p.level, "pan": p.pan, "pitch": p.pitch, "start": p.start,
            "end": p.end, "slices": p.slices, "beats": p.beats, "root": p.root, "attack": p.attack, "release": p.release, "cutoff": p.cutoff,
            "reso": p.reso, "reverse": p.reverse, "choke": p.choke, "echo": p.echo, "room": p.room, "mute": p.mute, "solo": p.solo, "zones": zones, "seq": seq }));
    }
    let kit = json!({ "bpm": e.bpm, "swing": e.swing, "echo_beats": e.echo_beats, "echo_fb": e.echo_fb, "echo_level": e.echo_level,
        "room_size": e.room_size, "room_level": e.room_level, "master": e.master, "metronome": e.metronome, "pads": pads });
    std::fs::write(d.join("kit.json"), serde_json::to_string_pretty(&kit).unwrap()).map_err(|e| e.to_string())
}

fn load_kit(e: &mut Engine) -> bool {
    let Some(d) = kit_dir() else { return false };
    let Ok(t) = std::fs::read_to_string(d.join("kit.json")) else { return false };
    let Ok(k) = serde_json::from_str::<Value>(&t) else { return false };
    let f = |v: &Value, k: &str, def: f32| v[k].as_f64().map(|x| x as f32).unwrap_or(def);
    e.bpm = f(&k, "bpm", 100.0);
    e.swing = f(&k, "swing", 0.0);
    e.echo_beats = f(&k, "echo_beats", 0.75);
    e.echo_fb = f(&k, "echo_fb", 0.4);
    e.echo_level = f(&k, "echo_level", 0.6);
    e.room_size = f(&k, "room_size", 0.6);
    e.room_level = f(&k, "room_level", 0.7);
    e.master = f(&k, "master", 0.8);
    e.metronome = k["metronome"].as_bool().unwrap_or(false);
    let Some(list) = k["pads"].as_array() else { return false };
    for (i, v) in list.iter().enumerate().take(PADS) {
        let mut p = Pad::empty(i);
        p.name = v["name"].as_str().unwrap_or("").to_string();
        p.sample = v["file"].as_str().and_then(|n| read_wav(&d.join(n)).ok()).map(Arc::new);
        p.mode = Mode::from_key(v["mode"].as_str().unwrap_or(""));
        p.level = f(v, "level", 0.8);
        p.pan = f(v, "pan", 0.0);
        p.pitch = f(v, "pitch", 0.0);
        p.start = f(v, "start", 0.0);
        p.end = f(v, "end", 1.0);
        p.slices = v["slices"].as_u64().unwrap_or(8).clamp(1, 64) as u8;
        p.beats = v["beats"].as_u64().unwrap_or(8).clamp(1, 64) as u8;
        p.root = v["root"].as_u64().unwrap_or(60).min(127) as u8;
        p.attack = f(v, "attack", 0.0);
        p.release = f(v, "release", 0.25);
        p.cutoff = f(v, "cutoff", 1.0);
        p.reso = f(v, "reso", 0.0);
        p.reverse = v["reverse"].as_bool().unwrap_or(false);
        p.choke = v["choke"].as_u64().unwrap_or(0).min(4) as u8;
        p.echo = f(v, "echo", 0.0);
        p.room = f(v, "room", 0.0);
        p.mute = v["mute"].as_bool().unwrap_or(false);
        p.solo = v["solo"].as_bool().unwrap_or(false);
        if let Some(z) = v["zones"].as_array() {
            for z in z {
                if let (Some(n), Some(file)) = (z[0].as_u64(), z[1].as_str()) {
                    if let Ok(s) = read_wav(&d.join(file)) {
                        p.zones.push((n.min(127) as u8, Arc::new(s)));
                    }
                }
            }
        }
        if let Some(pats) = v["seq"].as_array() {
            for (pi, pat) in pats.iter().enumerate().take(PATTERNS) {
                for (si, s) in pat.as_array().into_iter().flatten().enumerate().take(STEPS) {
                    p.seq[pi][si] = Step { on: s[0].as_bool().unwrap_or(false), accent: s[1].as_bool().unwrap_or(false), val: s[2].as_i64().unwrap_or(0).clamp(-64, 64) as i8 };
                }
            }
        }
        e.pads[i] = p;
    }
    true
}

// ---------------------------------------------------------------- recording (the FM-1's USB sound)

#[derive(Default)]
pub struct Rec {
    pub on: bool,
    pub l: Vec<f32>,
    pub r: Vec<f32>,
    pub rate: f32,
    pub peak: f32,
}

/// Leading quiet cut off (2 ms kept before the first sound), at most `max` seconds kept.
fn trimmed(l: &[f32], r: &[f32], rate: f32, max: f32) -> Option<Sample> {
    let first = l.iter().zip(r).position(|(a, b)| a.abs().max(b.abs()) > 0.004)?;
    let from = first.saturating_sub((rate * 0.002) as usize);
    let to = (from + (rate * max) as usize).min(l.len());
    // the end: cut where it falls quiet for good
    let last = (from..to).rev().find(|&i| l[i].abs().max(r[i].abs()) > 0.0015).unwrap_or(to - 1);
    let to = (last + (rate * 0.05) as usize).min(to);
    Some(Sample { l: l[from..to].to_vec(), r: r[from..to].to_vec(), rate })
}

// ---------------------------------------------------------------- running

static ENGINE: Mutex<Option<Arc<Mutex<Engine>>>> = Mutex::new(None);
/// What MIDI keys play: 0 nothing, 1 the pads (C2..D#3 = pads 1..16), 2 the selected pad up and down the keyboard.
pub static KEYS: AtomicU8 = AtomicU8::new(2);
pub static SELECTED: AtomicUsize = AtomicUsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// MIDI from the FM-1's keys or a keyboard: plays the pads (as KEYS says) while the Sampler is open.
pub fn feed(m: &[u8]) {
    if !is_on() || m.len() < 3 {
        return;
    }
    let keys = KEYS.load(Ordering::Relaxed);
    if keys == 0 {
        return;
    }
    let Some(e) = ENGINE.lock().unwrap().clone() else { return };
    let mut i = 0;
    while i + 2 < m.len() {
        let (st, n, v) = (m[i], m[i + 1], m[i + 2]);
        let kind = st & 0xF0;
        if kind != 0x90 && kind != 0x80 {
            i += 1;
            continue;
        }
        let on = kind == 0x90 && v > 0;
        let mut e = e.lock().unwrap();
        if keys == 1 || st & 0x0F == 9 {
            if (36..52).contains(&n) {
                let p = (n - 36) as usize;
                if on { e.press(p, None, None, v as f32 / 127.0) } else { e.unpress(p, None) }
            }
        } else {
            let p = SELECTED.load(Ordering::Relaxed).min(PADS - 1);
            let (mode, root, slices) = (e.pads[p].mode, e.pads[p].root, e.pads[p].slices.max(1) as i32);
            match mode {
                Mode::Slice => {
                    if on {
                        let k = (n as i32 - root as i32).rem_euclid(slices) as usize;
                        e.press(p, None, Some(k), v as f32 / 127.0);
                    }
                }
                Mode::Loop => {
                    if on {
                        e.press(p, None, None, 1.0);
                    }
                }
                _ => {
                    if on { e.press(p, Some(n), None, v as f32 / 127.0) } else { e.unpress(p, Some(n)) }
                }
            }
        }
        i += 3;
    }
}

pub struct Sampler {
    pub engine: Arc<Mutex<Engine>>,
    pub rec: Arc<Mutex<Rec>>,
    pub hears_fm1: bool,
    _out: cpal::Stream,
    _in: Option<cpal::Stream>,
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // (stopped by hand: on a Mac a dropped cpal stream can go on playing, and switching on and off piled them up)
        let _ = cpal::traits::StreamTrait::pause(&self._out);
        if let Some(s) = &self._in { let _ = cpal::traits::StreamTrait::pause(s); }
        ON.store(false, Ordering::Relaxed);
        *ENGINE.lock().unwrap() = None;
        if let Ok(e) = self.engine.lock() {
            let _ = save_kit(&e);
        }
    }
}

fn take_in<T: Copy>(rec: &Mutex<Rec>, d: &[T], ch: usize, s: impl Fn(T) -> f32) {
    let Ok(mut r) = rec.lock() else { return };
    let mut pk = 0f32;
    for f in d.chunks(ch.max(1)) {
        let l = s(f[0]);
        let rr = if f.len() > 1 { s(f[1]) } else { l };
        pk = pk.max(l.abs()).max(rr.abs());
        if r.on {
            r.l.push(l);
            r.r.push(rr);
        }
    }
    r.peak = r.peak.max(pk) * 0.9;
}

impl Sampler {
    pub fn start() -> Result<Sampler, String> {
        let out = crate::mellotron::output().ok_or("No sound output on this computer")?;
        let oc = out.default_output_config().map_err(|_| "Can't open this computer's sound")?;
        let (rate, ch) = (oc.sample_rate().0 as f32, oc.channels() as usize);
        let mut e = Engine::new(rate);
        if !load_kit(&mut e) {
            e.pads = factory();
        }
        let engine = Arc::new(Mutex::new(e));
        let en = engine.clone();
        let cfg = oc.config();
        let output = match oc.sample_format() {
            cpal::SampleFormat::F32 => out.build_output_stream(&cfg, move |d: &mut [f32], _: &_| {
                let n = d.len() / ch.max(1);
                if let Ok(mut e) = en.lock() {
                    e.render(n, &mut |i, l, r| for c in 0..ch { d[i * ch + c] = if ch == 1 { (l + r) * 0.5 } else if c % 2 == 0 { l } else { r } });
                }
            }, |_| {}, None),
            cpal::SampleFormat::I16 => out.build_output_stream(&cfg, move |d: &mut [i16], _: &_| {
                let n = d.len() / ch.max(1);
                if let Ok(mut e) = en.lock() {
                    e.render(n, &mut |i, l, r| for c in 0..ch { let v = if ch == 1 { (l + r) * 0.5 } else if c % 2 == 0 { l } else { r }; d[i * ch + c] = (v.clamp(-1.0, 1.0) * 32767.0) as i16 });
                }
            }, |_| {}, None),
            _ => return Err("This computer's sound is in a format this can't write".into()),
        }
        .map_err(|_| "Can't open this computer's sound")?;
        output.play().map_err(|_| "Can't open this computer's sound")?;
        // the FM-1's USB sound, for recording and Auto-sample (none: the rest still plays)
        let rec = Arc::new(Mutex::new(Rec::default()));
        let input = cpal::default_host().input_devices().ok()
            .and_then(|mut d| d.find(|d| d.name().is_ok_and(|n| crate::scope::is_fm1(&n))))
            .and_then(|dev| {
                let ic = dev.default_input_config().ok()?;
                let ich = ic.channels() as usize;
                rec.lock().unwrap().rate = ic.sample_rate().0 as f32;
                let r = rec.clone();
                let cfg = ic.config();
                let s = match ic.sample_format() {
                    cpal::SampleFormat::F32 => dev.build_input_stream(&cfg, move |d: &[f32], _: &_| take_in(&r, d, ich, |x| x), |_| {}, None),
                    cpal::SampleFormat::I16 => dev.build_input_stream(&cfg, move |d: &[i16], _: &_| take_in(&r, d, ich, |x| x as f32 / 32768.0), |_| {}, None),
                    cpal::SampleFormat::I32 => dev.build_input_stream(&cfg, move |d: &[i32], _: &_| take_in(&r, d, ich, |x| x as f32 / 2147483648.0), |_| {}, None),
                    _ => return None,
                }.ok()?;
                s.play().ok()?;
                Some(s)
            });
        *ENGINE.lock().unwrap() = Some(engine.clone());
        ON.store(true, Ordering::Relaxed);
        Ok(Sampler { engine, rec, hears_fm1: input.is_some(), _out: output, _in: input })
    }
}

// ---------------------------------------------------------------- Auto-sample: the FM-1, note by note

pub struct AutoJob {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    pub at: AtomicU32,
    pub of: u32,
    pub msg: Mutex<String>,
    pub zones: Mutex<Vec<(u8, Arc<Sample>)>>,
}

pub type MidiOut = Arc<Mutex<midir::MidiOutputConnection>>;

#[allow(clippy::too_many_arguments)]
fn auto_sample(job: Arc<AutoJob>, rec: Arc<Mutex<Rec>>, out: MidiOut, ch: u8, notes: Vec<u8>, vel: u8, hold: f32, tail: f32) {
    for (k, n) in notes.iter().enumerate() {
        if job.cancel.load(Ordering::Relaxed) {
            break;
        }
        job.at.store(k as u32, Ordering::Relaxed);
        *job.msg.lock().unwrap() = format!("{} {} ({} of {})", crate::i18n::tr("Sampling"), note_name(*n), k + 1, notes.len());
        {
            let mut r = rec.lock().unwrap();
            r.l.clear();
            r.r.clear();
            r.on = true;
        }
        let _ = out.lock().unwrap().send(&[0x90 | ch, *n, vel]);
        std::thread::sleep(Duration::from_secs_f32(hold));
        let _ = out.lock().unwrap().send(&[0x80 | ch, *n, 0]);
        std::thread::sleep(Duration::from_secs_f32(tail));
        let (l, r, rate) = {
            let mut r = rec.lock().unwrap();
            r.on = false;
            (std::mem::take(&mut r.l), std::mem::take(&mut r.r), r.rate)
        };
        match trimmed(&l, &r, rate, hold + tail) {
            Some(s) => job.zones.lock().unwrap().push((*n, Arc::new(s))),
            None => {
                *job.msg.lock().unwrap() = format!("{} {}", crate::i18n::tr("No sound came back from the FM-1 at"), note_name(*n));
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    let _ = out.lock().unwrap().send(&[0xB0 | ch, 123, 0]);
    job.at.store(job.of, Ordering::Relaxed);
    job.done.store(true, Ordering::Relaxed);
}

// ---------------------------------------------------------------- Unleash: a hi-res match of the FM-1's sound

pub struct UnleashJob {
    pub auto: Arc<AutoJob>,
    pub phase: Mutex<String>,
    pub done: AtomicBool,
    /// (program, distance); None: no close match (the FM-1's own sound, cleaned).
    pub matched: Mutex<Option<(u8, f32)>>,
    pub before: Mutex<Vec<(u8, Arc<Sample>)>>,
    pub after: Mutex<Vec<(u8, Arc<Sample>)>>,
    pub folder: Mutex<Option<PathBuf>>,
}

#[allow(clippy::too_many_arguments)]
fn unleash_run(job: Arc<UnleashJob>, rec: Arc<Mutex<Rec>>, out: MidiOut, ch: u8, notes: Vec<u8>, vel: u8, hold: f32, tail: f32) {
    use crate::unleash as u;
    let fm1_sound = crate::rich::FM1_SOUND.lock().unwrap().clone();   // the FM-1 sound it's made from (the library's key)
    auto_sample(job.auto.clone(), rec, out, ch, notes, vel, hold, tail);
    let zones = std::mem::take(&mut *job.auto.zones.lock().unwrap());
    let cancelled = || job.auto.cancel.load(Ordering::Relaxed);
    if zones.is_empty() || cancelled() {
        job.done.store(true, Ordering::Relaxed);
        return;
    }
    // the closest hi-res sound, by the middle note
    *job.phase.lock().unwrap() = crate::i18n::tr("Finding the closest hi-res sound").to_string();
    let (mn, ms) = &zones[zones.len() / 2];
    let mono: Vec<f32> = ms.l.iter().zip(&ms.r).map(|(a, b)| 0.5 * (a + b)).collect();
    let ranked = u::rank(&mono, *mn, vel, hold, tail, ms.rate as u32, &cancelled);
    let best = ranked.first().copied().filter(|b| b.0 < u::NO_MATCH);
    *job.matched.lock().unwrap() = best.map(|b| (b.1, b.0));
    let mut after = Vec::new();
    for (k, (n, smp)) in zones.iter().enumerate() {
        if cancelled() {
            break;
        }
        *job.phase.lock().unwrap() = format!("{} {} ({} {} {})", crate::i18n::tr("Unleashing"), note_name(*n), k + 1, crate::i18n::tr("of"), zones.len());
        let m: Vec<f32> = smp.l.iter().zip(&smp.r).map(|(a, b)| 0.5 * (a + b)).collect();
        let fc = u::cutoff(&m, smp.rate);
        let (l, r) = match best.and_then(|b| u::render(b.1, *n, vel, hold, tail, smp.rate as u32)) {
            Some((ml, mr)) => u::tuned(&smp.l, &smp.r, &ml, &mr, smp.rate, fc),
            // no close match: only the junk well above the real sound goes (never a darker FM-1)
            None => (u::clean(&smp.l, smp.rate, fc.max(10000.0)), u::clean(&smp.r, smp.rate, fc.max(10000.0))),
        };
        after.push((*n, Arc::new(Sample { l, r, rate: smp.rate })));
    }
    // kept in the Sampler's folder, before and after side by side
    let name = best.map(|b| u::GM[b.1 as usize]).unwrap_or("FM-1 cleaned");
    if let Some(d) = dir() {
        let base = d.join("Unleashed");
        let mut k = 1;
        let mut folder = base.join(format!("{name} {k}"));
        while folder.exists() {
            k += 1;
            folder = base.join(format!("{name} {k}"));
        }
        if std::fs::create_dir_all(&folder).is_ok() {
            for ((n, b), (_, a)) in zones.iter().zip(&after) {
                let _ = write_wav(&folder.join(format!("{} before.wav", note_name(*n).replace('#', "s"))), b);
                let _ = write_wav(&folder.join(format!("{} after.wav", note_name(*n).replace('#', "s"))), a);
            }
            let fname = |n: u8, w: &str| format!("{} {w}.wav", note_name(n).replace('#', "s"));
            let info = json!({ "fm1_sound": fm1_sound, "matched": name, "distance": best.map(|b| b.0), "notes": zones.iter().map(|z| z.0).collect::<Vec<_>>(),
                "before": zones.iter().map(|z| json!([z.0, fname(z.0, "before")])).collect::<Vec<_>>(), "after": zones.iter().map(|z| json!([z.0, fname(z.0, "after")])).collect::<Vec<_>>(),
                "hold": hold, "tail": tail, "velocity": vel });
            let _ = std::fs::write(folder.join("unleash.json"), serde_json::to_string_pretty(&info).unwrap_or_default());
            *job.folder.lock().unwrap() = Some(folder);
        }
    }
    *job.before.lock().unwrap() = zones;
    *job.after.lock().unwrap() = after;
    job.done.store(true, Ordering::Relaxed);
}

/// Before and after, side by side.
pub struct Compare {
    before: usize,
    after: usize,
    name: String,
    note: u8,
    wave: [Vec<f32>; 2],
    bands: [Vec<f32>; 2],
    folder: Option<PathBuf>,
}

fn peaks(s: &Sample, n: usize) -> Vec<f32> {
    let len = s.len().max(1);
    (0..n).map(|i| s.l[i * len / n..((i + 1) * len / n).max(i * len / n + 1).min(len)].iter().fold(0.0f32, |m, x| m.max(x.abs()))).collect()
}

pub fn note_name(n: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[n as usize % 12], n as i32 / 12 - 1)
}

// ---------------------------------------------------------------- the window

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Pad,
    Steps,
    Mixer,
    Effects,
    Record,
}

pub struct SamplerUi {
    sampler: Option<Sampler>,
    err: Option<String>,
    tab: Tab,
    sel: usize,
    down: [bool; PADS],
    key_down: Vec<(egui::Key, usize)>,
    rec_bars: u8,
    /// Recording: (bar it starts on, bars) when timed; started at.
    rec_timed: Option<(u64, u8)>,
    rec_since: Option<Instant>,
    auto_lo: u8,
    auto_hi: u8,
    auto_every: u8,
    auto_hold: f32,
    auto_tail: f32,
    auto_vel: u8,
    auto: Option<Arc<AutoJob>>,
    auto_pad: usize,
    unleash: Option<Arc<UnleashJob>>,
    compare: Option<Compare>,
    /// The compare's playing note: (stop at, pad, note, then this pad).
    cmp_play: Option<(Instant, usize, u8, Option<usize>)>,
    /// Asked for from the Sound menu's "no hi-res sample" message: starts as soon as it can.
    want_unleash: bool,
    msg: Option<(String, Instant)>,
    drag: Option<u8>,
    files: Vec<PathBuf>,
}

impl Default for SamplerUi {
    fn default() -> Self {
        SamplerUi {
            sampler: None,
            err: None,
            tab: Tab::Pad,
            sel: 0,
            down: [false; PADS],
            key_down: Vec::new(),
            rec_bars: 0,
            rec_timed: None,
            rec_since: None,
            auto_lo: 36,
            auto_hi: 84,
            auto_every: 3,
            auto_hold: 1.5,
            auto_tail: 0.8,
            auto_vel: 100,
            auto: None,
            auto_pad: 15,
            unleash: None,
            compare: None,
            cmp_play: None,
            want_unleash: false,
            msg: None,
            drag: None,
            files: Vec::new(),
        }
    }
}

const PAD_KEYS: [egui::Key; 16] = [
    egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4,
    egui::Key::Q, egui::Key::W, egui::Key::E, egui::Key::R,
    egui::Key::A, egui::Key::S, egui::Key::D, egui::Key::F,
    egui::Key::Z, egui::Key::X, egui::Key::C, egui::Key::V,
];

fn tr(s: &'static str) -> &'static str {
    crate::i18n::tr(s)
}

impl SamplerUi {
    /// Unleash now (from the "no hi-res sample" message): into the last two pads, so the person's own stay.
    pub fn request_unleash(&mut self) {
        self.want_unleash = true;
        self.sel = PADS - 2;
        self.tab = Tab::Record;
    }

    /// How long Unleash takes with the notes set now, in whole minutes (at least 1).
    pub fn unleash_minutes(&self) -> u32 {
        let n = (self.auto_lo..=self.auto_hi).step_by(self.auto_every.max(1) as usize).count() as f32;
        ((n * (self.auto_hold + self.auto_tail + 0.15) + 5.0) / 60.0).ceil().max(1.0) as u32
    }

    pub fn close(&mut self) {
        if let Some(j) = &self.auto {
            j.cancel.store(true, Ordering::Relaxed);
        }
        self.sampler = None;
    }

    fn say(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), Instant::now()));
    }

    fn refresh_files(&mut self) {
        self.files.clear();
        if let Some(d) = dir() {
            let _ = std::fs::create_dir_all(d.join("sounds"));
            if let Ok(rd) = std::fs::read_dir(d.join("sounds")) {
                let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav"))).collect();
                v.sort();
                self.files = v;
            }
        }
    }

    fn load_file(&mut self, path: &std::path::Path) {
        match read_wav(path) {
            Ok(s) => {
                let name = path.file_stem().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default();
                if let Some(sm) = &self.sampler {
                    let mut e = sm.engine.lock().unwrap();
                    let p = &mut e.pads[self.sel];
                    p.sample = Some(Arc::new(s));
                    p.zones.clear();
                    p.name = name.chars().take(10).collect();
                    p.start = 0.0;
                    p.end = 1.0;
                    if p.mode == Mode::Keys {
                        p.root = 60;
                    }
                }
                self.say(format!("{} {}", tr("Loaded into pad"), self.sel + 1));
            }
            Err(e) => self.say(e),
        }
    }

    /// The window; false once it's closed.
    pub fn window(&mut self, ctx: &egui::Context, fm1_out: Option<MidiOut>, fm1_channel: u8) -> bool {
        if self.sampler.is_none() && self.err.is_none() {
            match Sampler::start() {
                Ok(s) => {
                    self.sampler = Some(s);
                    self.refresh_files();
                }
                Err(e) => self.err = Some(e),
            }
        }
        let mut open = true;
        let main = ctx.input(|i| i.viewport().outer_rect);
        let (w, h) = (1100.0, 800.0);
        let mut builder = egui::ViewportBuilder::default().with_title(tr("Sampler")).with_inner_size([w, h]).with_min_inner_size([900.0, 600.0]);
        if let Some(r) = main {
            // beside the Big Screen window on the middle screen, never over it when there's room
            // (too wide for the room either side: then at the middle screen's right edge, over the least of it)
            let x = if r.max.x + 8.0 + w <= 1920.0 { r.max.x + 8.0 } else if r.min.x - 8.0 - w >= 0.0 { r.min.x - 8.0 - w } else { 1920.0 - w };
            builder = builder.with_position(egui::pos2(x, r.min.y.max(30.0)));
        }
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("sampler"), builder, |ctx, _| {
            if ctx.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_gray(22)).inner_margin(egui::Margin::same(12))).show(ctx, |ui| {
                ui.style_mut().text_styles.iter_mut().for_each(|(_, f)| f.size = f.size.max(16.0));
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                if let Some(e) = &self.err {
                    ui.label(egui::RichText::new(e).size(20.0).color(Color32::from_rgb(255, 120, 100)));
                    if ui.button(tr("Try again")).clicked() {
                        self.err = None;
                    }
                    return;
                }
                self.frame(ui, ctx, fm1_out.clone(), fm1_channel);
            });
        });
        if !open {
            self.close();
        }
        open
    }

    fn frame(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, fm1_out: Option<MidiOut>, fm1_channel: u8) {
        let Some(sm) = &self.sampler else { return };
        let engine = sm.engine.clone();
        let rec = sm.rec.clone();
        let hears = sm.hears_fm1;
        ctx.request_repaint_after(Duration::from_millis(33));
        SELECTED.store(self.sel, Ordering::Relaxed);
        // files dropped on the window: into the selected pad (and kept in the sounds folder)
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        for p in dropped {
            if let (Some(d), Some(n)) = (dir(), p.file_name()) {
                let _ = std::fs::copy(&p, d.join("sounds").join(n));
            }
            self.load_file(&p);
            self.refresh_files();
        }
        // the computer's keys: 1-4 Q-R A-F Z-V the pads, Space start / stop
        let events = ctx.input(|i| i.events.clone());
        let typing = ctx.wants_keyboard_input();
        for ev in events {
            if let egui::Event::Key { key, pressed, repeat, .. } = ev {
                if typing || repeat {
                    continue;
                }
                if key == egui::Key::Space && pressed {
                    let mut e = engine.lock().unwrap();
                    if e.playing { e.stop() } else { e.play() }
                } else if let Some(p) = PAD_KEYS.iter().position(|k| *k == key) {
                    let mut e = engine.lock().unwrap();
                    if pressed {
                        self.sel = p;
                        e.press(p, None, None, 0.9);
                        self.key_down.push((key, p));
                    } else if let Some(i) = self.key_down.iter().position(|(k, _)| *k == key) {
                        let (_, p) = self.key_down.remove(i);
                        e.unpress(p, None);
                    }
                }
            }
        }
        self.transport(ui, &engine);
        ui.separator();
        ui.horizontal_top(|ui| {
            self.pads(ui, &engine);
            ui.separator();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    for (t, name) in [(Tab::Pad, tr("Pad")), (Tab::Steps, tr("Steps")), (Tab::Mixer, tr("Mixer")), (Tab::Effects, tr("Effects")), (Tab::Record, tr("Record & Kit"))] {
                        if ui.add_sized([104.0, 34.0], egui::Button::new(egui::RichText::new(name).size(16.0)).selected(self.tab == t)).clicked() {
                            self.tab = t;
                        }
                    }
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.tab {
                    Tab::Pad => self.pad_tab(ui, &engine),
                    Tab::Steps => self.steps_tab(ui, &engine),
                    Tab::Mixer => self.mixer_tab(ui, &engine),
                    Tab::Effects => self.effects_tab(ui, &engine),
                    Tab::Record => self.record_tab(ui, &engine, &rec, hears, fm1_out.clone(), fm1_channel),
                });
            });
        });
        // a timed recording: start on its bar, stop after its bars
        if let Some((from, bars)) = self.rec_timed {
            let now = engine.lock().unwrap().bars;
            let mut r = rec.lock().unwrap();
            if !r.on && now >= from && now < from + bars as u64 {
                r.l.clear();
                r.r.clear();
                r.on = true;
            } else if r.on && now >= from + bars as u64 {
                drop(r);
                self.finish_recording(&engine, &rec, Some(bars));
            }
        }
        // Auto-sample finished: its notes into the pad
        if let Some(job) = self.auto.clone() {
            if job.done.load(Ordering::Relaxed) {
                self.auto = None;
                let zones = std::mem::take(&mut *job.zones.lock().unwrap());
                if zones.is_empty() {
                    let m = job.msg.lock().unwrap().clone();
                    self.say(m);
                } else {
                    let n = zones.len();
                    let mut e = engine.lock().unwrap();
                    let p = &mut e.pads[self.auto_pad];
                    p.sample = Some(zones[n / 2].1.clone());
                    p.root = zones[n / 2].0;
                    p.zones = zones;
                    p.mode = Mode::Keys;
                    p.name = "FM-1 KEYS".into();
                    p.start = 0.0;
                    p.end = 1.0;
                    p.release = 0.4;
                    drop(e);
                    self.say(format!("{} {}: {} {}", tr("Pad"), self.auto_pad + 1, n, tr("notes from the FM-1. Play it from your keyboard.")));
                    self.sel = self.auto_pad;
                    let _ = save_kit(&engine.lock().unwrap());
                }
            }
        }
        if let Some((m, at)) = &self.msg {
            if at.elapsed() < Duration::from_secs(6) {
                egui::Area::new(egui::Id::new("sampler_msg")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -16.0]).show(ctx, |ui| {
                    egui::Frame::new().fill(Color32::from_rgb(30, 60, 90)).corner_radius(8.0).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                        ui.label(egui::RichText::new(m).size(18.0).color(Color32::WHITE));
                    });
                });
            }
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let mut e = engine.lock().unwrap();
        ui.horizontal_wrapped(|ui| {
            let (label, col) = if e.playing { (tr("■ Stop"), Color32::from_rgb(170, 60, 50)) } else { (tr("▶ Play"), Color32::from_rgb(40, 140, 70)) };
            if ui.add_sized([110.0, 40.0], egui::Button::new(egui::RichText::new(label).size(20.0).strong()).fill(col)).on_hover_text(tr("Start or stop the steps (Space)")).clicked() {
                if e.playing { e.stop() } else { e.play() }
            }
            ui.label(egui::RichText::new("BPM").size(18.0));
            if ui.add_sized([36.0, 34.0], egui::Button::new("−")).clicked() {
                e.bpm = (e.bpm - 1.0).max(40.0);
            }
            ui.add(egui::DragValue::new(&mut e.bpm).range(40.0..=240.0).speed(0.5).fixed_decimals(0));
            if ui.add_sized([36.0, 34.0], egui::Button::new("+")).clicked() {
                e.bpm = (e.bpm + 1.0).min(240.0);
            }
            ui.add_space(8.0);
            ui.spacing_mut().slider_width = 80.0;
            let mut sw = e.swing * 300.0;
            if ui.add(egui::Slider::new(&mut sw, 0.0..=100.0).text(tr("Swing")).suffix("%").fixed_decimals(0)).changed() {
                e.swing = sw / 300.0;
            }
            ui.add_space(8.0);
            ui.label(tr("Pattern"));
            for p in 0..PATTERNS {
                let name = ["A", "B", "C", "D"][p];
                let now = e.pattern == p;
                let waiting = e.next_pattern == p && !now;
                let b = egui::Button::new(egui::RichText::new(name).size(18.0).strong()).fill(if now { Color32::from_rgb(200, 150, 30) } else if waiting { Color32::from_rgb(110, 90, 30) } else { Color32::from_gray(50) });
                if ui.add_sized([36.0, 34.0], b).on_hover_text(tr("Patterns change at the end of the bar")).clicked() {
                    e.next_pattern = p;
                    if !e.playing {
                        e.pattern = p;
                    }
                }
            }
            ui.add_space(8.0);
            let rb = egui::Button::new(egui::RichText::new(tr("Rec steps")).size(16.0)).fill(if e.rec_steps { Color32::from_rgb(180, 40, 40) } else { Color32::from_gray(50) });
            if ui.add(rb).on_hover_text(tr("While playing, the pads you hit are written into the steps")).clicked() {
                e.rec_steps = !e.rec_steps;
            }
            ui.checkbox(&mut e.metronome, tr("Click"));
            ui.add_space(8.0);
            let mut keys = KEYS.load(Ordering::Relaxed);
            egui::ComboBox::from_id_salt("sampler_keys").selected_text(match keys { 0 => tr("Keys: off"), 1 => tr("Keys: pads"), _ => tr("Keys: this pad") }).show_ui(ui, |ui| {
                ui.selectable_value(&mut keys, 2, tr("Keys: this pad")).on_hover_text(tr("The FM-1's keys and your keyboard play the selected pad up and down"));
                ui.selectable_value(&mut keys, 1, tr("Keys: pads")).on_hover_text(tr("C2 to D#3 play pads 1 to 16"));
                ui.selectable_value(&mut keys, 0, tr("Keys: off"));
            });
            KEYS.store(keys, Ordering::Relaxed);
            // the meter
            let (r, p) = ui.allocate_painter(egui::vec2(90.0, 18.0), Sense::hover());
            p.rect_filled(r.rect, 3.0, Color32::from_gray(45));
            let lv = (e.peak.max(0.0001).log10() * 20.0 + 48.0).clamp(0.0, 48.0) / 48.0;
            let mut fill = r.rect;
            fill.set_width(r.rect.width() * lv);
            p.rect_filled(fill, 3.0, if e.peak > 0.95 { Color32::RED } else { Color32::from_rgb(80, 200, 110) });
        });
    }

    fn pads(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let size = egui::vec2(96.0, 86.0);
        let gap = 8.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size.x * 4.0 + gap * 3.0, size.y * 4.0 + gap * 3.0 + 30.0), Sense::hover());
        let mut e = engine.lock().unwrap();
        let painter = ui.painter_at(rect);
        let flash = (e.rate * 0.14) as u64;
        for p in 0..PADS {
            let (cx, cy) = (p % 4, p / 4);
            let r = Rect::from_min_size(rect.min + egui::vec2(cx as f32 * (size.x + gap), cy as f32 * (size.y + gap)), size);
            let resp = ui.interact(r, ui.id().with(("pad", p)), Sense::click_and_drag());
            let down = resp.is_pointer_button_down_on();
            if down && !self.down[p] {
                self.sel = p;
                let y = resp.interact_pointer_pos().map(|q| 1.0 - (q.y - r.min.y) / r.height()).unwrap_or(0.7);
                e.press(p, None, None, (0.45 + y * 0.6).clamp(0.3, 1.0));
            } else if !down && self.down[p] {
                e.unpress(p, None);
            }
            self.down[p] = down;
            let pad = &e.pads[p];
            let lit = e.clock.saturating_sub(e.hit_at[p]) < flash || e.clip_on[p];
            let waiting = e.clip_q[p].is_some() && (e.clock / (e.rate as u64 / 4).max(1)) % 2 == 0;
            let base = if pad.has_sound() { pad.mode.color() } else { Color32::from_gray(48) };
            let fill = if lit || waiting { base.gamma_multiply(1.0).lerp_to_gamma(Color32::WHITE, 0.45) } else { base.gamma_multiply(0.55) };
            painter.rect_filled(r, 10.0, fill);
            if p == self.sel {
                painter.rect_stroke(r, 10.0, Stroke::new(3.0_f32, Color32::from_rgb(255, 210, 60)), egui::StrokeKind::Inside);
            }
            painter.text(r.min + egui::vec2(8.0, 6.0), egui::Align2::LEFT_TOP, format!("{}", p + 1), egui::FontId::proportional(15.0), Color32::from_gray(230));
            let key = ["1", "2", "3", "4", "Q", "W", "E", "R", "A", "S", "D", "F", "Z", "X", "C", "V"][p];
            painter.text(r.right_top() + egui::vec2(-8.0, 6.0), egui::Align2::RIGHT_TOP, key, egui::FontId::monospace(13.0), Color32::from_gray(180));
            painter.text(r.center(), egui::Align2::CENTER_CENTER, &pad.name, egui::FontId::proportional(17.0), Color32::WHITE);
            painter.text(r.center_bottom() + egui::vec2(0.0, -8.0), egui::Align2::CENTER_BOTTOM, tr(pad.mode.name()), egui::FontId::proportional(13.0), Color32::from_gray(220));
            if pad.mute || (e.pads.iter().any(|q| q.solo) && !pad.solo) {
                painter.text(r.left_bottom() + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, "M", egui::FontId::proportional(14.0), Color32::from_rgb(255, 120, 100));
            }
        }
        painter.text(rect.left_bottom() + egui::vec2(0.0, -4.0), egui::Align2::LEFT_BOTTOM, tr("Drop WAV files here: they go into the selected pad"), egui::FontId::proportional(14.0), Color32::from_gray(160));
    }

    fn pad_tab(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let mut e = engine.lock().unwrap();
        let sel = self.sel;
        let playing_note = Some(e.pads[sel].root);
        let p = &mut e.pads[sel];
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(format!("{} {}", tr("Pad"), sel + 1)).size(20.0).strong());
            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(140.0).char_limit(12));
            for m in [Mode::OneShot, Mode::Loop, Mode::Slice, Mode::Keys] {
                let b = egui::Button::new(egui::RichText::new(tr(m.name())).size(16.0)).fill(if p.mode == m { m.color() } else { Color32::from_gray(50) });
                let tip = match m {
                    Mode::OneShot => tr("Plays it through once"),
                    Mode::Loop => tr("Loops in time with the tempo; press to start or stop it on the next bar"),
                    Mode::Slice => tr("Cut into equal slices: each step or key plays one"),
                    Mode::Keys => tr("Played up and down the keyboard (Auto-sample fills it from the FM-1)"),
                };
                if ui.add_sized([96.0, 32.0], b).on_hover_text(tip).clicked() {
                    p.mode = m;
                }
            }
        });
        // the waveform: drag the yellow lines (start and end)
        let (resp, painter) = ui.allocate_painter(egui::vec2(ui.available_width().min(640.0), 150.0), Sense::click_and_drag());
        let r = resp.rect;
        painter.rect_filled(r, 6.0, Color32::from_gray(12));
        if let Some(s) = p.sample.clone() {
            let n = s.len().max(1);
            let pk = s.peak().max(0.001);
            let cols = r.width() as usize;
            for x in 0..cols {
                let (a, b) = (x * n / cols, ((x + 1) * n / cols).max(x * n / cols + 1).min(n));
                let m = s.l[a..b].iter().chain(s.r[a..b].iter()).fold(0.0f32, |m, v| m.max(v.abs())) / pk;
                let xx = r.min.x + x as f32;
                let inside = (x as f32 / cols as f32) >= p.start && (x as f32 / cols as f32) <= p.end;
                painter.line_segment([Pos2::new(xx, r.center().y - m * r.height() * 0.45), Pos2::new(xx, r.center().y + m * r.height() * 0.45)],
                    Stroke::new(1.0_f32, if inside { p.mode.color().lerp_to_gamma(Color32::WHITE, 0.3) } else { Color32::from_gray(70) }));
            }
            if p.mode == Mode::Slice {
                for k in 1..p.slices {
                    let f = p.start + (p.end - p.start) * k as f32 / p.slices as f32;
                    let x = r.min.x + f * r.width();
                    painter.line_segment([Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)], Stroke::new(1.0_f32, Color32::from_rgb(255, 120, 200)));
                }
            }
            for (f, label) in [(p.start, tr("start")), (p.end, tr("end"))] {
                let x = r.min.x + f * r.width();
                painter.line_segment([Pos2::new(x, r.min.y), Pos2::new(x, r.max.y)], Stroke::new(3.0_f32, Color32::from_rgb(255, 210, 60)));
                painter.text(Pos2::new(x + 4.0, r.min.y + 4.0), egui::Align2::LEFT_TOP, label, egui::FontId::proportional(13.0), Color32::from_rgb(255, 210, 60));
            }
            painter.text(r.right_bottom() + egui::vec2(-6.0, -4.0), egui::Align2::RIGHT_BOTTOM,
                format!("{:.2} s{}", n as f32 / s.rate, if p.zones.is_empty() { String::new() } else { format!(" · {} {}", p.zones.len(), tr("notes")) }),
                egui::FontId::proportional(13.0), Color32::from_gray(170));
            if let Some(pos) = resp.interact_pointer_pos() {
                let f = ((pos.x - r.min.x) / r.width()).clamp(0.0, 1.0);
                if resp.drag_started() || resp.clicked() {
                    self.drag = Some(if (f - p.start).abs() <= (f - p.end).abs() { 0 } else { 1 });
                }
                if resp.dragged() || resp.clicked() {
                    match self.drag {
                        Some(0) => p.start = f.min(p.end - 0.002),
                        Some(_) => p.end = f.max(p.start + 0.002),
                        None => {}
                    }
                }
            }
            if resp.drag_stopped() {
                self.drag = None;
            }
        } else {
            painter.text(r.center(), egui::Align2::CENTER_CENTER, tr("Empty: drop a WAV file, record the FM-1, or Auto-sample it"), egui::FontId::proportional(17.0), Color32::from_gray(150));
        }
        ui.spacing_mut().slider_width = 80.0;
        egui::Grid::new("pad_knobs").num_columns(2).spacing([20.0, 6.0]).show(ui, |ui| {
            ui.add(egui::Slider::new(&mut p.level, 0.0..=1.5).text(tr("Level")).fixed_decimals(2));
            ui.add(egui::Slider::new(&mut p.pan, -1.0..=1.0).text(tr("Pan")).fixed_decimals(2));
            ui.end_row();
            ui.add(egui::Slider::new(&mut p.pitch, -24.0..=24.0).text(tr("Pitch")).suffix(" st").fixed_decimals(1));
            ui.add(egui::Slider::new(&mut p.attack, 0.0..=2.0).text(tr("Attack")).suffix(" s").fixed_decimals(2));
            ui.end_row();
            ui.add(egui::Slider::new(&mut p.release, 0.01..=4.0).text(tr("Release")).suffix(" s").fixed_decimals(2).logarithmic(true));
            ui.add(egui::Slider::new(&mut p.cutoff, 0.0..=1.0).text(tr("Cutoff")).custom_formatter(|v, _| format!("{:.0} Hz", 20.0 * 1000f64.powf(v))));
            ui.end_row();
            ui.add(egui::Slider::new(&mut p.reso, 0.0..=1.0).text(tr("Resonance")).fixed_decimals(2));
            ui.add(egui::Slider::new(&mut p.echo, 0.0..=1.0).text(tr("Echo")).fixed_decimals(2));
            ui.end_row();
            ui.add(egui::Slider::new(&mut p.room, 0.0..=1.0).text(tr("Room")).fixed_decimals(2));
            match p.mode {
                Mode::Slice => { ui.add(egui::Slider::new(&mut p.slices, 2..=32).text(tr("Slices"))); }
                Mode::Loop => { ui.add(egui::Slider::new(&mut p.beats, 1..=32).text(tr("Beats long"))); }
                Mode::Keys | Mode::OneShot => {
                    let mut r = p.root as i32;
                    ui.add(egui::Slider::new(&mut r, 12..=108).text(tr("Root note")).custom_formatter(|v, _| note_name(v as u8)));
                    p.root = r as u8;
                }
            }
            ui.end_row();
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut p.reverse, tr("Reverse"));
            ui.label(tr("Choke group"));
            ui.add(egui::DragValue::new(&mut p.choke).range(0..=4)).on_hover_text(tr("Pads in the same group cut each other off (open and closed hi-hat). 0: none"));
            if ui.button(tr("Normalize")).on_hover_text(tr("As loud as it can be without clipping")).clicked() {
                if let Some(s) = &p.sample {
                    let g = 0.95 / s.peak().max(0.0001);
                    p.sample = Some(Arc::new(Sample { l: s.l.iter().map(|x| x * g).collect(), r: s.r.iter().map(|x| x * g).collect(), rate: s.rate }));
                }
            }
            if ui.button(tr("Clear pad")).clicked() {
                let seq = p.seq;
                *p = Pad::empty(sel);
                p.seq = seq;
            }
        });
        // keys to try it: two octaves from the root (Keys, Slice, or a pitched One-shot)
        let mode = p.mode;
        let root = p.root;
        drop(e);
        if matches!(mode, Mode::Keys | Mode::Slice | Mode::OneShot) {
            ui.label(egui::RichText::new(if mode == Mode::Slice { tr("Slices: click to play") } else { tr("Play it up and down:") }).color(Color32::from_gray(190)));
            let base = if mode == Mode::Slice { root } else { root.saturating_sub(12) };
            let (resp, painter) = ui.allocate_painter(egui::vec2(25.0 * 15.0, 70.0), Sense::click_and_drag());
            let white = [0u8, 2, 4, 5, 7, 9, 11, 12, 14, 16, 17, 19, 21, 23, 24];
            let mut hit: Option<u8> = None;
            let ptr = resp.interact_pointer_pos().filter(|_| resp.is_pointer_button_down_on());
            for (i, off) in white.iter().enumerate() {
                let r = Rect::from_min_size(resp.rect.min + egui::vec2(i as f32 * 25.0, 0.0), egui::vec2(24.0, 70.0));
                painter.rect_filled(r, 3.0, Color32::from_gray(225));
                if ptr.is_some_and(|q| r.contains(q)) {
                    hit = Some(base + off);
                }
                if base + off == root {
                    painter.circle_filled(r.center_bottom() + egui::vec2(0.0, -10.0), 4.0, Color32::from_rgb(200, 120, 30));
                }
            }
            for (i, off) in white.iter().enumerate() {
                if matches!(off % 12, 0 | 2 | 5 | 7 | 9) && i + 1 < white.len() {
                    let r = Rect::from_min_size(resp.rect.min + egui::vec2(i as f32 * 25.0 + 16.0, 0.0), egui::vec2(16.0, 42.0));
                    painter.rect_filled(r, 2.0, Color32::from_gray(30));
                    if ptr.is_some_and(|q| r.contains(q)) {
                        hit = Some(base + off + 1);
                    }
                }
            }
            let held = ui.data(|d| d.get_temp::<u8>(egui::Id::new("sampler_held")));
            if hit != held {
                let mut e = engine.lock().unwrap();
                if let Some(h) = held {
                    e.unpress(sel, Some(h));
                }
                if let Some(n) = hit {
                    match mode {
                        Mode::Slice => e.press(sel, None, Some((n as i32 - root as i32).max(0) as usize), 0.9),
                        _ => e.press(sel, Some(n), None, 0.9),
                    }
                }
                ui.data_mut(|d| match hit { Some(n) => d.insert_temp(egui::Id::new("sampler_held"), n), None => d.remove::<u8>(egui::Id::new("sampler_held")) });
            }
        }
        let _ = playing_note;
    }

    fn steps_tab(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let mut e = engine.lock().unwrap();
        let pat = e.pattern;
        let cur = e.cur;
        ui.label(egui::RichText::new(format!("{} {}: {}", tr("Pattern"), ["A", "B", "C", "D"][pat], tr("click a step to turn it on; click again for an accent; again for off"))).color(Color32::from_gray(200)));
        let (cw, chh, lw) = (34.0, 24.0, 110.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(lw + cw * STEPS as f32, chh * PADS as f32 + 22.0), Sense::hover());
        let painter = ui.painter_at(rect);
        for s in 0..STEPS {
            let x = rect.min.x + lw + s as f32 * cw;
            painter.text(Pos2::new(x + cw / 2.0, rect.min.y + 2.0), egui::Align2::CENTER_TOP, format!("{}", s + 1), egui::FontId::proportional(12.0),
                if cur == Some(s) { Color32::from_rgb(255, 210, 60) } else { Color32::from_gray(150) });
        }
        for p in 0..PADS {
            let y = rect.min.y + 22.0 + p as f32 * chh;
            let row = Rect::from_min_size(Pos2::new(rect.min.x, y), egui::vec2(lw - 6.0, chh - 3.0));
            let lr = ui.interact(row, ui.id().with(("steprow", p)), Sense::click());
            if lr.clicked() {
                self.sel = p;
            }
            let pad = &e.pads[p];
            painter.rect_filled(row, 4.0, if p == self.sel { Color32::from_rgb(90, 75, 25) } else { Color32::from_gray(38) });
            painter.text(row.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, format!("{} {}", p + 1, pad.name), egui::FontId::proportional(13.0), Color32::WHITE);
            let looped = pad.mode == Mode::Loop;
            let col = pad.mode.color();
            for s in 0..STEPS {
                let r = Rect::from_min_size(Pos2::new(rect.min.x + lw + s as f32 * cw + 2.0, y), egui::vec2(cw - 4.0, chh - 3.0));
                let st = e.pads[p].seq[pat][s];
                let bg = if s / 4 % 2 == 0 { Color32::from_gray(52) } else { Color32::from_gray(42) };
                let fill = if looped { Color32::from_gray(30) } else if st.on { if st.accent { col.lerp_to_gamma(Color32::WHITE, 0.4) } else { col } } else { bg };
                painter.rect_filled(r, 3.0, fill);
                if cur == Some(s) {
                    painter.rect_stroke(r, 3.0, Stroke::new(2.0_f32, Color32::from_rgb(255, 210, 60)), egui::StrokeKind::Inside);
                }
                if looped {
                    continue;
                }
                let resp = ui.interact(r, ui.id().with(("step", p, s)), Sense::click());
                if resp.clicked() {
                    self.sel = p;
                    let slices = e.pads[p].slices.max(1) as usize;
                    let mode = e.pads[p].mode;
                    let st = &mut e.pads[p].seq[pat][s];
                    *st = if !st.on {
                        Step { on: true, accent: false, val: if mode == Mode::Slice { (s * slices / STEPS) as i8 } else { st.val } }
                    } else if !st.accent {
                        Step { accent: true, ..*st }
                    } else {
                        Step { on: false, accent: false, val: st.val }
                    };
                }
            }
        }
        // the selected pad's notes (Keys) or slices (Slice), step by step
        let sel = self.sel;
        let mode = e.pads[sel].mode;
        if matches!(mode, Mode::Keys | Mode::Slice) {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(format!("{} {} ({}): {}", tr("Pad"), sel + 1, e.pads[sel].name, if mode == Mode::Keys { tr("each step's note") } else { tr("each step's slice") })).strong());
            let root = e.pads[sel].root;
            let slices = e.pads[sel].slices.max(1) as i8;
            ui.horizontal(|ui| {
                ui.add_space(lw - 8.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                for s in 0..STEPS {
                    let st = &mut e.pads[sel].seq[pat][s];
                    let mut v = st.val as i32;
                    let dv = if mode == Mode::Keys {
                        egui::DragValue::new(&mut v).range(-24..=24).custom_formatter(move |x, _| note_name((root as i32 + x as i32).clamp(0, 127) as u8))
                    } else {
                        egui::DragValue::new(&mut v).range(0..=(slices as i32 - 1)).custom_formatter(|x, _| format!("{}", x as i32 + 1))
                    };
                    ui.add_sized([cw - 2.0, 24.0], dv);
                    st.val = v as i8;
                }
            });
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Clear this pad's steps")).clicked() {
                e.pads[sel].seq[pat] = [Step::default(); STEPS];
            }
            if ui.button(tr("Every beat")).on_hover_text(tr("This pad on steps 1, 5, 9, 13")).clicked() {
                for s in (0..STEPS).step_by(4) {
                    e.pads[sel].seq[pat][s].on = true;
                }
            }
            if ui.button(tr("Copy pattern to next")).clicked() {
                let to = (pat + 1) % PATTERNS;
                for p in e.pads.iter_mut() {
                    p.seq[to] = p.seq[pat];
                }
            }
            if ui.button(tr("Clear pattern")).clicked() {
                for p in e.pads.iter_mut() {
                    p.seq[pat] = [Step::default(); STEPS];
                }
            }
        });
    }

    fn mixer_tab(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let mut e = engine.lock().unwrap();
        ui.spacing_mut().slider_width = 110.0;
        ui.spacing_mut().interact_size.y = 22.0;
        egui::Grid::new("mixer").num_columns(7).spacing([10.0, 4.0]).striped(true).show(ui, |ui| {
            for h in [tr("Pad"), tr("Level"), tr("Pan"), "", "", tr("Echo"), tr("Room")] {
                ui.label(egui::RichText::new(h).color(Color32::from_gray(170)));
            }
            ui.end_row();
            for p in 0..PADS {
                let pad = &mut e.pads[p];
                let col = if p == self.sel { Color32::from_rgb(255, 210, 60) } else { Color32::WHITE };
                if ui.add(egui::Label::new(egui::RichText::new(format!("{} {}", p + 1, pad.name)).color(col)).sense(Sense::click())).clicked() {
                    self.sel = p;
                }
                ui.add(egui::Slider::new(&mut pad.level, 0.0..=1.5).show_value(false)).on_hover_text(format!("{:.2}", pad.level));
                ui.add(egui::DragValue::new(&mut pad.pan).range(-1.0..=1.0).speed(0.01).fixed_decimals(2)).on_hover_text(tr("Pan: left -1, right +1"));
                if ui.add_sized([30.0, 24.0], egui::Button::new("M").selected(pad.mute)).on_hover_text(tr("Mute")).clicked() {
                    pad.mute = !pad.mute;
                }
                if ui.add_sized([30.0, 24.0], egui::Button::new("S").selected(pad.solo)).on_hover_text(tr("Solo")).clicked() {
                    pad.solo = !pad.solo;
                }
                ui.add(egui::DragValue::new(&mut pad.echo).range(0.0..=1.0).speed(0.01).fixed_decimals(2)).on_hover_text(tr("Echo send"));
                ui.add(egui::DragValue::new(&mut pad.room).range(0.0..=1.0).speed(0.01).fixed_decimals(2)).on_hover_text(tr("Room send"));
                ui.end_row();
            }
        });
    }

    fn effects_tab(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>) {
        let mut e = engine.lock().unwrap();
        ui.spacing_mut().slider_width = 220.0;
        ui.label(egui::RichText::new(tr("Echo")).size(20.0).strong());
        ui.horizontal(|ui| {
            ui.label(tr("Time"));
            for (b, name) in [(0.5, "1/8"), (0.75, "3/16"), (1.0, "1/4"), (1.5, "3/8"), (2.0, "1/2")] {
                if ui.add_sized([60.0, 30.0], egui::Button::new(name).selected((e.echo_beats - b).abs() < 0.01)).clicked() {
                    e.echo_beats = b;
                }
            }
        });
        ui.add(egui::Slider::new(&mut e.echo_fb, 0.0..=0.9).text(tr("Repeats")).fixed_decimals(2));
        ui.add(egui::Slider::new(&mut e.echo_level, 0.0..=1.5).text(tr("Echo level")).fixed_decimals(2));
        ui.add_space(10.0);
        ui.label(egui::RichText::new(tr("Room")).size(20.0).strong());
        ui.add(egui::Slider::new(&mut e.room_size, 0.0..=1.0).text(tr("Size")).fixed_decimals(2));
        ui.add(egui::Slider::new(&mut e.room_level, 0.0..=1.5).text(tr("Room level")).fixed_decimals(2));
        ui.add_space(10.0);
        ui.label(egui::RichText::new(tr("Master")).size(20.0).strong());
        ui.add(egui::Slider::new(&mut e.master, 0.0..=1.5).text(tr("Volume")).fixed_decimals(2));
        ui.label(egui::RichText::new(tr("Each pad sends to the echo and the room by its own Echo and Room (Pad or Mixer).")).color(Color32::from_gray(170)));
    }

    fn finish_recording(&mut self, engine: &Arc<Mutex<Engine>>, rec: &Arc<Mutex<Rec>>, bars: Option<u8>) {
        let (l, r, rate) = {
            let mut r = rec.lock().unwrap();
            r.on = false;
            (std::mem::take(&mut r.l), std::mem::take(&mut r.r), r.rate)
        };
        self.rec_timed = None;
        self.rec_since = None;
        let s = if bars.is_some() {
            Some(Sample { l, r, rate })
        } else {
            trimmed(&l, &r, rate, 600.0)
        };
        let Some(s) = s.filter(|s| s.len() > (rate * 0.05) as usize && s.peak() > 0.004) else {
            self.say(tr("Nothing heard from the FM-1: play it while recording"));
            return;
        };
        let mut e = engine.lock().unwrap();
        let p = &mut e.pads[self.sel];
        let n = s.len() as f32 / s.rate;
        if let Some(d) = dir() {
            let f = d.join("sounds").join(format!("rec-{}.wav", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
            let _ = write_wav(&f, &s);
        }
        p.sample = Some(Arc::new(s));
        p.zones.clear();
        p.start = 0.0;
        p.end = 1.0;
        p.name = format!("REC {}", self.sel + 1);
        if let Some(b) = bars {
            p.mode = Mode::Loop;
            p.beats = b * 4;
        } else if p.mode == Mode::Loop {
            p.mode = Mode::OneShot;
        }
        drop(e);
        self.refresh_files();
        self.say(format!("{} {}: {:.1} s", tr("Recorded into pad"), self.sel + 1, n));
    }

    #[allow(clippy::too_many_arguments)]
    /// Unleash: the FM-1's sound, note by note, matched to the closest hi-res sound and tuned to the FM-1's tone;
    /// before and after into two pads side by side.
    fn unleash_panel(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>, rec: &Arc<Mutex<Rec>>, fm1_out: Option<MidiOut>, ch: u8, hears: bool) {
        ui.label(egui::RichText::new(tr("Unleash the FM-1's sound")).size(20.0).strong().color(Color32::from_rgb(60, 220, 100)));
        ui.label(egui::RichText::new(tr("Samples the FM-1's selected track (the notes above), finds the closest hi-res sound and tunes it to the FM-1's own tone: no digital junk on top, a natural longer decay. Before and after go into two pads side by side, and into the sounds folder.")).color(Color32::from_gray(190)));
        // finished: before and after into the pads
        if let Some(job) = self.unleash.clone() {
            if job.done.load(Ordering::Relaxed) {
                self.unleash = None;
                let before = std::mem::take(&mut *job.before.lock().unwrap());
                let after = std::mem::take(&mut *job.after.lock().unwrap());
                if before.is_empty() || after.len() != before.len() {
                    let m = job.auto.msg.lock().unwrap().clone();
                    self.say(if m.is_empty() { tr("Unleash stopped").to_string() } else { m });
                } else {
                    let matched = *job.matched.lock().unwrap();
                    let name = matched.map(|m| crate::unleash::GM[m.0 as usize].to_string()).unwrap_or_else(|| tr("no close match: the FM-1, cleaned").to_string());
                    let (b, a) = (self.sel, (self.sel + 1) % PADS);
                    let mid = before.len() / 2;
                    let note = before[mid].0;
                    {
                        let mut e = engine.lock().unwrap();
                        for (p, zones, title) in [(b, &before, "FM-1 BEFORE".to_string()), (a, &after, format!("UNLEASHED {}", name.to_uppercase()))] {
                            let pad = &mut e.pads[p];
                            pad.sample = Some(zones[mid].1.clone());
                            pad.root = zones[mid].0;
                            pad.zones = zones.clone();
                            pad.mode = Mode::Keys;
                            pad.name = title.chars().take(24).collect();
                            pad.start = 0.0;
                            pad.end = 1.0;
                            pad.release = 0.4;
                        }
                    }
                    let _ = save_kit(&engine.lock().unwrap());
                    self.compare = Some(Compare {
                        before: b,
                        after: a,
                        name: name.clone(),
                        note,
                        wave: [peaks(&before[mid].1, 240), peaks(&after[mid].1, 240)],
                        bands: [crate::unleash::bands(&before[mid].1.l, before[mid].1.rate), crate::unleash::bands(&after[mid].1.l, after[mid].1.rate)],
                        folder: job.folder.lock().unwrap().clone(),
                    });
                    self.say(format!("{} {}: {} {} {}, {} {}", tr("Unleashed"), name, tr("pad"), b + 1, tr("before"), a + 1, tr("after")));
                    self.refresh_files();
                }
            }
        }
        if let Some(job) = self.unleash.clone() {
            let at = job.auto.at.load(Ordering::Relaxed);
            let sampling = at < job.auto.of;
            let text = if sampling { job.auto.msg.lock().unwrap().clone() } else { job.phase.lock().unwrap().clone() };
            ui.add(egui::ProgressBar::new(if sampling { at as f32 / job.auto.of.max(1) as f32 } else { 1.0 }).text(text).desired_width(420.0).animate(!sampling));
            if ui.button(tr("Stop")).clicked() {
                job.auto.cancel.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else {
            let notes: Vec<u8> = (self.auto_lo..=self.auto_hi).step_by(self.auto_every.max(1) as usize).collect();
            let secs = notes.len() as f32 * (self.auto_hold + self.auto_tail + 0.15) + 2.0;
            let ok = hears && fm1_out.is_some() && crate::rich::downloaded() && self.auto.is_none();
            let label = format!("⚡ {} ({} {} {}, {} {}, ~{:.0} s)", tr("Unleash"), tr("pads"), self.sel + 1, (self.sel + 1) % PADS + 1, notes.len(), tr("notes"), secs);
            let b = egui::Button::new(egui::RichText::new(label).size(19.0).strong().color(Color32::BLACK)).fill(Color32::from_rgb(60, 220, 100)).min_size(egui::vec2(340.0, 46.0));
            let go = ui.add_enabled(ok, b).on_hover_text(tr("Before goes into the selected pad, after into the next one")).clicked() || (ok && self.want_unleash);
            if go {
                self.want_unleash = false;
                if let Some(out) = fm1_out.clone() {
                    let auto = Arc::new(AutoJob { cancel: AtomicBool::new(false), done: AtomicBool::new(false), at: AtomicU32::new(0), of: notes.len() as u32, msg: Mutex::new(String::new()), zones: Mutex::new(Vec::new()) });
                    let job = Arc::new(UnleashJob { auto, phase: Mutex::new(String::new()), done: AtomicBool::new(false), matched: Mutex::new(None), before: Mutex::new(Vec::new()), after: Mutex::new(Vec::new()), folder: Mutex::new(None) });
                    self.unleash = Some(job.clone());
                    let (r, v, h, t) = (rec.clone(), self.auto_vel, self.auto_hold, self.auto_tail);
                    std::thread::spawn(move || unleash_run(job, r, out, ch, notes, v, h, t));
                }
            }
            if !crate::rich::downloaded() {
                ui.label(egui::RichText::new(tr("Needs the Rich sounds (GeneralUser GS): Sound menu, Rich, Download.")).color(Color32::from_gray(160)));
            } else if !(hears && fm1_out.is_some()) {
                ui.label(egui::RichText::new(tr("Needs the FM-1 plugged in over USB (its MIDI and its sound).")).color(Color32::from_gray(160)));
            }
        }
        // the compare's notes: stop, then the next
        if let Some((until, p, note, next)) = self.cmp_play {
            if Instant::now() >= until {
                engine.lock().unwrap().unpress(p, Some(note));
                self.cmp_play = None;
                if let Some(q) = next {
                    engine.lock().unwrap().press(q, Some(note), None, 0.9);
                    self.cmp_play = Some((Instant::now() + Duration::from_millis(2200), q, note, None));
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        let Some(c) = &self.compare else { return };
        let (cb, ca, note) = (c.before, c.after, c.note);
        let mut play: Option<(usize, Option<usize>)> = None;
        ui.add_space(6.0);
        ui.label(egui::RichText::new(format!("{} {} · {}", tr("Before and after, at"), note_name(note), c.name)).size(18.0).strong());
        ui.columns(2, |cols| {
            for (k, col) in cols.iter_mut().enumerate() {
                let (title, color, pad) = if k == 0 { (tr("Before: FM-1"), Color32::from_rgb(233, 196, 106), cb) } else { (tr("After: Unleashed"), Color32::from_rgb(60, 220, 100), ca) };
                egui::Frame::new().fill(Color32::from_rgb(18, 32, 46)).stroke(Stroke::new(3.0_f32, color)).corner_radius(12.0).inner_margin(10.0).show(col, |ui| {
                    ui.label(egui::RichText::new(title).size(20.0).strong().color(color));
                    let w = ui.available_width();
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, 60.0), Sense::hover());
                    let pt = ui.painter_at(r);
                    let wave = &c.wave[k];
                    let pk = wave.iter().cloned().fold(1e-6, f32::max);
                    for (i, v) in wave.iter().enumerate() {
                        let x = r.min.x + r.width() * i as f32 / wave.len() as f32;
                        let h = v / pk * r.height() * 0.5;
                        pt.line_segment([Pos2::new(x, r.center().y - h), Pos2::new(x, r.center().y + h)], Stroke::new(1.5_f32, color));
                    }
                    let (r, _) = ui.allocate_exact_size(egui::vec2(w, 90.0), Sense::hover());
                    let pt = ui.painter_at(r);
                    pt.rect_filled(r, 4.0, Color32::from_rgb(8, 14, 22));
                    let bands = &c.bands[k];
                    let bw = r.width() / bands.len() as f32;
                    for (i, d) in bands.iter().enumerate() {
                        let h = ((d + 90.0) / 90.0).clamp(0.0, 1.0) * r.height();
                        let x = r.min.x + bw * i as f32;
                        pt.rect_filled(Rect::from_min_max(Pos2::new(x + 1.0, r.max.y - h), Pos2::new(x + bw - 1.0, r.max.y)), 1.0, color);
                    }
                    pt.text(Pos2::new(r.min.x + 4.0, r.min.y + 2.0), egui::Align2::LEFT_TOP, tr("low  →  high (to 20 kHz)"), egui::FontId::proportional(13.0), Color32::from_gray(170));
                    if ui.add(egui::Button::new(egui::RichText::new(format!("▶ {} ({} {})", if k == 0 { tr("Play before") } else { tr("Play after") }, tr("pad"), pad + 1)).size(18.0)).min_size(egui::vec2(w, 38.0))).clicked() {
                        play = Some((pad, None));
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(egui::RichText::new(tr("▶ Before, then after")).size(18.0).strong()).fill(Color32::from_rgb(70, 110, 200)).min_size(egui::vec2(260.0, 40.0))).clicked() {
                play = Some((cb, Some(ca)));
            }
            if let Some(f) = &c.folder {
                if ui.button(tr("Open the Unleashed sounds")).clicked() {
                    let _ = std::process::Command::new("open").arg(f).spawn();
                }
            }
        });
        if let Some((p, next)) = play {
            let mut e = engine.lock().unwrap();
            if let Some((_, q, n, _)) = self.cmp_play.take() {
                e.unpress(q, Some(n));
            }
            e.press(p, Some(note), None, 0.9);
            self.cmp_play = Some((Instant::now() + Duration::from_millis(2200), p, note, next));
        }
    }

    fn record_tab(&mut self, ui: &mut egui::Ui, engine: &Arc<Mutex<Engine>>, rec: &Arc<Mutex<Rec>>, hears: bool, fm1_out: Option<MidiOut>, ch: u8) {
        ui.label(egui::RichText::new(tr("Record the FM-1")).size(20.0).strong());
        if !hears {
            ui.label(egui::RichText::new(tr("The FM-1 sends no sound to this computer over USB: plug it in and open the Sampler again.")).color(Color32::from_rgb(255, 150, 100)));
        } else {
            let (on, peak, secs) = {
                let r = rec.lock().unwrap();
                (r.on, r.peak, r.l.len() as f32 / r.rate.max(1.0))
            };
            ui.horizontal(|ui| {
                ui.label(tr("FM-1 sound"));
                let (r, p) = ui.allocate_painter(egui::vec2(200.0, 18.0), Sense::hover());
                p.rect_filled(r.rect, 3.0, Color32::from_gray(45));
                let lv = (peak.max(0.0001).log10() * 20.0 + 48.0).clamp(0.0, 48.0) / 48.0;
                let mut f = r.rect;
                f.set_width(r.rect.width() * lv);
                p.rect_filled(f, 3.0, if peak > 0.95 { Color32::RED } else { Color32::from_rgb(80, 200, 110) });
            });
            ui.horizontal(|ui| {
                ui.label(tr("Length"));
                for (b, name) in [(0u8, tr("Free")), (1, tr("1 bar")), (2, tr("2 bars")), (4, tr("4 bars"))] {
                    if ui.add_sized([70.0, 30.0], egui::Button::new(name).selected(self.rec_bars == b)).on_hover_text(tr("Bars: starts on the next bar (the steps start if stopped) and becomes a Loop")).clicked() {
                        self.rec_bars = b;
                    }
                }
            });
            // (Auto-sample records through the same input: the button waits while it runs)
            let auto = self.auto.is_some() || self.unleash.is_some();
            let busy = (on && !auto) || self.rec_timed.is_some();
            let label = if busy { format!("■ {} ({:.1} s)", tr("Stop recording"), secs) } else { format!("{} {}", tr("Record into pad"), self.sel + 1) };
            let b = egui::Button::new(egui::RichText::new(label).size(19.0).strong()).fill(if busy { Color32::from_rgb(190, 40, 40) } else { Color32::from_rgb(120, 40, 40) });
            if ui.add_enabled_ui(!auto, |ui| ui.add_sized([300.0, 44.0], b)).inner.clicked() {
                if busy {
                    let bars = self.rec_timed.map(|t| t.1);
                    self.finish_recording(engine, rec, bars.filter(|_| on));
                } else if self.rec_bars > 0 {
                    let mut e = engine.lock().unwrap();
                    e.play();
                    let from = e.bars + 1;
                    self.rec_timed = Some((from, self.rec_bars));
                } else {
                    let mut r = rec.lock().unwrap();
                    r.l.clear();
                    r.r.clear();
                    r.on = true;
                    self.rec_since = Some(Instant::now());
                }
            }
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new(tr("Auto-sample the FM-1")).size(20.0).strong());
        ui.label(egui::RichText::new(tr("Plays the FM-1's selected track note by note and records each one into a pad: then that pad plays the FM-1's sound up and down your keyboard, beside the FM-1.")).color(Color32::from_gray(190)));
        if let Some(job) = self.auto.clone() {
            let at = job.at.load(Ordering::Relaxed);
            ui.add(egui::ProgressBar::new(at as f32 / job.of.max(1) as f32).text(job.msg.lock().unwrap().clone()).desired_width(420.0));
            if ui.button(tr("Stop")).clicked() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        } else {
            ui.horizontal(|ui| {
                let mut lo = self.auto_lo as i32;
                let mut hi = self.auto_hi as i32;
                ui.label(tr("From"));
                ui.add(egui::DragValue::new(&mut lo).range(12..=108).custom_formatter(|v, _| note_name(v as u8)));
                ui.label(tr("to"));
                ui.add(egui::DragValue::new(&mut hi).range(12..=108).custom_formatter(|v, _| note_name(v as u8)));
                ui.label(tr("every"));
                ui.add(egui::DragValue::new(&mut self.auto_every).range(1..=12).suffix(" st"));
                self.auto_lo = lo.min(hi) as u8;
                self.auto_hi = hi.max(lo) as u8;
            });
            ui.horizontal(|ui| {
                ui.label(tr("Hold"));
                ui.add(egui::DragValue::new(&mut self.auto_hold).range(0.2..=8.0).speed(0.05).suffix(" s"));
                ui.label(tr("Tail"));
                ui.add(egui::DragValue::new(&mut self.auto_tail).range(0.1..=6.0).speed(0.05).suffix(" s"));
                ui.label(tr("Velocity"));
                ui.add(egui::DragValue::new(&mut self.auto_vel).range(1..=127));
            });
            let notes: Vec<u8> = (self.auto_lo..=self.auto_hi).step_by(self.auto_every.max(1) as usize).collect();
            let secs = notes.len() as f32 * (self.auto_hold + self.auto_tail + 0.15);
            let ok = hears && fm1_out.is_some();
            let label = format!("{} {} ({} {}, ~{:.0} s)", tr("Auto-sample into pad"), self.sel + 1, notes.len(), tr("notes"), secs);
            if ui.add_enabled(ok, egui::Button::new(egui::RichText::new(label).size(17.0)).min_size(egui::vec2(300.0, 40.0))).clicked() {
                if let Some(out) = fm1_out.clone() {
                    let job = Arc::new(AutoJob { cancel: AtomicBool::new(false), done: AtomicBool::new(false), at: AtomicU32::new(0), of: notes.len() as u32, msg: Mutex::new(String::new()), zones: Mutex::new(Vec::new()) });
                    self.auto = Some(job.clone());
                    self.auto_pad = self.sel;
                    let (r, v, h, t) = (rec.clone(), self.auto_vel, self.auto_hold, self.auto_tail);
                    std::thread::spawn(move || auto_sample(job, r, out, ch, notes, v, h, t));
                }
            }
            if !ok {
                ui.label(egui::RichText::new(tr("Needs the FM-1 plugged in over USB (its MIDI and its sound).")).color(Color32::from_gray(160)));
            }
        }
        ui.add_space(12.0);
        if crate::unleash::ENABLED {
            self.unleash_panel(ui, engine, rec, fm1_out.clone(), ch, hears);
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new(tr("Kit")).size(20.0).strong());
        ui.horizontal(|ui| {
            if ui.button(tr("Save kit")).on_hover_text(tr("Kept for next time (it's also saved when the Sampler closes)")).clicked() {
                let r = save_kit(&engine.lock().unwrap());
                self.say(match r { Ok(()) => tr("Kit saved").to_string(), Err(e) => e });
            }
            if ui.button(tr("Factory kit")).on_hover_text(tr("The drums, bass, stab, pad and loops it came with")).clicked() {
                let mut e = engine.lock().unwrap();
                e.stop();
                e.pads = factory();
                e.bpm = 100.0;
            }
            if ui.button(tr("Open sounds folder")).clicked() {
                if let Some(d) = dir() {
                    let _ = std::fs::create_dir_all(d.join("sounds"));
                    #[cfg(target_os = "macos")]
                    let _ = std::process::Command::new("open").arg(d.join("sounds")).spawn();
                    #[cfg(target_os = "windows")]
                    let _ = std::process::Command::new("explorer").arg(d.join("sounds")).spawn();
                    #[cfg(target_os = "linux")]
                    let _ = std::process::Command::new("xdg-open").arg(d.join("sounds")).spawn();
                }
            }
            if ui.button(tr("Refresh")).clicked() {
                self.refresh_files();
            }
        });
        if !self.files.is_empty() {
            ui.label(egui::RichText::new(format!("{} {}:", tr("Sounds folder: click one to put it in pad"), self.sel + 1)).color(Color32::from_gray(190)));
            let files = self.files.clone();
            ui.horizontal_wrapped(|ui| {
                for f in files {
                    let n = f.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if ui.button(n).clicked() {
                        self.load_file(&f);
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(e: &mut Engine, secs: f32) -> Vec<(f32, f32)> {
        let n = (e.rate * secs) as usize;
        let mut out = vec![(0.0, 0.0); n];
        e.render(n, &mut |i, l, r| out[i] = (l, r));
        out
    }

    fn eng() -> Engine {
        let mut e = Engine::new(48000.0);
        e.pads = factory();
        e
    }

    #[test]
    fn a_pad_plays_and_ends() {
        let mut e = eng();
        e.press(0, None, None, 1.0);
        let out = run(&mut e, 0.2);
        assert!(out.iter().any(|(l, _)| l.abs() > 0.2));
        run(&mut e, 1.0);
        assert!(!e.audible(), "the kick ended");
    }

    #[test]
    fn steps_play_in_time() {
        let mut e = eng();
        e.bpm = 120.0;
        e.play();
        // pattern A: kick on 1, 7, 9: at 120 BPM a step is 125 ms
        let out = run(&mut e, 2.0);
        let hits: Vec<usize> = (0..out.len() / 480).filter(|&b| {
            let now = out[b * 480..(b + 1) * 480].iter().map(|x| x.0.abs()).fold(0.0, f32::max);
            let before = if b == 0 { 0.0 } else { out[(b - 1) * 480..b * 480].iter().map(|x| x.0.abs()).fold(0.0, f32::max) };
            now > 0.3 && before < 0.15
        }).collect();
        assert!(hits.first().is_some_and(|&b| b <= 1), "{hits:?}");
        assert_eq!(e.bars, 2, "two bars in two seconds");
    }

    #[test]
    fn a_loop_follows_the_tempo() {
        let mut e = eng();
        e.bpm = 100.0;
        let a = e.clip_inc(13);
        e.bpm = 150.0;
        let b = e.clip_inc(13);
        assert!((b / a - 1.5).abs() < 0.001);
        // made at 100 BPM, 8 beats long: plays at its own speed (44.1 kHz on 48 kHz)
        assert!((a - 44100.0 / 48000.0).abs() < 0.01, "{a}");
    }

    #[test]
    fn keys_play_higher_notes_faster() {
        let mut e = eng();
        e.press(10, Some(33), None, 1.0);
        let low = e.voices.last().unwrap().inc;
        e.press(10, Some(45), None, 1.0);
        let high = e.voices.last().unwrap().inc;
        assert!((high / low - 2.0).abs() < 0.001);
    }

    #[test]
    fn hats_choke_each_other() {
        let mut e = eng();
        e.press(4, None, None, 1.0);
        run(&mut e, 0.05);
        e.press(3, None, None, 1.0);
        run(&mut e, 0.05);
        assert!(e.voices.iter().all(|v| v.pad != 4), "the open hat was cut off");
    }

    #[test]
    fn wav_round_trip() {
        let s = Sample { l: vec![0.0, 0.5, -0.5, 0.25], r: vec![0.1, 0.2, 0.3, 0.4], rate: 44100.0 };
        let f = std::env::temp_dir().join("sampler_test.wav");
        write_wav(&f, &s).unwrap();
        let t = read_wav(&f).unwrap();
        assert_eq!(t.l, s.l);
        assert_eq!(t.r, s.r);
        assert_eq!(t.rate, 44100.0);
    }

    #[test]
    fn many_voices_never_clip_hard() {
        let mut e = eng();
        for p in 0..13 {
            e.press(p, None, None, 1.0);
        }
        let out = run(&mut e, 0.5);
        assert!(out.iter().all(|(l, r)| l.abs() <= 1.0 && r.abs() <= 1.0));
    }
}

//! Studio Orchestra: a film orchestra in a big scoring hall, inspired by Spitfire Audio's Abbey Road One (an
//! orchestra recorded in Abbey Road's Studio One). Built from the hi-res instruments already in Rich (GeneralUser GS,
//! downloaded once from Get sounds): each section layers several of them, a little detuned and spread like real
//! players, the low notes doubled by the basses, then a big hall around it all. Plays what the FM-1's keys and a
//! keyboard play, out of this computer.
use std::sync::atomic::{AtomicU8, Ordering};

pub const ID: &str = "orchestra";

/// One layer: a General MIDI program, how loud, an octave shift, and from which note down it plays (basses).
#[derive(Clone, Copy)]
pub struct Layer {
    pub program: u8,
    pub level: f32,
    pub octave: i8,
    /// plays only notes below this (128: all)
    pub below: u8,
}

const fn l(program: u8, level: f32, octave: i8, below: u8) -> Layer {
    Layer { program, level, octave, below }
}

#[derive(Clone, Copy)]
pub struct Section {
    pub name: &'static str,
    pub layers: &'static [Layer],
    /// How much of the hall (0..1).
    pub hall: f32,
}

pub const SECTIONS: [Section; 6] = [
    Section { name: "Full Orchestra", hall: 0.45, layers: &[l(48, 0.75, 0, 128), l(49, 0.55, 0, 128), l(60, 0.45, 0, 128), l(43, 0.6, -1, 60), l(71, 0.25, 1, 128)] },
    Section { name: "Strings", hall: 0.4, layers: &[l(48, 0.8, 0, 128), l(49, 0.6, 0, 128), l(40, 0.3, 0, 128), l(43, 0.6, -1, 55)] },
    Section { name: "Brass", hall: 0.35, layers: &[l(61, 0.7, 0, 128), l(60, 0.6, 0, 128), l(57, 0.45, 0, 72), l(58, 0.5, -1, 55)] },
    Section { name: "Woodwinds", hall: 0.3, layers: &[l(73, 0.6, 0, 128), l(71, 0.55, 0, 128), l(68, 0.45, 0, 128), l(70, 0.5, -1, 60)] },
    Section { name: "Choir", hall: 0.5, layers: &[l(52, 0.8, 0, 128), l(53, 0.5, 0, 128), l(91, 0.25, 0, 128)] },
    // the 1966 Studio Two string octet (four violins, two violas, two cellos), miked very close: solo instruments, not
    // a section, almost no room, so every bow stroke bites
    Section { name: "Eleanor Rigby Strings", hall: 0.06, layers: &[l(40, 0.5, 0, 128), l(40, 0.4, 0, 128), l(41, 0.44, 0, 76), l(42, 0.53, -1, 62), l(42, 0.37, 0, 60)] },
];

/// The section playing (picked in the Sound menu).
pub static SECTION: AtomicU8 = AtomicU8::new(0);

pub fn section() -> Section {
    SECTIONS[SECTION.load(Ordering::Relaxed) as usize % SECTIONS.len()]
}

/// The hall: eight damped combs and four allpasses (Freeverb's lengths, made longer: a big scoring stage).
const COMBS: [f32; 8] = [1116.0, 1188.0, 1277.0, 1356.0, 1422.0, 1491.0, 1557.0, 1617.0];
const ALLS: [f32; 4] = [556.0, 441.0, 341.0, 225.0];
const HALL_SIZE: f32 = 1.45;

struct Comb { buf: Vec<f32>, at: usize, lp: f32 }
impl Comb {
    fn next(&mut self, x: f32) -> f32 {
        let y = self.buf[self.at];
        self.lp = y * 0.6 + self.lp * 0.4;
        self.buf[self.at] = x + self.lp * 0.88;
        self.at = (self.at + 1) % self.buf.len();
        y
    }
}
struct Allpass { buf: Vec<f32>, at: usize }
impl Allpass {
    fn next(&mut self, x: f32) -> f32 {
        let d = self.buf[self.at];
        self.buf[self.at] = x + d * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        d - x * 0.5
    }
}

pub struct Orchestra {
    synth: rustysynth::Synthesizer,
    /// the section the channels are set up for
    set_for: u8,
    held: Vec<(u8, Vec<(i32, i32)>)>,
    left: Vec<f32>,
    right: Vec<f32>,
    combs: Vec<Comb>,
    alls: Vec<Allpass>,
}

impl Orchestra {
    /// None until Rich (GeneralUser GS) is downloaded.
    pub fn new(rate: u32) -> Option<Orchestra> {
        let mut settings = rustysynth::SynthesizerSettings::new(rate as i32);
        settings.maximum_polyphony = 96;
        let synth = rustysynth::Synthesizer::new(&crate::rich::font()?, &settings).ok()?;
        let k = rate as f32 / 44100.0 * HALL_SIZE;
        Some(Orchestra {
            synth,
            set_for: 255,
            held: Vec::new(),
            left: Vec::new(),
            right: Vec::new(),
            combs: COMBS.iter().map(|&n| Comb { buf: vec![0.0; (n * k) as usize], at: 0, lp: 0.0 }).collect(),
            alls: ALLS.iter().map(|&n| Allpass { buf: vec![0.0; (n * k) as usize], at: 0 }).collect(),
        })
    }

    /// Each layer on a channel of its own: its instrument, its level, a little detune and a place left to right.
    fn follow(&mut self) {
        let s = SECTION.load(Ordering::Relaxed);
        if s == self.set_for {
            return;
        }
        self.synth.note_off_all(false);
        self.held.clear();
        self.set_for = s;
        let sec = section();
        for (ch, layer) in sec.layers.iter().enumerate() {
            let ch = ch as i32;
            self.synth.process_midi_message(ch, 0xC0, layer.program as i32, 0);
            self.synth.process_midi_message(ch, 0xB0, 7, (layer.level * 127.0) as i32);
            // spread the players: pan from left to right across the stage
            let pan = 64 + ((ch as f32 - (sec.layers.len() as f32 - 1.0) / 2.0) * 22.0) as i32;
            self.synth.process_midi_message(ch, 0xB0, 10, pan.clamp(20, 108));
            // a few cents apart (pitch bend, +-2 semitones range: 8192 is centre, 41 steps ~ 1 cent)
            let bend = 8192 + (ch - 2) * 3 * 41;
            self.synth.process_midi_message(ch, 0xE0, bend & 0x7f, bend >> 7);
            // the sections' own reverb off: the hall below is the room
            self.synth.process_midi_message(ch, 0xB0, 91, 0);
        }
    }

    pub fn note_on(&mut self, key: u8, vel: u8) {
        self.follow();
        self.note_off(key);
        let mut sounding = Vec::new();
        for (ch, layer) in section().layers.iter().enumerate() {
            if key >= layer.below {
                continue;
            }
            let k = key as i32 + 12 * layer.octave as i32;
            if (0..128).contains(&k) {
                self.synth.note_on(ch as i32, k, vel.max(1) as i32);
                sounding.push((ch as i32, k));
            }
        }
        self.held.push((key, sounding));
    }

    pub fn note_off(&mut self, key: u8) {
        if let Some(i) = self.held.iter().position(|(k, _)| *k == key) {
            let (_, notes) = self.held.remove(i);
            for (ch, k) in notes {
                self.synth.note_off(ch, k);
            }
        }
    }

    pub fn all_off(&mut self) {
        self.synth.note_off_all(false);
        self.held.clear();
    }

    /// Added into `out` (mono), times `g`.
    pub fn render(&mut self, out: &mut [f32], g: f32) {
        self.follow();
        self.left.resize(out.len(), 0.0);
        self.right.resize(out.len(), 0.0);
        self.synth.render(&mut self.left, &mut self.right);
        let hall = section().hall;
        for (o, (l, r)) in out.iter_mut().zip(self.left.iter().zip(&self.right)) {
            let dry = (l + r) * 0.5 * 3.5;            // GeneralUser GS's headroom, less for the layers adding up
            let into = dry * 0.02;
            let mut v: f32 = self.combs.iter_mut().map(|c| c.next(into)).sum();
            for ap in self.alls.iter_mut() {
                v = ap.next(v);
            }
            *o += (dry * (1.0 - 0.3 * hall) + v * hall) * g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_are_sane() {
        for s in SECTIONS {
            assert!(!s.layers.is_empty() && s.layers.len() <= 16, "{}", s.name);
            assert!(s.layers.iter().all(|l| l.program < 128 && l.level > 0.0 && l.level <= 1.0));
        }
    }

    /// With GeneralUser GS downloaded: every section sounds, low notes get their basses, and it goes quiet after.
    #[test]
    fn every_section_plays_when_rich_is_downloaded() {
        if !crate::rich::downloaded() {
            return;
        }
        let rate = 48000;
        let mut o = Orchestra::new(rate).unwrap();
        for i in 0..SECTIONS.len() {
            SECTION.store(i as u8, Ordering::Relaxed);
            o.note_on(48, 100);
            assert!(o.held[0].1.len() >= 2, "{}: layers", SECTIONS[i].name);
            let mut a = vec![0.0; rate as usize];
            o.render(&mut a, 1.0);
            let peak = a.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.05 && peak < 1.5, "{}: peak {peak}", SECTIONS[i].name);
            o.note_off(48);
            let mut b = vec![0.0; rate as usize * 6];
            o.render(&mut b, 1.0);
            let end = b[b.len() - 4800..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(end < 0.01, "{}: still {end}", SECTIONS[i].name);
        }
        SECTION.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod demo {
    use super::*;
    /// Each section playing a little phrase to $ORCH_DEMO/<n>.f32 (cargo test --release orchestra_demo -- --ignored)
    #[test]
    #[ignore]
    fn orchestra_demo() {
        let dir = std::env::var("ORCH_DEMO").unwrap();
        let rate = 48000u32;
        let mut o = Orchestra::new(rate).unwrap();
        for i in 0..SECTIONS.len() {
            SECTION.store(i as u8, Ordering::Relaxed);
            let mut out = Vec::new();
            let notes: [(&[u8], f32); 3] = [(&[48, 55, 60, 64], 2.0), (&[45, 52, 57, 60], 2.0), (&[41, 53, 57, 60, 65], 3.0)];
            for (chord, secs) in notes {
                for &n in chord { o.note_on(n, 96); }
                let mut b = vec![0.0f32; (rate as f32 * secs * 0.9) as usize];
                o.render(&mut b, 0.8);
                out.extend(b);
                for &n in chord { o.note_off(n); }
                let mut b = vec![0.0f32; (rate as f32 * secs * 0.1) as usize];
                o.render(&mut b, 0.8);
                out.extend(b);
            }
            let mut b = vec![0.0f32; rate as usize * 2];
            o.render(&mut b, 0.8);
            out.extend(b);
            std::fs::write(format!("{dir}/{i}.f32"), out.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
        }
    }
}

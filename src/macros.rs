//! Macros: one click does a job that takes many presses on the FM-1 (stop and go back to the tracks, clear a track,
//! mute track 3...). Each firmware family has its own file (macros/<family>.txt), because firmwares put the same job
//! on different buttons, and some can't do it at all: a macro only shows for the firmware it was written for.
//!
//! A file: `family NAME`, `match WORD` (a whole word of what the FM-1 says it runs, as tours do), then macros:
//! `macro<TAB>its name<TAB>safe|confirm<TAB>what it does`, and under it its steps, one a line, indented:
//!   tap BUTTON          press and let go
//!   hold BUTTON         press and keep holding (let go by `release`, or at the end)
//!   release BUTTON
//!   key N | key C4      a white key by number from the left (1 = F3 .. 16 = G5), or a key by its name, tapped
//!   turn KNOB N         an encoder N clicks (negative: back)
//!   wait MS
//! `confirm` macros (they clear, overwrite or erase something) ask first. Every button held is let go at the end,
//! and when a macro is stopped.
use std::time::{Duration, Instant};

const FILES: [(&str, &str); 1] = [("sloop", include_str!("../macros/sloop.txt"))];
/// A tap: down this long, then this long before the next step.
const DOWN: Duration = Duration::from_millis(120);
const GAP: Duration = Duration::from_millis(160);

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Tap(u8),
    Hold(u8),
    Release(u8),
    Turn(u8, i32),
    Wait(Duration),
    /// A setting straight to a value through SLOOP's editor protocol (SET: scope 1 global, 0 the selected track):
    /// menu choices wrap round on the FM-1, so turning a knob can't land on one for sure.
    Set(u8, u8, i32),
    /// The selected track's sound into user slot 0..31 (editor UP_STORE, cmd 19; the device names it itself)
    Store(u8),
}

#[derive(Clone, Debug)]
pub struct Macro {
    pub name: String,
    /// the heading it shows under (`group` lines in the file)
    pub group: String,
    pub confirm: bool,
    pub about: String,
    pub steps: Vec<Step>,
}

pub struct Family {
    pub name: String,
    matches: Vec<String>,
    pub macros: Vec<Macro>,
}

/// What the app sends: a button or key pressed or let go, an encoder turned.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Press(u8, bool),
    Turn(u8, i32),
    Raw(Vec<u8>),
}

/// SLOOP's editor SET (web/EDITOR_PROTOCOL.md cmd 3): F0 7D 'F' 'L' 3 scope id v14 F7, v14 = value + 8192, LSB first.
pub fn set_msg(scope: u8, id: u8, v: i32) -> Vec<u8> {
    let w = (v + 8192).clamp(0, 16383) as u16;
    vec![0xF0, 0x7D, b'F', b'L', 3, scope, id, (w & 127) as u8, (w >> 7) as u8, 0xF7]
}

fn button(name: &str) -> Option<u8> {
    crate::knobs::BUTTONS.iter().position(|b| b.eq_ignore_ascii_case(name)).map(|i| i as u8)
}

fn knob(name: &str) -> Option<u8> {
    let name = name.replace('_', " ");
    crate::knobs::NAMES.iter().position(|k| k.eq_ignore_ascii_case(&name)).map(|i| i as u8)
}

/// The white keys, F3 .. G5, as semitones above F3.
const WHITE: [u8; 16] = [0, 2, 4, 6, 7, 9, 11, 12, 14, 16, 18, 19, 21, 23, 24, 26];

/// A key's remote id (14 = F3): by white-key number (1..16) or by name (F3 .. G5, sharps as F#3).
fn key(s: &str) -> Option<u8> {
    if let Ok(n) = s.parse::<usize>() {
        return (1..=16).contains(&n).then(|| 14 + WHITE[n - 1]);
    }
    let s = s.to_uppercase();
    let (name, oct) = s.split_at(s.find(|c: char| c.is_ascii_digit())?);
    let oct: i32 = oct.parse().ok()?;
    let pc = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"].iter().position(|n| *n == name)? as i32;
    let k = oct * 12 + pc - (3 * 12 + 5); // F3 = 0
    (0..27).contains(&k).then(|| 14 + k as u8)
}

fn parse_step(line: &str) -> Option<Step> {
    let w: Vec<&str> = line.split_whitespace().collect();
    Some(match w.as_slice() {
        ["tap", b] => Step::Tap(button(b)?),
        ["hold", b] => Step::Hold(button(b)?),
        ["release", b] => Step::Release(button(b)?),
        ["key", k] => Step::Tap(key(k)?),
        ["hold", "key", k] => Step::Hold(key(k)?),
        ["release", "key", k] => Step::Release(key(k)?),
        ["turn", k @ .., n] => Step::Turn(knob(&k.join(" "))?, n.parse().ok()?),
        ["wait", ms] => Step::Wait(Duration::from_millis(ms.parse().ok()?)),
        ["set", "global", id, v] => Step::Set(1, id.parse().ok().filter(|i: &u8| *i < 128)?, v.parse().ok()?),
        ["store", "sound", n] => Step::Store(n.parse::<u8>().ok().filter(|n| (1..=32).contains(n))? - 1),
        ["set", "track", id, v] => Step::Set(0, id.parse().ok().filter(|i: &u8| *i < 128)?, v.parse().ok()?),
        _ => return None,
    })
}

/// Reads a family's file. Lines that don't read are returned, so a test can catch a misspelt button.
fn parse(src: &str) -> (Family, Vec<String>) {
    let mut f = Family { name: String::new(), matches: Vec::new(), macros: Vec::new() };
    let mut bad = Vec::new();
    let mut group = String::new();
    for line in src.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()) {
        let cols: Vec<&str> = line.split('\t').collect();
        match cols[0].trim() {
            "family" => f.name = cols.get(1).unwrap_or(&"").to_string(),
            "group" => group = cols.get(1).unwrap_or(&"").to_string(),
            "match" => f.matches = cols[1..].iter().map(|m| m.to_uppercase()).collect(),
            "macro" => f.macros.push(Macro {
                name: cols.get(1).unwrap_or(&"").to_string(),
                group: group.clone(),
                confirm: cols.get(2) == Some(&"confirm"),
                about: cols.get(3).unwrap_or(&"").to_string(),
                steps: Vec::new(),
            }),
            _ => match (parse_step(line.trim()), f.macros.last_mut()) {
                (Some(s), Some(m)) => m.steps.push(s),
                _ => bad.push(line.to_string()),
            },
        }
    }
    (f, bad)
}

/// The macros for the firmware the FM-1 reports ("FELUCCA SLOOP 2.8.5", or its USB name), if it has any.
pub fn for_firmware(firmware: &str) -> Option<Family> {
    let words: Vec<String> = firmware.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').map(|w| w.to_uppercase()).collect();
    FILES.iter().map(|(_, src)| parse(src).0).find(|f| f.matches.iter().any(|m| words.contains(m)))
}

/// A macro running: its presses go out on time, one frame at a time.
pub struct Run {
    pub name: String,
    queue: Vec<(Duration, Cmd)>,
    started: Instant,
    held: Vec<u8>,
}

impl Run {
    pub fn new(m: &Macro, now: Instant) -> Run {
        let mut q = Vec::new();
        let mut t = Duration::ZERO;
        let mut held: Vec<u8> = Vec::new();
        for s in &m.steps {
            match *s {
                Step::Tap(id) => {
                    q.push((t, Cmd::Press(id, true)));
                    q.push((t + DOWN, Cmd::Press(id, false)));
                    t += DOWN + GAP;
                }
                Step::Hold(id) => {
                    q.push((t, Cmd::Press(id, true)));
                    held.push(id);
                    t += GAP;
                }
                Step::Release(id) => {
                    q.push((t, Cmd::Press(id, false)));
                    held.retain(|h| *h != id);
                    t += GAP;
                }
                Step::Turn(k, n) => {
                    q.push((t, Cmd::Turn(k, n)));
                    t += GAP;
                }
                Step::Wait(d) => t += d,
                Step::Store(slot) => {
                    q.push((t, Cmd::Raw(vec![0xF0, 0x7D, b'F', b'L', 19, slot, 0, 0xF7])));
                    t += Duration::from_millis(1200); // writes flash: allow 1 s
                }
                Step::Set(sc, id, v) => {
                    q.push((t, Cmd::Raw(set_msg(sc, id, v))));
                    t += GAP;
                }
            }
        }
        for id in held {
            q.push((t, Cmd::Press(id, false)));
        }
        Run { name: m.name.clone(), queue: q, started: now, held: Vec::new() }
    }

    /// What's due now.
    pub fn tick(&mut self, now: Instant) -> Vec<Cmd> {
        let t = now.duration_since(self.started);
        let n = self.queue.iter().take_while(|(at, _)| *at <= t).count();
        let out: Vec<Cmd> = self.queue.drain(..n).map(|(_, c)| c).collect();
        for c in &out {
            if let Cmd::Press(id, down) = *c {
                if down { self.held.push(id) } else { self.held.retain(|h| *h != id) }
            }
        }
        out
    }

    pub fn done(&self) -> bool {
        self.queue.is_empty()
    }

    /// Stopped part way: everything still held is let go.
    pub fn stop(&mut self) -> Vec<Cmd> {
        self.queue.clear();
        self.held.drain(..).map(|id| Cmd::Press(id, false)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_every_file_reads() {
        for (id, src) in FILES {
            let (f, bad) = parse(src);
            assert!(bad.is_empty(), "{id}: lines that don't read: {bad:?}");
            assert!(!f.name.is_empty() && !f.matches.is_empty(), "{id}: family and match");
            for m in &f.macros {
                assert!(!m.steps.is_empty(), "{id}: {} has no steps", m.name);
                assert!(!m.about.is_empty(), "{id}: {} says nothing about what it does", m.name);
            }
        }
    }

    #[test]
    fn anything_that_saves_records_or_clears_asks_first() {
        for (id, src) in FILES {
            for m in parse(src).0.macros {
                let touches = m.steps.iter().any(|s| matches!(s, Step::Tap(9) | Step::Hold(9) | Step::Tap(13) | Step::Hold(13)));
                assert!(!touches || m.confirm, "{id}: {} presses SAVE or REC without asking", m.name);
            }
        }
    }

    #[test]
    fn keys_by_number_and_by_name() {
        assert_eq!(key("1"), Some(14));
        assert_eq!(key("F3"), Some(14));
        assert_eq!(key("C4"), Some(14 + 7));
        assert_eq!(key("5"), Some(14 + 7));
        assert_eq!(key("16"), Some(14 + 26));
        assert_eq!(key("G5"), Some(40));
        assert_eq!(key("F#3"), Some(15));
        assert_eq!(key("17"), None);
        assert_eq!(key("A5"), None);
    }

    #[test]
    fn steps_read() {
        assert_eq!(parse_step("turn KNOB 2 -3"), Some(Step::Turn(3, -3)));
        assert_eq!(parse_step("turn SELECT 4"), Some(Step::Turn(0, 4)));
        assert_eq!(parse_step("set global 2 1"), Some(Step::Set(1, 2, 1)));
        assert_eq!(parse_step("store sound 31"), Some(Step::Store(30)));
        assert_eq!(parse_step("store sound 33"), None);
        assert_eq!(set_msg(1, 2, 1), vec![0xF0, 0x7D, 0x46, 0x4C, 3, 1, 2, 1, 64, 0xF7]);
        assert_eq!(parse_step("hold GLO"), Some(Step::Hold(7)));
        assert_eq!(parse_step("hold key 3"), Some(Step::Hold(14 + 4)));
        assert_eq!(parse_step("tap BOGUS"), None);
    }

    #[test]
    fn a_hold_is_let_go_at_the_end_and_when_stopped() {
        let m = Macro { name: "t".into(), group: String::new(), confirm: false, about: "t".into(), steps: vec![Step::Hold(7), Step::Tap(14), Step::Wait(Duration::from_secs(1))] };
        let t0 = Instant::now();
        let mut r = Run::new(&m, t0);
        let all: Vec<Cmd> = (0..40).flat_map(|i| r.tick(t0 + Duration::from_millis(50 * i))).collect();
        assert!(r.done());
        assert_eq!(all.first(), Some(&Cmd::Press(7, true)));
        assert_eq!(all.last(), Some(&Cmd::Press(7, false)));
        let mut r = Run::new(&m, t0);
        r.tick(t0 + Duration::from_millis(100));
        assert_eq!(r.stop(), vec![Cmd::Press(7, false)]);
        assert!(r.done());
    }

    #[test]
    fn text_draws() {
        for (_, src) in FILES {
            for c in src.chars() {
                assert!(c.is_ascii() || "–—’“”".contains(c), "{c:?} may not draw in the app's font");
            }
        }
    }
}

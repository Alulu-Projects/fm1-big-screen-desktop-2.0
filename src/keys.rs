//! Keys: a keyboard (or any MIDI device) playing the FM-1 through this app, and what's been
//! played, for the spyglass. Like FM-1 Big Screen + Spyglass on Android (Keys.java, Played.java).
//!
//! Everything from the keyboard goes on to the FM-1 as it came, clock included, except SysEx
//! (that's how the FM-1 is updated). By default every channel message moves to channel 1, where
//! the FM-1 listens: a keyboard knocked onto another channel would be silent otherwise. The FM-1's
//! own keys reach the spyglass too, when KEY OUT is on (its SEQ page 6/8 MIDI TRACK).

use std::sync::{Arc, Mutex};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutputConnection};

use crate::{is_fm1, APP_NAME};

/// What's been played: the last note and how hard, and the keys held now (for chord names).
pub struct Played {
    down: [bool; 128],
    pub last_note: Option<u8>,
    last_velocity: u8,
    first_velocity: Option<u8>,
    velocity_varies: bool,
    pub note_ons: u64,
    /// When the last MIDI note came (heard notes wait while MIDI is playing: it's exact).
    midi_at: Option<std::time::Instant>,
    /// The note heard in the FM-1's sound (pitch.rs), held as a key while it sounds.
    heard: Option<u8>,
}

impl Default for Played {
    fn default() -> Played {
        Played { down: [false; 128], last_note: None, last_velocity: 0, first_velocity: None, velocity_varies: false, note_ons: 0, midi_at: None, heard: None }
    }
}

impl Played {
    fn event(&mut self, kind: u8, note: u8, value: u8) {
        let note = note & 127;
        match kind {
            0x90 if value > 0 => {
                self.midi_at = Some(std::time::Instant::now());
                self.down[note as usize] = true;
                self.last_note = Some(note);
                self.last_velocity = value;
                match self.first_velocity {
                    None => self.first_velocity = Some(value),
                    Some(v) if v != value => self.velocity_varies = true,
                    _ => {}
                }
                self.note_ons += 1;
            }
            0x80 | 0x90 => self.down[note as usize] = false,
            0xB0 if note == 123 || note == 120 => self.down = [false; 128],
            _ => {}
        }
    }

    /// A note heard in the FM-1's sound (None: none now). Shown like a key held, unless MIDI notes came in the last
    /// two seconds (then those are what's playing, exactly).
    pub fn heard(&mut self, note: Option<u8>) {
        if self.midi_at.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) {
            if let Some(h) = self.heard.take() {
                self.down[h as usize] = false;
            }
            return;
        }
        if note == self.heard {
            return;
        }
        if let Some(h) = self.heard.take() {
            self.down[h as usize] = false;
        }
        if let Some(n) = note {
            self.down[n as usize] = true;
            self.last_note = Some(n);
            self.note_ons += 1;
            self.heard = Some(n);
        }
    }

    /// How hard the last key was hit; none until two different ones came (some keyboards always send the same).
    pub fn velocity(&self) -> Option<u8> {
        self.velocity_varies.then_some(self.last_velocity)
    }

    pub fn keys_down(&self) -> Vec<u8> {
        (0..128u8).filter(|&n| self.down[n as usize]).collect()
    }
}

/// One stream's running status; SysEx (the FM-1's screen) passes through untouched.
#[derive(Default)]
pub struct Parser {
    status: u8,
    d1: u8,
    have: bool,
}

impl Parser {
    pub fn feed(&mut self, bytes: &[u8], played: &mut Played) {
        for &b in bytes {
            if b >= 0xF8 {
                continue; // clock and the like
            }
            if b >= 0x80 {
                self.status = if b < 0xF0 { b } else { 0 };
                self.have = false;
                continue;
            }
            let kind = self.status & 0xF0;
            if self.status == 0 || kind == 0xC0 || kind == 0xD0 {
                continue; // one data byte, nothing to track
            }
            if !self.have {
                self.d1 = b;
                self.have = true;
            } else {
                self.have = false; // running status: the next pair reuses it
                played.event(kind, self.d1, b);
            }
        }
    }
}

/// Keeps what can be passed on: SysEx dropped; with `channel` 1 to 16, channel messages moved to that channel
/// (1 by default, where the FM-1 listens; another for a firmware that listens there, e.g. ChoralRoot's MIDI Keys).
#[derive(Default)]
struct Filter {
    sysex: bool,
}

impl Filter {
    fn pass(&mut self, bytes: &[u8], channel: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            if b == 0xF0 {
                self.sysex = true;
            } else if b == 0xF7 {
                self.sysex = false;
            } else if b >= 0xF8 {
                out.push(b); // clock and the like, even inside SysEx
            } else if !self.sysex || b >= 0x80 {
                self.sysex = false; // a status byte ends a SysEx that never closed
                out.push(if channel > 0 && (0x80..0xF0).contains(&b) { (b & 0xF0) | (channel - 1) } else { b });
            }
        }
        out
    }
}

/// Ports that can play the FM-1: everything but the FM-1 itself.
pub fn sources() -> Vec<String> {
    let Ok(input) = MidiInput::new(APP_NAME) else { return vec![] };
    let mut names: Vec<String> = Vec::new();
    for n in input.ports().iter().filter_map(|p| input.port_name(p).ok()).filter(|n| !is_fm1(n)) {
        if !names.contains(&n) {
            names.push(n);   // (a device listed twice by the system, as after a replug: once)
        }
    }
    names
}

/// Picked by itself when nothing was chosen: a keyboard, not a virtual port or another app's, nor a
/// keyboard's "Transport" / "DAW" port.
pub fn plugged(name: &str) -> bool {
    let n = name.to_lowercase();
    !["iac", "bridge", "spyglass", "network", "session", "virtual", "wi-fi", "loopmidi", "through", "transport", "daw", "ctrl"]
        .iter()
        .any(|h| n.contains(h))
}

/// Of those, which to pick first: one that looks like a keyboard before, say, an audio interface's MIDI port.
pub fn keyboard_first(names: &[String]) -> Option<String> {
    let looks = |n: &String| {
        let n = n.to_lowercase();
        ["key", "piano", "minilab", "launch", "oxygen", "keystep", "microkorg", "akai", "arturia", "novation", "m-audio", "roland", "yamaha", "casio", "korg"]
            .iter()
            .any(|h| n.contains(h))
    };
    let usable: Vec<&String> = names.iter().filter(|n| plugged(n)).collect();
    usable.iter().find(|n| looks(n)).or(usable.first()).map(|n| n.to_string())
}

/// The other keyboards plugged in besides `main` (one port each: a keyboard's first, by keyboard_first's liking), to
/// play the FM-1 too. Only ports that look like keyboards (not an audio interface's MIDI port, not a DAW port).
pub fn others(names: &[String], main: Option<&str>) -> Vec<String> {
    let device = |n: &str| n.split([' ', '(']).next().unwrap_or(n).to_lowercase();
    let mut seen: Vec<String> = main.map(|m| vec![device(m)]).unwrap_or_default();
    let mut out = Vec::new();
    let mut rest: Vec<String> = names.iter().filter(|n| plugged(n)).cloned().collect();
    while let Some(first) = keyboard_first(&rest) {
        rest.retain(|n| *n != first);
        let d = device(&first);
        let n = first.to_lowercase();
        let looks = ["key", "piano", "minilab", "launch", "oxygen", "keystep", "microkorg", "akai", "arturia", "novation", "m-audio", "roland", "yamaha", "casio", "korg"]
            .iter().any(|h| n.contains(h));
        if looks && !seen.contains(&d) {
            seen.push(d);
            out.push(first);
        }
    }
    out
}

/// Each keyboard's own channel (its port: 1..16, 0 as they come), chosen in Keys: on SLOOP channel 1, 2, 3 play tracks
/// 1, 2, 3 and 10 the drums, so each keyboard can play its own sound. A keyboard not here uses the Keys menu's "Send on".
/// The keyboards plugged in now, looked up at most once a second (for the bar, drawn every frame).
pub fn plugged_in() -> Vec<String> {
    static CACHE: Mutex<Option<(std::time::Instant, Vec<String>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if c.as_ref().is_none_or(|(t, _)| t.elapsed().as_millis() >= 1000) {
        *c = Some((std::time::Instant::now(), sources()));
    }
    c.as_ref().unwrap().1.clone()
}

/// In KB_CHANNEL: the keyboard plays the app's own sound (the Mellotron sound picked in Sound), not the FM-1.
pub const APP_SOUND: u8 = 100;
pub static KB_CHANNEL: Mutex<std::collections::BTreeMap<String, u8>> = Mutex::new(std::collections::BTreeMap::new());

/// The keyboard a note was last played on (its port): the panel and the spyglass follow it.
pub static LAST_PLAYED: Mutex<Option<String>> = Mutex::new(None);
/// When a note was last played on each keyboard (its port): both panels show while two were played lately.
pub static PLAYED_AT: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());

/// A note-on (velocity above 0) in these bytes (running status followed).
fn has_note_on(m: &[u8]) -> bool {
    let (mut status, mut i) = (0u8, 0usize);
    while i < m.len() {
        let b = m[i];
        if b >= 0xf8 { i += 1; continue; }
        if b >= 0x80 { status = b; i += 1; continue; }
        if status & 0xf0 == 0x90 && i + 1 < m.len() && m[i + 1] > 0 { return true; }
        i += if matches!(status & 0xf0, 0xc0 | 0xd0) { 1 } else { 2 };
    }
    false
}

/// A keyboard's input, passed on to the FM-1 (`out`) and into `played`.
pub struct Keys {
    pub name: String,
    _input: MidiInputConnection<()>,
    /// A Keystation's transport buttons, on a port of their own (shown, not passed on).
    _transport: Option<MidiInputConnection<()>>,
}

impl Keys {
    /// `out`: where the notes go, the FM-1's link while there is one (None: the spyglass still shows them).
    /// `main`: the keyboard the panel shows first; the panel then follows the one last played (LAST_PLAYED).
    pub fn open(name: &str, out: Arc<Mutex<Option<Arc<Mutex<MidiOutputConnection>>>>>, played: Arc<Mutex<Played>>, channel: u8, ctx: eframe::egui::Context, main: bool) -> Option<Keys> {
        let mut input = MidiInput::new(APP_NAME).ok()?;
        input.ignore(Ignore::None); // clock goes through too
        let port = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| n == name))?;
        if main {
            crate::controls::opened(name);
        }
        let show = ctx.clone();
        let (mut filter, mut parser) = (Filter::default(), Parser::default());
        // its name for the spyglass ("Keystation 49 MK3 (USB MIDI)" -> "Keystation 49 MK3")
        let keyboard = name.split(" (").next().unwrap_or(name).to_string();
        let port_name = name.to_string();
        let port_t = name.to_string();
        let connection = input
            .connect(
                &port,
                "FM-1 Big Screen keys",
                move |_, bytes, _| {
                    if has_note_on(bytes) {
                        {
                            let mut at = PLAYED_AT.lock().unwrap();
                            at.retain(|(n, _)| *n != port_name);
                            at.push((port_name.clone(), std::time::Instant::now()));
                        }
                        let mut last = LAST_PLAYED.lock().unwrap();
                        if last.as_deref() != Some(port_name.as_str()) {
                            *last = Some(port_name.clone());
                            ctx.request_repaint(); // (the panel and the spyglass change to this keyboard)
                        }
                    }
                    // its knobs and sliders show on the panel while the panel shows this keyboard
                    if crate::controls::feed_port(&port_name, bytes, false) {
                        ctx.request_repaint();
                    }
                    let own = KB_CHANNEL.lock().unwrap().get(&port_name).copied();
                    let app_only = own == Some(APP_SOUND);
                    let own = own.filter(|&c| c != APP_SOUND);
                    let ch = own.unwrap_or(channel);
                    let pass = filter.pass(bytes, ch);
                    if pass.is_empty() {
                        return;
                    }
                    // With the Mellotron on, the keyboard's notes play it instead of the FM-1 (the FM-1's own sound, a
                    // piano say, played under the Mellotron); everything else (knobs, pedal) still goes to the FM-1.
                    // the notes go to the FM-1 too unless it's turned down ("only the Mellotron": its FM-1 light is dark)
                    // (a keyboard with its own FM-1 track picked on the bar always plays that track, Mellotron or not)
                    let to_fm1 = if app_only || own.is_none() && crate::mellotron::is_on() && crate::FM1_DOWN.load(std::sync::atomic::Ordering::Relaxed) { without_notes(&pass) } else { pass.clone() };
                    let fm1 = out.lock().unwrap().clone();
                    if !to_fm1.is_empty() {
                        if let Some(o) = &fm1 {
                            let _ = o.lock().unwrap().send(&to_fm1);
                        }
                    }
                    // The Lookout: the synths found play it too; with none of them and no FM-1, the AIK Piano
                    crate::lookout::others(&pass, fm1.is_some());
                    parser.feed(&pass, &mut played.lock().unwrap());
                    if own.is_none() {
                        crate::mellotron::feed_keys(&keyboard, &pass); // and the Mellotron, when it's on
                        crate::sampler::feed(&pass); // and the Sampler, while it's open
                    }
                    ctx.request_repaint(); // the spyglass
                },
                (),
            )
            .ok()?;
        let transport = crate::controls::transport_of(name, &sources()).and_then(|t| {
            let input = MidiInput::new(APP_NAME).ok()?;
            let port = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| n == t))?;
            input.connect(&port, "FM-1 Big Screen transport", move |_, bytes, _| {
                if crate::controls::feed_port(&port_t, bytes, true) {
                    show.request_repaint();
                }
            }, ()).ok()
        });
        Some(Keys { name: name.to_string(), _input: connection, _transport: transport })
    }
}

/// `m` without its Note On and Note Off messages (running status followed: notes sent as one status byte and several
/// pairs go too); everything else passes as it is.
fn without_notes(m: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(m.len());
    let mut status = 0u8;
    for &b in m {
        if b >= 0xf8 {
            out.push(b); // clock and the like
        } else if b >= 0x80 {
            status = b;
            if !matches!(b & 0xf0, 0x80 | 0x90) {
                out.push(b);
            }
        } else if !matches!(status & 0xf0, 0x80 | 0x90) {
            out.push(b);
        }
    }
    out
}

/// All notes off on every channel, so nothing hangs when the keyboard goes mid-note.
pub fn silence(out: &Mutex<MidiOutputConnection>) {
    let mut out = out.lock().unwrap();
    for ch in 0..16u8 {
        let _ = out.send(&[0xB0 | ch, 123, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_notes_on_channel_one_and_drops_sysex() {
        let mut f = Filter::default();
        // A Keystation on channel 13; a SysEx in the middle; clock inside it still goes.
        assert_eq!(f.pass(&[0x9C, 60, 100], 1), vec![0x90, 60, 100]);
        assert_eq!(f.pass(&[0x9C, 60, 100], 3), vec![0x92, 60, 100]); // ChoralRoot's MIDI Keys on 3
        assert_eq!(f.pass(&[0x9C, 60, 100], 0), vec![0x9C, 60, 100]);
        assert_eq!(f.pass(&[0xF0, 0x7D, 0xF8, 1, 2, 0xF7, 0x8C, 60, 0], 1), vec![0xF8, 0x80, 60, 0]);
    }

    #[test]
    fn picks_the_keyboard_first() {
        let ports = ["IAC Driver Bus 1", "AIR 192 6", "Keystation 49 MK3 (USB MIDI)", "Keystation 49 MK3 (Transport)"].map(String::from);
        assert_eq!(keyboard_first(&ports).as_deref(), Some("Keystation 49 MK3 (USB MIDI)"));
        assert_eq!(keyboard_first(&["AIR 192 6".to_string()]).as_deref(), Some("AIR 192 6"));
    }

    #[test]
    fn tracks_notes_and_chords() {
        let (mut p, mut played) = (Parser::default(), Played::default());
        p.feed(&[0x90, 60, 90, 64, 90, 67, 90], &mut played); // running status
        assert_eq!(played.keys_down(), vec![60, 64, 67]);
        assert_eq!(played.last_note, Some(67));
        assert_eq!(played.velocity(), None); // all the same so far
        p.feed(&[0x80, 64, 0, 0x90, 72, 40], &mut played);
        assert_eq!(played.keys_down(), vec![60, 67, 72]);
        assert_eq!(played.velocity(), Some(40));
        // The FM-1's screen (SysEx) in between changes nothing.
        p.feed(&[0xF0, 0x7D, b'F', b'S', 1, 0, 0, 0xF7], &mut played);
        assert_eq!(played.note_ons, 4);
    }

    #[test]
    fn with_the_mellotron_on_only_notes_stay_off_the_fm1() {
        // notes (one with running status), a sustain pedal, clock, a program change
        let m = [0x90, 60, 90, 64, 90, 0xb0, 64, 127, 0xf8, 0x80, 60, 0, 0xc0, 5];
        assert_eq!(without_notes(&m), vec![0xb0, 64, 127, 0xf8, 0xc0, 5]);
    }
}

#[cfg(test)]
mod others_tests {
    use super::others;
    #[test]
    fn both_keyboards() {
        let n: Vec<String> = ["IAC Driver Bus 1", "AIR 192 6", "Minilab3 MIDI", "Minilab3 DIN THRU", "Minilab3 MCU/HUI", "Minilab3 ALV",
            "Keystation 49 MK3 (USB MIDI)", "Keystation 49 MK3 (Transport)"].iter().map(|s| s.to_string()).collect();
        assert_eq!(others(&n, Some("Minilab3 MIDI")), vec!["Keystation 49 MK3 (USB MIDI)".to_string()]);
        assert_eq!(others(&n, Some("Keystation 49 MK3 (USB MIDI)")), vec!["Minilab3 MIDI".to_string()]);
        assert!(super::has_note_on(&[0x90, 60, 100]));
        assert!(!super::has_note_on(&[0x90, 60, 0]));
        assert!(super::has_note_on(&[0xb0, 1, 5, 0x91, 62, 9]));
        assert!(!super::has_note_on(&[0xb0, 1, 5, 7, 9]));
    }
}

/// A keyboard just plugged in shows at once: its panel comes up (as if just played), without waiting for a key.
/// (The keyboards there when the app opened don't count.)
pub fn notice_plugged(sources: &[String]) {
    static SEEN: Mutex<Option<Vec<String>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    if let Some(before) = seen.as_ref() {
        for n in sources.iter().filter(|n| !before.contains(n)) {
            let mut at = PLAYED_AT.lock().unwrap();
            at.retain(|(m, _)| m != n);
            at.push((n.clone(), std::time::Instant::now()));
            *LAST_PLAYED.lock().unwrap() = Some(n.clone());
        }
    }
    *seen = Some(sources.to_vec());
}

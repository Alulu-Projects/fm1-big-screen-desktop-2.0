//! The keyboard's own controls beside the FM-1's screen, in the empty room at its sides (the screen never shrinks):
//! what's on the left of a Keystation 49 (volume, pitch, mod, transport), a MiniLab 3's knobs and sliders with what its
//! little screen says, and for any other keyboard what it has sent so far. They follow the real ones, and can be dragged.
//!
//! The MiniLab doesn't send its little screen's text: what's written here is worked out from the knob, slider, pad or key
//! touched, and from the program (Arturia / DAW) it says it's in.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke};

use crate::i18n::{tr, trf};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Layout {
    Keystation,
    MiniLab,
    #[default]
    Other,
}

/// MiniLab 3: what its knobs 1..8 and sliders 1..4 send in its two own programs.
const ARTURIA: ([u8; 8], [u8; 4]) = ([74, 71, 76, 77, 93, 18, 19, 16], [82, 83, 85, 17]);
const DAW: ([u8; 8], [u8; 4]) = ([86, 87, 89, 90, 110, 111, 116, 117], [14, 15, 30, 31]);
/// The transport, as Mackie Control notes: Rewind, Forward, Stop, Play, Record, then the arrows.
const MACKIE: [(u8, &str); 10] = [(91, "<<"), (92, ">>"), (93, "Stop"), (94, "Play"), (95, "Rec"), (96, "Up"), (97, "Down"), (98, "Left"), (99, "Right"), (100, "Center")];

/// What the keyboard's own transport buttons do on the FM-1 (a Keystation 49 MK3's eight, as tried on one):
/// Stop, Play and Rec as on screen; Up and Down turn SELECT (along the choices), Left and Right turn PRESETS
/// (the sound before / after), and the middle button presses SEL (select or confirm).
fn transport_ask(name: &str) -> Option<Ask> {
    Some(match name {
        "Stop" => Ask::Stop,
        "Play" => Ask::Play,
        "Rec" => Ask::Record,
        "Up" => Ask::Turn(0, -1),
        "Down" => Ask::Turn(0, 1),
        "Left" => Ask::Turn(6, -1),
        "Right" => Ask::Turn(6, 1),
        "Center" => Ask::Tap(3),
        _ => return None,
    })
}

/// The keyboard's own button presses, waiting for the app to send them on (they come on MIDI's thread).
static PRESSED: Mutex<Vec<Ask>> = Mutex::new(Vec::new());

/// The transport buttons pressed on the keyboards since last asked: for the FM-1.
pub fn take_pressed() -> Vec<Ask> {
    std::mem::take(&mut *PRESSED.lock().unwrap())
}
/// The MiniLab's, with Shift and pads 4 to 8 in its DAW program.
const ML_TRANSPORT: [(u8, &str); 5] = [(105, "Loop"), (106, "Stop"), (107, "Play"), (108, "Rec"), (109, "Tap")];

/// What has been heard from the keyboard chosen in Keys.
#[derive(Default)]
pub struct Controls {
    pub layout: Layout,
    /// The keyboard's MIDI port ("Minilab3 MIDI"): the panel shows this one.
    pub port: String,
    name: String,
    /// Each controller's last value (none: not heard yet, so not known).
    cc: std::collections::HashMap<u8, u8>,
    /// -1..1
    bend: f32,
    /// A MiniLab's program, "Arturia" or "DAW".
    mode: Option<&'static str>,
    /// What was touched last: its name and its value.
    pub head: String,
    pub value: String,
    at: Option<Instant>,
    /// The transport button pressed last.
    button: Option<(&'static str, Instant)>,
}

pub static NOW: Mutex<Option<Controls>> = Mutex::new(None);
/// A second keyboard's panel, on the right, while both are being played (main.rs: both played in the last seconds).
pub static SECOND: Mutex<Option<Controls>> = Mutex::new(None);

/// A MiniLab 3's keyboard port (not its DIN THRU, MCU/HUI or ALV ones).
pub fn is_minilab(port: &str) -> bool {
    let n = port.to_lowercase().replace(' ', "");
    n.contains("minilab3") && !["thru", "mcu", "hui", "alv", "midiin"].iter().any(|o| n.contains(o))
}

/// A Keystation's second port, the one its transport buttons use.
pub fn transport_of(port: &str, all: &[String]) -> Option<String> {
    let base = port.split(" (").next()?;
    (layout_of(port) == Layout::Keystation).then(|| all.iter().find(|n| n.starts_with(base) && n.to_lowercase().contains("transport")).cloned()).flatten()
}

pub fn layout_of(port: &str) -> Layout {
    if is_minilab(port) {
        Layout::MiniLab
    } else if port.to_lowercase().contains("keystation") {
        Layout::Keystation
    } else {
        Layout::Other
    }
}

/// Which keyboard to open: a MiniLab 3 plugged in is taken by itself, unless another was picked while it was there
/// (`declined`); else the one chosen ("" any, "-" none).
pub fn wanted(choice: &str, declined: bool, sources: &[String]) -> Option<String> {
    if !declined {
        if let Some(m) = sources.iter().find(|n| is_minilab(n)) {
            return Some(m.clone());
        }
    }
    match choice {
        "-" => None,
        "" => crate::keys::keyboard_first(sources),
        name => sources.iter().find(|n| *n == name).cloned(),
    }
}

/// A keyboard was opened.
/// The keyboard the panel shows now (its port), if any.
pub fn showing() -> Option<String> {
    NOW.lock().unwrap().as_ref().map(|c| c.port.clone())
}

/// Each keyboard's panel as it was left (its sliders, last values, last note), kept while another one is shown.
static KEPT: Mutex<Vec<Controls>> = Mutex::new(Vec::new());

/// Feed a keyboard's bytes to its panel, whichever side shows it (`transport`: from its transport port). True: shown.
pub fn feed_port(port: &str, bytes: &[u8], transport: bool) -> bool {
    for side in [&NOW, &SECOND] {
        if let Some(c) = side.lock().unwrap().as_mut().filter(|c| c.port == port) {
            return c.feed(bytes, transport);
        }
    }
    // not shown now: its panel still follows it (so it's as left when it comes back)
    let mut kept = KEPT.lock().unwrap();
    let i = match kept.iter().position(|c| c.port == port) {
        Some(i) => i,
        None => { kept.push(Controls::new(port)); kept.len() - 1 }
    };
    kept[i].feed(bytes, transport);
    false
}

/// Every keyboard's knobs and sliders as last left (its port: controller: value), kept in the settings across starts.
static SAVED: Mutex<std::collections::BTreeMap<String, std::collections::HashMap<u8, u8>>> = Mutex::new(std::collections::BTreeMap::new());
/// A knob or slider moved since the settings were last saved.
pub static MOVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For the settings: {"Keystation 49 MK3 (USB MIDI)": {"7": 100, "1": 0}, ...}
pub fn remembered() -> serde_json::Value {
    let saved = SAVED.lock().unwrap();
    serde_json::Value::Object(saved.iter().map(|(p, m)| (p.clone(), serde_json::Value::Object(
        m.iter().map(|(c, v)| (c.to_string(), serde_json::json!(v))).collect()))).collect())
}

/// From the settings, at the start.
pub fn remember(v: &serde_json::Value) {
    let Some(o) = v.as_object() else { return };
    let mut saved = SAVED.lock().unwrap();
    for (p, m) in o {
        let Some(m) = m.as_object() else { continue };
        saved.insert(p.clone(), m.iter().filter_map(|(c, v)| Some((c.parse().ok()?, v.as_u64()?.min(127) as u8))).collect());
    }
}

/// The keyboard on the right (None: one panel only). Its panel as it was left, or new; the one there before is kept.
pub fn show_second(port: Option<&str>) {
    let mut second = SECOND.lock().unwrap();
    if second.as_ref().map(|c| c.port.as_str()) == port {
        return;
    }
    let mut kept = KEPT.lock().unwrap();
    if let Some(old) = second.take() {
        kept.retain(|c| c.port != old.port);
        kept.push(old);
    }
    *second = port.map(|p| match kept.iter().position(|c| c.port == p) {
        Some(i) => kept.remove(i),
        None => Controls::new(p),
    });
}

/// Show this keyboard's panel: as it was left when it was last shown, or new. The one shown before is kept.
pub fn show(port: &str) {
    let mut now = NOW.lock().unwrap();
    let mut kept = KEPT.lock().unwrap();
    if let Some(old) = now.take() {
        kept.retain(|c| c.port != old.port);
        kept.push(old);
    }
    *now = Some(match kept.iter().position(|c| c.port == port) {
        Some(i) => kept.remove(i),
        None => Controls::new(port),
    });
}

pub fn opened(port: &str) {
    *NOW.lock().unwrap() = Some(Controls::new(port));
}

pub fn closed() {
    *NOW.lock().unwrap() = None;
}

impl Controls {
    pub fn new(port: &str) -> Controls {
        let layout = layout_of(port);
        // (a MiniLab's normal program, until a knob, a slider or a change of program says it's in the other)
        let mode = (layout == Layout::MiniLab).then_some("Arturia");
        let cc = SAVED.lock().unwrap().get(port).cloned().unwrap_or_default();   // (its knobs and sliders as last left)
        Controls { layout, mode, cc, port: port.to_string(), name: port.split(" (").next().unwrap_or(port).trim_end_matches(" MIDI").replace("Minilab3", "MiniLab 3"), ..Default::default() }
    }

    fn say(&mut self, head: String, value: String) {
        (self.head, self.value, self.at) = (head, value, Some(Instant::now()));
    }

    /// One MIDI message from the keyboard, as it came (`transport`: from its transport port). True if it's something to show.
    pub fn feed(&mut self, m: &[u8], transport: bool) -> bool {
        // MiniLab 3: "program chosen" (Shift + pad 3): 1 Arturia, 2 DAW
        if let [0xF0, 0x00, 0x20, 0x6B, 0x7F, 0x42, 0x02, 0x00, 0x40, 0x62, p, ..] = *m {
            self.mode = match p { 1 => Some("Arturia"), 2 => Some("DAW"), _ => None };
            if let Some(mode) = self.mode {
                self.say(tr("Program").into(), mode.into());
            }
            return true;
        }
        let [s, a, b] = *m else { return false };
        match s & 0xF0 {
            0x90 if transport => {
                let Some(&(_, name)) = MACKIE.iter().find(|t| t.0 == a) else { return false };
                if b > 0 {
                    self.press(name);
                    // what it moves on the FM-1, under its name on the little screen
                    let does = match name { "Up" | "Down" => "SELECT", "Left" | "Right" => "PRESETS", "Center" => "SEL", _ => "" };
                    if !does.is_empty() {
                        self.say(tr(name).into(), does.into());
                    }
                    if let Some(a) = transport_ask(name) {
                        PRESSED.lock().unwrap().push(a);
                    }
                }
            }
            0x90 if b > 0 => {
                if self.layout == Layout::MiniLab && s & 15 == 9 && (36..52).contains(&a) {
                    let n = a - 36;
                    self.say(trf("Pad {}", &[&format!("{}{}", n % 8 + 1, if n > 7 { " B" } else { "" })]), b.to_string());
                } else {
                    self.say(crate::chord::note_name(a), b.to_string());
                }
            }
            0xB0 => self.controller(a, b),
            0xE0 => {
                self.bend = ((a as i32 | (b as i32) << 7) - 8192) as f32 / 8192.0;
                self.say(tr("Pitch").into(), format!("{:+}", (self.bend * 100.0).round() as i32));
            }
            _ => return false,
        }
        true
    }

    fn press(&mut self, name: &'static str) {
        self.button = Some((name, Instant::now()));
        self.say(tr(name).into(), String::new());
    }

    fn controller(&mut self, cc: u8, v: u8) {
        self.cc.insert(cc, v);
        SAVED.lock().unwrap().entry(self.port.clone()).or_default().insert(cc, v);
        MOVED.store(true, std::sync::atomic::Ordering::Relaxed);
        if self.layout == Layout::MiniLab {
            for (mode, (knobs, faders)) in [("Arturia", ARTURIA), ("DAW", DAW)] {
                let knob = knobs.iter().position(|&c| c == cc).map(|i| trf("Knob {}", &[&(i + 1)]));
                if let Some(head) = knob.or_else(|| faders.iter().position(|&c| c == cc).map(|i| trf("Slider {}", &[&(i + 1)]))) {
                    self.mode = Some(mode); // (only that program sends it)
                    return self.say(head, v.to_string());
                }
            }
            if let Some(&(_, name)) = ML_TRANSPORT.iter().find(|t| t.0 == cc) {
                if v > 0 {
                    self.press(name);
                }
                return;
            }
            if matches!(cc, 28 | 114) {
                return self.say(tr("Main knob").into(), if v > 64 { "+".into() } else { "-".into() });
            }
            if matches!(cc, 115 | 118) {
                return if v > 0 { self.say(tr("Main knob").into(), tr("Pressed").into()) };
            }
        }
        let head = match cc {
            1 => tr("Mod").to_string(),
            7 => tr("Volume").to_string(),
            64 => tr("Pedal").to_string(),
            _ => format!("CC {cc}"),
        };
        self.say(head, v.to_string());
    }

    fn knobs(&self) -> ([u8; 8], [u8; 4]) {
        if self.mode == Some("DAW") { DAW } else { ARTURIA }
    }

    fn value(&self, cc: u8) -> Option<f32> {
        self.cc.get(&cc).map(|&v| v as f32 / 127.0)
    }
}

const YELLOW: Color32 = Color32::from_rgb(255, 210, 31);
const DIM: Color32 = Color32::from_gray(120);
/// Narrower than this, the room beside the screen is left empty.
pub const ROOM: f32 = 120.0;
const FRESH: Duration = Duration::from_millis(1500);

/// A dial; dragged (up or right), its new value.
fn dial(ui: &mut egui::Ui, c: Pos2, r: f32, label: &str, v: Option<f32>, id: u8) -> Option<f32> {
    let resp = ui.interact(Rect::from_center_size(c, vec2(r * 2.3, r * 2.3)), ui.id().with(("control", id)), Sense::drag());
    let d = resp.drag_delta().x - resp.drag_delta().y;
    let p = ui.painter();
    p.circle_filled(c, r, Color32::from_gray(if resp.hovered() || resp.dragged() { 75 } else { 50 }));
    p.circle_stroke(c, r, Stroke::new(2.0_f32, if v.is_some() { YELLOW } else { Color32::from_gray(90) }));
    if let Some(v) = v {
        let a = (v - 0.5) * 270f32.to_radians() - std::f32::consts::FRAC_PI_2;
        p.line_segment([c, c + vec2(a.cos(), a.sin()) * r * 0.85], Stroke::new((r * 0.2).max(3.0), YELLOW));
    }
    p.text(c + vec2(0.0, r + 3.0), Align2::CENTER_TOP, label, FontId::proportional(15.0), Color32::from_gray(200));
    (d != 0.0).then(|| (v.unwrap_or(0.5) + d / 150.0).clamp(0.0, 1.0))
}

/// An upright slider (or a wheel: `centre`, 0..1 with its rest at 0.5); dragged or clicked, its new value; and whether it was let go.
fn slider(ui: &mut egui::Ui, r: Rect, label: &str, v: Option<f32>, centre: bool, id: u8) -> (Option<f32>, bool) {
    let resp = ui.interact(r.expand2(vec2(8.0, 4.0)), ui.id().with(("control", id)), Sense::click_and_drag());
    let set = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()).map(|q| ((r.bottom() - q.y) / r.height()).clamp(0.0, 1.0));
    let p = ui.painter();
    let w = if centre { r.width() * 0.8 } else { 10.0 };
    let rail = Rect::from_center_size(r.center(), vec2(w, r.height()));
    p.rect_filled(rail, 6.0, Color32::from_gray(45));
    let at = v.unwrap_or(0.5);
    let y = r.bottom() - 8.0 - at * (r.height() - 16.0);
    let on = if v.is_some() { YELLOW } else { DIM };
    if v.is_some() && !centre {
        p.rect_filled(Rect::from_min_max(egui::pos2(rail.left(), y), rail.right_bottom()), 6.0, YELLOW.gamma_multiply(0.5));
    }
    p.rect_filled(Rect::from_center_size(egui::pos2(r.center().x, y), vec2(r.width(), 14.0)), 5.0, if resp.hovered() || resp.dragged() { Color32::WHITE } else { on });
    p.text(egui::pos2(r.center().x, r.bottom() + 5.0), Align2::CENTER_TOP, label, FontId::proportional(16.0), Color32::from_gray(200));
    (set, resp.drag_stopped() || resp.clicked())
}

/// What the keyboard's panel asks of the app.
#[derive(Debug)]
pub enum Ask {
    /// A MIDI message for the FM-1, as if the keyboard had sent it.
    Send([u8; 3]),
    Play,
    Stop,
    Record,
    /// Turn the FM-1's knob (0 SELECT .. 6 PRESETS) by clicks.
    Turn(u8, i32),
    /// Press and let go of the FM-1's button (its id, as knobs::BUTTONS: 3 SEL).
    Tap(u8),
    /// The keyboard (its port) now plays this FM-1 track (1, 2, 3, 10 drums, keys::APP_SOUND the app's sound), or
    /// none (back to the Keys menu's channel).
    Track(String, Option<u8>),
}

/// The app's own sound picked in Sound ("Violin"; empty: none), for the panel's track buttons.
pub static APP_SOUND_NAME: Mutex<String> = Mutex::new(String::new());

/// Room the track buttons take at a panel's foot.
const TRACK_H: f32 = 62.0;

/// At a panel's foot: where this keyboard's sound comes from, and big buttons to pick it (1 2 3 Dr: the FM-1's
/// tracks; the app's sound when one is picked). The lit one is its track; tap it again: off.
fn track_row(ui: &mut egui::Ui, k: &Controls, r: Rect, ask: &mut Vec<Ask>) {
    let cur = crate::keys::KB_CHANNEL.lock().unwrap().get(&k.port).copied();
    let app = APP_SOUND_NAME.lock().unwrap().clone();
    let says = match cur {
        Some(crate::keys::APP_SOUND) => trf("Plays: {} (this computer)", &[&app]),
        Some(10) => tr("Plays: FM-1 drums").to_string(),
        Some(c) => trf("Plays: FM-1 track {}", &[&c]),
        None => tr("Plays: as Keys says").to_string(),
    };
    let p = ui.painter().clone();
    let fit = |s: &str, size: f32| {
        let g = p.layout_no_wrap(s.to_string(), FontId::proportional(size), Color32::WHITE);
        size * (r.width() / g.size().x).min(1.0)
    };
    p.text(r.center_top(), Align2::CENTER_TOP, &says, FontId::proportional(fit(&says, 14.0)), Color32::from_rgb(236, 206, 140));
    let mut choices: Vec<(u8, String)> = vec![(1, "1".into()), (2, "2".into()), (3, "3".into()), (10, "Dr".into())];
    if !app.is_empty() {
        choices.push((crate::keys::APP_SOUND, app.split_whitespace().next().unwrap_or(&app).to_string()));
    }
    let n = choices.len() as f32;
    let gap = 4.0;
    let w = (r.width() - gap * (n - 1.0)) / n;
    for (i, (c, txt)) in choices.into_iter().enumerate() {
        let b = Rect::from_min_size(egui::pos2(r.left() + i as f32 * (w + gap), r.top() + 22.0), vec2(w, 36.0));
        let on = cur == Some(c);
        let size = if txt.len() > 3 { 12.0 } else { 16.0 };
        let btn = egui::Button::new(egui::RichText::new(&txt).size(size).strong()).selected(on).wrap_mode(egui::TextWrapMode::Truncate);
        let tip = match c { 10 => tr("The FM-1's drum track").to_string(), crate::keys::APP_SOUND => trf("{}, played by this computer", &[&app]), c => trf("The FM-1's track {}", &[&c]) };
        if ui.scope(|ui| { ui.spacing_mut().button_padding.x = 1.0; ui.put(b, btn) }).inner.on_hover_text(tip).clicked() {
            ask.push(Ask::Track(k.port.clone(), if on { None } else { Some(c) }));
        }
    }
}

/// The controls in `left` and the little screen in `right`, the rooms at the sides of the FM-1's screen.
pub fn ui(ui: &mut egui::Ui, left: Rect, right: Rect) -> Vec<Ask> {
    let mut ask = Vec::new();
    if SECOND.lock().unwrap().is_some() {               // both keyboards being played: a panel each side
        for (side, at) in [(&NOW, left), (&SECOND, right)] {
            let mut lock = side.lock().unwrap();
            let Some(k) = lock.as_mut() else { continue };
            if at.width() < ROOM {
                continue;
            }
            let a = at.shrink2(vec2(10.0, 10.0));
            let strip_h = if a.height() < 460.0 { 46.0 } else { 74.0 };   // (a small window: a slimmer little screen)
            let strip = Rect::from_min_max(egui::pos2(a.left(), a.bottom() - strip_h), a.max);
            let p = ui.painter().clone();
            brass_name(&p, a.center_top(), &k.name, a.width());
            let tracks = Rect::from_min_max(egui::pos2(a.left(), strip.top() - 8.0 - TRACK_H), egui::pos2(a.right(), strip.top() - 8.0));
            let body = Rect::from_min_max(a.min + vec2(0.0, 34.0), egui::pos2(a.right(), tracks.top() - 6.0));
            match k.layout {
                Layout::MiniLab => minilab(ui, k, body, &mut ask),
                _ => wheels(ui, k, body, &mut ask),
            }
            track_row(ui, k, tracks, &mut ask);
            little_strip(ui, k, strip);
            if k.button.is_some_and(|(_, t)| t.elapsed() < FRESH) || k.at.is_some_and(|t| t.elapsed() < FRESH) {
                ui.ctx().request_repaint_after(Duration::from_millis(150));
            }
        }
        return ask;
    }
    let mut lock = NOW.lock().unwrap();
    let Some(k) = lock.as_mut() else { return ask };
    if left.width() >= ROOM {
        let a = left.shrink2(vec2(10.0, 10.0));
        let p = ui.painter().clone();
        brass_name(&p, a.center_top(), &k.name, a.width());
        let tracks = Rect::from_min_max(egui::pos2(a.left(), a.bottom() - TRACK_H), a.max);
        let a = Rect::from_min_max(a.min + vec2(0.0, 34.0), egui::pos2(a.right(), tracks.top() - 6.0));
        match k.layout {
            Layout::MiniLab => minilab(ui, k, a, &mut ask),
            _ => wheels(ui, k, a, &mut ask),
        }
        track_row(ui, k, tracks, &mut ask);
    }
    if right.width() >= ROOM {
        little_screen(ui, k, right);
    }
    // a button's light goes out by itself
    if k.button.is_some_and(|(_, t)| t.elapsed() < FRESH) || k.at.is_some_and(|t| t.elapsed() < FRESH) {
        ui.ctx().request_repaint_after(Duration::from_millis(150));
    }
    ask
}

fn minilab(ui: &mut egui::Ui, k: &mut Controls, a: Rect, ask: &mut Vec<Ask>) {
    let (knobs, faders) = k.knobs();
    let r = (a.width() / 4.0 / 2.5).min((a.height() - 70.0) / 8.0).clamp(7.0, 34.0);
    for (i, &cc) in knobs.iter().enumerate() {
        let c = egui::pos2(a.left() + a.width() * (0.5 + (i % 4) as f32) / 4.0, a.top() + r + (i / 4) as f32 * (r * 2.0 + 28.0));
        if let Some(v) = dial(ui, c, r, &(i + 1).to_string(), k.value(cc), cc) {
            set(k, cc, v, ask);
        }
    }
    let top = a.top() + 2.0 * (r * 2.0 + 28.0) + 6.0;
    let h = (a.bottom() - top - 22.0).min(170.0);
    if h < 24.0 {
        return;   // (no room for the faders in a small window: the knobs only)
    }
    for (i, &cc) in faders.iter().enumerate() {
        let x = a.left() + a.width() * (0.5 + i as f32) / 4.0;
        let at = Rect::from_center_size(egui::pos2(x, top + h / 2.0), vec2((a.width() / 4.0 - 10.0).min(40.0), h));
        if let (Some(v), _) = slider(ui, at, &(i + 1).to_string(), k.value(cc), false, cc) {
            set(k, cc, v, ask);
        }
    }
}

/// A controller moved here with the mouse: shown, and sent.
fn set(k: &mut Controls, cc: u8, v: f32, ask: &mut Vec<Ask>) {
    let v = (v * 127.0).round() as u8;
    if k.cc.get(&cc) != Some(&v) {
        k.controller(cc, v);
        ask.push(Ask::Send([0xB0, cc, v]));
    }
}

/// The left end of a Keystation: the volume slider, the two wheels, and its transport buttons under them.
fn wheels(ui: &mut egui::Ui, k: &mut Controls, a: Rect, ask: &mut Vec<Ask>) {
    // the transport buttons only when there's room for them under the sliders (sliders 40 high at least)
    let buttons = k.layout == Layout::Keystation && a.height() >= 40.0 + 34.0 + 40.0;
    let h = (a.height() - if buttons { 34.0 + 40.0 + 8.0 } else { 34.0 }).clamp(30.0, 260.0);
    let at = |i: usize| Rect::from_center_size(egui::pos2(a.left() + a.width() * (0.5 + i as f32) / 3.0, a.top() + h / 2.0), vec2((a.width() / 3.0 - 12.0).min(44.0), h));
    if let (Some(v), _) = slider(ui, at(0), tr("Volume"), k.value(7), false, 7) {
        set(k, 7, v, ask);
    }
    let (v, gone) = slider(ui, at(1), tr("Pitch"), Some((k.bend + 1.0) / 2.0), true, 200);
    if let Some(v) = if gone { Some(0.5) } else { v } { // (let go, it springs back)
        let w = (v * 16383.0).round() as u16;
        let m = [0xE0, (w & 127) as u8, (w >> 7) as u8];
        k.feed(&m, false);
        ask.push(Ask::Send(m));
    }
    if let (Some(v), _) = slider(ui, at(2), tr("Mod"), k.value(1), true, 1) {
        set(k, 1, v, ask);
    }
    if !buttons {
        return;
    }
    let top = a.top() + h + 34.0;
    let lit = k.button.filter(|(_, t)| t.elapsed() < FRESH).map(|(n, _)| n);
    let w = (a.width() - 12.0) / 3.0;
    for (i, name) in ["Stop", "Play", "Rec"].into_iter().enumerate() {
        let r = Rect::from_min_size(egui::pos2(a.left() + i as f32 * (w + 6.0), top), vec2(w, (a.bottom() - top).clamp(24.0, 46.0)));
        let b = egui::Button::new(egui::RichText::new(tr(name)).size(15.0).color(if lit == Some(name) { Color32::BLACK } else { Color32::WHITE }))
            .wrap_mode(egui::TextWrapMode::Extend)
            .fill(if lit == Some(name) { YELLOW } else { Color32::from_gray(55) });
        let r = r.expand(1.0);
        if ui.scope(|ui| { ui.spacing_mut().button_padding.x = 2.0; ui.put(r, b) }).inner.clicked() {
            k.press(name);
            ask.push(match name { "Stop" => Ask::Stop, "Play" => Ask::Play, _ => Ask::Record });
        }
    }
}

/// The keyboard's name over its panel, in a brass frame (as on the bar).
fn brass_name(p: &egui::Painter, top: Pos2, name: &str, room: f32) {
    let brass = Color32::from_rgb(201, 160, 72);
    let mut size = 16.0;
    let mut g = p.layout_no_wrap(name.to_string(), FontId::proportional(size), Color32::WHITE);
    if g.size().x > room - 24.0 {
        size *= (room - 24.0) / g.size().x;
        g = p.layout_no_wrap(name.to_string(), FontId::proportional(size), Color32::WHITE);
    }
    let r = Rect::from_center_size(egui::pos2(top.x, top.y + 13.0), g.size() + vec2(16.0, 6.0));
    p.rect_filled(r, 6.0, Color32::from_rgb(34, 28, 16));
    p.rect_stroke(r, 6.0, Stroke::new(1.5_f32, brass), egui::StrokeKind::Inside);
    p.text(r.center(), Align2::CENTER_CENTER, name, FontId::proportional(size), Color32::from_rgb(236, 206, 140));
}

/// The little screen, small: under a panel while both keyboards are shown.
fn little_strip(ui: &egui::Ui, k: &Controls, r: Rect) {
    let p = ui.painter();
    let fresh = k.at.is_some_and(|t| t.elapsed() < FRESH);
    p.rect_filled(r, 10.0, Color32::from_gray(12));
    p.rect_stroke(r, 10.0, Stroke::new(3.0_f32, if fresh { YELLOW } else { Color32::from_gray(90) }), egui::StrokeKind::Inside);
    let fit = |s: &str, size: f32| {
        let g = p.layout_no_wrap(s.to_string(), FontId::proportional(size), Color32::WHITE);
        size * ((r.width() - 16.0) / g.size().x).min(1.0)
    };
    if k.at.is_none() {
        p.text(r.center(), Align2::CENTER_CENTER, tr("Ready"), FontId::proportional(fit(tr("Ready"), 26.0)), YELLOW);
    } else {
        let line = if k.value.is_empty() { k.head.clone() } else { format!("{}  {}", k.head, k.value) };
        p.text(r.center(), Align2::CENTER_CENTER, &line, FontId::proportional(fit(&line, 30.0)), YELLOW);
    }
}

/// What the keyboard's little screen says, big: the control touched last, and its value.
fn little_screen(ui: &egui::Ui, k: &Controls, right: Rect) {
    let w = (right.width() - 20.0).min(300.0);
    let r = Rect::from_center_size(right.center(), vec2(w, (w * 0.95).min(right.height() - 10.0)));
    let p = ui.painter();
    let fresh = k.at.is_some_and(|t| t.elapsed() < FRESH);
    p.rect_filled(r, 12.0, Color32::from_gray(12));
    p.rect_stroke(r, 12.0, Stroke::new(3.0_f32, if fresh { YELLOW } else { Color32::from_gray(90) }), egui::StrokeKind::Inside);
    // as big as fits
    let text = |at: Pos2, s: &str, size: f32, c: Color32| {
        let g = p.layout_no_wrap(s.to_string(), FontId::proportional(size), c);
        let size = size * ((w - 20.0) / g.size().x).min(1.0);
        p.text(at, Align2::CENTER_CENTER, s, FontId::proportional(size), c);
    };
    let c = r.center();
    // at the top: whose screen it is ("Arturia" on a MiniLab, "Keystation" on a Keystation), as on the keyboard
    let top = k.mode.map(String::from).or_else(|| (k.layout == Layout::Keystation).then(|| "Keystation".to_string()));
    if let Some(m) = top {
        // whose screen it is, in a brass frame (as the keyboard's name over its panel)
        let brass = Color32::from_rgb(201, 160, 72);
        let at = c - vec2(0.0, r.height() * 0.34);
        let mut size = w * 0.15;
        let mut g = p.layout_no_wrap(m.clone(), FontId::proportional(size), Color32::WHITE);
        if g.size().x > w - 40.0 {
            size *= (w - 40.0) / g.size().x;
            g = p.layout_no_wrap(m.clone(), FontId::proportional(size), Color32::WHITE);
        }
        let b = Rect::from_center_size(at, g.size() + vec2(22.0, 6.0));
        p.rect_filled(b, 8.0, Color32::from_rgb(34, 28, 16));
        p.rect_stroke(b, 8.0, Stroke::new(2.0_f32, brass), egui::StrokeKind::Inside);
        p.text(at, Align2::CENTER_CENTER, &m, FontId::proportional(size), Color32::from_rgb(236, 206, 140));
    }
    if k.at.is_none() {
        text(c, &k.name, w * 0.15, Color32::WHITE);
        text(c + vec2(0.0, r.height() * 0.25), tr("Ready"), w * 0.13, YELLOW);
    } else if k.value.is_empty() {
        text(c, &k.head, w * 0.26, YELLOW);
    } else {
        text(c - vec2(0.0, r.height() * 0.08), &k.head, w * 0.18, YELLOW);
        text(c + vec2(0.0, r.height() * 0.23), &k.value, w * 0.36, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ports() -> Vec<String> {
        ["IAC Driver Bus 1", "AIR 192 6", "Minilab3 MIDI", "Minilab3 DIN THRU", "Minilab3 MCU/HUI", "Minilab3 ALV", "Keystation 49 MK3 (USB MIDI)", "Keystation 49 MK3 (Transport)"].map(String::from).to_vec()
    }

    #[test]
    fn a_minilab_is_taken_by_itself_unless_another_was_picked() {
        let ks = "Keystation 49 MK3 (USB MIDI)";
        assert_eq!(wanted(ks, false, &ports()).as_deref(), Some("Minilab3 MIDI"));
        assert_eq!(wanted(ks, true, &ports()).as_deref(), Some(ks));
        assert_eq!(wanted("-", true, &ports()), None);
        let without: Vec<String> = ports().into_iter().filter(|n| !n.contains("Minilab3")).collect();
        assert_eq!(wanted(ks, false, &without).as_deref(), Some(ks)); // unplugged: back to the one chosen
        assert_eq!(transport_of(ks, &ports()).as_deref(), Some("Keystation 49 MK3 (Transport)"));
        assert_eq!(transport_of("Minilab3 MIDI", &ports()), None);
    }

    #[test]
    fn the_minilabs_little_screen() {
        let mut k = Controls::new("Minilab3 MIDI");
        assert_eq!(k.mode, Some("Arturia")); // there from the start
        assert!(k.feed(&[0xB0, 74, 100], false));
        assert_eq!((k.head.as_str(), k.value.as_str(), k.mode), ("Knob 1", "100", Some("Arturia")));
        k.feed(&[0xF0, 0x00, 0x20, 0x6B, 0x7F, 0x42, 0x02, 0x00, 0x40, 0x62, 0x02, 0xF7], false);
        assert_eq!((k.head.as_str(), k.value.as_str()), ("Program", "DAW"));
        k.feed(&[0xB0, 31, 5], false);
        assert_eq!((k.head.as_str(), k.value.as_str()), ("Slider 4", "5"));
        k.feed(&[0x99, 45, 90], false);
        assert_eq!((k.head.as_str(), k.value.as_str()), ("Pad 2 B", "90"));
        k.feed(&[0x90, 60, 80], false);
        assert_eq!((k.head.as_str(), k.value.as_str()), ("C4", "80"));
    }

    /// The tests that press buttons take turns: they share the list take_pressed() empties.
    static PRESS_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_keystations_buttons_work_the_fm1() {
        let _turn = PRESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());   // (the pressed list is shared: one test at a time)
        let mut k = Controls::new("Keystation 49 MK3 (USB MIDI)");
        take_pressed();
        for n in [94, 96, 98, 100, 0x10] {
            k.feed(&[0x90, n, 127], true);
            k.feed(&[0x90, n, 0], true);       // (let go: nothing more)
        }
        let got: Vec<String> = take_pressed().iter().map(|a| format!("{:?}", a)).collect();
        assert_eq!(got, ["Play", "Turn(0, -1)", "Turn(6, -1)", "Tap(3)"]);
    }

    #[test]
    fn the_keystations_left_end() {
        let _turn = PRESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut k = Controls::new("Keystation 49 MK3 (USB MIDI)");
        assert_eq!(k.name, "Keystation 49 MK3");
        k.feed(&[0xBC, 7, 127], false);
        assert_eq!((k.head.as_str(), k.value(7)), ("Volume", Some(1.0)));
        k.feed(&[0xE0, 0, 64], false);
        assert_eq!((k.bend, k.value.as_str()), (0.0, "+0"));
        assert!(k.feed(&[0x90, 94, 127], true));
        assert_eq!(k.button.unwrap().0, "Play");
        assert!(!k.feed(&[0xF8], false)); // clock: nothing to show
    }

    #[test]
    fn a_keyboards_sliders_are_remembered() {
        let ks = "Keystation 49 MK3 (USB MIDI)";
        feed_port(ks, &[0xB0, 7, 100], false);      // moved while another keyboard's panel is shown
        feed_port(ks, &[0xB0, 1, 20], false);
        show(ks);
        assert_eq!(NOW.lock().unwrap().as_ref().unwrap().value(7), Some(100.0 / 127.0));
        let saved = remembered();
        assert_eq!(saved[ks]["7"], 100);
        SAVED.lock().unwrap().clear();
        remember(&saved);                             // the next start
        assert_eq!(Controls::new(ks).value(1), Some(20.0 / 127.0));
    }
}

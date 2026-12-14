//! A pretend FM-1 with Volume Clamping (volclamp.rs), for trying the app's control and red light without an FM-1:
//! a virtual MIDI port "VCSIM Clamp" that answers the Big Screen hellos with a plain screen (dark blue, a red bar
//! while clamping is on), Key Lights with PLAY glowing while clamped, and the firmware's F0 7D 'F' 'S' 0F as
//! fm1bs_panel.c does. It starts clamped at 33 % (as the user's FM-1); after SIM_COMBO_AT seconds (if set) it changes
//! to 45 % by itself, as the ENV + LFO combination on a real FM-1 would.
//!   cargo run --release --example clampsim, then the app with FM1_ONLY_PORT="VCSIM Clamp" (that port alone)
// (virtual MIDI ports: Mac and Linux only; on Windows it says so)
#[cfg(unix)]
mod sim {
use midir::os::unix::{VirtualInput, VirtualOutput};
use midir::{MidiInput, MidiOutput};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NAME: &str = "VCSIM Clamp";   // (no "FM-1" in it: an installed FM-1 Big Screen leaves it alone)

struct Sim {
    clamp: u8, // 0 OFF, 10..99
    hello_at: Option<Instant>,
    full: bool,
    answer: bool,
}

fn of_app(v: u8) -> u8 {
    let v = v & 127;
    if v == 0 || v >= 100 { 0 } else { v.max(10) }
}

pub fn main() {
    let sim = Arc::new(Mutex::new(Sim { clamp: 33, hello_at: None, full: true, answer: false }));
    let out = MidiOutput::new(NAME).unwrap().create_virtual(NAME).unwrap();
    let out = Arc::new(Mutex::new(out));
    let s2 = sim.clone();
    let mut input = MidiInput::new(NAME).unwrap();
    input.ignore(midir::Ignore::None);
    let _in = input.create_virtual(NAME, move |_, m, _| {
        if m.len() < 6 || m[..4] != [0xF0, 0x7D, b'F', b'S'] {
            return;
        }
        let mut s = s2.lock().unwrap();
        match (m[4], m.len()) {
            (0 | 1, 6) => {
                if s.hello_at.is_none() || m[4] == 1 { s.full = true; }
                s.hello_at = Some(Instant::now());
            }
            (0x0F, 6) => { println!("asked 0F"); s.answer = true; }
            (0x0F, 7) => {
                let before = s.clamp;
                s.clamp = of_app(m[5]);
                println!("set 0F {:02x} -> clamp {} (was {})", m[5], s.clamp, before);
                s.answer = true;
                s.full = true;
            }
            _ => {}
        }
    }, ()).unwrap();
    println!("ready {NAME}");
    let t0 = Instant::now();
    let combo_at = std::env::var("SIM_COMBO_AT").ok().and_then(|v| v.parse::<u64>().ok());
    let (mut said, mut lights_at, mut combo_done) = (255u8, Instant::now() - Duration::from_secs(5), false);
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let mut s = sim.lock().unwrap();
        if let (Some(at), false) = (combo_at, combo_done) {
            if t0.elapsed() > Duration::from_secs(at) {
                combo_done = true;
                s.clamp = 45;
                s.full = true;
                println!("ENV + LFO + MASTER on the FM-1: clamp 45");
            }
        }
        let listening = s.hello_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let mut o = out.lock().unwrap();
        if s.answer || (listening && s.clamp != said) {
            let _ = o.send(&[0xF0, 0x7D, b'F', b'S', 0x0F, s.clamp, 0xF7]);
            println!("said 0F {}", s.clamp);
            s.answer = false;
            said = s.clamp;
            lights_at = Instant::now() - Duration::from_secs(5);
        }
        if !listening {
            continue;
        }
        if s.full {
            s.full = false;
            for y in 0..240u16 {
                // dark blue; a red band (rows 100..140) while clamped, so the screenshot shows the state
                let c: u32 = if s.clamp > 0 && (100..140).contains(&y) { 0xF800 } else { 0x0010 };
                let mut m = vec![0xF0, 0x7D, b'F', b'S', 1, (y & 127) as u8, (y >> 7) as u8, 0, 0];
                for _ in 0..2 {
                    m.extend_from_slice(&[120, (c & 127) as u8, (c >> 7 & 127) as u8, (c >> 14 & 3) as u8]);
                }
                m.push(0xF7);
                let _ = o.send(&m);
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        if lights_at.elapsed() > Duration::from_secs(1) {
            // Key Lights with glows: HOME (8) lit; PLAY (12) glowing while clamped (as SLOOP's red PLAY)
            let glow_b: u16 = if s.clamp > 0 { 1 << 12 } else { 0 };
            let b: u16 = 1 << 8;
            let _ = o.send(&[0xF0, 0x7D, b'F', b'S', 5, 0, 0, 0, 0, (b & 127) as u8, (b >> 7) as u8,
                0, 0, 0, 0, (glow_b & 127) as u8, (glow_b >> 7) as u8, 0xF7]);
            lights_at = Instant::now();
        }
    }
}
}

#[cfg(unix)]
fn main() {
    sim::main()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("clampsim needs virtual MIDI ports: Mac or Linux");
}

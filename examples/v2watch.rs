// Watches the v2 panel for arg 1 seconds: says a v2 hello with a panel each second, prints INFO caps, 08 knob
// names, 09 real turns and 0A MASTER as they come.
use std::time::{Duration, Instant};
fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let mut i = midir::MidiInput::new("v2w").unwrap();
    i.ignore(midir::Ignore::None);
    let o = midir::MidiOutput::new("v2w").unwrap();
    let pick = |s: String| s.contains("Felucca") || s.contains("FM-1");
    let ip = i.ports().into_iter().find(|p| pick(i.port_name(p).unwrap())).unwrap();
    let op = o.ports().into_iter().find(|p| pick(o.port_name(p).unwrap())).unwrap();
    let t0 = Instant::now();
    let _c = i.connect(&ip, "x", move |_, m, _| {
        if m.len() < 6 || m[..4] != [0xf0, 0x7d, b'B', b'S'] { return; }
        let t = t0.elapsed().as_secs_f32();
        match m[4] {
            1 => println!("{t:5.1} INFO caps {}", m.get(11).copied().unwrap_or(0)),
            8 => { let n = m[6] as usize; let a = String::from_utf8_lossy(&m[7..7 + n]); let b = String::from_utf8_lossy(&m[8 + n..m.len() - 1]);
                   println!("{t:5.1} NAME knob {} = {a} {b}", m[5]); }
            9 => { let n = m[6] as i32; println!("{t:5.1} TURN knob {} by {}", m[5], if n >= 64 { n - 128 } else { n }); }
            10 => println!("{t:5.1} MASTER {}", m[5] as u32 | (m[6] as u32) << 7),
            _ => {}
        }
    }, ()).unwrap();
    let mut out = o.connect(&op, "y").unwrap();
    let mut said = 0;
    while t0.elapsed() < Duration::from_secs(secs) {
        let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 0, 2, if said == 0 { 3 } else { 2 }, 0xf7]);
        said += 1;
        std::thread::sleep(Duration::from_millis(1000));
    }
}

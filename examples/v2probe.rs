// Big Screen v2 panel probe: says a v2 hello with a panel (flags 3) to the FM-1 for 5 s, prints INFO's caps and
// counts RECT / SYNC / lights, writes every v2 RECT to /tmp-style file (arg 1) for a picture, then presses and lets go
// of the key in arg 2 (an id, 14 = F3) as 'B' 'S' 07 and prints the lights that come back.
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args.get(1).cloned().unwrap_or("v2.bin".into());
    let key: Option<u8> = args.get(2).and_then(|s| s.parse().ok());
    let mut i = midir::MidiInput::new("v2p").unwrap();
    i.ignore(midir::Ignore::None);
    let o = midir::MidiOutput::new("v2p").unwrap();
    let pick = |n: String| n.contains("Felucca") || n.contains("FM-1");
    let ip = i.ports().into_iter().find(|p| pick(i.port_name(p).unwrap())).expect("no FM-1 in");
    let op = o.ports().into_iter().find(|p| pick(o.port_name(p).unwrap())).expect("no FM-1 out");
    let got: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let g = got.clone();
    let _c = i.connect(&ip, "x", move |_, m, _| {
        if m.len() > 4 && m[0] == 0xf0 && m[1] == 0x7d && m[3] == b'S' { g.lock().unwrap().push(m.to_vec()); }
    }, ()).unwrap();
    let mut out = o.connect(&op, "y").unwrap();
    let t0 = Instant::now();
    let mut said = 0;
    while t0.elapsed() < Duration::from_secs(5) {
        let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 0, 2, if said == 0 { 3 } else { 2 }, 0xf7]);
        said += 1;
        std::thread::sleep(Duration::from_millis(1000));
    }
    let report = |tag: &str, ms: &[Vec<u8>]| {
        let c = |a: u8, b: u8| ms.iter().filter(|m| m[2] == a && m[4] == b).count();
        let info: Vec<&Vec<u8>> = ms.iter().filter(|m| m[2] == b'B' && m[4] == 1).collect();
        println!("{tag}: INFO {} (last {:02x?}), RECT {}, SYNC {}, lights B {} / F {}, v1 rows {}, name {}", info.len(),
            info.last().map(|m| m.to_vec()), c(b'B', 2), c(b'B', 3), c(b'B', 5), c(b'F', 5), c(b'F', 1), c(b'F', 2));
        if let Some(l) = ms.iter().rev().find(|m| m[4] == 5) { println!("  last lights: {:02x?}", l); }
    };
    let ms = got.lock().unwrap().clone();
    report("hello", &ms);
    let mut f = std::fs::File::create(&out_path).unwrap();
    for m in ms.iter().filter(|m| m[2] == b'B' && m[4] == 2) {
        f.write_all(&(m.len() as u32).to_le_bytes()).unwrap();
        f.write_all(m).unwrap();
    }
    if let Some(k) = key {
        got.lock().unwrap().clear();
        let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 0, 2, 2, 0xf7]);
        let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 7, k, 1, 0xf7]);
        std::thread::sleep(Duration::from_millis(400));
        let held = got.lock().unwrap().clone();
        report("key held", &held);
        got.lock().unwrap().clear();
        let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 7, k, 0, 0xf7]);
        std::thread::sleep(Duration::from_millis(400));
        let up = got.lock().unwrap().clone();
        report("let go", &up);
    }
}

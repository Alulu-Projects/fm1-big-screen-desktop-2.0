// v2 panel knob test: hello with a panel, then turns encoder e (arg 2) by n clicks (arg 3) as 'B' 'S' 04 e n,
// and writes the RECTs that follow to arg 1; prints the lights messages seen (both forms).
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, e, n): (String, u8, i32) = (a[1].clone(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut i = midir::MidiInput::new("v2t").unwrap();
    i.ignore(midir::Ignore::None);
    let o = midir::MidiOutput::new("v2t").unwrap();
    let pick = |s: String| s.contains("Felucca") || s.contains("FM-1");
    let ip = i.ports().into_iter().find(|p| pick(i.port_name(p).unwrap())).unwrap();
    let op = o.ports().into_iter().find(|p| pick(o.port_name(p).unwrap())).unwrap();
    let got: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let g = got.clone();
    let _c = i.connect(&ip, "x", move |_, m, _| { if m.len() > 4 && m[0] == 0xf0 && m[1] == 0x7d && m[3] == b'S' { g.lock().unwrap().push(m.to_vec()); } }, ()).unwrap();
    let mut out = o.connect(&op, "y").unwrap();
    let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 0, 2, 3, 0xf7]);
    std::thread::sleep(Duration::from_millis(1500));
    let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 0, 2, 2, 0xf7]);
    let _ = out.send(&[0xf0, 0x7d, b'B', b'S', 4, e, (n & 127) as u8, 0xf7]);
    std::thread::sleep(Duration::from_millis(1500));
    let ms = got.lock().unwrap().clone();
    let c = |x: u8, y: u8| ms.iter().filter(|m| m[2] == x && m[4] == y).count();
    println!("INFO {}, RECT {}, SYNC {}, lights B {} F {}", c(b'B', 1), c(b'B', 2), c(b'B', 3), c(b'B', 5), c(b'F', 5));
    let mut f = std::fs::File::create(&path).unwrap();
    for m in ms.iter().filter(|m| m[2] == b'B' && m[4] == 2) { f.write_all(&(m.len() as u32).to_le_bytes()).unwrap(); f.write_all(m).unwrap(); }
}

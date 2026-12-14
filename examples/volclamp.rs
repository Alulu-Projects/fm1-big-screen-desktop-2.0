//! Volume Clamping from the command line (volclamp.rs; SLOOP Big Screen firmware with FS 0F), for testing the
//! firmware without the app:
//!   cargo run --release --example volclamp            asks, prints the answer
//!   cargo run --release --example volclamp -- 33      sets 33 % (then prints the answer)
//!   cargo run --release --example volclamp -- off     sets OFF
//! The port: the first whose name has "fm1", "fm-1", "felucca" or "sloop" (FM1_PORT=name to pick another).
use midir::{Ignore, MidiInput, MidiOutput};
use std::sync::mpsc;
use std::time::Duration;

fn main() {
    let arg = std::env::args().nth(1);
    let want = std::env::var("FM1_PORT").ok();
    let pick = |n: &str| match &want {
        Some(w) => n == w,
        None => ["fm1", "fm-1", "felucca", "sloop"].iter().any(|h| n.to_lowercase().contains(h)) && !n.to_lowercase().contains("bridge"),
    };
    let mut input = MidiInput::new("volclamp").unwrap();
    input.ignore(Ignore::None);
    let output = MidiOutput::new("volclamp").unwrap();
    let ip = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| pick(&n))).expect("no FM-1 port");
    let name = input.port_name(&ip).unwrap();
    let op = output.ports().into_iter().find(|p| output.port_name(p).is_ok_and(|n| n == name)).expect("no FM-1 out port");
    let (tx, rx) = mpsc::channel();
    let _in = input.connect(&ip, "in", move |_, m, _| {
        if m.len() == 7 && m[..5] == [0xF0, 0x7D, b'F', b'S', 0x0F] {
            let _ = tx.send(m[5]);
        }
    }, ()).unwrap();
    let mut out = output.connect(&op, "out").unwrap();
    let msg: Vec<u8> = match arg.as_deref() {
        None => vec![0xF0, 0x7D, b'F', b'S', 0x0F, 0xF7],
        Some("off" | "OFF" | "0") => vec![0xF0, 0x7D, b'F', b'S', 0x0F, 0, 0xF7],
        Some(v) => vec![0xF0, 0x7D, b'F', b'S', 0x0F, v.parse::<u8>().expect("a percentage").min(127), 0xF7],
    };
    println!("{name}: sent {}", msg.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
    out.send(&msg).unwrap();
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(0) => println!("FM-1: Volume clamping OFF"),
        Ok(p) => println!("FM-1: Volume clamping on, {p}%"),
        Err(_) => println!("no answer: this firmware has no Volume Clamping (FS 0F)"),
    }
}

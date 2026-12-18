//! Every MIDI input, for the spyglass only: notes from any keyboard, pad, DAW or app plugged in show, not just the one
//! picked in Keys (which also plays the FM-1). Nothing heard here is passed on. Plugged and unplugged ones are found
//! every few seconds.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection};

use crate::keys::{Parser, Played};
use crate::APP_NAME;

pub struct Listen {
    open: Vec<(String, MidiInputConnection<()>)>,
    checked: Option<Instant>,
}

impl Default for Listen {
    fn default() -> Listen {
        Listen { open: Vec::new(), checked: None }
    }
}

impl Listen {
    /// Opens the inputs not yet open (all but the FM-1, `skip` (the Keys one: it feeds the spyglass already) and this
    /// app's own ports), and drops the gone ones; at most every 3 s.
    pub fn refresh(&mut self, skip: &[String], played: &Arc<Mutex<Played>>, ctx: &eframe::egui::Context) {
        if self.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.checked = Some(Instant::now());
        let want: Vec<String> = crate::keys::sources().into_iter().filter(|n| !skip.contains(n) && !n.contains(APP_NAME)).collect();
        self.open.retain(|(n, _)| want.contains(n));
        for name in want {
            if self.open.iter().any(|(n, _)| *n == name) {
                continue;
            }
            let Ok(mut input) = MidiInput::new(APP_NAME) else { continue };
            input.ignore(Ignore::All);
            let Some(port) = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| n == name)) else { continue };
            let (played, ctx) = (played.clone(), ctx.clone());
            let mut parser = Parser::default();
            if let Ok(c) = input.connect(&port, "FM-1 Big Screen spyglass", move |_, bytes, _| {
                parser.feed(bytes, &mut played.lock().unwrap());
                ctx.request_repaint();
            }, ()) {
                self.open.push((name, c));
            }
        }
    }
}

//! BIG SCREEN BIRDS OF THE WORLD (pfkellogg/fm1-birds): what FM-1 Big Screen does for it.
//!
//! REAL: the firmware's SEL asks for a bird's real recording, F0 7D 'F' 'S' 08 n F7 (n 1..27 its rank, 28 YOUR BIRD,
//! 0 quiet), and this plays it on this computer's sound: the very stretch of song the firmware's whistles were traced
//! from, so you hear the difference. The recordings are files in the settings' birds/ folder (NN.ogg, or YOUR BIRD's
//! 28.wav).
//!
//! YOUR BIRD: Upload bird song… traces a recording the same way as the firmware's tools/trace.py (every 5 ms the
//! strongest whistle, 700 Hz - 11 kHz, and how loud; notes followed, clicks dropped; the clearest 6 s) and sends it,
//! F0 7D 'F' 'S' 09: 0 BEGIN n h2 h3 name / 1 DATA at frames / 2 END sum. The FM-1 keeps it and answers 09 03 status.
use cpal::traits::{DeviceTrait, StreamTrait};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};

pub const MAX_FRAMES: usize = 1200; // 6 s: the firmware's USER_MAX
const SR: u32 = 44100;
const HOP: usize = 220; // 5 ms
const N: usize = 1024;

/// The birds' folder (the settings' birds/).
pub fn dir() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join(crate::SETTINGS_DIR).join("birds"))
}

/// The firmware asking for a real recording: Some(0..=28).
pub fn real(m: &[u8]) -> Option<u8> {
    (m.len() == 7 && m[..5] == [0xF0, 0x7D, b'F', b'S', 8] && m[6] == 0xF7 && m[5] <= 28).then(|| m[5])
}

/// The FM-1's answer to an upload: Some(status), 0 saved.
pub fn reply(m: &[u8]) -> Option<u8> {
    (m.len() == 8 && m[..6] == [0xF0, 0x7D, b'F', b'S', 9, 3] && m[7] == 0xF7).then(|| m[6])
}

/// What the upload is doing, for the window.
pub fn status() -> &'static Mutex<String> {
    static S: OnceLock<Mutex<String>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(String::new()))
}

// ------------------------------------------------------------------ the player
fn player() -> &'static Mutex<Sender<u8>> {
    static P: OnceLock<Mutex<Sender<u8>>> = OnceLock::new();
    P.get_or_init(|| {
        let (tx, rx) = channel::<u8>();
        std::thread::spawn(move || {
            let mut playing: Option<cpal::Stream> = None;   // (a stream lives on the thread that made it)
            while let Ok(n) = rx.recv() {
                playing = None;
                if n > 0 {
                    if let Some((s, rate)) = load(n) {
                        playing = play(s, rate);
                    }
                }
            }
            drop(playing);
        });
        Mutex::new(tx)
    })
}

/// Plays bird n's real recording (0: quiet).
pub fn play_real(n: u8) {
    let _ = player().lock().unwrap().send(n);
}

fn load(n: u8) -> Option<(Vec<f32>, u32)> {
    let d = dir()?;
    let ogg = d.join(format!("{n:02}.ogg"));
    if let Ok(b) = std::fs::read(&ogg) {
        return decode_ogg(b);
    }
    read_wav(&d.join(format!("{n:02}.wav")))
}

fn decode_ogg(bytes: Vec<u8>) -> Option<(Vec<f32>, u32)> {
    let mut r = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(bytes)).ok()?;
    let (rate, ch) = (r.ident_hdr.audio_sample_rate, r.ident_hdr.audio_channels.max(1) as usize);
    let mut out = Vec::new();
    while let Ok(Some(p)) = r.read_dec_packet_itl() {
        out.extend(p.chunks(ch).map(|f| f.iter().map(|&v| v as f32).sum::<f32>() / (ch as f32 * 32768.0)));
    }
    (!out.is_empty()).then_some((out, rate))
}

/// A WAV file (16-bit, or 32-bit float) as mono samples and their rate.
pub fn read_wav(p: &std::path::Path) -> Option<(Vec<f32>, u32)> {
    let b = std::fs::read(p).ok()?;
    if b.len() < 44 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut ch, mut rate, mut bits, mut fmt) = (12usize, 1usize, 44100u32, 16u16, 1u16);
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            ch = u16::from_le_bytes([body[2], body[3]]).max(1) as usize;
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            let s: Vec<f32> = match (fmt, bits) {
                (1, 16) => body.chunks_exact(2 * ch).map(|f| f.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32).sum::<f32>() / (ch as f32 * 32768.0)).collect(),
                (3, 32) => body.chunks_exact(4 * ch).map(|f| f.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).sum::<f32>() / ch as f32).collect(),
                _ => return None,
            };
            return (!s.is_empty()).then_some((s, rate));
        }
        i += 8 + len + (len & 1);
    }
    None
}

fn play(samples: Vec<f32>, rate: u32) -> Option<cpal::Stream> {
    let out = crate::mellotron::output()?;
    let cfg = out.default_output_config().ok()?;
    let (orate, och) = (cfg.sample_rate().0 as f32, cfg.channels() as usize);
    let step = rate as f32 / orate;
    let peak = samples.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let gain = 0.85 / peak;
    let data = Arc::new(samples);
    let pos = Arc::new(Mutex::new(0.0f32));
    let fill = move |d: &mut [f32]| {
        let mut p = pos.lock().unwrap();
        for frame in d.chunks_mut(och.max(1)) {
            let i = *p as usize;
            let v = if i + 1 < data.len() { let f = *p - i as f32; data[i] + (data[i + 1] - data[i]) * f } else { 0.0 };
            *p += step;
            frame.iter_mut().for_each(|s| *s = v * gain);
        }
    };
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => out.build_output_stream(&cfg.config(), move |d: &mut [f32], _: &_| fill(d), |_| {}, None).ok()?,
        cpal::SampleFormat::I16 => {
            let mut buf = Vec::new();
            out.build_output_stream(&cfg.config(), move |d: &mut [i16], _: &_| {
                buf.resize(d.len(), 0.0);
                fill(&mut buf);
                for (o, v) in d.iter_mut().zip(&buf) { *o = (v.clamp(-1.0, 1.0) * 32767.0) as i16; }
            }, |_| {}, None).ok()?
        }
        _ => return None,
    };
    stream.play().ok()?;
    Some(stream)
}

// ------------------------------------------------------------------ the tracer
/// A traced song: the pitch (MIDI x 256, 0 silent) and loudness (0..255) every 5 ms, its harmonics (0..255), and
/// where in the recording it starts (samples).
pub struct Song {
    pub p: Vec<u16>,
    pub a: Vec<u8>,
    pub h2: u8,
    pub h3: u8,
    pub start: usize,
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 { j ^= bit; bit >>= 1; }
        j |= bit;
        if i < j { re.swap(i, j); im.swap(i, j); }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((ang * k as f32).cos(), (ang * k as f32).sin());
                let (a, b) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr; im[b] = im[a] - ti;
                re[a] += tr; im[a] += ti;
            }
        }
        len <<= 1;
    }
}

fn resample(x: &[f32], from: u32) -> Vec<f32> {
    if from == SR { return x.to_vec(); }
    let step = from as f64 / SR as f64;
    let n = (x.len() as f64 / step) as usize;
    (0..n).map(|i| { let p = i as f64 * step; let j = p as usize; let f = (p - j as f64) as f32;
        x[j] + (x.get(j + 1).copied().unwrap_or(x[j]) - x[j]) * f }).collect()
}

/// Traces a recording (mono samples at their rate) into the firmware's song.
pub fn trace(x: &[f32], rate: u32) -> Option<Song> {
    let mut x = resample(x, rate);
    let mut m = 0.0f32;                                     // a gentle high-pass: rumble, wind
    for v in x.iter_mut() { m += (*v - m) / 64.0; *v -= m; }
    if x.len() < N * 4 { return None; }
    let hz = SR as f32 / N as f32;
    let (k0, k1) = ((700.0 / hz) as usize, (11000.0 / hz) as usize);
    let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos()).collect();
    let frames = (x.len() - N) / HOP;
    let mut mags: Vec<Vec<f32>> = Vec::with_capacity(frames);
    for t in 0..frames {
        let (mut re, mut im) = (vec![0.0f32; N], vec![0.0f32; N]);
        for i in 0..N { re[i] = x[t * HOP + i] * win[i]; }
        fft(&mut re, &mut im);
        mags.push((0..N / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect());
    }
    let floor: Vec<f32> = (k0..k1).map(|k| {               // each bin's noise floor: its median over the recording
        let mut c: Vec<f32> = mags.iter().map(|r| r[k]).collect();
        let mid = c.len() / 2;
        c.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        c[mid] + 1e-9
    }).collect();
    let (mut f1, mut a1) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    let (mut h2s, mut h3s) = (Vec::new(), Vec::new());
    let mut prev: Option<usize> = None;
    for t in 0..frames {
        let row: Vec<f32> = (k0..k1).map(|k| mags[t][k] / floor[k - k0]).collect();
        let mut k = (0..row.len()).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap_or(0);
        if row[k] < 6.0 || k == 0 || k + 1 >= row.len() { prev = None; continue; }
        if let Some(pk) = prev {                            // follow the note
            let (lo, hi) = (((pk as f32 / 1.26) as usize).max(1), ((pk as f32 * 1.26) as usize + 1).min(row.len() - 2));
            if lo < hi {
                let j = (lo..=hi).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap();
                if row[j] >= 6.0f32.max(0.25 * row[k]) { k = j; }
            }
        }
        prev = Some(k);
        let kk = k + k0;
        let (a, b, c) = (mags[t][kk - 1].max(1e-12).ln(), mags[t][kk].max(1e-12).ln(), mags[t][kk + 1].max(1e-12).ln());
        let d = (0.5 * (a - c) / (a - 2.0 * b + c + 1e-12)).clamp(-0.5, 0.5);
        let fb = kk as f32 + d;
        f1[t] = fb * hz;
        a1[t] = mags[t][kk];
        let (h2b, h3b) = ((2.0 * fb).round() as usize, (3.0 * fb).round() as usize);
        if h2b + 1 < N / 2 { h2s.push(mags[t][h2b - 1].max(mags[t][h2b]).max(mags[t][h2b + 1]) / a1[t]); }
        if h3b + 1 < N / 2 { h3s.push(mags[t][h3b - 1].max(mags[t][h3b]).max(mags[t][h3b + 1]) / a1[t]); }
    }
    // bridge 5-15 ms gaps; drop notes under 30 ms
    let mut t = 1;
    while t + 3 < frames {
        if a1[t] == 0.0 && a1[t - 1] > 0.0 {
            for g in 1..=3 {
                if a1[t + g] > 0.0 { for u in t..t + g { f1[u] = f1[t - 1]; a1[u] = a1[t - 1] * 0.7; } break; }
            }
        }
        t += 1;
    }
    let mut t = 0;
    while t < frames {
        if a1[t] > 0.0 {
            let mut e = t;
            while e < frames && a1[e] > 0.0 { e += 1; }
            if e - t < 6 { for u in t..e { a1[u] = 0.0; f1[u] = 0.0; } }
            t = e;
        } else { t += 1; }
    }
    // the clearest 6 s
    let n = MAX_FRAMES.min(frames);
    let w: Vec<f32> = a1.iter().map(|&a| if a > 0.0 { a.sqrt() } else { 0.0 }).collect();
    let mut sum: f32 = w[..n].iter().sum();
    let (mut best, mut s) = (sum, 0usize);
    for i in n..frames { sum += w[i] - w[i - n]; if sum > best { best = sum; s = i + 1 - n; } }
    while s > 0 && a1[s] > 0.0 { s -= 1; }
    let e = (s + n).min(frames);
    let peak = a1[s..e].iter().fold(0.0f32, |m, v| m.max(*v)).max(1e-9);
    if a1[s..e].iter().filter(|&&a| a > 0.0).count() < 40 { return None; }   // less than 0.2 s of song: nothing to trace
    let med = |v: &mut Vec<f32>| { if v.is_empty() { 0.0 } else { let m = v.len() / 2; v.select_nth_unstable_by(m, |a, b| a.total_cmp(b)); v[m] } };
    let p = f1[s..e].iter().map(|&f| if f > 0.0 { ((69.0 + 12.0 * (f / 440.0).log2()) * 256.0).round().clamp(1.0, 32767.0) as u16 } else { 0 }).collect();
    let a = a1[s..e].iter().map(|&v| (v / peak * 255.0).round().min(255.0) as u8).collect();
    Some(Song { p, a, h2: (med(&mut h2s).min(0.6) * 255.0) as u8, h3: (med(&mut h3s).min(0.4) * 255.0) as u8, start: s * HOP })
}

/// The frames that send a song to the FM-1 (BEGIN, DATA.., END).
pub fn frames(song: &Song, name: &str) -> Vec<Vec<u8>> {
    let n = song.p.len().min(MAX_FRAMES);
    let mut out = Vec::new();
    let mut b = vec![0xF0, 0x7D, b'F', b'S', 9, 0, (n & 127) as u8, (n >> 7) as u8, song.h2 >> 1, song.h3 >> 1];
    b.extend(name.bytes().filter(|c| (0x20..0x7f).contains(c)).take(23));
    b.push(0xF7);
    out.push(b);
    let mut sum = 0u32;
    for at in (0..n).step_by(40) {
        let mut b = vec![0xF0, 0x7D, b'F', b'S', 9, 1, (at & 127) as u8, (at >> 7) as u8];
        for i in at..(at + 40).min(n) {
            let (p, a) = (song.p[i] as u32, song.a[i] as u32);
            b.extend([(p & 127) as u8, ((p >> 7) & 127) as u8, ((p >> 14) & 3) as u8, (a & 127) as u8, ((a >> 7) & 1) as u8]);
            sum = (sum + p + a) & 0x3FFF;
        }
        b.push(0xF7);
        out.push(b);
    }
    out.push(vec![0xF0, 0x7D, b'F', b'S', 9, 2, (sum & 127) as u8, (sum >> 7) as u8, 0xF7]);
    out
}

/// Reads any recording: WAV directly; FLAC, MP3, AAC... through macOS's own afconvert (to a WAV first).
fn read_any(p: &std::path::Path) -> Option<(Vec<f32>, u32)> {
    if let Some(w) = read_wav(p) { return Some(w); }
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ogg")) {
        return decode_ogg(std::fs::read(p).ok()?);
    }
    let tmp = std::env::temp_dir().join("fm1-bird-upload.wav");
    let ok = std::process::Command::new("afconvert").args(["-f", "WAVE", "-d", "LEI16@44100", "-c", "1"]).arg(p).arg(&tmp).status().ok()?.success();
    if !ok { return None; }
    read_wav(&tmp)
}

fn write_wav(p: &std::path::Path, s: &[f32], rate: u32) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(44 + s.len() * 2);
    let n = (s.len() * 2) as u32;
    b.extend(b"RIFF"); b.extend((36 + n).to_le_bytes()); b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend(1u16.to_le_bytes());
    b.extend(rate.to_le_bytes()); b.extend((rate * 2).to_le_bytes()); b.extend(2u16.to_le_bytes()); b.extend(16u16.to_le_bytes());
    b.extend(b"data"); b.extend(n.to_le_bytes());
    for v in s { b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()); }
    std::fs::write(p, b)
}

/// Upload bird song…: choose a recording (macOS's own file panel), trace it, send it to the FM-1 (out), keep its
/// stretch as YOUR BIRD's real recording (birds/28.wav). On a thread: the window goes on, status() says how it goes.
pub fn upload(out: Arc<Mutex<midir::MidiOutputConnection>>) {
    std::thread::spawn(move || {
        let set = |s: &str| *status().lock().unwrap() = s.to_string();
        let pick = std::process::Command::new("osascript")
            .args(["-e", "POSIX path of (choose file with prompt \"Choose a bird song for the FM-1 (a recording: WAV, MP3, FLAC, M4A...)\" of type {\"public.audio\"})"])
            .output();
        let Ok(pick) = pick else { set(crate::i18n::tr("Couldn't open the file panel")); return };
        let path = String::from_utf8_lossy(&pick.stdout).trim().to_string();
        if path.is_empty() { set(""); return; }
        let p = std::path::PathBuf::from(&path);
        set(crate::i18n::tr("Tracing your bird song…"));
        let Some((x, rate)) = read_any(&p) else { set(crate::i18n::tr("Couldn't read that recording")); return };
        let Some(song) = trace(&x, rate) else { set(crate::i18n::tr("No bird song found in it (too quiet, or no whistles)")); return };
        let name: String = p.file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
        let name: String = name.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(23).collect();
        // its real recording: the same stretch, for SEL (REAL) on the FM-1
        if let Some(d) = dir() {
            let _ = std::fs::create_dir_all(&d);
            let x44 = resample(&x, rate);
            let a = song.start.min(x44.len());
            let b = (a + song.p.len() * HOP + N).min(x44.len());
            let _ = write_wav(&d.join("28.wav"), &x44[a..b], SR);
        }
        set(crate::i18n::tr("Sending it to the FM-1…"));
        for f in frames(&song, if name.is_empty() { "Your Bird" } else { &name }) {
            let _ = out.lock().unwrap().send(&f);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        set(&crate::i18n::trf("Sent: {} ({} s). The FM-1 saves it as YOUR BIRD.", &[&if name.is_empty() { crate::i18n::tr("your bird") } else { &name }, &format!("{:.1}", song.p.len() as f32 / 200.0)]));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_whistle_is_traced_and_framed() {
        // a 2 kHz -> 4 kHz whistle, 1 s on, 0.5 s off, twice, in a little noise
        let sr = 44100u32;
        let mut x = Vec::new();
        for r in 0..2 {
            for i in 0..sr as usize { let t = i as f32 / sr as f32; let f = 2000.0 * 2f32.powf(t);
                x.push(0.5 * (2.0 * std::f32::consts::PI * f * t * (1.0 + r as f32 * 0.0)).sin() + 0.01 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0)); }
            x.extend(std::iter::repeat(0.0).take(sr as usize / 2));
        }
        let s = super::trace(&x, sr).expect("traced");
        let voiced = s.a.iter().filter(|&&a| a > 0).count();
        assert!(voiced > 300, "voiced {voiced}");
        let m: Vec<f32> = s.p.iter().filter(|&&p| p > 0).map(|&p| p as f32 / 256.0).collect();
        let lo = m.iter().cloned().fold(200.0, f32::min);
        assert!((lo - 95.2).abs() < 1.5, "lowest {lo}");                   // 2 kHz is MIDI 95.2
        let f = super::frames(&s, "Test");
        assert_eq!(f.first().unwrap()[5], 0);
        assert_eq!(f.last().unwrap()[5], 2);
        assert!(f.iter().all(|b| b[1..b.len() - 1].iter().all(|&c| c < 0x80)));
        assert_eq!(super::real(&[0xF0, 0x7D, b'F', b'S', 8, 4, 0xF7]), Some(4));
        assert_eq!(super::reply(&[0xF0, 0x7D, b'F', b'S', 9, 3, 0, 0xF7]), Some(0));
    }
}

use eframe::egui;
// ---- the spyglass shows the bird on show, not the note (BIG SCREEN BIRDS OF THE WORLD)
// The firmware says which bird is on its screen: F0 7D 'F' 'S' 0A b F7 (b 0..26 the birds by rank, 27 YOUR BIRD).
// Older builds don't: then the key clicked on the Lights strip (key k is bird k) stands in. The photos and names are
// <settings>/birds/NN.rgba (256x256 RGBA) and names.json, put there by fm1-birds' tools/glass_photos.py.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
static GEN: AtomicU32 = AtomicU32::new(1);              // bumped when a bird pack is installed (caches read again)
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SAID: AtomicBool = AtomicBool::new(false);       // the firmware announces: keys don't stand in
static SHOWN: AtomicU8 = AtomicU8::new(255);

/// The FM-1 runs Birds (its port is "BIRDS FM-1"): the spyglass shows birds.
pub fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::Relaxed);
    // (testing: FM1_BIRDS_SHOW=n shows bird n, 1..28, as if the FM-1 had said so)
    static T: OnceLock<()> = OnceLock::new();
    T.get_or_init(|| if let Some(n) = std::env::var("FM1_BIRDS_SHOW").ok().and_then(|v| v.parse::<u8>().ok()) { SHOWN.store(n.saturating_sub(1), Ordering::Relaxed) });
}
/// The firmware's "this bird is on show".
pub fn shown_msg(m: &[u8]) -> Option<u8> {
    (m.len() == 7 && m[..5] == [0xF0, 0x7D, b'F', b'S', 0x0A] && m[6] == 0xF7 && m[5] <= 27).then_some(m[5])
}
pub fn set_shown(b: u8) { SAID.store(true, Ordering::Relaxed); SHOWN.store(b, Ordering::Relaxed) }
/// A key of the Lights strip pressed (0..26): its bird, unless the firmware says itself.
pub fn key(k: u8) { if !SAID.load(Ordering::Relaxed) && k < 27 { SHOWN.store(k, Ordering::Relaxed) } }

fn photo(ctx: &egui::Context, b: u8) -> Option<egui::TextureHandle> {
    static CACHE: OnceLock<Mutex<std::collections::HashMap<u8, Option<egui::TextureHandle>>>> = OnceLock::new();
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
    static SEEN: AtomicU32 = AtomicU32::new(0);
    if SEEN.swap(GEN.load(Ordering::Relaxed), Ordering::Relaxed) != GEN.load(Ordering::Relaxed) {
        c.clear();                                    // (a bird pack just installed: read the photos again)
    }
    c.entry(b).or_insert_with(|| {
        let px = std::fs::read(dir()?.join(format!("{:02}.rgba", b as u32 + 1))).ok()?;
        (px.len() == 256 * 256 * 4).then(|| ctx.load_texture(format!("bird{b}"), egui::ColorImage::from_rgba_unmultiplied([256, 256], &px), egui::TextureOptions::LINEAR))
    }).clone()
}
fn names() -> serde_json::Value {
    static N: OnceLock<Mutex<Option<(u32, serde_json::Value)>>> = OnceLock::new();
    let mut n = N.get_or_init(Default::default).lock().unwrap();
    let g = GEN.load(Ordering::Relaxed);
    if n.as_ref().map(|x| x.0) != Some(g) {
        let v = dir().and_then(|d| std::fs::read(d.join("names.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        *n = Some((g, v));
    }
    n.as_ref().unwrap().1.clone()
}

/// The eyepiece with the bird on show: its photo filling the glass, its rank at the top, its names at the bottom.
/// False (draw the usual spyglass) when the FM-1 isn't running Birds or no bird has been shown yet.
pub fn draw_glass(ctx: &egui::Context, p: &egui::Painter, c: egui::Pos2, d: f32) -> bool {
    use egui::{vec2, Color32, FontId, Pos2, Rect, Stroke};
    let b = SHOWN.load(Ordering::Relaxed);
    if !ACTIVE.load(Ordering::Relaxed) || b > 27 {
        return false;
    }
    crate::glass::lens(p, c, d / 2.0, d);
    let r = d / 2.0 - (d * 0.05).max(7.0);
    if let Some(t) = photo(ctx, b) {
        // a circle of the photo: a fan of triangles, each corner's place in the photo the same as on the glass
        let mut m = egui::Mesh::with_texture(t.id());
        let n = 96;
        m.vertices.push(egui::epaint::Vertex { pos: c, uv: Pos2::new(0.5, 0.5), color: Color32::WHITE });
        for k in 0..=n {
            let a = std::f32::consts::TAU * k as f32 / n as f32;
            let (s, co) = a.sin_cos();
            m.vertices.push(egui::epaint::Vertex { pos: c + vec2(co, s) * r, uv: Pos2::new(0.5 + co * 0.5, 0.5 + s * 0.5), color: Color32::WHITE });
            if k > 0 { m.indices.extend_from_slice(&[0, k as u32, k as u32 + 1]); }
        }
        p.add(m);
        // the glass's dark edge over the photo, so it sits in the eyepiece
        for i in 0..6 {
            let w = r * 0.03;
            p.circle_stroke(c, r - w * (i as f32 + 0.5), Stroke::new(w, Color32::from_black_alpha((110.0 * (1.0 - i as f32 / 6.0)) as u8)));
        }
    }
    let all = names();
    let info = &all[(b as u32 + 1).to_string()];
    let en = info["en"].as_str().map(str::to_string).unwrap_or_else(|| format!("Bird #{}", b as u32 + 1));
    let es = info["es"].as_str().unwrap_or("").to_string();
    // the names, on a band of dark glass across the lower part
    let size = (d * 0.075).max(12.0);
    let fit = |t: &str, s: f32, room: f32, col: Color32| {
        let g = p.layout_no_wrap(t.to_string(), FontId::proportional(s), col);
        if g.size().x <= room { g } else { p.layout_no_wrap(t.to_string(), FontId::proportional(s * room / g.size().x), col) }
    };
    let g1 = fit(&en, size, r * 1.55, Color32::from_rgb(250, 236, 200));
    let g2 = fit(&es, size * 0.62, r * 1.45, Color32::from_rgb(230, 190, 90));
    let h = g1.size().y + if es.is_empty() { 0.0 } else { g2.size().y } + size * 0.35;
    let band = Rect::from_center_size(c + vec2(0.0, r * 0.62), vec2(g1.size().x.max(g2.size().x) + size, h));
    p.rect_filled(band, egui::CornerRadius::same((size * 0.5) as u8), Color32::from_rgba_unmultiplied(10, 12, 14, 200));
    p.galley(Pos2::new(band.center().x - g1.size().x / 2.0, band.min.y + size * 0.15), g1.clone(), Color32::WHITE);
    if !es.is_empty() {
        p.galley(Pos2::new(band.center().x - g2.size().x / 2.0, band.min.y + size * 0.15 + g1.size().y), g2, Color32::WHITE);
    }
    // its rank, a gold chip at the top
    let rank = if b == 27 { "YOUR BIRD".to_string() } else { format!("#{}", b as u32 + 1) };
    let g = p.layout_no_wrap(rank, FontId::proportional(size * 0.8), Color32::from_rgb(20, 16, 8));
    let chip = Rect::from_center_size(c - vec2(0.0, r * 0.86), g.size() + vec2(size * 0.8, size * 0.25));
    p.rect_filled(chip, egui::CornerRadius::same((chip.height() / 2.0) as u8), Color32::from_rgb(232, 190, 80));
    p.galley(chip.center() - g.size() / 2.0, g, Color32::WHITE);
    true
}

#[cfg(test)]
mod glass_tests {
    use super::*;
    #[test]
    fn the_firmware_says_which_bird_and_then_keys_dont() {
        assert_eq!(shown_msg(&[0xF0, 0x7D, b'F', b'S', 0x0A, 5, 0xF7]), Some(5));
        assert_eq!(shown_msg(&[0xF0, 0x7D, b'F', b'S', 0x08, 5, 0xF7]), None, "REAL is another message");
        assert_eq!(shown_msg(&[0xF0, 0x7D, b'F', b'S', 0x0A, 40, 0xF7]), None);
        key(3);
        assert_eq!(SHOWN.load(Ordering::Relaxed), 3, "an older firmware: the key stands in");
        set_shown(9);
        key(4);
        assert_eq!(SHOWN.load(Ordering::Relaxed), 9, "once the firmware speaks, it decides");
    }
}

// ---- the bird pack: the real recordings, the photos and the names, downloaded (Get sounds' list, its "birds")
// One zip (sounds-birds-N release of fm1-mirror-spyglass-android): NN.ogg (the stretch each song was traced from),
// NN.rgba (256x256 RGBA photo, for this app), NN.jpg (the same, for Android), names.json and CREDITS.md (each
// recording's and photo's author, licence and Wikimedia Commons page). Unpacked into the settings' birds/ folder.

/// The bird pack is on this computer (names and the first recording).
pub fn pack_installed() -> bool {
    dir().is_some_and(|d| d.join("names.json").exists() && (d.join("01.ogg").exists() || d.join("01.wav").exists()))
}

fn pack_entry() -> Result<serde_json::Value, String> {
    let body = ureq::get(crate::mellotron::INDEX).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
        .into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let b = v["birds"].clone();
    if b["url"].as_str().is_none() { return Err("no bird pack in the list yet".into()); }
    Ok(b)
}

/// The names a bird pack may put in the folder (nothing else is written, nothing outside it).
pub fn pack_name_ok(name: &str) -> bool {
    if name == "names.json" || name == "CREDITS.md" { return true; }
    let (stem, ext) = match name.rsplit_once('.') { Some(x) => x, None => return false };
    stem.len() == 2 && stem.bytes().all(|c| c.is_ascii_digit()) && matches!(ext, "ogg" | "rgba" | "jpg")
}

/// Puts a bird pack's zip into dir; returns how many files.
pub fn install_pack(zip: &[u8], dir: &std::path::Path) -> Result<usize, String> {
    use std::io::Read;
    let mut a = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut n = 0;
    for i in 0..a.len() {
        let mut f = a.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().rsplit('/').next().unwrap_or("").to_string();
        if f.is_dir() || !pack_name_ok(&name) { continue; }
        let mut b = Vec::new();
        f.read_to_end(&mut b).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(&name), b).map_err(|e| e.to_string())?;
        n += 1;
    }
    if !dir.join("names.json").exists() { return Err("the pack has no names.json".into()); }
    GEN.fetch_add(1, Ordering::Relaxed);
    Ok(n)
}

/// Downloads and installs the bird pack, on a thread; status() says how it goes.
pub fn get_pack(ctx: egui::Context) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::Relaxed) { return; }
    *status().lock().unwrap() = "Downloading the bird pack…".into();
    std::thread::spawn(move || {
        use sha2::Digest;
        use std::io::Read;
        let r = (|| -> Result<usize, String> {
            let e = pack_entry()?;
            let mut zip = Vec::new();
            ureq::get(e["url"].as_str().unwrap()).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
                .into_reader().take(100 << 20).read_to_end(&mut zip).map_err(|e| e.to_string())?;
            let sha = e["sha256"].as_str().unwrap_or("");
            if !sha.is_empty() && !sha.eq_ignore_ascii_case(&format!("{:x}", sha2::Sha256::digest(&zip))) {
                return Err("the download didn't arrive whole".into());
            }
            install_pack(&zip, &dir().ok_or("no settings folder")?)
        })();
        *status().lock().unwrap() = match r {
            Ok(_) => "Bird pack ready: SEL on the FM-1 plays each bird's real recording".into(),
            Err(e) => format!("The bird pack couldn't be downloaded ({e}). Try again later."),
        };
        BUSY.store(false, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

/// Removes the bird pack (YOUR BIRD's recording, 28.wav, stays).
pub fn remove_pack() {
    if let Some(d) = dir() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if pack_name_ok(&n) { let _ = std::fs::remove_file(e.path()); }
            }
        }
    }
    GEN.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
mod pack_tests {
    use super::*;
    #[test]
    fn a_pack_writes_only_its_own_files() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (n, b) in [("birds/01.ogg", &b"ogg"[..]), ("birds/names.json", b"{}"), ("../evil.txt", b"x"), ("birds/28.wav", b"mine"), ("birds/CREDITS.md", b"c")] {
                z.start_file(n, o).unwrap();
                z.write_all(b).unwrap();
            }
            z.finish().unwrap();
        }
        let d = std::env::temp_dir().join(format!("fm1-birdpack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(install_pack(buf.get_ref(), &d).unwrap(), 3);
        assert!(d.join("01.ogg").exists() && d.join("names.json").exists() && d.join("CREDITS.md").exists());
        assert!(!d.join("28.wav").exists(), "YOUR BIRD's recording is the user's, never the pack's");
        assert!(!d.join("evil.txt").exists() && !d.parent().unwrap().join("evil.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
    /// The real bird pack, from the list online: downloads, unpacks, and its recordings and photos read back.
    /// (network: cargo test --release -- --ignored the_real_bird_pack)
    #[test]
    #[ignore]
    fn the_real_bird_pack() {
        use sha2::Digest;
        use std::io::Read;
        let e = pack_entry().expect("the list has a bird pack");
        let mut zip = Vec::new();
        ureq::get(e["url"].as_str().unwrap()).call().unwrap().into_reader().read_to_end(&mut zip).unwrap();
        assert_eq!(format!("{:x}", sha2::Sha256::digest(&zip)), e["sha256"].as_str().unwrap());
        let d = std::env::temp_dir().join(format!("fm1-birdpack-real-{}", std::process::id()));
        let n = install_pack(&zip, &d).unwrap();
        assert_eq!(n, 27 * 3 + 2);
        for b in 1..=27u8 {
            let (s, rate) = decode_ogg(std::fs::read(d.join(format!("{b:02}.ogg"))).unwrap()).expect("an Ogg that decodes");
            assert!(rate > 8000 && s.len() as f32 / rate as f32 > 0.5, "bird {b}: {} samples at {rate}", s.len());
            assert_eq!(std::fs::metadata(d.join(format!("{b:02}.rgba"))).unwrap().len(), 256 * 256 * 4);
        }
        let names: serde_json::Value = serde_json::from_slice(&std::fs::read(d.join("names.json")).unwrap()).unwrap();
        assert_eq!(names["1"]["en"], "Musician Wren");
        let _ = std::fs::remove_dir_all(&d);
    }
}

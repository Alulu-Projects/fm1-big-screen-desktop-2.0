//! Unleash: a hi-res version of the FM-1's own sound, made on the fly.
//! Auto-sample records the FM-1 note by note; Unleash finds the closest of GeneralUser GS's 112 melodic sounds
//! (by tone and by how the note rises and dies away), then tunes that hi-res sound to the FM-1's own tone with an
//! EQ fitted to the two. Each note starts as the FM-1 itself (its attack), then hands over to the tuned match, whose
//! loudness follows the FM-1 at first and then keeps its own natural, longer decay. The FM-1's digital junk above
//! its real top end goes. Before and after are kept side by side (two pads, and WAVs in the Sampler's folder).
use std::f32::consts::PI;

pub const GM: [&str; 112] = [
    "Acoustic Grand Piano", "Bright Acoustic Piano", "Electric Grand Piano", "Honky-tonk Piano", "Electric Piano 1",
    "Electric Piano 2", "Harpsichord", "Clavinet", "Celesta", "Glockenspiel", "Music Box", "Vibraphone", "Marimba",
    "Xylophone", "Tubular Bells", "Dulcimer", "Drawbar Organ", "Percussive Organ", "Rock Organ", "Church Organ",
    "Reed Organ", "Accordion", "Harmonica", "Tango Accordion", "Nylon Guitar", "Steel Guitar", "Jazz Guitar",
    "Clean Guitar", "Muted Guitar", "Overdriven Guitar", "Distortion Guitar", "Guitar Harmonics", "Acoustic Bass",
    "Finger Bass", "Pick Bass", "Fretless Bass", "Slap Bass 1", "Slap Bass 2", "Synth Bass 1", "Synth Bass 2",
    "Violin", "Viola", "Cello", "Contrabass", "Tremolo Strings", "Pizzicato Strings", "Orchestral Harp", "Timpani",
    "String Ensemble 1", "String Ensemble 2", "Synth Strings 1", "Synth Strings 2", "Choir Aahs", "Voice Oohs",
    "Synth Voice", "Orchestra Hit", "Trumpet", "Trombone", "Tuba", "Muted Trumpet", "French Horn", "Brass Section",
    "Synth Brass 1", "Synth Brass 2", "Soprano Sax", "Alto Sax", "Tenor Sax", "Baritone Sax", "Oboe", "English Horn",
    "Bassoon", "Clarinet", "Piccolo", "Flute", "Recorder", "Pan Flute", "Blown Bottle", "Shakuhachi", "Whistle",
    "Ocarina", "Square Lead", "Saw Lead", "Calliope Lead", "Chiff Lead", "Charang", "Voice Lead", "Fifths Lead",
    "Bass + Lead", "New Age Pad", "Warm Pad", "Polysynth Pad", "Choir Pad", "Bowed Pad", "Metallic Pad", "Halo Pad",
    "Sweep Pad", "Rain", "Soundtrack", "Crystal", "Atmosphere", "Brightness", "Goblins", "Echoes", "Sci-Fi", "Sitar",
    "Banjo", "Shamisen", "Koto", "Kalimba", "Bagpipe", "Fiddle", "Shanai",
];

/// A match this far off or more: no close match (drums, noises): Unleash keeps the FM-1's own sound, cleaned.
/// Off until it makes a sound you can hear the difference in (user, 2026-12-21): hides the button, menu, pop-up and download.
pub const ENABLED: bool = false;

pub const NO_MATCH: f32 = 10.0;

// ---------------------------------------------------------------- an FFT (radix 2, in place)

pub(crate) fn fft(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = 2.0 * std::f64::consts::PI / len as f64 * if inverse { 1.0 } else { -1.0 };
        let (wr, wi) = (ang.cos(), ang.sin());
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (s + k, s + k + len / 2);
                let (xr, xi) = (re[b] as f64 * cr - im[b] as f64 * ci, re[b] as f64 * ci + im[b] as f64 * cr);
                re[b] = (re[a] as f64 - xr) as f32;
                im[b] = (im[a] as f64 - xi) as f32;
                re[a] = (re[a] as f64 + xr) as f32;
                im[a] = (im[a] as f64 + xi) as f32;
                let t = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = t;
            }
        }
        len <<= 1;
    }
    if inverse {
        let k = 1.0 / n as f32;
        re.iter_mut().for_each(|x| *x *= k);
        im.iter_mut().for_each(|x| *x *= k);
    }
}

/// The power spectrum of `x` (Hann window), zero-padded to `n` (a power of 2): n/2+1 values.
fn power(x: &[f32], n: usize) -> Vec<f32> {
    let m = x.len().min(n);
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    for i in 0..m {
        re[i] = x[i] * (0.5 - 0.5 * (2.0 * PI * i as f32 / m as f32).cos());
    }
    fft(&mut re, &mut im, false);
    (0..=n / 2).map(|i| re[i] * re[i] + im[i] * im[i]).collect()
}

/// `x` through a zero-phase filter whose gain at each frequency `gain(hz)` says (one big FFT: the notes are short).
fn filter(x: &[f32], rate: f32, gain: impl Fn(f32) -> f32) -> Vec<f32> {
    let n = (x.len() + 8192).next_power_of_two();
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    re[..x.len()].copy_from_slice(x);
    fft(&mut re, &mut im, false);
    for i in 0..=n / 2 {
        let g = gain(i as f32 * rate / n as f32);
        re[i] *= g;
        im[i] *= g;
        if i > 0 && i < n / 2 {
            re[n - i] *= g;
            im[n - i] *= g;
        }
    }
    fft(&mut re, &mut im, true);
    re.truncate(x.len());
    re
}

fn db(p: f32, max: f32) -> f32 {
    10.0 * (p / max.max(1e-20) + 1e-12).log10()
}

// ---------------------------------------------------------------- measuring a note

/// Where the note starts: the first sample above 5% of its peak.
pub fn onset(m: &[f32]) -> usize {
    let pk = m.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    m.iter().position(|x| x.abs() > 0.05 * pk).unwrap_or(0)
}

/// Where the FM-1's real sound ends: the last 250 Hz band (2 to 11 kHz) still within 50 dB of the loudest, plus
/// 500 Hz. Above it is the FM-1's noise and the junk its low sample rates fold back.
pub fn cutoff(m: &[f32], rate: f32) -> f32 {
    let o = onset(m);
    let seg = &m[o..(o + (rate * 0.5) as usize).min(m.len())];
    let n = 32768;
    let p = power(seg, n);
    let max = p.iter().cloned().fold(0.0, f32::max);
    let bin = |hz: f32| ((hz * n as f32 / rate) as usize).min(n / 2);
    let mut last = 2000.0;
    let mut lo = 2000.0;
    while lo < 11000.0 {
        let top = p[bin(lo)..bin(lo + 250.0)].iter().cloned().fold(0.0, f32::max);
        if db(top, max) > -50.0 {
            last = lo;
        }
        lo += 250.0;
    }
    last + 500.0
}

/// A note's tone (24 bands from 80 Hz to the cutoff, its first half second, in dB from its loudest) and its shape
/// (loudness every 1024 samples for 2 s, in dB from its loudest).
fn features(m: &[f32], rate: f32, fc: f32) -> (Vec<f32>, Vec<f32>) {
    let o = onset(m);
    let len = (2.0 * rate) as usize;
    let mut s = m[o.min(m.len())..].to_vec();
    s.resize(len, 0.0);
    let edges: Vec<f32> = (0..=24).map(|i| 80.0 * (fc / 80.0).powf(i as f32 / 24.0)).collect();
    let (win, hop) = (2048usize, 1024usize);
    let frames = (len - win) / hop;
    let first = ((0.5 * rate) as usize / hop).max(1);
    let mut tone = vec![0.0f32; 24];
    let mut shape = Vec::with_capacity(frames);
    for f in 0..frames {
        let p = power(&s[f * hop..f * hop + win], win);
        let mut total = 0.0;
        for b in 0..24 {
            let (a, z) = ((edges[b] * win as f32 / rate) as usize, ((edges[b + 1] * win as f32 / rate) as usize).max((edges[b] * win as f32 / rate) as usize + 1));
            let e: f32 = p[a.min(win / 2)..z.min(win / 2 + 1)].iter().sum();
            total += e;
            if f < first {
                tone[b] += e;
            }
        }
        shape.push(total);
    }
    let tmax = tone.iter().cloned().fold(0.0, f32::max);
    let smax = shape.iter().cloned().fold(0.0, f32::max);
    (tone.iter().map(|&e| db(e, tmax).max(-60.0)).collect(), shape.iter().map(|&e| db(e, smax).max(-60.0)).collect())
}

fn rms_diff(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len()).max(1);
    (a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f32>() / n as f32).sqrt()
}

/// How far apart two notes sound: tone, plus half of shape (lower is closer).
pub fn distance(fm1: &[f32], other: &[f32], rate: f32, fc: f32) -> f32 {
    let (t1, s1) = features(fm1, rate, fc);
    let (t2, s2) = features(other, rate, fc);
    rms_diff(&t1, &t2) + 0.5 * rms_diff(&s1, &s2)
}

// ---------------------------------------------------------------- tuning the match to the FM-1

fn envelope(x: &[f32], rate: f32, hz: f32) -> Vec<f32> {
    // one pole, forward then backward (no lag), on the square; then the root
    let a = (-2.0 * PI * hz / rate).exp();
    let mut y: Vec<f32> = x.iter().map(|v| v * v).collect();
    let mut s = 0.0;
    for v in y.iter_mut() {
        s = a * s + (1.0 - a) * *v;
        *v = s;
    }
    s = 0.0;
    for v in y.iter_mut().rev() {
        s = a * s + (1.0 - a) * *v;
        *v = s;
    }
    y.iter().map(|v| v.max(0.0).sqrt() + 1e-6).collect()
}

fn smooth(x: &[f32], rate: f32, hz: f32) -> Vec<f32> {
    let a = (-2.0 * PI * hz / rate).exp();
    let mut y = x.to_vec();
    let mut s = y.first().copied().unwrap_or(0.0);
    for v in y.iter_mut() {
        s = a * s + (1.0 - a) * *v;
        *v = s;
    }
    s = y.last().copied().unwrap_or(0.0);
    for v in y.iter_mut().rev() {
        s = a * s + (1.0 - a) * *v;
        *v = s;
    }
    y
}

/// The FM-1 below its cutoff, the junk above it gone (a smooth fade over 8%).
pub fn clean(x: &[f32], rate: f32, fc: f32) -> Vec<f32> {
    filter(x, rate, |hz| {
        if hz <= fc {
            1.0
        } else if hz >= fc * 1.08 {
            0.0
        } else {
            0.5 + 0.5 * (PI * (hz - fc) / (fc * 0.08)).cos()
        }
    })
}

/// The match's (left, right), tuned to the FM-1 note `fm1` (mono and stereo given) and handed over from it.
/// All at one rate; the result is as long as the FM-1 note.
pub fn tuned(fm1_l: &[f32], fm1_r: &[f32], m_l: &[f32], m_r: &[f32], rate: f32, fc: f32) -> (Vec<f32>, Vec<f32>) {
    let n = fm1_l.len();
    let mono: Vec<f32> = fm1_l.iter().zip(fm1_r).map(|(a, b)| 0.5 * (a + b)).collect();
    let o1 = onset(&mono);
    let mm: Vec<f32> = m_l.iter().zip(m_r).map(|(a, b)| 0.5 * (a + b)).collect();
    let o2 = onset(&mm);
    // the match, its start on the FM-1's start
    let place = |src: &[f32]| -> Vec<f32> {
        let mut v = vec![0.0; n];
        for i in o1..n {
            if let Some(x) = src.get(o2 + i - o1) {
                v[i] = *x;
            }
        }
        v
    };
    let (rl, rr) = (place(m_l), place(m_r));
    let rmono: Vec<f32> = rl.iter().zip(&rr).map(|(a, b)| 0.5 * (a + b)).collect();
    // the EQ: the two tones' ratio over their first 0.6 s, smoothed to 1/3 octave, held above the cutoff, +-18 dB
    let w = (0.6 * rate) as usize;
    let nfft = 4096;
    let avg = |x: &[f32]| -> Vec<f32> {
        let seg = &x[o1..(o1 + w).min(n)];
        let mut acc = vec![0.0f32; nfft / 2 + 1];
        let mut k = 0;
        let mut i = 0;
        while i + nfft <= seg.len() {
            for (a, p) in acc.iter_mut().zip(power(&seg[i..i + nfft], nfft)) {
                *a += p;
            }
            k += 1;
            i += nfft / 2;
        }
        if k == 0 {
            acc = power(seg, nfft);
        }
        acc
    };
    let (pa, pb) = (avg(&mono), avg(&rmono));
    let bins = nfft / 2 + 1;
    let hz = |i: usize| i as f32 * rate / nfft as f32;
    let ratio: Vec<f32> = (0..bins).map(|i| ((pa[i] + 1e-14) / (pb[i] + 1e-14)).sqrt().ln()).collect();
    let mut g: Vec<f32> = (0..bins)
        .map(|i| {
            let f = hz(i).max(1.0);
            let (lo, hi) = (f / 2f32.powf(1.0 / 6.0), f * 2f32.powf(1.0 / 6.0));
            let sel: Vec<f32> = (0..bins).filter(|&j| hz(j) >= lo && hz(j) <= hi).map(|j| ratio[j]).collect();
            if sel.is_empty() { ratio[i] } else { sel.iter().sum::<f32>() / sel.len() as f32 }
        })
        .collect();
    let at_fc = g[((fc / rate * nfft as f32) as usize).min(bins - 1)];
    for i in 0..bins {
        if hz(i) > fc {
            g[i] = at_fc;
        }
        g[i] = g[i].clamp(-18.0 / 20.0 * std::f32::consts::LN_10, 18.0 / 20.0 * std::f32::consts::LN_10).exp();
    }
    let gain_at = |f: f32| -> f32 {
        let x = (f / rate * nfft as f32).clamp(0.0, (bins - 1) as f32);
        let i = x as usize;
        let j = (i + 1).min(bins - 1);
        g[i] + (g[j] - g[i]) * (x - i as f32)
    };
    let (el, er) = (filter(&rl, rate, gain_at), filter(&rr, rate, gain_at));
    let emono: Vec<f32> = el.iter().zip(&er).map(|(a, b)| 0.5 * (a + b)).collect();
    let (cl, cr) = (clean(fm1_l, rate, fc), clean(fm1_r, rate, fc));
    // loudness: follows the FM-1 until the hand-over (0.35 s + 0.5 s), then the match's own decay
    let (ea, eb) = (envelope(&mono, rate, 15.0), envelope(&emono, rate, 15.0));
    let (keep, fade, attack) = (0.35f32, 0.5f32, 0.08f32);
    let t = |i: usize| (i as f32 - o1 as f32) / rate;
    let follow: Vec<f32> = (0..n).map(|i| (ea[i] / eb[i]).clamp(0.0, 4.0)).collect();
    let (a, b) = ((o1 + (keep * rate) as usize).min(n), (o1 + ((keep + fade) * rate) as usize).min(n));
    let mut mid: Vec<f32> = follow[a..b.max(a)].to_vec();
    mid.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let g_end = mid.get(mid.len() / 2).copied().unwrap_or(1.0);
    let gain: Vec<f32> = (0..n).map(|i| if t(i) < keep + fade { follow[i] } else { g_end }).collect();
    let gain = smooth(&gain, rate, 8.0);
    let mut ol = vec![0.0; n];
    let mut or = vec![0.0; n];
    for i in 0..n {
        let x = ((t(i) - attack) / 0.05).clamp(0.0, 1.0);
        ol[i] = cl[i] * (1.0 - x) + el[i] * gain[i] * x;
        or[i] = cr[i] * (1.0 - x) + er[i] * gain[i] * x;
    }
    // as loud as the FM-1 note at its peak
    let pk = |v: &[f32], w: &[f32]| v.iter().chain(w).fold(0.0f32, |m, x| m.max(x.abs()));
    let k = pk(fm1_l, fm1_r) / pk(&ol, &or).max(1e-9);
    ol.iter_mut().chain(or.iter_mut()).for_each(|x| *x *= k);
    (ol, or)
}

// ---------------------------------------------------------------- the hi-res sounds

/// GeneralUser GS's `program` playing `note` for `hold` s, then `tail` s more: (left, right) at `rate`.
pub fn render(program: u8, note: u8, vel: u8, hold: f32, tail: f32, rate: u32) -> Option<(Vec<f32>, Vec<f32>)> {
    let font = crate::rich::font()?;
    let mut settings = rustysynth::SynthesizerSettings::new(rate as i32);
    settings.maximum_polyphony = 8;
    settings.enable_reverb_and_chorus = false;
    let mut s = rustysynth::Synthesizer::new(&font, &settings).ok()?;
    s.process_midi_message(0, 0xC0, program as i32, 0);
    s.note_on(0, note as i32, vel.max(1) as i32);
    let (nh, nt) = ((hold * rate as f32) as usize, (tail * rate as f32) as usize);
    let mut l = vec![0.0; nh + nt];
    let mut r = vec![0.0; nh + nt];
    s.render(&mut l[..nh], &mut r[..nh]);
    s.note_off(0, note as i32);
    s.render(&mut l[nh..], &mut r[nh..]);
    Some((l, r))
}

/// The closest hi-res sounds to an FM-1 note (mono, at `rate`): (distance, program), closest first.
pub fn rank(fm1: &[f32], note: u8, vel: u8, hold: f32, tail: f32, rate: u32, cancel: &dyn Fn() -> bool) -> Vec<(f32, u8)> {
    let fc = cutoff(fm1, rate as f32);
    let mut out = Vec::new();
    for p in 0..GM.len() as u8 {
        if cancel() {
            break;
        }
        if let Some((l, r)) = render(p, note, vel, hold, tail, rate) {
            let m: Vec<f32> = l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect();
            if m.iter().any(|x| x.abs() > 1e-4) {
                out.push((distance(fm1, &m, rate as f32, fc), p));
            }
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    out
}

/// The loudness of a note in 32 bands up to 20 kHz (dB from its loudest band, its first half second): for drawing
/// before and after side by side.
pub fn bands(l: &[f32], rate: f32) -> Vec<f32> {
    let o = onset(l);
    let seg = &l[o.min(l.len())..(o + (rate * 0.5) as usize).min(l.len())];
    let n = 16384;
    let p = power(seg, n);
    let edges: Vec<f32> = (0..=32).map(|i| 50.0 * (20000.0f32 / 50.0).powf(i as f32 / 32.0)).collect();
    let v: Vec<f32> = (0..32)
        .map(|b| {
            let (a, z) = ((edges[b] * n as f32 / rate) as usize, (edges[b + 1] * n as f32 / rate) as usize + 1);
            p[a.min(n / 2)..z.min(n / 2 + 1)].iter().cloned().fold(0.0, f32::max)
        })
        .collect();
    let max = v.iter().cloned().fold(0.0, f32::max);
    v.iter().map(|&e| db(e, max).max(-90.0)).collect()
}

// ---------------------------------------------------------------- the library, and Unleashed as a sound

/// The sound's id in the Sound menu (beside Rich).
pub const ID: &str = "unleashed";

/// While Unleashed plays: the FM-1 sound just played that the library has no hi-res version of (the FM-1's own
/// sound plays instead, and the app asks to make one).
pub static MISSING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The library sound picked in the Sound menu (its folder); None: the newest made from the FM-1's sound now.
pub static PICK: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

pub fn missing() -> Option<String> {
    MISSING.lock().unwrap().clone()
}

pub fn folder() -> Option<std::path::PathBuf> {
    crate::sampler::dir().map(|d| d.join("Unleashed"))
}

/// Has the library any Unleashed sound at all.
pub fn any() -> bool {
    !entries().is_empty()
}

// ---- the shared library: everyone's Unleashed sounds in one download (Get sounds' list, its "unleashed")
// One zip (an unleashed-N release of fm1-mirror-spyglass-android): a folder for each sound, each with unleash.json
// and its notes as FLAC. Unpacked into the Sampler's Unleashed folder (a sound already there is replaced).

pub fn pack_entry() -> Result<serde_json::Value, String> {
    let body = ureq::get(crate::mellotron::INDEX).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
        .into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let u = v["unleashed"].clone();
    if u["url"].as_str().is_none() {
        return Err("no Unleashed library in the list yet".into());
    }
    Ok(u)
}

/// A name the pack may write: a folder (letters, digits, spaces, - _ . +) and in it unleash.json or a .flac/.wav.
pub fn pack_path_ok(path: &str) -> Option<(String, String)> {
    let mut it = path.trim_end_matches('/').split('/');
    let (dir, file) = (it.next()?, it.next()?);
    let nice = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || " -_.+()#".contains(c));
    if it.next().is_some() || !nice(dir) || !nice(file) || dir.contains("..") || file.contains("..") {
        return None;
    }
    (file == "unleash.json" || file.ends_with(".flac") || file.ends_with(".wav")).then(|| (dir.to_string(), file.to_string()))
}

/// The pack's zip into the library; how many sounds.
pub fn install_pack(zip: &[u8]) -> Result<usize, String> {
    use std::io::Read;
    let base = folder().ok_or("no settings folder")?;
    let mut a = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(|e| e.to_string())?;
    let mut dirs = std::collections::BTreeSet::new();
    for i in 0..a.len() {
        let mut f = a.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let Some((d, name)) = pack_path_ok(f.name()) else { continue };
        let target = base.join(format!("{d}.part"));
        if dirs.insert(d.clone()) {
            let _ = std::fs::remove_dir_all(&target);
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        }
        let mut b = Vec::new();
        f.read_to_end(&mut b).map_err(|e| e.to_string())?;
        std::fs::write(target.join(name), b).map_err(|e| e.to_string())?;
    }
    let mut n = 0;
    for d in &dirs {
        let part = base.join(format!("{d}.part"));
        if part.join("unleash.json").is_file() {
            let _ = std::fs::remove_dir_all(base.join(d));
            std::fs::rename(&part, base.join(d)).map_err(|e| e.to_string())?;
            n += 1;
        } else {
            let _ = std::fs::remove_dir_all(&part);
        }
    }
    if n == 0 {
        return Err("the library had no sounds".into());
    }
    Ok(n)
}

pub fn pack_status() -> &'static std::sync::Mutex<String> {
    static S: std::sync::OnceLock<std::sync::Mutex<String>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// The shared library's sounds already here (from the pack: their unleash.json says "shared").
pub fn pack_installed() -> bool {
    entries().iter().any(|e| e.v["shared"].as_bool() == Some(true))
}

/// Downloads the shared library and adds it, on a thread; pack_status() says how it goes.
pub fn get_pack(ctx: eframe::egui::Context) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    *pack_status().lock().unwrap() = crate::i18n::tr("Downloading the Unleashed library…").into();
    std::thread::spawn(move || {
        use sha2::Digest;
        use std::io::Read;
        let r = (|| -> Result<usize, String> {
            let e = pack_entry()?;
            let mut zip = Vec::new();
            ureq::get(e["url"].as_str().unwrap()).set("User-Agent", "FM-1-Big-Screen").call().map_err(|e| e.to_string())?
                .into_reader().take(400 << 20).read_to_end(&mut zip).map_err(|e| e.to_string())?;
            let sha = e["sha256"].as_str().unwrap_or("");
            if !sha.is_empty() && !sha.eq_ignore_ascii_case(&format!("{:x}", sha2::Sha256::digest(&zip))) {
                return Err("the download didn't arrive whole".into());
            }
            install_pack(&zip)
        })();
        *pack_status().lock().unwrap() = match r {
            Ok(n) => crate::i18n::trf("Unleashed library ready: {} hi-res FM-1 sounds. Sound menu, Unleashed.", &[&n]),
            Err(e) => crate::i18n::trf("The Unleashed library couldn't be downloaded ({}). Try again later.", &[&e]),
        };
        BUSY.store(false, std::sync::atomic::Ordering::Relaxed);
        ctx.request_repaint();
    });
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// A library sound: its folder, what it's called, the FM-1 sound it was made from, and when.
pub struct Entry {
    pub dir: std::path::PathBuf,
    pub label: String,
    pub fm1_sound: String,
    pub when: std::time::SystemTime,
    v: serde_json::Value,
}

/// Every library sound, newest first.
pub fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = folder().and_then(|d| std::fs::read_dir(d).ok()).map(|r| r.flatten().filter_map(|e| {
        let j = e.path().join("unleash.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&j).ok()?).ok()?;
        let fm1_sound = v["fm1_sound"].as_str().unwrap_or("").to_string();
        let label = v["label"].as_str().map(|l| l.to_string()).unwrap_or_else(|| format!("{} ({})", fm1_sound, v["matched"].as_str().unwrap_or("")));
        Some(Entry { dir: e.path(), label, fm1_sound, when: std::fs::metadata(&j).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), v })
    }).collect()).unwrap_or_default();
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

/// A FLAC or WAV note.
fn read_note(path: &std::path::Path) -> Option<crate::sampler::Sample> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac")) {
        let mut r = claxon::FlacReader::open(path).ok()?;
        let info = r.streaminfo();
        let (ch, scale) = (info.channels as usize, 1.0 / (1u64 << (info.bits_per_sample - 1)) as f32);
        let all: Vec<f32> = r.samples().filter_map(|x| x.ok()).map(|x| x as f32 * scale).collect();
        let (l, rr): (Vec<f32>, Vec<f32>) = if ch >= 2 { all.chunks_exact(ch).map(|f| (f[0], f[1])).unzip() } else { (all.clone(), all) };
        Some(crate::sampler::Sample { l, r: rr, rate: info.sample_rate as f32 })
    } else {
        crate::sampler::read_wav(path).ok()
    }
}

fn zones_of(e: &Entry) -> Vec<(u8, std::sync::Arc<crate::sampler::Sample>)> {
    e.v["after"].as_array().map(|a| a.iter().filter_map(|z| {
        let n = z[0].as_u64()? as u8;
        Some((n, std::sync::Arc::new(read_note(&e.dir.join(z[1].as_str()?))?)))
    }).collect()).unwrap_or_default()
}

/// The library sound to play for the FM-1 sound `name`: the picked one if it was made from this sound, else the
/// newest made from it. Its notes, (note, after).
pub fn load(name: &str) -> Option<Vec<(u8, std::sync::Arc<crate::sampler::Sample>)>> {
    let all = entries();
    let pick = PICK.lock().unwrap().clone();
    let e = all.iter().find(|e| Some(&e.dir) == pick.as_ref() && same(&e.fm1_sound, name)).or_else(|| all.iter().find(|e| same(&e.fm1_sound, name)))?;
    let z = zones_of(e);
    (!z.is_empty()).then_some(z)
}

struct PVoice {
    note: u8,
    zone: usize,
    pos: f64,
    step: f64,
    env: f32,
    gain: f32,
    released: bool,
}

/// Plays the library's hi-res version of the FM-1's sound now (rich::FM1_SOUND); none: says so (MISSING) and is quiet.
pub struct Player {
    loaded_for: Option<String>,
    loaded_pick: Option<std::path::PathBuf>,
    zones: Vec<(u8, std::sync::Arc<crate::sampler::Sample>)>,
    voices: Vec<PVoice>,
    rate: f32,
}

impl Player {
    pub fn new(rate: f32) -> Player {
        Player { loaded_for: None, loaded_pick: None, zones: Vec::new(), voices: Vec::new(), rate }
    }

    fn follow(&mut self) {
        let now = crate::rich::FM1_SOUND.lock().unwrap().clone();
        let pick = PICK.lock().unwrap().clone();
        if self.loaded_for.as_deref() == Some(now.as_str()) && self.loaded_pick == pick && !self.zones.is_empty() {
            return;
        }
        self.zones = load(&now).unwrap_or_default();
        self.loaded_for = Some(now.clone());
        self.loaded_pick = pick;
        *MISSING.lock().unwrap() = if self.zones.is_empty() { Some(if now.trim().is_empty() { "this sound".into() } else { now }) } else { None };
    }

    pub fn note_on(&mut self, note: u8, vel: u8) {
        self.follow();
        let Some(zi) = (0..self.zones.len()).min_by_key(|&i| (self.zones[i].0 as i32 - note as i32).abs()) else { return };
        for v in self.voices.iter_mut().filter(|v| v.note == note) {
            v.released = true;
        }
        if self.voices.len() >= 32 {
            self.voices.remove(0);
        }
        let z = &self.zones[zi];
        let step = 2f64.powf((note as f64 - z.0 as f64) / 12.0) * z.1.rate as f64 / self.rate as f64;
        self.voices.push(PVoice { note, zone: zi, pos: 0.0, step, env: 0.0, gain: (vel as f32 / 100.0).min(1.27), released: false });
    }

    pub fn note_off(&mut self, note: u8) {
        self.voices.iter_mut().filter(|v| v.note == note).for_each(|v| v.released = true);
    }

    pub fn all_off(&mut self) {
        self.voices.iter_mut().for_each(|v| v.released = true);
    }

    /// Added into `out` (mono), times `g`.
    pub fn render(&mut self, out: &mut [f32], g: f32) {
        let attack = 1.0 / (0.002 * self.rate);
        let fade = 0.001f32.powf(1.0 / (0.25 * self.rate));
        let zones = &self.zones;
        self.voices.retain_mut(|v| {
            let Some(z) = zones.get(v.zone) else { return false };
            let (l, r) = (&z.1.l, &z.1.r);
            let last = l.len().saturating_sub(1);
            for o in out.iter_mut() {
                let p = v.pos as usize;
                if p >= last {
                    return false;
                }
                if v.released {
                    v.env *= fade;
                    if v.env < 0.0005 {
                        return false;
                    }
                } else if v.env < 1.0 {
                    v.env = (v.env + attack).min(1.0);
                }
                let f = (v.pos - p as f64) as f32;
                let a = 0.5 * (l[p] + r[p]);
                let b = 0.5 * (l[p + 1] + r[p + 1]);
                *o += (a + (b - a) * f) * v.env * v.gain * g;
                v.pos += v.step;
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f0: f32, harmonics: usize, roll: f32, rate: f32, secs: f32, decay: f32) -> Vec<f32> {
        let n = (rate * secs) as usize;
        let mut v = vec![0.0; n];
        for i in (rate * 0.1) as usize..n {
            let t = i as f32 / rate - 0.1;
            let env = (-decay * t).exp();
            v[i] = (1..=harmonics).map(|k| (2.0 * PI * f0 * k as f32 * t).sin() / (k as f32).powf(roll)).sum::<f32>() * env * 0.2;
        }
        v
    }

    #[test]
    fn pack_paths_stay_inside() {
        assert_eq!(pack_path_ok("SLOOP AIK GRAND/unleash.json"), Some(("SLOOP AIK GRAND".into(), "unleash.json".into())));
        assert!(pack_path_ok("SLOOP AIK GRAND/C4 after.flac").is_some());
        assert!(pack_path_ok("../x/unleash.json").is_none());
        assert!(pack_path_ok("a/b/c.flac").is_none());
        assert!(pack_path_ok("a/evil.sh").is_none());
        assert!(pack_path_ok(".hidden/unleash.json").is_none());
    }

    #[test]
    fn fft_round_trip() {
        let x: Vec<f32> = (0..1024).map(|i| ((i * 7) % 13) as f32 - 6.0).collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; 1024]);
        fft(&mut re, &mut im, false);
        fft(&mut re, &mut im, true);
        assert!(re.iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn cutoff_finds_the_top() {
        let rate = 48000.0;
        let x = tone(261.6, 20, 1.5, rate, 1.0, 1.0); // harmonics to ~5.2 kHz
        let fc = cutoff(&x, rate);
        assert!(fc > 4500.0 && fc < 6500.0, "{fc}");
    }

    #[test]
    fn clean_removes_the_junk() {
        let rate = 48000.0;
        let mut x = tone(261.6, 10, 1.0, rate, 1.0, 0.5);
        for (i, v) in x.iter_mut().enumerate() {
            *v += 0.05 * (2.0 * PI * 14000.0 * i as f32 / rate).sin();
        }
        let c = clean(&x, rate, 6000.0);
        let b = bands(&c, rate);
        assert!(b[31] < -60.0 && b[29] < -60.0, "{:?}", &b[26..]);
    }

    #[test]
    fn closer_tone_is_closer() {
        let rate = 48000.0;
        let a = tone(261.6, 20, 1.5, rate, 2.5, 1.5);
        let near = tone(261.6, 20, 1.4, rate, 2.5, 1.2);
        let far = tone(261.6, 3, 0.2, rate, 2.5, 0.0);
        assert!(distance(&a, &near, rate, 6000.0) < distance(&a, &far, rate, 6000.0));
    }

    #[test]
    fn tuned_takes_the_fm1_tone_and_peak() {
        let rate = 48000.0;
        let fm1 = tone(261.6, 20, 1.6, rate, 2.5, 2.5);
        let other = tone(261.6, 40, 0.8, rate, 2.5, 0.8); // brighter, longer
        let (l, r) = tuned(&fm1, &fm1, &other, &other, rate, 6000.0);
        assert_eq!(l.len(), fm1.len());
        let pk = |v: &[f32]| v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((pk(&l) - pk(&fm1)).abs() < 1e-3);
        // its tone below the cutoff is near the FM-1's, not the brighter one's
        let (bt, bf, bo) = (bands(&l, rate), bands(&fm1, rate), bands(&other, rate));
        let d = |x: &[f32], y: &[f32]| rms_diff(&x[8..24], &y[8..24]);
        assert!(d(&bt, &bf) < d(&bo, &bf), "{} {}", d(&bt, &bf), d(&bo, &bf));
        // and it rings longer than the FM-1 note (the match's own decay)
        let tail = |v: &[f32]| v[(rate * 1.8) as usize..(rate * 2.0) as usize].iter().map(|x| x * x).sum::<f32>();
        assert!(tail(&l) > tail(&fm1));
        let _ = r;
    }

    #[test]
    #[ignore]
    fn real_fm1_piano() {
        let home = std::env::var("HOME").unwrap();
        let s = crate::sampler::read_wav(std::path::Path::new(&format!("{home}/claude-apps/unleash/fm1_60.wav"))).unwrap();
        let m: Vec<f32> = s.l.iter().zip(&s.r).map(|(a, b)| 0.5 * (a + b)).collect();
        let t0 = std::time::Instant::now();
        let r = rank(&m, 60, 100, 2.0, 2.0, s.rate as u32, &|| false);
        println!("rank took {:?}", t0.elapsed());
        for (d, p) in r.iter().take(5) {
            println!("{d:.2} {p} {}", GM[*p as usize]);
        }
        let fc = cutoff(&m, s.rate);
        let (l, rr) = render(r[0].1, 60, 100, 2.0, 2.0, s.rate as u32).unwrap();
        let (ol, or) = tuned(&s.l, &s.r, &l, &rr, s.rate, fc);
        crate::sampler::write_wav(std::path::Path::new(&format!("{home}/claude-apps/unleash/rust_after_60.wav")), &crate::sampler::Sample { l: ol, r: or, rate: s.rate }).unwrap();
        assert_eq!(r[0].1, 0);
    }
}

//! Dog Whistle: a high whistle dogs hear and most grown-ups don't (21 to 22.5 kHz, warbling, in short blasts like
//! a real whistle), out of this computer's sound. A toggle; it turns itself off after 30 s, and plays at a moderate
//! level, for the dogs' ears and the speakers' tweeters. (A real dog whistle goes higher, to 35 kHz or so; a
//! computer's sound stops near half its rate, so this stays under that.)
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::time::{Duration, Instant};

/// Off for now (user, 2026-12-21: to look at later): hidden from the app.
pub const ENABLED: bool = false;

pub const AUTO_OFF: Duration = Duration::from_secs(30);

pub struct Whistle {
    _stream: cpal::Stream,
    pub since: Instant,
}

/// The whistle's sample at time `t` s, at output rate `rate`: a warble between `lo` and `hi`, in blasts (0.6 s on,
/// 0.3 s off) with soft edges.
pub fn sample(t: f64, phase: &mut f64, rate: f64, level: f32) -> f32 {
    let top = (rate * 0.47).min(22500.0);
    let (lo, hi) = (top - 1500.0, top);
    let warble = 0.5 + 0.5 * (2.0 * std::f64::consts::PI * 6.0 * t).sin();
    let f = lo + (hi - lo) * warble;
    *phase = (*phase + f / rate).fract();
    let c = t % 0.9;
    let gate = if c < 0.6 { ((c / 0.02).min(1.0) * ((0.6 - c) / 0.02).min(1.0)) as f32 } else { 0.0 };
    (2.0 * std::f64::consts::PI * *phase).sin() as f32 * gate * level
}

impl Whistle {
    pub fn start() -> Result<Whistle, String> {
        let device = crate::mellotron::output().or_else(|| cpal::default_host().default_output_device()).ok_or("no sound output")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let rate = config.sample_rate().0 as f64;
        if rate < 44100.0 {
            return Err(crate::i18n::trf("this computer's sound runs at {} Hz: too low for a dog whistle", &[&(rate as u32)]));
        }
        let channels = config.channels() as usize;
        let (mut t, mut phase) = (0.0f64, 0.0f64);
        let mut next = move || {
            let s = sample(t, &mut phase, rate, 0.25);
            t += 1.0 / rate;
            s
        };
        let err = |e| eprintln!("dog whistle: {e}");
        let sc: cpal::StreamConfig = config.clone().into();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(&sc, move |d: &mut [f32], _: &_| {
                for f in d.chunks_mut(channels) { let s = next(); f.iter_mut().for_each(|x| *x = s); }
            }, err, None),
            cpal::SampleFormat::I16 => device.build_output_stream(&sc, move |d: &mut [i16], _: &_| {
                for f in d.chunks_mut(channels) { let s = (next() * 32767.0) as i16; f.iter_mut().for_each(|x| *x = s); }
            }, err, None),
            _ => return Err("this computer's sound format isn't supported".into()),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Whistle { _stream: stream, since: Instant::now() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_high_and_moderate() {
        // above 20 kHz at 48 kHz, never louder than its level, and quiet between blasts
        let rate = 48000.0;
        let mut ph = 0.0;
        let v: Vec<f32> = (0..(rate as usize)).map(|i| sample(i as f64 / rate, &mut ph, rate, 0.25)).collect();
        assert!(v.iter().all(|x| x.abs() <= 0.2501));
        assert!(v[(0.75 * rate) as usize].abs() < 1e-6, "silent at 0.75 s, between blasts");
        // count zero crossings in the first blast: about 2 x frequency
        let blast = &v[(0.05 * rate) as usize..(0.55 * rate) as usize];
        let zc = blast.windows(2).filter(|w| w[0].signum() != w[1].signum()).count() as f64 / 0.5 / 2.0;
        assert!(zc > 20000.0 && zc < 23000.0, "{zc} Hz");
    }
}

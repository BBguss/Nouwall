//! What a shader learns about the sound the computer plays: how loud each band of
//! frequencies is, and four levels. The samples themselves never get out, and are
//! not kept longer than the 43 ms one analysis needs.
//!
//! The spectrum follows the analyser of web browsers (and with it Shadertoy):
//! 2048 samples, Blackman window, -100 to -30 dB, smoothed over time.

use std::f32::consts::PI;
use std::time::Instant;

const SIZE: usize = 2048;
/// Texture for a channel: a row with the spectrum, then one that is always flat.
/// Shadertoy has the waveform there, which is a recording, so shaders do not get it.
pub const WIDTH: usize = 512;
/// A waveform without sound.
const FLAT: u8 = 128;
/// Spectrum steps in Hz: 512 of them reach 12 kHz.
const STEP: f32 = 48_000.0 / SIZE as f32;
const MIN_DB: f32 = -100.0;
const MAX_DB: f32 = -30.0;
/// How much of the last analysis stays after 1/60 s.
const SMOOTHING: f32 = 0.8;
/// Ends of the bands for bass, mid and treble in Hz.
const BANDS: [f32; 4] = [20.0, 250.0, 4_000.0, 12_000.0];

#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    /// Bass, mid, treble and all of it, 0 to 1.
    pub levels: [f32; 4],
    /// Two rows of `WIDTH` bytes.
    pub pixels: Vec<u8>,
}

impl Default for Sound {
    fn default() -> Self {
        let mut pixels = vec![0; WIDTH * 2];
        pixels[WIDTH..].fill(FLAT);
        Self { levels: [0.0; 4], pixels }
    }
}

pub struct Analyzer {
    rate: f32,
    /// The latest samples; the oldest is at `at`.
    samples: Vec<f32>,
    at: usize,
    /// Samples since the last analysis.
    fresh: usize,
    /// Smoothed strength of each frequency.
    strength: Vec<f32>,
    last: Instant,
    sound: Sound,
}

impl Analyzer {
    pub fn new(rate: u32, now: Instant) -> Self {
        Self {
            rate: rate.max(1) as f32,
            samples: vec![0.0; SIZE],
            at: 0,
            fresh: 0,
            strength: vec![0.0; SIZE / 2],
            last: now,
            sound: Sound::default(),
        }
    }

    /// Add samples of all channels, one after the other for each moment.
    pub fn push(&mut self, interleaved: &[f32], channels: usize) {
        let channels = channels.max(1);
        for frame in interleaved.chunks_exact(channels) {
            let v = frame.iter().sum::<f32>() / channels as f32;
            self.add(if v.is_finite() { v } else { 0.0 });
        }
    }

    /// `frames` moments without sound.
    pub fn push_silence(&mut self, frames: usize) {
        for _ in 0..frames.min(SIZE) {
            self.add(0.0);
        }
    }

    fn add(&mut self, v: f32) {
        self.samples[self.at] = v;
        self.at = (self.at + 1) % SIZE;
        self.fresh += 1;
    }

    /// Analyse what came in since the last call. False when the result is the same.
    pub fn update(&mut self, now: Instant) -> bool {
        let passed = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        if std::mem::take(&mut self.fresh) == 0 {
            // Windows sends nothing at all while nothing plays.
            self.push_silence((passed * self.rate) as usize);
            self.fresh = 0;
        }
        let wave: Vec<f32> = (0..SIZE).map(|i| self.samples[(self.at + i) % SIZE]).collect();
        let keep = SMOOTHING.powf(passed * 60.0);
        for (s, new) in self.strength.iter_mut().zip(spectrum(&wave)) {
            *s = *s * keep + new * (1.0 - keep);
        }
        let sound = self.describe();
        let changed = sound != self.sound;
        self.sound = sound;
        changed
    }

    pub fn sound(&self) -> &Sound {
        &self.sound
    }

    pub fn is_silent(&self) -> bool {
        self.sound == Sound::default()
    }

    /// Strength at a frequency, 0 to 1.
    fn at(&self, hz: f32) -> f32 {
        let i = hz * SIZE as f32 / self.rate;
        let get = |i: usize| self.strength.get(i).copied().unwrap_or(0.0);
        let v = get(i as usize) * (1.0 - i.fract()) + get(i as usize + 1) * i.fract();
        ((20.0 * v.max(1e-9).log10() - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0)
    }

    fn describe(&self) -> Sound {
        let spectrum: Vec<f32> = (0..WIDTH).map(|i| self.at(i as f32 * STEP)).collect();
        let level = |from: f32, to: f32| {
            let band = &spectrum[(from / STEP).ceil() as usize..((to / STEP) as usize).min(WIDTH)];
            band.iter().sum::<f32>() / band.len() as f32
        };
        let [a, b, c, d] = BANDS;
        let (bass, mid, treble) = (level(a, b), level(b, c), level(c, d));
        let loudness = (bass + mid + treble) / 3.0;
        let mut pixels: Vec<u8> = spectrum.iter().map(|v| (v * 255.0) as u8).collect();
        pixels.resize(WIDTH * 2, FLAT);
        Sound { levels: [bass, mid, treble, loudness], pixels }
    }
}

/// Strength of each frequency from 0 to half the sample rate.
fn spectrum(wave: &[f32]) -> Vec<f32> {
    let window = |i: usize| {
        let x = 2.0 * PI * i as f32 / SIZE as f32;
        0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos()
    };
    let mut re: Vec<f32> = wave.iter().enumerate().map(|(i, v)| v * window(i)).collect();
    let mut im = vec![0.0; SIZE];
    fft(&mut re, &mut im);
    (0..SIZE / 2).map(|i| re[i].hypot(im[i]) / SIZE as f32).collect()
}

/// Fast Fourier transform in place. The length must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    for i in 1..n {
        let j = i.reverse_bits() >> (usize::BITS - n.trailing_zeros());
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        for k in 0..half {
            let (sin, cos) = (-PI * k as f32 / half as f32).sin_cos();
            for a in (k..n).step_by(half * 2) {
                let b = a + half;
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const FRAME: Duration = Duration::from_micros(16_667);

    fn tone(hz: f32, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames).map(|i| 0.5 * (2.0 * PI * hz * i as f32 / rate as f32).sin()).collect()
    }

    /// Play a tone for half a second.
    fn heard(hz: f32, rate: u32) -> (Analyzer, Instant) {
        let mut now = Instant::now();
        let mut a = Analyzer::new(rate, now);
        for part in tone(hz, rate, rate as usize / 2).chunks(rate as usize / 60) {
            now += FRAME;
            a.push(part, 1);
            a.update(now);
        }
        (a, now)
    }

    fn peak(a: &Analyzer) -> usize {
        (0..WIDTH).max_by_key(|i| a.sound().pixels[*i]).unwrap()
    }

    #[test]
    fn fft_finds_one_wave() {
        let n = 16;
        let mut re: Vec<f32> = (0..n).map(|i| (2.0 * PI * 3.0 * i as f32 / n as f32).cos()).collect();
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        for i in 0..n {
            let expected = if i == 3 || i == n - 3 { n as f32 / 2.0 } else { 0.0 };
            assert!((re[i].hypot(im[i]) - expected).abs() < 1e-4, "{i}");
        }
    }

    #[test]
    fn a_tone_is_at_its_place_at_every_sample_rate() {
        for rate in [44_100, 48_000, 96_000] {
            let p = peak(&heard(3_000.0, rate).0);
            assert!((125..=131).contains(&p), "{rate}: {p}");
        }
    }

    #[test]
    fn levels_tell_bass_from_treble() {
        let [bass, mid, treble, all] = heard(100.0, 48_000).0.sound().levels;
        assert!(bass > 0.4 && bass > 3.0 * mid && bass > 3.0 * treble, "{bass} {mid} {treble}");
        assert!(all > 0.1 && all < bass);
        // Never the sound itself.
        assert!(heard(100.0, 48_000).0.sound().pixels[WIDTH..].iter().all(|p| *p == FLAT));
        let [bass, _, treble, _] = heard(8_000.0, 48_000).0.sound().levels;
        assert!(treble > bass);
    }

    #[test]
    fn silence_settles_and_then_changes_nothing() {
        let (mut a, mut now) = heard(440.0, 48_000);
        assert!(!a.is_silent());
        let mut last_change = 0;
        for i in 0..240 {
            now += FRAME;
            if a.update(now) {
                last_change = i;
            }
        }
        assert!(a.is_silent() && last_change < 120, "{last_change}");
    }

    #[test]
    fn channels_are_mixed_and_odd_values_ignored() {
        let now = Instant::now();
        let mut a = Analyzer::new(48_000, now);
        // Left and right cancel each other out.
        let stereo: Vec<f32> = tone(500.0, 48_000, 4096).iter().flat_map(|v| [*v, -*v]).collect();
        a.push(&stereo, 2);
        a.push(&[f32::NAN, f32::INFINITY], 2);
        assert!(!a.update(now + FRAME) && a.is_silent());
        assert_eq!(a.sound().pixels.len(), WIDTH * 2);
    }
}

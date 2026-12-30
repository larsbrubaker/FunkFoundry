//! What moves by itself between messages: pads cooling down, ripples, sparks and the spectrum.

use super::panel;
use super::pen::Area;
use std::f32::consts::{PI, TAU};

pub const BANDS: usize = 64;
const WINDOW: usize = 2048;
const MAX_SPARKS: usize = 160;

pub struct Ripple {
    pub from: Area,
    pub pad: usize,
    pub age: f32,
    pub force: f32,
}

pub struct Spark {
    pub at: (f64, f64),
    speed: (f64, f64),
    pub pad: usize,
    pub life: f32,
    pub size: f64,
}

pub struct Motion {
    /// How brightly each pad still glows, 0 to 1.
    pub glow: [f32; 64],
    pub ripples: Vec<Ripple>,
    pub sparks: Vec<Spark>,
    /// The newest output samples, oldest first.
    pub wave: Vec<f32>,
    pub bands: [f32; BANDS],
    /// How hard the low end is pushing, for the core of the visualizer.
    pub thump: f32,
    seed: u32,
}

impl Motion {
    pub fn new() -> Self {
        Self {
            glow: [0.0; 64],
            ripples: Vec::new(),
            sparks: Vec::new(),
            wave: vec![0.0; WINDOW],
            bands: [0.0; BANDS],
            thump: 0.0,
            seed: 7,
        }
    }

    fn random(&mut self) -> f64 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed >> 8) as f64 / (1u32 << 24) as f64
    }

    pub fn strike(&mut self, pad: usize, velocity: u8, bank: usize) {
        let force = velocity as f32 / 127.0;
        self.glow[pad] = 0.35 + 0.65 * force;
        if pad / 16 != bank {
            return;
        }
        let from = panel::pad(pad % 16);
        self.ripples.push(Ripple {
            from,
            pad,
            age: 0.0,
            force,
        });
        let center = from.center();
        for _ in 0..(4.0 + force * 14.0) as usize {
            if self.sparks.len() >= MAX_SPARKS {
                break;
            }
            let angle = self.random() * std::f64::consts::TAU;
            let speed = (120.0 + 420.0 * self.random()) * (0.4 + force as f64);
            let (sin, cos) = angle.sin_cos();
            let size = 1.2 + self.random() * 2.4;
            let life = 0.6 + 0.4 * self.random() as f32;
            self.sparks.push(Spark {
                at: (center.0 + cos * 40.0, center.1 + sin * 40.0),
                speed: (cos * speed, sin * speed),
                pad,
                life,
                size,
            });
        }
    }

    pub fn hear(&mut self, samples: impl Iterator<Item = f32>) {
        self.wave.extend(samples);
        let extra = self.wave.len() - WINDOW;
        self.wave.drain(..extra);
    }

    pub fn advance(&mut self, dt: f32) {
        for glow in &mut self.glow {
            *glow *= (-dt * 5.0).exp();
        }
        for ripple in &mut self.ripples {
            ripple.age += dt * 2.2;
        }
        self.ripples.retain(|r| r.age < 1.0);
        for spark in &mut self.sparks {
            let drag = (-dt as f64 * 3.0).exp();
            spark.speed = (
                spark.speed.0 * drag,
                spark.speed.1 * drag + 260.0 * dt as f64,
            );
            spark.at.0 += spark.speed.0 * dt as f64;
            spark.at.1 += spark.speed.1 * dt as f64;
            spark.life -= dt * 1.5;
        }
        self.sparks.retain(|s| s.life > 0.0);

        let spectrum = spectrum(&self.wave);
        let fall = (-dt * 7.0).exp();
        for (band, new) in self.bands.iter_mut().zip(spectrum) {
            *band = new.max(*band * fall);
        }
        let low = self.bands[..10].iter().sum::<f32>() / 10.0;
        self.thump += (low - self.thump) * (1.0 - (-dt * 25.0).exp());
    }

    /// Whether another frame would look different.
    pub fn moving(&self) -> bool {
        !self.ripples.is_empty()
            || !self.sparks.is_empty()
            || self.glow.iter().chain(&self.bands).any(|g| *g > 0.01)
    }
}

/// Loudness from 0 to 1 in bands evenly spaced by pitch, 40 Hz to 14 kHz at a 48 kHz rate.
fn spectrum(wave: &[f32]) -> [f32; BANDS] {
    let mut re: Vec<f32> = wave
        .iter()
        .enumerate()
        .map(|(i, s)| s * (0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos()))
        .collect();
    let mut im = vec![0.0; WINDOW];
    fft(&mut re, &mut im);
    let bin = |t: f32| 40.0 * 350f32.powf(t) / 48_000.0 * WINDOW as f32;
    std::array::from_fn(|i| {
        let from = bin(i as f32 / BANDS as f32) as usize;
        let to = (bin((i + 1) as f32 / BANDS as f32) as usize).max(from + 1);
        let loudest = (from.max(1)..to.max(2))
            .map(|k| re[k].hypot(im[k]))
            .fold(0.0, f32::max);
        let db = 20.0 * (loudest / (WINDOW as f32 / 4.0) + 1e-9).log10();
        // Highs carry less energy; the tilt lets them reach as far as the lows.
        ((db + 62.0 + 14.0 * i as f32 / BANDS as f32) / 58.0).clamp(0.0, 1.0)
    })
}

/// In-place radix-2 transform; the length must be a power of two.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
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
                let (r, i) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - r, im[a] - i);
                (re[a], im[a]) = (re[a] + r, im[a] + i);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_shows_in_its_own_band() {
        let tone = |hz: f32| -> Vec<f32> {
            (0..WINDOW)
                .map(|i| 0.5 * (TAU * hz * i as f32 / 48_000.0).sin())
                .collect()
        };
        for hz in [100.0f32, 1000.0, 8000.0] {
            let bands = spectrum(&tone(hz));
            let loudest = (0..BANDS)
                .max_by(|a, b| bands[*a].total_cmp(&bands[*b]))
                .unwrap();
            let expected = (hz / 40.0).ln() / 350f32.ln() * BANDS as f32;
            assert!(
                (loudest as f32 - expected).abs() < 3.0,
                "{hz} Hz in band {loudest}"
            );
        }
    }

    #[test]
    fn everything_settles() {
        let mut motion = Motion::new();
        motion.strike(3, 127, 0);
        assert!(motion.moving());
        (0..300).for_each(|_| motion.advance(1.0 / 60.0));
        assert!(!motion.moving());
    }
}

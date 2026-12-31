//! One sounding note. A voice is a fixed-size value, so starting one is a copy into its slot.

use super::effects::Svf;
use super::kit::{Drum, Sound, Tone, Wave};
use crate::sample::{Cut, Sample};
use std::f32::consts::TAU;

/// The 808's six hi-hat oscillators, in Hz.
const METAL: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
/// Quieter than this a voice is over.
const FLOOR: f32 = 0.0003;
const CLAP_GAP: f32 = 0.011;
/// Seconds for a sounding note to go most of the way to a new tuning.
const GLIDE: f32 = 0.03;

#[derive(Clone, Copy, Debug)]
pub struct Voice {
    pub pad: u8,
    pub choke: u8,
    pub pressure: f32,
    sound: Sound,
    rate: f32,
    age: u32,
    /// Frames until a loop note lets go by itself.
    hold: Option<u32>,
    gain: [f32; 2],
    /// In Hz, as tuned now and with the TUNE knob in the middle.
    pitch: f32,
    untuned: f32,
    /// Semitones, on its way to where the knob is.
    tune: f32,
    phases: [f32; 6],
    /// Frames into a sample.
    place: f64,
    /// Falling levels. Drum: body, noise, metal, pitch drop. Tone: loudness, brightness.
    envelopes: [f32; 4],
    falls: [f32; 4],
    /// Fades the end of a released or choked voice.
    fade: f32,
    fade_by: f32,
    held: bool,
    smooth_pressure: f32,
    seed: u32,
    high_pass: Svf,
    low_pass: Svf,
}

/// The factor a level is multiplied by each frame to fall 60 dB in `seconds`.
fn fall(seconds: f32, rate: f32) -> f32 {
    (-6.9078 / (seconds.max(0.001) * rate)).exp()
}

/// A band-limiting correction at a waveform's jump (PolyBLEP), against aliasing.
fn blep(phase: f32, step: f32) -> f32 {
    if phase < step {
        let t = phase / step;
        t + t - t * t - 1.0
    } else if phase > 1.0 - step {
        let t = (phase - 1.0) / step;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

fn saw(phase: f32, step: f32) -> f32 {
    2.0 * phase - 1.0 - blep(phase, step)
}

fn square(phase: f32, step: f32) -> f32 {
    let naive = if phase < 0.5 { 1.0 } else { -1.0 };
    naive + blep(phase, step) - blep((phase + 0.5).fract(), step)
}

fn turn(phase: &mut f32, step: f32) -> f32 {
    *phase = (*phase + step).fract();
    *phase
}

/// Between the middle two of four samples, on a smooth curve through all (Catmull-Rom).
fn curve([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let bend = 2.0 * a - 5.0 * b + 4.0 * c - d;
    let twist = 3.0 * (b - c) + d - a;
    b + 0.5 * t * (c - a + t * (bend + t * twist))
}

impl Voice {
    pub fn silent() -> Self {
        let sound = super::kit::sound(0, 0);
        Self {
            envelopes: [0.0; 4],
            ..Self::start(0, sound, 0, 0.0, 1.0, None, 48_000.0, 1)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        pad: u8,
        sound: Sound,
        velocity: u8,
        tune: f32,
        length: f32,
        hold: Option<f32>,
        rate: f32,
        seed: u32,
    ) -> Self {
        let v = velocity as f32 / 127.0;
        let mut voice = Self {
            pad,
            choke: 0,
            pressure: 0.0,
            sound,
            rate,
            age: 0,
            hold: None,
            gain: [0.0; 2],
            pitch: 0.0,
            untuned: 0.0,
            tune,
            phases: [0.0; 6],
            place: 0.0,
            envelopes: [0.0; 4],
            falls: [1.0; 4],
            fade: 1.0,
            fade_by: 1.0,
            held: true,
            smooth_pressure: 0.0,
            seed,
            high_pass: Svf::default(),
            low_pass: Svf::default(),
        };
        let (loudness, pan) = match sound {
            Sound::Drum(d) => {
                voice.choke = d.choke;
                voice.untuned = d.freq;
                voice.envelopes = [d.body, d.noise, d.metal, 1.0];
                voice.falls = [
                    fall(d.body_time * length, rate),
                    fall(d.noise_time * length, rate),
                    fall(d.metal_time * length, rate),
                    fall(d.drop_time * 2.0, rate),
                ];
                // Struck softly, a drum is duller as well as quieter.
                voice.high_pass.tune(d.high_pass, 0.15, rate);
                voice
                    .low_pass
                    .tune(d.low_pass * (0.45 + 0.55 * v), 0.1, rate);
                (0.9 * v.powf(1.5), d.pan)
            }
            Sound::Tone(t) => {
                voice.untuned = 440.0 * 2f32.powf((t.note as f32 - 69.0) / 12.0);
                voice.envelopes = [1.0, 0.35 + 0.65 * v, 0.0, 0.0];
                voice.falls = [
                    fall(t.decay * length, rate),
                    fall(t.decay * 0.6, rate),
                    1.0,
                    1.0,
                ];
                voice.hold = hold.map(|seconds| (seconds * rate) as u32);
                (
                    t.gain * v.powf(1.1),
                    if t.sub > 0.0 {
                        0.0
                    } else {
                        (t.note as f32 - 72.0) / 60.0
                    },
                )
            }
            Sound::Sample(cut) => {
                // Its pitch is how fast it is played.
                voice.untuned = cut.rate / rate;
                voice.place = cut.start as f64;
                voice.envelopes = [1.0, 0.0, 0.0, 0.0];
                voice.hold = hold
                    .filter(|_| cut.held)
                    .map(|seconds| (seconds * rate) as u32);
                (cut.level * v.powf(1.5), 0.0)
            }
        };
        voice.pitch = voice.untuned * 2f32.powf(tune / 12.0);
        voice.gain = [
            loudness * (1.0 - pan).min(1.0),
            loudness * (1.0 + pan).min(1.0),
        ];
        voice
    }

    /// How loud the voice still is, for choosing which to replace.
    pub fn level(&self) -> f32 {
        let loudest = match self.sound {
            Sound::Drum(_) => self.envelopes[0]
                .max(self.envelopes[1])
                .max(self.envelopes[2]),
            Sound::Tone(_) | Sound::Sample(_) => self.envelopes[0],
        };
        loudest * self.fade * self.gain[0].max(self.gain[1])
    }

    pub fn active(&self) -> bool {
        self.level() > FLOOR
    }

    /// Lets a tone go. Drums ring on: a pad is let go long before its cymbal ends.
    pub fn release(&mut self) {
        let seconds = match self.sound {
            Sound::Tone(t) => t.release * 2.0,
            Sound::Sample(cut) if cut.held => 0.08,
            _ => return,
        };
        if std::mem::take(&mut self.held) {
            self.fade_by = fall(seconds, self.rate);
        }
    }

    /// Makes way for the same pad struck again.
    pub fn give_way(&mut self) {
        match self.sound {
            Sound::Sample(_) => self.choke_off(),
            _ => self.release(),
        }
    }

    pub fn choke_off(&mut self) {
        self.fade_by = fall(0.03, self.rate);
    }

    /// Which recording it plays.
    pub fn sample(&self) -> Option<u32> {
        match self.sound {
            Sound::Sample(cut) => Some(cut.id),
            _ => None,
        }
    }

    /// Adds the voice to `out`, sliding to `tune` semitones if the knob was turned. `sample` is
    /// the recording it plays, if it does and that is still there.
    pub fn render(&mut self, out: &mut [[f32; 2]], level: f32, tune: f32, sample: Option<&Sample>) {
        if self.tune != tune {
            let left = tune - self.tune;
            let share = (out.len() as f32 / (GLIDE * self.rate)).min(1.0);
            self.tune = if left.abs() < 0.001 {
                tune
            } else {
                self.tune + left * share
            };
            self.pitch = self.untuned * 2f32.powf(self.tune / 12.0);
        }
        self.smooth_pressure += (self.pressure - self.smooth_pressure) * 0.08;
        match self.sound {
            Sound::Drum(d) => self.drum(d, out, level),
            Sound::Tone(t) => self.tone(t, out, level),
            Sound::Sample(cut) => match sample {
                Some(sample) => self.recorded(cut, sample, out, level),
                None => self.envelopes[0] = 0.0,
            },
        }
    }

    fn noise(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as i32 as f32 / i32::MAX as f32
    }

    fn add(&mut self, frame: &mut [f32; 2], sample: f32, level: f32) {
        // Half a millisecond of fade-in, or a note that starts off zero clicks.
        let start = (self.age as f32 / (self.rate * 0.0005)).min(1.0);
        let sample = sample * self.fade * level * start;
        frame[0] += sample * self.gain[0];
        frame[1] += sample * self.gain[1];
        self.fade *= self.fade_by;
        self.age += 1;
    }

    fn drum(&mut self, d: Drum, out: &mut [[f32; 2]], level: f32) {
        let step = 1.0 / self.rate;
        for frame in out {
            let mut sample = 0.0;
            if self.envelopes[0] > FLOOR {
                let pitch = self.pitch * (1.0 + (d.drop - 1.0) * self.envelopes[3]);
                let sine = (turn(&mut self.phases[0], pitch * step) * TAU).sin();
                sample += (sine + d.grit * ((sine * 3.0).tanh() - sine)) * self.envelopes[0];
            }
            let mut bright = 0.0;
            if self.envelopes[1] > FLOOR {
                let time = self.age as f32 * step;
                let burst = (time / CLAP_GAP) as u32;
                // Each clap but the last is cut short; the last rings.
                let clap = if burst + 1 < d.claps as u32 {
                    (-(time % CLAP_GAP) * 260.0).exp()
                } else {
                    1.0
                };
                bright += self.noise() * self.envelopes[1] * clap;
            }
            if self.envelopes[2] > FLOOR {
                let bend = d.metal_pitch * self.pitch / d.freq * step;
                let mut sum = 0.0;
                for (phase, hz) in self.phases.iter_mut().zip(METAL) {
                    // Hats sit far above these pitches: it is the squares' upper harmonics that sing.
                    let step = hz * bend;
                    sum += square(turn(phase, step), step);
                }
                bright += sum / 3.5 * self.envelopes[2];
            }
            if d.noise > 0.0 || d.metal > 0.0 {
                let trimmed = self.high_pass.run(bright).high;
                sample += self.low_pass.run(trimmed).low;
            }
            for (envelope, fall) in self.envelopes.iter_mut().zip(self.falls) {
                *envelope *= fall;
            }
            self.add(frame, sample, level);
        }
    }

    fn tone(&mut self, t: Tone, out: &mut [[f32; 2]], level: f32) {
        // Pressing on a held pad opens the sound and adds vibrato.
        let press = self.smooth_pressure;
        let seconds = self.age as f32 / self.rate;
        let vibrato = 1.0 + 0.006 * press * (seconds * 5.5 * TAU).sin();
        let step = self.pitch * vibrato / self.rate;
        let bright = self.envelopes[1] + press * 0.7;
        if matches!(t.wave, Wave::Saw | Wave::Square) {
            let cutoff = self.pitch * 2f32.powf(0.6 + t.bright * bright);
            self.low_pass.tune(cutoff, 0.35, self.rate);
        }
        for frame in out {
            let body = match t.wave {
                Wave::Saw | Wave::Square => {
                    let wave = if t.wave == Wave::Saw { saw } else { square };
                    let (low, high) = (step * 0.9965, step * 1.0035);
                    let a = wave(turn(&mut self.phases[0], low), low);
                    let b = wave(turn(&mut self.phases[1], high), high);
                    let sub = (turn(&mut self.phases[2], step) * TAU).sin();
                    self.low_pass.run((a + b) * 0.45).low + sub * t.sub
                }
                Wave::ElectricPiano => {
                    let tine = (turn(&mut self.phases[1], step * 14.0) * TAU).sin();
                    let own = (turn(&mut self.phases[2], step) * TAU).sin();
                    let index = own * t.bright * bright + tine * 0.25 * self.envelopes[1].powi(4);
                    (turn(&mut self.phases[0], step) * TAU + index).sin()
                }
                Wave::Bell => {
                    let odd = (turn(&mut self.phases[1], step * 3.51) * TAU).sin();
                    (turn(&mut self.phases[0], step) * TAU + odd * t.bright * bright).sin()
                }
            };
            self.envelopes[0] = t.sustain + (self.envelopes[0] - t.sustain) * self.falls[0];
            self.envelopes[1] *= self.falls[1];
            let loudness = self.envelopes[0];
            self.add(frame, body * loudness, level);
            self.count_down();
        }
    }

    /// Lets go of a loop note whose time is up.
    fn count_down(&mut self) {
        if let Some(left) = &mut self.hold {
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.hold = None;
                self.release();
            }
        }
    }

    fn recorded(&mut self, cut: Cut, sample: &Sample, out: &mut [[f32; 2]], level: f32) {
        // Two milliseconds of fade-out: a trimmed sound seldom ends at zero.
        let fade = (self.rate * 0.002 * self.pitch).max(1.0);
        for frame in out {
            let whole = self.place as usize;
            if whole >= cut.end {
                self.envelopes[0] = 0.0;
                return;
            }
            let part = self.place.fract() as f32;
            let at = |i: usize| sample.frames.get(i).copied().unwrap_or_default();
            let around = [
                at(whole.saturating_sub(1)),
                at(whole),
                at(whole + 1),
                at(whole + 2),
            ];
            let end = ((cut.end as f64 - self.place) as f32 / fade).min(1.0);
            let start = (self.age as f32 / (self.rate * 0.0005)).min(1.0);
            let loud = self.fade * level * end * start;
            for side in 0..2 {
                frame[side] += curve(around.map(|f| f[side]), part) * loud * self.gain[side];
            }
            self.fade *= self.fade_by;
            self.age += 1;
            self.place += self.pitch as f64;
            self.count_down();
        }
    }
}

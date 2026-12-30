//! What the knobs do to the whole mix: a filter that is low-pass left of centre and high-pass
//! right of it, drive, a dotted-eighth stereo delay and a reverb.

/// A state-variable filter (trapezoidal, so it stays stable while its cutoff moves).
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    g: f32,
    k: f32,
    a1: f32,
    s1: f32,
    s2: f32,
}

pub struct Bands {
    pub low: f32,
    pub band: f32,
    pub high: f32,
}

impl Svf {
    /// `resonance` is 0 (none) to 1 (about to ring by itself).
    pub fn tune(&mut self, cutoff: f32, resonance: f32, rate: f32) {
        let cutoff = cutoff.clamp(16.0, rate * 0.45);
        self.g = (std::f32::consts::PI * cutoff / rate).tan();
        self.k = 2.0 - 1.9 * resonance.clamp(0.0, 1.0);
        self.a1 = 1.0 / (1.0 + self.g * (self.g + self.k));
    }

    pub fn run(&mut self, input: f32) -> Bands {
        let high = (input - (self.g + self.k) * self.s1 - self.s2) * self.a1;
        let band = self.g * high + self.s1;
        let low = self.g * band + self.s2;
        self.s1 = self.g * high + band;
        self.s2 = self.g * band + low;
        Bands { low, band, high }
    }
}

/// Linear for quiet sounds, and never past 1.
pub fn soft_clip(x: f32) -> f32 {
    x.tanh()
}

struct Line {
    buffer: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            at: 0,
        }
    }

    fn oldest(&self) -> f32 {
        self.buffer[self.at]
    }

    fn push(&mut self, value: f32) {
        self.buffer[self.at] = value;
        self.at = (self.at + 1) % self.buffer.len();
    }

    fn read(&self, samples_ago: f32) -> f32 {
        let length = self.buffer.len();
        let ago = samples_ago.clamp(1.0, length as f32 - 2.0);
        let whole = ago as usize;
        let near = self.buffer[(self.at + length - whole) % length];
        let far = self.buffer[(self.at + length - whole - 1) % length];
        near + (far - near) * ago.fract()
    }
}

/// Freeverb: eight damped combs in parallel, then four all-passes, for each side.
struct Reverb {
    combs: Vec<(Line, f32)>,
    passes: Vec<Line>,
}

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const PASSES: [usize; 4] = [556, 441, 341, 225];

impl Reverb {
    fn new(rate: f32, spread: usize) -> Self {
        let line = |n: &usize| Line::new(((n + spread) as f32 * rate / 44_100.0) as usize);
        Self {
            combs: COMBS.iter().map(|n| (line(n), 0.0)).collect(),
            passes: PASSES.iter().map(line).collect(),
        }
    }

    fn run(&mut self, input: f32) -> f32 {
        // The offset keeps the decaying tail out of denormal numbers, which are slow on x86.
        let input = input * 0.03 + 1e-18;
        let mut out = 0.0;
        for (line, damp) in &mut self.combs {
            let old = line.oldest();
            *damp = old * 0.72 + *damp * 0.28;
            line.push(input + *damp * 0.86);
            out += old;
        }
        for line in &mut self.passes {
            let old = line.oldest();
            line.push(out + old * 0.5);
            out = old - out;
        }
        out
    }
}

pub struct Effects {
    rate: f32,
    /// Filter, resonance, drive, delay, reverb: where each knob is, and the value gliding to it.
    target: [f32; 5],
    now: [f32; 5],
    filters: [Svf; 2],
    delays: [Line; 2],
    delay_target: f32,
    delay_samples: f32,
    reverbs: [Reverb; 2],
}

impl Effects {
    pub fn new(rate: f32) -> Self {
        let start = [0.5, 0.2, 0.15, 0.15, 0.2];
        let delay = 60.0 / 96.0 * 0.75 * rate;
        Self {
            rate,
            target: start,
            now: start,
            filters: [Svf::default(); 2],
            delays: [
                Line::new((rate * 1.2) as usize),
                Line::new((rate * 1.2) as usize),
            ],
            delay_target: delay,
            delay_samples: delay,
            reverbs: [Reverb::new(rate, 0), Reverb::new(rate, 23)],
        }
    }

    pub fn set(&mut self, knob: usize, value: f32) {
        if let Some(target) = self.target.get_mut(knob) {
            *target = value;
        }
    }

    pub fn set_delay_seconds(&mut self, seconds: f32) {
        self.delay_target = seconds * self.rate;
    }

    /// Glides every knob a little; called once a chunk.
    pub fn update(&mut self) {
        for (now, target) in self.now.iter_mut().zip(self.target) {
            *now += (target - *now) * 0.05;
        }
        self.delay_samples += (self.delay_target - self.delay_samples) * 0.01;
        let [position, resonance, ..] = self.now;
        // Exponential, as pitch is heard.
        let cutoff = if position < 0.5 {
            90.0 * 200f32.powf(position * 2.0)
        } else {
            20.0 * 300f32.powf(position * 2.0 - 1.0)
        };
        for filter in &mut self.filters {
            filter.tune(cutoff, resonance, self.rate);
        }
    }

    pub fn process(&mut self, dry: [f32; 2]) -> [f32; 2] {
        let [position, _, drive, delay, reverb] = self.now;
        // Around the centre the filter fades out, so the detent is truly flat.
        let amount = ((position - 0.5).abs() * 25.0).min(1.0);
        let gain = 1.0 + drive * drive * 14.0;
        let mut out = dry;
        for (sample, filter) in out.iter_mut().zip(&mut self.filters) {
            let driven = soft_clip(*sample * gain) / gain.powf(0.62);
            // Below a hint of drive the mix stays clean.
            let shaped = *sample + (driven - *sample) * (drive * 6.0).min(1.0);
            let bands = filter.run(shaped);
            let filtered = if position < 0.5 {
                bands.low
            } else {
                bands.high
            };
            *sample = shaped + (filtered - shaped) * amount;
        }

        let echo = [
            self.delays[0].read(self.delay_samples),
            self.delays[1].read(self.delay_samples),
        ];
        // Each side feeds the other, so echoes cross from left to right.
        self.delays[0].push((out[0] + out[1]) * 0.5 * delay + echo[1] * 0.45);
        self.delays[1].push(echo[0] * 0.9);
        let send = (out[0] + out[1]) * 0.5 + (echo[0] + echo[1]) * 0.4;
        let room = [self.reverbs[0].run(send), self.reverbs[1].run(send)];
        [0, 1].map(|i| out[i] + echo[i] * 0.8 + room[i] * reverb * 2.0)
    }
}

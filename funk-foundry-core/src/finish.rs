//! What an export goes through last, so that it is about as loud as other people's records: it is
//! measured, turned up, and held just below full scale by a limiter.

use std::collections::VecDeque;

type Frame = [f32; 2];

/// How loud an export becomes, in LUFS. Club records are here; streaming services turn them down.
pub const LOUDNESS: f32 = -9.0;
/// The most a quiet song is turned up, in dB. More would only bring up its echoes.
const MOST: f32 = 12.0;
/// The highest peak: 1 dB below full scale, as MP3 rounds the peaks up a little.
const CEILING: f32 = 0.891;
/// The limiter sees peaks this many seconds before they come.
const AHEAD: f32 = 0.004;
/// How long it takes to let go again.
const RELEASE: f32 = 0.09;

/// The two filters of ITU-R BS.1770 that make a level match what is heard, at 48 kHz.
const FILTERS: [([f64; 3], [f64; 2]); 2] = [
    (
        [1.53512485958697, -2.69169618940638, 1.19839281085285],
        [-1.69065929318241, 0.73248077421585],
    ),
    ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
];
pub const SILENCE: f32 = -99.0;

/// Measures loudness over the parts that are not silence (BS.1770 with both its gates).
pub struct Meter {
    state: [[[f64; 2]; 2]; 2],
    /// Frames in a tenth of a second, the distance from one block to the next.
    hop: usize,
    count: usize,
    sum: f64,
    /// The power of each tenth of a second.
    hops: Vec<f64>,
}

impl Meter {
    pub fn new(rate: u32) -> Self {
        Self {
            state: Default::default(),
            hop: (rate as usize / 10).max(1),
            count: 0,
            sum: 0.0,
            hops: Vec::new(),
        }
    }

    pub fn push(&mut self, frames: &[Frame]) {
        for frame in frames {
            for (side, state) in self.state.iter_mut().enumerate() {
                let mut x = frame[side] as f64;
                for ((b, a), z) in FILTERS.iter().zip(state) {
                    let y = b[0] * x + z[0];
                    z[0] = b[1] * x - a[0] * y + z[1];
                    z[1] = b[2] * x - a[1] * y;
                    x = y;
                }
                self.sum += x * x;
            }
            self.count += 1;
            if self.count == self.hop {
                self.hops.push(self.sum / self.hop as f64);
                (self.count, self.sum) = (0, 0.0);
            }
        }
    }

    /// In LUFS.
    pub fn loudness(&self) -> f32 {
        let blocks = || self.hops.windows(4).map(|w| w.iter().sum::<f64>() / 4.0);
        let mean = |floor: f64| {
            let (sum, count) = blocks()
                .filter(|p| *p > floor)
                .fold((0.0, 0), |(sum, count), p| (sum + p, count + 1));
            sum / count.max(1) as f64
        };
        let audible = mean(10f64.powf((-70.0 + 0.691) / 10.0));
        let power = mean(audible * 0.1);
        ((10.0 * power.max(1e-10).log10() - 0.691) as f32).max(SILENCE)
    }

    /// How much to turn the sound up, as a factor.
    pub fn gain(&self) -> f32 {
        let loudness = self.loudness();
        if loudness < -60.0 {
            return 1.0;
        }
        10f32.powf((LOUDNESS - loudness).clamp(0.0, MOST) / 20.0)
    }
}

/// Turns the sound up and its peaks down, in time not to be heard doing it.
pub struct Limiter {
    gain: f32,
    ahead: usize,
    release: f32,
    waiting: VecDeque<Frame>,
    /// The gain that every frame in sight allows, lowest first, with when each was.
    lowest: VecDeque<(usize, f32)>,
    now: usize,
    held: f32,
    /// The last held gains and their sum; their average has no corners.
    recent: VecDeque<f32>,
    sum: f64,
}

impl Limiter {
    pub fn new(rate: u32, gain: f32) -> Self {
        let ahead = ((rate as f32 * AHEAD) as usize).max(1);
        Self {
            gain,
            ahead,
            release: 1.0 - (-1.0 / (RELEASE * rate as f32)).exp(),
            waiting: VecDeque::with_capacity(ahead + 1),
            lowest: VecDeque::new(),
            now: 0,
            held: 1.0,
            recent: std::iter::repeat_n(1.0, ahead).collect(),
            sum: ahead as f64,
        }
    }

    /// Takes a frame and gives the one that came `AHEAD` before it.
    fn run(&mut self, frame: Frame) -> Option<Frame> {
        let frame = frame.map(|s| s * self.gain);
        let peak = frame[0].abs().max(frame[1].abs());
        let allowed = (CEILING / peak.max(CEILING)).min(1.0);
        while self.lowest.back().is_some_and(|(_, g)| *g >= allowed) {
            self.lowest.pop_back();
        }
        self.lowest.push_back((self.now, allowed));
        while self
            .lowest
            .front()
            .is_some_and(|(at, _)| at + self.ahead < self.now)
        {
            self.lowest.pop_front();
        }
        self.now += 1;
        let lowest = self.lowest.front().map_or(1.0, |(_, g)| *g);
        self.held = lowest.min(self.held + (1.0 - self.held) * self.release);
        self.recent.push_back(self.held);
        self.sum += self.held as f64 - self.recent.pop_front().unwrap_or(1.0) as f64;
        self.waiting.push_back(frame);
        if self.waiting.len() <= self.ahead {
            return None;
        }
        let gain = (self.sum / self.ahead as f64) as f32;
        // The clamp is for rounding alone.
        let out = self.waiting.pop_front()?;
        Some(out.map(|s| (s * gain).clamp(-CEILING, CEILING)))
    }

    pub fn push(&mut self, frames: &[Frame], out: &mut Vec<Frame>) {
        out.extend(frames.iter().filter_map(|f| self.run(*f)));
    }

    /// The frames still waiting.
    pub fn finish(&mut self, out: &mut Vec<Frame>) {
        for _ in 0..self.waiting.len().min(self.ahead) {
            out.extend(self.run([0.0; 2]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn limit(frames: &[Frame], gain: f32) -> Vec<Frame> {
        let mut limiter = Limiter::new(RATE, gain);
        let mut out = Vec::new();
        frames.chunks(256).for_each(|c| limiter.push(c, &mut out));
        limiter.finish(&mut out);
        out
    }

    #[test]
    fn quiet_sound_only_gets_louder_and_stays_in_place() {
        let sound: Vec<Frame> = (0..9600)
            .map(|i| [(i as f32 * 0.05).sin() * 0.2, (i as f32 * 0.03).cos() * 0.1])
            .collect();
        let out = limit(&sound, 2.0);
        assert_eq!(out.len(), sound.len());
        for (a, b) in sound.iter().zip(&out) {
            assert!((a[0] * 2.0 - b[0]).abs() < 1e-4 && (a[1] * 2.0 - b[1]).abs() < 1e-4);
        }
    }

    #[test]
    fn no_peak_passes_the_ceiling_and_none_is_simply_cut_off() {
        // A quiet tone with a loud burst every so often.
        let sound: Vec<Frame> = (0..48_000)
            .map(|i| {
                let level = if i % 9000 < 300 { 1.0 } else { 0.15 };
                [(i as f32 * 0.3).sin() * level; 2]
            })
            .collect();
        let mut limiter = Limiter::new(RATE, 3.0);
        for frame in &sound {
            let before = limiter.waiting.front().copied();
            if let (Some(out), Some(before)) = (limiter.run(*frame), before) {
                let gain = (limiter.sum / limiter.ahead as f64) as f32;
                let wanted = (before[0] * gain).abs();
                assert!(wanted <= CEILING * 1.0001, "{wanted}");
                assert!(out[0].abs() <= CEILING);
            }
        }
    }

    #[test]
    fn a_quiet_song_is_turned_up_a_loud_one_left_and_silence_too() {
        let gain = |level: f32| {
            let mut meter = Meter::new(RATE);
            let tone = |i: usize| [(i as f32 * 0.13).sin() * level; 2];
            meter.push(&(0..96_000).map(tone).collect::<Vec<_>>());
            meter.gain()
        };
        assert!((1.5..4.1).contains(&gain(0.1)), "{}", gain(0.1));
        assert_eq!(gain(0.9), 1.0);
        assert_eq!(gain(0.0), 1.0);
    }
}

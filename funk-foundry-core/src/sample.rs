//! The user's own sounds: recordings that pads play in place of the kit's.

use crate::wav;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

/// Enough for a loop or a phrase. All of it is kept in memory.
pub const LONGEST: f32 = 30.0;
/// The least that can be left of a sound, in seconds.
pub const SHORTEST: f32 = 0.01;
/// How much louder or softer a sound can be made.
pub const LEVELS: (f32, f32) = (0.0, 4.0);
/// Quieter than this, the ends of a new sound are cut off.
const SILENT: f32 = 0.004;

/// A recording in memory.
#[derive(Debug)]
pub struct Sample {
    /// Differs from every other's, so that a voice can tell whether its own is still there.
    pub id: u32,
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl PartialEq for Sample {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id || (self.rate, &self.frames) == (other.rate, &other.frames)
    }
}

impl Sample {
    pub fn new(rate: u32, frames: Vec<[f32; 2]>) -> Self {
        static IDS: AtomicU32 = AtomicU32::new(1);
        Self {
            id: IDS.fetch_add(1, Relaxed),
            rate,
            frames,
        }
    }

    pub fn seconds(&self) -> f32 {
        self.frames.len() as f32 / self.rate as f32
    }

    pub fn peak(&self) -> f32 {
        self.frames
            .iter()
            .flatten()
            .fold(0.0, |m, s| m.max(s.abs()))
    }

    /// Where the sound itself begins and ends, in seconds.
    fn heard(&self) -> (f32, f32) {
        let loud = |f: &[f32; 2]| f.iter().any(|s| s.abs() > SILENT);
        let first = self.frames.iter().position(loud).unwrap_or(0);
        let last = self.frames.iter().rposition(loud);
        let last = last.map_or(self.frames.len(), |i| i + 1);
        let rate = self.rate as f32;
        // A little before, or the very start of the strike is lost.
        let start = (first as f32 / rate - 0.002).max(0.0);
        (start, last as f32 / rate)
    }
}

/// Reads a WAV or MP3 file. Says too whether it had to be cut to [`LONGEST`].
pub fn decode(bytes: &[u8]) -> Result<(Sample, bool), String> {
    let (rate, mut frames) = if bytes.starts_with(b"RIFF") {
        wav::read(bytes)?
    } else {
        let not = |_| "only WAV and MP3 files can be loaded".to_string();
        let sound = rump3::decode_all(bytes).map_err(not)?;
        let channels = sound.channels as usize;
        let frames = sound.samples.chunks_exact(channels.max(1));
        let frames = frames.map(|f| [f[0], f[(channels > 1) as usize]]);
        (sound.sample_rate, frames.collect())
    };
    if !(4_000..=400_000).contains(&rate) {
        return Err("it has an impossible sample rate".into());
    }
    let most = (LONGEST * rate as f32) as usize;
    let cut = frames.len() > most;
    frames.truncate(most);
    // A float WAV can hold anything, and one bad number would silence the reverb for good.
    for sample in frames.iter_mut().flatten() {
        *sample = if sample.is_finite() {
            sample.clamp(-8.0, 8.0)
        } else {
            0.0
        };
    }
    let sample = Sample::new(rate, frames);
    if sample.peak() < SILENT {
        return Err("there is no sound in it".into());
    }
    Ok((sample, cut))
}

/// What a pad plays in place of the kit's sound, in every clip of the song.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadSound {
    pub pad: u8,
    /// The file's name, in the library's folder for sounds.
    pub file: String,
    /// The part that is played, in seconds.
    pub start: f32,
    pub end: f32,
    pub level: f32,
    /// Whether it stops when the pad is let go, rather than playing to its end.
    #[serde(default)]
    pub held: bool,
    /// Missing if the file is; the pad then plays the kit's sound.
    #[serde(skip)]
    pub sample: Option<Arc<Sample>>,
}

impl PadSound {
    /// A new one, trimmed to where the sound is and as loud as the kit's.
    pub fn new(pad: u8, file: String, sample: Arc<Sample>) -> Self {
        let (start, end) = sample.heard();
        Self {
            pad,
            file,
            start,
            end,
            level: (0.9 / sample.peak()).clamp(0.1, LEVELS.1),
            held: false,
            sample: Some(sample),
        }
    }

    pub fn name(&self) -> &str {
        self.file.strip_suffix(".wav").unwrap_or(&self.file)
    }

    /// Brings everything into range, as after reading it from a file.
    pub fn tidy(&mut self) {
        let end = self.sample.as_ref().map_or(LONGEST, |s| s.seconds());
        let safe = |x: f32, or: f32| if x.is_finite() { x } else { or };
        self.start = safe(self.start, 0.0).clamp(0.0, (end - SHORTEST).max(0.0));
        self.end = safe(self.end, end).clamp(self.start + SHORTEST.min(end), end.max(SHORTEST));
        self.level = safe(self.level, 1.0).clamp(LEVELS.0, LEVELS.1);
    }

    /// For the engine.
    pub fn cut(&self) -> Option<Cut> {
        let sample = self.sample.as_ref()?;
        let at = |seconds: f32| (seconds * sample.rate as f32) as usize;
        let end = at(self.end).min(sample.frames.len());
        Some(Cut {
            id: sample.id,
            rate: sample.rate as f32,
            start: at(self.start).min(end),
            end,
            level: self.level,
            held: self.held,
        })
    }
}

/// Which part of a sample a voice plays, in frames.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    pub id: u32,
    pub rate: f32,
    pub start: usize,
    pub end: usize,
    pub level: f32,
    pub held: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_sound_is_trimmed_and_as_loud_as_the_kit() {
        let mut frames = vec![[0.0; 2]; 1000];
        frames.extend([[0.45, -0.2]; 500]);
        frames.extend([[0.0; 2]; 700]);
        let sound = PadSound::new(3, "a.wav".into(), Arc::new(Sample::new(10_000, frames)));
        assert!((sound.start - 0.098).abs() < 1e-3, "{}", sound.start);
        assert!((sound.end - 0.15).abs() < 1e-3, "{}", sound.end);
        assert!((sound.level - 2.0).abs() < 1e-3);
        assert_eq!(sound.name(), "a");
    }

    #[test]
    fn what_is_not_a_sound_is_refused() {
        assert!(decode(b"hello").is_err());
        assert!(decode(b"RIFF").is_err());
        assert!(decode(&[]).is_err());
    }

    #[test]
    fn a_damaged_trim_is_brought_into_range() {
        let sample = Arc::new(Sample::new(1000, vec![[0.5; 2]; 1000]));
        for (start, end) in [
            (-1.0, 99.0),
            (f32::NAN, f32::NAN),
            (5.0, 0.0),
            (0.9999, 0.0),
        ] {
            let mut sound = PadSound::new(0, "a.wav".into(), Arc::clone(&sample));
            (sound.start, sound.end) = (start, end);
            sound.tidy();
            let cut = sound.cut().unwrap();
            assert!(
                cut.start < cut.end && cut.end <= 1000,
                "{start} {end} {cut:?}"
            );
        }
    }
}

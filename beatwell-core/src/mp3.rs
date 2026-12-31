//! Stereo MP3 files at the highest constant rate the format has.

use rump3::{BitrateMode, EncodeError, Encoder, EncoderOptions};
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

pub const KBPS: u32 = 320;

pub struct Writer {
    file: BufWriter<File>,
    encoder: Encoder,
    /// Frames made and not yet written.
    made: Vec<u8>,
}

fn problem(error: EncodeError) -> io::Error {
    io::Error::other(error.to_string())
}

impl Writer {
    /// Fails if the file exists.
    pub fn create(path: &Path, rate: u32) -> io::Result<Self> {
        let options = EncoderOptions {
            bitrate: Some(BitrateMode::Cbr(KBPS)),
            ..EncoderOptions::default()
        };
        Ok(Self {
            encoder: Encoder::new(rate, 2, options).map_err(problem)?,
            file: BufWriter::new(File::create_new(path)?),
            made: Vec::new(),
        })
    }

    pub fn push(&mut self, frames: &[[f32; 2]]) -> io::Result<()> {
        // As a WAV would hold them, so both sound the same.
        let limited: Vec<f32> = frames
            .iter()
            .flatten()
            .map(|s| s.clamp(-1.0, 1.0))
            .collect();
        self.encoder
            .encode(&limited, &mut self.made)
            .map_err(problem)?;
        self.file.write_all(&self.made)?;
        self.made.clear();
        Ok(())
    }

    /// Writes the rest, and at the start how long the sound is, so that players add no silence.
    pub fn finish(mut self) -> io::Result<()> {
        let info = self.encoder.finish(&mut self.made).map_err(problem)?;
        self.file.write_all(&self.made)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&info)?;
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TestFolder;

    #[test]
    fn what_is_written_comes_back_with_the_same_length_and_sides() {
        let folder = TestFolder::new("mp3");
        let path = folder.0.join("a.mp3");
        let tone = |i: usize, hz: f32| (i as f32 * hz * std::f32::consts::TAU / 48_000.0).sin();
        let sound: Vec<[f32; 2]> = (0..30_011)
            .map(|i| [0.5 * tone(i, 440.0), 0.25 * tone(i, 1000.0)])
            .collect();
        let mut writer = Writer::create(&path, 48_000).unwrap();
        for part in sound.chunks(256) {
            writer.push(part).unwrap();
        }
        writer.finish().unwrap();
        let read = rump3::decode_all(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((read.sample_rate, read.channels), (48_000, 2));
        assert_eq!(read.samples.len(), sound.len() * 2);
        // The tones begin and end with a click, which no MP3 follows closely.
        let middle = 2_000..sound.len() * 2 - 2_000;
        let pairs = sound.iter().flatten().zip(&read.samples).enumerate();
        for (i, (old, new)) in pairs.filter(|(i, _)| middle.contains(i)) {
            assert!((old - new).abs() < 0.02, "sample {i}: {old} {new}");
        }
        assert!(Writer::create(&path, 48_000).is_err(), "never written over");
    }
}

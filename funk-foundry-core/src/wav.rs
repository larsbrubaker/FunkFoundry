//! 24-bit stereo WAV files.

use crate::files::{self, NewFile};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

const HEADER: u32 = 44;
const FRAME: u32 = 6;
/// What the format's 32-bit sizes can hold.
const MAX_FRAMES: u32 = (u32::MAX - HEADER) / FRAME;

pub struct Writer {
    file: NewFile,
    rate: u32,
    frames: u32,
}

impl Writer {
    /// Fails if the file exists.
    pub fn create(path: &Path, rate: u32) -> io::Result<Self> {
        let mut writer = Self {
            file: files::create_new(path)?,
            rate,
            frames: 0,
        };
        writer.header()?;
        Ok(writer)
    }

    fn header(&mut self) -> io::Result<()> {
        let data = self.frames * FRAME;
        let mut h = Vec::with_capacity(HEADER as usize);
        h.extend(b"RIFF");
        h.extend((HEADER - 8 + data).to_le_bytes());
        h.extend(b"WAVEfmt ");
        h.extend(16u32.to_le_bytes());
        h.extend(1u16.to_le_bytes());
        h.extend(2u16.to_le_bytes());
        h.extend(self.rate.to_le_bytes());
        h.extend((self.rate * FRAME).to_le_bytes());
        h.extend((FRAME as u16).to_le_bytes());
        h.extend(24u16.to_le_bytes());
        h.extend(b"data");
        h.extend(data.to_le_bytes());
        self.file.write_all(&h)
    }

    pub fn push(&mut self, frame: [f32; 2]) -> io::Result<()> {
        if self.frames == MAX_FRAMES {
            return Err(io::Error::other("the recording is as long as a WAV can be"));
        }
        for sample in frame {
            let value = (sample.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            self.file.write_all(&value.to_le_bytes()[..3])?;
        }
        self.frames += 1;
        Ok(())
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / self.rate as f64
    }

    /// Makes the file complete up to here.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.header()?;
        self.file.seek(SeekFrom::End(0))?;
        self.file.flush()
    }
}

/// Reads a WAV of 8 to 32-bit or float samples. A single channel is given to both sides.
pub fn read(bytes: &[u8]) -> Result<(u32, Vec<[f32; 2]>), String> {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| [b[0], b[1], b[2], b[3]]);
    if word(0) != Some(*b"RIFF") || word(8) != Some(*b"WAVE") {
        return Err("not a WAV file".into());
    }
    let mut format = None;
    let mut at = 12;
    while let (Some(name), Some(size)) = (word(at), word(at + 4)) {
        let size = u32::from_le_bytes(size) as usize;
        let body = &bytes[at + 8..(at + 8).saturating_add(size).min(bytes.len())];
        match &name {
            b"fmt " if body.len() >= 16 => {
                let half = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                // The extensible kind says further on what it really is.
                let kind = match half(0) {
                    0xFFFE if body.len() >= 26 => half(24),
                    kind => kind,
                };
                format = Some((half(2) as usize, rate, half(14), kind));
            }
            b"data" => {
                let (channels, rate, bits, kind) = format.ok_or("no format before the sound")?;
                let sample: fn(&[u8]) -> f32 = match (bits, kind) {
                    (8, 1) => |b| (b[0] as f32 - 128.0) / 128.0,
                    (16, 1) => |b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32_768.0,
                    (24, 1) => {
                        |b| i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0
                    }
                    (32, 1) => {
                        |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
                    }
                    (32, 3) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    _ => return Err(format!("{bits}-bit sound of kind {kind} is not supported")),
                };
                let width = bits as usize / 8;
                if channels == 0 || rate == 0 {
                    return Err("a damaged header".into());
                }
                let frames = body.chunks_exact(width * channels).map(|frame| {
                    let left = sample(frame);
                    let right = frame.get(width..width * 2).map_or(left, sample);
                    [left, right]
                });
                return Ok((rate, frames.collect()));
            }
            _ => {}
        }
        at = at.saturating_add(8 + size + size % 2);
    }
    Err("no sound in the file".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TestFolder;

    #[test]
    fn what_is_written_is_read_back() {
        let folder = TestFolder::new("wav");
        let path = folder.0.join("a.wav");
        let frames = [[0.5, -0.5], [1.0, -1.0], [0.0, 0.25]];
        let mut writer = Writer::create(&path, 44_100).unwrap();
        frames[..2].iter().for_each(|f| writer.push(*f).unwrap());
        writer.flush().unwrap();
        writer.push(frames[2]).unwrap();
        writer.flush().unwrap();
        let (rate, read) = read(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((rate, read.len()), (44_100, 3));
        for (a, b) in read.iter().flatten().zip(frames.iter().flatten()) {
            assert!((a - b).abs() < 1e-5);
        }
        assert!(Writer::create(&path, 44_100).is_err(), "never written over");
    }

    #[test]
    fn every_width_of_sample_is_read() {
        let file = |kind: u16, bits: u16, half: &[u8]| {
            let mut f = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
            f.extend(kind.to_le_bytes());
            f.extend([1, 0, 0x40, 0x1f, 0, 0, 0, 0, 0, 0, 0, 0]);
            f.extend(bits.to_le_bytes());
            f.extend(b"data");
            f.extend((half.len() as u32).to_le_bytes());
            f.extend(half);
            read(&f)
        };
        for (kind, bits, half) in [
            (1, 8, &[192][..]),
            (1, 16, &[0, 0x40]),
            (1, 24, &[0, 0, 0x40]),
            (1, 32, &[0, 0, 0, 0x40]),
            (3, 32, &0.5f32.to_le_bytes()),
        ] {
            assert_eq!(file(kind, bits, half), Ok((8000, vec![[0.5; 2]])), "{bits}");
        }
        assert!(file(3, 64, &[0; 8]).is_err());
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        assert!(read(b"").is_err());
        assert!(read(b"RIFF\0\0\0\0WAVEdata\xff\xff\xff\xff").is_err());
        assert!(read(b"RIFF\0\0\0\0WAVEfmt \xff\xff\xff\xff\0").is_err());
    }
}

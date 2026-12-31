//! Plays a song faster than real time, into a file or for [`listen`](crate::listen).

use crate::files;
use crate::finish::{Limiter, Meter};
use crate::hub::Positions;
use crate::library::free_file;
use crate::song::{Project, Section};
use crate::synth::player::Score;
use crate::synth::{channel, Command, Engine, Feedback};
use crate::{mp3, wav};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

pub const RATE: u32 = 48_000;
/// Longer than this is a slip with the bars, and would need gigabytes.
const LONGEST: f64 = 30.0 * 60.0;
const BLOCK: usize = 256;
/// Seconds the echoes may ring on after the last note.
const TAIL: f64 = 8.0;
const QUIET: f32 = 0.0005;

type Block = [[f32; 2]; BLOCK];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Song,
    /// One clip, once through.
    Clip(usize),
}

/// Plays music as fast as it is asked to, a block at a time.
struct Playing {
    engine: Engine,
    feedback: Feedback,
    tail: f64,
    quiet: f64,
}

impl Playing {
    fn new(project: &Project, what: What, banks: [bool; 4]) -> Result<Self, String> {
        let mut project = project.clone();
        if let What::Clip(clip) = what {
            project.song = vec![Section::new(clip, project.clips[clip].bars)];
        }
        if project.song.is_empty() {
            return Err("the song has no sections yet".into());
        }
        if project.song_seconds() > LONGEST {
            return Err("the song is over half an hour long".into());
        }
        for section in &mut project.song {
            for (mute, heard) in section.mutes.iter_mut().zip(banks) {
                *mute |= !heard;
            }
        }

        let (mut remote, mut engine, feedback) = channel(RATE as f32);
        let mix = project.mix.unwrap_or(Positions::START);
        for i in 0..6 {
            remote.push(Command::Fader(i as u8, mix.faders[i]))?;
            remote.push(Command::Knob(i as u8, mix.knobs[i]))?;
        }
        remote.push(Command::Bpm(project.bpm))?;
        remote.push(Command::Score(Box::new(Score::new(&project))))?;
        // Knobs and faders glide to where they are; that must not be heard.
        for _ in 0..RATE as usize / BLOCK {
            engine.render(&mut [0.0; BLOCK * 2], 2);
        }
        remote.push(Command::Play {
            song: true,
            section: 0,
            beat: 0.0,
        })?;
        Ok(Self {
            engine,
            feedback,
            tail: 0.0,
            quiet: 0.0,
        })
    }

    /// The next of the sound, until the last echo is gone.
    fn next(&mut self) -> Option<Block> {
        if self.tail >= TAIL || self.quiet >= 0.25 {
            return None;
        }
        let mut block = [0.0f32; BLOCK * 2];
        self.engine.render(&mut block, 2);
        if !self.feedback.shared.playing.load(Relaxed) {
            let seconds = BLOCK as f64 / RATE as f64;
            self.tail += seconds;
            let silent = block.iter().all(|s| s.abs() < QUIET);
            self.quiet = if silent { self.quiet + seconds } else { 0.0 };
        }
        Some(std::array::from_fn(|i| [block[i * 2], block[i * 2 + 1]]))
    }
}

/// Plays `what` and hands over the sound block by block. `banks` says which banks are heard.
pub fn play(
    project: &Project,
    what: What,
    banks: [bool; 4],
    mut sink: impl FnMut(&[[f32; 2]]) -> Result<(), String>,
) -> Result<(), String> {
    let mut playing = Playing::new(project, what, banks)?;
    while let Some(block) = playing.next() {
        sink(&block)?;
    }
    Ok(())
}

/// The kinds of file a song can be saved as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Wav,
    Mp3,
}

impl Format {
    pub const ALL: [Self; 2] = [Self::Wav, Self::Mp3];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wav => "WAV audio",
            Self::Mp3 => "MP3 audio",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
        }
    }
}

enum Writer {
    Wav(wav::Writer),
    /// Boxed, being so much larger than the other.
    Mp3(Box<mp3::Writer>),
}

impl Writer {
    fn create(format: Format, path: &Path) -> io::Result<Self> {
        Ok(match format {
            Format::Wav => Self::Wav(wav::Writer::create(path, RATE)?),
            Format::Mp3 => Self::Mp3(Box::new(mp3::Writer::create(path, RATE)?)),
        })
    }

    fn push(&mut self, block: &[[f32; 2]]) -> io::Result<()> {
        match self {
            Self::Wav(writer) => block.iter().try_for_each(|f| writer.push(*f)),
            Self::Mp3(writer) => writer.push(block),
        }
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Self::Wav(mut writer) => writer.flush(),
            Self::Mp3(writer) => writer.finish(),
        }
    }
}

/// A file being made. One already there is replaced, but only once the new one is whole; given up
/// before that, this leaves nothing behind.
///
/// The music is played twice: once to learn how loud it is, and once into the file.
pub struct Saving {
    project: Project,
    what: What,
    playing: Playing,
    meter: Meter,
    /// There from the second time on.
    limiter: Option<Limiter>,
    limited: Vec<[f32; 2]>,
    writer: Option<Writer>,
    draft: PathBuf,
    path: PathBuf,
    frames: usize,
}

impl Saving {
    pub fn start(
        project: &Project,
        what: What,
        format: Format,
        path: &Path,
    ) -> Result<Self, String> {
        let playing = Playing::new(project, what, [true; 4])?;
        let folder = path.parent().unwrap_or(Path::new(""));
        let draft = free_file(folder, ".Funk Foundry export", "part").map_err(text)?;
        Ok(Self {
            project: project.clone(),
            what,
            playing,
            meter: Meter::new(RATE),
            limiter: None,
            limited: Vec::new(),
            writer: Some(Writer::create(format, &draft).map_err(text)?),
            draft,
            path: path.into(),
            frames: 0,
        })
    }

    /// Does a little of it. Gives the length in seconds when all is done.
    pub fn step(&mut self) -> Result<Option<f64>, String> {
        let block = self.playing.next();
        let Some(limiter) = &mut self.limiter else {
            match block {
                Some(block) => self.meter.push(&block),
                None => {
                    self.playing = Playing::new(&self.project, self.what, [true; 4])?;
                    self.limiter = Some(Limiter::new(RATE, self.meter.gain()));
                }
            }
            return Ok(None);
        };
        self.limited.clear();
        match &block {
            Some(block) => limiter.push(block, &mut self.limited),
            None => limiter.finish(&mut self.limited),
        }
        let writer = self.writer.as_mut().ok_or("already saved")?;
        writer.push(&self.limited).map_err(text)?;
        self.frames += self.limited.len();
        if block.is_some() {
            return Ok(None);
        }
        let finished = self.writer.take().map_or(Ok(()), Writer::finish);
        finished
            .and_then(|()| files::rename(&self.draft, &self.path))
            .map_err(text)?;
        Ok(Some(self.frames as f64 / RATE as f64))
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        // The file is let go of before it can be removed. Once renamed, there is no draft.
        self.writer = None;
        let _ = files::remove_file(&self.draft);
    }
}

fn text(error: io::Error) -> String {
    error.to_string()
}

/// Saves `what` at `path` and returns its length in seconds.
pub fn save(project: &Project, what: What, format: Format, path: &Path) -> Result<f64, String> {
    let mut saving = Saving::start(project, what, format, path)?;
    loop {
        if let Some(seconds) = saving.step()? {
            return Ok(seconds);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TestFolder;
    use crate::song::Note;

    fn project() -> Project {
        let mut project = Project::new("Test");
        project.bpm = 120.0;
        for pad in [0, 34] {
            project.clips[0].put(Note {
                beat: 0.0,
                length: 1.0,
                pad,
                velocity: 110,
            });
        }
        project.song = vec![Section::new(0, 2), Section::new(0, 2)];
        project
    }

    fn sound(project: &Project, what: What, banks: [bool; 4]) -> Vec<[f32; 2]> {
        let mut all = Vec::new();
        play(project, what, banks, |frames| {
            all.extend_from_slice(frames);
            Ok(())
        })
        .unwrap();
        all
    }

    fn loud(frames: &[[f32; 2]]) -> f32 {
        frames.iter().flatten().fold(0.0, |m, s| m.max(s.abs()))
    }

    #[test]
    fn a_song_is_as_long_as_its_sections_and_a_tail() {
        let song = sound(&project(), What::Song, [true; 4]);
        let clip = sound(&project(), What::Clip(0), [true; 4]);
        // Two bars at 120 are four seconds.
        let seconds = |s: &[[f32; 2]]| s.len() as f64 / RATE as f64;
        assert!((8.0..16.1).contains(&seconds(&song)));
        assert!((4.0..12.1).contains(&seconds(&clip)));
        let second_pass = 4 * RATE as usize;
        assert!(loud(&song[..4800]) > 0.1);
        assert!(loud(&song[second_pass..second_pass + 4800]) > 0.1);
    }

    #[test]
    fn a_bank_can_be_heard_alone() {
        let none = sound(&project(), What::Song, [false, true, false, true]);
        let bass = sound(&project(), What::Song, [false, false, true, false]);
        assert!(loud(&none) < 0.001);
        assert!(loud(&bass) > 0.05);
    }

    #[test]
    fn a_quiet_song_is_exported_loud() {
        let folder = TestFolder::new("loud");
        let path = folder.0.join("a.wav");
        let mut project = project();
        let mut mix = Positions::START;
        mix.faders[5] = 0.45;
        project.mix = Some(mix);
        for i in 0..8 {
            project.clips[0].put(Note {
                beat: i as f64,
                length: 0.8,
                pad: 34,
                velocity: 110,
            });
        }
        let loudness = |frames: &[[f32; 2]]| {
            let mut meter = Meter::new(RATE);
            meter.push(frames);
            meter.loudness()
        };
        let plain = sound(&project, What::Song, [true; 4]);
        save(&project, What::Song, Format::Wav, &path).unwrap();
        let (_, saved) = wav::read(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.len(), plain.len());
        let (was, is) = (loudness(&plain), loudness(&saved));
        assert!(was < -13.0, "{was}");
        assert!(is > was + 3.0 && is < -8.0, "{was} to {is}");
        assert!(loud(&saved) < 0.9);
    }

    #[test]
    fn a_file_is_replaced_only_by_a_whole_one() {
        let folder = TestFolder::new("mixdown");
        for format in Format::ALL {
            let path = folder.0.join("a").with_extension(format.extension());
            std::fs::write(&path, "old").unwrap();
            assert!(save(&Project::new("Empty"), What::Song, format, &path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), b"old");
            assert!(save(&project(), What::Song, format, &path).unwrap() > 8.0);
            assert!(std::fs::metadata(&path).unwrap().len() > 300_000);
        }
        let files = std::fs::read_dir(&folder.0).unwrap().count();
        assert_eq!(files, 2, "no drafts are left");
    }
}

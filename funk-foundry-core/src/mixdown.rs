//! Plays a song faster than real time, into a file or for [`listen`](crate::listen).

use crate::hub::Positions;
use crate::library::free_file;
use crate::song::{Project, Section};
use crate::synth::player::Score;
use crate::synth::{channel, Command};
use crate::{mp3, wav};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

pub const RATE: u32 = 48_000;
/// Longer than this is a slip with the bars, and would need gigabytes.
const LONGEST: f64 = 30.0 * 60.0;
const BLOCK: usize = 256;
/// Seconds the echoes may ring on after the last note.
const TAIL: f64 = 8.0;
const QUIET: f32 = 0.0005;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Song,
    /// One clip, once through.
    Clip(usize),
}

/// Plays `what` and hands over the sound block by block. `banks` says which banks are heard.
pub fn play(
    project: &Project,
    what: What,
    banks: [bool; 4],
    mut sink: impl FnMut(&[[f32; 2]]) -> Result<(), String>,
) -> Result<(), String> {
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
    let mut block = [0.0f32; BLOCK * 2];
    // Knobs and faders glide to where they are; that must not be heard.
    for _ in 0..RATE as usize / BLOCK {
        engine.render(&mut block, 2);
    }
    remote.push(Command::Play {
        song: true,
        section: 0,
        beat: 0.0,
    })?;
    let mut tail = 0.0;
    let mut quiet = 0.0;
    while tail < TAIL && quiet < 0.25 {
        engine.render(&mut block, 2);
        let frames: [[f32; 2]; BLOCK] = std::array::from_fn(|i| [block[i * 2], block[i * 2 + 1]]);
        sink(&frames)?;
        if !feedback.shared.playing.load(Relaxed) {
            let seconds = BLOCK as f64 / RATE as f64;
            tail += seconds;
            let silent = block.iter().all(|s| s.abs() < QUIET);
            quiet = if silent { quiet + seconds } else { 0.0 };
        }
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

fn write(project: &Project, what: What, format: Format, path: &Path) -> Result<f64, String> {
    let text = |e: std::io::Error| e.to_string();
    let mut frames = 0;
    match format {
        Format::Wav => {
            let mut writer = wav::Writer::create(path, RATE).map_err(text)?;
            play(project, what, [true; 4], |block| {
                frames += block.len();
                block.iter().try_for_each(|f| writer.push(*f)).map_err(text)
            })?;
            writer.flush().map_err(text)?;
        }
        Format::Mp3 => {
            let mut writer = mp3::Writer::create(path, RATE).map_err(text)?;
            play(project, what, [true; 4], |block| {
                frames += block.len();
                writer.push(block).map_err(text)
            })?;
            writer.finish().map_err(text)?;
        }
    }
    Ok(frames as f64 / RATE as f64)
}

/// Saves `what` at `path` and returns its length in seconds. A file already there is replaced, but
/// only once the new one is whole.
pub fn save(project: &Project, what: What, format: Format, path: &Path) -> Result<f64, String> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let draft = free_file(folder, ".Funk Foundry export", "part").map_err(|e| e.to_string())?;
    let done = write(project, what, format, &draft).and_then(|seconds| {
        match std::fs::rename(&draft, path) {
            Ok(()) => Ok(seconds),
            Err(e) => Err(e.to_string()),
        }
    });
    if done.is_err() {
        // Made a moment ago by this very call, if at all.
        let _ = std::fs::remove_file(&draft);
    }
    done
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

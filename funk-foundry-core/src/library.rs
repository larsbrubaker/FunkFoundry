//! Songs on disk, one readable JSON file each, and the audio made from them. Nothing here ever
//! writes over a song or recording it was not asked to.

use crate::files;
use crate::sample::{self, PadSound, Sample};
use crate::song::Project;
use crate::wav::Writer;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Library {
    songs: PathBuf,
    recordings: PathBuf,
    sounds: PathBuf,
}

impl Library {
    pub fn new(folder: &Path) -> Self {
        Self {
            songs: folder.join("Songs"),
            recordings: folder.join("Recordings"),
            sounds: folder.join("Sounds"),
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.songs.join(format!("{}.json", file_name(name)))
    }

    /// The one a browser keeps: its recordings and exports are downloads.
    pub fn in_browser() -> Self {
        Self {
            songs: "/Songs".into(),
            recordings: files::OUTGOING.into(),
            sounds: "/Sounds".into(),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        files::exists(&self.path(name))
    }

    /// The names of the saved songs, last changed first.
    pub fn songs(&self) -> Vec<String> {
        files::newest(&self.songs, "json")
    }

    pub fn open(&self, name: &str) -> Result<Project, String> {
        let text = files::read_to_string(self.path(name)).map_err(|e| e.to_string())?;
        let mut project = Project::from_json(&text)?;
        // The file may have been renamed in the Finder.
        project.name = file_name(name);
        self.fetch_sounds(&mut project);
        Ok(project)
    }

    /// Reads the song's own sounds. Those that cannot be read stay without a sample.
    pub fn fetch_sounds(&self, project: &mut Project) {
        for sound in &mut project.sounds {
            // The song may come from anywhere, and must not name a file outside the folder.
            sound.file = file_name(&sound.file);
            let bytes = files::read(self.sounds.join(&sound.file)).ok();
            let read = bytes.and_then(|b| sample::decode(&b).ok());
            sound.sample = read.map(|(sample, _)| Arc::new(sample));
            sound.tidy();
        }
    }

    /// Takes a copy of a sound into the library, so that the song does not depend on where it came
    /// from, and gives it to `pad`. Says too whether it had to be cut short.
    pub fn import_sound(
        &self,
        name: &str,
        bytes: &[u8],
        pad: u8,
    ) -> Result<(PadSound, bool), String> {
        let (sample, cut) = sample::decode(bytes)?;
        let file = self.keep_sound(name, &sample).map_err(|e| e.to_string())?;
        Ok((PadSound::new(pad, file, Arc::new(sample)), cut))
    }

    fn keep_sound(&self, name: &str, sample: &Sample) -> io::Result<String> {
        files::create_dir_all(&self.sounds)?;
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let path = free_file(&self.sounds, stem, "wav")?;
        let mut writer = Writer::create(&path, sample.rate)?;
        sample.frames.iter().try_for_each(|f| writer.push(*f))?;
        writer.flush()?;
        let file = path.file_name().unwrap_or_default();
        Ok(file.to_string_lossy().into_owned())
    }

    /// Replaces the song's file in one step, so a crash leaves the old one or the new one.
    pub fn save(&self, project: &Project) -> io::Result<()> {
        files::create_dir_all(&self.songs)?;
        let path = self.path(&project.name);
        let draft = path.with_extension("draft");
        files::write(&draft, project.to_json())?;
        files::rename(&draft, &path)
    }

    /// `wanted`, or the same with a number when another song has that name.
    pub fn free_name(&self, wanted: &str) -> String {
        let wanted = file_name(wanted);
        (1..)
            .map(|n| match n {
                1 => wanted.clone(),
                n => format!("{wanted} {n}"),
            })
            .find(|name| !self.has(name))
            .unwrap_or(wanted)
    }

    /// Gives a song another name, its file too, and returns the name it got.
    pub fn rename(&self, old: &str, new: &str) -> io::Result<String> {
        let new = file_name(new);
        if new == file_name(old) {
            return Ok(new);
        }
        // On a disk that ignores case, "beat" and "Beat" are one file, which is this song's own.
        let same_file = new.to_lowercase() == file_name(old).to_lowercase();
        let name = if same_file { new } else { self.free_name(&new) };
        if self.has(old) {
            files::rename(self.path(old), self.path(&name))?;
        }
        Ok(name)
    }

    /// The folder for audio, made if need be.
    pub fn recordings(&self) -> io::Result<PathBuf> {
        files::create_dir_all(&self.recordings)?;
        Ok(self.recordings.clone())
    }

    /// A new WAV file for audio.
    pub fn recording(&self, song: &str, kind: &str) -> io::Result<PathBuf> {
        free_file(&self.recordings()?, &format!("{song} {kind}"), "wav")
    }
}

/// A file that is not there yet: "Song mix 1.wav", then 2 and so on.
pub fn free_file(folder: &Path, name: &str, extension: &str) -> io::Result<PathBuf> {
    let name = file_name(name);
    (1..)
        .map(|n| folder.join(format!("{name} {n}.{extension}")))
        .find(|path| !files::exists(path))
        .ok_or_else(|| io::Error::other("no free file name"))
}

/// `name` as a file may be called on any system.
fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .take(60)
        .collect();
    let safe = safe.trim().trim_start_matches('.').trim_end_matches('.');
    if safe.is_empty() {
        "Untitled".into()
    } else {
        safe.into()
    }
}

/// An empty folder that goes away with the test that made it.
#[cfg(test)]
pub(crate) struct TestFolder(pub PathBuf);

#[cfg(test)]
impl TestFolder {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("funk-foundry-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_song_opens_again() {
        let folder = TestFolder::new("saved");
        let library = Library::new(&folder.0);
        assert!(library.songs().is_empty());
        let mut project = Project::new("Night / Drive");
        library.save(&project).unwrap();
        assert_eq!(library.songs(), ["Night - Drive"]);
        project.name = "Night - Drive".into();
        assert_eq!(library.open("Night - Drive"), Ok(project));
        assert!(library.open("missing").is_err());
    }

    #[test]
    fn a_rename_never_lands_on_another_song() {
        let folder = TestFolder::new("rename");
        let library = Library::new(&folder.0);
        library.save(&Project::new("A")).unwrap();
        library.save(&Project::new("B")).unwrap();
        assert_eq!(library.rename("A", "B").unwrap(), "B 2");
        assert_eq!(library.rename("B", "b").unwrap(), "b");
        let mut songs = library.songs();
        songs.sort();
        assert_eq!(songs, ["B 2", "b"]);
    }

    #[test]
    fn a_song_takes_its_sounds_along() {
        let folder = TestFolder::new("sounds");
        let library = Library::new(&folder.0);
        let path = folder.0.join("clank.wav");
        let mut writer = Writer::create(&path, 22_050).unwrap();
        for _ in 0..2205 {
            writer.push([0.5, -0.5]).unwrap();
        }
        writer.flush().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let (sound, cut) = library.import_sound("clank.wav", &bytes, 9).unwrap();
        assert!(!cut);
        assert_eq!(sound.file, "clank 1.wav");
        let mut project = Project::new("A");
        project.sounds.push(sound);
        library.save(&project).unwrap();
        let read = library.open("A").unwrap();
        assert_eq!(read.sound(9).unwrap().sample.as_ref().unwrap().rate, 22_050);
        assert!(read.missing_sounds().is_empty());
        assert_eq!(read.sounds[0].end, project.sounds[0].end);

        project.sounds[0].file = "../clank.wav".into();
        library.save(&project).unwrap();
        let read = library.open("A").unwrap();
        assert_eq!(read.missing_sounds(), ["-clank.wav"], "outside the folder");
    }

    #[test]
    fn every_recording_gets_its_own_file() {
        let folder = TestFolder::new("recording");
        let library = Library::new(&folder.0);
        let first = library.recording("A", "mix").unwrap();
        std::fs::write(&first, "").unwrap();
        assert_ne!(library.recording("A", "mix").unwrap(), first);
        assert!(first.ends_with("Recordings/A mix 1.wav"));
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        for name in ["../../x", "..", "", "a/b", ".hidden"] {
            let safe = file_name(name);
            assert!(!safe.contains('/') && !safe.starts_with('.') && !safe.is_empty());
        }
    }
}

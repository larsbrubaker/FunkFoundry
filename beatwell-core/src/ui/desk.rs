//! What happens to whole songs: opening, naming, recording and exporting them.

use crate::demo;
use crate::hub::Hub;
use crate::library::Library;
use crate::mixdown::{self, What};
use crate::song::Project;
use crate::synth::Feedback;
use crate::tape::Tape;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

const LONGEST_NAME: usize = 40;

/// What is being given a name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Naming {
    Song,
    Clip(usize),
}

pub struct Desk {
    hub: Hub,
    library: Library,
    tape: Option<Tape>,
    export: Option<JoinHandle<Result<(PathBuf, f64), String>>>,
    /// The saved songs, while their list is open, and how far it is scrolled.
    pub songs: Option<(Vec<String>, usize)>,
    pub naming: Option<(Naming, String)>,
}

impl Desk {
    pub fn new(hub: Hub, library: Library) -> Self {
        Self {
            hub,
            library,
            tape: None,
            export: None,
            songs: None,
            naming: None,
        }
    }

    fn say(&self, text: String) {
        self.hub.lock().hint = Some(text);
    }

    pub fn taping(&self) -> bool {
        self.tape.is_some()
    }

    pub fn exporting(&self) -> bool {
        self.export.is_some()
    }

    pub fn toggle_songs(&mut self) {
        self.songs = match self.songs {
            Some(_) => None,
            None => {
                self.hub.save(&self.library, true);
                Some((self.library.songs(), 0))
            }
        };
    }

    fn switch_to(&mut self, project: Project) {
        self.hub.save(&self.library, true);
        self.hub.lock().open(project);
        self.songs = None;
    }

    pub fn open(&mut self, name: &str) {
        // The song in hand may be the very one, not written yet.
        self.hub.save(&self.library, true);
        match self.library.open(name) {
            Ok(project) => {
                self.switch_to(project);
                // Saved again, so the song opened last is the one to start with next time.
                self.hub.lock().session.touch();
            }
            Err(problem) => self.say(format!("\"{name}\" cannot be opened: {problem}")),
        }
    }

    pub fn new_song(&mut self) {
        self.hub.save(&self.library, true);
        let name = self.library.free_name("New song");
        self.switch_to(Project::new(&name));
    }

    pub fn open_demo(&mut self) {
        let mut demo = demo::song();
        demo.name = self.library.free_name(&demo.name);
        self.switch_to(demo);
        let mut state = self.hub.lock();
        state.session.touch();
        state.set_song_mode(true);
    }

    pub fn start_naming(&mut self, what: Naming) {
        let state = self.hub.lock();
        let project = &state.session.project;
        let name = match what {
            Naming::Song => project.name.clone(),
            Naming::Clip(i) => project.clips[i].name.clone(),
        };
        drop(state);
        self.naming = Some((what, name));
    }

    pub fn type_name(&mut self, text: &str) {
        if let Some((_, name)) = &mut self.naming {
            for c in text.chars().filter(|c| !c.is_control()) {
                if name.chars().count() < LONGEST_NAME {
                    name.push(c);
                }
            }
        }
    }

    pub fn finish_naming(&mut self) {
        let Some((what, name)) = self.naming.take() else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        match what {
            Naming::Clip(i) => {
                let mut state = self.hub.lock();
                state.session.checkpoint();
                state.session.project.clips[i].name = name.chars().take(16).collect();
                state.session.touch();
                state.session.drop_idle_checkpoint();
            }
            Naming::Song => {
                self.hub.save(&self.library, true);
                let old = self.hub.lock().session.project.name.clone();
                match self.library.rename(&old, name) {
                    Ok(name) => {
                        let mut state = self.hub.lock();
                        state.session.project.name = name;
                        state.session.touch();
                    }
                    Err(error) => self.say(format!("The song was not renamed: {error}")),
                }
            }
        }
    }

    fn new_file(&self, kind: &str) -> Result<PathBuf, String> {
        let name = self.hub.lock().session.project.name.clone();
        self.library
            .recording(&name, kind)
            .map_err(|e| e.to_string())
    }

    /// Starts or ends the recording of what is being played.
    pub fn toggle_tape(&mut self, feedback: Option<&mut Feedback>) {
        let Some(feedback) = feedback else {
            self.say("There is no sound to record".into());
            return;
        };
        if let Some(tape) = self.tape.take() {
            let path = tape.path().to_path_buf();
            match tape.finish(feedback) {
                Ok(seconds) => self.say(saved(&path, seconds)),
                Err(problem) => self.say(format!("The recording has a problem: {problem}")),
            }
            return;
        }
        let started = self
            .new_file("live")
            .and_then(|path| Tape::start(feedback, path));
        match started {
            Ok(tape) => {
                self.tape = Some(tape);
                self.say("Recording everything you play: press REC AUDIO again to finish".into());
            }
            Err(problem) => self.say(format!("Recording did not start: {problem}")),
        }
    }

    /// Writes the song, or the shown clip while there is no song, on a thread of its own.
    pub fn export(&mut self) {
        if self.export.is_some() {
            return;
        }
        let (project, clip) = {
            let state = self.hub.lock();
            (state.session.project.clone(), state.session.clip)
        };
        let (what, kind) = if !project.song.is_empty() {
            (What::Song, "mix".to_string())
        } else if project.clips[clip].notes.is_empty() {
            self.say("There is nothing to export yet".into());
            return;
        } else {
            (What::Clip(clip), project.clips[clip].name.clone())
        };
        match self.new_file(&kind) {
            Ok(path) => {
                self.export = Some(thread::spawn(move || {
                    let seconds = mixdown::save(&project, what, &path);
                    agg_gui::animation::signal_async_state_change();
                    seconds.map(|seconds| (path, seconds))
                }));
            }
            Err(problem) => self.say(format!("Export did not start: {problem}")),
        }
    }

    /// Looks after work that ends by itself; called every frame.
    pub fn poll(&mut self, feedback: Option<&mut Feedback>) {
        if self.export.as_ref().is_some_and(JoinHandle::is_finished) {
            let done = self.export.take().map(JoinHandle::join);
            match done {
                Some(Ok(Ok((path, seconds)))) => self.say(saved(&path, seconds)),
                Some(Ok(Err(problem))) => self.say(format!("Export failed: {problem}")),
                _ => self.say("Export failed".into()),
            }
        }
        if self.tape.as_ref().is_some_and(Tape::ended) {
            self.toggle_tape(feedback);
        }
    }
}

fn saved(path: &Path, seconds: f64) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let folder = path.parent().and_then(Path::parent);
    let folder = folder.and_then(Path::file_name).unwrap_or_default();
    format!(
        "Saved {} in {}/Recordings, {}:{:02}",
        name,
        folder.to_string_lossy(),
        seconds as u64 / 60,
        seconds as u64 % 60
    )
}

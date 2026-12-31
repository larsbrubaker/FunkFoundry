//! What happens to whole songs: opening, naming, recording and exporting them.

use crate::demo;
use crate::files;
use crate::hub::Hub;
use crate::library::Library;
use crate::mixdown::{Format, Saving, What};
use crate::song::Project;
use crate::synth::Feedback;
use crate::tape::Tape;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

const LONGEST_NAME: usize = 40;

/// Asks for the file an export goes to, given a name to suggest. The answer comes later; if the
/// sender goes without one, the user changed their mind.
pub type SaveAs = Box<dyn Fn(&str, Format) -> Receiver<PathBuf>>;

/// Asks for a sound file. The answer, its name and what is in it, comes later or not at all.
pub type OpenSound = Box<dyn Fn() -> Receiver<Opened>>;
pub type Opened = (String, Result<Vec<u8>, String>);

/// The shell's ways to ask the user for files.
pub struct Dialogs {
    pub save_as: SaveAs,
    pub open_sound: OpenSound,
}

/// Far more than the longest sound that is kept; reading a film would only hold up the app.
const LARGEST_SOUND: u64 = 200_000_000;

/// The bytes of a sound file.
pub fn read_sound(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    if size > LARGEST_SOUND {
        return Err("it is too large".into());
    }
    files::read(path).map_err(|e| e.to_string())
}

/// An export waiting for its place.
struct Asking {
    answer: Receiver<PathBuf>,
    project: Project,
    what: What,
    format: Format,
}

/// What is being given a name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Naming {
    Song,
    Clip(usize),
}

/// An export being written: by a thread, or in a browser, which has none here, a little every frame.
struct Export {
    path: PathBuf,
    #[cfg(not(target_arch = "wasm32"))]
    worker: std::thread::JoinHandle<Result<f64, String>>,
    #[cfg(target_arch = "wasm32")]
    saving: Box<Saving>,
}

impl Export {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(path: PathBuf, mut saving: Saving) -> Self {
        let worker = std::thread::spawn(move || {
            let done = loop {
                if let Some(done) = saving.step().transpose() {
                    break done;
                }
            };
            agg_gui::animation::signal_async_state_change();
            done
        });
        Self { path, worker }
    }

    #[cfg(target_arch = "wasm32")]
    fn new(path: PathBuf, saving: Saving) -> Self {
        let saving = Box::new(saving);
        Self { path, saving }
    }

    /// The length in seconds or what went wrong, once it is over.
    #[cfg(not(target_arch = "wasm32"))]
    fn poll(self) -> Result<Result<f64, String>, Self> {
        if !self.worker.is_finished() {
            return Err(self);
        }
        let failed = |_| Err("the writer stopped".into());
        Ok(self.worker.join().unwrap_or_else(failed))
    }

    #[cfg(target_arch = "wasm32")]
    fn poll(mut self) -> Result<Result<f64, String>, Self> {
        // Leaves time to draw, and to keep what is being played going.
        let start = web_time::Instant::now();
        while start.elapsed().as_millis() < 8 {
            if let Some(done) = self.saving.step().transpose() {
                return Ok(done);
            }
        }
        agg_gui::animation::request_draw();
        Err(self)
    }
}

pub struct Desk {
    hub: Hub,
    library: Library,
    dialogs: Dialogs,
    /// The pad a sound is being chosen for.
    opening: Option<(usize, Receiver<Opened>)>,
    asking: Option<Asking>,
    tape: Option<Tape>,
    export: Option<Export>,
    /// The saved songs, while their list is open, and how far it is scrolled.
    pub songs: Option<(Vec<String>, usize)>,
    pub naming: Option<(Naming, String)>,
}

impl Desk {
    pub fn new(hub: Hub, library: Library, dialogs: Dialogs) -> Self {
        Self {
            hub,
            library,
            dialogs,
            opening: None,
            asking: None,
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
        self.asking.is_some() || self.export.is_some()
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

    /// Asks for a sound for `pad`.
    pub fn load_sound(&mut self, pad: usize) {
        self.opening = Some((pad, (self.dialogs.open_sound)()));
    }

    /// Puts a sound file on a pad, and lets it be heard.
    pub fn give_sound(&self, pad: usize, name: &str, bytes: Result<Vec<u8>, String>) {
        let taken = bytes.and_then(|b| self.library.import_sound(name, &b, pad as u8));
        match taken {
            Ok((sound, cut)) => {
                let mut state = self.hub.lock();
                state.set_sound(pad, Some(sound));
                state.audition(pad, 100);
                state.silence(pad);
                if cut {
                    state.hint = Some(format!("Only the first 30 seconds of {name} were kept"));
                }
            }
            Err(problem) => self.say(format!("{name} cannot be loaded: {problem}")),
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

    /// What an export would be of: the song, or the shown clip while there is no song.
    fn exportable(&self) -> Option<What> {
        let state = self.hub.lock();
        let (project, clip) = (&state.session.project, state.session.clip);
        if !project.song.is_empty() {
            Some(What::Song)
        } else {
            (!project.clips[clip].notes.is_empty()).then_some(What::Clip(clip))
        }
    }

    /// Whether an export can start now; if there is nothing to export, says so.
    pub fn can_export(&self) -> bool {
        if self.exporting() {
            return false;
        }
        let something = self.exportable().is_some();
        if !something {
            self.say("There is nothing to export yet".into());
        }
        something
    }

    /// Asks where to put the music as it is now.
    pub fn export(&mut self, format: Format) {
        let Some(what) = self.exportable() else {
            return;
        };
        let project = self.hub.lock().session.project.clone();
        let kind = match what {
            What::Song => "mix",
            What::Clip(clip) => &project.clips[clip].name,
        };
        let answer = (self.dialogs.save_as)(&format!("{} {kind}", project.name), format);
        self.asking = Some(Asking {
            answer,
            project,
            what,
            format,
        });
    }

    /// Starts writing the file, once it is known where.
    fn export_to(&mut self, asked: Asking, mut path: PathBuf) {
        let Asking {
            project,
            what,
            format,
            ..
        } = asked;
        let extension = path.extension().unwrap_or_default();
        if !extension.eq_ignore_ascii_case(format.extension()) {
            path.as_mut_os_string()
                .push(format!(".{}", format.extension()));
            if files::exists(&path) {
                // The dialog asked about another name.
                self.say(format!("Export did not start: {} exists", path.display()));
                return;
            }
        }
        match Saving::start(&project, what, format, &path) {
            Ok(saving) => self.export = Some(Export::new(path, saving)),
            Err(problem) => self.say(format!("Export failed: {problem}")),
        }
    }

    /// Looks after work that ends by itself; called every frame.
    pub fn poll(&mut self, feedback: Option<&mut Feedback>) {
        if let Some((pad, answer)) = self.opening.take() {
            match answer.try_recv() {
                Ok((name, bytes)) => self.give_sound(pad, &name, bytes),
                Err(TryRecvError::Empty) => self.opening = Some((pad, answer)),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if let Some(asked) = self.asking.take() {
            match asked.answer.try_recv() {
                Ok(path) => self.export_to(asked, path),
                Err(TryRecvError::Empty) => self.asking = Some(asked),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if let Some(export) = self.export.take() {
            let path = export.path.clone();
            match export.poll() {
                Ok(Ok(seconds)) => self.say(saved(&path, seconds)),
                Ok(Err(problem)) => self.say(format!("Export failed: {problem}")),
                Err(export) => self.export = Some(export),
            }
        }
        if self.tape.as_mut().is_some_and(Tape::poll) {
            self.toggle_tape(feedback);
        }
    }
}

fn saved(path: &Path, seconds: f64) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let folder = path.parent().and_then(Path::file_name);
    format!(
        "Saved {} in {}, {}:{:02}",
        name,
        folder.unwrap_or_default().to_string_lossy(),
        seconds as u64 / 60,
        seconds as u64 % 60
    )
}

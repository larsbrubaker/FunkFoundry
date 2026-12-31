//! What is kept between runs besides the songs: the learned map of the unit, and where its knobs
//! and faders were.

use crate::demo;
use crate::files;
use crate::hub::{Hub, Positions};
use crate::layout::Layout;
use crate::library::Library;
use crate::song::Project;
use std::path::PathBuf;

const MAP: &str = "mpd26.json";
const POSITIONS: &str = "positions.json";

pub struct Settings {
    /// Without one nothing is kept.
    folder: Option<PathBuf>,
    library: Library,
}

impl Settings {
    pub fn new(folder: Option<PathBuf>, library: Library) -> Self {
        Self { folder, library }
    }

    fn read(&self, name: &str) -> Option<String> {
        files::read_to_string(self.folder.as_ref()?.join(name)).ok()
    }

    /// Begins where the last run ended: with its map, its positions and the song worked on last.
    /// Without any song it is a new one, or the demo if `show`.
    pub fn start(&self, show: bool) -> Hub {
        let map = self.read(MAP).and_then(|json| Layout::from_json(&json));
        let hub = Hub::new(map.unwrap_or_default());
        let positions = self.read(POSITIONS);
        let mut state = hub.lock();
        if let Some(p) = positions.and_then(|p| serde_json::from_str::<Positions>(&p).ok()) {
            state.restore(p);
        }
        let new = || Project::new(&self.library.free_name("New song"));
        let latest = self.library.songs().into_iter().next();
        let project = match latest.map(|name| (self.library.open(&name), name)) {
            Some((Ok(project), _)) => project,
            // One that cannot be read is left alone.
            Some((Err(problem), name)) => {
                state.hint = Some(format!("\"{name}\" cannot be opened: {problem}"));
                new()
            }
            None if show => demo::song(),
            None => new(),
        };
        state.open(project);
        drop(state);
        hub
    }

    /// Writes what changed and came to rest, or everything at once if `now`. Little enough, and
    /// seldom enough, to do on the interface's thread.
    pub fn save(&self, hub: &Hub, now: bool) {
        hub.save(&self.library, now);
        let (layout, positions) = {
            let mut state = hub.lock();
            if now {
                // Even a control still moving a moment ago.
                state.last_control = None;
            }
            (state.take_changed_layout(), state.take_settled_positions())
        };
        let texts = [
            (MAP, layout.map(|l| l.to_json())),
            (
                POSITIONS,
                positions.and_then(|p| serde_json::to_string(&p).ok()),
            ),
        ];
        for (name, text) in texts {
            let (Some(text), Some(folder)) = (text, &self.folder) else {
                continue;
            };
            let written =
                files::create_dir_all(folder).and_then(|()| files::write(folder.join(name), text));
            if let Err(error) = written {
                hub.lock().hint = Some(format!("{name} was not saved: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TestFolder;

    #[test]
    fn a_run_begins_where_the_last_one_ended() {
        let folder = TestFolder::new("settings");
        let settings = Settings::new(Some(folder.0.clone()), Library::new(&folder.0));
        assert!(settings.start(false).lock().session.project.is_empty());
        let hub = settings.start(true);
        let name = {
            let mut state = hub.lock();
            state.set_fader(2, 0.25);
            state.session.touch();
            state.session.project.name.clone()
        };
        settings.save(&hub, true);
        let hub = settings.start(false);
        let state = hub.lock();
        assert_eq!(state.session.project.name, name);
        assert!(!state.session.project.song.is_empty());
        assert_eq!(state.faders[2], 0.25);
    }
}

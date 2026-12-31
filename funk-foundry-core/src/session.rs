//! The song being worked on, what is selected in it, and the way back from every change.

use crate::sample::PadSound;
use crate::song::{Clip, Project, Section, CLIPS, MAX_SECTIONS, MAX_SECTION_BARS};
use web_time::{Duration, Instant};

const UNDO_STEPS: usize = 200;
/// How long the song must rest before it is saved.
const SETTLE: Duration = Duration::from_millis(600);

/// What undo brings back. The name and tempo are not part of it.
type Music = (Vec<Clip>, Vec<Section>, Vec<PadSound>);

pub struct Session {
    pub project: Project,
    /// The clip shown and recorded into.
    pub clip: usize,
    /// Whether the first take into an empty clip decides how long it is.
    pub auto_length: bool,
    /// Whether PLAY plays the song rather than the clip.
    pub song_mode: bool,
    /// The section the song starts from, and the one the song buttons change.
    pub section: usize,
    past: Vec<Music>,
    future: Vec<Music>,
    changed: Option<Instant>,
}

impl Session {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            clip: 0,
            auto_length: false,
            song_mode: false,
            section: 0,
            past: Vec::new(),
            future: Vec::new(),
            changed: None,
        }
    }

    pub fn current(&self) -> &Clip {
        &self.project.clips[self.clip]
    }

    pub fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    /// Remembers the music as it is, before a change that undo should take back in one step.
    pub fn checkpoint(&mut self) {
        if self.past.len() == UNDO_STEPS {
            self.past.remove(0);
        }
        self.past.push(self.music());
        self.future.clear();
    }

    /// Forgets the last checkpoint if nothing changed since, such as after a click that moved
    /// nothing.
    pub fn drop_idle_checkpoint(&mut self) {
        if self.past.last() == Some(&self.music()) {
            self.past.pop();
        }
    }

    fn music(&self) -> Music {
        (
            self.project.clips.clone(),
            self.project.song.clone(),
            self.project.sounds.clone(),
        )
    }

    fn put_back(&mut self, (clips, song, sounds): Music) {
        self.project.clips = clips;
        self.project.sounds = sounds;
        self.project.song = song;
        self.section = self.section.min(self.project.song.len().saturating_sub(1));
        self.touch();
    }

    pub fn undo(&mut self) -> bool {
        let Some(music) = self.past.pop() else {
            return false;
        };
        self.future.push(self.music());
        self.put_back(music);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(music) = self.future.pop() else {
            return false;
        };
        self.past.push(self.music());
        self.put_back(music);
        true
    }

    /// The song, once, when it changed and came to rest; at once if `now`.
    pub fn take_unsaved(&mut self, now: bool) -> Option<Project> {
        let since = self.changed?;
        if !now && since.elapsed() < SETTLE {
            return None;
        }
        self.changed = None;
        Some(self.project.clone())
    }

    pub fn unsaved(&self) -> bool {
        self.changed.is_some()
    }

    pub fn clip_mut(&mut self) -> &mut Clip {
        self.touch();
        &mut self.project.clips[self.clip]
    }

    /// Makes the clip longer or shorter without losing notes: see [`Clip::set_bars`].
    pub fn set_bars(&mut self, bars: usize) {
        self.checkpoint();
        let clip = self.clip_mut();
        let was = clip.bars;
        clip.set_bars(bars);
        let bars = clip.bars;
        // Sections that played it whole still do.
        let index = self.clip;
        for section in &mut self.project.song {
            if section.clip == index && section.bars % was == 0 {
                section.bars = (section.bars / was * bars).min(MAX_SECTION_BARS);
            }
        }
        self.drop_idle_checkpoint();
    }

    /// Copies the shown clip into the first empty one and shows that.
    pub fn copy_clip(&mut self) -> bool {
        !self.current().notes.is_empty() && self.paste_clip(self.current().clone()).is_some()
    }

    /// Puts a copy of `clip` into the shown slot, or if that is in use the first empty one, and
    /// shows it.
    pub fn paste_clip(&mut self, mut clip: Clip) -> Option<usize> {
        let empty = |i: &usize| self.project.clips[*i].vacant();
        let to = std::iter::once(self.clip).chain(0..CLIPS).find(empty)?;
        self.checkpoint();
        clip.name = format!("{} copy", clip.name).chars().take(16).collect();
        self.project.clips[to] = clip;
        self.clip = to;
        self.touch();
        Some(to)
    }

    pub fn insert_section(&mut self, at: usize, section: Section) -> bool {
        if self.project.song.len() >= MAX_SECTIONS || at > self.project.song.len() {
            return false;
        }
        self.checkpoint();
        self.project.song.insert(at, section);
        self.section = at;
        self.touch();
        true
    }

    /// Adds every clip that has notes to the end of the song.
    pub fn add_all_clips(&mut self) {
        self.checkpoint();
        for (i, clip) in self.project.clips.iter().enumerate() {
            if !clip.notes.is_empty() && self.project.song.len() < MAX_SECTIONS {
                self.project.song.push(Section::new(i, clip.bars));
            }
        }
        self.touch();
        self.drop_idle_checkpoint();
    }

    pub fn clear_clip(&mut self) {
        self.checkpoint();
        self.clip_mut().clear();
        self.drop_idle_checkpoint();
    }

    /// Adds the clip to the end of the song.
    pub fn add_section(&mut self, clip: usize) -> bool {
        if self.project.song.len() >= MAX_SECTIONS {
            return false;
        }
        self.checkpoint();
        let bars = self.project.clips[clip].bars;
        self.project.song.push(Section::new(clip, bars));
        self.touch();
        true
    }

    pub fn change_section(&mut self, i: usize, change: impl FnOnce(&mut Section)) {
        if i >= self.project.song.len() {
            return;
        }
        self.checkpoint();
        let section = &mut self.project.song[i];
        change(section);
        section.bars = section.bars.clamp(1, MAX_SECTION_BARS);
        self.touch();
        self.drop_idle_checkpoint();
    }

    pub fn remove_section(&mut self, i: usize) {
        if i < self.project.song.len() {
            self.checkpoint();
            self.project.song.remove(i);
            self.section = self.section.min(self.project.song.len().saturating_sub(1));
            self.touch();
        }
    }

    /// Puts section `from` where `to` is.
    pub fn move_section(&mut self, from: usize, to: usize) {
        let count = self.project.song.len();
        if from < count && to < count && from != to {
            self.checkpoint();
            let section = self.project.song.remove(from);
            self.project.song.insert(to, section);
            self.section = to;
            self.touch();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::Note;

    fn session(beats: &[f64]) -> Session {
        let mut session = Session::new(Project::new("Test"));
        for beat in beats {
            session.clip_mut().put(Note {
                beat: *beat,
                length: 0.25,
                pad: 0,
                velocity: 100,
            });
        }
        session
    }

    fn beats(session: &Session) -> Vec<f64> {
        let mut beats: Vec<f64> = session.current().notes.iter().map(|n| n.beat).collect();
        beats.sort_by(f64::total_cmp);
        beats
    }

    #[test]
    fn a_longer_clip_repeats_and_a_shorter_one_keeps_the_rest() {
        let mut session = session(&[0.0, 5.0]);
        session.set_bars(4);
        assert_eq!(beats(&session), [0.0, 5.0, 8.0, 13.0]);
        session.set_bars(1);
        assert_eq!(beats(&session), [0.0]);
        // Saved and opened, too.
        session.project = Project::from_json(&session.project.to_json()).unwrap();
        session.set_bars(2);
        assert_eq!(beats(&session), [0.0, 5.0]);
        session.set_bars(8);
        let all = [0.0, 5.0, 8.0, 13.0, 16.0, 21.0, 24.0, 29.0];
        assert_eq!(beats(&session), all);
        assert_eq!(session.current().spare_bars, 0);
    }

    #[test]
    fn an_empty_bar_kept_aside_comes_back_empty() {
        let mut session = session(&[0.0, 13.0]);
        session.clip_mut().bars = 4;
        session.set_bars(1);
        session.set_bars(2);
        assert_eq!(beats(&session), [0.0]);
        session.set_bars(4);
        assert_eq!(beats(&session), [0.0, 13.0]);
    }

    #[test]
    fn a_change_to_a_repeating_clip_is_repeated_too() {
        let mut session = session(&[0.0]);
        session.set_bars(4);
        session.set_bars(2);
        assert_eq!(session.current().spare_bars, 0);
        session.clip_mut().notes[0].beat = 1.0;
        session.set_bars(4);
        assert_eq!(beats(&session), [1.0, 9.0]);
    }

    #[test]
    fn a_clip_with_only_hidden_notes_is_not_overwritten() {
        let mut session = session(&[5.0]);
        session.set_bars(1);
        let mut other = session.current().clone();
        other.clear();
        assert_eq!(session.paste_clip(other), Some(1));
        assert_eq!(session.project.clips[0].spare.len(), 1);
    }

    #[test]
    fn undo_and_redo_walk_the_same_path() {
        let mut session = session(&[1.0]);
        session.clear_clip();
        session.add_section(3);
        assert!(session.undo() && session.undo());
        assert_eq!(beats(&session), [1.0]);
        assert!(!session.undo());
        assert!(session.redo() && session.redo());
        assert!(!session.redo());
        assert!(beats(&session).is_empty());
        assert_eq!(session.project.song.len(), 1);
    }

    #[test]
    fn a_change_that_changes_nothing_leaves_no_step() {
        let mut session = session(&[1.0]);
        session.set_bars(2);
        assert!(!session.undo());
    }

    #[test]
    fn copying_goes_to_an_empty_clip_and_never_over_a_full_one() {
        let mut session = session(&[1.0]);
        for expected in 1..CLIPS {
            assert!(session.copy_clip());
            assert_eq!(session.clip, expected);
        }
        assert!(!session.copy_clip());
    }

    #[test]
    fn a_section_follows_the_length_of_its_clip() {
        let mut session = session(&[1.0]);
        session.add_section(0);
        session.change_section(0, |s| s.bars = 6);
        session.add_section(1);
        session.set_bars(4);
        assert_eq!(session.project.song[0].bars, 12);
        assert_eq!(session.project.song[1].bars, 2);
    }

    #[test]
    fn sections_move_and_go() {
        let mut session = session(&[]);
        (0..3).for_each(|i| assert!(session.add_section(i)));
        session.move_section(0, 2);
        let order = |s: &Session| s.project.song.iter().map(|s| s.clip).collect::<Vec<_>>();
        assert_eq!(order(&session), [1, 2, 0]);
        session.remove_section(1);
        assert_eq!(order(&session), [1, 0]);
    }
}

//! What the hub does to the song: recording pads into clips, playing, and changing it.

use super::{Held, State};
use crate::session::Session;
use crate::song::{
    Note, Project, Section, BAR, MAX_BARS, MAX_SECTIONS, SHORTEST, STEP, SWING, TEMPO_RANGE,
};
use crate::synth::player::Score;
use crate::synth::{Command, Shared};
use std::sync::atomic::Ordering::Relaxed;
use web_time::Instant;

impl State {
    pub(super) fn send_score(&mut self) {
        let score = Score::new(&self.session.project);
        self.send(Command::Score(Box::new(score)));
    }

    /// Changes the music, and lets the engine play on with the result.
    pub fn edit<R>(&mut self, change: impl FnOnce(&mut Session) -> R) -> R {
        let result = change(&mut self.session);
        self.send_score();
        result
    }

    /// Writes a hit into the clip that is playing. The first one starts a stopped loop.
    pub(super) fn record(&mut self, pad: usize, velocity: u8) -> bool {
        let Some(shared) = self.shared() else {
            return false;
        };
        let (playing, since) = (shared.playing.load(Relaxed), shared.clock());
        let (mut beat, pass, clip) = if playing {
            (
                shared.beat(),
                shared.pass.load(Relaxed),
                shared.clip.load(Relaxed) as usize,
            )
        } else {
            (
                0.0,
                shared.pass.load(Relaxed).wrapping_add(1),
                self.session.clip,
            )
        };
        if !playing {
            self.start(false, 0.0);
        }
        let project = &self.session.project;
        if beat < -STEP / 2.0 {
            // Still counting in.
            return false;
        } else if beat < 0.0 {
            beat = 0.0;
        } else if let Some(snap) = self.snap {
            beat = snap.nearest(beat, project.swing);
        }
        if beat >= project.clips[clip].length() {
            beat = 0.0;
        }
        if self.take != Some(pass) {
            self.session.checkpoint();
            self.take = Some(pass);
        }
        self.session.touch();
        if self.session.auto_length && self.session.project.clips[clip].vacant() {
            // As long as can be, until REC says where it ends.
            self.session.project.clips[clip].bars = MAX_BARS;
            self.growing = Some(clip);
        }
        let note = Note {
            beat,
            length: STEP,
            pad: pad as u8,
            velocity,
        };
        if self.session.project.clips[clip].put(note).is_none() {
            self.hint = Some("This clip is full".into());
            return false;
        }
        self.held.push(Held {
            pad,
            clip,
            beat,
            since,
        });
        true
    }

    pub(super) fn start(&mut self, song: bool, beat: f64) {
        self.send(Command::Play {
            song,
            section: self.session.section,
            beat,
        });
    }

    pub(super) fn set_recording(&mut self, on: bool) {
        self.collect_rolls();
        self.recording = on;
        self.take = None;
        self.send(Command::Recording(on));
    }

    /// Ends a clip whose length was left open at the nearest bar line that keeps what was played.
    fn finish_length(&mut self) {
        let Some(clip) = self.growing.take() else {
            return;
        };
        let Some(beat) = self
            .shared()
            .filter(|s| s.playing.load(Relaxed))
            .map(Shared::beat)
        else {
            return;
        };
        // Once round, it has its full length already.
        let once_round = self.shared().map(|s| s.pass.load(Relaxed)) != self.take;
        if once_round {
            return;
        }
        self.edit(|session| {
            let clip = &mut session.project.clips[clip];
            // REC is pressed on the next bar's first beat, or a little after.
            clip.bars = (((beat - 0.6) / BAR).ceil().max(1.0) as usize).min(MAX_BARS);
            let end = clip.length();
            clip.notes.retain(|n| n.beat < end);
            clip.turns.retain(|t| t.beat < end);
            session.touch();
        });
    }

    pub(super) fn toggle_record(&mut self) {
        if self.launching {
            self.toggle_performance();
            return;
        }
        if self.recording {
            self.finish_length();
            self.set_recording(false);
            return;
        }
        if self.session.song_mode {
            // Recording is always into a clip.
            self.set_song_mode(false);
        }
        self.set_recording(true);
        if !self.playing() {
            if self.click {
                self.start(false, -4.0);
            } else if !self.session.current().notes.is_empty() {
                self.start(false, 0.0);
            }
        }
    }

    pub fn stop(&mut self) {
        self.finish_length();
        self.finish_performance();
        self.set_recording(false);
        self.held.clear();
        self.send(Command::Stop);
    }

    pub fn play(&mut self) {
        if self.session.song_mode && self.session.project.song.is_empty() {
            self.explain_empty_song();
            return;
        }
        self.start(self.session.song_mode, 0.0);
    }

    pub fn set_song_mode(&mut self, on: bool) {
        if self.session.song_mode != on {
            self.stop();
            self.session.song_mode = on;
        }
        if on && self.session.project.song.is_empty() {
            self.explain_empty_song();
        }
    }

    /// Says what the song needs before it can play.
    fn explain_empty_song(&mut self) {
        self.song_wanted = Some(Instant::now());
        let clips = &self.session.project.clips;
        self.hint = Some(if clips.iter().all(|c| c.notes.is_empty()) {
            "Nothing to play yet: record a clip, then ADD THIS CLIP on the ARRANGE page".into()
        } else {
            "The song is empty: press ADD THIS CLIP on the ARRANGE page to build it".into()
        });
    }

    /// Changes the order of the song. `goes` says where a section went, so that the one playing
    /// plays on.
    fn rearrange<R>(
        &mut self,
        goes: impl Fn(usize) -> usize,
        change: impl FnOnce(&mut Session) -> R,
    ) -> R {
        let playing = self
            .shared()
            .filter(|s| s.playing.load(Relaxed) && s.song_mode.load(Relaxed))
            .map(|s| s.section.load(Relaxed) as usize);
        if let Some(section) = playing {
            self.send(Command::Section(goes(section)));
        }
        self.edit(change)
    }

    pub fn move_section(&mut self, from: usize, to: usize) {
        let goes = |i: usize| {
            if i == from {
                return to;
            }
            let without = i - usize::from(i > from);
            without + usize::from(without >= to)
        };
        self.rearrange(goes, |s| s.move_section(from, to));
    }

    pub fn remove_section(&mut self, at: usize) {
        self.rearrange(|i| i - usize::from(i > at), |s| s.remove_section(at));
    }

    pub fn insert_section(&mut self, at: usize, section: Section) -> bool {
        if self.session.project.song.len() >= MAX_SECTIONS {
            return false;
        }
        self.rearrange(
            |i| i + usize::from(i >= at),
            |s| s.insert_section(at, section),
        )
    }

    /// Shows a clip. While another one plays, the change is heard when that one ends.
    pub fn select_clip(&mut self, clip: usize) {
        self.session.clip = clip;
        self.send(Command::Select(clip as u8));
    }

    pub fn undo(&mut self) {
        self.take = None;
        self.held.clear();
        if !self.edit(Session::undo) {
            self.hint = Some("Nothing left to undo".into());
        }
    }

    pub fn redo(&mut self) {
        self.take = None;
        self.edit(Session::redo);
    }

    /// Takes up another song. Controls the unit has reported stay where they are.
    pub fn open(&mut self, project: Project) {
        self.stop();
        self.session = Session::new(project);
        self.played.clear();
        if let Some(mix) = self.session.project.mix {
            for i in 0..6 {
                if !self.faders_known[i] {
                    self.faders[i] = mix.faders[i].clamp(0.0, 1.0);
                }
                if !self.knobs_known[i] {
                    self.knobs[i] = mix.knobs[i].clamp(0.0, 1.0);
                }
            }
        }
        self.send_all();
        self.tell_missing();
    }

    pub fn set_bars(&mut self, bars: usize) {
        self.edit(|s| s.set_bars(bars));
        let clip = self.session.current();
        if clip.spare_bars > 0 {
            let (n, bars) = (clip.spare.len(), clip.spare_bars);
            let notes = if n == 1 { "note is" } else { "notes are" };
            self.hint = Some(format!(
                "{n} {notes} hidden, not lost: {bars} BARS brings everything back"
            ));
        }
    }

    pub fn set_kit(&mut self, kit: usize) {
        self.edit(|session| {
            session.checkpoint();
            session.clip_mut().kit = kit;
            session.drop_idle_checkpoint();
        });
    }

    pub fn set_bpm(&mut self, bpm: f32) {
        self.session.project.bpm = bpm.clamp(TEMPO_RANGE.0, TEMPO_RANGE.1);
        self.session.touch();
        self.send(Command::Bpm(self.session.project.bpm));
    }

    pub fn set_swing(&mut self, swing: f32) {
        self.edit(|session| {
            session.project.swing = swing.clamp(SWING.0, SWING.1);
            session.touch();
        });
    }

    pub fn set_loose(&mut self, loose: f32) {
        self.edit(|session| {
            session.project.loose = loose.clamp(0.0, 100.0);
            session.touch();
        });
    }

    /// Gives a recorded note the length its pad was held for.
    pub(super) fn end_held(&mut self, pad: usize) {
        let Some(i) = self.held.iter().position(|h| h.pad == pad) else {
            return;
        };
        let held = self.held.swap_remove(i);
        let now = self.shared().map_or(held.since, Shared::clock);
        self.edit(|session| {
            let clip = &mut session.project.clips[held.clip];
            let length = (now - held.since).clamp(SHORTEST, clip.length());
            let own = |n: &&mut Note| n.pad as usize == pad && n.beat == held.beat;
            if let Some(note) = clip.notes.iter_mut().find(own) {
                note.length = length;
                session.touch();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hub;
    use crate::song::{Note, SNAPS, STEP};
    use crate::synth::{channel, Engine, Feedback};
    use crate::Layout;

    struct Rig {
        hub: Hub,
        engine: Engine,
        feedback: Feedback,
    }

    impl Rig {
        fn new() -> Self {
            let hub = Hub::new(Layout::default());
            let (remote, engine, feedback) = channel(48_000.0);
            hub.lock().attach(remote, "test".into());
            hub.lock().set_bpm(120.0);
            Self {
                hub,
                engine,
                feedback,
            }
        }

        /// Half a second a beat. Returns the pads the music struck meanwhile.
        fn beats(&mut self, beats: f64) -> Vec<u8> {
            for _ in 0..(beats * 24_000.0 / 128.0).round() as usize {
                self.engine.render(&mut [0.0; 256], 2);
            }
            std::iter::from_fn(|| self.feedback.strikes.pop().ok())
                .map(|(pad, _)| pad)
                .collect()
        }

        fn hit(&mut self, pad: usize) {
            self.hub.lock().strike(pad, 100);
        }

        fn notes(&self) -> Vec<(u8, f64)> {
            let state = self.hub.lock();
            state
                .session
                .current()
                .notes
                .iter()
                .map(|n| (n.pad, n.beat))
                .collect()
        }
    }

    #[test]
    fn the_first_hit_starts_the_loop_and_comes_back() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        assert!(rig.beats(2.0).is_empty());
        rig.hit(5);
        rig.hit(6);
        assert!(rig.beats(7.9).is_empty(), "played by hand, so not doubled");
        assert_eq!(rig.beats(1.0), [5, 6]);
        assert_eq!(rig.notes(), [(5, 0.0), (6, 0.0)]);
    }

    #[test]
    fn a_hit_is_snapped_and_a_held_one_keeps_its_length() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(0);
        rig.beats(2.06);
        rig.hit(40);
        rig.beats(1.5);
        rig.hub.lock().release(40);
        assert_eq!(rig.notes(), [(0, 0.0), (40, 2.0)]);
        let length = rig.hub.lock().session.current().notes[1].length;
        assert!((length - 1.5).abs() < 0.02, "{length}");
    }

    #[test]
    fn undo_takes_back_one_time_round_the_loop() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(0);
        rig.beats(1.0);
        rig.hit(1);
        rig.beats(8.0);
        rig.hit(2);
        assert_eq!(rig.notes().len(), 3);
        rig.hub.lock().undo();
        assert_eq!(rig.notes().len(), 2);
        rig.hub.lock().undo();
        assert!(rig.notes().is_empty());
        rig.hub.lock().redo();
        assert_eq!(rig.notes().len(), 2);
    }

    #[test]
    fn with_the_click_on_a_bar_is_counted_in() {
        let mut rig = Rig::new();
        rig.hub.lock().set_click(true);
        rig.hub.lock().toggle_record();
        rig.beats(2.0);
        rig.hit(1);
        assert!(rig.notes().is_empty(), "too early to count");
        rig.beats(1.95);
        rig.hit(2);
        rig.beats(1.05);
        rig.hit(3);
        assert_eq!(rig.notes(), [(2, 0.0), (3, 1.0)]);
    }

    #[test]
    fn hits_go_into_the_clip_that_sounds_not_the_one_shown() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(0);
        rig.beats(2.0);
        rig.hub.lock().select_clip(3);
        rig.hit(1);
        let count = |rig: &Rig, i: usize| rig.hub.lock().session.project.clips[i].notes.len();
        assert_eq!((count(&rig, 0), count(&rig, 3)), (2, 0));
        rig.beats(7.0);
        rig.hit(2);
        assert_eq!((count(&rig, 0), count(&rig, 3)), (2, 1));
    }

    #[test]
    fn an_empty_song_says_so_instead_of_playing() {
        let mut rig = Rig::new();
        rig.hub.lock().set_song_mode(true);
        rig.hub.lock().play();
        rig.beats(0.1);
        assert!(!rig.hub.lock().playing());
        assert!(rig.hub.lock().hint.is_some());
        rig.hub.lock().edit(|s| s.add_section(0));
        rig.hub.lock().play();
        rig.beats(0.1);
        assert!(rig.hub.lock().playing());
        rig.beats(8.0);
        assert!(!rig.hub.lock().playing(), "over");
    }

    #[test]
    fn the_playing_time_decides_the_length_when_it_is_left_open() {
        // Pressed a little early and a little late, both mean two bars.
        for pressed in [7.8, 8.3] {
            let mut rig = Rig::new();
            rig.hub.lock().session.auto_length = true;
            rig.hub.lock().toggle_record();
            rig.hit(0);
            rig.beats(6.0);
            rig.hit(1);
            rig.beats(pressed - 6.0);
            rig.hub.lock().toggle_record();
            assert_eq!(rig.hub.lock().session.current().bars, 2, "{pressed}");
            assert_eq!(rig.notes(), [(0, 0.0), (1, 6.0)]);
            // It goes round at once.
            let next = rig.beats(8.0);
            assert_eq!(next.len(), 2, "{pressed}: {next:?}");
            // The second take keeps the length.
            rig.hub.lock().toggle_record();
            rig.hit(2);
            rig.beats(1.0);
            rig.hub.lock().toggle_record();
            assert_eq!(rig.hub.lock().session.current().bars, 2);
        }
    }

    #[test]
    fn rearranging_the_song_does_not_disturb_the_section_playing() {
        let mut rig = Rig::new();
        for (clip, pad) in [(0, 1), (1, 2), (2, 3)] {
            rig.hub.lock().edit(|s| {
                s.project.clips[clip].put(Note {
                    beat: 4.0,
                    length: STEP,
                    pad,
                    velocity: 100,
                });
                s.add_section(clip);
            });
        }
        rig.hub.lock().session.section = 1;
        rig.hub.lock().set_song_mode(true);
        rig.hub.lock().play();
        rig.beats(1.0);
        rig.hub.lock().move_section(0, 2);
        rig.beats(1.0);
        rig.hub.lock().move_section(0, 1);
        rig.beats(1.0);
        rig.hub.lock().remove_section(0);
        // Clip 1 goes on, then what now follows it.
        assert_eq!(rig.beats(12.5), [2, 1]);
    }

    #[test]
    fn a_new_sound_device_plays_the_same_song() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(7);
        let (remote, engine, feedback) = channel(48_000.0);
        rig.hub.lock().attach(remote, "other".into());
        (rig.engine, rig.feedback) = (engine, feedback);
        rig.hub.lock().play();
        assert_eq!(rig.beats(1.0), [7]);
    }

    #[test]
    fn hits_go_to_the_chosen_grid_and_are_not_doubled() {
        // A quarter, an eighth triplet and none, each hit well before its step.
        for (snap, early, step) in [
            (Some(SNAPS[0]), 1.6, 2.0),
            (Some(SNAPS[5]), 1.2, 4.0 / 3.0),
            (None, 1.6, 1.6),
        ] {
            let mut rig = Rig::new();
            rig.hub.lock().set_snap(snap);
            rig.hub.lock().toggle_record();
            rig.hit(0);
            rig.beats(early);
            rig.hit(7);
            let beat = rig.notes()[1].1;
            assert!((beat - step).abs() < 0.01, "{snap:?}: {beat}");
            assert!(rig.beats(2.0).is_empty(), "{snap:?}");
            assert_eq!(rig.beats(8.0), [0, 7], "{snap:?}");
        }
    }
}

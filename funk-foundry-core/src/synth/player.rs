//! Plays a [`Score`]: one clip round and round, or the whole song once.
//!
//! The score is made from the project on another thread and handed over whole, so nothing is
//! allocated or freed here.

use super::kit::is_kick;
use crate::sample::{Cut, Sample};
use crate::song::{swung, Clip, Note, Project, Section, BAR, STEP};
use std::sync::Arc;

/// How much further than half a step a hit may be snapped forward: swing stretches some steps.
const SWUNG: f64 = 0.065;

pub struct Part {
    pub kit: usize,
    pub length: f64,
    /// With swing already in.
    pub notes: Vec<Note>,
    /// Where each knob is from which beat on, for those that were recorded.
    turns: [Vec<(f64, f32)>; 6],
}

/// How much louder or softer full looseness makes a note, at most.
const LOOSE_VELOCITY: f32 = 18.0;

/// Two numbers from -1 to 1, most often near 0, that are always the same for a note, so that the
/// song sounds the same each time and in an export.
fn chance(note: &Note, seed: u32) -> (f32, f32) {
    let mut state = seed
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((note.beat * 960.0).round() as u32)
        .wrapping_mul(0x85EB_CA6B)
        .wrapping_add(note.pad as u32 + 1);
    let mut next = || {
        state ^= state >> 15;
        state = state.wrapping_mul(0x2C1B_3C6D);
        state ^= state >> 12;
        state = state.wrapping_mul(0x297A_2D39);
        state ^= state >> 15;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut both = || next() + next() - 1.0;
    (both(), both())
}

impl Part {
    fn new(clip: &Clip, project: &Project, seed: u32) -> Self {
        let (loose, reach) = (project.loose / 100.0, project.loose_beats());
        let notes = clip.notes.iter().map(|n| {
            let beat = swung(n.beat, project.swing);
            if loose <= 0.0 {
                return Note { beat, ..*n };
            }
            let (time, force) = chance(n, seed);
            // The kick holds everything together, so it strays least.
            let share = if is_kick(n.pad as usize) { 0.35 } else { 1.0 };
            let moved = beat + time as f64 * reach * share;
            let velocity = n.velocity as f32 + force * loose * LOOSE_VELOCITY;
            Note {
                // Within the clip, or it would never be heard.
                beat: moved.clamp(0.0, clip.length() - 1e-3),
                velocity: velocity.round().clamp(1.0, 127.0) as u8,
                ..*n
            }
        });
        let turns = |knob: usize| {
            let own = clip.turns.iter().filter(|t| t.knob as usize == knob);
            own.map(|t| (t.beat, t.value)).collect()
        };
        Self {
            kit: clip.kit,
            length: clip.length(),
            notes: notes.collect(),
            turns: std::array::from_fn(turns),
        }
    }

    fn knob(&self, knob: usize, beat: f64) -> Option<f32> {
        let turns = &self.turns[knob];
        let next = turns.partition_point(|(from, _)| *from <= beat);
        Some(turns.get(next.saturating_sub(1))?.1)
    }
}

pub struct Score {
    pub parts: Vec<Part>,
    pub song: Vec<Section>,
    pub swing: f32,
    /// How far looseness may move a note, in beats.
    loose: f64,
    /// The user's own sounds by pad: which part to play, of what.
    pub sounds: Vec<Option<(Cut, Arc<Sample>)>>,
}

impl Score {
    pub fn new(project: &Project) -> Self {
        let parts = project.clips.iter();
        Self {
            parts: parts
                .enumerate()
                .map(|(i, c)| Part::new(c, project, i as u32))
                .collect(),
            song: project.song.clone(),
            swing: project.swing,
            loose: project.loose_beats(),
            sounds: (0..64)
                .map(|pad| {
                    let sound = project.sound(pad)?;
                    Some((sound.cut()?, Arc::clone(sound.sample.as_ref()?)))
                })
                .collect(),
        }
    }

    /// The recording a voice of `pad` plays, if it is still the one with this `id`.
    pub fn sample(&self, pad: u8, id: u32) -> Option<&Sample> {
        let (_, sample) = self.sounds.get(pad as usize)?.as_ref()?;
        (sample.id == id).then_some(sample)
    }
}

/// A stretch of one clip.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub part: usize,
    mutes: [bool; 4],
    from: f64,
    to: f64,
    /// The clock at `from`.
    clock: f64,
}

/// What one chunk covers: two stretches where one clip ends and the next begins.
#[derive(Default)]
pub struct Step {
    pub spans: [Option<Span>; 2],
    /// The beat number, when one starts in this chunk.
    pub beat_crossed: Option<i32>,
}

pub struct Player {
    pub score: Box<Score>,
    pub bpm: f32,
    /// The step recorded hits are snapped to, in beats.
    pub snap: f64,
    pub playing: bool,
    pub recording: bool,
    pub song_mode: bool,
    /// The clip playing, and the one to go on with when it ends.
    pub clip: usize,
    next: usize,
    /// Whether `next` waits only for the bar to end, not the whole clip.
    launched: bool,
    /// Banks kept quiet outside the song, and those to be when the clip next begins.
    mutes: [bool; 4],
    next_mutes: [bool; 4],
    pub section: usize,
    /// Times round the clip since the section began.
    pub rounds: usize,
    /// Beats into the clip; below 0 while counting in.
    pub at: f64,
    /// Beats played since the engine started. Never goes back.
    pub clock: f64,
    /// Counts the times a clip began.
    pub pass: u32,
    /// When each pad was last hit by hand while recording.
    hit: [f64; 64],
}

impl Player {
    pub fn new() -> Self {
        Self {
            score: Box::new(Score::new(&Project::new(""))),
            bpm: 96.0,
            playing: false,
            recording: false,
            song_mode: false,
            clip: 0,
            next: 0,
            launched: false,
            mutes: [false; 4],
            next_mutes: [false; 4],
            section: 0,
            rounds: 0,
            at: 0.0,
            clock: 0.0,
            pass: 0,
            hit: [f64::NEG_INFINITY; 64],
            snap: STEP,
        }
    }

    pub fn kit(&self) -> usize {
        self.score.parts.get(self.clip).map_or(0, |p| p.kit)
    }

    /// Where the clip that is playing has a knob now, if that was recorded.
    pub fn knob(&self, knob: usize) -> Option<f32> {
        let part = self.score.parts.get(self.clip).filter(|_| self.playing)?;
        part.knob(knob, self.at)
    }

    fn length(&self) -> f64 {
        self.score.parts.get(self.clip).map_or(8.0, |p| p.length)
    }

    /// Takes a new score, playing on from the same place, and returns the old one.
    pub fn load(&mut self, score: Box<Score>) -> Box<Score> {
        let old = std::mem::replace(&mut self.score, score);
        if self.song_mode && self.playing {
            match self.score.song.get(self.section) {
                Some(section) => self.clip = section.clip,
                None => self.stop(),
            }
        }
        if self.at >= self.length() {
            self.at %= self.length();
        }
        old
    }

    /// Goes to a clip: at once, or when the one playing ends.
    pub fn select(&mut self, clip: usize) {
        self.next = clip;
        if !(self.playing || self.song_mode) {
            self.clip = clip;
        }
    }

    /// Goes to a clip as soon as the bar ends, or starts it over if it is the one playing.
    pub fn launch(&mut self, clip: usize) {
        self.select(clip);
        self.launched = self.playing && !self.song_mode;
    }

    /// Drops banks out, or back in, when the clip next begins.
    pub fn mute(&mut self, mutes: [bool; 4]) {
        self.next_mutes = mutes;
        if !self.playing {
            self.mutes = mutes;
        }
    }

    pub fn play(&mut self, song_mode: bool, section: usize, at: f64) {
        if self.playing {
            return;
        }
        self.song_mode = song_mode;
        self.clip = self.next;
        self.launched = false;
        self.mutes = self.next_mutes;
        self.rounds = 0;
        if song_mode {
            self.section = section;
            match self.score.song.get(section) {
                Some(section) => self.clip = section.clip,
                None => return,
            }
        }
        self.at = at;
        self.pass += 1;
        self.playing = true;
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.song_mode = false;
        self.at = 0.0;
        self.clip = self.next;
    }

    pub fn hit_by_hand(&mut self, pad: u8) {
        if self.recording {
            self.hit[pad as usize % 64] = self.clock;
        }
    }

    fn span(&self, from: f64, to: f64, clock: f64) -> Span {
        let section = self.score.song.get(self.section).filter(|_| self.song_mode);
        Span {
            part: self.clip,
            mutes: section.map_or(self.mutes, |s| s.mutes),
            from,
            to,
            clock,
        }
    }

    /// Where in the clip something else follows: its end, or sooner.
    fn end(&self) -> f64 {
        let length = self.length();
        if self.song_mode {
            let section = self.score.song.get(self.section);
            let beats = section.map_or(0.0, |s| s.bars as f64 * BAR);
            length.min(beats - self.rounds as f64 * length)
        } else if self.launched {
            length.min(((self.at / BAR).floor() + 1.0) * BAR)
        } else {
            length
        }
    }

    /// Moves on by `beats` and says which stretch that was.
    pub fn advance(&mut self, beats: f64) -> Step {
        if !self.playing {
            return Step::default();
        }
        let (from, to, clock) = (self.at, self.at + beats, self.clock);
        // An edit may have made it end before here.
        let end = self.end().max(from);
        self.clock += beats;
        self.at = to;
        let next_beat = from.ceil();
        let mut step = Step {
            spans: [Some(self.span(from, to.min(end), clock)), None],
            beat_crossed: (next_beat < to).then_some(next_beat as i32 % self.length() as i32),
        };
        if to >= end {
            self.at = to - end;
            self.pass = self.pass.wrapping_add(1);
            if self.song_mode {
                self.go_on(end);
            } else {
                self.clip = self.next;
                self.launched = false;
                self.mutes = self.next_mutes;
            }
            if self.playing {
                step.spans[1] = Some(self.span(0.0, self.at, clock + end - from));
            } else {
                step.beat_crossed = None;
            }
        }
        step
    }

    /// In the song, goes round again or on to the next section.
    fn go_on(&mut self, end: f64) {
        self.rounds += 1;
        let beats = self.score.song.get(self.section).map_or(0, |s| s.bars) as f64 * BAR;
        if end < self.length() || self.rounds as f64 * self.length() >= beats {
            self.rounds = 0;
            self.section += 1;
        }
        match self.score.song.get(self.section) {
            Some(section) => self.clip = section.clip,
            None => self.stop(),
        }
    }

    /// Note `index` of the span's clip, if it sounds within it.
    pub fn due(&self, index: usize, span: &Span) -> Option<Note> {
        let note = *self.score.parts.get(span.part)?.notes.get(index)?;
        let pad = note.pad as usize % 64;
        if note.beat < span.from || note.beat >= span.to || span.mutes[pad / 16] {
            return None;
        }
        let since = span.clock + note.beat - span.from - self.hit[pad];
        // This soon after the pad was hit by hand, it is that very hit, recorded and snapped forward.
        (since > self.snap / 2.0 + SWUNG + self.score.loose).then_some(note)
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: f64 = 1.0 / 128.0;

    fn project(clips: &[&[(f64, u8)]]) -> Project {
        let mut project = Project::new("");
        for (clip, notes) in project.clips.iter_mut().zip(clips) {
            clip.bars = 1;
            for (beat, pad) in *notes {
                clip.put(Note {
                    beat: *beat,
                    length: STEP,
                    pad: *pad,
                    velocity: 100,
                });
            }
        }
        project
    }

    fn player(project: &Project) -> Player {
        let mut player = Player::new();
        player.load(Box::new(Score::new(project)));
        player
    }

    /// Runs for `beats` in small steps and returns the pads struck, with the time of each.
    fn run(player: &mut Player, beats: f64) -> Vec<(u8, f64)> {
        let mut struck = Vec::new();
        for tick in 0..(beats / TICK).round() as usize {
            let step = player.advance(TICK);
            for span in step.spans.iter().flatten() {
                for i in 0..player.score.parts[span.part].notes.len() {
                    if let Some(note) = player.due(i, span) {
                        struck.push((note.pad, tick as f64 * TICK));
                    }
                }
            }
        }
        struck
    }

    #[test]
    fn a_clip_goes_round() {
        let mut player = player(&project(&[&[(0.0, 1), (2.5, 2)]]));
        player.play(false, 0, 0.0);
        assert_eq!(
            run(&mut player, 8.0),
            [(1, 0.0), (2, 2.5), (1, 4.0), (2, 6.5)]
        );
    }

    #[test]
    fn another_clip_waits_for_the_bar_to_end() {
        let mut player = player(&project(&[&[(0.0, 1), (3.0, 1)], &[(0.0, 2)]]));
        player.play(false, 0, 0.0);
        run(&mut player, 1.0);
        player.select(1);
        assert_eq!(run(&mut player, 4.0), [(1, 2.0), (2, 3.0)]);
    }

    #[test]
    fn a_song_plays_its_sections_in_order_and_stops() {
        let mut project = project(&[&[(0.0, 1), (0.0, 20)], &[(1.0, 2)]]);
        project.song = vec![Section::new(0, 2), Section::new(1, 1), Section::new(0, 1)];
        project.song[2].mutes[1] = true;
        let mut player = player(&project);
        player.play(true, 0, 0.0);
        assert_eq!(
            run(&mut player, 40.0),
            [
                (1, 0.0),
                (20, 0.0),
                (1, 4.0),
                (20, 4.0),
                (2, 9.0),
                (1, 12.0)
            ]
        );
        assert!(!player.playing);
    }

    #[test]
    fn a_song_can_start_in_the_middle() {
        let mut project = project(&[&[(0.0, 1)], &[(1.0, 2)]]);
        project.song = vec![Section::new(0, 1), Section::new(1, 1)];
        let mut player = player(&project);
        player.play(true, 1, 0.0);
        assert_eq!(run(&mut player, 20.0), [(2, 1.0)]);
    }

    #[test]
    fn a_launched_clip_waits_only_for_the_bar() {
        let mut project = project(&[&[(0.0, 1)], &[(0.0, 2)]]);
        project.clips[0].bars = 4;
        project.clips[0].put(Note {
            beat: 4.0,
            length: STEP,
            pad: 3,
            velocity: 100,
        });
        let mut player = player(&project);
        player.play(false, 0, 0.0);
        run(&mut player, 1.0);
        player.launch(1);
        assert_eq!(run(&mut player, 4.0), [(2, 3.0)]);
        // Launched again, it begins again.
        player.launch(1);
        assert_eq!(run(&mut player, 4.0), [(2, 3.0)]);
    }

    #[test]
    fn banks_drop_out_when_the_clip_begins_again() {
        let mut player = player(&project(&[&[(0.0, 1), (1.0, 20), (2.0, 1)]]));
        player.play(false, 0, 0.0);
        run(&mut player, 0.5);
        player.mute([true, false, false, false]);
        assert_eq!(run(&mut player, 7.5), [(20, 0.5), (1, 1.5), (20, 4.5)]);
    }

    #[test]
    fn a_section_may_cut_its_clip_off() {
        let mut project = project(&[&[], &[(0.0, 2)]]);
        project.clips[0].bars = 2;
        for (beat, pad) in [(0.0, 1), (4.0, 3)] {
            project.clips[0].put(Note {
                beat,
                length: STEP,
                pad,
                velocity: 100,
            });
        }
        project.song = vec![Section::new(0, 3), Section::new(1, 1)];
        let mut player = player(&project);
        player.play(true, 0, 0.0);
        let struck = run(&mut player, 30.0);
        assert_eq!(struck, [(1, 0.0), (3, 4.0), (1, 8.0), (2, 12.0)]);
        assert!(!player.playing);
    }

    /// The note a hit became is in the score at once, a little ahead of the playhead.
    #[test]
    fn a_hit_snapped_forward_is_not_heard_twice() {
        let mut player = player(&project(&[&[(2.0, 3)]]));
        player.recording = true;
        player.play(false, 0, 0.0);
        run(&mut player, 1.9);
        player.hit_by_hand(3);
        assert_eq!(run(&mut player, 1.0), []);
        assert_eq!(run(&mut player, 4.0).len(), 1);
    }

    #[test]
    fn the_same_holds_across_the_end_of_the_loop() {
        let mut player = player(&project(&[&[(0.0, 3)]]));
        player.recording = true;
        player.play(false, 0, 0.0);
        run(&mut player, 3.9);
        player.hit_by_hand(3);
        assert_eq!(run(&mut player, 1.0), []);
        assert_eq!(run(&mut player, 4.0).len(), 1);
    }

    #[test]
    fn counting_in_clicks_but_plays_nothing() {
        let mut player = player(&project(&[&[(0.0, 1)]]));
        player.play(false, 0, -4.0);
        let beats: Vec<i32> = (0..4 * 128)
            .filter_map(|_| player.advance(TICK).beat_crossed)
            .collect();
        assert_eq!(beats, [0, -3, -2, -1]);
        assert_eq!(run(&mut player, 1.0), [(1, 0.0)]);
    }

    #[test]
    fn a_shorter_score_takes_over_without_getting_lost() {
        let mut project = project(&[&[(0.0, 1)]]);
        project.clips[0].bars = 2;
        project.song = vec![Section::new(0, 2), Section::new(0, 2)];
        let mut player = player(&project);
        player.play(false, 0, 0.0);
        run(&mut player, 6.0);
        project.clips[0].bars = 1;
        player.load(Box::new(Score::new(&project)));
        assert_eq!(player.at, 2.0);
        player.stop();
        player.play(true, 1, 0.0);
        project.song.pop();
        player.load(Box::new(Score::new(&project)));
        assert!(!player.playing);
    }

    #[test]
    fn looseness_moves_notes_a_little_and_always_alike() {
        let mut project = project(&[&[(0.0, 2), (0.25, 2), (0.5, 2), (0.75, 2), (3.75, 0)]]);
        let beats = |p: &Project| -> Vec<f64> {
            let score = Score::new(p);
            score.parts[0].notes.iter().map(|n| n.beat).collect()
        };
        let tight = beats(&project);
        project.loose = 100.0;
        let loose = beats(&project);
        assert_eq!(loose, beats(&project));
        let reach = project.loose_beats();
        for (a, b) in tight.iter().zip(&loose) {
            assert!((a - b).abs() <= reach, "{a} {b}");
        }
        let moved = tight.iter().zip(&loose).filter(|(a, b)| a != b).count();
        assert!(moved >= 4, "{loose:?}");
        assert!(loose.iter().all(|b| (0.0..4.0).contains(b)));
    }
}

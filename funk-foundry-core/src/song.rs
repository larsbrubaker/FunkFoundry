//! A song: eight clips of notes, and the order they play in. This is what is saved, and the only
//! copy that is edited; the audio thread plays a [`Score`](crate::synth::player::Score) made of it.

use crate::hub::Positions;
use crate::sample::PadSound;
use crate::synth::kit::KITS;
use serde::{Deserialize, Serialize};

/// The slowest and fastest a song can be, in beats per minute.
pub const TEMPO_RANGE: (f32, f32) = (50.0, 200.0);
pub const CLIPS: usize = 8;
/// A sixteenth note, in beats.
pub const STEP: f64 = 0.25;
pub const BAR: f64 = 4.0;
pub const MAX_BARS: usize = 8;
pub const MAX_NOTES: usize = 2048;
pub const MAX_SECTIONS: usize = 26;
pub const MAX_SECTION_BARS: usize = 128;
pub const SHORTEST: f64 = 0.05;
/// The furthest a note strays from its place, in seconds.
const LOOSEST: f64 = 0.022;
/// Straight time, and the most swing there is: the share of an eighth its first sixteenth takes.
pub const SWING: (f32, f32) = (50.0, 70.0);

/// Positions are in beats, so a tempo change needs no rewriting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub beat: f64,
    pub length: f64,
    pub pad: u8,
    pub velocity: u8,
}

impl Note {
    /// Equal but for rounding.
    fn same(&self, other: &Note) -> bool {
        (self.beat - other.beat).abs() < 1e-6
            && (self.length - other.length).abs() < 1e-6
            && (self.pad, self.velocity) == (other.pad, other.velocity)
    }
}

pub const MAX_TURNS: usize = 4096;
/// What each knob does, in order.
pub const KNOBS: [&str; 6] = ["FILTER", "RESO", "DRIVE", "DELAY", "REVERB", "TUNE"];

/// From `beat` on, a knob is at `value`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub beat: f64,
    pub knob: u8,
    /// 0 to 1.
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub name: String,
    pub kit: usize,
    pub bars: usize,
    pub notes: Vec<Note>,
    /// Notes past the end, from when the clip was longer. They are neither heard nor shown, and
    /// come back when it is made longer again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spare: Vec<Note>,
    /// How long the clip was with the spare notes; 0 without any.
    #[serde(default, skip_serializing_if = "none")]
    pub spare_bars: usize,
    /// Knobs turned while recording, in time order for each knob. Any past the end are not heard.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<Turn>,
}

fn none(bars: &usize) -> bool {
    *bars == 0
}

impl Clip {
    fn new(i: usize) -> Self {
        Self {
            name: format!("Clip {}", i + 1),
            kit: 0,
            bars: 2,
            notes: Vec::new(),
            spare: Vec::new(),
            spare_bars: 0,
            turns: Vec::new(),
        }
    }

    /// Notes that a knob is at `value` from `beat` on; `before` is where it was, if this is the
    /// clip's first word on it.
    pub fn turn(&mut self, knob: usize, beat: f64, value: f32, before: f32) {
        let knob = knob as u8;
        if beat > 0.0 && !self.turns.iter().any(|t| t.knob == knob) {
            self.turns.push(Turn {
                beat: 0.0,
                knob,
                value: before,
            });
        }
        self.turns.retain(|t| t.knob != knob || t.beat != beat);
        if self.turns.len() < MAX_TURNS {
            self.turns.push(Turn { beat, knob, value });
            self.turns.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        }
    }

    /// Takes out a knob's turns after `from`, up to and with `to`.
    pub fn forget_turns(&mut self, knob: usize, from: f64, to: f64) {
        let there = |t: &Turn| t.knob as usize == knob && t.beat > from && t.beat <= to;
        self.turns.retain(|t| !there(t));
    }

    /// Whether nothing would be lost by using it for something else.
    pub fn vacant(&self) -> bool {
        self.notes.is_empty() && self.spare.is_empty() && self.turns.is_empty()
    }

    pub fn clear(&mut self) {
        self.notes.clear();
        self.spare.clear();
        self.spare_bars = 0;
        self.turns.clear();
    }

    /// Makes the clip longer or shorter. What no longer fits is kept aside, and growing brings it
    /// back. Past the longest the clip has been, it repeats, so a two-bar beat stays a beat.
    pub fn set_bars(&mut self, bars: usize) {
        let whole = self.bars.max(self.spare_bars);
        let all: Vec<Note> = self.notes.drain(..).chain(self.spare.drain(..)).collect();
        self.bars = bars.clamp(1, MAX_BARS);
        self.spare_bars = 0;
        let end = self.length();
        let (kept, spare) = all.iter().partition(|n| n.beat < end);
        (self.notes, self.spare) = (kept, spare);
        if self.bars >= whole {
            self.repeat(whole, self.bars);
            return;
        }
        // Mere repeats need no keeping, and would bring an old beat back after a change to it.
        let mut again = self.clone();
        again.repeat(self.bars, whole);
        let repeats = self.turns.iter().all(|t| t.beat < end)
            && again.notes.len() == all.len()
            && all.iter().all(|n| again.notes.iter().any(|m| m.same(n)));
        if repeats {
            self.spare.clear();
        } else if !self.spare.is_empty() {
            self.spare_bars = whole;
        }
    }

    /// Fills the bars up to `to` with the first `from` bars, over and over.
    fn repeat(&mut self, from: usize, to: usize) {
        self.turns.retain(|t| t.beat < from as f64 * BAR);
        let turns = self.turns.clone();
        for start in (from..to).step_by(from) {
            let later = turns.iter().map(|t| Turn {
                beat: t.beat + start as f64 * BAR,
                ..*t
            });
            self.turns
                .extend(later.filter(|t| t.beat < to as f64 * BAR));
        }
        self.turns.truncate(MAX_TURNS);
        let original = self.notes.clone();
        for start in (from..to).step_by(from) {
            for note in &original {
                let beat = note.beat + start as f64 * BAR;
                if beat < to as f64 * BAR {
                    self.put(Note { beat, ..*note });
                }
            }
        }
    }

    pub fn length(&self) -> f64 {
        self.bars as f64 * BAR
    }

    /// Adds a note and returns its place. One already at that spot on that pad is replaced: two
    /// would only sound louder and hide behind each other.
    pub fn put(&mut self, note: Note) -> Option<usize> {
        let same = |n: &Note| n.pad == note.pad && (n.beat - note.beat).abs() < 0.01;
        if let Some(i) = self.notes.iter().position(same) {
            self.notes[i] = note;
            return Some(i);
        }
        if self.notes.len() >= MAX_NOTES {
            return None;
        }
        self.notes.push(note);
        Some(self.notes.len() - 1)
    }
}

/// One stretch of the song: a clip going round for some bars, and which banks keep quiet meanwhile.
/// The bars need not be a whole number of rounds; the next section cuts the clip off.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub clip: usize,
    pub bars: usize,
    pub mutes: [bool; 4],
}

impl Section {
    pub fn new(clip: usize, bars: usize) -> Self {
        Self {
            clip,
            bars,
            mutes: [false; 4],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub bpm: f32,
    #[serde(default = "straight")]
    pub swing: f32,
    /// How much the notes stray from where they were written, from 0 to 100.
    #[serde(default)]
    pub loose: f32,
    pub clips: Vec<Clip>,
    pub song: Vec<Section>,
    /// The user's own sounds, at most one a pad.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sounds: Vec<PadSound>,
    /// Where the knobs and faders were, so the song can be mixed without the unit.
    #[serde(default)]
    pub mix: Option<Positions>,
}

fn straight() -> f32 {
    SWING.0
}

impl Project {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            bpm: 96.0,
            swing: SWING.0,
            loose: 0.0,
            clips: (0..CLIPS).map(Clip::new).collect(),
            song: Vec::new(),
            sounds: Vec::new(),
            mix: None,
        }
    }

    /// Reads a saved song, with everything out of range brought back into it.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let mut project: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        project.bpm = project.bpm.clamp(TEMPO_RANGE.0, TEMPO_RANGE.1);
        project.swing = project.swing.clamp(SWING.0, SWING.1);
        project.loose = project.loose.clamp(0.0, 100.0);
        project.clips.truncate(CLIPS);
        for i in project.clips.len()..CLIPS {
            project.clips.push(Clip::new(i));
        }
        for clip in &mut project.clips {
            clip.kit = clip.kit.min(KITS.len() - 1);
            clip.bars = clip.bars.clamp(1, MAX_BARS);
            clip.spare_bars = clip.spare_bars.min(MAX_BARS);
            if clip.spare_bars <= clip.bars {
                clip.spare.clear();
                clip.spare_bars = 0;
            }
            for notes in [&mut clip.notes, &mut clip.spare] {
                notes.retain(|n| n.pad < 64 && n.beat >= 0.0);
                notes.truncate(MAX_NOTES);
            }
            clip.turns
                .retain(|t| (t.knob as usize) < KNOBS.len() && t.beat >= 0.0);
            clip.turns.truncate(MAX_TURNS);
            clip.turns.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            for turn in &mut clip.turns {
                turn.value = turn.value.clamp(0.0, 1.0);
            }
            for note in clip.notes.iter_mut().chain(&mut clip.spare) {
                note.velocity = note.velocity.clamp(1, 127);
                note.length = note.length.clamp(SHORTEST, MAX_BARS as f64 * BAR);
            }
        }
        let mut seen = [false; 64];
        project.sounds.retain(|s| {
            let pad = seen.get_mut(s.pad as usize);
            pad.is_some_and(|seen| !std::mem::replace(seen, true))
        });
        project.sounds.iter_mut().for_each(PadSound::tidy);
        project.song.retain(|s| s.clip < CLIPS);
        project.song.truncate(MAX_SECTIONS);
        for section in &mut project.song {
            section.bars = section.bars.clamp(1, MAX_SECTION_BARS);
        }
        Ok(project)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The furthest a note strays, in beats.
    pub fn loose_beats(&self) -> f64 {
        LOOSEST * (self.loose * self.bpm) as f64 / 100.0 / 60.0
    }

    /// The user's own sound on a pad.
    pub fn sound(&self, pad: usize) -> Option<&PadSound> {
        self.sounds.iter().find(|s| s.pad as usize == pad)
    }

    /// The names of files that could not be found or read.
    pub fn missing_sounds(&self) -> Vec<&str> {
        let missing = self.sounds.iter().filter(|s| s.sample.is_none());
        missing.map(|s| s.file.as_str()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.song.is_empty() && self.sounds.is_empty() && self.clips.iter().all(Clip::vacant)
    }

    pub fn song_beats(&self) -> f64 {
        self.song.iter().map(|s| s.bars as f64 * BAR).sum()
    }

    pub fn song_seconds(&self) -> f64 {
        self.song_beats() * 60.0 / self.bpm as f64
    }
}

/// How late swing plays the second sixteenth of each eighth, in beats.
fn delay(swing: f32) -> f64 {
    (swing - SWING.0) as f64 / 100.0 * STEP * 2.0
}

/// When a note written at `beat` sounds. Only notes on the grid swing; the rest were played there.
pub fn swung(beat: f64, swing: f32) -> f64 {
    let step = (beat / STEP).round();
    let off_beat = step as i64 % 2 == 1 && (beat - step * STEP).abs() < 0.01;
    beat + if off_beat { delay(swing) } else { 0.0 }
}

/// A grid for notes to go to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub name: &'static str,
    /// Steps in a beat. Whole or a half more, so every beat or two the grid meets the beat exactly.
    per_beat: f64,
}

/// The straight grids and then the triplets, each from coarse to fine.
pub const SNAPS: [Snap; 7] = [
    Snap::new("1/4", 1.0),
    Snap::new("1/8", 2.0),
    Snap::SIXTEENTH,
    Snap::new("1/32", 8.0),
    Snap::new("1/4T", 1.5),
    Snap::new("1/8T", 3.0),
    Snap::new("1/16T", 6.0),
];

impl Snap {
    pub const SIXTEENTH: Self = Self::new("1/16", 4.0);

    const fn new(name: &'static str, per_beat: f64) -> Self {
        Self { name, per_beat }
    }

    /// The length of a step, in beats.
    pub fn step(&self) -> f64 {
        1.0 / self.per_beat
    }

    /// Where step `i` is.
    pub fn at(&self, i: usize) -> f64 {
        i as f64 / self.per_beat
    }

    /// The last step not after `beat`.
    pub fn below(&self, beat: f64) -> f64 {
        (beat * self.per_beat + 1e-6).floor() / self.per_beat
    }

    /// `beats` as a whole number of steps.
    pub fn round(&self, beats: f64) -> f64 {
        (beats * self.per_beat).round() / self.per_beat
    }

    /// The step whose sound is nearest `beat`. May be the one at the very end.
    pub fn nearest(&self, beat: f64, swing: f32) -> f64 {
        let below = (beat * self.per_beat).floor();
        [below - 1.0, below, below + 1.0]
            .into_iter()
            .filter(|i| *i >= 0.0)
            .map(|i| i / self.per_beat)
            .min_by(|a, b| {
                let far = |s: f64| (swung(s, swing) - beat).abs();
                far(*a).total_cmp(&far(*b))
            })
            .unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(beat: f64, pad: u8) -> Note {
        Note {
            beat,
            length: STEP,
            pad,
            velocity: 100,
        }
    }

    #[test]
    fn a_song_survives_being_saved() {
        let mut project = Project::new("Test");
        project.clips[2].put(note(1.5, 40));
        project.song.push(Section::new(2, 3));
        assert_eq!(Project::from_json(&project.to_json()), Ok(project));
    }

    #[test]
    fn a_damaged_song_is_brought_into_range() {
        let mut project = Project::new("Test");
        project.bpm = 9000.0;
        project.clips.truncate(3);
        project.clips[0].kit = 99;
        project.clips[0].bars = 0;
        project.clips[0].notes = vec![note(0.0, 200), note(-1.0, 3), note(1.0, 3)];
        project.song = vec![Section::new(50, 1), Section::new(1, 0)];
        let read = Project::from_json(&project.to_json()).unwrap();
        assert_eq!((read.bpm, read.clips.len()), (200.0, CLIPS));
        assert_eq!((read.clips[0].kit, read.clips[0].bars), (2, 1));
        assert_eq!(read.clips[0].notes, [note(1.0, 3)]);
        assert_eq!(read.song, [Section::new(1, 1)]);
    }

    #[test]
    fn swing_delays_only_the_off_sixteenths() {
        assert_eq!(swung(0.25, 50.0), 0.25);
        assert!((swung(0.25, 66.0) - 0.33).abs() < 1e-6);
        assert_eq!(swung(0.5, 66.0), 0.5);
        assert_eq!(swung(0.3, 66.0), 0.3, "played off the grid");
    }

    #[test]
    fn a_hit_goes_to_the_step_that_sounds_nearest() {
        assert_eq!(Snap::SIXTEENTH.nearest(0.17, 50.0), 0.25);
        assert_eq!(
            Snap::SIXTEENTH.nearest(0.15, 70.0),
            0.0,
            "the off step is late"
        );
        assert_eq!(Snap::SIXTEENTH.nearest(0.42, 70.0), 0.25);
        assert_eq!(Snap::SIXTEENTH.nearest(7.95, 50.0), 8.0);
    }

    #[test]
    fn a_note_on_top_of_another_replaces_it() {
        let mut clip = Clip::new(0);
        clip.put(note(1.0, 3));
        clip.put(Note {
            velocity: 50,
            ..note(1.0, 3)
        });
        clip.put(note(1.0, 4));
        assert_eq!(clip.notes.len(), 2);
        assert_eq!(clip.notes[0].velocity, 50);
    }

    #[test]
    fn every_grid_meets_the_bar_line_exactly() {
        for snap in SNAPS {
            let steps = (32.0 / snap.step()).round() as usize;
            assert_eq!(snap.at(steps), 32.0, "{}", snap.name);
            assert_eq!(snap.nearest(31.99, 50.0), 32.0, "{}", snap.name);
            for i in 0..steps {
                assert_eq!(snap.below(snap.at(i)), snap.at(i), "{}", snap.name);
            }
        }
        assert_eq!(SNAPS[5].nearest(0.6, 60.0), 2.0 / 3.0);
    }
}

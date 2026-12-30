//! A song: eight clips of notes, and the order they play in. This is what is saved, and the only
//! copy that is edited; the audio thread plays a [`Score`](crate::synth::player::Score) made of it.

use crate::hub::Positions;
use crate::synth::kit::KITS;
use serde::{Deserialize, Serialize};

pub const CLIPS: usize = 8;
/// A sixteenth note, in beats.
pub const STEP: f64 = 0.25;
pub const BAR: f64 = 4.0;
pub const MAX_BARS: usize = 8;
pub const MAX_NOTES: usize = 2048;
pub const MAX_SECTIONS: usize = 26;
pub const MAX_SECTION_BARS: usize = 128;
pub const SHORTEST: f64 = 0.05;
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
        }
    }

    /// Whether nothing would be lost by using it for something else.
    pub fn vacant(&self) -> bool {
        self.notes.is_empty() && self.spare.is_empty()
    }

    pub fn clear(&mut self) {
        self.notes.clear();
        self.spare.clear();
        self.spare_bars = 0;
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
        let repeats = again.notes.len() == all.len()
            && all.iter().all(|n| again.notes.iter().any(|m| m.same(n)));
        if repeats {
            self.spare.clear();
        } else if !self.spare.is_empty() {
            self.spare_bars = whole;
        }
    }

    /// Fills the bars up to `to` with the first `from` bars, over and over.
    fn repeat(&mut self, from: usize, to: usize) {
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
    pub clips: Vec<Clip>,
    pub song: Vec<Section>,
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
            clips: (0..CLIPS).map(Clip::new).collect(),
            song: Vec::new(),
            mix: None,
        }
    }

    /// Reads a saved song, with everything out of range brought back into it.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let mut project: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        project.bpm = project.bpm.clamp(50.0, 200.0);
        project.swing = project.swing.clamp(SWING.0, SWING.1);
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
            for note in clip.notes.iter_mut().chain(&mut clip.spare) {
                note.velocity = note.velocity.clamp(1, 127);
                note.length = note.length.clamp(SHORTEST, MAX_BARS as f64 * BAR);
            }
        }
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

    pub fn is_empty(&self) -> bool {
        self.song.is_empty() && self.clips.iter().all(Clip::vacant)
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

/// The grid step whose sound is nearest `beat`. May be the one at the very end.
pub fn nearest_step(beat: f64, swing: f32) -> f64 {
    let below = (beat / STEP).floor() * STEP;
    [below - STEP, below, below + STEP]
        .into_iter()
        .filter(|s| *s >= 0.0)
        .min_by(|a, b| {
            let far = |s: f64| (swung(s, swing) - beat).abs();
            far(*a).total_cmp(&far(*b))
        })
        .unwrap_or(0.0)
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
        assert_eq!(nearest_step(0.17, 50.0), 0.25);
        assert_eq!(nearest_step(0.15, 70.0), 0.0, "the off step is late");
        assert_eq!(nearest_step(0.42, 70.0), 0.25);
        assert_eq!(nearest_step(7.95, 50.0), 8.0);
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
}

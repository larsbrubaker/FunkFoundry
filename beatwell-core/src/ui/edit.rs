//! Editing notes with the pointer and keys: where the grid is, what is selected, and what a drag
//! does. Every drag is one step for undo.

use super::pen::Area;
use crate::hub::State;
use crate::song::{Clip, Note, Snap, SHORTEST, STEP};

pub const GRID: Area = Area::new(150.0, 220.0, 1256.0, 336.0);
pub const VELOCITY: Area = Area::new(150.0, 564.0, 1256.0, 62.0);
pub const ROW: f64 = GRID.h / 16.0;
/// How near the end of a note a drag stretches it instead of moving it.
const EDGE: f64 = 7.0;
/// Narrower than this a note could not be hit.
const NARROWEST: f64 = 9.0;

pub fn x_of(beat: f64, clip: &Clip) -> f64 {
    GRID.x + GRID.w * beat / clip.length()
}

fn beat_at(x: f64, clip: &Clip) -> f64 {
    (x - GRID.x) / GRID.w * clip.length()
}

/// Pad 1 of the bank is the bottom row.
fn pad_at(y: f64, bank: usize) -> usize {
    let row = ((y - GRID.y) / ROW).clamp(0.0, 15.0) as usize;
    bank * 16 + 15 - row
}

/// Where a note is drawn. On a fine grid it leaves the next step free to be pressed.
pub fn note_area(note: &Note, clip: &Clip, grid: Snap) -> Area {
    // A drum rings as long as it likes, so its length says nothing.
    let length = if note.pad < 32 {
        grid.step().min(STEP)
    } else {
        note.length
    };
    let narrowest = NARROWEST.min(GRID.w * grid.step() / clip.length() - 1.0);
    let x = x_of(note.beat, clip);
    let width = (x_of(note.beat + length, clip) - x - 1.0)
        .max(narrowest)
        .min(GRID.x + GRID.w - x);
    let row = 15 - note.pad as usize % 16;
    Area::new(x, GRID.y + row as f64 * ROW + 1.5, width, ROW - 3.0)
}

enum Gesture {
    /// Drags the end of the notes.
    Stretch,
    Move,
    /// Selects what the frame from here to the pointer touches.
    Frame,
    Velocity,
}

struct Drag {
    gesture: Gesture,
    from: (f64, f64),
    to: (f64, f64),
    /// The notes as they were, with their places in the clip.
    notes: Vec<(usize, Note)>,
    /// The pad that sounds while the pointer is down.
    heard: Option<usize>,
}

#[derive(Default)]
pub struct Editor {
    pub selected: Vec<usize>,
    drag: Option<Drag>,
    shown: (usize, usize),
}

impl Editor {
    /// Forgets the selection when another clip or bank is shown, or notes are gone.
    pub fn follow(&mut self, state: &State) {
        let shown = (state.session.clip, state.bank);
        let count = state.session.current().notes.len();
        if shown != self.shown || self.selected.iter().any(|i| *i >= count) {
            self.shown = shown;
            self.selected.clear();
        }
    }

    /// The frame being drawn around notes.
    pub fn frame(&self) -> Option<Area> {
        let drag = self.drag.as_ref()?;
        matches!(drag.gesture, Gesture::Frame).then(|| {
            let ((ax, ay), (bx, by)) = (drag.from, drag.to);
            Area::new(ax.min(bx), ay.min(by), (ax - bx).abs(), (ay - by).abs())
        })
    }

    fn note_at(at: (f64, f64), state: &State) -> Option<usize> {
        let clip = state.session.current();
        // The last one is drawn on top.
        (0..clip.notes.len()).rev().find(|i| {
            let note = &clip.notes[*i];
            note.pad as usize / 16 == state.bank && note_area(note, clip, state.grid()).contains(at)
        })
    }

    fn begin(&mut self, state: &mut State, gesture: Gesture, at: (f64, f64)) {
        let clip = state.session.current();
        let notes = self.selected.iter().map(|i| (*i, clip.notes[*i])).collect();
        self.drag = Some(Drag {
            gesture,
            from: at,
            to: at,
            notes,
            heard: None,
        });
    }

    fn hear(&mut self, state: &mut State, pad: usize, velocity: u8) {
        if let Some(drag) = &mut self.drag {
            if let Some(old) = drag.heard.replace(pad) {
                state.silence(old);
            }
            state.audition(pad, velocity);
        }
    }

    /// A press on the grid: on a note it takes hold of it, elsewhere it makes one.
    pub fn press_grid(&mut self, state: &mut State, at: (f64, f64), shift: bool) {
        self.follow(state);
        if let Some(i) = Self::note_at(at, state) {
            if shift {
                match self.selected.iter().position(|s| *s == i) {
                    Some(at) => drop(self.selected.swap_remove(at)),
                    None => self.selected.push(i),
                }
                return;
            }
            if !self.selected.contains(&i) {
                self.selected = vec![i];
            }
            let clip = state.session.current();
            let note = clip.notes[i];
            let area = note_area(&note, clip, state.grid());
            let at_end = note.pad >= 32 && area.w > EDGE * 2.0 && at.0 > area.x + area.w - EDGE;
            let gesture = if at_end {
                Gesture::Stretch
            } else {
                Gesture::Move
            };
            state.session.checkpoint();
            self.begin(state, gesture, at);
            self.hear(state, note.pad as usize, note.velocity);
            return;
        }
        if shift {
            self.begin(state, Gesture::Frame, at);
            return;
        }
        let clip = state.session.current();
        let mut beat = beat_at(at.0, clip).clamp(0.0, clip.length() - SHORTEST);
        if let Some(snap) = state.snap {
            beat = snap.below(beat);
        }
        let pad = pad_at(at.1, state.bank);
        let note = Note {
            beat,
            length: state.grid().step(),
            pad: pad as u8,
            velocity: 100,
        };
        let new = state.edit(|session| {
            session.checkpoint();
            session.clip_mut().put(note)
        });
        self.selected = new.into_iter().collect();
        if new.is_some() {
            self.begin(state, Gesture::Stretch, at);
            self.hear(state, pad, note.velocity);
        } else {
            state.session.drop_idle_checkpoint();
            state.hint = Some("This clip is full".into());
        }
    }

    /// A press under the grid sets how hard the nearest notes were hit, all the selected ones with
    /// them.
    pub fn press_velocity(&mut self, state: &mut State, at: (f64, f64)) {
        self.follow(state);
        let clip = state.session.current();
        let far = |n: &Note| (x_of(n.beat, clip) + 3.0 - at.0).abs();
        let nearest = (0..clip.notes.len())
            .filter(|i| clip.notes[*i].pad as usize / 16 == state.bank)
            // Of notes at the same time, a selected one is meant.
            .min_by(|a, b| {
                let rank = |i: usize| (far(&clip.notes[i]), !self.selected.contains(&i));
                let ((x, p), (y, q)) = (rank(*a), rank(*b));
                x.total_cmp(&y).then(p.cmp(&q))
            })
            .filter(|i| far(&clip.notes[*i]) < 14.0);
        let Some(i) = nearest else {
            return;
        };
        if !self.selected.contains(&i) {
            let beat = clip.notes[i].beat;
            let together =
                |n: &Note| n.pad as usize / 16 == state.bank && (n.beat - beat).abs() < 0.01;
            self.selected = (0..clip.notes.len())
                .filter(|i| together(&clip.notes[*i]))
                .collect();
        }
        // The others keep their distance from the one under the pointer.
        let held = clip.notes[i].velocity as f64 / 127.0;
        let from = (at.0, VELOCITY.y + VELOCITY.h * (1.0 - held));
        state.session.checkpoint();
        self.begin(state, Gesture::Velocity, from);
        self.drag_to(state, at);
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn drag_to(&mut self, state: &mut State, at: (f64, f64)) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        drag.to = at;
        let clip = state.session.current();
        let whole = clip.length();
        let mut beats = beat_at(at.0, clip) - beat_at(drag.from.0, clip);
        if let Some(snap) = state.snap {
            beats = snap.round(beats);
        }
        if matches!(drag.gesture, Gesture::Frame) {
            let (bank, grid) = (state.bank, state.grid());
            let (from, to) = (drag.from, drag.to);
            let (left, right) = (from.0.min(to.0), from.0.max(to.0));
            let (top, bottom) = (from.1.min(to.1), from.1.max(to.1));
            self.selected = (0..clip.notes.len())
                .filter(|i| {
                    let a = note_area(&clip.notes[*i], clip, grid);
                    clip.notes[*i].pad as usize / 16 == bank
                        && a.x < right
                        && a.x + a.w > left
                        && a.y < bottom
                        && a.y + a.h > top
                })
                .collect();
            return;
        }
        let edges = |f: fn(&Note) -> f64| {
            let all = drag.notes.iter().map(|(_, n)| f(n));
            (
                all.clone().fold(f64::MAX, f64::min),
                all.fold(f64::MIN, f64::max),
            )
        };
        // Together, so notes at the border keep their distance from the rest.
        let (first, last) = edges(|n| n.beat);
        let (lowest, highest) = edges(|n| (n.pad % 16) as f64);
        let room = whole - SHORTEST - last;
        let room = state.snap.map_or(room, |snap| snap.below(room)).max(0.0);
        let along = beats.max(-first).min(room);
        let up = ((drag.from.1 - at.1) / ROW).round();
        let up = up.max(-lowest).min(15.0 - highest) as i32;
        let harder = (drag.from.1 - at.1) / VELOCITY.h * 127.0;
        let notes = drag.notes.iter().map(|(i, old)| {
            let mut note = *old;
            match drag.gesture {
                Gesture::Stretch => {
                    let shortest = state.snap.map_or(SHORTEST, |s| s.step().min(old.length));
                    let longest = (whole - old.beat).max(shortest);
                    note.length = (old.length + beats).clamp(shortest, longest);
                }
                Gesture::Move => {
                    note.beat = (old.beat + along).max(0.0);
                    note.pad = (old.pad as i32 + up) as u8;
                }
                Gesture::Velocity => {
                    note.velocity = (old.velocity as f64 + harder).round().clamp(1.0, 127.0) as u8;
                }
                Gesture::Frame => {}
            }
            (*i, note)
        });
        let notes: Vec<(usize, Note)> = notes.collect();
        let moved = matches!(drag.gesture, Gesture::Move);
        let lead = notes.first().map(|(_, n)| (n.pad as usize, n.velocity));
        let heard = drag.heard;
        state.edit(|session| {
            let clip = session.clip_mut();
            for (i, note) in notes {
                if let Some(place) = clip.notes.get_mut(i) {
                    *place = note;
                }
            }
        });
        if let (true, Some((pad, velocity))) = (moved, lead) {
            if heard != Some(pad) {
                self.hear(state, pad, velocity);
            }
        }
    }

    pub fn let_go(&mut self, state: &mut State) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Some(pad) = drag.heard {
            state.silence(pad);
        }
        if matches!(drag.gesture, Gesture::Move) {
            self.settle(state);
        }
        if !matches!(drag.gesture, Gesture::Frame) {
            state.session.drop_idle_checkpoint();
        }
    }

    /// Notes moved onto others take their place.
    fn settle(&mut self, state: &mut State) {
        let selected = std::mem::take(&mut self.selected);
        self.selected = state.edit(|session| {
            let clip = session.clip_mut();
            let mut moved: Vec<Note> = Vec::new();
            let mut others: Vec<Note> = Vec::new();
            for (i, note) in clip.notes.iter().enumerate() {
                if selected.contains(&i) {
                    moved.push(*note);
                } else {
                    others.push(*note);
                }
            }
            others.retain(|o| {
                !moved
                    .iter()
                    .any(|m| m.pad == o.pad && (m.beat - o.beat).abs() < 0.01)
            });
            clip.notes = others;
            moved.into_iter().filter_map(|n| clip.put(n)).collect()
        });
        self.selected.dedup();
    }

    /// Removes the note at `at`.
    pub fn remove_at(&mut self, state: &mut State, at: (f64, f64)) {
        if let Some(i) = Self::note_at(at, state) {
            self.selected = vec![i];
            self.remove(state);
        }
    }

    pub fn remove(&mut self, state: &mut State) {
        let selected = std::mem::take(&mut self.selected);
        if selected.is_empty() {
            return;
        }
        state.edit(|session| {
            session.checkpoint();
            let mut i = 0;
            session.clip_mut().notes.retain(|_| {
                i += 1;
                !selected.contains(&(i - 1))
            });
        });
    }

    pub fn select_all(&mut self, state: &State) {
        let notes = &state.session.current().notes;
        self.selected = (0..notes.len())
            .filter(|i| notes[*i].pad as usize / 16 == state.bank)
            .collect();
    }

    /// How much later a copy goes to follow the notes, in whole beats.
    pub fn span(notes: &[Note]) -> f64 {
        let first = notes.iter().map(|n| n.beat).fold(f64::MAX, f64::min);
        let end = notes.iter().map(|n| n.beat + STEP).fold(0.0, f64::max);
        (end - first.floor()).ceil().max(1.0)
    }

    /// Adds `notes`, moved `later`, to the shown clip and selects them. Returns how many fit.
    pub fn paste(&mut self, state: &mut State, notes: &[Note], later: f64) -> usize {
        let room = state.session.current().length();
        let moved = notes.iter().map(|n| Note {
            beat: n.beat + later,
            ..*n
        });
        let copies: Vec<Note> = moved.filter(|n| n.beat < room).collect();
        let Some(first) = copies.first() else {
            return 0;
        };
        // Pasted out of sight, they would seem not to have been.
        state.bank = first.pad as usize / 16;
        self.follow(state);
        self.selected = state.edit(|session| {
            session.checkpoint();
            let clip = session.clip_mut();
            copies.into_iter().filter_map(|n| clip.put(n)).collect()
        });
        self.selected.len()
    }

    /// Repeats the selected notes right after themselves and selects the copies.
    pub fn duplicate(&mut self, state: &mut State) {
        let clip = state.session.current();
        let notes: Vec<Note> = self.selected.iter().map(|i| clip.notes[*i]).collect();
        if !notes.is_empty() {
            self.paste(state, &notes, Self::span(&notes));
        }
    }

    /// Moves the selected notes by steps and pads.
    pub fn nudge(&mut self, state: &mut State, steps: f64, pads: f64) {
        if self.selected.is_empty() || self.dragging() {
            return;
        }
        state.session.checkpoint();
        let clip = state.session.current();
        let step = state.grid().step();
        let to = (GRID.w * steps * step / clip.length(), -pads * ROW);
        self.begin(state, Gesture::Move, (0.0, 0.0));
        self.drag_to(state, to);
        self.let_go(state);
    }
}

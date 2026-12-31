//! Copy, cut and paste of whatever was touched last: notes, a clip or a section of the song. Each
//! says what it did, or what to do first.

use super::edit::Editor;
use super::slide::Slide;
use crate::hub::State;
use crate::session::Session;
use crate::song::{Clip, Note, Section};

/// What the keys act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Focus {
    Notes,
    Clip,
    Section,
}

enum Copied {
    Notes {
        notes: Vec<Note>,
        /// The clip they went to last, and how much later the next paste goes there.
        last: usize,
        later: f64,
    },
    Clip(Clip),
    Section(Section),
}

pub struct Copier {
    pub focus: Focus,
    copied: Option<Copied>,
}

fn count(n: usize) -> String {
    format!("{n} note{}", if n == 1 { "" } else { "s" })
}

impl Copier {
    pub fn new() -> Self {
        Self {
            focus: Focus::Clip,
            copied: None,
        }
    }

    pub fn copy(&mut self, state: &mut State, editor: &mut Editor, slide: &mut Slide, cut: bool) {
        editor.follow(state);
        let session = &state.session;
        let verb = if cut { "Cut" } else { "Copied" };
        let (copied, what) = match self.focus {
            Focus::Notes => {
                let notes: Vec<Note> = editor
                    .selected
                    .iter()
                    .map(|i| session.current().notes[*i])
                    .collect();
                if notes.is_empty() {
                    state.hint = Some(
                        "Select notes first: click one, Shift-drag around some, or Cmd+A".into(),
                    );
                    return;
                }
                let what = count(notes.len());
                let copied = Copied::Notes {
                    last: session.clip,
                    later: if cut { 0.0 } else { Editor::span(&notes) },
                    notes,
                };
                (copied, what)
            }
            Focus::Clip => {
                let clip = session.current();
                if clip.notes.is_empty() {
                    state.hint = Some("This clip is empty: there is nothing to copy".into());
                    return;
                }
                (Copied::Clip(clip.clone()), format!("\"{}\"", clip.name))
            }
            Focus::Section => {
                let Some(section) = session.project.song.get(session.section) else {
                    state.hint = Some("Click a section of the song first".into());
                    return;
                };
                let name = &session.project.clips[section.clip].name;
                (Copied::Section(*section), format!("section \"{name}\""))
            }
        };
        self.copied = Some(copied);
        if cut {
            match self.focus {
                Focus::Notes => editor.remove(state),
                Focus::Clip => state.edit(Session::clear_clip),
                Focus::Section => remove_section(state, slide, state.session.section),
            }
        }
        state.hint = Some(format!("{verb} {what}: Cmd+V or Ctrl+V pastes"));
    }

    pub fn paste(&mut self, state: &mut State, editor: &mut Editor, slide: &mut Slide) {
        let hint = match &mut self.copied {
            None => "Nothing is copied yet: click notes, a clip or a section, then Cmd+C".into(),
            Some(Copied::Notes { notes, last, later }) => {
                let clip = state.session.clip;
                if *last != clip {
                    (*last, *later) = (clip, 0.0);
                }
                let pasted = editor.paste(state, notes, *later);
                if pasted == 0 {
                    "No room after those notes: choose more BARS, or paste into another clip".into()
                } else {
                    *later += Editor::span(notes);
                    self.focus = Focus::Notes;
                    let left = notes.len() - pasted;
                    if left == 0 {
                        format!("Pasted {}", count(pasted))
                    } else {
                        format!("Pasted {}; {left} did not fit in the clip", count(pasted))
                    }
                }
            }
            Some(Copied::Clip(clip)) => {
                let clip = clip.clone();
                match state.edit(|s| s.paste_clip(clip)) {
                    Some(to) => {
                        state.select_clip(to);
                        self.focus = Focus::Clip;
                        format!("Pasted into slot {}", to + 1)
                    }
                    None => "All eight clips are in use: CLEAR one first".into(),
                }
            }
            Some(Copied::Section(section)) => {
                let song = &state.session.project.song;
                let to = (state.session.section + 1).min(song.len());
                let section = *section;
                if state.insert_section(to, section) {
                    slide.insert(to);
                    self.focus = Focus::Section;
                    "Pasted after the section you had selected".into()
                } else {
                    "The song is full: make its sections longer instead".into()
                }
            }
        };
        state.hint = Some(hint);
    }
}

pub fn remove_section(state: &mut State, slide: &mut Slide, i: usize) {
    if i < state.session.project.song.len() {
        state.remove_section(i);
        slide.remove(i);
    }
}

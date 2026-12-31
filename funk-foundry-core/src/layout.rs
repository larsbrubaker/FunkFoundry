//! Which MIDI message belongs to which control of the unit.
//!
//! Every MPD26 preset sends different notes and CC numbers, and Akai publishes no table of them, so
//! the map is learned from the unit: [`Learn`] asks for one control at a time and takes the next
//! message that no other control has claimed. Until then the pads are assumed to send what a real
//! unit was recorded sending: 16 notes in a row from 36, and each bank an octave above the last.
//!
//! So neighbouring banks share four notes, and the bank buttons send nothing at all. A shared note
//! is taken to belong to the bank in use ([`Layout::pad`]); only a note that bank does not have
//! says the player has changed bank.

use crate::midi::{Midi, Transport};
use serde::{Deserialize, Serialize};

pub const BANKS: usize = 4;
pub const PADS: usize = 16 * BANKS;
/// How far apart the first notes of neighbouring banks are.
const BANK_STEP: usize = 12;
pub const TRANSPORT: [Transport; 5] = [
    Transport::Rewind,
    Transport::Forward,
    Transport::Stop,
    Transport::Play,
    Transport::Record,
];

/// A physical control. Pads count through the banks: 0-15 are bank A, 16-31 bank B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Pad(usize),
    Fader(usize),
    Knob(usize),
    Transport(usize),
}

/// A note or CC number, on one channel or (the defaults) on any.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub ch: Option<u8>,
    pub num: u8,
}

impl Key {
    fn matches(self, ch: u8, num: u8) -> bool {
        self.num == num && self.ch.is_none_or(|c| c == ch)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pads: Vec<Option<Key>>,
    faders: [Option<Key>; 6],
    knobs: [Option<Key>; 6],
    /// Only when the transport buttons are set to send CCs; MMC needs no map.
    transport: [Option<Key>; 5],
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            pads: (0..PADS)
                .map(|i| {
                    Some(Key {
                        ch: None,
                        num: (36 + i / 16 * BANK_STEP + i % 16) as u8,
                    })
                })
                .collect(),
            faders: [None; 6],
            knobs: [None; 6],
            transport: [None; 5],
        }
    }
}

impl Layout {
    pub fn from_json(json: &str) -> Option<Self> {
        let mut layout: Self = serde_json::from_str(json).ok()?;
        if layout.pads.len() != PADS {
            return None;
        }
        layout.fill_banks();
        Some(layout)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn key(&self, control: Control) -> Option<Key> {
        match control {
            Control::Pad(i) => self.pads[i],
            Control::Fader(i) => self.faders[i],
            Control::Knob(i) => self.knobs[i],
            Control::Transport(i) => self.transport[i],
        }
    }

    /// The pad a note belongs to; `bank` wins when two banks send the same note. If neither is
    /// `bank`, the player has just changed to one of them, and a new bank is entered at pad 1
    /// sooner than at pad 13.
    pub fn pad(&self, ch: u8, note: u8, bank: usize) -> Option<usize> {
        let hit = |i: &usize| self.pads[*i].is_some_and(|k| k.matches(ch, note));
        (bank * 16..bank * 16 + 16)
            .find(hit)
            .or_else(|| (0..PADS).filter(hit).min_by_key(|i| i % 16))
    }

    /// Like [`pad`](Self::pad), but every note plays something: the flag is false for a guess.
    pub fn pad_or_guess(&self, ch: u8, note: u8, bank: usize) -> (usize, bool) {
        match self.pad(ch, note, bank) {
            Some(pad) => (pad, true),
            None => (bank * 16 + (note as usize + 12) % 16, false),
        }
    }

    pub fn control(&self, ch: u8, cc: u8) -> Option<Control> {
        let find = |keys: &[Option<Key>]| {
            keys.iter()
                .position(|k| k.is_some_and(|k| k.matches(ch, cc)))
        };
        find(&self.faders)
            .map(Control::Fader)
            .or_else(|| find(&self.knobs).map(Control::Knob))
            .or_else(|| find(&self.transport).map(Control::Transport))
    }

    /// Places the other banks around one learned as 16 notes in a row, an octave apart as the unit
    /// numbers them. Only pads never learned change: those have no channel yet.
    fn fill_banks(&mut self) {
        let first_note = |bank: usize| {
            let keys = &self.pads[bank * 16..bank * 16 + 16];
            let first = keys[0]?.num as usize;
            let in_order = keys
                .iter()
                .enumerate()
                .all(|(i, key)| key.is_some_and(|k| k.ch.is_some() && k.num as usize == first + i));
            in_order.then_some(first)
        };
        let Some((bank, first)) = (0..BANKS).find_map(|b| Some((b, first_note(b)?))) else {
            return;
        };
        for (i, key) in self.pads.iter_mut().enumerate() {
            if key.is_none_or(|k| k.ch.is_none()) {
                let note = (first + i / 16 * BANK_STEP + i % 16)
                    .checked_sub(bank * BANK_STEP)
                    .filter(|n| *n < 128);
                *key = note.map(|n| Key {
                    ch: None,
                    num: n as u8,
                });
            }
        }
    }

    fn set(&mut self, control: Control, key: Key) {
        // A CC drives one control, so whoever had it gives it up. Notes may repeat across banks.
        if !matches!(control, Control::Pad(_)) {
            let all = self
                .faders
                .iter_mut()
                .chain(&mut self.knobs)
                .chain(&mut self.transport);
            all.filter(|k| k.is_some_and(|k| k.matches(key.ch.unwrap_or(0), key.num)))
                .for_each(|k| *k = None);
        }
        match control {
            Control::Pad(i) => self.pads[i] = Some(key),
            Control::Fader(i) => self.faders[i] = Some(key),
            Control::Knob(i) => self.knobs[i] = Some(key),
            Control::Transport(i) => self.transport[i] = Some(key),
        }
    }
}

/// The walk through the controls. A press or a move claims the current one and goes to the next.
#[derive(Clone, Debug)]
pub struct Learn {
    pub target: Control,
    bank: usize,
    /// Messages claimed in this walk, so a fader still settling is not taken for the next one.
    notes: Vec<(u8, u8)>,
    controls: Vec<(u8, u8)>,
}

impl Learn {
    pub fn new(bank: usize) -> Self {
        Self {
            target: Control::Pad(bank * 16),
            bank,
            notes: Vec::new(),
            controls: Vec::new(),
        }
    }

    /// The control after `target`: the bank's pads, then faders, knobs and transport.
    fn after(&self, target: Control) -> Option<Control> {
        match target {
            Control::Pad(i) if i % 16 < 15 => Some(Control::Pad(i + 1)),
            Control::Pad(_) => Some(Control::Fader(0)),
            Control::Fader(5) => Some(Control::Knob(0)),
            Control::Fader(i) => Some(Control::Fader(i + 1)),
            Control::Knob(5) => Some(Control::Transport(0)),
            Control::Knob(i) => Some(Control::Knob(i + 1)),
            Control::Transport(4) => None,
            Control::Transport(i) => Some(Control::Transport(i + 1)),
        }
    }

    /// Moves on without learning; false when that was the last control.
    pub fn skip(&mut self) -> bool {
        match self.after(self.target) {
            Some(next) => {
                self.target = next;
                true
            }
            None => false,
        }
    }

    /// Offers a message to the current target. `None` if it was not the kind it waits for, else
    /// whether the walk goes on.
    pub fn offer(&mut self, midi: Midi, layout: &mut Layout) -> Option<bool> {
        match (self.target, midi) {
            (Control::Pad(_), Midi::NoteOn { ch, note, .. }) => {
                if self.notes.contains(&(ch, note)) {
                    return None;
                }
                self.notes.push((ch, note));
                layout.set(
                    self.target,
                    Key {
                        ch: Some(ch),
                        num: note,
                    },
                );
                layout.fill_banks();
            }
            (Control::Fader(_) | Control::Knob(_), Midi::Control { ch, cc, .. })
            | (Control::Transport(_), Midi::Control { ch, cc, value: 1.. }) => {
                // 96-101 are the NRPN messages a knob sends in increment mode, not a position.
                if (96..=101).contains(&cc) || self.controls.contains(&(ch, cc)) {
                    return None;
                }
                self.controls.push((ch, cc));
                layout.set(
                    self.target,
                    Key {
                        ch: Some(ch),
                        num: cc,
                    },
                );
            }
            // Sent as MMC or real time: understood without a map.
            (Control::Transport(i), Midi::Transport(t)) if TRANSPORT[i] == t => {}
            _ => return None,
        }
        Some(self.skip())
    }

    pub fn aim(&mut self, target: Control) {
        self.target = target;
    }

    pub fn prompt(&self) -> String {
        match self.target {
            // Which bank the unit is on cannot be seen from here, so it has to be asked for.
            Control::Pad(i) if i % 16 == 0 => {
                format!("BANK {}, then PAD 1", ["A", "B", "C", "D"][self.bank])
            }
            Control::Pad(i) => {
                format!(
                    "Hit PAD {} (bank {})",
                    i % 16 + 1,
                    ["A", "B", "C", "D"][self.bank]
                )
            }
            Control::Fader(i) => format!("Move fader F{}", i + 1),
            Control::Knob(i) => format!("Turn knob K{}", i + 1),
            Control::Transport(i) => {
                format!("Press {}", ["REWIND", "FORWARD", "STOP", "PLAY", "REC"][i])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(note: u8) -> Midi {
        Midi::NoteOn {
            ch: 0,
            note,
            vel: 90,
        }
    }
    fn cc(cc: u8, value: u8) -> Midi {
        Midi::Control { ch: 0, cc, value }
    }

    #[test]
    fn learns_the_whole_unit_in_order() {
        let mut layout = Layout::default();
        let mut learn = Learn::new(0);
        for i in 0..16 {
            assert_eq!(learn.offer(note(80 - i), &mut layout), Some(true));
        }
        for i in 0..12 {
            // Each control sends a run of values; only the first may claim it.
            assert_eq!(learn.offer(cc(20 + i, 5), &mut layout), Some(true));
            assert_eq!(learn.offer(cc(20 + i, 6), &mut layout), None);
        }
        for (i, t) in TRANSPORT.iter().enumerate() {
            assert_eq!(learn.offer(Midi::Transport(*t), &mut layout), Some(i < 4));
        }
        assert_eq!(layout.pad(0, 80, 0), Some(0));
        assert_eq!(layout.pad(0, 65, 0), Some(15));
        assert_eq!(layout.control(0, 20), Some(Control::Fader(0)));
        assert_eq!(layout.control(0, 31), Some(Control::Knob(5)));
        assert_eq!(Layout::from_json(&layout.to_json()), Some(layout));
    }

    #[test]
    fn a_cc_moves_to_the_control_that_learned_it_last() {
        let mut layout = Layout::default();
        let mut learn = Learn::new(0);
        learn.aim(Control::Fader(0));
        learn.offer(cc(7, 1), &mut layout);
        let mut learn = Learn::new(0);
        learn.aim(Control::Knob(2));
        learn.offer(cc(7, 1), &mut layout);
        assert_eq!(layout.control(0, 7), Some(Control::Knob(2)));
        assert_eq!(layout.key(Control::Fader(0)), None);
    }

    #[test]
    fn the_current_bank_wins_and_every_note_plays() {
        let mut layout = Layout::default();
        layout.set(Control::Pad(20), Key { ch: None, num: 36 });
        assert_eq!(layout.pad(3, 36, 1), Some(20));
        assert_eq!(layout.pad(3, 36, 0), Some(0));
        assert_eq!(layout.pad(3, 36, 2), Some(0));
        for n in 0..128 {
            assert!(layout.pad_or_guess(0, n, 3).0 < PADS);
        }
        assert!(!layout.pad_or_guess(0, 5, 0).1);
    }

    /// Learns the pads of `bank` as `notes`, in order.
    fn learn_bank(layout: &mut Layout, bank: usize, notes: impl Iterator<Item = u8>) {
        let mut learn = Learn::new(bank);
        for n in notes {
            learn.offer(note(n), layout);
        }
    }

    #[test]
    fn a_bank_learned_in_order_places_the_others_an_octave_apart() {
        let mut layout = Layout::default();
        learn_bank(&mut layout, 1, 50..66);
        for (bank, first) in [38, 50, 62, 74].into_iter().enumerate() {
            for i in 0..16 {
                assert_eq!(layout.pad(0, first + i, bank), Some(bank * 16 + i as usize));
            }
        }
    }

    #[test]
    fn learned_pads_are_never_replaced_by_a_guess() {
        let mut layout = Layout::default();
        learn_bank(&mut layout, 1, (20..36).rev());
        learn_bank(&mut layout, 0, 48..64);
        assert_eq!(layout.pad(0, 35, 1), Some(16));
        assert_eq!(layout.pad(0, 72, 2), Some(32));
    }

    #[test]
    fn a_bank_out_of_order_or_unfinished_says_nothing_about_the_others() {
        for notes in [(48..64).rev().collect::<Vec<u8>>(), (48..60).collect()] {
            let mut layout = Layout::default();
            learn_bank(&mut layout, 0, notes.into_iter());
            assert_eq!(layout.pads[16..], Layout::default().pads[16..]);
        }
    }

    #[test]
    fn notes_past_the_end_of_midi_are_left_out() {
        let mut layout = Layout::default();
        learn_bank(&mut layout, 0, 90..106);
        assert_eq!(layout.pad(0, 127, 2), Some(45));
        assert_eq!(layout.pads[46..48], [None; 2]);
        assert_eq!(layout.pads[50..], [None; 14]);
    }

    #[test]
    fn a_map_saved_before_banks_were_filled_in_is_filled_in_when_loaded() {
        let mut saved = Layout::default();
        for i in 0..16 {
            saved.pads[i] = Some(Key {
                ch: Some(0),
                num: 36 + i as u8,
            });
        }
        let loaded = Layout::from_json(&saved.to_json()).unwrap();
        assert_eq!(loaded.pad(0, 48, 1), Some(16));
        assert_eq!(loaded.pad(0, 87, 0), Some(63));
    }
}

//! What becomes of the strikes a roll makes: recorded, or remembered like any other hit.

use super::State;
use crate::song::Note;
use crate::synth::Command;

/// The share of a step that a rolled note is held for.
const HELD: f64 = 0.8;

impl State {
    pub fn set_rolling(&mut self, on: bool) {
        self.rolling = on;
        self.send(Command::Roll(on));
        self.hint = Some(if on {
            "ROLL is on: hold a pad and it repeats at the SNAP grid. Press harder for louder".into()
        } else {
            "ROLL is off".into()
        });
    }

    /// Takes in what the rolls have struck. Called often enough that none is lost.
    pub fn collect_rolls(&mut self) {
        let mut recorded = false;
        while let Some(rolled) = self.remote.as_mut().and_then(|r| r.rolled.pop().ok()) {
            let pad = rolled.pad as usize;
            self.pads[pad].hits += 1;
            self.pads[pad].velocity = rolled.velocity;
            let length = self.grid().step() * HELD;
            // What began the roll is one of its notes now, no longer than the others.
            self.held.retain(|h| h.pad != pad);
            let place = rolled.place.filter(|_| self.recording);
            let Some((clip, beat, pass, _)) = place else {
                self.remember_roll(pad, rolled.velocity, rolled.place, length);
                continue;
            };
            if beat >= self.session.project.clips[clip].length() {
                continue;
            }
            if self.take != Some(pass) {
                self.session.checkpoint();
                self.take = Some(pass);
            }
            let note = Note {
                beat,
                length,
                pad: rolled.pad,
                velocity: rolled.velocity,
            };
            recorded |= self.session.project.clips[clip].put(note).is_some();
        }
        if recorded {
            self.session.touch();
            self.send_score();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hub;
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
            hub.lock().set_rolling(true);
            Self {
                hub,
                engine,
                feedback,
            }
        }

        /// Runs, and returns how many strikes were made that no hand did.
        fn beats(&mut self, beats: f64) -> usize {
            for i in 0..(beats * 24_000.0 / 128.0).round() as usize {
                self.engine.render(&mut [0.0; 256], 2);
                if i % 6 == 0 {
                    self.hub.lock().collect_rolls();
                }
            }
            self.hub.lock().collect_rolls();
            std::iter::from_fn(|| self.feedback.strikes.pop().ok()).count()
        }

        fn notes(&self) -> Vec<f64> {
            let state = self.hub.lock();
            state
                .session
                .current()
                .notes
                .iter()
                .map(|n| n.beat)
                .collect()
        }
    }

    #[test]
    fn a_held_pad_repeats_until_it_is_let_go() {
        let mut rig = Rig::new();
        rig.hub.lock().strike(2, 90);
        assert_eq!(rig.beats(1.1), 4);
        rig.hub.lock().release(2);
        assert_eq!(rig.beats(1.0), 0);
        rig.hub.lock().set_rolling(false);
        rig.hub.lock().strike(2, 90);
        assert_eq!(rig.beats(1.1), 0);
    }

    #[test]
    fn a_roll_is_recorded_on_the_grid_once() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hub.lock().strike(0, 100);
        rig.hub.lock().release(0);
        // A little late for beat 2.
        rig.beats(2.04);
        rig.hub.lock().strike(2, 90);
        assert_eq!(rig.beats(1.0), 4);
        rig.hub.lock().release(2);
        let recorded = [0.0, 2.0, 2.25, 2.5, 2.75, 3.0];
        assert_eq!(rig.notes(), recorded);
        rig.beats(4.96 - 0.04);
        // Exactly what was recorded comes round again, and nothing twice.
        assert_eq!(rig.beats(4.0), recorded.len());
        rig.hub.lock().undo();
        assert!(rig.notes().is_empty());
    }

    #[test]
    fn a_roll_without_rec_can_be_kept() {
        let mut rig = Rig::new();
        rig.hub.lock().play();
        rig.beats(1.0);
        rig.hub.lock().strike(2, 90);
        rig.beats(0.6);
        rig.hub.lock().release(2);
        assert!(rig.notes().is_empty());
        rig.hub.lock().keep();
        assert_eq!(rig.notes(), [1.0, 1.25, 1.5]);
    }
}

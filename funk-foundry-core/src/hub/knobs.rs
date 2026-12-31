//! Knob moves recorded into clips.

use super::State;
use crate::song::KNOBS;
use std::sync::atomic::Ordering::Relaxed;

/// After this many beats without a turn, the next one is a new gesture.
const PAUSE: f64 = 1.0;

/// The last turn that was recorded.
#[derive(Clone, Copy)]
pub(super) struct Turn {
    clip: usize,
    pass: u32,
    beat: f64,
    clock: f64,
}

impl State {
    /// Writes a turn of a knob, which was at `before`, into the clip that is playing.
    pub(super) fn record_turn(&mut self, knob: usize, before: f32) {
        let Some(shared) = self.shared().filter(|s| s.playing.load(Relaxed)) else {
            return;
        };
        let now = Turn {
            clip: shared.clip.load(Relaxed) as usize,
            pass: shared.pass.load(Relaxed),
            beat: shared.beat(),
            clock: shared.clock(),
        };
        // Not while counting in, nor in the moment an edit has made the clip shorter.
        let length = self.session.project.clips[now.clip].length();
        if !(0.0..length).contains(&now.beat) || self.session.song_mode {
            return;
        }
        if self.take != Some(now.pass) {
            self.session.checkpoint();
            self.take = Some(now.pass);
        }
        let last = self.turns[knob].replace(now);
        let last = last.filter(|l| l.clip == now.clip && now.clock - l.clock < PAUSE);
        let value = self.knobs[knob];
        self.edit(|session| {
            let clip = &mut session.project.clips[now.clip];
            // What was recorded there before gives way as far as the knob is being turned.
            match last {
                Some(last) if last.pass == now.pass => clip.forget_turns(knob, last.beat, now.beat),
                Some(last) => {
                    clip.forget_turns(knob, last.beat, length);
                    clip.forget_turns(knob, -1.0, now.beat);
                }
                None => {}
            }
            clip.turn(knob, now.beat, value, before);
            session.touch();
        });
        if last.is_none() {
            let clip = &self.session.project.clips[now.clip].name;
            self.hint = Some(format!(
                "{} is recorded into {clip}. Right-click the knob to forget it",
                KNOBS[knob]
            ));
        }
    }

    /// Takes the recorded moves of a knob out of the shown clip.
    pub fn forget_knob(&mut self, knob: usize) {
        let name = KNOBS[knob];
        let clip = self.session.current();
        let there = clip.turns.iter().any(|t| t.knob as usize == knob);
        if !there {
            self.hint = Some(format!(
                "{} has no moves of {name}. Turn it while recording",
                clip.name
            ));
            return;
        }
        self.hint = Some(format!("{} forgot its moves of {name}", clip.name));
        self.edit(|session| {
            session.checkpoint();
            let clip = session.clip_mut();
            clip.turns.retain(|t| t.knob as usize != knob);
        });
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
        /// Recording, with the loop going.
        fn new() -> Self {
            let hub = Hub::new(Layout::default());
            let (remote, engine, feedback) = channel(48_000.0);
            hub.lock().attach(remote, "test".into());
            hub.lock().set_bpm(120.0);
            hub.lock().set_knob(0, 0.5);
            hub.lock().toggle_record();
            hub.lock().strike(0, 100);
            Self {
                hub,
                engine,
                feedback,
            }
        }

        fn beats(&mut self, beats: f64) {
            for _ in 0..(beats * 24_000.0 / 128.0).round() as usize {
                self.engine.render(&mut [0.0; 256], 2);
            }
        }

        fn turn(&mut self, value: f32) {
            self.hub.lock().set_knob(0, value);
        }

        /// Where the knob is, as heard.
        fn heard(&self) -> f32 {
            self.feedback.shared.knob(0)
        }
    }

    #[test]
    fn a_turn_comes_back_each_time_round_and_the_hand_wins() {
        let mut rig = Rig::new();
        rig.beats(2.0);
        rig.turn(0.2);
        rig.beats(2.0);
        rig.turn(0.9);
        rig.beats(5.0);
        assert_eq!(rig.heard(), 0.5, "as it was before the first turn");
        rig.beats(2.0);
        assert_eq!(rig.heard(), 0.2);
        rig.beats(2.0);
        assert_eq!(rig.heard(), 0.9);
        rig.hub.lock().toggle_record();
        rig.turn(0.4);
        rig.beats(1.0);
        assert_eq!(rig.heard(), 0.4, "turned by hand");
        rig.beats(7.0);
        assert_eq!(rig.heard(), 0.9, "and back to the recording");
        rig.hub.lock().stop();
        rig.beats(0.1);
        assert_eq!(rig.heard(), 0.4, "stopped, it is where the hand left it");
    }

    #[test]
    fn turning_again_replaces_what_is_there_only_as_far_as_it_goes() {
        let mut rig = Rig::new();
        rig.beats(1.0);
        for value in [0.1, 0.2, 0.3, 0.4] {
            rig.turn(value);
            rig.beats(1.5);
        }
        rig.beats(2.0);
        // From beat 1 of the second time round, in half beats, to beat 3.
        for i in 0..5 {
            rig.turn([0.8, 0.81, 0.82, 0.83, 0.84][i]);
            rig.beats(0.5);
        }
        let turns = rig.hub.lock().session.current().turns.clone();
        let at: Vec<(f64, f32)> = turns
            .iter()
            .map(|t| ((t.beat * 10.0).round() / 10.0, t.value))
            .collect();
        assert_eq!(
            at,
            [
                (0.0, 0.5),
                (1.0, 0.8),
                (1.5, 0.81),
                (2.0, 0.82),
                (2.5, 0.83),
                (3.0, 0.84),
                (4.0, 0.3),
                (5.5, 0.4),
            ]
        );
        rig.hub.lock().undo();
        assert_eq!(rig.hub.lock().session.current().turns.len(), 5);
        rig.hub.lock().forget_knob(0);
        assert!(rig.hub.lock().session.current().turns.is_empty());
        rig.beats(0.1);
        assert_eq!(rig.heard(), 0.84);
    }

    #[test]
    fn nothing_is_recorded_without_rec() {
        let mut rig = Rig::new();
        rig.beats(1.0);
        rig.hub.lock().toggle_record();
        rig.turn(0.1);
        assert!(rig.hub.lock().session.current().turns.is_empty());
    }
}

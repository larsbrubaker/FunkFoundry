//! A two-bar loop recorded in layers: every pass, or press of REC, adds a layer that undo takes
//! off again. Positions are in beats, so a tempo change needs no rewriting.

pub const LENGTH: f64 = 8.0;
/// A sixteenth note.
pub const STEP: f64 = 0.25;
pub const CAPACITY: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub beat: f64,
    pub pad: u8,
    pub velocity: u8,
    /// Beats the note is held for.
    pub length: f64,
    pub layer: u32,
    id: u32,
    /// The pass this must not sound in: it was just played by hand, slightly before its step.
    silent_pass: u64,
}

/// A change to the loop, sent to the interface so its picture stays the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Add {
        beat: f32,
        pad: u8,
        velocity: u8,
        layer: u32,
    },
    RemoveLayer(u32),
    Clear,
}

/// The stretch of the loop one chunk covers.
pub struct Step {
    from: f64,
    to: f64,
    pass: u64,
    /// How many events there are to ask [`Looper::due`] about.
    pub events: usize,
    /// The beat number, when one starts in this stretch.
    pub beat_crossed: Option<u32>,
}

pub struct Looper {
    pub events: Vec<Event>,
    pub bpm: f32,
    pub playing: bool,
    pub recording: bool,
    pub quantize: bool,
    /// Recording into an empty, stopped loop starts with the first hit instead of at once.
    pub wait_for_first_hit: bool,
    at: f64,
    pass: u64,
    layer: u32,
    next_id: u32,
    /// The recorded event each held pad is still writing the length of, and when it began.
    held: [Option<(u32, f64)>; 64],
}

impl Looper {
    pub fn new() -> Self {
        Self {
            events: Vec::with_capacity(CAPACITY),
            bpm: 96.0,
            playing: false,
            recording: false,
            quantize: true,
            wait_for_first_hit: true,
            at: 0.0,
            pass: 0,
            layer: 0,
            next_id: 0,
            held: [None; 64],
        }
    }

    pub fn beat(&self) -> f64 {
        self.at
    }

    fn now(&self) -> f64 {
        self.pass as f64 * LENGTH + self.at
    }

    fn start(&mut self) {
        self.playing = true;
        self.at = 0.0;
        self.pass += 1;
    }

    pub fn play(&mut self) {
        if !self.playing {
            self.start();
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.recording = false;
        self.at = 0.0;
        self.held = [None; 64];
    }

    pub fn toggle_record(&mut self) {
        self.recording = !self.recording;
        if self.recording {
            self.layer += 1;
            if !self.playing && !(self.wait_for_first_hit && self.events.is_empty()) {
                self.start();
            }
        }
    }

    /// A pad played by hand. Returns what it added to the loop.
    pub fn record(&mut self, pad: u8, velocity: u8) -> Option<Edit> {
        if !self.recording || self.events.len() == CAPACITY {
            return None;
        }
        self.play();
        let mut beat = self.at;
        let mut silent_pass = self.pass;
        if self.quantize {
            beat = (self.at / STEP).round() * STEP;
            if beat >= LENGTH {
                beat -= LENGTH;
                silent_pass += 1;
            }
        }
        self.next_id += 1;
        let (id, layer) = (self.next_id, self.layer);
        self.held[pad as usize % 64] = Some((id, self.now()));
        self.events.push(Event {
            beat,
            pad,
            velocity,
            length: STEP,
            layer,
            id,
            silent_pass,
        });
        Some(Edit::Add {
            beat: beat as f32,
            pad,
            velocity,
            layer,
        })
    }

    pub fn released(&mut self, pad: u8) {
        if let Some((id, since)) = self.held[pad as usize % 64].take() {
            let length = (self.now() - since).clamp(0.05, LENGTH);
            if let Some(event) = self.events.iter_mut().find(|e| e.id == id) {
                event.length = length;
            }
        }
    }

    pub fn undo(&mut self) -> Option<Edit> {
        let layer = self.events.iter().map(|e| e.layer).max()?;
        self.events.retain(|e| e.layer != layer);
        Some(Edit::RemoveLayer(layer))
    }

    pub fn clear(&mut self) {
        self.events.clear();
        self.held = [None; 64];
    }

    /// Moves on by `beats` and says which stretch that was.
    pub fn advance(&mut self, beats: f64) -> Step {
        let (from, pass) = (self.at, self.pass);
        if !self.playing {
            return Step {
                from,
                to: from,
                pass,
                events: 0,
                beat_crossed: None,
            };
        }
        let to = from + beats;
        self.at = to;
        if to >= LENGTH {
            self.at = to - LENGTH;
            self.pass += 1;
            if self.recording && self.events.iter().any(|e| e.layer == self.layer) {
                self.layer += 1;
            }
        }
        let next_beat = from.ceil();
        let beat_crossed = (next_beat < to).then_some(next_beat as u32 % LENGTH as u32);
        Step {
            from,
            to,
            pass,
            events: self.events.len(),
            beat_crossed,
        }
    }

    /// Event `index`, if it sounds within `step`.
    pub fn due(&self, index: usize, step: &Step) -> Option<Event> {
        let event = *self.events.get(index)?;
        let this_pass = event.beat >= step.from && event.beat < step.to;
        let after_wrap = event.beat + LENGTH < step.to;
        let sounds = (this_pass && event.silent_pass != step.pass)
            || (after_wrap && event.silent_pass != step.pass + 1);
        sounds.then_some(event)
    }
}

impl Default for Looper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs for `beats` in small steps and returns the pads struck, with the time of each.
    fn run(looper: &mut Looper, beats: f64) -> Vec<(u8, f64)> {
        let mut struck = Vec::new();
        let mut at = 0.0;
        while at < beats - 1e-9 {
            let step = looper.advance(1.0 / 128.0);
            for i in 0..looper.events.len() {
                if let Some(event) = looper.due(i, &step) {
                    struck.push((event.pad, at));
                }
            }
            at += 1.0 / 128.0;
        }
        struck
    }

    #[test]
    fn recording_waits_for_the_first_hit_then_repeats_it() {
        let mut looper = Looper::new();
        looper.toggle_record();
        assert!(!looper.playing);
        looper.record(3, 100);
        assert!(looper.playing);
        assert_eq!(
            run(&mut looper, LENGTH),
            [],
            "played by hand, so not doubled"
        );
        assert_eq!(run(&mut looper, LENGTH), [(3, 0.0)]);
    }

    #[test]
    fn hits_snap_to_the_nearest_step_and_are_never_doubled() {
        for late in [-0.1, 0.1] {
            let mut looper = Looper::new();
            looper.wait_for_first_hit = false;
            looper.toggle_record();
            run(&mut looper, 2.0 + late);
            looper.record(1, 90);
            assert_eq!(looper.events[0].beat, 2.0);
            assert_eq!(run(&mut looper, 4.0), [], "late {late}");
            assert_eq!(run(&mut looper, LENGTH).len(), 1, "late {late}");
        }
    }

    #[test]
    fn a_hit_just_before_the_loop_ends_snaps_to_its_start() {
        let mut looper = Looper::new();
        looper.wait_for_first_hit = false;
        looper.toggle_record();
        run(&mut looper, LENGTH - 0.0625);
        looper.record(1, 90);
        assert_eq!(looper.events[0].beat, 0.0);
        assert_eq!(run(&mut looper, 1.0), []);
        assert_eq!(run(&mut looper, LENGTH).len(), 1);
    }

    #[test]
    fn undo_takes_off_one_layer_at_a_time() {
        let mut looper = Looper::new();
        looper.toggle_record();
        looper.record(0, 100);
        run(&mut looper, LENGTH);
        looper.record(1, 100);
        assert!(looper.undo().is_some());
        assert_eq!(looper.events.iter().map(|e| e.pad).collect::<Vec<_>>(), [0]);
        assert!(looper.undo().is_some());
        assert_eq!(looper.undo(), None);
    }

    #[test]
    fn a_held_note_keeps_its_length() {
        let mut looper = Looper::new();
        looper.toggle_record();
        looper.record(40, 100);
        run(&mut looper, 1.5);
        looper.released(40);
        assert!((looper.events[0].length - 1.5).abs() < 0.02);
    }

    #[test]
    fn the_click_falls_on_every_beat() {
        let mut looper = Looper::new();
        looper.play();
        let beats: Vec<u32> = (0..16 * 128)
            .filter_map(|_| looper.advance(1.0 / 128.0).beat_crossed)
            .collect();
        assert_eq!(beats, [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7]);
    }
}

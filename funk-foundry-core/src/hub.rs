//! Where the threads meet. The MIDI thread and the interface both act on the unit through a
//! [`Hub`]; its lock is never taken by the audio thread, which only reads the command queue.

mod keep;
mod knobs;
mod launch;
mod music;
mod roll;
mod sounds;

use keep::Played;

use crate::layout::{Control, Layout, Learn, PADS, TRANSPORT};
use crate::library::Library;
use crate::midi::{self, Midi, Transport};
use crate::session::Session;
use crate::song::{Project, Snap};
use crate::synth::{Command, Remote, Shared};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, MutexGuard};
use web_time::{Duration, Instant};

const LOG_LINES: usize = 64;
/// How long after its last move a control counts as at rest.
const SETTLE: Duration = Duration::from_millis(700);

/// Where the knobs and faders were, kept between runs. The unit cannot be asked: it only says
/// where a control is when that control moves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Positions {
    pub faders: [f32; 6],
    pub knobs: [f32; 6],
}

impl Positions {
    pub const START: Self = Self {
        faders: [0.85, 0.75, 0.8, 0.7, 0.5, 0.8],
        knobs: [0.5, 0.2, 0.15, 0.15, 0.2, 0.5],
    };
}

/// A recorded note whose pad is still held, so its length is not known yet.
struct Held {
    pad: usize,
    clip: usize,
    beat: f64,
    since: f64,
}

/// Something launched, and the time on the engine's clock it is heard from.
struct Cue {
    clip: usize,
    mutes: [bool; 4],
    start: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PadState {
    pub down: bool,
    pub velocity: u8,
    pub pressure: u8,
    /// Counts every hit, so the interface can tell two hits in one frame from one.
    pub hits: u64,
}

pub struct State {
    pub pads: [PadState; PADS],
    /// 0 to 1.
    pub faders: [f32; 6],
    pub knobs: [f32; 6],
    /// Whether the unit has said where each one is since it was connected.
    pub faders_known: [bool; 6],
    pub knobs_known: [bool; 6],
    pub bank: usize,
    pub session: Session,
    pub recording: bool,
    /// The grid that recorded and written notes go to, if any.
    pub snap: Option<Snap>,
    pub click: bool,
    /// Whether held pads repeat.
    pub rolling: bool,
    /// The name of the connected unit.
    pub device: Option<String>,
    pub audio: Result<String, String>,
    pub layout: Layout,
    pub learn: Option<Learn>,
    pub log: VecDeque<String>,
    /// Messages received, clock ticks left out.
    pub messages: u64,
    pub last_control: Option<(Control, Instant)>,
    pub last_message: Option<Instant>,
    /// What to tell the user, such as a CC that no control has.
    pub hint: Option<String>,
    remote: Option<Remote>,
    /// Whether the pads start clips instead of sounds.
    pub launching: bool,
    /// Banks dropped out while launching.
    pub mutes: [bool; 4],
    /// The launches so far, while they are being recorded into the song.
    performance: Option<Vec<Cue>>,
    /// When the song was last asked for while it had no sections.
    pub song_wanted: Option<Instant>,
    /// The clip whose length the take under way decides.
    growing: Option<usize>,
    held: Vec<Held>,
    /// The last hits that were not recorded.
    played: VecDeque<Played>,
    /// The last recorded turn of each knob.
    turns: [Option<knobs::Turn>; 6],
    /// The time round the loop that is being recorded; each is one step for undo.
    take: Option<u32>,
    layout_changed: bool,
    positions_changed: bool,
    /// Which pad each held note struck, so its release finds that pad after a bank change.
    sounding: Vec<((u8, u8), usize)>,
}

impl State {
    fn send(&mut self, command: Command) {
        if let Some(remote) = &mut self.remote {
            // Full only if the audio has stalled; a late note is worse than a lost one.
            let _ = remote.push(command);
        }
    }

    pub fn strike(&mut self, pad: usize, velocity: u8) {
        let p = &mut self.pads[pad];
        p.down = true;
        p.velocity = velocity;
        p.pressure = 0;
        p.hits += 1;
        if self.launching {
            self.launch_pad(pad % 16);
            return;
        }
        self.bank = pad / 16;
        let recorded = self.recording && self.record(pad, velocity);
        if !recorded {
            self.remember_hit(pad, velocity);
        }
        self.audition(pad, velocity);
        // After the strike, which tells the engine not to play this very note again.
        if recorded {
            self.send_score();
        }
    }

    /// Plays a pad without recording it.
    pub fn audition(&mut self, pad: usize, velocity: u8) {
        self.send(Command::Strike {
            pad: pad as u8,
            velocity,
        });
    }

    pub fn shared(&self) -> Option<&Shared> {
        self.remote.as_ref().map(|r| &*r.shared)
    }

    pub fn playing(&self) -> bool {
        self.shared().is_some_and(|s| s.playing.load(Relaxed))
    }

    fn remember_mix(&mut self) {
        self.positions_changed = true;
        self.session.project.mix = Some(Positions {
            faders: self.faders,
            knobs: self.knobs,
        });
        if !self.session.project.is_empty() {
            self.session.touch();
        }
    }

    pub fn release(&mut self, pad: usize) {
        self.pads[pad].down = false;
        self.pads[pad].pressure = 0;
        self.silence(pad);
        self.end_held(pad);
        self.remember_release(pad);
    }

    /// Ends what [`Self::audition`] began.
    pub fn silence(&mut self, pad: usize) {
        self.send(Command::Release { pad: pad as u8 });
    }

    fn press(&mut self, pad: usize, value: u8) {
        self.pads[pad].pressure = value;
        self.send(Command::Pressure {
            pad: pad as u8,
            value: value as f32 / 127.0,
        });
    }

    pub fn set_fader(&mut self, i: usize, value: f32) {
        self.faders[i] = value.clamp(0.0, 1.0);
        self.remember_mix();
        self.last_control = Some((Control::Fader(i), Instant::now()));
        self.send(Command::Fader(i as u8, self.faders[i]));
    }

    pub fn set_knob(&mut self, i: usize, value: f32) {
        let before = std::mem::replace(&mut self.knobs[i], value.clamp(0.0, 1.0));
        if self.recording {
            self.record_turn(i, before);
        }
        self.remember_mix();
        self.last_control = Some((Control::Knob(i), Instant::now()));
        self.send(Command::Knob(i as u8, self.knobs[i]));
    }

    pub fn set_snap(&mut self, snap: Option<Snap>) {
        self.snap = snap;
        self.send(Command::Snap(self.grid().step()));
    }

    /// The grid drawn and stepped along, which is there with snapping off too.
    pub fn grid(&self) -> Snap {
        self.snap.unwrap_or(Snap::SIXTEENTH)
    }

    pub fn set_click(&mut self, on: bool) {
        self.click = on;
        self.send(Command::Click(on));
    }

    /// On the unit, REWIND takes back the last pass or edit and FORWARD switches the click.
    pub fn transport(&mut self, button: Transport) {
        self.last_control = TRANSPORT
            .iter()
            .position(|t| *t == button)
            .map(|i| (Control::Transport(i), Instant::now()));
        match button {
            Transport::Rewind => self.undo(),
            Transport::Forward => self.set_click(!self.click),
            Transport::Stop if self.playing() || self.recording => self.stop(),
            // Pressed again, back to the start.
            Transport::Stop => self.session.section = 0,
            Transport::Play => self.play(),
            Transport::Record => self.toggle_record(),
        }
    }

    pub fn skip_learn(&mut self) {
        if self.learn.as_mut().is_some_and(|l| !l.skip()) {
            self.learn = None;
        }
    }

    /// Hands the audio thread's queue over, with every setting it needs to catch up.
    pub fn attach(&mut self, remote: Remote, description: String) {
        self.remote = Some(remote);
        self.audio = Ok(description);
        self.set_recording(false);
        self.send_all();
    }

    fn send_all(&mut self) {
        for i in 0..6 {
            self.send(Command::Fader(i as u8, self.faders[i]));
            self.send(Command::Knob(i as u8, self.knobs[i]));
        }
        self.send(Command::Bpm(self.session.project.bpm));
        self.send(Command::Click(self.click));
        self.send(Command::Roll(self.rolling));
        self.send(Command::Snap(self.grid().step()));
        self.send_score();
        self.send(Command::Select(self.session.clip as u8));
    }

    /// Takes up the positions of an earlier run, before the audio starts.
    pub fn restore(&mut self, positions: Positions) {
        self.faders = positions.faders.map(|v| v.clamp(0.0, 1.0));
        self.knobs = positions.knobs.map(|v| v.clamp(0.0, 1.0));
    }

    /// The positions, once, after they changed and came to rest.
    pub fn take_settled_positions(&mut self) -> Option<Positions> {
        let resting = self
            .last_control
            .is_none_or(|(_, at)| at.elapsed() > SETTLE);
        (resting && std::mem::take(&mut self.positions_changed)).then_some(Positions {
            faders: self.faders,
            knobs: self.knobs,
        })
    }

    /// Forgets the unit; nothing may stay held once it can no longer say "released".
    pub fn detach_device(&mut self) {
        self.device = None;
        self.faders_known = [false; 6];
        self.knobs_known = [false; 6];
        self.release_all();
    }

    fn release_all(&mut self) {
        self.sounding.clear();
        for pad in 0..PADS {
            if self.pads[pad].down {
                self.release(pad);
            }
        }
    }

    /// Whether there is something to save, now or once it comes to rest.
    pub fn unsaved(&self) -> bool {
        self.session.unsaved() || self.layout_changed || self.positions_changed
    }

    /// The layout, once, after the learn walk changed it.
    pub fn take_changed_layout(&mut self) -> Option<Layout> {
        std::mem::take(&mut self.layout_changed).then(|| self.layout.clone())
    }

    fn receive(&mut self, bytes: &[u8]) {
        let message = midi::parse(bytes);
        if message == Midi::Tick {
            return;
        }
        self.messages += 1;
        self.last_message = Some(Instant::now());
        if self.log.len() == LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(midi::describe(bytes));

        if let Some(learn) = &mut self.learn {
            if let Some(goes_on) = learn.offer(message, &mut self.layout) {
                self.layout_changed = true;
                self.hint = None;
                if !goes_on {
                    self.learn = None;
                }
            }
            // The transport must not start the loop while its buttons are being learned.
            if matches!(message, Midi::Transport(_)) {
                return;
            }
        }
        match message {
            Midi::NoteOn { ch, note, vel } => {
                let (pad, known) = self.layout.pad_or_guess(ch, note, self.bank);
                if !known {
                    self.hint = Some(format!("Note {note} is not on the map yet: press LEARN"));
                }
                self.sounding.retain(|(key, _)| *key != (ch, note));
                self.sounding.push(((ch, note), pad));
                self.strike(pad, vel);
            }
            Midi::NoteOff { ch, note } => {
                if let Some(i) = self.sounding.iter().position(|(key, _)| *key == (ch, note)) {
                    let (_, pad) = self.sounding.swap_remove(i);
                    self.release(pad);
                }
            }
            Midi::PolyPressure { ch, note, value } => {
                if let Some((_, pad)) = self.sounding.iter().find(|(key, _)| *key == (ch, note)) {
                    self.press(*pad, value);
                }
            }
            // Channel pressure does not say which pad, so it goes to every held one.
            Midi::ChannelPressure { value, .. } => {
                for pad in 0..PADS {
                    if self.pads[pad].down {
                        self.press(pad, value);
                    }
                }
            }
            Midi::Control { ch, cc, value } => match self.layout.control(ch, cc) {
                Some(Control::Fader(i)) => {
                    self.faders_known[i] = true;
                    self.set_fader(i, value as f32 / 127.0);
                }
                Some(Control::Knob(i)) => {
                    self.knobs_known[i] = true;
                    self.set_knob(i, value as f32 / 127.0);
                }
                Some(Control::Transport(i)) if value > 0 && self.learn.is_none() => {
                    self.transport(TRANSPORT[i])
                }
                Some(_) => {}
                None => {
                    self.hint = Some(format!("CC {cc} is not on the map yet: press LEARN"));
                }
            },
            Midi::Transport(t) => self.transport(t),
            Midi::NotesOff => self.release_all(),
            Midi::ResetControllers => {
                for pad in 0..PADS {
                    if self.pads[pad].pressure > 0 {
                        self.press(pad, 0);
                    }
                }
            }
            Midi::Program { .. } | Midi::Tick | Midi::Other => {}
        }
    }
}

#[derive(Clone)]
pub struct Hub(Arc<Mutex<State>>);

impl Hub {
    pub fn new(layout: Layout) -> Self {
        Self(Arc::new(Mutex::new(State {
            pads: [PadState::default(); PADS],
            faders: Positions::START.faders,
            knobs: Positions::START.knobs,
            faders_known: [false; 6],
            knobs_known: [false; 6],
            bank: 0,
            session: Session::new(Project::new("Untitled")),
            recording: false,
            snap: Some(Snap::SIXTEENTH),
            click: false,
            rolling: false,
            device: None,
            audio: Err("starting".into()),
            layout,
            learn: None,
            log: VecDeque::with_capacity(LOG_LINES),
            messages: 0,
            last_control: None,
            last_message: None,
            hint: None,
            remote: None,
            launching: false,
            mutes: [false; 4],
            performance: None,
            song_wanted: None,
            growing: None,
            held: Vec::new(),
            played: VecDeque::new(),
            turns: [None; 6],
            take: None,
            layout_changed: false,
            positions_changed: false,
            sounding: Vec::new(),
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        // A panic elsewhere must not silence the pads: the state is plain values, always usable.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Writes the song when it changed and came to rest, or at once if `now`.
    pub fn save(&self, library: &Library, now: bool) {
        let Some(project) = self.lock().session.take_unsaved(now) else {
            return;
        };
        // A song nobody has put anything into leaves no file.
        if project.is_empty() && !library.has(&project.name) {
            return;
        }
        if let Err(error) = library.save(&project) {
            let mut state = self.lock();
            state.hint = Some(format!("The song was not saved: {error}"));
            state.session.touch();
        }
    }

    /// A message from the unit. Called on the MIDI thread; wakes the interface.
    pub fn midi(&self, bytes: &[u8]) {
        self.lock().receive(bytes);
        if midi::parse(bytes) != Midi::Tick {
            agg_gui::animation::signal_async_state_change();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    fn hub() -> (Hub, (synth::Engine, synth::Feedback)) {
        let hub = Hub::new(Layout::default());
        let (remote, engine, feedback) = synth::channel(48_000.0);
        hub.lock().attach(remote, "test".into());
        (hub, (engine, feedback))
    }

    #[test]
    fn a_pad_hit_reaches_the_sound_engine_and_the_display() {
        let (hub, (mut engine, feedback)) = hub();
        hub.midi(&[0x90, 37, 101]);
        engine.render(&mut [0.0; 256], 2);
        assert_eq!(feedback.shared.voices.load(Relaxed), 1);
        assert!(hub.lock().pads[1].down);
        hub.midi(&[0xD0, 64]);
        assert_eq!(hub.lock().pads[1].pressure, 64);
        hub.midi(&[0x80, 37, 0]);
        assert!(!hub.lock().pads[1].down);
    }

    #[test]
    fn hitting_another_bank_shows_it() {
        let (hub, _rx) = hub();
        hub.midi(&[0x90, 36 + 33, 80]);
        assert_eq!(hub.lock().bank, 2);
    }

    #[test]
    fn learning_transport_does_not_start_the_loop() {
        let (hub, mut rig) = hub();
        let mut learn = Learn::new(0);
        learn.aim(Control::Transport(3));
        hub.lock().learn = Some(learn);
        hub.midi(&[0xF0, 0x7F, 0x7F, 6, 2, 0xF7]);
        rig.0.render(&mut [0.0; 256], 2);
        assert!(!hub.lock().playing());
        assert!(hub.lock().take_changed_layout().is_some());
        assert!(hub.lock().take_changed_layout().is_none());
    }

    #[test]
    fn unplugging_releases_held_pads() {
        let (hub, _rig) = hub();
        hub.midi(&[0x90, 36, 80]);
        hub.lock().detach_device();
        assert!(!hub.lock().pads[0].down);
    }

    #[test]
    fn a_control_is_known_once_the_unit_moves_it() {
        let (hub, _rx) = hub();
        let mut learn = Learn::new(0);
        learn.aim(Control::Fader(2));
        hub.lock().learn = Some(learn);
        hub.midi(&[0xB0, 3, 127]);
        let mut state = hub.lock();
        assert_eq!(
            state.faders_known,
            [false, false, true, false, false, false]
        );
        assert_eq!(state.take_settled_positions(), None, "still moving");
        state.last_control = None;
        assert_eq!(state.take_settled_positions().unwrap().faders[2], 1.0);
        assert_eq!(state.take_settled_positions(), None, "saved once");
        state.detach_device();
        assert_eq!(state.faders_known, [false; 6]);
    }

    #[test]
    fn all_notes_off_lets_every_pad_go() {
        let (hub, _rx) = hub();
        hub.midi(&[0x90, 36, 80]);
        hub.midi(&[0x90, 80, 80]);
        hub.midi(&[0xB0, 123, 0]);
        assert!(hub.lock().pads.iter().all(|p| !p.down));
        assert_eq!(hub.lock().hint, None);
    }

    /// What a real MPD26 sent as its banks A, B, C and D were chosen in turn, with pads 1 to 16
    /// hit in each. (The one slip in the recording, a skipped pad in D, is left out.)
    #[test]
    fn a_real_unit_changes_bank_once_for_each_bank_chosen() {
        let (hub, _rx) = hub();
        let mut shown = Vec::new();
        for first in [36u8, 48, 60, 72] {
            for note in first..first + 16 {
                hub.midi(&[0x90, note, 100]);
                hub.midi(&[0x80, note, 0]);
                shown.push(hub.lock().bank);
            }
        }
        shown.dedup();
        assert_eq!(shown, [0, 1, 2, 3]);
    }

    #[test]
    fn a_bank_reached_past_another_starts_at_its_own_first_pad() {
        for (from, to) in [(0usize, 2usize), (0, 3), (1, 3), (2, 0), (3, 0), (3, 1)] {
            let (hub, _rx) = hub();
            let first = |bank: usize| [36u8, 48, 60, 72][bank];
            hub.midi(&[0x90, first(from) + 6, 100]);
            assert_eq!(hub.lock().bank, from);
            for i in 0..16 {
                hub.midi(&[0x90, first(to) + i, 100]);
                assert_eq!(hub.lock().pads[to * 16 + i as usize].hits, 1);
            }
        }
    }

    #[test]
    fn playing_within_a_bank_never_leaves_it() {
        for (bank, first) in [36u8, 48, 60, 72].into_iter().enumerate() {
            let (hub, _rx) = hub();
            // A pad only this bank has, then every pad in a jumbled order.
            hub.midi(&[0x90, [40, 56, 68, 80][bank], 100]);
            for i in 0..64u8 {
                let pad = i % 16 * 7 % 16;
                hub.midi(&[0x90, first + pad, 100]);
                let state = hub.lock();
                assert_eq!(state.bank, bank);
                assert!(state.pads[bank * 16 + pad as usize].hits > 0);
            }
        }
    }
}

//! The sound engine: everything the audio thread runs.
//!
//! [`channel`] makes an [`Engine`], the queue that commands it, and the [`Feedback`] the interface
//! draws from. The engine allocates only while it is built; [`Engine::render`] neither allocates,
//! locks nor waits, because a missed deadline is an audible click.
//!
//! - [`kit`]: the sound of every pad.
//! - [`voice`]: one sounding note, a drum or a tone.
//! - [`effects`]: the filter, drive, delay and reverb the knobs control.
//! - [`looper`]: the recorded loop.

pub mod effects;
pub mod kit;
pub mod looper;
pub mod voice;

use effects::Effects;
use looper::{Edit, Looper};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use voice::Voice;

/// Frames between control updates and loop checks: a third of a millisecond.
const CHUNK: usize = 16;
const VOICES: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Strike {
        pad: u8,
        velocity: u8,
    },
    Release {
        pad: u8,
    },
    Pressure {
        pad: u8,
        value: f32,
    },
    /// Drums, percussion, bass and keys levels, length, master level.
    Fader(u8, f32),
    /// Filter, resonance, drive, delay, reverb, tune.
    Knob(u8, f32),
    Kit(u8),
    Bpm(f32),
    Quantize(bool),
    Click(bool),
    Play,
    Stop,
    Record,
    Undo,
    Clear,
}

/// Values the interface polls.
#[derive(Default)]
pub struct Shared {
    beat: AtomicU32,
    peak: AtomicU32,
    pub playing: AtomicBool,
    pub recording: AtomicBool,
    pub voices: AtomicU32,
}

impl Shared {
    pub fn beat(&self) -> f32 {
        f32::from_bits(self.beat.load(Relaxed))
    }
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak.load(Relaxed))
    }
}

/// What the audio thread tells the interface.
pub struct Feedback {
    /// Pads the loop struck, with their velocity.
    pub strikes: Consumer<(u8, u8)>,
    pub edits: Consumer<Edit>,
    /// The output, mixed to mono, for the scope. Dropped when nobody reads it.
    pub scope: Consumer<f32>,
    pub shared: Arc<Shared>,
}

pub struct Engine {
    rate: f32,
    commands: Consumer<Command>,
    strikes: Producer<(u8, u8)>,
    edits: Producer<Edit>,
    scope: Producer<f32>,
    shared: Arc<Shared>,
    voices: Vec<Voice>,
    effects: Effects,
    looper: Looper,
    kit: usize,
    faders: [f32; 6],
    levels: [f32; 6],
    tune: f32,
    click: bool,
    click_phase: f32,
    click_env: f32,
    click_freq: f32,
    peak: f32,
    seed: u32,
}

pub fn channel(sample_rate: f32) -> (Producer<Command>, Engine, Feedback) {
    let (command_tx, commands) = RingBuffer::new(1024);
    let (strikes, strikes_rx) = RingBuffer::new(1024);
    let (edits, edits_rx) = RingBuffer::new(looper::CAPACITY * 2);
    let (scope, scope_rx) = RingBuffer::new(8192);
    let shared = Arc::new(Shared::default());
    let engine = Engine {
        rate: sample_rate,
        commands,
        strikes,
        edits,
        scope,
        shared: Arc::clone(&shared),
        voices: vec![Voice::silent(); VOICES],
        effects: Effects::new(sample_rate),
        looper: Looper::new(),
        kit: 0,
        faders: [0.8; 6],
        levels: [0.0; 6],
        tune: 0.0,
        click: false,
        click_phase: 0.0,
        click_env: 0.0,
        click_freq: 1000.0,
        peak: 0.0,
        seed: 0x1234_5678,
    };
    let feedback = Feedback {
        strikes: strikes_rx,
        edits: edits_rx,
        scope: scope_rx,
        shared,
    };
    (command_tx, engine, feedback)
}

impl Engine {
    /// Fills interleaved `out`. Channels past the second are silent; one channel gets the mix.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        while let Ok(command) = self.commands.pop() {
            self.obey(command);
        }
        for block in out.chunks_mut(CHUNK * channels.max(1)) {
            self.chunk(block, channels.max(1));
        }
        self.shared
            .beat
            .store((self.looper.beat() as f32).to_bits(), Relaxed);
        self.shared.peak.store(self.peak.to_bits(), Relaxed);
        self.shared.playing.store(self.looper.playing, Relaxed);
        self.shared.recording.store(self.looper.recording, Relaxed);
        let live = self.voices.iter().filter(|v| v.active()).count();
        self.shared.voices.store(live as u32, Relaxed);
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Strike { pad, velocity } => {
                self.strike(pad, velocity, None);
                if let Some(edit) = self.looper.record(pad, velocity) {
                    let _ = self.edits.push(edit);
                }
            }
            Command::Release { pad } => {
                self.release(pad);
                self.looper.released(pad);
            }
            Command::Pressure { pad, value } => {
                let held = self.voices.iter_mut().filter(|v| v.pad == pad);
                held.for_each(|v| v.pressure = value);
            }
            Command::Fader(i, value) => self.faders[i as usize % 6] = value,
            Command::Knob(5, value) => self.tune = ((value - 0.5) * 24.0).round(),
            Command::Knob(i, value) => self.effects.set(i as usize, value),
            Command::Kit(kit) => self.kit = kit as usize % kit::KITS.len(),
            Command::Bpm(bpm) => {
                self.looper.bpm = bpm;
                self.effects.set_delay_seconds(60.0 / bpm * 0.75);
            }
            Command::Quantize(on) => self.looper.quantize = on,
            Command::Click(on) => {
                self.click = on;
                self.looper.wait_for_first_hit = !on;
            }
            Command::Play => self.looper.play(),
            Command::Record => self.looper.toggle_record(),
            Command::Stop => {
                self.looper.stop();
                self.voices.iter_mut().for_each(Voice::release);
            }
            Command::Undo => {
                if let Some(edit) = self.looper.undo() {
                    let _ = self.edits.push(edit);
                }
            }
            Command::Clear => {
                self.looper.clear();
                let _ = self.edits.push(Edit::Clear);
            }
        }
    }

    /// `hold` is how long a loop note lasts, in seconds; a played one lasts until its release.
    fn strike(&mut self, pad: u8, velocity: u8, hold: Option<f32>) {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let sound = kit::sound(self.kit, pad as usize);
        let length = 2f32.powf((self.faders[4] - 0.5) * 3.0);
        let new = Voice::start(
            pad,
            sound,
            velocity,
            self.tune,
            length,
            hold,
            self.rate,
            self.seed | 1,
        );
        if new.choke != 0 {
            let group = self.voices.iter_mut().filter(|v| v.choke == new.choke);
            group.for_each(Voice::choke_off);
        }
        // A held tone struck again would otherwise lose the voice its release belongs to.
        self.voices
            .iter_mut()
            .filter(|v| v.pad == pad)
            .for_each(Voice::release);
        let quietest = self
            .voices
            .iter_mut()
            .min_by(|a, b| a.level().total_cmp(&b.level()));
        if let Some(slot) = quietest {
            *slot = new;
        }
    }

    fn release(&mut self, pad: u8) {
        self.voices
            .iter_mut()
            .filter(|v| v.pad == pad)
            .for_each(Voice::release);
    }

    fn chunk(&mut self, out: &mut [f32], channels: usize) {
        let frames = out.len() / channels;
        let beats = frames as f64 / self.rate as f64 * self.looper.bpm as f64 / 60.0;
        let step = self.looper.advance(beats);
        for i in 0..step.events {
            let Some(event) = self.looper.due(i, &step) else {
                continue;
            };
            let hold = event.length as f32 * 60.0 / self.looper.bpm;
            self.strike(event.pad, event.velocity, Some(hold));
            let _ = self.strikes.push((event.pad, event.velocity));
        }
        if let (true, Some(beat)) = (self.click, step.beat_crossed) {
            self.click_env = 1.0;
            self.click_phase = 0.0;
            self.click_freq = if beat % 4 == 0 { 1760.0 } else { 1175.0 };
        }

        for (level, fader) in self.levels.iter_mut().zip(self.faders) {
            // Squared, which is closer to how loudness is heard than the bare position.
            *level += (fader * fader * 1.4 - *level) * 0.06;
        }
        self.effects.update();

        let mut mix = [[0.0f32; 2]; CHUNK];
        for voice in self.voices.iter_mut().filter(|v| v.active()) {
            let level = self.levels[voice.pad as usize / 16 % 4];
            voice.render(&mut mix[..frames], level);
        }
        let master = self.levels[5];
        for (frame, dry) in out.chunks_mut(channels).zip(mix) {
            let mut wet = self.effects.process(dry);
            if self.click_env > 0.001 {
                self.click_phase += self.click_freq / self.rate;
                self.click_env *= 1.0 - 90.0 / self.rate;
                let tick = (self.click_phase * std::f32::consts::TAU).sin() * self.click_env * 0.25;
                wet = [wet[0] + tick, wet[1] + tick];
            }
            let [left, right] = wet.map(|s| effects::soft_clip(s * master));
            let mono = (left + right) * 0.5;
            let loud = left.abs().max(right.abs());
            self.peak = loud.max(self.peak * (1.0 - 5.0 / self.rate));
            let _ = self.scope.push(mono);
            match frame {
                [one] => *one = mono,
                [l, r, rest @ ..] => {
                    *l = left;
                    *r = right;
                    rest.fill(0.0);
                }
                [] => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;

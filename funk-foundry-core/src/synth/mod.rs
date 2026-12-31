//! The sound engine: everything the audio thread runs.
//!
//! [`channel`] makes an [`Engine`], the queue that commands it, and the [`Feedback`] the interface
//! draws from. The engine allocates only while it is built; [`Engine::render`] neither allocates,
//! locks nor waits, because a missed deadline is an audible click.
//!
//! - [`kit`]: the sound of every pad.
//! - [`voice`]: one sounding note, a drum or a tone.
//! - [`effects`]: the filter, drive, delay and reverb the knobs control.
//! - [`roll`]: held pads that strike again and again.
//! - [`player`]: which notes are due, from a clip or the song.

pub mod effects;
pub mod kit;
pub mod player;
pub mod roll;
pub mod voice;

use crate::hub::Positions;
use effects::Effects;
use player::{Player, Score};
use roll::{Rolled, Rolls};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use voice::Voice;

/// Frames between control updates and loop checks: a third of a millisecond.
const CHUNK: usize = 16;
const VOICES: usize = 40;
/// How far a hard kick pushes each bank down, so that the two do not add up to mud: the bass most,
/// the keys a little.
const DUCK: [f32; 4] = [0.0, 0.0, 0.6, 0.25];
/// Seconds until about a third of that is left.
const DUCK_TIME: f32 = 0.11;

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
    Bpm(f32),
    /// The step recorded hits are snapped to, in beats.
    Snap(f64),
    Click(bool),
    /// Whether held pads repeat.
    Roll(bool),
    /// The music to play from now on.
    Score(Box<Score>),
    Select(u8),
    /// Where the section that is playing went in the next score.
    Section(usize),
    /// Goes to a clip when the bar ends.
    Launch(u8),
    Mutes([bool; 4]),
    Play {
        song: bool,
        section: usize,
        /// Below 0 to count in.
        beat: f64,
    },
    Stop,
    Recording(bool),
}

/// Values the other threads poll.
#[derive(Default)]
pub struct Shared {
    beat: AtomicU64,
    clock: AtomicU64,
    peak: AtomicU32,
    pub playing: AtomicBool,
    pub song_mode: AtomicBool,
    pub clip: AtomicU32,
    pub section: AtomicU32,
    /// Times round the clip since the section began.
    pub rounds: AtomicU32,
    /// Counts the times a clip began.
    pub pass: AtomicU32,
    pub voices: AtomicU32,
    knobs: [AtomicU32; 6],
    /// Set to have the output copied to [`Feedback::tape`].
    pub taping: AtomicBool,
    /// Frames the tape missed because its writer fell behind.
    pub tape_lost: AtomicU32,
}

impl Shared {
    /// Beats into the clip, below 0 while counting in: where a pad hit now is heard.
    pub fn beat(&self) -> f64 {
        f64::from_bits(self.beat.load(Relaxed))
    }
    /// Beats played so far, which never goes back.
    pub fn clock(&self) -> f64 {
        f64::from_bits(self.clock.load(Relaxed))
    }
    /// Where a knob is, as heard: the clip may turn it.
    pub fn knob(&self, i: usize) -> f32 {
        f32::from_bits(self.knobs[i].load(Relaxed))
    }
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak.load(Relaxed))
    }
}

/// The way to command an [`Engine`] from another thread.
pub struct Remote {
    queue: Producer<Command>,
    /// Scores the engine is done with, freed here because freeing may take a while.
    retired: Consumer<Box<Score>>,
    /// What the rolls struck.
    pub rolled: Consumer<Rolled>,
    pub shared: Arc<Shared>,
}

impl Remote {
    /// Fails only when the engine has stopped reading.
    pub fn push(&mut self, command: Command) -> Result<(), &'static str> {
        while self.retired.pop().is_ok() {}
        self.queue
            .push(command)
            .map_err(|_| "the audio has stalled")
    }
}

/// What the audio thread tells the interface.
pub struct Feedback {
    /// Pads the music struck, with their velocity.
    pub strikes: Consumer<(u8, u8)>,
    /// The output, mixed to mono, for the scope. Dropped when nobody reads it.
    pub scope: Consumer<f32>,
    /// The output without the click, while [`Shared::taping`]. Taken by whoever records it.
    pub tape: Option<Consumer<[f32; 2]>>,
    pub rate: u32,
    pub shared: Arc<Shared>,
}

pub struct Engine {
    rate: f32,
    commands: Consumer<Command>,
    strikes: Producer<(u8, u8)>,
    retired: Producer<Box<Score>>,
    rolled: Producer<Rolled>,
    rolls: Rolls,
    scope: Producer<f32>,
    tape: Producer<[f32; 2]>,
    shared: Arc<Shared>,
    voices: Vec<Voice>,
    effects: Effects,
    player: Player,
    faders: [f32; 6],
    levels: [f32; 6],
    /// Where the hand left each knob.
    knobs: [f32; 6],
    /// Knobs turned by hand this time round, which the clip leaves alone.
    by_hand: [bool; 6],
    pass: u32,
    /// How hard the last kick still pushes, and that without its sudden start.
    kick: f32,
    duck: f32,
    tune: f32,
    click: bool,
    click_phase: f32,
    click_env: f32,
    click_freq: f32,
    peak: f32,
    seed: u32,
}

pub fn channel(sample_rate: f32) -> (Remote, Engine, Feedback) {
    let (queue, commands) = RingBuffer::new(1024);
    let (strikes, strikes_rx) = RingBuffer::new(1024);
    let (retired, retired_rx) = RingBuffer::new(1024);
    let (rolled, rolled_rx) = RingBuffer::new(1024);
    // Five seconds, for a disk that is busy.
    let (tape, tape_rx) = RingBuffer::new(sample_rate as usize * 5);
    let (scope, scope_rx) = RingBuffer::new(8192);
    let shared = Arc::new(Shared::default());
    let engine = Engine {
        rate: sample_rate,
        commands,
        strikes,
        retired,
        rolled,
        rolls: Rolls::new(),
        scope,
        tape,
        shared: Arc::clone(&shared),
        voices: vec![Voice::silent(); VOICES],
        effects: Effects::new(sample_rate),
        player: Player::new(),
        faders: [0.8; 6],
        levels: [0.0; 6],
        knobs: Positions::START.knobs,
        by_hand: [false; 6],
        pass: 0,
        kick: 0.0,
        duck: 0.0,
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
        scope: scope_rx,
        tape: Some(tape_rx),
        rate: sample_rate as u32,
        shared: Arc::clone(&shared),
    };
    let remote = Remote {
        queue,
        retired: retired_rx,
        rolled: rolled_rx,
        shared,
    };
    (remote, engine, feedback)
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
        let (shared, player) = (&self.shared, &self.player);
        shared.beat.store(player.at.to_bits(), Relaxed);
        shared.clock.store(player.clock.to_bits(), Relaxed);
        shared.peak.store(self.peak.to_bits(), Relaxed);
        shared.playing.store(player.playing, Relaxed);
        shared.song_mode.store(player.song_mode, Relaxed);
        shared.clip.store(player.clip as u32, Relaxed);
        shared.section.store(player.section as u32, Relaxed);
        shared.rounds.store(player.rounds as u32, Relaxed);
        shared.pass.store(player.pass, Relaxed);
        let live = self.voices.iter().filter(|v| v.active()).count();
        self.shared.voices.store(live as u32, Relaxed);
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Strike { pad, velocity } => {
                self.strike(pad, velocity, self.player.kit(), None);
                self.player.hit_by_hand(pad);
                self.rolls.strike(pad, velocity);
            }
            Command::Release { pad } => {
                self.release(pad);
                self.rolls.release(pad);
            }
            Command::Pressure { pad, value } => {
                let held = self.voices.iter_mut().filter(|v| v.pad == pad);
                held.for_each(|v| v.pressure = value);
                self.rolls.press(pad, value);
            }
            Command::Fader(i, value) => self.faders[i as usize % 6] = value,
            Command::Knob(i, value) => {
                self.knobs[i as usize % 6] = value;
                self.by_hand[i as usize % 6] = true;
            }
            Command::Snap(step) => self.player.snap = step,
            Command::Bpm(bpm) => {
                self.player.bpm = bpm;
                self.effects.set_delay_seconds(60.0 / bpm * 0.75);
            }
            Command::Click(on) => self.click = on,
            Command::Roll(on) => self.rolls.on = on,
            Command::Score(score) => {
                if let Err(rtrb::PushError::Full(old)) = self.retired.push(self.player.load(score))
                {
                    // Losing a little memory is better than freeing it here.
                    std::mem::forget(old);
                }
            }
            Command::Section(section) => self.player.section = section,
            Command::Select(clip) => self.player.select(clip as usize),
            Command::Launch(clip) => self.player.launch(clip as usize),
            Command::Mutes(mutes) => self.player.mute(mutes),
            Command::Play {
                song,
                section,
                beat,
            } => self.player.play(song, section, beat),
            Command::Recording(on) => self.player.recording = on,
            Command::Stop => {
                self.player.stop();
                self.voices.iter_mut().for_each(Voice::release);
            }
        }
    }

    /// `hold` is how long a loop note lasts, in seconds; a played one lasts until its release.
    fn strike(&mut self, pad: u8, velocity: u8, kit: usize, hold: Option<f32>) {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let own = self.player.score.sounds.get(pad as usize);
        let sound = match own {
            Some(Some((cut, _))) => kit::Sound::Sample(*cut),
            _ => kit::sound(kit, pad as usize),
        };
        if kit::is_kick(pad as usize) {
            self.kick = self.kick.max(velocity as f32 / 127.0);
        }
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
            .for_each(Voice::give_way);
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

    /// Puts every knob where the clip or the hand has it.
    fn turn_knobs(&mut self) {
        if self.player.pass != self.pass {
            self.pass = self.player.pass;
            self.by_hand = [false; 6];
        }
        for i in 0..6 {
            let recorded = self.player.knob(i).filter(|_| !self.by_hand[i]);
            let value = recorded.unwrap_or(self.knobs[i]);
            self.shared.knobs[i].store(value.to_bits(), Relaxed);
            match i {
                5 => self.tune = ((value - 0.5) * 24.0).round(),
                _ => self.effects.set(i, value),
            }
        }
    }

    fn chunk(&mut self, out: &mut [f32], channels: usize) {
        let frames = out.len() / channels;
        let beats = frames as f64 / self.rate as f64 * self.player.bpm as f64 / 60.0;
        let step = self.player.advance(beats);
        self.turn_knobs();
        for span in step.spans.iter().flatten() {
            let part = &self.player.score.parts[span.part];
            let (kit, notes) = (part.kit, part.notes.len());
            for i in 0..notes {
                if let Some(note) = self.player.due(i, span) {
                    let hold = note.length as f32 * 60.0 / self.player.bpm;
                    self.strike(note.pad, note.velocity, kit, Some(hold));
                    let _ = self.strikes.push((note.pad, note.velocity));
                }
            }
        }
        for pad in 0..64 {
            if let Some(rolled) = self.rolls.due(pad, beats, &self.player) {
                let hold = self.player.snap * 0.8 * 60.0 / self.player.bpm as f64;
                let kit = self.player.kit();
                self.strike(rolled.pad, rolled.velocity, kit, Some(hold as f32));
                let _ = self.strikes.push((rolled.pad, rolled.velocity));
                let _ = self.rolled.push(rolled);
                if rolled.place.is_some() {
                    self.player.hit_by_hand(rolled.pad);
                }
            }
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
        // In a millisecond or two, or it clicks.
        self.duck += (self.kick - self.duck) * 0.25;
        self.kick *= 1.0 - frames as f32 / (DUCK_TIME * self.rate);
        self.effects.update();

        let mut mix = [[0.0f32; 2]; CHUNK];
        for voice in self.voices.iter_mut().filter(|v| v.active()) {
            let bank = voice.pad as usize / 16 % 4;
            let level = self.levels[bank] * (1.0 - DUCK[bank] * self.duck);
            let sample = voice.sample();
            let sample = sample.and_then(|id| self.player.score.sample(voice.pad, id));
            voice.render(&mut mix[..frames], level, self.tune, sample);
        }
        let master = self.levels[5];
        let taping = self.shared.taping.load(Relaxed);
        for (frame, dry) in out.chunks_mut(channels).zip(mix) {
            let mut wet = self.effects.process(dry);
            if taping {
                let clean = wet.map(|s| effects::soft_clip(s * master));
                if self.tape.push(clean).is_err() {
                    self.shared.tape_lost.fetch_add(1, Relaxed);
                }
            }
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

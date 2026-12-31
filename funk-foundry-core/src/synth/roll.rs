//! Rolls: while they are on, a pad that is held strikes again on every step of the grid.

use super::player::Player;
use crate::song::swung;

/// The softest strike of a roll, and how much pressing hard adds.
const SOFTEST: f32 = 30.0;
const PRESSED: f32 = 97.0;

/// A strike that a roll made, for whoever records it.
#[derive(Clone, Copy, Debug)]
pub struct Rolled {
    pub pad: u8,
    pub velocity: u8,
    /// Where in the music, if it is playing: the clip, the beat without swing, its pass and the
    /// clock.
    pub place: Option<(usize, f64, u32, f64)>,
}

#[derive(Clone, Copy)]
struct Held {
    velocity: u8,
    pressure: f32,
    /// Beats since it was struck by hand.
    since: f64,
}

pub struct Rolls {
    pub on: bool,
    held: [Option<Held>; 64],
}

impl Rolls {
    pub(super) fn new() -> Self {
        Self {
            on: false,
            held: [None; 64],
        }
    }

    pub fn strike(&mut self, pad: u8, velocity: u8) {
        self.held[pad as usize % 64] = Some(Held {
            velocity,
            pressure: 0.0,
            since: 0.0,
        });
    }

    pub fn press(&mut self, pad: u8, value: f32) {
        if let Some(held) = &mut self.held[pad as usize % 64] {
            held.pressure = value;
        }
    }

    pub fn release(&mut self, pad: u8) {
        self.held[pad as usize % 64] = None;
    }

    /// Moves a pad on by `beats` and says whether it strikes again meanwhile. While music plays,
    /// that is on its grid; otherwise the hit by hand was the first step.
    pub fn due(&mut self, pad: usize, beats: f64, player: &Player) -> Option<Rolled> {
        let held = self.held[pad].as_mut()?;
        let (was, now) = (held.since, held.since + beats);
        held.since = now;
        if !self.on {
            return None;
        }
        let step = player.snap;
        let velocity = if held.pressure > 0.0 {
            (SOFTEST + PRESSED * held.pressure) as u8
        } else {
            held.velocity
        };
        let rolled = |place| Rolled {
            pad: pad as u8,
            velocity: velocity.clamp(1, 127),
            place,
        };
        if !player.playing {
            return ((now / step).floor() > (was / step).floor()).then(|| rolled(None));
        }
        // The player has moved on already.
        let (from, to) = (player.at - beats, player.at);
        let near = (to / step).floor();
        let on = [near - 1.0, near]
            .map(|i| i * step)
            .into_iter()
            .find(|beat| {
                let sounds = swung(*beat, player.score.swing);
                (from..to).contains(&sounds)
            })?;
        // The hit by hand stands for the step nearest to it.
        if on < 0.0 || now <= step / 2.0 {
            return None;
        }
        Some(rolled(Some((player.clip, on, player.pass, player.clock))))
    }
}

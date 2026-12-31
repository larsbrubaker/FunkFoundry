//! The panel for a pad's own sound: loading one, trimming it, and going back to the kit's.

use super::header::labelled;
use super::panel::{pad_color, pad_name, SOUND};
use super::pen::{Align, Area, Pen, ACCENT, DIM, GREEN, INK};
use super::{Popup, Target, View};
use crate::hub::State;
use crate::sample::{PadSound, Sample, LEVELS, SHORTEST};
use agg_gui::Color;

const PANEL: Area = Area::new(848.0, 126.0, 568.0, 298.0);
pub const WAVE: Area = Area::new(862.0, 166.0, 540.0, 132.0);
pub const LOAD: Area = Area::new(862.0, 312.0, 170.0, 34.0);
pub const HEAR: Area = Area::new(1040.0, 312.0, 90.0, 34.0);
pub const KIT: Area = Area::new(1138.0, 312.0, 264.0, 34.0);
pub const LEVEL: Area = Area::new(862.0, 354.0, 170.0, 34.0);
pub const HELD: Area = Area::new(1040.0, 354.0, 362.0, 34.0);
const COLUMNS: usize = 270;

/// The loudest up and down in each column of the picture, kept because finding them takes a while.
#[derive(Default)]
pub struct Outline {
    id: u32,
    columns: Vec<(f32, f32)>,
}

impl Outline {
    fn of(&mut self, sample: &Sample) -> &[(f32, f32)] {
        if self.id != sample.id {
            self.id = sample.id;
            let count = sample.frames.len();
            self.columns = (0..COLUMNS)
                .map(|i| {
                    let from = i * count / COLUMNS;
                    let to = ((i + 1) * count / COLUMNS).max(from + 1).min(count);
                    let sound = sample.frames.get(from..to).unwrap_or_default();
                    let sound = sound.iter().map(|f| (f[0] + f[1]) * 0.5);
                    sound.fold((0.0f32, 0.0f32), |(up, down), s| (up.max(s), down.min(s)))
                })
                .collect();
        }
        &self.columns
    }
}

/// Where in the picture a time is.
fn x_of(seconds: f32, sample: &Sample) -> f64 {
    WAVE.x + (seconds / sample.seconds().max(SHORTEST)) as f64 * WAVE.w
}

/// The open panel takes every press but those on pads, which choose the one to work on.
pub fn target(at: (f64, f64)) -> Target {
    let targets = [
        (WAVE, Target::Trim),
        (LOAD, Target::LoadSound),
        (HEAR, Target::HearSound),
        (KIT, Target::KitSound),
        (LEVEL, Target::SoundLevel),
        (HELD, Target::SoundHeld),
        (PANEL, Target::Nothing),
    ];
    let hit = targets.into_iter().find(|(area, _)| area.contains(at));
    hit.map_or(Target::ClosePopup, |(_, target)| target)
}

/// Whether a press at `x` takes hold of the end of the sound rather than its start.
pub fn nearer_end(sound: &PadSound, x: f64) -> bool {
    let Some(sample) = &sound.sample else {
        return false;
    };
    let far = |seconds| (x_of(seconds, sample) - x).abs();
    far(sound.end) < far(sound.start)
}

/// Moves the start or the end of a pad's sound to `x`.
pub fn trim(state: &mut State, pad: usize, end: bool, x: f64) {
    state.change_sound(pad, |sound| {
        let Some(sample) = &sound.sample else {
            return;
        };
        let share = ((x - WAVE.x) / WAVE.w).clamp(0.0, 1.0) as f32;
        let at = share * sample.seconds();
        if end {
            sound.end = at.max(sound.start + SHORTEST);
        } else {
            sound.start = at.min(sound.end - SHORTEST);
        }
    });
}

/// The level after dragging `up` from where it was `from`; a hundred points double it.
pub fn level(from: f32, up: f32) -> f32 {
    (from.max(0.05) * 2f32.powf(up / 100.0)).clamp(0.05, LEVELS.1)
}

pub fn draw(pen: &mut Pen, view: &View, outline: &mut Outline, hover: Option<Target>) {
    if view.popup != Some(Popup::Sound) {
        return;
    }
    let pad = view.sound_pad;
    let color = pad_color(pad);
    pen.outline(SOUND, 6.0, 2.0, ACCENT);
    pen.popup(PANEL);
    let place = format!("PAD {}{}", ["A", "B", "C", "D"][pad / 16], pad % 16 + 1);
    pen.text(&place, WAVE.x, 151.0, 10.0, DIM, Align::Left);
    let name = pad_name(&view.project, pad);
    pen.text(&name, WAVE.x + 54.0, 153.0, 15.0, INK, Align::Left);
    let right = WAVE.x + WAVE.w;
    let help = "Hit any pad to work on that one";
    pen.text(help, right, 151.0, 10.0, DIM, Align::Right);

    pen.fill(WAVE, 6.0, Color::from_rgb8(15, 17, 26));
    let own = view.project.sound(pad);
    let sample = own.and_then(|s| s.sample.as_deref());
    let (x, y) = WAVE.center();
    if let (Some(sound), Some(sample)) = (own, sample) {
        let (from, to) = (x_of(sound.start, sample), x_of(sound.end, sample));
        let kept = Area::new(from, WAVE.y, to - from, WAVE.h);
        pen.fill(kept, 2.0, color.with_alpha(0.1));
        let width = WAVE.w / COLUMNS as f64;
        let tall = WAVE.h * 0.46 / sample.peak().max(0.01) as f64;
        for (i, (up, down)) in outline.of(sample).iter().enumerate() {
            let left = WAVE.x + i as f64 * width;
            let inside = left + width > from && left < to;
            let ink = if inside { color } else { DIM.with_alpha(0.3) };
            let (top, bottom) = (y - *up as f64 * tall, y - *down as f64 * tall);
            let bar = Area::new(left, top, width - 0.5, (bottom - top).max(1.0));
            pen.fill(bar, 0.5, ink);
        }
        for (x, side) in [(from, 1.0), (to, -1.0)] {
            pen.fill(Area::new(x - 1.0, WAVE.y, 2.0, WAVE.h), 0.0, INK);
            // A flag on the inside, to take hold of.
            let flag = Area::new(x + side * 5.0 - 5.0, WAVE.y, 10.0, 16.0);
            pen.fill(flag, 2.0, INK);
        }
        let length = format!(
            "{:.2} of {:.2} s",
            sound.end - sound.start,
            sample.seconds()
        );
        pen.text(&length, x, WAVE.y + WAVE.h - 6.0, 10.0, DIM, Align::Center);
    } else {
        let line = match own {
            Some(sound) => format!("{} is not there any more", sound.file),
            None => "This pad plays the kit's sound".into(),
        };
        pen.text(&line, x, y - 4.0, 14.0, INK, Align::Center);
        let line = "Load a WAV or MP3, or drop one on any pad";
        pen.text(line, x, y + 18.0, 11.5, DIM, Align::Center);
    }

    let mut button = |area, name: &str, on, target| {
        labelled(pen, area, name, on, hover == Some(target), GREEN);
    };
    button(LOAD, "LOAD A SOUND…", false, Target::LoadSound);
    button(HEAR, "HEAR IT", false, Target::HearSound);
    if let Some(sound) = own {
        button(KIT, "BACK TO THE KIT'S SOUND", false, Target::KitSound);
        let level = format!("LEVEL {:.0}%", sound.level * 100.0);
        button(LEVEL, &level, false, Target::SoundLevel);
        let held = if sound.held {
            "STOPS WHEN THE PAD IS LET GO"
        } else {
            "PLAYS TO ITS END"
        };
        button(HELD, held, sound.held, Target::SoundHeld);
        let help = "Drag the two flags to trim, and LEVEL up or down. The file itself stays whole.";
        pen.text(help, WAVE.x, 410.0, 10.0, DIM, Align::Left);
    }
}

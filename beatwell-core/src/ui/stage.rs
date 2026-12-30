//! The right half: the visualizer, the kit and tempo, the loop, and the MIDI monitor.

use super::motion::{Motion, BANDS};
use super::panel::pad_color;
use super::pen::{Align, Area, Pen, ACCENT, DIM, FAINT, GREEN, INK, RED};
use super::{LoopNote, Target, View};
use crate::synth::kit::KITS;
use crate::synth::looper::LENGTH;
use agg_gui::Color;

const LEFT: f64 = 848.0;
const STAGE: Area = Area::new(LEFT, 92.0, 568.0, 398.0);
const LOOP: Area = Area::new(LEFT, 556.0, 568.0, 190.0);
const MONITOR: Area = Area::new(LEFT, 758.0, 568.0, 118.0);
/// Where the notes of the loop are drawn.
const ROLL: Area = Area::new(LEFT + 62.0, 590.0, 492.0, 144.0);

pub const TEMPO: Area = Area::new(1176.0, 502.0, 92.0, 42.0);
pub const QUANTIZE: Area = Area::new(1276.0, 502.0, 66.0, 42.0);
pub const CLICK: Area = Area::new(1350.0, 502.0, 66.0, 42.0);
pub const UNDO: Area = Area::new(1290.0, 562.0, 58.0, 22.0);
pub const CLEAR: Area = Area::new(1354.0, 562.0, 54.0, 22.0);

pub fn kit(i: usize) -> Area {
    Area::new(LEFT + i as f64 * 107.0, 502.0, 101.0, 42.0)
}

pub fn draw(
    pen: &mut Pen,
    view: &View,
    motion: &Motion,
    notes: &[LoopNote],
    hover: Option<Target>,
) {
    draw_header(pen, view);
    draw_visualizer(pen, view, motion);
    for (i, name) in KITS.iter().enumerate() {
        toggle(
            pen,
            kit(i),
            name,
            view.kit == i,
            hover == Some(Target::Kit(i)),
            ACCENT,
        );
    }
    pen.button(TEMPO, false, hover == Some(Target::Tempo), ACCENT);
    let (x, _) = TEMPO.center();
    pen.mono(
        &format!("{:.0}", view.bpm),
        x,
        TEMPO.y + 23.0,
        18.0,
        INK,
        Align::Center,
    );
    pen.text("BPM  drag", x, TEMPO.y + 36.0, 9.0, DIM, Align::Center);
    toggle(
        pen,
        QUANTIZE,
        "SNAP 1/16",
        view.quantize,
        hover == Some(Target::Quantize),
        GREEN,
    );
    toggle(
        pen,
        CLICK,
        "CLICK",
        view.click,
        hover == Some(Target::Click),
        GREEN,
    );
    draw_loop(pen, view, notes, hover);
    draw_monitor(pen, view);
}

fn toggle(pen: &mut Pen, area: Area, name: &str, on: bool, hover: bool, lit: Color) {
    pen.button(area, on, hover, lit);
    let ink = if on {
        Color::from_rgb8(12, 14, 22)
    } else {
        INK
    };
    let size = if name.len() * 9 > area.w as usize {
        10.5
    } else {
        13.0
    };
    pen.text(
        name,
        area.center().0,
        area.center().1 + size * 0.36,
        size,
        ink,
        Align::Center,
    );
}

fn draw_header(pen: &mut Pen, view: &View) {
    pen.text("BEATWELL", LEFT, 64.0, 34.0, INK, Align::Left);
    let mut row = |y: f64, ok: bool, text: &str| {
        let color = if ok { GREEN } else { RED };
        pen.disc((1410.0, y - 4.5), 4.5, color);
        pen.disc((1410.0, y - 4.5), 8.0, color.with_alpha(0.25));
        pen.text(
            text,
            1396.0,
            y,
            12.5,
            if ok { INK } else { DIM },
            Align::Right,
        );
    };
    match &view.device {
        Some(name) => row(46.0, true, name),
        None => row(46.0, false, "MPD26 not found: plug it in"),
    }
    match &view.audio {
        Ok(name) => row(68.0, true, name),
        Err(problem) => row(68.0, false, &format!("No sound: {problem}")),
    }
}

fn draw_visualizer(pen: &mut Pen, view: &View, motion: &Motion) {
    pen.card(STAGE);
    let center = STAGE.center();
    let thump = motion.thump as f64;
    // The colour of what was played last leads the picture.
    let lead = view.last_pad.map_or(ACCENT, pad_color);
    pen.glow(center, 190.0, lead.with_alpha(0.10 + motion.thump * 0.4));

    let radius = 82.0 + thump * 16.0;
    let turn = view.time * 0.12;
    for i in 0..BANDS {
        let level = motion.bands[i] as f64;
        let share = i as f64 / BANDS as f64;
        let color = lead
            .lerp(Color::from_rgb8(150, 90, 255), share as f32)
            .with_alpha(0.35 + 0.65 * level as f32);
        // Both halves show the same spectrum, lows meeting at the top.
        for side in [-1.0, 1.0] {
            let angle = -std::f64::consts::FRAC_PI_2
                + side * (share + 0.5 / BANDS as f64) * std::f64::consts::PI
                + turn.sin() * 0.25;
            let (sin, cos) = angle.sin_cos();
            let (from, to) = (radius + 12.0, radius + 15.0 + level * 82.0);
            pen.lines(
                &[
                    (center.0 + cos * from, center.1 + sin * from),
                    (center.0 + cos * to, center.1 + sin * to),
                ],
                false,
                3.2,
                color,
            );
        }
    }

    let points = 180;
    let wave: Vec<(f64, f64)> = (0..points)
        .map(|i| {
            let at = i as f64 / points as f64;
            let sample = |t: f64| motion.wave[(t * 1023.0) as usize + 1024] as f64;
            // The last tenth blends into the start, so the ring closes without a step.
            let join = ((at - 0.9) * 10.0).max(0.0);
            let height = sample(at) * (1.0 - join) + sample(0.0) * join;
            let (sin, cos) = (at * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2).sin_cos();
            let r = radius - 6.0 + height * 46.0;
            (center.0 + cos * r, center.1 + sin * r)
        })
        .collect();
    pen.lines(&wave, true, 6.0, lead.with_alpha(0.18));
    pen.lines(&wave, true, 2.0, lead.lerp(Color::white(), 0.55));

    if view.playing || view.recording {
        let beat = view.beat as usize;
        let color = if view.recording { RED } else { INK };
        let label = if view.playing {
            format!("{}.{}", beat / 4 + 1, beat % 4 + 1)
        } else {
            "HIT TO START".into()
        };
        let size = if view.playing { 40.0 } else { 15.0 };
        pen.mono(
            &label,
            center.0,
            center.1 + size * 0.36,
            size,
            color,
            Align::Center,
        );
        let share = view.beat as f64 / LENGTH;
        let arc: Vec<(f64, f64)> = (0..=48)
            .map(|i| {
                let (sin, cos) = (i as f64 / 48.0 * share * std::f64::consts::TAU
                    - std::f64::consts::FRAC_PI_2)
                    .sin_cos();
                (center.0 + cos * 56.0, center.1 + sin * 56.0)
            })
            .collect();
        pen.ring(center, 56.0, 3.0, Color::from_rgba8(255, 255, 255, 20));
        pen.lines(&arc, false, 3.0, color);
    }

    let meter = Area::new(
        STAGE.x + 16.0,
        STAGE.y + STAGE.h - 18.0,
        STAGE.w - 32.0,
        4.0,
    );
    pen.fill(meter, 2.0, Color::from_rgba8(255, 255, 255, 16));
    let loud = view.peak.min(1.0) as f64;
    if loud > 0.004 {
        let color = GREEN.lerp(RED, ((view.peak - 0.7) * 3.3).clamp(0.0, 1.0));
        pen.fill(
            Area {
                w: (meter.w * loud).max(4.0),
                ..meter
            },
            2.0,
            color,
        );
    }
    if let Some(hint) = &view.hint {
        pen.text(
            hint,
            center.0,
            STAGE.y + 26.0,
            13.0,
            Color::from_rgb8(250, 224, 84),
            Align::Center,
        );
    }
}

fn draw_loop(pen: &mut Pen, view: &View, notes: &[LoopNote], hover: Option<Target>) {
    pen.card(LOOP);
    pen.text("LOOP", LOOP.x + 14.0, 578.0, 12.0, INK, Align::Left);
    let hint = if notes.is_empty() {
        "press REC, then play"
    } else {
        "two bars"
    };
    pen.text(hint, ROLL.x, 578.0, 11.0, DIM, Align::Left);
    for (area, name, target) in [
        (UNDO, "UNDO", Target::Undo),
        (CLEAR, "CLEAR", Target::Clear),
    ] {
        pen.button(area, false, hover == Some(target), ACCENT);
        pen.text(
            name,
            area.center().0,
            area.y + 15.0,
            10.0,
            INK,
            Align::Center,
        );
    }
    let lane = ROLL.h / 4.0;
    for i in 0..4 {
        let area = Area::new(ROLL.x, ROLL.y + lane * i as f64 + 1.5, ROLL.w, lane - 3.0);
        pen.fill(area, 4.0, Color::from_rgba8(255, 255, 255, 9));
        let name = ["DRUMS", "PERC", "BASS", "KEYS"][i];
        pen.text(
            name,
            LOOP.x + 14.0,
            area.center().1 + 4.0,
            10.0,
            DIM,
            Align::Left,
        );
    }
    for beat in 0..=LENGTH as usize {
        let x = ROLL.x + ROLL.w * beat as f64 / LENGTH;
        let alpha = if beat % 4 == 0 { 56 } else { 20 };
        pen.fill(
            Area::new(x - 0.5, ROLL.y, 1.0, ROLL.h),
            0.0,
            Color::from_rgba8(255, 255, 255, alpha),
        );
    }
    for note in notes {
        let x = ROLL.x + ROLL.w * note.beat as f64 / LENGTH;
        // Within its lane a note sits as high as its pad.
        let height = 1.0 - (note.pad % 16) as f64 / 15.0;
        let y = ROLL.y + lane * (note.pad / 16) as f64 + 4.0 + height * (lane - 14.0);
        let since = (view.beat - note.beat).rem_euclid(LENGTH as f32);
        let fresh = if view.playing {
            (1.0 - since * 1.6).max(0.0)
        } else {
            0.0
        };
        let color = pad_color(note.pad);
        if fresh > 0.0 {
            pen.fill(
                Area::new(x - 3.0, y - 3.0, 17.0, 12.0),
                5.0,
                color.with_alpha(fresh * 0.4),
            );
        }
        let strength = 0.45 + 0.55 * note.velocity as f32 / 127.0;
        pen.fill(
            Area::new(x, y, 11.0, 6.0),
            2.5,
            color.lerp(Color::white(), fresh * 0.7).with_alpha(strength),
        );
    }
    if view.playing {
        let x = ROLL.x + ROLL.w * view.beat as f64 / LENGTH;
        let color = if view.recording { RED } else { INK };
        pen.fill(
            Area::new(x - 4.0, ROLL.y - 2.0, 8.0, ROLL.h + 4.0),
            4.0,
            color.with_alpha(0.15),
        );
        pen.fill(
            Area::new(x - 1.0, ROLL.y - 2.0, 2.0, ROLL.h + 4.0),
            1.0,
            color,
        );
    }
}

fn draw_monitor(pen: &mut Pen, view: &View) {
    pen.card(MONITOR);
    pen.text(
        "FROM THE MPD26",
        MONITOR.x + 14.0,
        MONITOR.y + 20.0,
        11.0,
        INK,
        Align::Left,
    );
    let count = format!("{} messages   {} voices", view.messages, view.voices);
    pen.mono(
        &count,
        MONITOR.x + MONITOR.w - 14.0,
        MONITOR.y + 20.0,
        10.5,
        DIM,
        Align::Right,
    );
    if view.log.is_empty() {
        pen.text(
            "Nothing yet",
            MONITOR.x + 14.0,
            MONITOR.y + 44.0,
            12.0,
            FAINT,
            Align::Left,
        );
    }
    for (i, line) in view.log.iter().enumerate() {
        let shade = (1.0 - i as f32 * 0.17).max(0.2);
        let y = MONITOR.y + 40.0 + i as f64 * 17.0;
        pen.mono(
            line,
            MONITOR.x + 14.0,
            y,
            12.0,
            Color::from_rgb8(150, 236, 255).with_alpha(shade),
            Align::Left,
        );
    }
}

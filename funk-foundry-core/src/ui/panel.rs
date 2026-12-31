//! The picture of the MPD26, laid out as Akai's manual draws it: faders over the pads, and the
//! display, bank buttons, knobs and transport down the right. Pad 1 is at the bottom left, and the
//! knobs count up from the bottom.

use super::header::{fitted, labelled};
use super::motion::Motion;
use super::pen::{Align, Area, Pen, ACCENT, DIM, FAINT, GREEN, INK, RED};
use super::{Popup, Target, View};
use crate::layout::Control;
use crate::song::{Project, CLIPS, KNOBS};
use crate::synth::kit::{self, Family};
use agg_gui::Color;

pub const BODY: Area = Area::new(24.0, 24.0, 800.0, 852.0);
const LCD: Area = Area::new(588.0, 52.0, 212.0, 132.0);
const PAD: f64 = 118.0;
const PAD_STEP: f64 = 130.0;

pub const FADER_NAMES: [&str; 6] = ["DRUMS", "PERC", "BASS", "KEYS", "LENGTH", "MASTER"];

/// Pad 0-15 of the shown bank.
pub fn pad(i: usize) -> Area {
    let (column, row) = ((i % 4) as f64, (3 - i / 4) as f64);
    Area::new(50.0 + column * PAD_STEP, 304.0 + row * PAD_STEP, PAD, PAD)
}

pub fn fader(i: usize) -> Area {
    Area::new(50.0 + i as f64 * 85.6, 52.0, 78.0, 226.0)
}

/// The top and bottom of a fader cap's travel.
pub const TRAVEL: (f64, f64) = (82.0, 222.0);

pub fn knob(i: usize) -> Area {
    let (column, row) = ((i % 2) as f64, (2 - i / 2) as f64);
    Area::new(596.0 + column * 104.0, 262.0 + row * 122.0, 92.0, 112.0)
}

pub fn bank(i: usize) -> Area {
    Area::new(588.0 + i as f64 * 54.0, 214.0, 50.0, 28.0)
}

pub fn transport(i: usize) -> Area {
    Area::new(588.0 + i as f64 * 43.2, 660.0, 39.0, 40.0)
}

pub const LEARN: Area = Area::new(588.0, 728.0, 212.0, 40.0);
pub const SKIP: Area = Area::new(588.0, 776.0, 212.0, 32.0);
pub const LAUNCH: Area = Area::new(588.0, 776.0, 103.0, 32.0);
pub const SOUND: Area = Area::new(697.0, 776.0, 103.0, 32.0);

pub fn color(family: Family, pad: usize) -> Color {
    match family {
        Family::Kick => Color::from_rgb8(255, 77, 109),
        Family::Snare => Color::from_rgb8(255, 152, 56),
        Family::Hat => Color::from_rgb8(250, 224, 84),
        Family::Cymbal => Color::from_rgb8(188, 240, 100),
        Family::Tom => Color::from_rgb8(76, 201, 240),
        Family::Percussion => Color::from_rgb8(46, 230, 166),
        // The tonal banks change colour as they climb.
        Family::Bass => Color::from_rgb8(92, 92, 255)
            .lerp(Color::from_rgb8(212, 92, 255), (pad % 16) as f32 / 15.0),
        Family::Keys => Color::from_rgb8(255, 105, 180)
            .lerp(Color::from_rgb8(90, 220, 255), (pad % 16) as f32 / 15.0),
    }
}

/// What a pad plays: the name of its own sound, or the kit's.
pub fn pad_name(project: &Project, pad: usize) -> String {
    match project.sound(pad) {
        Some(sound) if sound.sample.is_some() => sound.name().to_uppercase(),
        _ => kit::label(pad).0,
    }
}

pub fn pad_color(pad: usize) -> Color {
    color(kit::label(pad).1, pad)
}

pub fn draw(pen: &mut Pen, view: &View, motion: &Motion, hover: Option<Target>) {
    pen.fill(BODY.grow(5.0), 32.0, Color::from_rgba8(0, 0, 0, 90));
    pen.shade(
        BODY,
        28.0,
        Color::from_rgb8(47, 50, 64),
        Color::from_rgb8(29, 31, 42),
    );
    pen.outline(BODY, 28.0, 1.5, Color::from_rgba8(255, 255, 255, 34));
    // The rubber bed the pads sit in.
    let bed = Area::new(36.0, 290.0, 536.0, 536.0);
    pen.fill(bed, 14.0, Color::from_rgb8(15, 16, 23));
    pen.outline(bed, 14.0, 1.0, Color::from_rgba8(255, 255, 255, 16));

    (0..6).for_each(|i| draw_fader(pen, view, i));
    (0..16).for_each(|i| draw_pad(pen, view, motion, i, hover));
    draw_lcd(pen, view);
    for i in 0..4 {
        let area = bank(i);
        let lit = pad_color(i * 16 + if i == 1 { 0 } else { 5 });
        let on = view.bank == i;
        pen.button(area, on, hover == Some(Target::Bank(i)), lit);
        // A bank the loop is playing out of sight still shows that it is alive.
        let alive = motion.glow[i * 16..i * 16 + 16]
            .iter()
            .fold(0.0f32, |a, b| a.max(*b));
        if !on && alive > 0.05 {
            pen.outline(area, 6.0, 2.0, lit.with_alpha(alive));
        }
        let (x, y) = area.center();
        let ink = if on {
            Color::from_rgb8(12, 14, 22)
        } else {
            INK
        };
        pen.text(
            ["A", "B", "C", "D"][i],
            x,
            y + 5.0,
            14.0,
            ink,
            Align::Center,
        );
        let name = ["DRUMS", "PERC", "BASS", "KEYS"][i];
        pen.text(name, x, area.y - 5.0, 9.0, DIM, Align::Center);
    }
    (0..6).for_each(|i| draw_knob(pen, view, i, hover));
    for i in 0..5 {
        let area = transport(i);
        let on = match i {
            1 => view.click,
            3 => view.playing,
            4 => view.recording,
            _ => view.fresh(Control::Transport(i)) > 0.6,
        };
        let lit = [ACCENT, ACCENT, INK, GREEN, RED][i];
        pen.button(
            area,
            on,
            hover == Some(Target::Control(Control::Transport(i))),
            lit,
        );
        let glyph = ['\u{F04A}', '\u{F04E}', '\u{F04D}', '\u{F04B}', '\u{F111}'][i];
        let ink = if on {
            Color::from_rgb8(12, 14, 22)
        } else {
            [INK, INK, INK, GREEN, RED][i]
        };
        pen.icon(glyph, area.center(), 14.0, ink);
        let name = ["UNDO", "CLICK", "STOP", "PLAY", "REC"][i];
        pen.text(name, area.center().0, area.y - 6.0, 9.0, DIM, Align::Center);
        target_mark(pen, view, Control::Transport(i), area);
    }

    let learning = view.learn.is_some();
    pen.button(LEARN, learning, hover == Some(Target::Learn), ACCENT);
    let ink = if learning {
        Color::from_rgb8(12, 14, 22)
    } else {
        INK
    };
    let name = if learning {
        "FINISH LEARNING"
    } else {
        "LEARN MY MPD26"
    };
    pen.text(
        name,
        LEARN.center().0,
        LEARN.y + 25.0,
        13.0,
        ink,
        Align::Center,
    );
    if learning {
        pen.button(SKIP, false, hover == Some(Target::Skip), ACCENT);
        pen.text(
            "SKIP THIS ONE",
            SKIP.center().0,
            SKIP.y + 21.0,
            11.0,
            DIM,
            Align::Center,
        );
    }
    if !learning {
        let hover_all = hover;
        let hover = hover == Some(Target::Launching);
        labelled(pen, LAUNCH, "PADS LAUNCH", view.launching, hover, GREEN);
        let on = view.popup == Some(Popup::Sound);
        let hover = hover_all == Some(Target::PadSound);
        labelled(pen, SOUND, "PAD SOUND", on, hover, ACCENT);
    }
    pen.text("MPD26", 800.0, 852.0, 22.0, FAINT, Align::Right);
    pen.text(
        "Z X C V  A S D F  Q W E R  1 2 3 4  also play the pads",
        50.0,
        852.0,
        11.0,
        FAINT,
        Align::Left,
    );
}

/// The pulsing frame around the control the learn walk waits for.
fn target_mark(pen: &mut Pen, view: &View, control: Control, area: Area) {
    if view
        .learn
        .as_ref()
        .is_some_and(|(target, _)| *target == control)
    {
        let pulse = (view.time * 5.0).sin() as f32 * 0.5 + 0.5;
        pen.outline(
            area.grow(4.0),
            12.0,
            3.0,
            ACCENT.with_alpha(0.35 + 0.65 * pulse),
        );
    }
}

fn draw_pad(pen: &mut Pen, view: &View, motion: &Motion, i: usize, hover: Option<Target>) {
    let index = view.bank * 16 + i;
    let state = view.pads[index];
    let family = kit::label(index).1;
    let mut name = pad_name(&view.project, index);
    let own = view
        .project
        .sound(index)
        .is_some_and(|s| s.sample.is_some());
    let mut color = color(family, index);
    let mut glow = motion.glow[index].max(if state.down { 0.25 } else { 0.0 });
    if view.launching {
        (name, color) = match i {
            0..CLIPS => (view.project.clips[i].name.clone(), ACCENT),
            8..12 => (
                ["DRUMS", "PERC", "BASS", "KEYS"][i - 8].into(),
                pad_color((i - 8) * 16 + 5),
            ),
            _ => (String::new(), FAINT),
        };
        let blink = 0.3 + 0.3 * (view.time * 8.0).sin() as f32;
        glow = glow.max(match i {
            0..CLIPS if view.playing && view.playing_clip == i => 0.6,
            // Waiting for the bar to end.
            0..CLIPS if view.playing && view.clip == i => blink,
            8..12 if !view.mutes[i - 8] => 0.4,
            _ => 0.0,
        });
    }
    let pressure = state.pressure as f32 / 127.0;
    // A held pad sinks into its bed.
    let mut area = pad(i).grow(if state.down { -2.0 } else { 0.0 });
    area.y += if state.down { 1.5 } else { 0.0 };

    if glow > 0.02 {
        pen.fill(area.grow(9.0), 19.0, color.with_alpha(glow * 0.13));
        pen.fill(area.grow(4.0), 14.0, color.with_alpha(glow * 0.28));
    }
    let rubber = Color::from_rgb8(54, 57, 71);
    let lift = if hover == Some(Target::Control(Control::Pad(index))) {
        0.08
    } else {
        0.0
    };
    let top = rubber.lerp(color, 0.10 + lift + glow * 0.8);
    let bottom = Color::from_rgb8(33, 35, 46).lerp(color, 0.05 + lift + glow * 0.6);
    pen.shade(area, 11.0, top, bottom);
    if glow > 0.02 {
        let white = Color::white().with_alpha(glow * glow * 0.5);
        pen.glow(area.center(), PAD * 0.48, white);
    }
    pen.outline(
        area.grow(-1.0),
        10.0,
        1.5,
        color.with_alpha(0.28 + glow * 0.7),
    );
    if pressure > 0.01 {
        // Aftertouch: a frame that thickens towards the centre as the pad is pressed.
        let thick = 2.0 + pressure as f64 * 16.0;
        let frame = area.grow(-4.0 - thick / 2.0);
        pen.outline(
            frame,
            8.0,
            thick,
            color.lerp(Color::white(), 0.4).with_alpha(0.55),
        );
    }

    let ink = INK.lerp(Color::from_rgb8(14, 15, 22), (glow * glow * 1.3).min(1.0));
    pen.text(
        &format!("{}", i + 1),
        area.x + 11.0,
        area.y + 22.0,
        13.0,
        ink.with_alpha(0.6),
        Align::Left,
    );
    let middle = area.center().0;
    let size = if view.launching || own {
        // Names the user gave may be long.
        (150.0 / name.chars().count().max(1) as f64).clamp(9.5, 14.0)
    } else if index >= 32 {
        19.0
    } else {
        14.0
    };
    let name = if own {
        fitted(&name, area.w - 12.0, size, false)
    } else {
        name
    };
    pen.text(
        &name,
        middle,
        area.center().1 + 6.0,
        size,
        ink,
        Align::Center,
    );
    let bar = Area::new(area.x + 12.0, area.y + area.h - 14.0, area.w - 24.0, 4.0);
    pen.fill(bar, 2.0, Color::from_rgba8(0, 0, 0, 90));
    if state.velocity > 0 {
        let width = (bar.w * state.velocity as f64 / 127.0).max(4.0);
        pen.fill(
            Area { w: width, ..bar },
            2.0,
            color.with_alpha(0.55 + glow * 0.45),
        );
        let text = state.velocity.to_string();
        pen.mono(
            &text,
            area.x + area.w - 11.0,
            area.y + 21.0,
            11.0,
            ink.with_alpha(0.6),
            Align::Right,
        );
    }
    target_mark(pen, view, Control::Pad(index), area);
}

fn draw_fader(pen: &mut Pen, view: &View, i: usize) {
    let area = fader(i);
    let value = view.faders[i] as f64;
    let fresh = view.fresh(Control::Fader(i));
    let tint = if i < 4 {
        pad_color(i * 16 + if i == 1 { 0 } else { 5 })
    } else {
        ACCENT
    };
    pen.fill(area, 9.0, Color::from_rgb8(23, 25, 35));
    pen.outline(area, 9.0, 1.0, Color::from_rgba8(255, 255, 255, 16));
    let x = area.center().0;
    let (top, bottom) = TRAVEL;
    for tick in 0..=10 {
        let y = top + (bottom - top) * tick as f64 / 10.0;
        let half = if tick % 5 == 0 { 24.0 } else { 17.0 };
        pen.fill(
            Area::new(x - half, y - 0.5, half * 2.0, 1.0),
            0.0,
            Color::from_rgba8(255, 255, 255, 26),
        );
    }
    let y = bottom - (bottom - top) * value;
    pen.fill(
        Area::new(x - 4.0, top - 8.0, 8.0, bottom - top + 16.0),
        4.0,
        Color::from_rgb8(8, 9, 14),
    );
    pen.fill(
        Area::new(x - 2.0, y, 4.0, bottom + 6.0 - y),
        2.0,
        tint.with_alpha(0.5 + fresh * 0.5),
    );
    let unsure = view.unsure_faders[i];
    let cap = Area::new(x - 23.0, y - 13.0, 46.0, 26.0);
    if fresh > 0.0 {
        pen.fill(cap.grow(5.0), 10.0, tint.with_alpha(fresh * 0.3));
    }
    let metal = |c: Color| if unsure { c.with_alpha(0.3) } else { c };
    pen.shade(
        cap,
        5.0,
        metal(Color::from_rgb8(112, 117, 138)),
        metal(Color::from_rgb8(58, 61, 77)),
    );
    if unsure {
        pen.outline(cap, 5.0, 1.0, DIM.with_alpha(0.7));
    }
    pen.fill(Area::new(cap.x + 3.0, y - 1.5, cap.w - 6.0, 3.0), 1.5, tint);
    pen.mono(
        &if unsure {
            "move me".into()
        } else {
            format!("{:.0}", value * 127.0)
        },
        x,
        area.y + 17.0,
        11.0,
        DIM.lerp(INK, fresh),
        Align::Center,
    );
    pen.text(
        FADER_NAMES[i],
        x,
        area.y + area.h - 22.0 + 6.0,
        10.0,
        INK,
        Align::Center,
    );
    pen.text(
        &format!("F{}", i + 1),
        x,
        area.y + area.h - 5.0,
        8.5,
        DIM,
        Align::Center,
    );
    target_mark(pen, view, Control::Fader(i), area);
}

/// What a knob's position means.
pub fn knob_text(i: usize, value: f32) -> String {
    match i {
        0 if (value - 0.5).abs() < 0.02 => "OPEN".into(),
        0 if value < 0.5 => format!("LOW {:.0}", value * 200.0),
        0 => format!("HIGH {:.0}", (value - 0.5) * 200.0),
        5 => format!("{:+} st", ((value - 0.5) * 24.0).round() as i32),
        _ => format!("{:.0}%", value * 100.0),
    }
}

fn draw_knob(pen: &mut Pen, view: &View, i: usize, hover: Option<Target>) {
    let area = knob(i);
    let center = (area.center().0, area.y + 42.0);
    let value = view.knobs[i] as f64;
    let fresh = view.fresh(Control::Knob(i));
    let point = |t: f64, r: f64| {
        // 270 degrees of travel with the gap at the bottom.
        let angle = (0.75 + 1.5 * t) * std::f64::consts::PI;
        (center.0 + r * angle.cos(), center.1 + r * angle.sin())
    };
    let arc = |from: f64, to: f64| -> Vec<(f64, f64)> {
        (0..=32)
            .map(|k| point(from + (to - from) * k as f64 / 32.0, 37.0))
            .collect()
    };
    pen.lines(&arc(0.0, 1.0), false, 5.0, Color::from_rgb8(17, 18, 26));
    // Filter and tune are centred, so their arcs start from the top.
    let zero = if i == 0 || i == 5 { 0.5 } else { 0.0 };
    if (value - zero).abs() > 0.004 {
        pen.lines(
            &arc(zero.min(value), zero.max(value)),
            false,
            5.0,
            ACCENT.with_alpha(0.65 + fresh * 0.35),
        );
    }
    if fresh > 0.0 {
        pen.glow(center, 48.0, ACCENT.with_alpha(fresh * 0.4));
    }
    if view.shown_clip().turns.iter().any(|t| t.knob as usize == i) {
        // The shown clip turns it.
        pen.disc((area.x + area.w - 12.0, area.y + 91.0), 3.5, RED);
    }
    pen.disc(
        (center.0, center.1 + 2.0),
        28.0,
        Color::from_rgba8(0, 0, 0, 110),
    );
    let hot = hover == Some(Target::Control(Control::Knob(i)));
    let face = if hot {
        Color::from_rgb8(84, 88, 108)
    } else {
        Color::from_rgb8(68, 72, 90)
    };
    pen.shade(
        Area::new(center.0 - 27.0, center.1 - 27.0, 54.0, 54.0),
        27.0,
        face,
        Color::from_rgb8(36, 38, 50),
    );
    pen.ring(center, 27.0, 1.0, Color::from_rgba8(255, 255, 255, 40));
    pen.lines(
        &[point(value, 13.0), point(value, 23.0)],
        false,
        3.5,
        if view.unsure_knobs[i] { FAINT } else { INK },
    );
    pen.text(KNOBS[i], center.0, area.y + 95.0, 11.0, INK, Align::Center);
    let detail = if fresh > 0.0 {
        knob_text(i, value as f32)
    } else if view.unsure_knobs[i] {
        "move me".into()
    } else {
        format!("K{}", i + 1)
    };
    pen.text(
        &detail,
        center.0,
        area.y + 108.0,
        9.5,
        DIM.lerp(ACCENT, fresh),
        Align::Center,
    );
    target_mark(pen, view, Control::Knob(i), area);
}

fn draw_lcd(pen: &mut Pen, view: &View) {
    pen.fill(LCD.grow(4.0), 11.0, Color::from_rgb8(11, 12, 18));
    pen.shade(
        LCD,
        8.0,
        Color::from_rgb8(16, 58, 84),
        Color::from_rgb8(10, 36, 56),
    );
    let glow = Color::from_rgb8(150, 236, 255);
    let soft = glow.with_alpha(0.6);
    let (left, right) = (LCD.x + 12.0, LCD.x + LCD.w - 12.0);
    let mut line = |s: &str, y: f64, size: f64, c: Color| {
        pen.mono(s, left, LCD.y + y, size, c, Align::Left);
    };
    if let Some((_, prompt)) = &view.learn {
        line("LEARN", 24.0, 12.0, soft);
        line(prompt, 58.0, 14.0, glow);
        line("or click a control", 86.0, 11.0, soft);
        line("on screen to pick it", 102.0, 11.0, soft);
        return;
    }
    let bar = |pen: &mut Pen, y: f64, name: &str, value: u8| {
        pen.mono(name, left, LCD.y + y + 7.0, 10.0, soft, Align::Left);
        let area = Area::new(left + 34.0, LCD.y + y, 122.0, 7.0);
        pen.fill(area, 2.0, Color::from_rgba8(0, 0, 0, 90));
        pen.fill(
            Area {
                w: area.w * value as f64 / 127.0,
                ..area
            },
            2.0,
            glow,
        );
        pen.mono(
            &value.to_string(),
            right,
            LCD.y + y + 7.0,
            10.0,
            glow,
            Align::Right,
        );
    };
    let bank = |i: usize| ["A", "B", "C", "D"][i / 16];
    match (view.shown_control(), view.last_pad) {
        (Some((name, text, value)), _) => {
            line(&name, 26.0, 12.0, soft);
            line(&text, 62.0, 24.0, glow);
            bar(pen, 86.0, "VAL", (value * 127.0).round() as u8);
        }
        (None, Some(pad)) => {
            line(
                &format!("PAD {}{:02}", bank(pad), pad % 16 + 1),
                26.0,
                12.0,
                soft,
            );
            let name = pad_name(&view.project, pad);
            let size = (250.0 / name.chars().count().max(1) as f64).clamp(9.0, 22.0);
            line(&fitted(&name, 188.0, size, false), 60.0, size, glow);
            bar(pen, 82.0, "VEL", view.pads[pad].velocity);
            bar(pen, 100.0, "PRS", view.pads[pad].pressure);
        }
        (None, None) => {
            line("READY", 26.0, 12.0, soft);
            line("Hit a pad", 60.0, 20.0, glow);
        }
    }
}

//! The page for writing: the clip's notes on a grid, and under it the song as a row of sections.

use super::edit::{note_area, x_of, Editor, GRID, ROW, VELOCITY};
use super::header::{self, fitted, labelled, DARK};
use super::motion::Motion;
use super::panel::{pad_color, pad_name};
use super::pen::{Align, Area, Pen, ACCENT, DIM, FAINT, GREEN, INK, RED};
use super::slide::Slide;
use super::snap;
use super::{Target, View};
use crate::layout::Control;
use crate::song::{Snap, BAR, MAX_SECTIONS};
use crate::synth::kit::KITS;
use agg_gui::Color;

const EDITOR: Area = Area::new(24.0, 182.0, 1392.0, 452.0);
const SONG: Area = Area::new(24.0, 644.0, 1392.0, 232.0);
pub const TEMPO: Area = Area::new(278.0, 84.0, 66.0, 30.0);
pub const SWING: Area = Area::new(349.0, 84.0, 76.0, 30.0);
pub const LOOSE: Area = Area::new(430.0, 84.0, 72.0, 30.0);
pub const SNAP: Area = Area::new(507.0, 84.0, 68.0, 30.0);
pub const COPY: Area = Area::new(740.0, 84.0, 40.0, 30.0);
pub const CLEAR: Area = Area::new(784.0, 84.0, 44.0, 30.0);
/// Lets the first take decide how long the clip is.
pub const AUTO: Area = Area::new(698.0, 84.0, 36.0, 30.0);
pub const LAUNCH: Area = Area::new(622.0, 32.0, 118.0, 36.0);
pub const ADD: Area = Area::new(1246.0, 652.0, 158.0, 26.0);
/// Shown while the song is empty.
pub const ADD_ALL: Area = Area::new(620.0, 812.0, 200.0, 34.0);
pub const BARS: [usize; 4] = [1, 2, 4, 8];
const PER_ROW: usize = 13;
const HELP: &str =
    "Click adds a note, drag moves it, its end stretches it, right-click removes it. \
Shift-drag selects; then Cmd+C, Cmd+V, Delete or arrows";

fn transport(i: usize) -> Area {
    Area::new(236.0 + i as f64 * 43.2, 32.0, 39.0, 36.0)
}

pub fn mode(i: usize) -> Area {
    Area::new(470.0 + i as f64 * 74.0, 32.0, 70.0, 36.0)
}

fn kit_button(i: usize) -> Area {
    Area::new(24.0 + i as f64 * 84.0, 84.0, 80.0, 30.0)
}

fn bars(i: usize) -> Area {
    Area::new(580.0 + i as f64 * 29.0, 84.0, 26.0, 30.0)
}

fn bank(i: usize) -> Area {
    Area::new(34.0 + i as f64 * 28.0, 190.0, 25.0, 24.0)
}

/// The name of a row; pad 1 is at the bottom.
pub fn label(i: usize) -> Area {
    Area::new(34.0, GRID.y + (15 - i) as f64 * ROW, 112.0, ROW)
}

pub fn section(i: usize) -> Area {
    let (column, row) = ((i % PER_ROW) as f64, (i / PER_ROW) as f64);
    Area::new(36.0 + column * 105.6, 686.0 + row * 93.0, 100.0, 87.0)
}

/// The parts of a section drawn at `a`.
fn remove(a: Area) -> Area {
    Area::new(a.x + a.w - 19.0, a.y + 3.0, 16.0, 16.0)
}

pub fn longer(a: Area, more: bool) -> Area {
    Area::new(
        a.x + if more { a.w - 28.0 } else { 6.0 },
        a.y + 25.0,
        22.0,
        22.0,
    )
}

pub fn mute(a: Area, bank: usize) -> Area {
    Area::new(a.x + 6.0 + bank as f64 * 22.4, a.y + 54.0, 20.0, 22.0)
}

pub fn target(at: (f64, f64), sections: usize) -> Option<Target> {
    let one = |area: Area, target| area.contains(at).then_some(target);
    let find = |n: usize, area: fn(usize) -> Area| (0..n).find(|i| area(*i).contains(at));
    if let Some(i) = find(sections, section) {
        let a = section(i);
        return remove(a)
            .contains(at)
            .then_some(Target::RemoveSection(i))
            .or_else(|| one(longer(a, false), Target::Longer(i, false)))
            .or_else(|| one(longer(a, true), Target::Longer(i, true)))
            .or_else(|| {
                (0..4)
                    .find(|b| mute(a, *b).contains(at))
                    .map(|b| Target::Mute(i, b))
            })
            .or(Some(Target::Section(i)));
    }
    find(5, transport)
        .map(|i| Target::Control(Control::Transport(i)))
        .or_else(|| find(2, mode).map(|i| Target::SongMode(i == 1)))
        .or_else(|| find(3, kit_button).map(Target::Kit))
        .or_else(|| find(4, bars).map(|i| Target::Bars(BARS[i])))
        .or_else(|| find(4, bank).map(Target::Bank))
        .or_else(|| find(16, label).map(Target::Label))
        .or_else(|| one(TEMPO, Target::Tempo))
        .or_else(|| one(SWING, Target::Swing))
        .or_else(|| one(LOOSE, Target::Loose))
        .or_else(|| one(SNAP, Target::Quantize))
        .or_else(|| one(AUTO, Target::AutoLength))
        .or_else(|| one(LAUNCH, Target::Launching))
        .or_else(|| one(COPY, Target::CopyClip))
        .or_else(|| one(CLEAR, Target::Clear))
        .or_else(|| one(GRID, Target::Grid))
        .or_else(|| one(VELOCITY, Target::Velocity))
        .or_else(|| one(ADD, Target::AddSection))
        .or_else(|| one(ADD_ALL, Target::AddAll).filter(|_| sections == 0))
}

pub fn draw(
    pen: &mut Pen,
    view: &View,
    motion: &Motion,
    editor: &Editor,
    slide: &Slide,
    hover: Option<Target>,
) {
    draw_tools(pen, view, hover);
    header::draw_clips(pen, view, hover);
    draw_editor(pen, view, motion, editor, hover);
    draw_song(pen, view, slide, hover);
}

fn draw_tools(pen: &mut Pen, view: &View, hover: Option<Target>) {
    for i in 0..5 {
        let area = transport(i);
        let on = [false, view.click, false, view.playing, view.recording][i];
        let lit = [ACCENT, ACCENT, INK, GREEN, RED][i];
        let target = Target::Control(Control::Transport(i));
        pen.button(area, on, hover == Some(target), lit);
        let glyph = ['\u{F0E2}', '\u{F017}', '\u{F04D}', '\u{F04B}', '\u{F111}'][i];
        let ink = if on {
            DARK
        } else {
            [INK, INK, INK, GREEN, RED][i]
        };
        pen.icon(glyph, area.center(), 14.0, ink);
        let name = ["UNDO", "CLICK", "STOP", "PLAY", "REC"][i];
        pen.text(name, area.center().0, area.y - 4.0, 8.5, DIM, Align::Center);
    }
    for (i, name) in ["CLIP", "SONG"].into_iter().enumerate() {
        let song = i == 1;
        let hover = hover == Some(Target::SongMode(song));
        labelled(pen, mode(i), name, view.song_mode == song, hover, GREEN);
    }
    let (x, _) = mode(0).center();
    pen.text("PLAY PLAYS THE", x + 37.0, 28.0, 8.5, DIM, Align::Center);
    let clip = view.shown_clip();
    for (i, name) in KITS.iter().enumerate() {
        let hover = hover == Some(Target::Kit(i));
        labelled(pen, kit_button(i), name, clip.kit == i, hover, ACCENT);
    }
    let lit = |target| hover == Some(target);
    let bpm = format!("{:.0} BPM", view.project.bpm);
    labelled(pen, TEMPO, &bpm, false, lit(Target::Tempo), ACCENT);
    let swing = format!("SWING {:.0}", view.project.swing);
    labelled(pen, SWING, &swing, false, lit(Target::Swing), ACCENT);
    let loose = format!("LOOSE {:.0}", view.project.loose);
    labelled(pen, LOOSE, &loose, false, lit(Target::Loose), ACCENT);
    labelled(
        pen,
        SNAP,
        &snap::label(view.snap),
        view.snap.is_some(),
        lit(Target::Quantize),
        GREEN,
    );
    for (i, n) in BARS.into_iter().enumerate() {
        let hover = lit(Target::Bars(n));
        let on = clip.bars == n;
        labelled(pen, bars(i), &n.to_string(), on, hover, ACCENT);
        if clip.spare_bars == n {
            // Notes are waiting there.
            pen.outline(bars(i), 6.0, 1.5, ACCENT);
        }
    }
    let hover = lit(Target::AutoLength);
    labelled(pen, AUTO, "AUTO", view.auto_length, hover, GREEN);
    let hover = lit(Target::Launching);
    labelled(pen, LAUNCH, "PADS LAUNCH", view.launching, hover, GREEN);
    pen.text("BARS", bars(1).x + 28.0, 78.0, 8.5, DIM, Align::Center);
    labelled(pen, COPY, "COPY", false, lit(Target::CopyClip), ACCENT);
    labelled(pen, CLEAR, "CLEAR", false, lit(Target::Clear), RED);
}

fn draw_editor(
    pen: &mut Pen,
    view: &View,
    motion: &Motion,
    editor: &Editor,
    hover: Option<Target>,
) {
    pen.card(EDITOR);
    let clip = view.shown_clip();
    for i in 0..4 {
        let color = pad_color(i * 16 + 5);
        let hover = hover == Some(Target::Bank(i));
        let name = ["A", "B", "C", "D"][i];
        labelled(pen, bank(i), name, view.bank == i, hover, color);
    }
    for i in 0..16 {
        let pad = view.bank * 16 + i;
        let row = label(i);
        let shade = if i % 4 < 2 { 10 } else { 5 };
        let lane = Area::new(GRID.x, row.y + 0.5, GRID.w, ROW - 1.0);
        pen.fill(lane, 0.0, Color::from_rgba8(255, 255, 255, shade));
        let glow = motion.glow[pad];
        if glow > 0.02 {
            pen.fill(lane, 0.0, pad_color(pad).with_alpha(glow * 0.16));
            pen.fill(row, 4.0, pad_color(pad).with_alpha(glow * 0.45));
        }
        let ink = if hover == Some(Target::Label(i)) {
            INK
        } else {
            DIM.lerp(INK, glow)
        };
        let name = fitted(&pad_name(&view.project, pad), 76.0, 10.5, false);
        pen.text(&name, row.x + 24.0, row.y + 14.5, 11.0, ink, Align::Left);
        pen.mono(
            &(i + 1).to_string(),
            row.x + 16.0,
            row.y + 14.5,
            9.0,
            FAINT,
            Align::Right,
        );
    }
    let grid = view.snap.unwrap_or(Snap::SIXTEENTH);
    let line = |pen: &mut Pen, beat: f64, alpha: u8| {
        let bottom = VELOCITY.y + VELOCITY.h;
        let line = Area::new(x_of(beat, clip) - 0.5, GRID.y, 1.0, bottom - GRID.y);
        pen.fill(line, 0.0, Color::from_rgba8(255, 255, 255, alpha));
    };
    // Lines nearer than this would only be a haze, in a long clip or on a fine grid.
    let clear = |s: &Snap| GRID.w * s.step() / clip.length() > 12.0;
    if let Some(shown) = [grid, Snap::SIXTEENTH].into_iter().find(clear) {
        let steps = (0..).map(|i| shown.at(i));
        for beat in steps.take_while(|b| *b < clip.length()) {
            if beat.fract() != 0.0 {
                line(pen, beat, 14);
            }
        }
    }
    for beat in 0..=clip.bars * 4 {
        let bar_line = beat % 4 == 0;
        line(pen, beat as f64, if bar_line { 70 } else { 30 });
        if bar_line && beat < clip.bars * 4 {
            let bar = (beat as f64 / BAR + 1.0).to_string();
            let x = x_of(beat as f64, clip);
            pen.mono(&bar, x + 4.0, GRID.y - 7.0, 11.0, DIM, Align::Left);
        }
    }
    pen.text(HELP, 1406.0, GRID.y - 22.0, 10.0, DIM, Align::Right);

    pen.fill(VELOCITY, 4.0, Color::from_rgba8(255, 255, 255, 7));
    pen.text("HOW HARD", 34.0, VELOCITY.y + 36.0, 10.0, DIM, Align::Left);
    let here = view.playing && view.playing_clip == view.clip;
    for (i, note) in clip.notes.iter().enumerate() {
        let pad = note.pad as usize;
        let color = pad_color(pad);
        let area = note_area(note, clip, grid);
        if pad / 16 != view.bank {
            // Other banks show through, to write against.
            let faint = Area::new(area.x, area.y + ROW / 2.0 - 3.0, area.w.min(12.0), 3.0);
            pen.fill(faint, 1.0, color.with_alpha(0.13));
            continue;
        }
        let selected = editor.selected.contains(&i);
        let hard = note.velocity as f32 / 127.0;
        let sounds = here && (note.beat..note.beat + note.length).contains(&(view.beat as f64));
        let face = color.lerp(Color::white(), if sounds { 0.6 } else { 0.0 });
        pen.fill(area, 3.0, face.with_alpha(0.35 + 0.65 * hard));
        let stem = VELOCITY.h * hard as f64;
        let bar = Area::new(area.x + 1.0, VELOCITY.y + VELOCITY.h - stem, 4.0, stem);
        pen.fill(bar, 1.5, color.with_alpha(if selected { 1.0 } else { 0.6 }));
        if selected {
            pen.outline(area.grow(0.5), 3.5, 1.6, Color::white());
        }
    }
    if let Some(frame) = editor.frame() {
        pen.fill(frame, 2.0, ACCENT.with_alpha(0.12));
        pen.outline(frame, 2.0, 1.0, ACCENT);
    }
    if here && view.beat >= 0.0 {
        let x = x_of(view.beat as f64, clip);
        let color = if view.recording { RED } else { INK };
        let line = Area::new(
            x - 1.0,
            GRID.y - 4.0,
            2.0,
            VELOCITY.y + VELOCITY.h - GRID.y + 4.0,
        );
        pen.fill(line, 1.0, color);
    } else if view.playing && view.beat < 0.0 {
        let count = format!("{}", (view.beat + 5.0).floor().max(1.0));
        let (x, y) = GRID.center();
        pen.mono(&count, x, y + 40.0, 110.0, RED, Align::Center);
    }
}

fn draw_song(pen: &mut Pen, view: &View, slide: &Slide, hover: Option<Target>) {
    pen.card(SONG);
    let project = &view.project;
    let seconds = project.song_seconds() as u64;
    let title = format!("SONG   {}:{:02}", seconds / 60, seconds % 60);
    pen.text(&title, 38.0, 670.0, 13.0, INK, Align::Left);
    let sections = project.song.len();
    let (line, ink) = match &view.hint {
        Some(hint) => (hint.as_str(), Color::from_rgb8(250, 224, 84)),
        None if sections == 0 => ("", DIM),
        None => (
            "Drag to reorder, Cmd+C and Cmd+V to repeat.  - and + change how long it plays (Shift: one bar).  D P B K drop a bank out",
            DIM,
        ),
    };
    pen.text(line, 160.0, 670.0, 11.5, ink, Align::Left);
    let name = if sections < MAX_SECTIONS {
        "ADD THIS CLIP"
    } else {
        "THE SONG IS FULL"
    };
    let add = hover == Some(Target::AddSection);
    labelled(pen, ADD, name, false, add, GREEN);

    if sections == 0 {
        draw_empty_song(pen, view, hover);
        return;
    }
    let lifted = slide.lifted();
    if let Some((_, to)) = lifted {
        let free = section(to);
        pen.fill(free, 8.0, ACCENT.with_alpha(0.10));
        pen.outline(free, 8.0, 1.5, ACCENT.with_alpha(0.6));
    }
    let held = lifted.map(|(from, _)| from);
    for i in (0..sections).filter(|i| Some(*i) != held) {
        draw_section(pen, view, i, slide.place(i), false, hover);
    }
    // On top of the others.
    if let Some(i) = held {
        draw_section(pen, view, i, slide.place(i), true, hover);
    }
}

/// What to do before there is a song to play. It lights up when the song is asked for.
fn draw_empty_song(pen: &mut Pen, view: &View, hover: Option<Target>) {
    let pulse = view.song_wanted * (0.6 + 0.4 * (view.time * 7.0).sin() as f32);
    let ready = view.project.clips.iter().any(|c| !c.notes.is_empty());
    let title = "The song is empty. Clips you add here play one after another.";
    pen.text(title, 720.0, 712.0, 15.0, INK, Align::Center);
    let steps = [
        (
            "1",
            "Make a clip",
            "record it, or click notes into the grid",
            ready,
        ),
        ("2", "Pick it", "from the eight slots at the top", false),
        (
            "3",
            "Press ADD THIS CLIP",
            "again for each part of the song",
            false,
        ),
    ];
    // The step to take now.
    let next = if ready { 2 } else { 0 };
    for (i, (number, name, how, done)) in steps.into_iter().enumerate() {
        let area = Area::new(216.0 + i as f64 * 340.0, 730.0, 328.0, 66.0);
        let light = if i == next { pulse } else { 0.0 };
        pen.fill(area, 10.0, Color::from_rgba8(255, 255, 255, 10));
        pen.fill(area, 10.0, GREEN.with_alpha(light * 0.25));
        let edge = Color::from_rgba8(255, 255, 255, 26).lerp(GREEN, light);
        pen.outline(area, 10.0, 1.5, edge);
        let spot = (area.x + 32.0, area.y + 33.0);
        let color = if done { GREEN } else { ACCENT };
        pen.disc(spot, 15.0, color.with_alpha(0.25));
        if done {
            pen.icon('\u{F00C}', spot, 13.0, GREEN);
        } else {
            pen.text(number, spot.0, spot.1 + 5.0, 15.0, ACCENT, Align::Center);
        }
        pen.text(name, area.x + 60.0, area.y + 29.0, 14.0, INK, Align::Left);
        pen.text(how, area.x + 60.0, area.y + 48.0, 11.5, DIM, Align::Left);
    }
    if ready {
        let hover = hover == Some(Target::AddAll);
        labelled(pen, ADD_ALL, "ADD ALL MY CLIPS", false, hover, GREEN);
        pen.outline(ADD.grow(3.0), 8.0, 2.0, GREEN.with_alpha(pulse));
    }
}

fn draw_section(
    pen: &mut Pen,
    view: &View,
    i: usize,
    place: (f64, f64),
    lifted: bool,
    hover: Option<Target>,
) {
    let part = &view.project.song[i];
    let clip = &view.project.clips[part.clip];
    let lift = if lifted { 5.0 } else { 0.0 };
    let slot = section(i);
    let area = Area::new(place.0, place.1 - lift, slot.w, slot.h);
    if lifted {
        let shadow = Area::new(place.0 + 3.0, place.1 + 7.0, slot.w, slot.h);
        pen.fill(shadow.grow(4.0), 12.0, Color::from_rgba8(0, 0, 0, 60));
        pen.fill(shadow, 9.0, Color::from_rgba8(0, 0, 0, 110));
    }
    let playing = view.song_playing && view.playing_section == i;
    let face = if hover == Some(Target::Section(i)) {
        60
    } else {
        46
    };
    pen.fill(area, 8.0, Color::from_rgb8(face, face + 5, face + 20));
    if playing {
        let into = view.playing_rounds as f64 * clip.length() + view.beat as f64;
        let share = into / (part.bars * 4) as f64;
        let done = Area {
            w: (area.w * share.clamp(0.0, 1.0)).max(8.0),
            ..area
        };
        pen.fill(done, 8.0, GREEN.with_alpha(0.22));
    }
    let edge = if lifted {
        ACCENT
    } else if playing {
        GREEN
    } else if view.section == i {
        INK
    } else {
        Color::from_rgba8(255, 255, 255, 26)
    };
    pen.outline(area, 8.0, if view.section == i { 1.8 } else { 1.2 }, edge);
    let name: String = clip.name.chars().take(11).collect();
    pen.text(&name, area.x + 7.0, area.y + 16.0, 11.0, INK, Align::Left);
    let hot = hover == Some(Target::RemoveSection(i));
    let (x, y) = remove(area).center();
    let ink = if hot { RED } else { DIM };
    pen.text("×", x, y + 5.0, 14.0, ink, Align::Center);
    for (more, sign) in [(false, "-"), (true, "+")] {
        let hover = hover == Some(Target::Longer(i, more));
        labelled(pen, longer(area, more), sign, false, hover, ACCENT);
    }
    pen.mono(
        &format!("{} bar{}", part.bars, if part.bars == 1 { "" } else { "s" }),
        area.center().0,
        area.y + 40.0,
        9.5,
        INK,
        Align::Center,
    );
    for bank in 0..4 {
        let spot = mute(area, bank);
        let on = !part.mutes[bank];
        let lit = pad_color(bank * 16 + 5);
        let hover = hover == Some(Target::Mute(i, bank));
        let name = ["D", "P", "B", "K"][bank];
        labelled(pen, spot, name, on, hover, lit);
    }
}

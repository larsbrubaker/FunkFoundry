//! What both pages share: the name, the state of the devices, the page and song buttons, the clip
//! slots, and the list of songs.

use super::desk::Naming;
use super::panel::pad_color;
use super::pen::{Align, Area, Pen, ACCENT, DIM, GREEN, INK, RED};
use super::{Page, Target, View};
use crate::song::{Clip, CLIPS};
use agg_gui::Color;

const LEFT: f64 = 848.0;
const RIGHT: f64 = 1416.0;
const ROW: f64 = 84.0;

pub const SONG_NAME: Area = Area::new(1010.0, ROW, 172.0, 30.0);
pub const SONGS: Area = Area::new(1188.0, ROW, 62.0, 30.0);
pub const TAPE: Area = Area::new(1256.0, ROW, 88.0, 30.0);
pub const EXPORT: Area = Area::new(1350.0, ROW, 66.0, 30.0);

pub const LIST: Area = Area::new(1010.0, 120.0, 406.0, 430.0);
pub const NEW_SONG: Area = Area::new(1022.0, 132.0, 120.0, 32.0);
pub const DEMO: Area = Area::new(1150.0, 132.0, 120.0, 32.0);
pub const LISTED: usize = 11;
pub const DARK: Color = Color::from_rgb8(12, 14, 22);

pub fn page(i: usize) -> Area {
    Area::new(LEFT + i as f64 * 78.0, ROW, 74.0, 30.0)
}

pub fn listed(i: usize) -> Area {
    Area::new(1022.0, 174.0 + i as f64 * 33.0, 382.0, 30.0)
}

/// The clip slots of each page.
pub fn clip(page: Page, i: usize) -> Area {
    match page {
        Page::Play => Area::new(LEFT + i as f64 * 71.0, 486.0, 67.0, 58.0),
        Page::Arrange => Area::new(24.0 + i as f64 * 174.5, 126.0, 170.0, 46.0),
    }
}

pub fn target(at: (f64, f64), songs: Option<&(Vec<String>, usize)>) -> Option<Target> {
    if let Some((names, scroll)) = songs {
        // The open list takes every press; one outside it closes it.
        return Some(if NEW_SONG.contains(at) {
            Target::NewSong
        } else if DEMO.contains(at) {
            Target::Demo
        } else if let Some(i) = (0..LISTED).find(|i| listed(*i).contains(at)) {
            if scroll + i < names.len() {
                Target::OpenSong(scroll + i)
            } else {
                Target::Nothing
            }
        } else if LIST.contains(at) {
            Target::Nothing
        } else {
            Target::Songs
        });
    }
    let one = |area: Area, target| area.contains(at).then_some(target);
    one(page(0), Target::Page(Page::Play))
        .or_else(|| one(page(1), Target::Page(Page::Arrange)))
        .or_else(|| one(SONG_NAME, Target::SongName))
        .or_else(|| one(SONGS, Target::Songs))
        .or_else(|| one(TAPE, Target::Tape))
        .or_else(|| one(EXPORT, Target::Export))
}

/// A button with a word on it.
pub fn labelled(pen: &mut Pen, area: Area, name: &str, on: bool, hover: bool, lit: Color) {
    pen.button(area, on, hover, lit);
    let size = if name.len() as f64 * 9.0 > area.w {
        10.5
    } else {
        12.5
    };
    let (x, y) = area.center();
    let ink = if on { DARK } else { INK };
    pen.text(name, x, y + size * 0.36, size, ink, Align::Center);
}

/// `name`, or what is being typed instead of it.
fn typed<'a>(view: &'a View, what: Naming, name: &'a str) -> (String, bool) {
    match &view.naming {
        Some((naming, text)) if *naming == what => {
            let caret = if view.time.fract() < 0.55 { "|" } else { " " };
            (format!("{text}{caret}"), true)
        }
        _ => (name.to_string(), false),
    }
}

/// The end of `text` that fits in `width`; `size` is the font's.
fn fitted(text: &str, width: f64, size: f64, keep_end: bool) -> String {
    let room = (width / (size * 0.58)) as usize;
    let count = text.chars().count();
    if count <= room {
        text.into()
    } else if keep_end {
        text.chars().skip(count - room).collect()
    } else {
        let mut short: String = text.chars().take(room.saturating_sub(1)).collect();
        short.push('…');
        short
    }
}

pub fn draw(pen: &mut Pen, view: &View, hover: Option<Target>) {
    pen.text(
        "BEATWELL",
        if view.page == Page::Play { LEFT } else { 24.0 },
        64.0,
        34.0,
        INK,
        Align::Left,
    );
    let mut row = |y: f64, ok: bool, text: &str| {
        let color = if ok { GREEN } else { RED };
        pen.disc((RIGHT - 6.0, y - 4.5), 4.5, color);
        pen.disc((RIGHT - 6.0, y - 4.5), 8.0, color.with_alpha(0.25));
        let ink = if ok { INK } else { DIM };
        pen.text(text, RIGHT - 20.0, y, 12.5, ink, Align::Right);
    };
    match &view.device {
        Some(name) => row(46.0, true, name),
        None => row(46.0, false, "MPD26 not found: plug it in"),
    }
    match &view.audio {
        Ok(name) => row(68.0, true, name),
        Err(problem) => row(68.0, false, &format!("No sound: {problem}")),
    }
    for (i, (which, name)) in [(Page::Play, "PLAY"), (Page::Arrange, "ARRANGE")]
        .into_iter()
        .enumerate()
    {
        let hover = hover == Some(Target::Page(which));
        labelled(pen, page(i), name, view.page == which, hover, ACCENT);
    }
    let (name, typing) = typed(view, Naming::Song, &view.project.name);
    let edge = if typing {
        ACCENT
    } else if hover == Some(Target::SongName) {
        Color::from_rgba8(255, 255, 255, 60)
    } else {
        Color::from_rgba8(255, 255, 255, 20)
    };
    pen.outline(SONG_NAME, 6.0, 1.0, edge);
    let name = fitted(&name, SONG_NAME.w - 16.0, 13.0, typing);
    pen.text(&name, SONG_NAME.x + 8.0, ROW + 20.0, 13.0, INK, Align::Left);
    let lit = |target| hover == Some(target);
    labelled(
        pen,
        SONGS,
        "SONGS",
        view.songs.is_some(),
        lit(Target::Songs),
        ACCENT,
    );
    labelled(
        pen,
        TAPE,
        if view.taping {
            "STOP AUDIO"
        } else {
            "REC AUDIO"
        },
        view.taping,
        lit(Target::Tape),
        RED,
    );
    let export = if view.exporting { "..." } else { "EXPORT" };
    labelled(
        pen,
        EXPORT,
        export,
        view.exporting,
        lit(Target::Export),
        GREEN,
    );
}

/// The notes of a clip, small.
fn thumbnail(pen: &mut Pen, clip: &Clip, area: Area, alpha: f32) {
    for note in &clip.notes {
        let x = area.x + area.w * note.beat / clip.length();
        let y = area.y + area.h * (1.0 - (note.pad as f64 + 1.0) / 64.0);
        let strength = alpha * (0.4 + 0.6 * note.velocity as f32 / 127.0);
        pen.fill(
            Area::new(x, y, 2.4, 2.0),
            0.0,
            pad_color(note.pad as usize).with_alpha(strength),
        );
    }
}

pub fn draw_clips(pen: &mut Pen, view: &View, hover: Option<Target>) {
    for i in 0..CLIPS {
        let area = clip(view.page, i);
        let content = &view.project.clips[i];
        let shown = view.clip == i;
        pen.button(area, false, hover == Some(Target::Clip(i)), ACCENT);
        let picture = Area::new(area.x + 6.0, area.y + 20.0, area.w - 12.0, area.h - 25.0);
        thumbnail(pen, content, picture, if shown { 1.0 } else { 0.7 });
        if shown {
            pen.outline(area, 6.0, 2.0, ACCENT);
        }
        let (name, typing) = typed(view, Naming::Clip(i), &content.name);
        let ink = if content.notes.is_empty() && !typing {
            DIM
        } else {
            INK
        };
        let name = fitted(&name, area.w - 10.0, 10.0, typing);
        pen.text(&name, area.x + 6.0, area.y + 14.0, 10.0, ink, Align::Left);
        if view.playing && view.playing_clip == i {
            let share = (view.beat as f64 / content.length()).clamp(0.0, 1.0);
            let color = if view.recording { RED } else { GREEN };
            let bar = Area::new(
                area.x + 4.0,
                area.y + area.h - 4.0,
                (area.w - 8.0) * share,
                2.5,
            );
            pen.fill(bar, 1.0, color);
        } else if view.playing && shown && !view.song_playing {
            // Chosen, and waiting for the one playing to end.
            let blink = 0.5 + 0.5 * (view.time * 8.0).sin() as f32;
            pen.outline(area, 6.0, 2.0, GREEN.with_alpha(blink));
        }
    }
}

pub fn draw_songs(pen: &mut Pen, view: &View, hover: Option<Target>) {
    let Some((names, scroll)) = &view.songs else {
        return;
    };
    pen.fill(LIST.grow(8.0), 20.0, Color::from_rgba8(0, 0, 0, 130));
    pen.fill(LIST, 14.0, Color::from_rgb8(27, 30, 44));
    pen.outline(LIST, 14.0, 1.0, Color::from_rgba8(255, 255, 255, 50));
    labelled(
        pen,
        NEW_SONG,
        "NEW SONG",
        false,
        hover == Some(Target::NewSong),
        ACCENT,
    );
    labelled(
        pen,
        DEMO,
        "DEMO TUNE",
        false,
        hover == Some(Target::Demo),
        ACCENT,
    );
    for (i, name) in names.iter().skip(*scroll).take(LISTED).enumerate() {
        let area = listed(i);
        if hover == Some(Target::OpenSong(scroll + i)) {
            pen.fill(area, 6.0, Color::from_rgba8(255, 255, 255, 22));
        }
        let ink = if *name == view.project.name {
            ACCENT
        } else {
            INK
        };
        let name = fitted(name, area.w - 20.0, 13.0, false);
        pen.text(&name, area.x + 10.0, area.y + 20.0, 13.0, ink, Align::Left);
    }
    let note = match names.len() {
        0 => "No songs yet. They save themselves as you make them.".to_string(),
        n if n > LISTED => format!("{n} songs, scroll for more"),
        _ => return,
    };
    let y = if names.is_empty() { 194.0 } else { 156.0 };
    let (x, align) = if names.is_empty() {
        (1032.0, Align::Left)
    } else {
        (1404.0, Align::Right)
    };
    pen.text(&note, x, y, 11.0, DIM, align);
}

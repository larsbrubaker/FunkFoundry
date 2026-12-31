//! The panel EXPORT opens, to choose the kind of file. Where it goes is asked after that.

use super::header::EXPORT;
use super::pen::{Align, Area, Pen, ACCENT, DIM, INK};
use super::{Popup, Target, View};
use crate::mixdown::Format;

const PANEL: Area = Area::new(1164.0, 122.0, 252.0, 166.0);

pub fn choice(format: Format) -> Area {
    let row = match format {
        Format::Wav => 32.0,
        Format::Mp3 => 84.0,
    };
    Area::new(PANEL.x + 14.0, PANEL.y + row, PANEL.w - 28.0, 46.0)
}

/// The open panel takes every press; one outside it closes it.
pub fn target(at: (f64, f64)) -> Target {
    let format = Format::ALL.into_iter().find(|f| choice(*f).contains(at));
    match format {
        Some(format) => Target::ExportAs(format),
        None if PANEL.contains(at) => Target::Nothing,
        None => Target::ClosePopup,
    }
}

pub fn draw(pen: &mut Pen, view: &View, hover: Option<Target>) {
    if view.popup != Some(Popup::Export) {
        return;
    }
    pen.outline(EXPORT, 6.0, 2.0, ACCENT);
    pen.popup(PANEL);
    let title = if view.project.song.is_empty() {
        "EXPORT THIS CLIP AS"
    } else {
        "EXPORT THE SONG AS"
    };
    let left = PANEL.x + 14.0;
    pen.text(title, left, PANEL.y + 22.0, 10.0, DIM, Align::Left);
    for format in Format::ALL {
        let area = choice(format);
        pen.button(area, false, hover == Some(Target::ExportAs(format)), ACCENT);
        let (name, about) = match format {
            Format::Wav => ("WAV", "full quality, to work on further"),
            Format::Mp3 => ("MP3", "a seventh of the size, to share"),
        };
        let y = area.y + 28.0;
        pen.text(name, area.x + 12.0, y, 15.0, INK, Align::Left);
        pen.text(about, area.x + 56.0, y - 1.0, 10.5, DIM, Align::Left);
    }
    let note = if cfg!(target_arch = "wasm32") {
        "It arrives among your downloads"
    } else {
        "Next, you choose where it goes"
    };
    pen.text(note, left, PANEL.y + 152.0, 10.0, DIM, Align::Left);
}

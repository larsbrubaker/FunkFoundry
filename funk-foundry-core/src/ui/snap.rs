//! The panel a click on SNAP opens, to choose the grid notes go to.

use super::header::labelled;
use super::pen::{Align, Area, Pen, ACCENT, DIM, GREEN};
use super::{arrange, stage, Page, Popup, Target, View};
use crate::song::{Snap, SNAPS};

/// The first of [`SNAPS`] that is a triplet.
const TRIPLETS: usize = 4;

/// What the button says.
pub fn label(snap: Option<Snap>) -> String {
    format!("SNAP {}", snap.map_or("OFF", |s| s.name))
}

/// The panel: over the button on one page, under it on the other.
fn panel(page: Page) -> Area {
    match page {
        Page::Play => Area::new(1164.0, 230.0, 252.0, 196.0),
        Page::Arrange => Area::new(496.0, 122.0, 252.0, 196.0),
    }
}

pub fn choice(page: Page, i: usize) -> Area {
    let a = panel(page);
    let (row, column, across) = if i < TRIPLETS {
        (32.0, i, TRIPLETS)
    } else {
        (90.0, i - TRIPLETS, SNAPS.len() - TRIPLETS)
    };
    let width = (a.w - 28.0 + 6.0) / across as f64;
    Area::new(
        a.x + 14.0 + column as f64 * width,
        a.y + row,
        width - 6.0,
        32.0,
    )
}

pub fn off(page: Page) -> Area {
    let a = panel(page);
    Area::new(a.x + 14.0, a.y + 134.0, a.w - 28.0, 28.0)
}

/// The open panel takes every press; one outside it closes it.
pub fn target(at: (f64, f64), page: Page) -> Target {
    if let Some(i) = (0..SNAPS.len()).find(|i| choice(page, *i).contains(at)) {
        Target::Snap(Some(SNAPS[i]))
    } else if off(page).contains(at) {
        Target::Snap(None)
    } else if panel(page).contains(at) {
        Target::Nothing
    } else {
        Target::ClosePopup
    }
}

pub fn draw(pen: &mut Pen, view: &View, hover: Option<Target>) {
    if view.popup != Some(Popup::Snap) {
        return;
    }
    let page = view.page;
    let a = panel(page);
    let origin = match page {
        Page::Play => stage::QUANTIZE,
        Page::Arrange => arrange::SNAP,
    };
    pen.outline(origin, 6.0, 2.0, ACCENT);
    pen.popup(a);
    let mut title = |s, y| pen.text(s, a.x + 14.0, a.y + y, 10.0, DIM, Align::Left);
    title("SNAP NOTES TO", 22.0);
    title("TRIPLETS", 82.0);
    title("Notes already there stay where they are", 182.0);
    let mut button = |area, name, snap| {
        let hover = hover == Some(Target::Snap(snap));
        labelled(pen, area, name, view.snap == snap, hover, GREEN);
    };
    for (i, snap) in SNAPS.into_iter().enumerate() {
        button(choice(page, i), snap.name, Some(snap));
    }
    button(off(page), "OFF: JUST AS PLAYED", None);
}

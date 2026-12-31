//! The tempo panel, which a click on the tempo opens: tap it, type it, or step it.

use super::arrange;
use super::header::{labelled, DARK};
use super::pen::{Align, Area, Pen, ACCENT, DIM, GREEN, INK};
use super::stage;
use super::{Page, Target, View};
use crate::hub::State;
use crate::song::TEMPO_RANGE;
use agg_gui::{Color, Key};
use std::time::{Duration, Instant};

/// A longer pause starts a new count.
const PAUSE: Duration = Duration::from_secs(2);
/// Two taps closer than this are one that bounced.
const BOUNCE: Duration = Duration::from_millis(120);
/// How many taps the tempo is averaged over.
const COUNTED: usize = 9;
const FLASH: f32 = 0.18;

#[derive(Default)]
struct Taps(Vec<Instant>);

impl Taps {
    /// The tempo tapped so far, from the second tap on.
    fn tap(&mut self, now: Instant) -> Option<f32> {
        if let Some(last) = self.0.last() {
            let gap = now.saturating_duration_since(*last);
            if gap < BOUNCE {
                return None;
            }
            if gap > PAUSE {
                self.0.clear();
            } else if let Some(beat) = self.beat() {
                // Tapping at another pace: the old taps would only hold the average back.
                if (gap.as_secs_f32() / beat - 1.0).abs() > 0.3 {
                    self.0.drain(..self.0.len() - 1);
                }
            }
        }
        self.0.push(now);
        if self.0.len() > COUNTED {
            self.0.remove(0);
        }
        self.beat().map(|beat| 60.0 / beat)
    }

    /// Seconds between taps. The first and last alone decide it, so the unevenness of those
    /// between cancels out.
    fn beat(&self) -> Option<f32> {
        let (first, last) = (self.0.first()?, self.0.last()?);
        let gaps = self.0.len() - 1;
        (gaps > 0).then(|| (*last - *first).as_secs_f32() / gaps as f32)
    }
}

/// What the panel shows.
#[derive(Clone)]
pub struct Shown {
    typed: String,
    taps: usize,
    /// 1 at a tap, falling to 0.
    flash: f32,
}

#[derive(Default)]
pub struct TempoPanel {
    pub open: bool,
    /// A tempo being typed, which counts once it is finished.
    typed: String,
    taps: Taps,
    /// T is down; a held key repeats.
    held: bool,
}

impl TempoPanel {
    pub fn show(&mut self) {
        *self = Self {
            open: true,
            ..Self::default()
        };
    }

    /// Closes the panel, taking what was typed.
    pub fn finish(&mut self, state: &mut State) {
        if let Ok(bpm) = self.typed.parse() {
            state.set_bpm(bpm);
        }
        self.typed.clear();
        self.open = false;
    }

    pub fn tap(&mut self, state: &mut State, now: Instant) {
        self.typed.clear();
        if let Some(bpm) = self.taps.tap(now) {
            state.set_bpm(bpm.round());
        }
    }

    fn step(&mut self, state: &mut State, by: f32) {
        self.finish(state);
        self.open = true;
        state.set_bpm(state.session.project.bpm + by);
    }

    /// Whether the press was on the panel.
    pub fn press(&mut self, state: &mut State, target: Target, shift: bool) -> bool {
        match target {
            Target::CloseTempo => self.finish(state),
            Target::Tap => self.tap(state, Instant::now()),
            Target::TempoStep(up) => {
                let by = if shift { 10.0 } else { 1.0 };
                self.step(state, if up { by } else { -by });
            }
            Target::TempoTimes(double) => {
                self.step(state, 0.0);
                if let Some(bpm) = times(state.session.project.bpm, double) {
                    state.set_bpm(bpm);
                }
            }
            _ => return false,
        }
        true
    }

    /// Whether the key was for the panel. T opens it.
    pub fn key(&mut self, state: &mut State, key: &Key) -> bool {
        if let Key::Char('t' | 'T') = key {
            if !self.held {
                if !self.open {
                    self.show();
                }
                self.held = true;
                self.tap(state, Instant::now());
            }
            return true;
        }
        if !self.open {
            return false;
        }
        match key {
            Key::Char(c) if c.is_ascii_digit() => {
                if self.typed.len() < 3 {
                    self.typed.push(*c);
                }
            }
            Key::Backspace | Key::Delete => {
                self.typed.pop();
            }
            Key::Enter => self.finish(state),
            Key::Escape => {
                self.typed.clear();
                self.open = false;
            }
            Key::ArrowUp => self.step(state, 1.0),
            Key::ArrowDown => self.step(state, -1.0),
            _ => return false,
        }
        true
    }

    pub fn key_up(&mut self, key: &Key) {
        if let Key::Char('t' | 'T') = key {
            self.held = false;
        }
    }

    pub fn let_go(&mut self) {
        self.held = false;
    }

    pub fn shown(&self) -> Option<Shown> {
        let since = self.taps.0.last().map(Instant::elapsed);
        self.open.then(|| Shown {
            typed: self.typed.clone(),
            taps: match since {
                Some(since) if since < PAUSE => self.taps.0.len(),
                _ => 0,
            },
            flash: since.map_or(0.0, |s| (1.0 - s.as_secs_f32() / FLASH).max(0.0)),
        })
    }
}

impl Shown {
    /// Whether it changes by itself.
    pub fn moving(&self) -> bool {
        self.taps > 0 || !self.typed.is_empty()
    }
}

/// Half or double `bpm`, where that is a tempo there is.
fn times(bpm: f32, double: bool) -> Option<f32> {
    let bpm = (bpm * if double { 2.0 } else { 0.5 }).round();
    (TEMPO_RANGE.0..=TEMPO_RANGE.1)
        .contains(&bpm)
        .then_some(bpm)
}

/// The panel: over the tempo on one page, under it on the other.
fn panel(page: Page) -> Area {
    match page {
        Page::Play => Area::new(1096.0, 206.0, 252.0, 220.0),
        Page::Arrange => Area::new(326.0, 122.0, 252.0, 220.0),
    }
}

pub fn step(page: Page, up: bool) -> Area {
    let a = panel(page);
    let x = if up { a.x + a.w - 58.0 } else { a.x + 14.0 };
    Area::new(x, a.y + 16.0, 44.0, 44.0)
}

pub fn tap(page: Page) -> Area {
    let a = panel(page);
    Area::new(a.x + 14.0, a.y + 74.0, a.w - 28.0, 66.0)
}

pub fn double(page: Page, double: bool) -> Area {
    let a = panel(page);
    let x = if double { a.x + 130.0 } else { a.x + 14.0 };
    Area::new(x, a.y + 150.0, 108.0, 28.0)
}

/// The open panel takes every press; one outside it closes it.
pub fn target(at: (f64, f64), page: Page) -> Target {
    let both = [false, true];
    if tap(page).contains(at) {
        Target::Tap
    } else if let Some(up) = both.into_iter().find(|b| step(page, *b).contains(at)) {
        Target::TempoStep(up)
    } else if let Some(two) = both.into_iter().find(|b| double(page, *b).contains(at)) {
        Target::TempoTimes(two)
    } else if panel(page).contains(at) {
        Target::Nothing
    } else {
        Target::CloseTempo
    }
}

pub fn draw(pen: &mut Pen, view: &View, hover: Option<Target>) {
    let Some(shown) = &view.tempo else {
        return;
    };
    let page = view.page;
    let a = panel(page);
    let origin = match page {
        Page::Play => stage::TEMPO,
        Page::Arrange => arrange::TEMPO,
    };
    pen.outline(origin, 6.0, 2.0, ACCENT);
    pen.popup(a);

    let (x, _) = a.center();
    let lit = |target| hover == Some(target);
    for up in [false, true] {
        let area = step(page, up);
        pen.button(area, false, lit(Target::TempoStep(up)), ACCENT);
        let (x, y) = area.center();
        pen.fill(Area::new(x - 8.0, y - 1.25, 16.0, 2.5), 1.0, INK);
        if up {
            pen.fill(Area::new(x - 1.25, y - 8.0, 2.5, 16.0), 1.0, INK);
        }
    }
    let (number, ink) = if shown.typed.is_empty() {
        (format!("{:.0}", view.project.bpm), INK)
    } else {
        let caret = if view.time.fract() < 0.55 { "|" } else { " " };
        (format!("{}{caret}", shown.typed), ACCENT)
    };
    pen.mono(&number, x, a.y + 47.0, 36.0, ink, Align::Center);
    pen.text("BPM", x, a.y + 63.0, 10.0, DIM, Align::Center);

    let area = tap(page);
    pen.button(area, shown.flash > 0.0, lit(Target::Tap), GREEN);
    let (ink, small) = if shown.flash > 0.0 {
        (DARK, DARK)
    } else {
        (INK, DIM)
    };
    pen.text("TAP TEMPO", x, area.y + 33.0, 18.0, ink, Align::Center);
    let count = match shown.taps {
        0 => "click along with the beat, or press T".to_string(),
        1 => "keep going".to_string(),
        n => format!("average of {n} taps"),
    };
    pen.text(&count, x, area.y + 51.0, 10.5, small, Align::Center);

    for (two, name) in [(false, "HALF"), (true, "DOUBLE")] {
        let area = double(page, two);
        if times(view.project.bpm, two).is_some() {
            labelled(pen, area, name, false, lit(Target::TempoTimes(two)), ACCENT);
        } else {
            pen.outline(area, 6.0, 1.0, Color::from_rgba8(255, 255, 255, 18));
            let (x, y) = area.center();
            pen.text(name, x, y + 4.5, 12.5, DIM.with_alpha(0.5), Align::Center);
        }
    }
    let note = if shown.typed.is_empty() {
        format!("or type {:.0} to {:.0}", TEMPO_RANGE.0, TEMPO_RANGE.1)
    } else {
        "Enter sets it, Esc leaves it".into()
    };
    pen.text(&note, x, a.y + 202.0, 11.0, DIM, Align::Center);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tapped(taps: &mut Taps, start: Instant, times: &[u64]) -> Option<f32> {
        let at = |ms: &u64| start + Duration::from_millis(*ms);
        times.iter().map(|ms| taps.tap(at(ms))).last().flatten()
    }

    #[test]
    fn uneven_taps_average_out() {
        let bpm = tapped(
            &mut Taps::default(),
            Instant::now(),
            &[0, 520, 985, 1510, 2000],
        );
        assert_eq!(bpm.unwrap().round(), 120.0);
    }

    #[test]
    fn one_tap_or_one_after_a_pause_sets_nothing() {
        let (mut taps, now) = (Taps::default(), Instant::now());
        assert_eq!(tapped(&mut taps, now, &[0]), None);
        assert_eq!(tapped(&mut taps, now, &[500, 5000]), None);
        assert_eq!(tapped(&mut taps, now, &[5600]).unwrap().round(), 100.0);
    }

    #[test]
    fn a_new_pace_takes_over_at_once_and_a_bounce_is_ignored() {
        let (mut taps, now) = (Taps::default(), Instant::now());
        tapped(&mut taps, now, &[0, 500, 1000, 1500]);
        assert_eq!(tapped(&mut taps, now, &[1540]), None);
        assert_eq!(tapped(&mut taps, now, &[2500]).unwrap().round(), 60.0);
    }

    #[test]
    fn half_and_double_stay_in_range() {
        assert_eq!(times(96.0, false), None);
        assert_eq!(times(96.0, true), Some(192.0));
        assert_eq!(times(140.0, false), Some(70.0));
        assert_eq!(times(140.0, true), None);
    }
}

//! The interface: one widget that draws a fixed page scaled to the window ([`pen`]), with the
//! unit on the left ([`panel`]) and the sound on the right ([`stage`]).
//!
//! It takes the hub's lock only to copy what it draws ([`View`]), since the MIDI thread waits on
//! the same lock and a pad hit must not wait for a frame. It draws on while anything moves or
//! sounds, and then stops until a message or the pointer wakes it.

mod motion;
mod panel;
mod pen;
mod stage;

use crate::hub::{Hub, PadState, State};
use crate::layout::{Control, Learn, TRANSPORT};
use crate::synth::looper::Edit;
use crate::synth::Feedback;
use agg_gui::event::current_click_count;
use agg_gui::{
    App, Color, DrawCtx, Event, EventResult, Key, MouseButton, Point, Rect, Size, Visuals, Widget,
};
use motion::Motion;
use pen::{Area, Fit, Fonts, Pen};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

/// Where the interface looks for the engine's news. The shell puts a new one here when it has to
/// reopen the audio device, which starts a new engine.
pub type FeedbackSlot = Rc<RefCell<Option<Feedback>>>;

const FOCUS: agg_gui::focus::FocusId = 0xBEA7;
const LOG_SHOWN: usize = 5;
/// Seconds a moved control stays lit.
const FRESH: f32 = 1.4;
/// The computer keys that stand in for pads 1 to 16, laid out as the pads are.
const KEYS: &str = "zxcvasdfqwer1234";

/// Anything the pointer can act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Control(Control),
    Bank(usize),
    Kit(usize),
    Tempo,
    Quantize,
    Click,
    Undo,
    Clear,
    Learn,
    Skip,
}

pub struct LoopNote {
    pub beat: f32,
    pub pad: usize,
    pub velocity: u8,
    layer: u32,
}

/// One frame's copy of everything drawn.
pub struct View {
    pads: [PadState; 64],
    faders: [f32; 6],
    knobs: [f32; 6],
    /// Controls drawn where they were last seen, which the unit has not confirmed.
    unsure_faders: [bool; 6],
    unsure_knobs: [bool; 6],
    bank: usize,
    kit: usize,
    bpm: f32,
    quantize: bool,
    click: bool,
    device: Option<String>,
    audio: Result<String, String>,
    learn: Option<(Control, String)>,
    hint: Option<String>,
    /// Newest first.
    log: Vec<String>,
    messages: u64,
    last_control: Option<(Control, f32)>,
    last_pad: Option<usize>,
    playing: bool,
    recording: bool,
    beat: f32,
    peak: f32,
    voices: u32,
    time: f64,
}

impl View {
    fn copy(state: &State) -> Self {
        Self {
            pads: state.pads,
            faders: state.faders,
            knobs: state.knobs,
            unsure_faders: state.faders_known.map(|k| !k && state.device.is_some()),
            unsure_knobs: state.knobs_known.map(|k| !k && state.device.is_some()),
            bank: state.bank,
            kit: state.kit,
            bpm: state.bpm,
            quantize: state.quantize,
            click: state.click,
            device: state.device.clone(),
            audio: state.audio.clone(),
            learn: state.learn.as_ref().map(|l| (l.target, l.prompt())),
            hint: state.hint.clone(),
            log: state.log.iter().rev().take(LOG_SHOWN).cloned().collect(),
            messages: state.messages,
            last_control: state
                .last_control
                .map(|(c, at)| (c, at.elapsed().as_secs_f32())),
            last_pad: None,
            playing: false,
            recording: false,
            beat: 0.0,
            peak: 0.0,
            voices: 0,
            time: 0.0,
        }
    }

    /// 1 when `control` was just moved, falling to 0.
    fn fresh(&self, control: Control) -> f32 {
        match self.last_control {
            Some((c, age)) if c == control => (1.0 - age / FRESH).max(0.0),
            _ => 0.0,
        }
    }

    /// The knob or fader the display shows while it is being moved: name, meaning, position.
    fn shown_control(&self) -> Option<(String, String, f32)> {
        let (control, _) = self.last_control.filter(|(_, age)| *age < FRESH)?;
        match control {
            Control::Knob(i) => {
                let value = self.knobs[i];
                Some((
                    format!("K{} {}", i + 1, panel::KNOB_NAMES[i]),
                    panel::knob_text(i, value),
                    value,
                ))
            }
            Control::Fader(i) => {
                let value = self.faders[i];
                Some((
                    format!("F{} {}", i + 1, panel::FADER_NAMES[i]),
                    format!("{:.0}%", value * 100.0),
                    value,
                ))
            }
            _ => None,
        }
    }
}

/// What the pointer is holding.
#[derive(Clone, Copy)]
struct Drag {
    target: Target,
    from: f64,
    value: f32,
}

pub struct Studio {
    bounds: Rect,
    children: Vec<Box<dyn Widget>>,
    hub: Hub,
    feedback: FeedbackSlot,
    fonts: Fonts,
    motion: Motion,
    notes: Vec<LoopNote>,
    seen_hits: [u64; 64],
    last_pad: Option<usize>,
    hover: Option<Target>,
    drag: Option<Drag>,
    /// Pads held by computer keys, with the pad each struck: the bank may change meanwhile.
    keys: Vec<(char, usize)>,
    started: Instant,
    drawn: Instant,
}

/// Builds the interface over `hub`.
pub fn build_app(hub: Hub, feedback: FeedbackSlot) -> App {
    agg_gui::set_visuals(Visuals::dark());
    agg_gui::focus::request_focus(FOCUS);
    let now = Instant::now();
    App::new(Box::new(Studio {
        bounds: Rect::default(),
        children: Vec::new(),
        hub,
        feedback,
        fonts: Fonts::load(),
        motion: Motion::new(),
        notes: Vec::new(),
        seen_hits: [0; 64],
        last_pad: None,
        hover: None,
        drag: None,
        keys: Vec::new(),
        started: now,
        drawn: now,
    }))
}

impl Studio {
    fn fit(&self) -> Fit {
        Fit::new(Size::new(self.bounds.width, self.bounds.height))
    }

    fn target(&self, at: (f64, f64)) -> Option<Target> {
        let bank = self.hub.lock().bank;
        let learning = self.hub.lock().learn.is_some();
        // With the unit connected its own knobs and faders decide; moving the picture of one
        // would only make it wrong. They stay targets for the learn walk.
        let movable = learning || self.hub.lock().device.is_none();
        let one = |area: Area, target| area.contains(at).then_some(target);
        let find = |n: usize, area: fn(usize) -> Area| (0..n).find(|i| area(*i).contains(at));
        find(16, panel::pad)
            .map(|i| Target::Control(Control::Pad(bank * 16 + i)))
            .or_else(|| {
                find(6, panel::fader)
                    .filter(|_| movable)
                    .map(|i| Target::Control(Control::Fader(i)))
            })
            .or_else(|| {
                find(6, panel::knob)
                    .filter(|_| movable)
                    .map(|i| Target::Control(Control::Knob(i)))
            })
            .or_else(|| find(5, panel::transport).map(|i| Target::Control(Control::Transport(i))))
            .or_else(|| find(4, panel::bank).map(Target::Bank))
            .or_else(|| find(3, stage::kit).map(Target::Kit))
            .or_else(|| one(stage::TEMPO, Target::Tempo))
            .or_else(|| one(stage::QUANTIZE, Target::Quantize))
            .or_else(|| one(stage::CLICK, Target::Click))
            .or_else(|| one(stage::UNDO, Target::Undo))
            .or_else(|| one(stage::CLEAR, Target::Clear))
            .or_else(|| one(panel::LEARN, Target::Learn))
            .or_else(|| one(panel::SKIP, Target::Skip).filter(|_| learning))
    }

    fn press(&mut self, target: Target, at: (f64, f64)) {
        let mut state = self.hub.lock();
        if let (Target::Control(control), Some(learn)) = (target, &mut state.learn) {
            learn.aim(control);
            return;
        }
        let mut value = 0.0;
        match target {
            Target::Control(Control::Pad(i)) => {
                // The higher on the pad, the harder.
                let area = panel::pad(i % 16);
                let height = 1.0 - (at.1 - area.y) / area.h;
                state.strike(i, (55.0 + height * 72.0) as u8);
            }
            Target::Control(Control::Fader(i)) => state.set_fader(i, fader_value(at.1)),
            Target::Control(Control::Knob(i)) => {
                if current_click_count() == 2 {
                    state.set_knob(i, if i == 0 || i == 5 { 0.5 } else { 0.0 });
                }
                value = state.knobs[i];
            }
            Target::Control(Control::Transport(i)) => state.transport(TRANSPORT[i]),
            Target::Bank(i) => state.bank = i,
            Target::Kit(i) => state.set_kit(i),
            Target::Tempo => value = state.bpm,
            Target::Quantize => {
                let on = !state.quantize;
                state.set_quantize(on);
            }
            Target::Click => {
                let on = !state.click;
                state.set_click(on);
            }
            Target::Undo => state.transport(crate::midi::Transport::Rewind),
            Target::Clear => state.clear_loop(),
            Target::Learn => {
                state.learn = if state.learn.is_some() {
                    None
                } else {
                    Some(Learn::new(state.bank))
                };
                state.hint = None;
            }
            Target::Skip => state.skip_learn(),
        }
        self.drag = Some(Drag {
            target,
            from: at.1,
            value,
        });
    }

    fn drag_to(&mut self, drag: Drag, y: f64) {
        let up = (drag.from - y) as f32;
        let mut state = self.hub.lock();
        match drag.target {
            Target::Control(Control::Fader(i)) => state.set_fader(i, fader_value(y)),
            Target::Control(Control::Knob(i)) => state.set_knob(i, drag.value + up / 180.0),
            Target::Tempo => state.set_bpm((drag.value + up / 3.0).round()),
            _ => {}
        }
    }

    fn let_go(&mut self) {
        if let Some(Drag {
            target: Target::Control(Control::Pad(i)),
            ..
        }) = self.drag.take()
        {
            self.hub.lock().release(i);
        }
    }

    fn key_down(&mut self, key: &Key) -> EventResult {
        let mut state = self.hub.lock();
        match key {
            Key::Char(' ') => {
                let playing = self
                    .feedback
                    .borrow()
                    .as_ref()
                    .is_some_and(|f| f.shared.playing.load(Relaxed));
                state.transport(if playing { TRANSPORT[2] } else { TRANSPORT[3] });
            }
            Key::Enter => state.transport(TRANSPORT[4]),
            Key::Backspace => state.transport(TRANSPORT[0]),
            Key::Escape if state.learn.is_some() => state.learn = None,
            Key::Char('b' | 'B') => state.bank = (state.bank + 1) % 4,
            Key::Char(c) => {
                let c = c.to_ascii_lowercase();
                let Some(i) = KEYS.find(c) else {
                    return EventResult::Ignored;
                };
                // A held key repeats; a held pad does not.
                if !self.keys.iter().any(|(held, _)| *held == c) {
                    let pad = state.bank * 16 + i;
                    self.keys.push((c, pad));
                    state.strike(pad, 100);
                }
            }
            _ => return EventResult::Ignored,
        }
        EventResult::Consumed
    }

    fn key_up(&mut self, key: &Key) {
        if let Key::Char(c) = key {
            let c = c.to_ascii_lowercase();
            if let Some(i) = self.keys.iter().position(|(held, _)| *held == c) {
                let (_, pad) = self.keys.swap_remove(i);
                self.hub.lock().release(pad);
            }
        }
    }

    /// Copies the state and moves everything on by the time since the last frame.
    fn update(&mut self) -> View {
        let now = Instant::now();
        // After a rest the first step is short, or a new ripple would be over before it is seen.
        let dt = (now - self.drawn).as_secs_f32().min(1.0 / 30.0);
        self.drawn = now;
        let mut view = View::copy(&self.hub.lock());
        view.time = (now - self.started).as_secs_f64();

        for pad in 0..64 {
            if view.pads[pad].hits != self.seen_hits[pad] {
                self.seen_hits[pad] = view.pads[pad].hits;
                self.motion.strike(pad, view.pads[pad].velocity, view.bank);
                self.last_pad = Some(pad);
            }
        }
        if let Some(feedback) = self.feedback.borrow_mut().as_mut() {
            while let Ok((pad, velocity)) = feedback.strikes.pop() {
                self.motion.strike(pad as usize, velocity, view.bank);
            }
            while let Ok(edit) = feedback.edits.pop() {
                match edit {
                    Edit::Add {
                        beat,
                        pad,
                        velocity,
                        layer,
                    } => self.notes.push(LoopNote {
                        beat,
                        pad: pad as usize,
                        velocity,
                        layer,
                    }),
                    Edit::RemoveLayer(layer) => self.notes.retain(|n| n.layer != layer),
                    Edit::Clear => self.notes.clear(),
                }
            }
            self.motion
                .hear(std::iter::from_fn(|| feedback.scope.pop().ok()));
            view.playing = feedback.shared.playing.load(Relaxed);
            view.recording = feedback.shared.recording.load(Relaxed);
            view.voices = feedback.shared.voices.load(Relaxed);
            view.beat = feedback.shared.beat();
            view.peak = feedback.shared.peak();
        }
        view.last_pad = self.last_pad;
        self.motion.advance(dt);
        view
    }
}

fn fader_value(y: f64) -> f32 {
    let (top, bottom) = panel::TRAVEL;
    ((bottom - y) / (bottom - top)).clamp(0.0, 1.0) as f32
}

impl Widget for Studio {
    fn type_name(&self) -> &'static str {
        "Studio"
    }
    fn bounds(&self) -> Rect {
        self.bounds
    }
    fn set_bounds(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }
    fn children(&self) -> &[Box<dyn Widget>] {
        &self.children
    }
    fn children_mut(&mut self) -> &mut Vec<Box<dyn Widget>> {
        &mut self.children
    }
    fn is_focusable(&self) -> bool {
        true
    }
    fn focus_id(&self) -> Option<agg_gui::focus::FocusId> {
        Some(FOCUS)
    }
    fn layout(&mut self, available: Size) -> Size {
        available
    }

    fn paint(&mut self, ctx: &mut dyn DrawCtx) {
        let view = self.update();
        ctx.set_fill_color(Color::from_rgb8(11, 12, 19));
        ctx.begin_path();
        ctx.rect(0.0, 0.0, self.bounds.width, self.bounds.height);
        ctx.fill();

        let mut pen = Pen::new(ctx, self.fonts.clone(), self.fit());
        stage::draw(&mut pen, &view, &self.motion, &self.notes, self.hover);
        panel::draw(&mut pen, &view, &self.motion, self.hover);
        for ripple in &self.motion.ripples {
            let fade = (1.0 - ripple.age).powi(2) * ripple.force;
            let grown = ripple
                .from
                .grow(ripple.age as f64 * (30.0 + 70.0 * ripple.force as f64));
            let radius = 11.0 + ripple.age as f64 * 40.0;
            pen.outline(
                grown,
                radius,
                3.0,
                panel::pad_color(ripple.pad).with_alpha(fade * 0.7),
            );
        }
        for spark in &self.motion.sparks {
            let color = panel::pad_color(spark.pad).lerp(Color::white(), 0.4);
            pen.disc(spark.at, spark.size, color.with_alpha(spark.life.min(1.0)));
        }
        pen.finish();

        let settling = view.last_control.is_some_and(|(_, age)| age < FRESH);
        let sounding = view.playing || view.voices > 0 || view.peak > 0.002;
        if sounding || settling || view.learn.is_some() || self.motion.moving() {
            agg_gui::animation::request_draw();
        }
    }

    fn on_event(&mut self, event: &Event) -> EventResult {
        let page = |p: &Point| self.fit().page(p.x, p.y);
        match event {
            Event::MouseMove { pos } => {
                let at = page(pos);
                if let Some(drag) = self.drag {
                    self.drag_to(drag, at.1);
                    return EventResult::Consumed;
                }
                let hover = self.target(at);
                if hover == self.hover {
                    return EventResult::Ignored;
                }
                self.hover = hover;
                EventResult::Consumed
            }
            Event::MouseDown {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let at = page(pos);
                match self.target(at) {
                    Some(target) => {
                        self.press(target, at);
                        EventResult::Consumed
                    }
                    None => EventResult::Ignored,
                }
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } => {
                self.let_go();
                EventResult::Consumed
            }
            Event::KeyDown { key, modifiers } if !modifiers.meta && !modifiers.ctrl => {
                self.key_down(key)
            }
            Event::KeyUp { key, .. } => {
                self.key_up(key);
                EventResult::Consumed
            }
            // Keys let go in another window are never reported.
            Event::FocusLost => {
                let mut state = self.hub.lock();
                self.keys.drain(..).for_each(|(_, pad)| state.release(pad));
                EventResult::Consumed
            }
            _ => EventResult::Ignored,
        }
    }
}

#[cfg(test)]
mod tests;

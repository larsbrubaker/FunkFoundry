//! Drives the interface as the shell does, on the software renderer.

use super::*;
use crate::synth::{channel, Engine};
use crate::Layout;
use agg_gui::{Framebuffer, GfxCtx, Modifiers};

const SIZE: (u32, u32) = (1440, 900);

struct Rig {
    hub: Hub,
    feedback: FeedbackSlot,
    app: App,
    engine: Engine,
    frame: Framebuffer,
}

impl Rig {
    fn new() -> Self {
        let hub = Hub::new(Layout::default());
        let (commands, engine, feedback) = channel(48_000.0);
        hub.lock().attach(commands, "test".into());
        let feedback = Rc::new(RefCell::new(Some(feedback)));
        let app = build_app(hub.clone(), Rc::clone(&feedback));
        let mut rig = Self {
            hub,
            feedback,
            app,
            engine,
            frame: Framebuffer::new(SIZE.0, SIZE.1),
        };
        rig.draw();
        rig
    }

    fn draw(&mut self) {
        self.engine.render(&mut [0.0; 1600], 2);
        self.app.layout(Size::new(SIZE.0 as f64, SIZE.1 as f64));
        self.app.paint(&mut GfxCtx::new(&mut self.frame));
    }

    fn pixel(&self, (x, y): (f64, f64)) -> [u8; 3] {
        let i = ((SIZE.1 as usize - 1 - y as usize) * SIZE.0 as usize + x as usize) * 4;
        self.frame.pixels()[i..i + 3].try_into().unwrap()
    }

    fn click(&mut self, area: Area) {
        let (x, y) = area.center();
        self.app.on_mouse_move(x, y);
        self.app
            .on_mouse_down(x, y, MouseButton::Left, Modifiers::default());
        self.app
            .on_mouse_up(x, y, MouseButton::Left, Modifiers::default());
    }
}

#[test]
fn a_hit_on_the_unit_lights_that_pad_only() {
    let mut rig = Rig::new();
    let corner = |i| {
        let area = panel::pad(i);
        (area.x + 60.0, area.y + 30.0)
    };
    let (hit, other) = (rig.pixel(corner(5)), rig.pixel(corner(10)));
    rig.hub.midi(&[0x90, 36 + 5, 127]);
    rig.draw();
    let light = |p: [u8; 3]| p.iter().map(|c| *c as i32).sum::<i32>();
    assert!(light(rig.pixel(corner(5))) > light(hit) + 100);
    assert_eq!(rig.pixel(corner(10)), other);
}

#[test]
fn clicking_a_pad_strikes_and_releases_it() {
    let mut rig = Rig::new();
    rig.click(panel::pad(9));
    let state = rig.hub.lock();
    assert_eq!(state.pads[9].hits, 1);
    assert!(!state.pads[9].down);
}

#[test]
fn recording_from_the_screen_fills_the_loop() {
    let mut rig = Rig::new();
    rig.click(panel::transport(4));
    rig.click(panel::pad(0));
    rig.draw();
    let slot = rig.feedback.borrow();
    let shared = &slot.as_ref().unwrap().shared;
    assert!(shared.recording.load(Relaxed) && shared.playing.load(Relaxed));
}

#[test]
fn learning_asks_for_the_pads_and_escape_ends_it() {
    let mut rig = Rig::new();
    rig.click(panel::LEARN);
    assert!(rig.hub.lock().learn.is_some());
    rig.hub.midi(&[0x99, 82, 100]);
    assert_eq!(rig.hub.lock().layout.pad(9, 82, 0), Some(0));
    rig.draw();
    rig.app.on_key_down(Key::Escape, Modifiers::default());
    assert!(rig.hub.lock().learn.is_none());
}

#[test]
fn a_held_computer_key_strikes_once() {
    let mut rig = Rig::new();
    for _ in 0..5 {
        rig.app.on_key_down(Key::Char('s'), Modifiers::default());
    }
    assert_eq!(rig.hub.lock().pads[5].hits, 1);
    rig.app.on_key_up(Key::Char('s'), Modifiers::default());
    assert!(!rig.hub.lock().pads[5].down);
}

#[test]
fn the_pointer_moves_a_fader_only_without_the_unit() {
    let mut rig = Rig::new();
    let before = rig.hub.lock().faders[0];
    rig.hub.lock().device = Some("Akai MPD26".into());
    rig.click(panel::fader(0));
    assert_eq!(rig.hub.lock().faders[0], before);
    rig.hub.lock().device = None;
    rig.click(panel::fader(0));
    assert_ne!(rig.hub.lock().faders[0], before);
}

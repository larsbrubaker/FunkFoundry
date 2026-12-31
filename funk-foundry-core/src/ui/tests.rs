//! Drives the interface as the shell does, on the software renderer.

use super::*;
use crate::library::TestFolder;
use crate::song::{Note, Snap, SNAPS, STEP};
use crate::synth::{channel, Engine};
use crate::Layout;
use agg_gui::{Framebuffer, GfxCtx, Modifiers};
use std::sync::atomic::AtomicU32;

const SIZE: (u32, u32) = (1440, 900);

struct Rig {
    hub: Hub,
    feedback: FeedbackSlot,
    app: App,
    engine: Engine,
    frame: Framebuffer,
    library: Library,
    /// Where the save dialog says to go; None cancels it.
    answer: Rc<RefCell<Option<std::path::PathBuf>>>,
    asked: Rc<RefCell<Vec<(String, Format)>>>,
    /// What the open dialog gives; None cancels it.
    opened: Rc<RefCell<Option<desk::Opened>>>,
    _folder: TestFolder,
}

impl Rig {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = TestFolder::new(&format!("ui-{}", COUNT.fetch_add(1, Relaxed)));
        let library = Library::new(&folder.0);
        let hub = Hub::new(Layout::default());
        let (commands, engine, feedback) = channel(48_000.0);
        hub.lock().attach(commands, "test".into());
        let feedback = Rc::new(RefCell::new(Some(feedback)));
        let answer = Rc::new(RefCell::new(None));
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (reply, log) = (Rc::clone(&answer), Rc::clone(&asked));
        let save_as: SaveAs = Box::new(move |name, format| {
            log.borrow_mut().push((name.to_string(), format));
            let (sender, receiver) = std::sync::mpsc::channel();
            if let Some(path) = reply.borrow().clone() {
                sender.send(path).unwrap();
            }
            receiver
        });
        let opened: Rc<RefCell<Option<desk::Opened>>> = Rc::default();
        let chosen = Rc::clone(&opened);
        let open_sound: OpenSound = Box::new(move || {
            let (sender, receiver) = std::sync::mpsc::channel();
            if let Some(file) = chosen.borrow_mut().take() {
                sender.send(file).unwrap();
            }
            receiver
        });
        let dialogs = Dialogs {
            save_as,
            open_sound,
        };
        let app = build_app(hub.clone(), Rc::clone(&feedback), library.clone(), dialogs);
        let mut rig = Self {
            hub,
            feedback,
            app,
            engine,
            frame: Framebuffer::new(SIZE.0, SIZE.1),
            library,
            answer,
            asked,
            opened,
            _folder: folder,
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
        self.drag(area.center(), area.center(), Modifiers::default());
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64), modifiers: Modifiers) {
        self.app.on_mouse_move(from.0, from.1);
        self.app
            .on_mouse_down(from.0, from.1, MouseButton::Left, modifiers);
        if to != from {
            self.app.on_mouse_move(to.0, to.1);
        }
        self.app
            .on_mouse_up(to.0, to.1, MouseButton::Left, modifiers);
    }

    fn key(&mut self, key: Key) {
        self.app.on_key_down(key, Modifiers::default());
    }

    fn control(&mut self, c: char) {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        self.app.on_key_down(Key::Char(c), ctrl);
    }

    fn hint(&self) -> String {
        self.hub.lock().hint.clone().unwrap_or_default()
    }

    fn command(&mut self, c: char) {
        let meta = Modifiers {
            meta: true,
            ..Modifiers::default()
        };
        self.app.on_key_down(Key::Char(c), meta);
    }

    /// The shown clip's notes by time and pad.
    fn notes(&self) -> Vec<Note> {
        let mut notes = self.hub.lock().session.current().notes.clone();
        notes.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.pad.cmp(&b.pad)));
        notes
    }

    fn places(&self) -> Vec<(f64, u8)> {
        self.notes().iter().map(|n| (n.beat, n.pad)).collect()
    }
}

/// The middle of a grid cell of a two-bar clip.
fn cell(step: usize, row: usize) -> (f64, f64) {
    let width = edit::GRID.w / 32.0;
    let up = (15 - row) as f64 + 0.5;
    (
        edit::GRID.x + (step as f64 + 0.3) * width,
        edit::GRID.y + up * edit::ROW,
    )
}

const SHIFT: Modifiers = Modifiers {
    shift: true,
    ctrl: false,
    alt: false,
    meta: false,
};

impl Rig {
    fn arranging() -> Self {
        let mut rig = Self::new();
        rig.click(header::page(1));
        rig
    }

    fn click_at(&mut self, at: (f64, f64)) {
        self.drag(at, at, Modifiers::default());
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
    assert!(slot.as_ref().unwrap().shared.playing.load(Relaxed));
    assert_eq!(rig.notes().len(), 1);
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

#[test]
fn notes_are_drawn_moved_and_removed() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(4, 1));
    rig.click_at(cell(8, 0));
    assert_eq!(rig.places(), [(1.0, 1), (2.0, 0)]);
    rig.drag(cell(8, 0), cell(10, 3), Modifiers::default());
    assert_eq!(rig.places(), [(1.0, 1), (2.5, 3)]);
    rig.draw();
    let at = cell(4, 1);
    rig.app
        .on_mouse_down(at.0, at.1, MouseButton::Right, Modifiers::default());
    assert_eq!(rig.places(), [(2.5, 3)]);
    rig.click_at(cell(10, 3));
    rig.key(Key::Delete);
    assert!(rig.places().is_empty());
    // Each was one step.
    (0..2).for_each(|_| rig.command('z'));
    assert_eq!(rig.places(), [(1.0, 1), (2.5, 3)]);
    rig.command('z');
    assert_eq!(rig.places(), [(1.0, 1), (2.0, 0)]);
}

#[test]
fn a_tone_is_stretched_by_its_end() {
    let mut rig = Rig::arranging();
    rig.hub.lock().bank = 2;
    rig.draw();
    rig.drag(cell(0, 5), cell(3, 5), Modifiers::default());
    assert_eq!(rig.notes()[0].length, 4.0 * STEP);
    let end = edit::note_area(
        &rig.notes()[0],
        rig.hub.lock().session.current(),
        Snap::SIXTEENTH,
    );
    let end = (end.x + end.w - 2.0, end.center().1);
    rig.drag(
        end,
        (end.0 - edit::GRID.w / 16.0, end.1),
        Modifiers::default(),
    );
    assert_eq!(rig.notes()[0].length, 2.0 * STEP);
}

#[test]
fn a_frame_selects_and_the_selection_moves_together() {
    let mut rig = Rig::arranging();
    for (step, row) in [(0, 0), (2, 4), (20, 8)] {
        rig.click_at(cell(step, row));
    }
    let (left, bottom) = cell(0, 0);
    let (right, top) = cell(5, 6);
    rig.click(header::clip(Page::Arrange, 0));
    rig.drag((right, top), (left, bottom), SHIFT);
    rig.key(Key::ArrowRight);
    rig.key(Key::ArrowUp);
    assert_eq!(rig.places(), [(0.25, 1), (0.75, 5), (5.0, 8)]);
    // Against the edge they stop together.
    (0..5).for_each(|_| rig.key(Key::ArrowLeft));
    assert_eq!(rig.places(), [(0.0, 1), (0.5, 5), (5.0, 8)]);
    rig.command('d');
    assert_eq!(rig.places().len(), 5);
    assert!(rig.places().contains(&(1.5, 5)));
}

#[test]
fn a_moved_note_replaces_the_one_it_lands_on() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click_at(cell(4, 0));
    rig.drag(cell(0, 0), cell(4, 0), Modifiers::default());
    assert_eq!(rig.places(), [(1.0, 0)]);
}

#[test]
fn the_lane_under_the_grid_sets_how_hard() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(4, 1));
    let lane = edit::VELOCITY;
    let x = edit::GRID.x + edit::GRID.w / 8.0 + 3.0;
    rig.drag(
        (x, lane.y + 40.0),
        (x, lane.y + lane.h * 0.25),
        Modifiers::default(),
    );
    assert!(
        rig.notes()[0].velocity.abs_diff(95) <= 1,
        "{:?}",
        rig.notes()
    );
}

#[test]
fn a_song_is_built_and_played_from_the_screen() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click(arrange::ADD);
    rig.click(header::clip(Page::Arrange, 1));
    rig.click(arrange::ADD);
    rig.click(arrange::longer(arrange::section(1), true));
    rig.click(arrange::mute(arrange::section(0), 2));
    rig.drag(
        (arrange::section(0).x + 40.0, arrange::section(0).y + 10.0),
        arrange::section(1).center(),
        Modifiers::default(),
    );
    let song = rig.hub.lock().session.project.song.clone();
    assert_eq!(song.iter().map(|s| s.clip).collect::<Vec<_>>(), [1, 0]);
    assert_eq!((song[0].bars, song[1].bars), (4, 2));
    assert!(song[1].mutes[2]);
    rig.hub.lock().session.section = 0;
    rig.hub.lock().set_song_mode(true);
    rig.key(Key::Char(' '));
    rig.draw();
    assert!(rig.hub.lock().playing());
}

#[test]
fn a_song_is_named_saved_and_opened_again() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click(header::SONG_NAME);
    (0..20).for_each(|_| rig.key(Key::Backspace));
    // Letters that would otherwise play pads.
    "Zed 1".chars().for_each(|c| rig.key(Key::Char(c)));
    rig.key(Key::Enter);
    assert_eq!(rig.notes().len(), 1);
    rig.hub.save(&rig.library, true);
    assert_eq!(rig.library.songs(), ["Zed 1"]);
    rig.click(header::SONGS);
    rig.click(header::NEW_SONG);
    assert!(rig.notes().is_empty());
    rig.click(header::SONGS);
    rig.draw();
    rig.click(header::listed(0));
    assert_eq!(rig.hub.lock().session.project.name, "Zed 1");
    assert_eq!(rig.notes().len(), 1);
}

impl Rig {
    fn wait_for(&mut self, hint: &str) {
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(20));
            self.draw();
            if self.hint().starts_with(hint) {
                return;
            }
        }
        panic!("{hint}: {}", self.hint());
    }
}

#[test]
fn an_exported_clip_is_a_file_that_can_be_heard() {
    let mut rig = Rig::arranging();
    rig.click(header::EXPORT);
    assert!(rig.hint().starts_with("There is nothing"));
    rig.click_at(cell(0, 0));
    rig.click(header::EXPORT);
    rig.picture("export");
    // Chosen, then cancelled in the dialog.
    rig.click(export::choice(Format::Wav));
    rig.draw();
    assert_eq!(
        rig.asked.borrow()[0],
        ("Untitled Clip 1".into(), Format::Wav)
    );

    let folder = rig._folder.0.clone();
    rig.answer.replace(Some(folder.join("mine.wav")));
    rig.click(header::EXPORT);
    rig.click(export::choice(Format::Wav));
    rig.wait_for("Saved mine.wav");
    let bytes = std::fs::read(folder.join("mine.wav")).unwrap();
    let (_, sound) = crate::wav::read(&bytes).unwrap();
    assert!(sound.iter().any(|f| f[0].abs() > 0.1));

    // The ending always tells what the file is.
    rig.answer.replace(Some(folder.join("mine.v2")));
    rig.click(header::EXPORT);
    rig.click(export::choice(Format::Mp3));
    rig.wait_for("Saved mine.v2.mp3");
    let read = rump3::decode_all(&std::fs::read(folder.join("mine.v2.mp3")).unwrap()).unwrap();
    assert_eq!(read.samples.len(), sound.len() * 2, "as long as the WAV");
}

#[test]
fn the_demo_is_drawn() {
    let mut rig = Rig::new();
    rig.click(header::SONGS);
    rig.draw();
    rig.click(header::DEMO);
    rig.draw();
    assert_eq!(rig.hub.lock().session.project.name, "Demo");
}

#[test]
fn pads_launch_clips_when_asked() {
    let mut rig = Rig::new();
    rig.click(panel::LAUNCH);
    rig.hub.midi(&[0x90, 36 + 2, 100]);
    rig.draw();
    let state = rig.hub.lock();
    assert!(state.playing() && state.session.clip == 2);
    assert!(state.session.project.is_empty());
}

#[test]
fn tab_turns_the_page() {
    let mut rig = Rig::new();
    let cell = edit::GRID.center();
    rig.key(Key::Tab);
    rig.click_at(cell);
    assert_eq!(rig.notes().len(), 1);
    rig.key(Key::Tab);
    rig.click_at(header::clip(Page::Play, 1).center());
    assert_eq!(rig.hub.lock().session.clip, 1);
}

#[test]
fn notes_are_copied_after_themselves_and_into_another_clip() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click_at(cell(2, 3));
    rig.command('v');
    assert!(rig.hint().starts_with("Nothing is copied"));
    rig.command('a');
    rig.control('c');
    assert!(rig.hint().starts_with("Copied 2 notes"));
    rig.control('v');
    // As some systems report Ctrl+V.
    rig.control('\u{16}');
    let expected = [(0.0, 0), (0.5, 3), (1.0, 0), (1.5, 3), (2.0, 0), (2.5, 3)];
    assert_eq!(rig.places(), expected);
    rig.click(header::clip(Page::Arrange, 4));
    rig.command('v');
    assert_eq!(rig.places(), expected[..2]);
    rig.command('z');
    assert!(rig.places().is_empty());
}

#[test]
fn cut_notes_come_back_where_they_were() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(4, 2));
    rig.command('x');
    assert!(rig.places().is_empty());
    rig.command('v');
    assert_eq!(rig.places(), [(1.0, 2)]);
}

#[test]
fn clips_and_sections_are_copied_too() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click(header::clip(Page::Arrange, 0));
    rig.command('c');
    rig.click(header::clip(Page::Arrange, 2));
    rig.command('v');
    assert_eq!(rig.hub.lock().session.clip, 2);
    assert_eq!(rig.places(), [(0.0, 0)]);
    rig.click(arrange::ADD);
    rig.click(header::clip(Page::Arrange, 0));
    rig.click(arrange::ADD);
    rig.click_at((arrange::section(0).x + 40.0, arrange::section(0).y + 8.0));
    rig.command('c');
    rig.command('v');
    let order = |rig: &Rig| -> Vec<usize> {
        let state = rig.hub.lock();
        state.session.project.song.iter().map(|s| s.clip).collect()
    };
    assert_eq!(order(&rig), [2, 2, 0]);
    rig.key(Key::Delete);
    assert_eq!(order(&rig), [2, 0]);
    assert_eq!(rig.places(), [(0.0, 0)], "the notes are left alone");
}

#[test]
fn an_empty_song_explains_itself_and_can_be_filled_at_once() {
    let mut rig = Rig::arranging();
    let song = arrange::mode(1);
    rig.click(song);
    assert!(rig.hint().contains("record a clip"));
    rig.click_at(cell(0, 0));
    rig.click(song);
    assert!(rig.hint().contains("ADD THIS CLIP"));
    rig.key(Key::Char(' '));
    assert!(!rig.hub.lock().playing() && rig.hint().contains("ADD THIS CLIP"));
    rig.click(arrange::ADD_ALL);
    assert_eq!(rig.hub.lock().session.project.song.len(), 1);
    rig.key(Key::Char(' '));
    rig.draw();
    assert!(rig.hub.lock().playing());
}

/// Set FUNK_FOUNDRY_TEST_PICTURES to a folder to look at what this draws.
#[test]
fn a_dragged_section_leaves_room_where_it_will_land() {
    let mut rig = Rig::arranging();
    rig.picture("empty");
    rig.click_at(cell(0, 0));
    rig.click(arrange::mode(1));
    rig.picture("asked");
    for i in 0..5 {
        rig.click(header::clip(Page::Arrange, i));
        rig.click(arrange::ADD);
    }
    let settle = |rig: &mut Rig| {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(16));
            rig.draw();
        }
    };
    settle(&mut rig);
    let spot = |i: usize| {
        let a = arrange::section(i);
        (a.x + 95.0, a.y + 50.0)
    };
    let gap = |rig: &Rig, i: usize| rig.pixel(spot(i));
    let filled = gap(&rig, 3);
    let from = (arrange::section(0).x + 40.0, arrange::section(0).y + 10.0);
    let to = (arrange::section(3).x + 40.0, arrange::section(3).y - 40.0);
    rig.app.on_mouse_move(from.0, from.1);
    rig.app
        .on_mouse_down(from.0, from.1, MouseButton::Left, Modifiers::default());
    rig.app.on_mouse_move(to.0, to.1);
    settle(&mut rig);
    rig.picture("dragged");
    assert_eq!(gap(&rig, 0), filled, "another has moved up");
    rig.app
        .on_mouse_up(to.0, to.1, MouseButton::Left, Modifiers::default());
    let song = rig.hub.lock().session.project.song.clone();
    assert_eq!(
        song.iter().map(|s| s.clip).collect::<Vec<_>>(),
        [1, 2, 3, 0, 4]
    );
}

impl Rig {
    fn picture(&mut self, name: &str) {
        self.draw();
        if let Some(folder) = std::env::var_os("FUNK_FOUNDRY_TEST_PICTURES") {
            let rows = self.frame.pixels().chunks(SIZE.0 as usize * 4).rev();
            let top_down: Vec<u8> = rows.flatten().copied().collect();
            let png = agg_gui::screenshot::encode_png_rgba(&top_down, SIZE.0, SIZE.1).unwrap();
            let path = std::path::Path::new(&folder).join(format!("{name}.png"));
            std::fs::write(path, png).unwrap();
        }
    }
}

#[test]
fn a_shorter_clip_says_its_notes_are_only_hidden() {
    let mut rig = Rig::arranging();
    rig.click_at(cell(0, 0));
    rig.click_at(cell(20, 3));
    rig.hub.lock().set_bars(1);
    assert_eq!(rig.places(), [(0.0, 0)]);
    assert!(rig.hint().contains("1 note is hidden") && rig.hint().contains("2 BARS"));
    rig.picture("hidden");
    rig.hub.lock().set_bars(2);
    assert_eq!(rig.places(), [(0.0, 0), (5.0, 3)]);
}

impl Rig {
    fn bpm(&self) -> f32 {
        self.hub.lock().session.project.bpm
    }
}

#[test]
fn clicking_the_tempo_opens_its_panel_and_dragging_it_does_not() {
    let mut rig = Rig::new();
    let (x, y) = stage::TEMPO.center();
    rig.drag((x, y), (x, y - 30.0), Modifiers::default());
    assert_eq!(rig.bpm(), 106.0);
    // Closed, so this is the pad under no panel.
    rig.click(panel::pad(0));
    assert_eq!(rig.hub.lock().pads[0].hits, 1);

    rig.drag((x, y), (x, y - 2.0), Modifiers::default());
    assert_eq!(rig.bpm(), 106.0, "a shaky click is still a click");
    rig.click(tempo::step(Page::Play, true));
    assert_eq!(rig.bpm(), 107.0);
    rig.picture("tempo");
    rig.click(panel::pad(0));
    assert_eq!(rig.hub.lock().pads[0].hits, 1, "only closes the panel");
    rig.click(panel::pad(0));
    assert_eq!(rig.hub.lock().pads[0].hits, 2);
}

#[test]
fn a_typed_tempo_counts_on_enter_and_strikes_no_pads() {
    let mut rig = Rig::arranging();
    rig.click(arrange::TEMPO);
    for c in "132".chars() {
        rig.key(Key::Char(c));
    }
    rig.picture("tempo-typed");
    assert_eq!(rig.bpm(), 96.0);
    rig.key(Key::Enter);
    assert_eq!(rig.bpm(), 132.0);
    assert!(rig.hub.lock().pads.iter().all(|p| p.hits == 0));
    rig.click(arrange::TEMPO);
    rig.key(Key::Char('7'));
    rig.key(Key::Escape);
    assert_eq!(rig.bpm(), 132.0);
}

#[test]
fn tapping_sets_the_tempo_by_button_and_by_key() {
    let mut rig = Rig::new();
    rig.click(stage::TEMPO);
    // Sleeps and clicks take long on a busy machine, so the tempo is held against the clock.
    let mut taps = Vec::new();
    for i in 0..4 {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(400));
        }
        let before = Instant::now();
        rig.click(tempo::tap(Page::Play));
        taps.push((before, Instant::now()));
    }
    let bpm = |time: Duration, beats: f32| 60.0 * beats / time.as_secs_f32();
    // A long wait between two starts a new count, from any of them on.
    let counts = || taps[..3].iter().zip([3.0, 2.0, 1.0]);
    let slow = counts().map(|(t, beats)| bpm(taps[3].1 - t.0, beats));
    let fast = counts().map(|(t, beats)| bpm(taps[3].0 - t.1, beats));
    let possible = slow.fold(f32::MAX, f32::min) - 1.0..=fast.fold(0.0, f32::max) + 1.0;
    assert!(possible.contains(&rig.bpm()), "{} {possible:?}", rig.bpm());
    rig.picture("tempo-tapped");
    rig.key(Key::Escape);

    rig.hub.lock().set_bpm(60.0);
    let start = Instant::now();
    // Held, so it is one tap however often it repeats.
    for _ in 0..3 {
        rig.key(Key::Char('t'));
        std::thread::sleep(Duration::from_millis(150));
    }
    assert_eq!(rig.bpm(), 60.0);
    rig.app.on_key_up(Key::Char('t'), Modifiers::default());
    rig.key(Key::Char('t'));
    let slowest = bpm(start.elapsed(), 1.0) - 1.0;
    assert!(rig.bpm() >= slowest, "{} {slowest}", rig.bpm());
}

#[test]
fn snap_is_chosen_from_its_panel() {
    let mut rig = Rig::new();
    rig.click(stage::QUANTIZE);
    rig.picture("snap");
    rig.click(snap::choice(Page::Play, 5));
    assert_eq!(rig.hub.lock().snap, Some(SNAPS[5]));
    rig.click(stage::QUANTIZE);
    rig.key(Key::Escape);
    assert_eq!(rig.hub.lock().snap, Some(SNAPS[5]));
    rig.click(stage::QUANTIZE);
    rig.click(snap::off(Page::Play));
    assert_eq!(rig.hub.lock().snap, None);
    rig.click(panel::pad(0));
    assert_eq!(rig.hub.lock().pads[0].hits, 1, "choosing closes it");
}

#[test]
fn notes_are_written_and_moved_on_the_chosen_grid() {
    let x = |beat: f64| edit::GRID.x + edit::GRID.w * beat / 8.0;
    let y = cell(0, 0).1;
    let mut rig = Rig::arranging();
    let choose = |rig: &mut Rig, i| {
        rig.click(arrange::SNAP);
        rig.click(snap::choice(Page::Arrange, i));
    };
    // Neighbours on the finest grid are notes of their own.
    choose(&mut rig, 3);
    rig.click_at((x(0.06), y));
    rig.click_at((x(0.19), y));
    assert_eq!(rig.places(), [(0.0, 0), (0.125, 0)]);
    choose(&mut rig, 5);
    rig.click_at((x(1.4), y));
    rig.click_at((x(1.7), y));
    let third = 1.0 / 3.0;
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} {b}");
    near(rig.places()[2].0, 1.0 + third);
    near(rig.places()[3].0, 1.0 + 2.0 * third);
    rig.key(Key::ArrowRight);
    near(rig.places()[3].0, 2.0);
    rig.click(arrange::SNAP);
    rig.picture("snap-triplets");
    rig.key(Key::Escape);
    // Dragged past the end, it stops on the last step.
    choose(&mut rig, 0);
    rig.drag((x(2.05), y), (x(12.0), y), Modifiers::default());
    near(rig.places()[3].0, 7.0);
}

#[test]
fn a_coarse_grid_does_not_stretch_a_short_note_by_itself() {
    let mut rig = Rig::arranging();
    rig.hub.lock().bank = 2;
    rig.click_at(cell(4, 0));
    rig.hub.lock().set_snap(Some(SNAPS[0]));
    let area = {
        let state = rig.hub.lock();
        edit::note_area(
            &state.session.current().notes[0],
            state.session.current(),
            SNAPS[0],
        )
    };
    let end = (area.x + area.w - 2.0, area.y + 5.0);
    rig.drag(end, (end.0 + 2.0, end.1), Modifiers::default());
    assert_eq!(rig.notes()[0].length, STEP);
}

/// A WAV of 0.2 s of silence, then 0.6 s of sound, then 0.2 s of silence.
fn clank() -> Vec<u8> {
    let folder = TestFolder::new("clank");
    let path = folder.0.join("clank.wav");
    std::fs::create_dir_all(&folder.0).unwrap();
    let mut writer = crate::wav::Writer::create(&path, 10_000).unwrap();
    for i in 0..10_000 {
        let on = (2000..8000).contains(&i) as u8 as f32;
        let s = (i as f32 * 0.3).sin() * 0.6 * on * (1.0 - i as f32 / 12_000.0);
        writer.push([s, s]).unwrap();
    }
    writer.flush().unwrap();
    std::fs::read(&path).unwrap()
}

#[test]
fn a_sound_is_loaded_trimmed_and_taken_back() {
    let mut rig = Rig::new();
    let sound = |rig: &Rig| rig.hub.lock().session.project.sound(0).cloned();
    rig.click(panel::pad(0));
    rig.draw();
    rig.click(panel::SOUND);
    // Cancelled: nothing changes.
    rig.click(sound::LOAD);
    rig.draw();
    assert_eq!(sound(&rig), None);
    *rig.opened.borrow_mut() = Some(("clank.wav".into(), Ok(clank())));
    rig.click(sound::LOAD);
    rig.draw();
    let loaded = sound(&rig).unwrap();
    assert!((loaded.start - 0.2).abs() < 0.01 && (loaded.end - 0.8).abs() < 0.01);
    rig.draw();
    rig.picture("sound");

    let at = |share: f64| (sound::WAVE.x + sound::WAVE.w * share, sound::WAVE.y + 60.0);
    rig.drag(at(0.78), at(0.5), Modifiers::default());
    let trimmed = sound(&rig).unwrap();
    assert!((trimmed.end - 0.5).abs() < 0.01, "{}", trimmed.end);
    assert_eq!(trimmed.start, loaded.start);
    rig.click(sound::HELD);
    assert!(sound(&rig).unwrap().held);
    let (x, y) = sound::LEVEL.center();
    rig.drag((x, y), (x, y - 100.0), Modifiers::default());
    assert!(sound(&rig).unwrap().level > trimmed.level * 1.9);

    rig.click(sound::KIT);
    assert_eq!(sound(&rig), None);
    rig.control('z');
    assert!(sound(&rig).unwrap().held, "undo brings it back");
    for _ in 0..4 {
        rig.control('z');
    }
    assert_eq!(sound(&rig), None);
}

#[test]
fn files_dropped_on_a_pad_fill_it_and_the_next() {
    let mut rig = Rig::new();
    let file = |name: &str, bytes: Vec<u8>| agg_gui::DroppedFileData::new(name, bytes);
    let (x, y) = panel::pad(6).center();
    let files = vec![file("a.wav", clank()), file("b.wav", clank())];
    rig.app.on_file_data_dropped(x, y, files);
    rig.draw();
    let pads: Vec<u8> = {
        let state = rig.hub.lock();
        state.session.project.sounds.iter().map(|s| s.pad).collect()
    };
    assert_eq!(pads, [6, 7]);
    rig.app
        .on_file_data_dropped(x, y, vec![file("c.txt", b"hello".to_vec())]);
    assert!(rig.hint().contains("c.txt cannot be loaded"));
    assert_eq!(rig.hub.lock().session.project.sounds.len(), 2);
    rig.app
        .on_file_data_dropped(1000.0, 850.0, vec![file("a.wav", clank())]);
    assert!(rig.hint().contains("Drop sounds on a pad"));
}

#[test]
fn what_was_played_without_rec_can_be_kept() {
    let mut rig = Rig::new();
    rig.click(stage::KEEP);
    assert!(rig.hint().contains("Nothing to keep yet"));
    rig.click(panel::pad(0));
    rig.draw();
    assert!(rig.notes().is_empty());
    rig.picture("keep");
    rig.click(stage::KEEP);
    assert_eq!(rig.places(), [(0.0, 0)]);
    rig.draw();
    assert!(rig.hub.lock().playing());
    // What is recorded is not offered again.
    rig.key(Key::Enter);
    rig.click(panel::pad(1));
    assert!(!rig.hub.lock().can_keep());
}

#[test]
fn a_recorded_knob_is_shown_and_forgotten_by_a_right_click() {
    let mut rig = Rig::new();
    rig.key(Key::Enter);
    rig.click(panel::pad(0));
    let turns = |rig: &Rig| rig.hub.lock().session.current().turns.len();
    for i in 0..12 {
        rig.engine.render(&mut vec![0.0; 24_000], 2);
        rig.hub.lock().set_knob(0, 0.1 + i as f32 * 0.07);
    }
    assert_eq!(turns(&rig), 13);
    rig.picture("knobs");
    // With the unit there its own knobs are turned, and the picture can still be clicked.
    rig.hub.lock().device = Some("MPD26".into());
    let (x, y) = panel::knob(0).center();
    let none = Modifiers::default();
    rig.app.on_mouse_down(x, y, MouseButton::Right, none);
    rig.app.on_mouse_up(x, y, MouseButton::Right, none);
    assert_eq!(turns(&rig), 0);
}

#[test]
fn rolls_and_looseness_have_their_controls() {
    let mut rig = Rig::new();
    rig.click(stage::ROLL);
    assert!(rig.hub.lock().rolling);
    rig.picture("roll");
    rig.key(Key::Char('n'));
    assert!(!rig.hub.lock().rolling);
    let mut rig = Rig::arranging();
    let (x, y) = arrange::LOOSE.center();
    rig.drag((x, y), (x, y - 80.0), Modifiers::default());
    assert_eq!(rig.hub.lock().session.project.loose, 40.0);
    rig.picture("loose");
}

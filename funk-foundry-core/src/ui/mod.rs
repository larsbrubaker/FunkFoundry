//! The interface: one widget that draws a fixed page scaled to the window ([`pen`]). One page is
//! for playing, with the unit on the left ([`panel`]) and the sound on the right ([`stage`]); the
//! other for writing clips and songs ([`arrange`], [`edit`]). [`header`] is on both, and [`desk`]
//! deals with files.
//!
//! It takes the hub's lock only to copy what it draws ([`View`]), since the MIDI thread waits on
//! the same lock and a pad hit must not wait for a frame. It draws on while anything moves or
//! sounds, and then stops until a message or the pointer wakes it.

mod arrange;
mod copy;
mod desk;
mod edit;
mod export;
mod header;
mod motion;
mod panel;
mod pen;
mod slide;
mod snap;
mod sound;
mod stage;
mod tempo;

use crate::hub::{Hub, PadState, State};
use crate::layout::{Control, Learn, TRANSPORT};
use crate::library::Library;
use crate::mixdown::Format;
use crate::session::Session;
use crate::song::{Clip, Project, Snap, CLIPS, KNOBS};
use crate::synth::Feedback;
use agg_gui::event::current_click_count;
use agg_gui::{
    App, Color, DrawCtx, Event, EventResult, Key, Modifiers, MouseButton, Point, Rect, Size,
    Visuals, Widget,
};
pub use desk::{read_sound, Dialogs, OpenSound, Opened, SaveAs};

use copy::{remove_section, Copier, Focus};
use desk::{Desk, Naming};
use edit::Editor;
use motion::Motion;
use pen::{Area, Fit, Fonts, Pen};
use slide::Slide;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use tempo::TempoPanel;
use web_time::{Duration, Instant};

/// Where the interface looks for the engine's news. The shell puts a new one here when it has to
/// reopen the audio device, which starts a new engine.
pub type FeedbackSlot = Rc<RefCell<Option<Feedback>>>;

const FOCUS: agg_gui::focus::FocusId = 0xBEA7;
const LOG_SHOWN: usize = 5;
/// How far the pointer may stray in a click.
const CLICK_SLOP: f64 = 3.0;
/// Seconds a moved control stays lit.
const FRESH: f32 = 1.4;
/// The computer keys that stand in for pads 1 to 16, laid out as the pads are.
const KEYS: &str = "zxcvasdfqwer1234";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Play,
    Arrange,
}

/// A panel that is open over the page. The tempo's keeps its own state.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Popup {
    Snap,
    Export,
    Sound,
}

/// Anything the pointer can act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Control(Control),
    Bank(usize),
    Kit(usize),
    /// Dragged to change the tempo, clicked to open its panel.
    Tempo,
    CloseTempo,
    Tap,
    /// One faster or slower.
    TempoStep(bool),
    /// Twice or half as fast.
    TempoTimes(bool),
    /// Opens the choice of grids.
    Quantize,
    Snap(Option<Snap>),
    ClosePopup,
    /// Opens the panel for a pad's own sound.
    PadSound,
    /// Puts what was just played into a clip.
    Keep,
    LoadSound,
    HearSound,
    KitSound,
    /// Dragged up and down.
    SoundLevel,
    SoundHeld,
    /// The picture of the sound, whose ends are dragged.
    Trim,
    Click,
    Undo,
    Clear,
    Learn,
    Skip,
    Page(Page),
    SongName,
    /// Opens and closes the list of songs.
    Songs,
    NewSong,
    Demo,
    OpenSong(usize),
    Tape,
    /// Opens the choice of files.
    Export,
    ExportAs(Format),
    Clip(usize),
    /// Whether PLAY plays the song.
    SongMode(bool),
    Swing,
    Loose,
    Roll,
    Bars(usize),
    CopyClip,
    /// A row's name, 0 to 15.
    Label(usize),
    Grid,
    Velocity,
    AddSection,
    AddAll,
    Section(usize),
    RemoveSection(usize),
    /// Makes a section longer or shorter, by its clip's length.
    Longer(usize, bool),
    AutoLength,
    /// Whether the pads start clips.
    Launching,
    Mute(usize, usize),
    /// Takes the press so that nothing under it does.
    Nothing,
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
    page: Page,
    project: Project,
    /// The clip shown, and the one that sounds.
    clip: usize,
    playing_clip: usize,
    song_mode: bool,
    auto_length: bool,
    launching: bool,
    /// Banks dropped out while launching.
    mutes: [bool; 4],
    song_playing: bool,
    section: usize,
    playing_section: usize,
    playing_rounds: usize,
    /// 1 when an empty song was just asked to play, falling to 0.
    song_wanted: f32,
    songs: Option<(Vec<String>, usize)>,
    naming: Option<(Naming, String)>,
    tempo: Option<tempo::Shown>,
    taping: bool,
    exporting: bool,
    unsaved: bool,
    snap: Option<Snap>,
    popup: Option<Popup>,
    can_keep: bool,
    /// The pad whose sound is being worked on.
    sound_pad: usize,
    click: bool,
    rolling: bool,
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
            page: Page::Play,
            project: state.session.project.clone(),
            clip: state.session.clip,
            playing_clip: state.session.clip,
            song_mode: state.session.song_mode,
            auto_length: state.session.auto_length,
            launching: state.launching,
            mutes: state.mutes,
            song_playing: false,
            section: state.session.section,
            playing_section: 0,
            playing_rounds: 0,
            song_wanted: state
                .song_wanted
                .map_or(0.0, |at| (1.0 - at.elapsed().as_secs_f32() / 4.0).max(0.0)),
            songs: None,
            naming: None,
            tempo: None,
            taping: false,
            exporting: false,
            unsaved: state.session.unsaved(),
            snap: state.snap,
            popup: None,
            can_keep: state.can_keep(),
            sound_pad: 0,
            click: state.click,
            rolling: state.rolling,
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
            recording: state.recording || state.performing(),
            beat: 0.0,
            peak: 0.0,
            voices: 0,
            time: 0.0,
        }
    }

    fn shown_clip(&self) -> &Clip {
        &self.project.clips[self.clip]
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
                    format!("K{} {}", i + 1, KNOBS[i]),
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
    /// Whether it went far enough not to be a click.
    moved: bool,
}

pub struct Studio {
    bounds: Rect,
    children: Vec<Box<dyn Widget>>,
    hub: Hub,
    feedback: FeedbackSlot,
    fonts: Fonts,
    motion: Motion,
    page: Page,
    editor: Editor,
    desk: Desk,
    tempo: TempoPanel,
    popup: Option<Popup>,
    outline: sound::Outline,
    /// Whether the end of the sound is being dragged, not its start.
    trim_end: bool,
    seen_hits: [u64; 64],
    last_pad: Option<usize>,
    slide: Slide,
    copier: Copier,
    hover: Option<Target>,
    drag: Option<Drag>,
    /// Pads held by computer keys, with the pad each struck: the bank may change meanwhile.
    keys: Vec<(char, usize)>,
    started: Instant,
    drawn: Instant,
}

/// Builds the interface over `hub`, with songs and recordings in `library`. `dialogs` asks for
/// files.
pub fn build_app(hub: Hub, feedback: FeedbackSlot, library: Library, dialogs: Dialogs) -> App {
    agg_gui::set_visuals(Visuals::dark());
    agg_gui::focus::request_focus(FOCUS);
    let now = Instant::now();
    let desk = Desk::new(hub.clone(), library, dialogs);
    App::new(Box::new(Studio {
        bounds: Rect::default(),
        children: Vec::new(),
        hub,
        feedback,
        fonts: Fonts::load(),
        motion: Motion::new(),
        page: Page::Play,
        editor: Editor::default(),
        desk,
        tempo: TempoPanel::default(),
        popup: None,
        outline: sound::Outline::default(),
        trim_end: false,
        seen_hits: [0; 64],
        last_pad: None,
        slide: Slide::default(),
        copier: Copier::new(),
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
        if self.tempo.open {
            return Some(tempo::target(at, self.page));
        }
        match self.popup {
            Some(Popup::Snap) => return Some(snap::target(at, self.page)),
            Some(Popup::Export) => return Some(export::target(at)),
            Some(Popup::Sound) => {
                return Some(match self.pad_at(at) {
                    Some(pad) => Target::Control(Control::Pad(pad)),
                    None => sound::target(at),
                });
            }
            None => {}
        }
        if let Some(target) = header::target(at, self.desk.songs.as_ref()) {
            return Some(target);
        }
        if let Some(i) = (0..CLIPS).find(|i| header::clip(self.page, *i).contains(at)) {
            return Some(Target::Clip(i));
        }
        if self.page == Page::Arrange {
            let sections = self.hub.lock().session.project.song.len();
            return arrange::target(at, sections);
        }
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
            .or_else(|| one(stage::KEEP, Target::Keep))
            .or_else(|| one(stage::ROLL, Target::Roll))
            .or_else(|| one(stage::UNDO, Target::Undo))
            .or_else(|| one(stage::CLEAR, Target::Clear))
            .or_else(|| one(panel::LAUNCH, Target::Launching).filter(|_| !learning))
            .or_else(|| one(panel::SOUND, Target::PadSound).filter(|_| !learning))
            .or_else(|| one(panel::LEARN, Target::Learn))
            .or_else(|| one(panel::SKIP, Target::Skip).filter(|_| learning))
    }

    /// The pad under a point of the page.
    fn pad_at(&self, at: (f64, f64)) -> Option<usize> {
        let i = (0..16).find(|i| panel::pad(*i).contains(at))?;
        (self.page == Page::Play).then(|| self.hub.lock().bank * 16 + i)
    }

    /// The pad whose sound the panel is for: the one hit last.
    fn sound_pad(&self) -> usize {
        self.last_pad.unwrap_or_else(|| self.hub.lock().bank * 16)
    }

    fn press_sound(&mut self, target: Target, x: f64) -> bool {
        let pad = self.sound_pad();
        let mut state = self.hub.lock();
        match target {
            Target::PadSound => self.popup = Some(Popup::Sound),
            Target::HearSound => state.audition(pad, 100),
            Target::KitSound => state.set_sound(pad, None),
            Target::SoundHeld => {
                state.session.checkpoint();
                state.change_sound(pad, |s| s.held = !s.held);
            }
            Target::Trim => {
                state.session.checkpoint();
                let sound = state.session.project.sound(pad);
                self.trim_end = sound.is_some_and(|s| sound::nearer_end(s, x));
                sound::trim(&mut state, pad, self.trim_end, x);
            }
            Target::SoundLevel => state.session.checkpoint(),
            Target::LoadSound => {
                drop(state);
                self.desk.load_sound(pad);
            }
            _ => return false,
        }
        true
    }

    /// Files let go over the window: sounds for the pad there and those after it.
    fn dropped(&mut self, at: (f64, f64), files: Vec<(String, Result<Vec<u8>, String>)>) {
        let Some(pad) = self.pad_at(at) else {
            self.hub.lock().hint =
                Some("Drop sounds on a pad, on the PLAY page, to play them there".into());
            return;
        };
        let last = pad / 16 * 16 + 16;
        for (pad, (name, bytes)) in (pad..last).zip(files) {
            self.desk.give_sound(pad, &name, bytes);
            self.last_pad = Some(pad);
        }
        self.popup = Some(Popup::Sound);
    }

    /// Presses that have to do with files, which take the hub's lock themselves.
    fn press_desk(&mut self, target: Target) -> bool {
        let desk = &mut self.desk;
        let twice = current_click_count() == 2;
        match target {
            Target::Page(page) => self.page = page,
            Target::SongName => desk.start_naming(Naming::Song),
            Target::Clip(i) if twice => desk.start_naming(Naming::Clip(i)),
            Target::Songs => desk.toggle_songs(),
            Target::NewSong => desk.new_song(),
            Target::Demo => {
                desk.open_demo();
                self.page = Page::Arrange;
            }
            Target::OpenSong(i) => {
                let name = desk.songs.as_ref().and_then(|(names, _)| names.get(i));
                if let Some(name) = name.cloned() {
                    desk.open(&name);
                }
            }
            Target::Tape => desk.toggle_tape(self.feedback.borrow_mut().as_mut()),
            Target::Export => {
                self.popup = desk.can_export().then_some(Popup::Export);
            }
            Target::ExportAs(format) => {
                self.popup = None;
                desk.export(format);
            }
            Target::Nothing => {}
            _ => return false,
        }
        true
    }

    fn press(&mut self, target: Target, at: (f64, f64), shift: bool) {
        self.desk.finish_naming();
        self.hub.lock().hint = None;
        self.copier.focus = match target {
            Target::Grid | Target::Velocity | Target::Label(_) => Focus::Notes,
            Target::Clip(_) => Focus::Clip,
            Target::AddSection
            | Target::AddAll
            | Target::Section(_)
            | Target::Longer(..)
            | Target::Mute(..) => Focus::Section,
            _ => self.copier.focus,
        };
        if self.press_desk(target) {
            return;
        }
        if self.press_sound(target, at.0) {
            let pad = self.sound_pad();
            let state = self.hub.lock();
            let level = state.session.project.sound(pad).map_or(1.0, |s| s.level);
            self.drag = Some(Drag {
                target,
                from: at.1,
                value: level,
                moved: false,
            });
            return;
        }
        let mut state = self.hub.lock();
        if self.tempo.press(&mut state, target, shift) {
            return;
        }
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
            Target::Tempo => value = state.session.project.bpm,
            Target::Swing => value = state.session.project.swing,
            Target::Loose => value = state.session.project.loose,
            Target::Roll => {
                let on = !state.rolling;
                state.set_rolling(on);
            }
            Target::Quantize => self.popup = Some(Popup::Snap),
            Target::Snap(snap) => {
                state.set_snap(snap);
                self.popup = None;
            }
            Target::ClosePopup => self.popup = None,
            Target::Click => {
                let on = !state.click;
                state.set_click(on);
            }
            Target::Undo => state.transport(crate::midi::Transport::Rewind),
            Target::Clear => state.edit(Session::clear_clip),
            Target::Clip(i) if state.launching => state.launch(i),
            Target::Clip(i) => state.select_clip(i),
            Target::SongMode(on) => state.set_song_mode(on),
            Target::Bars(bars) => state.set_bars(bars),
            Target::CopyClip => {
                if state.edit(Session::copy_clip) {
                    let clip = state.session.clip;
                    state.select_clip(clip);
                } else {
                    state.hint = Some("There is no empty clip to copy into".into());
                }
            }
            Target::Label(i) => {
                let pad = state.bank * 16 + i;
                state.audition(pad, 100);
            }
            Target::Grid => self.editor.press_grid(&mut state, at, shift),
            Target::Velocity => self.editor.press_velocity(&mut state, at),
            Target::AddSection => {
                let clip = state.session.clip;
                if !state.edit(|s| s.add_section(clip)) {
                    state.hint = Some("The song is full: make its sections longer instead".into());
                }
            }
            Target::Section(i) => {
                self.slide.follow(state.session.project.song.len());
                self.slide.press(i, at);
                state.session.section = i;
                let clip = state.session.project.song[i].clip;
                // Heard only once the song stops; until then it is just shown.
                state.select_clip(clip);
            }
            Target::RemoveSection(i) => remove_section(&mut state, &mut self.slide, i),
            Target::AddAll => state.edit(Session::add_all_clips),
            Target::Longer(i, more) => state.edit(|s| {
                let clip = s.project.song[i].clip;
                let by = if shift { 1 } else { s.project.clips[clip].bars };
                s.change_section(i, |section| {
                    section.bars = if more {
                        section.bars + by
                    } else {
                        section.bars.saturating_sub(by)
                    };
                });
            }),
            Target::AutoLength => {
                state.session.auto_length = !state.session.auto_length;
                if state.session.auto_length {
                    state.hint = Some(
                        "Record into an empty clip and press REC again where it should end".into(),
                    );
                }
            }
            Target::Launching => {
                let on = !state.launching;
                state.set_launching(on);
                if on {
                    state.hint =
                        Some("Pads 1-8 start clips on the next bar, 9-12 drop banks out".into());
                }
            }
            Target::Mute(i, bank) => {
                state.edit(|s| s.change_section(i, |x| x.mutes[bank] = !x.mutes[bank]));
            }
            // Seen to by `press_desk`, `press_sound` and the tempo panel.
            Target::Keep => state.keep(),
            Target::PadSound
            | Target::LoadSound
            | Target::HearSound
            | Target::KitSound
            | Target::SoundLevel
            | Target::SoundHeld
            | Target::Trim => {}
            Target::CloseTempo
            | Target::Tap
            | Target::TempoStep(_)
            | Target::TempoTimes(_)
            | Target::Page(_)
            | Target::SongName
            | Target::Songs
            | Target::NewSong
            | Target::Demo
            | Target::OpenSong(_)
            | Target::Tape
            | Target::Export
            | Target::ExportAs(_)
            | Target::Nothing => {}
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
            moved: false,
        });
    }

    fn drag_to(&mut self, drag: Drag, at: (f64, f64)) {
        let y = at.1;
        let up = (drag.from - y) as f32;
        let sound_pad = self.sound_pad();
        let mut state = self.hub.lock();
        match drag.target {
            Target::Control(Control::Fader(i)) => state.set_fader(i, fader_value(y)),
            Target::Control(Control::Knob(i)) => state.set_knob(i, drag.value + up / 180.0),
            Target::Tempo if drag.moved => state.set_bpm((drag.value + up / 3.0).round()),
            Target::Swing => state.set_swing((drag.value + up / 6.0).round()),
            Target::Loose => state.set_loose((drag.value + up / 2.0).round()),
            Target::Grid | Target::Velocity => self.editor.drag_to(&mut state, at),
            Target::Section(_) => self.slide.drag(at),
            Target::Trim => sound::trim(&mut state, sound_pad, self.trim_end, at.0),
            Target::SoundLevel => {
                state.change_sound(sound_pad, |s| s.level = sound::level(drag.value, up));
            }
            _ => {}
        }
    }

    fn let_go(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let sound_pad = self.sound_pad();
        let mut state = self.hub.lock();
        match drag.target {
            Target::HearSound => state.silence(sound_pad),
            Target::Trim | Target::SoundLevel => {
                state.session.drop_idle_checkpoint();
                if drag.target == Target::Trim {
                    // Heard at once, to trim by ear.
                    state.audition(sound_pad, 100);
                    state.silence(sound_pad);
                }
            }
            Target::Control(Control::Pad(i)) => state.release(i),
            Target::Label(i) => (0..4).for_each(|bank| state.silence(bank * 16 + i)),
            Target::Tempo if !drag.moved => self.tempo.show(),
            Target::Grid | Target::Velocity => self.editor.let_go(&mut state),
            Target::Section(_) => {
                if let Some((from, to)) = self.slide.drop() {
                    state.move_section(from, to);
                }
            }
            _ => {}
        }
    }

    /// Keys while a name is being typed.
    fn type_key(&mut self, key: &Key) {
        match key {
            Key::Enter => self.desk.finish_naming(),
            Key::Escape => self.desk.naming = None,
            Key::Backspace => {
                if let Some((_, name)) = &mut self.desk.naming {
                    name.pop();
                }
            }
            Key::Char(c) => self.desk.type_name(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    /// Cmd or Ctrl with a letter.
    fn shortcut(&mut self, key: &Key, shift: bool) -> EventResult {
        let Key::Char(c) = key else {
            return EventResult::Ignored;
        };
        // Some systems report Ctrl with a letter as a control character.
        let c = match *c {
            '\u{1}'..='\u{1a}' => (*c as u8 + b'a' - 1) as char,
            c => c.to_ascii_lowercase(),
        };
        if self.desk.naming.is_some() {
            return EventResult::Consumed;
        }
        let mut state = self.hub.lock();
        // Halfway through a drag there is nothing settled to copy.
        let free = self.drag.is_none();
        match c {
            'c' | 'x' if free => {
                let (editor, slide) = (&mut self.editor, &mut self.slide);
                self.copier.copy(&mut state, editor, slide, c == 'x');
            }
            'v' if free => {
                let (editor, slide) = (&mut self.editor, &mut self.slide);
                self.copier.paste(&mut state, editor, slide);
            }
            'z' if !free => {}
            'z' if shift => state.redo(),
            'z' => state.undo(),
            's' => state.hint = Some("Songs save themselves as you work".into()),
            'a' if self.page == Page::Arrange => {
                self.editor.select_all(&state);
                self.copier.focus = Focus::Notes;
            }
            'd' if self.page == Page::Arrange => self.editor.duplicate(&mut state),
            _ => return EventResult::Ignored,
        }
        EventResult::Consumed
    }

    fn key_down(&mut self, key: &Key, modifiers: &Modifiers) -> EventResult {
        if modifiers.meta || modifiers.ctrl {
            return self.shortcut(key, modifiers.shift);
        }
        if self.desk.naming.is_some() {
            self.type_key(key);
            return EventResult::Consumed;
        }
        let writing = self.page == Page::Arrange;
        let mut state = self.hub.lock();
        if self.tempo.key(&mut state, key) {
            if self.tempo.open {
                self.desk.songs = None;
                self.popup = None;
            }
            return EventResult::Consumed;
        }
        match key {
            Key::Tab => {
                self.page = if writing { Page::Play } else { Page::Arrange };
                if self.popup == Some(Popup::Sound) {
                    self.popup = None;
                }
            }
            Key::Char(' ') => {
                let playing = state.playing();
                state.transport(if playing { TRANSPORT[2] } else { TRANSPORT[3] });
            }
            Key::Enter => state.transport(TRANSPORT[4]),
            Key::Backspace | Key::Delete if writing => {
                if self.drag.is_some() {
                } else if self.copier.focus == Focus::Section {
                    let i = state.session.section;
                    remove_section(&mut state, &mut self.slide, i);
                } else {
                    self.editor.remove(&mut state);
                }
            }
            Key::ArrowLeft if writing => self.editor.nudge(&mut state, -1.0, 0.0),
            Key::ArrowRight if writing => self.editor.nudge(&mut state, 1.0, 0.0),
            Key::ArrowUp if writing => self.editor.nudge(&mut state, 0.0, 1.0),
            Key::ArrowDown if writing => self.editor.nudge(&mut state, 0.0, -1.0),
            Key::Backspace => state.transport(TRANSPORT[0]),
            Key::Escape if self.popup.is_some() => self.popup = None,
            Key::Escape if self.desk.songs.is_some() => self.desk.songs = None,
            Key::Escape if state.learn.is_some() => state.learn = None,
            Key::Char('n' | 'N') => {
                let on = !state.rolling;
                state.set_rolling(on);
            }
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
        self.tempo.key_up(key);
        if let Key::Char(c) = key {
            let c = c.to_ascii_lowercase();
            if let Some(i) = self.keys.iter().position(|(held, _)| *held == c) {
                let (_, pad) = self.keys.swap_remove(i);
                self.hub.lock().release(pad);
            }
        }
    }

    fn draw_sparks(&self, pen: &mut Pen) {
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
    }

    /// Copies the state and moves everything on by the time since the last frame.
    fn update(&mut self) -> View {
        let now = Instant::now();
        // After a rest the first step is short, or a new ripple would be over before it is seen.
        let dt = (now - self.drawn).as_secs_f32().min(1.0 / 30.0);
        self.drawn = now;
        self.desk.poll(self.feedback.borrow_mut().as_mut());
        let mut view = {
            let mut state = self.hub.lock();
            state.collect_rolls();
            self.editor.follow(&state);
            self.slide.follow(state.session.project.song.len());
            View::copy(&state)
        };
        view.page = self.page;
        view.songs = self.desk.songs.clone();
        view.naming = self.desk.naming.clone();
        view.tempo = self.tempo.shown();
        view.popup = self.popup;
        view.taping = self.desk.taping();
        view.exporting = self.desk.exporting();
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
            self.motion
                .hear(std::iter::from_fn(|| feedback.scope.pop().ok()));
            view.playing = feedback.shared.playing.load(Relaxed);
            view.song_playing = view.playing && feedback.shared.song_mode.load(Relaxed);
            if view.playing {
                view.playing_clip = feedback.shared.clip.load(Relaxed) as usize;
                view.playing_section = feedback.shared.section.load(Relaxed) as usize;
                view.playing_rounds = feedback.shared.rounds.load(Relaxed) as usize;
                view.knobs = std::array::from_fn(|i| feedback.shared.knob(i));
            }
            view.voices = feedback.shared.voices.load(Relaxed);
            view.beat = feedback.shared.beat() as f32;
            view.peak = feedback.shared.peak();
        }
        view.last_pad = self.last_pad;
        view.sound_pad = self.sound_pad();
        self.motion.advance(dt);
        self.slide.advance(dt);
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
        header::draw(&mut pen, &view, self.hover);
        match self.page {
            Page::Play => {
                stage::draw(&mut pen, &view, &self.motion, self.hover);
                panel::draw(&mut pen, &view, &self.motion, self.hover);
                self.draw_sparks(&mut pen);
            }
            Page::Arrange => {
                arrange::draw(
                    &mut pen,
                    &view,
                    &self.motion,
                    &self.editor,
                    &self.slide,
                    self.hover,
                );
            }
        }
        header::draw_songs(&mut pen, &view, self.hover);
        tempo::draw(&mut pen, &view, self.hover);
        snap::draw(&mut pen, &view, self.hover);
        export::draw(&mut pen, &view, self.hover);
        sound::draw(&mut pen, &view, &mut self.outline, self.hover);
        pen.finish();

        let settling = view.last_control.is_some_and(|(_, age)| age < FRESH);
        let sounding = view.playing || view.voices > 0 || view.peak > 0.002;
        let sliding = self.page == Page::Arrange && self.slide.moving();
        let busy = view.taping
            || view.exporting
            || view.naming.is_some()
            || view.tempo.as_ref().is_some_and(tempo::Shown::moving)
            || view.song_wanted > 0.0
            || sliding;
        if sounding || settling || busy || view.learn.is_some() || self.motion.moving() {
            agg_gui::animation::request_draw();
        } else if view.unsaved {
            // The shell saves once the song has rested, which takes a frame.
            agg_gui::animation::request_draw_after(Duration::from_millis(700));
        }
    }

    fn on_event(&mut self, event: &Event) -> EventResult {
        let page = |p: &Point| self.fit().page(p.x, p.y);
        match event {
            Event::MouseMove { pos } => {
                let at = page(pos);
                if let Some(drag) = &mut self.drag {
                    drag.moved |= (at.1 - drag.from).abs() > CLICK_SLOP;
                    let drag = *drag;
                    self.drag_to(drag, at);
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
                modifiers,
            } => {
                let at = page(pos);
                match self.target(at) {
                    Some(target) => {
                        self.press(target, at, modifiers.shift);
                        EventResult::Consumed
                    }
                    None => {
                        self.desk.finish_naming();
                        EventResult::Consumed
                    }
                }
            }
            Event::MouseDown {
                pos,
                button: MouseButton::Right,
                ..
            } => {
                let at = page(pos);
                // Also when the unit, not its picture, is what turns the knob.
                let knob = (0..6).find(|i| panel::knob(*i).contains(at));
                if let (Some(i), Page::Play, None) = (knob, self.page, self.popup) {
                    self.hub.lock().forget_knob(i);
                    return EventResult::Consumed;
                }
                match self.target(at) {
                    Some(Target::Grid) if !self.editor.dragging() => {
                        self.editor.remove_at(&mut self.hub.lock(), at);
                    }
                    Some(Target::Control(Control::Pad(pad))) => {
                        self.last_pad = Some(pad);
                        self.popup = Some(Popup::Sound);
                    }
                    _ => {}
                }
                EventResult::Consumed
            }
            Event::MouseWheel { delta_y, .. } => match &mut self.desk.songs {
                Some((names, scroll)) => {
                    let end = names.len().saturating_sub(header::LISTED);
                    // At least a row, however finely a trackpad reports.
                    let rows = delta_y.abs().ceil().copysign(*delta_y);
                    *scroll = (*scroll as f64 - rows).clamp(0.0, end as f64) as usize;
                    EventResult::Consumed
                }
                None => EventResult::Ignored,
            },
            Event::TextInput { text } if self.desk.naming.is_some() => {
                self.desk.type_name(text);
                EventResult::Consumed
            }
            Event::MouseUp {
                button: MouseButton::Left,
                ..
            } => {
                self.let_go();
                EventResult::Consumed
            }
            Event::KeyDown { key, modifiers } => self.key_down(key, modifiers),
            Event::KeyUp { key, .. } => {
                self.key_up(key);
                EventResult::Consumed
            }
            Event::FileDropped { pos, paths } => {
                let files = paths.iter().map(|path| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    (name.into_owned(), desk::read_sound(path))
                });
                self.dropped(page(pos), files.collect());
                EventResult::Consumed
            }
            Event::FileDataDropped { pos, files } => {
                let files = files.iter().map(|f| (f.name.clone(), Ok(f.bytes.to_vec())));
                self.dropped(page(pos), files.collect());
                EventResult::Consumed
            }
            // Keys let go in another window are never reported.
            Event::FocusLost => {
                self.tempo.let_go();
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

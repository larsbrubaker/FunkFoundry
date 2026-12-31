//! # Funk Foundry for the desktop
//!
//! Opens the window (agg-gui-shell), listens to the MPD26 ([`ports`]) and plays the sound engine
//! ([`output`]). The learned pad map and the last knob and fader positions are kept in the user's
//! configuration folder; songs and recordings are in `Funk Foundry` in the user's music folder.
//!
//! `funk-foundry listen "Song"` (or a WAV file, and a PNG to draw to) reports on how it sounds, and
//! `funk-foundry songs` lists the songs; see [`report`].
//!
//! - `FUNK_FOUNDRY_MIDI=name` listens to the MIDI inputs whose name contains `name`, not "MPD26".
//! - `FUNK_FOUNDRY_MUTE=1` runs without sound reaching the speakers.
//! - `FUNK_FOUNDRY_KEYS=keys` types these keys at the start (tab turns the page, space plays).
//! - `FUNK_FOUNDRY_FOLDER=folder` keeps songs and recordings there.
//! - `FUNK_FOUNDRY_SCREENSHOT=out.png` draws 90 frames (or `FUNK_FOUNDRY_FRAMES`), saves the last, prints
//!   how long painting took and exits.

mod output;
mod ports;
mod report;
mod save_as;

use agg_gui::{App, Key, Modifiers, Size};
use agg_gui_shell::{run, Frame, ShellConfig, ShellControl, ShellError, ShellHost, WgpuGfxCtx};
use funk_foundry_core::song::Project;
use funk_foundry_core::ui::FeedbackSlot;
use funk_foundry_core::{build_app, Hub, Layout, Library, Positions};
use output::Output;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Host {
    hub: Hub,
    feedback: FeedbackSlot,
    output: Output,
    folder: Option<PathBuf>,
    library: Library,
    /// The time each frame took to paint, while a screenshot is being made.
    paints: Option<Vec<Duration>>,
}

impl ShellHost for Host {
    fn on_frame(&mut self, _app: &mut App, _frame: &Frame) {
        self.output.reopen_if_lost(&self.hub, &self.feedback);
        self.save(false);
    }

    fn paint(&mut self, app: &mut App, ctx: &mut WgpuGfxCtx, frame: &Frame) {
        let start = Instant::now();
        agg_gui_shell::default_paint(app, ctx, frame);
        if let Some(paints) = &mut self.paints {
            paints.push(start.elapsed());
        }
    }

    fn on_exit(&mut self, _app: &mut App) {
        // Even a control still moving a moment ago.
        self.hub.lock().last_control = None;
        self.save(true);
        // Finishes a recording under way.
        self.feedback.borrow_mut().take();
        if let Some(paints) = self.paints.as_mut().filter(|p| !p.is_empty()) {
            paints.sort();
            let at = |share: f64| paints[((paints.len() - 1) as f64 * share) as usize];
            println!(
                "paint: median {:.1?}, 95% {:.1?}, worst {:.1?}",
                at(0.5),
                at(0.95),
                at(1.0)
            );
        }
    }

    fn on_idle(&mut self, _app: &mut App, _control: &mut ShellControl<'_>) {
        self.output.reopen_if_lost(&self.hub, &self.feedback);
        self.save(false);
    }
}

const MAP: &str = "mpd26.json";
const POSITIONS: &str = "positions.json";

impl Host {
    /// Writes what changed. Little enough, and seldom enough, to do on the interface's thread.
    fn save(&mut self, now: bool) {
        self.hub.save(&self.library, now);
        let (layout, positions) = {
            let mut state = self.hub.lock();
            (state.take_changed_layout(), state.take_settled_positions())
        };
        let files = [
            (MAP, layout.map(|l| l.to_json())),
            (
                POSITIONS,
                positions.and_then(|p| serde_json::to_string(&p).ok()),
            ),
        ];
        for (name, text) in files {
            let (Some(text), Some(folder)) = (text, &self.folder) else {
                continue;
            };
            let written = std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(folder.join(name), text));
            if let Err(error) = written {
                self.hub.lock().hint = Some(format!("{name} was not saved: {error}"));
            }
        }
    }
}

fn library() -> Library {
    let folder = std::env::var_os("FUNK_FOUNDRY_FOLDER")
        .map(PathBuf::from)
        .or_else(|| dirs::audio_dir().map(|music| music.join("Funk Foundry")))
        .or_else(|| dirs::home_dir().map(|home| home.join("Funk Foundry")));
    Library::new(&folder.unwrap_or_else(|| PathBuf::from("Funk Foundry")))
}

fn main() -> Result<(), ShellError> {
    let library = library();
    if report::run(&library, std::env::args().skip(1).collect()) {
        return Ok(());
    }
    let folder = dirs::config_dir().map(|folder| folder.join("Funk Foundry"));
    let read = |name| std::fs::read_to_string(folder.as_ref()?.join(name)).ok();
    let hub = Hub::new(
        read(MAP)
            .and_then(|json| Layout::from_json(&json))
            .unwrap_or_default(),
    );
    let positions = read(POSITIONS).and_then(|json| serde_json::from_str::<Positions>(&json).ok());
    if let Some(positions) = positions {
        hub.lock().restore(positions);
    }
    // The song worked on last; one that cannot be read is left alone and a new one begun.
    let latest = library.songs().into_iter().next();
    let project = match latest.map(|name| (library.open(&name), name)) {
        Some((Ok(project), _)) => project,
        Some((Err(problem), name)) => {
            hub.lock().hint = Some(format!("\"{name}\" cannot be opened: {problem}"));
            Project::new(&library.free_name("New song"))
        }
        None => Project::new(&library.free_name("New song")),
    };
    hub.lock().open(project);
    let feedback = FeedbackSlot::default();

    let mut config = ShellConfig::new("Funk Foundry")
        .with_logical_size(1440.0, 900.0)
        .with_min_logical_size(720.0, 450.0);
    let mut paints = None;
    if let Ok(path) = std::env::var("FUNK_FOUNDRY_SCREENSHOT") {
        let frames = std::env::var("FUNK_FOUNDRY_FRAMES")
            .ok()
            .and_then(|n| n.parse().ok());
        config = config.with_screenshot(path, frames.unwrap_or(90));
        paints = Some(Vec::new());
    }
    // Made on the main thread: see `ports` for why.
    ports::listen(hub.clone());
    let output = Output::open(&hub, &feedback);
    run(config, move |_init| {
        let save_as = save_as::dialog(library.clone(), folder.clone());
        let mut app = build_app(hub.clone(), feedback.clone(), library.clone(), save_as);
        // Keys go to the widget that has the focus, which it gets in the first layout.
        app.layout(Size::new(1440.0, 900.0));
        for key in std::env::var("FUNK_FOUNDRY_KEYS")
            .unwrap_or_default()
            .chars()
        {
            let key = if key == '\t' {
                Key::Tab
            } else {
                Key::Char(key)
            };
            app.on_key_down(key, Modifiers::default());
        }
        Ok((
            app,
            Host {
                hub,
                feedback,
                output,
                folder,
                library,
                paints,
            },
        ))
    })
}

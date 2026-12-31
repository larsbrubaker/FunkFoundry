//! # Funk Foundry for the desktop
//!
//! Opens the window (agg-gui-shell), listens to the MPD26 ([`ports`]) and plays the sound engine
//! ([`output`]). The learned pad map and the last knob and fader positions are kept in the user's
//! configuration folder; songs and recordings are in `Funk Foundry` in the user's music folder.
//!
//! `funk-foundry export "Song" file.mp3` saves a song (or `.wav`).
//! `funk-foundry listen "Song"` (or a WAV file, and a PNG to draw to) reports on how it sounds, and
//! `funk-foundry songs` lists the songs; see [`report`].
//!
//! - `FUNK_FOUNDRY_MIDI=name` listens to the MIDI inputs whose name contains `name`, not "MPD26".
//! - `FUNK_FOUNDRY_MUTE=1` runs without sound reaching the speakers.
//! - `FUNK_FOUNDRY_KEYS=keys` types these keys at the start (tab turns the page, space plays).
//! - `FUNK_FOUNDRY_FOLDER=folder` keeps songs and recordings there.
//! - `FUNK_FOUNDRY_SCREENSHOT=out.png` draws 90 frames (or `FUNK_FOUNDRY_FRAMES`), saves the last, prints
//!   how long painting took and exits.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod console;
mod dialogs;
mod output;
mod ports;
mod report;

use agg_gui::{App, Key, Modifiers, Size};
use agg_gui_shell::{run, Frame, ShellConfig, ShellControl, ShellError, ShellHost, WgpuGfxCtx};
use funk_foundry_core::ui::FeedbackSlot;
use funk_foundry_core::{build_app, Hub, Library, Settings};
use output::Output;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Host {
    hub: Hub,
    feedback: FeedbackSlot,
    output: Output,
    settings: Settings,
    /// The time each frame took to paint, while a screenshot is being made.
    paints: Option<Vec<Duration>>,
}

impl ShellHost for Host {
    fn on_frame(&mut self, _app: &mut App, _frame: &Frame) {
        self.output.reopen_if_lost(&self.hub, &self.feedback);
        self.settings.save(&self.hub, false);
    }

    fn paint(&mut self, app: &mut App, ctx: &mut WgpuGfxCtx, frame: &Frame) {
        let start = Instant::now();
        agg_gui_shell::default_paint(app, ctx, frame);
        if let Some(paints) = &mut self.paints {
            paints.push(start.elapsed());
        }
    }

    fn on_exit(&mut self, _app: &mut App) {
        self.settings.save(&self.hub, true);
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
        self.settings.save(&self.hub, false);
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
    // The window needs no console; the commands print to it.
    #[cfg(windows)]
    if std::env::args().len() > 1 || std::env::var_os("FUNK_FOUNDRY_SCREENSHOT").is_some() {
        console::attach_to_parent();
    }
    let library = library();
    if report::run(&library, std::env::args().skip(1).collect()) {
        return Ok(());
    }
    let folder = dirs::config_dir().map(|folder| folder.join("Funk Foundry"));
    let settings = Settings::new(folder.clone(), library.clone());
    let hub = settings.start(false);
    let feedback = FeedbackSlot::default();

    let mut config = ShellConfig::new("Funk Foundry")
        .with_logical_size(1440.0, 900.0)
        .with_min_logical_size(720.0, 450.0);
    // The title bar and the task bar; macOS shows the bundle's icon instead.
    let icon = include_bytes!("../../assets/icon/funk-foundry-128.png");
    if let Ok(icon) = image::load_from_memory(icon) {
        let icon = icon.into_rgba8();
        let (width, height) = icon.dimensions();
        config = config.with_icon_rgba(icon.into_raw(), width, height);
    }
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
        let dialogs = dialogs::dialogs(library.clone(), folder);
        let mut app = build_app(hub.clone(), feedback.clone(), library, dialogs);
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
                settings,
                paints,
            },
        ))
    })
}

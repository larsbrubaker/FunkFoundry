//! # Beatwell for the desktop
//!
//! Opens the window (agg-gui-shell), listens to the MPD26 ([`ports`]) and plays the sound engine
//! ([`output`]). The learned pad map is kept in the user's configuration folder.
//!
//! - `BEATWELL_MIDI=name` listens to the MIDI inputs whose name contains `name`, not "MPD26".
//! - `BEATWELL_MUTE=1` runs without sound reaching the speakers.
//! - `BEATWELL_SCREENSHOT=out.png` draws 90 frames (or `BEATWELL_FRAMES`), saves the last, prints
//!   how long painting took and exits.

mod output;
mod ports;

use agg_gui::App;
use agg_gui_shell::{run, Frame, ShellConfig, ShellControl, ShellError, ShellHost, WgpuGfxCtx};
use beatwell_core::ui::FeedbackSlot;
use beatwell_core::{build_app, Hub, Layout};
use output::Output;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Host {
    hub: Hub,
    feedback: FeedbackSlot,
    output: Output,
    map: Option<PathBuf>,
    /// The time each frame took to paint, while a screenshot is being made.
    paints: Option<Vec<Duration>>,
}

impl ShellHost for Host {
    fn on_frame(&mut self, _app: &mut App, _frame: &Frame) {
        self.output.reopen_if_lost(&self.hub, &self.feedback);
        let changed = self.hub.lock().take_changed_layout();
        if let (Some(layout), Some(path)) = (changed, &self.map) {
            if let Err(error) = save(path, &layout) {
                self.hub.lock().hint = Some(format!("The pad map was not saved: {error}"));
            }
        }
    }

    fn paint(&mut self, app: &mut App, ctx: &mut WgpuGfxCtx, frame: &Frame) {
        let start = Instant::now();
        agg_gui_shell::default_paint(app, ctx, frame);
        if let Some(paints) = &mut self.paints {
            paints.push(start.elapsed());
        }
    }

    fn on_exit(&mut self, _app: &mut App) {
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
    }
}

fn save(path: &std::path::Path, layout: &Layout) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, layout.to_json())
}

fn main() -> Result<(), ShellError> {
    let map = dirs::config_dir().map(|folder| folder.join("Beatwell").join("mpd26.json"));
    let saved = map
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok());
    let layout = saved
        .and_then(|json| Layout::from_json(&json))
        .unwrap_or_default();
    let hub = Hub::new(layout);
    let feedback = FeedbackSlot::default();

    let mut config = ShellConfig::new("Beatwell")
        .with_logical_size(1440.0, 900.0)
        .with_min_logical_size(720.0, 450.0);
    let mut paints = None;
    if let Ok(path) = std::env::var("BEATWELL_SCREENSHOT") {
        let frames = std::env::var("BEATWELL_FRAMES")
            .ok()
            .and_then(|n| n.parse().ok());
        config = config.with_screenshot(path, frames.unwrap_or(90));
        paints = Some(Vec::new());
    }
    // Made on the main thread: see `ports` for why.
    ports::listen(hub.clone());
    let output = Output::open(&hub, &feedback);
    run(config, move |_init| {
        let app = build_app(hub.clone(), feedback.clone());
        Ok((
            app,
            Host {
                hub,
                feedback,
                output,
                map,
                paints,
            },
        ))
    })
}

//! # Funk Foundry in a browser
//!
//! The same app as on the desktop, with what a page can offer:
//!
//! - [`sound`] plays through an audio worklet;
//! - [`unit`] hears the MPD26 over Web MIDI, which Chrome, Edge and Firefox have and Safari has not;
//! - [`picker`] asks for sound files;
//! - [`storage`] keeps the songs in the browser, and hands over exports as downloads.
//!
//! A browser gives a page neither sound nor MIDI before the user has touched it, so both start with
//! the first click or key.

#![cfg(target_arch = "wasm32")]

mod picker;
mod sound;
mod storage;
mod unit;

use agg_gui::App;
use agg_gui_web_shell::{
    start, Frame, WebShellConfig, WebShellControl, WebShellError, WebShellHost,
};
use funk_foundry_core::files::OUTGOING;
use funk_foundry_core::library::free_file;
use funk_foundry_core::ui::{Dialogs, FeedbackSlot, SaveAs};
use funk_foundry_core::{build_app, Hub, Library, Settings};
use sound::Sound;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::channel;
use wasm_bindgen::prelude::*;

/// `id` of the canvas in `web/index.html`.
const CANVAS: &str = "funk-foundry";

struct Host {
    hub: Hub,
    settings: Settings,
    storage: storage::Storage,
}

impl Host {
    fn save(&mut self, now: bool) {
        self.settings.save(&self.hub, now);
        if let Err(problem) = self.storage.save() {
            self.hub.lock().hint = Some(problem);
        }
    }
}

impl WebShellHost for Host {
    fn on_frame(&mut self, _app: &mut App, _frame: &Frame) {
        if let Some(problem) = self.storage.problem() {
            self.hub.lock().hint = Some(problem);
        }
    }

    fn on_idle(&mut self, _app: &mut App, _control: &mut WebShellControl<'_>) {
        self.save(false);
        storage::hand_over_downloads();
    }

    /// Changes are written once they come to rest, for which the loop has to go on until then.
    fn wants_tick(&mut self, _app: &mut App) -> bool {
        self.hub.lock().unsaved()
    }

    fn on_page_hide(&mut self, _app: &mut App) {
        self.save(true);
    }
}

/// The browser asks where downloads go, or does not, as its user has set it up.
fn download() -> SaveAs {
    Box::new(|name, format| {
        let (answer, answers) = channel();
        if let Ok(path) = free_file(Path::new(OUTGOING), name, format.extension()) {
            let _ = answer.send(path);
        }
        answers
    })
}

/// Starts the sound and the MIDI with the first touch, and the sound again whenever the browser
/// has put it to sleep since.
fn start_with_a_touch(hub: &Hub, feedback: &FeedbackSlot) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let sound: Rc<RefCell<Option<Sound>>> = Rc::default();
    let (hub, feedback) = (hub.clone(), feedback.clone());
    let touched = Closure::<dyn FnMut()>::new(move || {
        let mut sound = sound.borrow_mut();
        match &*sound {
            Some(sound) => sound.wake(),
            None => {
                match Sound::start(&hub, &feedback) {
                    Ok(started) => *sound = Some(started),
                    Err(error) => hub.lock().audio = Err(message(&error)),
                }
                unit::listen(&hub);
            }
        }
    });
    let early = web_sys::AddEventListenerOptions::new();
    early.set_capture(true);
    // A press is only taken for a touch when it ends, on a touch screen.
    for event in ["pointerdown", "pointerup", "keydown"] {
        window.add_event_listener_with_callback_and_add_event_listener_options(
            event,
            touched.as_ref().unchecked_ref(),
            &early,
        )?;
    }
    // For as long as the page is there.
    touched.forget();
    Ok(())
}

fn message(error: &JsValue) -> String {
    let text = js_sys::Reflect::get(error, &"message".into()).ok();
    text.and_then(|t| t.as_string())
        .or_else(|| error.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}

#[wasm_bindgen(start)]
pub async fn main() -> Result<(), JsValue> {
    let storage = storage::Storage::open().await;
    let library = Library::in_browser();
    let settings = Settings::new(Some("/Settings".into()), library.clone());
    let hub = settings.start(true);
    hub.lock().audio = Err("click anywhere to start it".into());
    let feedback = FeedbackSlot::default();
    start_with_a_touch(&hub, &feedback)?;
    let dialogs = Dialogs {
        save_as: download(),
        open_sound: picker::picker()?,
    };
    let config = WebShellConfig::new(CANVAS).with_app_name("Funk Foundry");
    start(config, move |_init| {
        let app = build_app(hub.clone(), feedback, library, dialogs);
        let host = Host {
            hub,
            settings,
            storage,
        };
        Ok::<_, WebShellError>((app, host))
    })
    .map_err(|error| JsValue::from_str(&error.to_string()))
}

//! Asks for a sound file with the browser's own picker.

use crate::message;
use funk_foundry_core::ui::{OpenSound, Opened};
use js_sys::Uint8Array;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{File, HtmlInputElement};

/// More than the longest sound that is kept.
const LARGEST: f64 = 200_000_000.0;

async fn read(file: &File) -> Result<Vec<u8>, String> {
    if file.size() > LARGEST {
        return Err("it is too large".into());
    }
    let bytes = JsFuture::from(file.array_buffer()).await;
    let bytes = bytes.map_err(|error| message(&error))?;
    Ok(Uint8Array::new(&bytes).to_vec())
}

/// One picker serves for the life of the page: a cancelled one says nothing, so making one for
/// each question would leak them.
pub fn picker() -> Result<OpenSound, JsValue> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("no page")?;
    let input: HtmlInputElement = document.create_element("input")?.unchecked_into();
    input.set_type("file");
    input.set_accept(".wav,.mp3,audio/wav,audio/mpeg");
    let asked: Rc<RefCell<Option<Sender<Opened>>>> = Rc::default();
    let (chosen, answer) = (input.clone(), Rc::clone(&asked));
    let changed = Closure::<dyn FnMut()>::new(move || {
        let file = chosen.files().and_then(|files| files.get(0));
        if let (Some(file), Some(answer)) = (file, answer.borrow_mut().take()) {
            spawn_local(async move {
                let bytes = read(&file).await;
                let _ = answer.send((file.name(), bytes));
                agg_gui::animation::signal_async_state_change();
            });
        }
    });
    input.set_onchange(Some(changed.as_ref().unchecked_ref()));
    changed.forget();
    Ok(Box::new(move || {
        let (sender, answers) = channel();
        *asked.borrow_mut() = Some(sender);
        // Or choosing the same file again would not be a change.
        input.set_value("");
        input.click();
        answers
    }))
}

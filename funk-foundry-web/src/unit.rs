//! Hears the MPD26 through the browser, whenever it is plugged in.

use crate::message;
use funk_foundry_core::Hub;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    MidiAccess, MidiConnectionEvent, MidiInput, MidiMessageEvent, MidiOptions, MidiPortDeviceState,
};

const WANTED: &str = "MPD26";

type Heard = Closure<dyn FnMut(MidiMessageEvent)>;
type Open = Rc<RefCell<HashMap<String, (MidiInput, Heard)>>>;

/// Asks for MIDI, which makes the browser ask the user.
pub fn listen(hub: &Hub) {
    let hub = hub.clone();
    spawn_local(async move {
        if let Err(problem) = connect(&hub).await {
            hub.lock().hint = Some(problem);
            agg_gui::animation::signal_async_state_change();
        }
    });
}

async fn connect(hub: &Hub) -> Result<(), String> {
    let navigator = web_sys::window().ok_or("no window")?.navigator();
    let has = js_sys::Reflect::has(&navigator, &"requestMIDIAccess".into());
    if has != Ok(true) {
        return Err("This browser has no MIDI: play the MPD26 in Chrome, Edge or Firefox".into());
    }
    let options = MidiOptions::new();
    // The transport buttons arrive as system exclusive.
    options.set_sysex(true);
    let refused = |e: JsValue| format!("The MPD26 needs MIDI to be allowed: {}", message(&e));
    let asked = navigator.request_midi_access_with_options(&options);
    let access = JsFuture::from(asked.map_err(refused)?)
        .await
        .map_err(refused)?;
    let access: MidiAccess = access.unchecked_into();
    let open = Open::default();
    look(&access, hub, &open);
    let changed = {
        let (access, hub) = (access.clone(), hub.clone());
        Closure::<dyn FnMut(MidiConnectionEvent)>::new(move |_| look(&access, &hub, &open))
    };
    access.set_onstatechange(Some(changed.as_ref().unchecked_ref()));
    // For as long as the page is there.
    changed.forget();
    Ok(())
}

/// Opens the wanted inputs that are new and drops those that are gone.
fn look(access: &MidiAccess, hub: &Hub, open: &Open) {
    let mut open = open.borrow_mut();
    let there: Vec<MidiInput> = access
        .inputs()
        .values()
        .into_iter()
        .flatten()
        .map(|input| input.unchecked_into::<MidiInput>())
        .filter(|input| input.state() == MidiPortDeviceState::Connected)
        .filter(|input| input.name().is_some_and(|name| name.contains(WANTED)))
        .collect();
    let before = open.len();
    open.retain(|id, (input, _)| {
        let stays = there.iter().any(|i| i.id() == *id);
        if !stays {
            input.set_onmidimessage(None);
        }
        stays
    });
    if before > 0 && open.is_empty() {
        hub.lock().detach_device();
    }
    for input in there {
        if open.contains_key(&input.id()) {
            continue;
        }
        let sink = hub.clone();
        let heard = Heard::new(move |event: MidiMessageEvent| {
            if let Ok(bytes) = event.data() {
                sink.midi(&bytes);
            }
        });
        input.set_onmidimessage(Some(heard.as_ref().unchecked_ref()));
        let name = input.name().unwrap_or_default();
        hub.lock().device = Some(name.split(" Port").next().unwrap_or(&name).to_string());
        open.insert(input.id(), (input, heard));
    }
    agg_gui::animation::signal_async_state_change();
}

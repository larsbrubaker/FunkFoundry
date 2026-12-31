//! The sound. The engine runs in the page, a little ahead of the audio thread's worklet
//! (`worklet.js`), which plays what it is sent and asks for more by saying how far it is.
//!
//! The engine cannot run in the worklet itself: that would need memory shared between threads, which
//! browsers allow only on pages sent with headers that GitHub Pages does not send.

use crate::message;
use funk_foundry_core::ui::FeedbackSlot;
use funk_foundry_core::{synth, Hub};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    AudioContext, AudioContextState, AudioWorkletNode, AudioWorkletNodeOptions, Blob,
    BlobPropertyBag, MessageEvent, MessagePort, Url,
};

/// What the worklet plays at a time.
const QUANTUM: usize = 128;
/// How many frames to be ahead by, at first and at most. It grows whenever that was too few.
const AHEAD: usize = 6 * QUANTUM;
const MOST_AHEAD: usize = 32 * QUANTUM;

pub struct Sound {
    context: AudioContext,
}

struct Pump {
    engine: synth::Engine,
    port: MessagePort,
    ahead: usize,
    /// Frames sent and not played yet.
    waiting: usize,
}

impl Pump {
    fn fill(&mut self) {
        while self.waiting < self.ahead {
            let mut block = [0.0f32; QUANTUM * 2];
            self.engine.render(&mut block, 2);
            let sent = self
                .port
                .post_message(&js_sys::Float32Array::from(&block[..]));
            if sent.is_err() {
                return;
            }
            self.waiting += QUANTUM;
        }
    }

    /// The worklet played `played` of the `wanted` frames.
    fn played(&mut self, played: usize, wanted: usize) {
        self.waiting = self.waiting.saturating_sub(played);
        // The page was busy for too long. An empty queue at the very start does not count.
        if played < wanted && played + self.waiting > 0 {
            self.ahead = (self.ahead + QUANTUM).min(MOST_AHEAD);
        }
        self.fill();
    }
}

impl Sound {
    /// Has to be called from a click or a key, or the browser keeps it silent.
    pub fn start(hub: &Hub, feedback: &FeedbackSlot) -> Result<Self, JsValue> {
        let context = AudioContext::new()?;
        let sound = Self {
            context: context.clone(),
        };
        sound.wake();
        // At once, so that what this very click does is played when the sound is ready.
        let (remote, engine, news) = synth::channel(context.sample_rate());
        hub.lock().attach(remote, "Browser sound".into());
        *feedback.borrow_mut() = Some(news);
        let hub = hub.clone();
        spawn_local(async move {
            if let Err(error) = connect(&context, engine).await {
                hub.lock().audio = Err(message(&error));
            }
            agg_gui::animation::signal_async_state_change();
        });
        Ok(sound)
    }

    /// Goes on after the browser stopped the sound, as phones do for a call.
    pub fn wake(&self) {
        if self.context.state() != AudioContextState::Running {
            // If this is no good moment, the next touch may be.
            let _ = self.context.resume();
        }
    }
}

async fn connect(context: &AudioContext, engine: synth::Engine) -> Result<(), JsValue> {
    let script = BlobPropertyBag::new();
    script.set_type("text/javascript");
    let source = js_sys::Array::of1(&include_str!("worklet.js").into());
    let blob = Blob::new_with_str_sequence_and_options(&source, &script)?;
    let url = Url::create_object_url_with_blob(&blob)?;
    let loaded = JsFuture::from(context.audio_worklet()?.add_module(&url)?).await;
    Url::revoke_object_url(&url)?;
    loaded?;

    let options = AudioWorkletNodeOptions::new();
    options.set_number_of_inputs(0);
    options.set_output_channel_count(&js_sys::Array::of1(&2.into()));
    let node = AudioWorkletNode::new_with_options(context, "funk-foundry", &options)?;
    node.connect_with_audio_node(&context.destination())?;

    let port = node.port()?;
    let pump = Rc::new(RefCell::new(Pump {
        engine,
        port: port.clone(),
        ahead: AHEAD,
        waiting: 0,
    }));
    pump.borrow_mut().fill();
    let heard = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let counts = js_sys::Array::from(&event.data());
        let count = |i| counts.get(i).as_f64().unwrap_or(0.0) as usize;
        pump.borrow_mut().played(count(0), count(1));
    });
    port.set_onmessage(Some(heard.as_ref().unchecked_ref()));
    // The sound goes on for as long as the page is there.
    heard.forget();
    Ok(())
}

//! # funk-foundry-core
//!
//! Plays drums and synths from an Akai MPD26 and shows what the unit is doing.
//!
//! Three threads meet in [`hub`]:
//!
//! - the MIDI thread hands raw bytes to [`Hub::midi`], which decodes them ([`midi`]), finds the
//!   control they belong to ([`layout`]) and sends a command to the audio thread;
//! - the audio thread runs [`synth::Engine`], which never locks or allocates;
//! - the UI thread draws [`ui`] from the hub's state and the engine's [`synth::Feedback`].
//!
//! The music is a [`song`], edited in a [`session`] with undo and kept on disk by the [`library`].
//! It leaves as audio through [`tape`] (what is being played) or [`mixdown`] (the song, faster than
//! real time), and [`listen`] measures it.

pub mod demo;
mod fft;
pub mod files;
pub mod finish;
pub mod hub;
pub mod layout;
pub mod library;
pub mod listen;
pub mod midi;
pub mod mixdown;
pub mod mp3;
pub mod sample;
pub mod session;
pub mod settings;
pub mod song;
pub mod synth;
pub mod tape;
pub mod ui;
pub mod wav;

pub use hub::{Hub, Positions};
pub use layout::{Control, Layout};
pub use library::Library;
pub use settings::Settings;
pub use ui::build_app;

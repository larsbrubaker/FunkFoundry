//! # beatwell-core
//!
//! Plays drums and synths from an Akai MPD26 and shows what the unit is doing.
//!
//! Three threads meet in [`hub`]:
//!
//! - the MIDI thread hands raw bytes to [`Hub::midi`], which decodes them ([`midi`]), finds the
//!   control they belong to ([`layout`]) and sends a command to the audio thread;
//! - the audio thread runs [`synth::Engine`], which never locks or allocates;
//! - the UI thread draws [`ui`] from the hub's state and the engine's [`synth::Feedback`].

pub mod hub;
pub mod layout;
pub mod midi;
pub mod synth;
pub mod ui;

pub use hub::{Hub, Positions};
pub use layout::{Control, Layout};
pub use ui::build_app;

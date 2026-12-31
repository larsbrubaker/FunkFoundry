//! Finds the MPD26 and listens to it, for as long as the app runs.
//!
//! A thread looks for its ports every second, so the unit can be plugged in, or back in, at any
//! time. On macOS the list of ports is only kept current through the run loop of the thread that
//! first used CoreMIDI, so [`listen`] has to be called on the main thread, whose run loop is the
//! window's.

use funk_foundry_core::Hub;
use midir::{Ignore, MidiInput, MidiInputConnection};
use std::time::Duration;

const CLIENT: &str = "Funk Foundry";

struct Open {
    id: String,
    _connection: MidiInputConnection<()>,
}

pub fn listen(hub: Hub) {
    let wanted = std::env::var("FUNK_FOUNDRY_MIDI").unwrap_or_else(|_| "MPD26".into());
    let finder = match MidiInput::new(CLIENT) {
        Ok(finder) => finder,
        Err(error) => {
            hub.lock().hint = Some(format!("MIDI is not available: {error}"));
            return;
        }
    };
    let mut open: Vec<Open> = Vec::new();
    look(&finder, &wanted, &hub, &mut open);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        look(&finder, &wanted, &hub, &mut open);
    });
}

/// Opens the wanted ports that are new and drops those that are gone. The unit has three: its
/// ports A and B, and its MIDI IN socket.
fn look(finder: &MidiInput, wanted: &str, hub: &Hub, open: &mut Vec<Open>) {
    let ports = finder.ports();
    let before = open.len();
    open.retain(|o| ports.iter().any(|p| p.id() == o.id));
    let mut changed = open.len() != before;
    for port in &ports {
        let name = finder.port_name(port).unwrap_or_default();
        if !name.contains(wanted) || open.iter().any(|o| o.id == port.id()) {
            continue;
        }
        let Ok(mut input) = MidiInput::new(CLIENT) else {
            continue;
        };
        // System exclusive carries the transport buttons (MMC); the clock is only noise here.
        input.ignore(Ignore::TimeAndActiveSense);
        let sink = hub.clone();
        let connection = input.connect(port, CLIENT, move |_, bytes, _| sink.midi(bytes), ());
        if let Ok(connection) = connection {
            open.push(Open {
                id: port.id(),
                _connection: connection,
            });
            changed = true;
            hub.lock().device = Some(name.split(" Port").next().unwrap_or(&name).to_string());
        }
    }
    if changed {
        if open.is_empty() {
            hub.lock().detach_device();
        }
        agg_gui::animation::signal_async_state_change();
    }
}

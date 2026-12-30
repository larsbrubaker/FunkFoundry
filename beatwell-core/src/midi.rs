//! Decodes the MIDI messages an MPD26 can send: notes, pressure (channel or per pad), control
//! changes, and its transport buttons as MIDI Machine Control or MIDI real-time messages.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Rewind,
    Forward,
    Stop,
    Play,
    Record,
}

/// One decoded message. Channels are 0-based, as on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Midi {
    NoteOn {
        ch: u8,
        note: u8,
        vel: u8,
    },
    NoteOff {
        ch: u8,
        note: u8,
    },
    PolyPressure {
        ch: u8,
        note: u8,
        value: u8,
    },
    ChannelPressure {
        ch: u8,
        value: u8,
    },
    Control {
        ch: u8,
        cc: u8,
        value: u8,
    },
    Program {
        ch: u8,
        program: u8,
    },
    Transport(Transport),
    /// All notes or all sound off: the unit's Kill MIDI page.
    NotesOff,
    /// Reset all controllers, from the same page.
    ResetControllers,
    /// Timing clock and active sensing, which arrive constantly and mean nothing here.
    Tick,
    Other,
}

pub fn parse(bytes: &[u8]) -> Midi {
    let Some(&status) = bytes.first() else {
        return Midi::Other;
    };
    let ch = status & 0x0F;
    let data = |i: usize| bytes.get(i).copied().filter(|b| *b < 0x80);
    match (status & 0xF0, data(1), data(2)) {
        // A note-on with velocity 0 is how many devices spell note-off.
        (0x90, Some(note), Some(0)) | (0x80, Some(note), Some(_)) => Midi::NoteOff { ch, note },
        (0x90, Some(note), Some(vel)) => Midi::NoteOn { ch, note, vel },
        (0xA0, Some(note), Some(value)) => Midi::PolyPressure { ch, note, value },
        // From 120 up a control change is an instruction, not the position of a control.
        (0xB0, Some(120 | 123..), Some(_)) => Midi::NotesOff,
        (0xB0, Some(121), Some(_)) => Midi::ResetControllers,
        (0xB0, Some(122), Some(_)) => Midi::Other,
        (0xB0, Some(cc), Some(value)) => Midi::Control { ch, cc, value },
        (0xC0, Some(program), _) => Midi::Program { ch, program },
        (0xD0, Some(value), _) => Midi::ChannelPressure { ch, value },
        (0xF0, ..) => system(bytes),
        _ => Midi::Other,
    }
}

fn system(bytes: &[u8]) -> Midi {
    match bytes {
        [0xF8 | 0xFE, ..] => Midi::Tick,
        [0xFA | 0xFB, ..] => Midi::Transport(Transport::Play),
        [0xFC, ..] => Midi::Transport(Transport::Stop),
        // MIDI Machine Control: F0 7F <device> 06 <command> F7
        [0xF0, 0x7F, _, 0x06, command, ..] => match command {
            1 | 9 => Midi::Transport(Transport::Stop),
            2 | 3 => Midi::Transport(Transport::Play),
            4 => Midi::Transport(Transport::Forward),
            5 => Midi::Transport(Transport::Rewind),
            6 | 8 => Midi::Transport(Transport::Record),
            _ => Midi::Other,
        },
        _ => Midi::Other,
    }
}

const NOTES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// `36` is `C2`, the numbering in which middle C (60) is C4.
pub fn note_name(note: u8) -> String {
    format!("{}{}", NOTES[note as usize % 12], note as i32 / 12 - 1)
}

/// A line for the monitor.
pub fn describe(bytes: &[u8]) -> String {
    match parse(bytes) {
        Midi::NoteOn { ch, note, vel } => {
            format!(
                "NOTE ON   {:<4} {note:>3}  vel {vel:>3}  ch{}",
                note_name(note),
                ch + 1
            )
        }
        Midi::NoteOff { ch, note } => {
            format!(
                "NOTE OFF  {:<4} {note:>3}           ch{}",
                note_name(note),
                ch + 1
            )
        }
        Midi::PolyPressure { ch, note, value } => {
            format!(
                "PRESSURE  {:<4} {note:>3}  val {value:>3}  ch{}",
                note_name(note),
                ch + 1
            )
        }
        Midi::ChannelPressure { ch, value } => {
            format!("PRESSURE            val {value:>3}  ch{}", ch + 1)
        }
        Midi::Control { ch, cc, value } => {
            format!("CONTROL   CC   {cc:>3}  val {value:>3}  ch{}", ch + 1)
        }
        Midi::Program { ch, program } => {
            format!("PROGRAM        {program:>3}           ch{}", ch + 1)
        }
        Midi::Transport(t) => format!("TRANSPORT {t:?}"),
        Midi::NotesOff => "ALL NOTES OFF".into(),
        Midi::ResetControllers => "RESET CONTROLLERS".into(),
        Midi::Tick => "CLOCK".into(),
        Midi::Other => {
            let hex: Vec<String> = bytes.iter().take(12).map(|b| format!("{b:02X}")).collect();
            format!("SYSEX     {}", hex.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_what_the_pads_and_controls_send() {
        assert_eq!(
            parse(&[0x99, 36, 100]),
            Midi::NoteOn {
                ch: 9,
                note: 36,
                vel: 100
            }
        );
        assert_eq!(parse(&[0x99, 36, 0]), Midi::NoteOff { ch: 9, note: 36 });
        assert_eq!(parse(&[0x80, 36, 64]), Midi::NoteOff { ch: 0, note: 36 });
        assert_eq!(
            parse(&[0xA0, 36, 9]),
            Midi::PolyPressure {
                ch: 0,
                note: 36,
                value: 9
            }
        );
        assert_eq!(
            parse(&[0xD2, 77]),
            Midi::ChannelPressure { ch: 2, value: 77 }
        );
        assert_eq!(
            parse(&[0xB0, 21, 64]),
            Midi::Control {
                ch: 0,
                cc: 21,
                value: 64
            }
        );
    }

    #[test]
    fn transport_arrives_as_mmc_or_real_time() {
        assert_eq!(
            parse(&[0xF0, 0x7F, 0x7F, 6, 2, 0xF7]),
            Midi::Transport(Transport::Play)
        );
        assert_eq!(
            parse(&[0xF0, 0x7F, 0, 6, 6, 0xF7]),
            Midi::Transport(Transport::Record)
        );
        assert_eq!(parse(&[0xFC]), Midi::Transport(Transport::Stop));
        assert_eq!(parse(&[0xF8]), Midi::Tick);
    }

    #[test]
    fn kill_midi_is_not_a_knob() {
        assert_eq!(parse(&[0xB0, 123, 0]), Midi::NotesOff);
        assert_eq!(parse(&[0xB3, 121, 0]), Midi::ResetControllers);
        assert!(matches!(parse(&[0xB0, 119, 127]), Midi::Control { .. }));
    }

    #[test]
    fn broken_messages_do_not_panic() {
        for bytes in [
            &[][..],
            &[0x90],
            &[0x90, 36],
            &[0x90, 0x90, 1],
            &[0xF0],
            &[12, 13],
        ] {
            assert_eq!(parse(bytes), Midi::Other);
            describe(bytes);
        }
    }
}

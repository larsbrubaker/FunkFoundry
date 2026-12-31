//! The sound of every pad: bank A is a drum kit, B percussion, C bass and D keys. Banks C and D
//! run up a minor pentatonic scale, so any pads played together agree.
//!
//! Every drum is the same small instrument with other numbers ([`Drum`]): a tone that falls in
//! pitch, filtered noise, and six clashing square waves for metal.

use crate::sample::Cut;

pub const KITS: [&str; 3] = ["DEEP 808", "STUDIO", "NEON"];

/// The scale both tonal banks climb, in semitones.
const PENTATONIC: [u8; 5] = [0, 3, 5, 7, 10];
const BASS_ROOT: u8 = 33;
const KEYS_ROOT: u8 = 57;

/// Times are how long the part takes to fall by 60 dB, in seconds; frequencies are in Hz.
#[derive(Clone, Copy, Debug)]
pub struct Drum {
    pub freq: f32,
    /// The pitch starts this many times higher and falls to `freq` within `drop_time`.
    pub drop: f32,
    pub drop_time: f32,
    pub body: f32,
    pub body_time: f32,
    /// 0 is a sine; more folds in harmonics.
    pub grit: f32,
    pub noise: f32,
    pub noise_time: f32,
    pub metal: f32,
    pub metal_time: f32,
    /// The metal's pitch: 1 is a hi-hat, less is a bell.
    pub metal_pitch: f32,
    pub high_pass: f32,
    pub low_pass: f32,
    /// Repeats of the noise burst, 11 ms apart: what makes a clap.
    pub claps: u8,
    /// Sounds of one group cut each other off, as a closing hi-hat does an open one.
    pub choke: u8,
    pub pan: f32,
}

const SILENT: Drum = Drum {
    freq: 200.0,
    drop: 1.0,
    drop_time: 0.05,
    body: 0.0,
    body_time: 0.2,
    grit: 0.0,
    noise: 0.0,
    noise_time: 0.1,
    metal: 0.0,
    metal_time: 0.1,
    metal_pitch: 1.0,
    high_pass: 20.0,
    low_pass: 18_000.0,
    claps: 1,
    choke: 0,
    pan: 0.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wave {
    /// Two detuned saws over a sine, through a filter that closes.
    Saw,
    /// The same with squares.
    Square,
    /// Frequency modulation at the note's own pitch, with a short bright tine.
    ElectricPiano,
    /// Frequency modulation at an odd ratio.
    Bell,
}

#[derive(Clone, Copy, Debug)]
pub struct Tone {
    pub note: u8,
    pub wave: Wave,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// How far above its pitch the filter opens, in octaves; for FM, how bright it is.
    pub bright: f32,
    pub sub: f32,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Sound {
    Drum(Drum),
    Tone(Tone),
    /// One of the user's own.
    Sample(Cut),
}

/// What a pad is, for its label and colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Kick,
    Snare,
    Hat,
    Cymbal,
    Tom,
    Percussion,
    Bass,
    Keys,
}

const DRUM_NAMES: [(&str, Family); 32] = [
    ("KICK", Family::Kick),
    ("SNARE", Family::Snare),
    ("HAT", Family::Hat),
    ("OPEN HAT", Family::Hat),
    ("KICK 2", Family::Kick),
    ("CLAP", Family::Snare),
    ("PEDAL", Family::Hat),
    ("RIDE", Family::Cymbal),
    ("LOW TOM", Family::Tom),
    ("MID TOM", Family::Tom),
    ("HIGH TOM", Family::Tom),
    ("CRASH", Family::Cymbal),
    ("RIM", Family::Snare),
    ("COWBELL", Family::Percussion),
    ("SHAKER", Family::Percussion),
    ("TAMB", Family::Percussion),
    ("LOW CONGA", Family::Tom),
    ("CONGA", Family::Tom),
    ("HIGH CONGA", Family::Tom),
    ("SLAP", Family::Snare),
    ("LOW BONGO", Family::Tom),
    ("HIGH BONGO", Family::Tom),
    ("CLAVE", Family::Percussion),
    ("WOODBLOCK", Family::Percussion),
    ("LOW TIMB", Family::Snare),
    ("HIGH TIMB", Family::Snare),
    ("LOW AGOGO", Family::Percussion),
    ("HIGH AGOGO", Family::Percussion),
    ("SUB DROP", Family::Kick),
    ("ZAP", Family::Hat),
    ("SWELL", Family::Cymbal),
    ("SNAP", Family::Snare),
];

fn scale(root: u8, i: usize) -> u8 {
    root + 12 * (i / 5) as u8 + PENTATONIC[i % 5]
}

/// Whether the bass makes way for a pad.
pub fn is_kick(pad: usize) -> bool {
    DRUM_NAMES
        .get(pad)
        .is_some_and(|(_, family)| *family == Family::Kick)
}

pub fn label(pad: usize) -> (String, Family) {
    match pad {
        0..32 => (DRUM_NAMES[pad].0.into(), DRUM_NAMES[pad].1),
        32..48 => (
            crate::midi::note_name(scale(BASS_ROOT, pad - 32)),
            Family::Bass,
        ),
        _ => (
            crate::midi::note_name(scale(KEYS_ROOT, pad % 16)),
            Family::Keys,
        ),
    }
}

pub fn sound(kit: usize, pad: usize) -> Sound {
    match pad {
        0..16 => Sound::Drum(drum(kit, pad)),
        16..32 => Sound::Drum(percussion(pad - 16)),
        32..48 => {
            let note = scale(BASS_ROOT, pad - 32);
            Sound::Tone(match kit {
                0 => Tone {
                    note,
                    wave: Wave::Square,
                    decay: 1.4,
                    sustain: 0.55,
                    release: 0.12,
                    bright: 2.2,
                    sub: 0.9,
                    gain: 0.42,
                },
                1 => Tone {
                    note,
                    wave: Wave::Saw,
                    decay: 0.9,
                    sustain: 0.45,
                    release: 0.10,
                    bright: 3.0,
                    sub: 0.6,
                    gain: 0.42,
                },
                _ => Tone {
                    note,
                    wave: Wave::Saw,
                    decay: 0.6,
                    sustain: 0.6,
                    release: 0.15,
                    bright: 4.6,
                    sub: 0.4,
                    gain: 0.4,
                },
            })
        }
        _ => {
            let note = scale(KEYS_ROOT, pad % 16);
            Sound::Tone(match kit {
                0 => Tone {
                    note,
                    wave: Wave::ElectricPiano,
                    decay: 4.0,
                    sustain: 0.0,
                    release: 0.35,
                    bright: 1.4,
                    sub: 0.0,
                    gain: 0.42,
                },
                1 => Tone {
                    note,
                    wave: Wave::Bell,
                    decay: 2.4,
                    sustain: 0.0,
                    release: 0.8,
                    bright: 1.6,
                    sub: 0.0,
                    gain: 0.36,
                },
                _ => Tone {
                    note,
                    wave: Wave::Saw,
                    decay: 0.8,
                    sustain: 0.5,
                    release: 0.5,
                    bright: 4.0,
                    sub: 0.0,
                    gain: 0.3,
                },
            })
        }
    }
}

fn tom(freq: f32, pan: f32) -> Drum {
    Drum {
        freq,
        drop: 1.7,
        drop_time: 0.12,
        body: 0.85,
        body_time: 0.55,
        noise: 0.08,
        noise_time: 0.05,
        pan,
        ..SILENT
    }
}

fn skin(freq: f32, time: f32, pan: f32) -> Drum {
    Drum {
        freq,
        drop: 1.25,
        drop_time: 0.03,
        body: 0.75,
        body_time: time,
        grit: 0.15,
        noise: 0.12,
        noise_time: 0.025,
        high_pass: 90.0,
        pan,
        ..SILENT
    }
}

fn block(freq: f32, time: f32, pan: f32) -> Drum {
    Drum {
        freq,
        body: 0.6,
        body_time: time,
        grit: 0.3,
        noise: 0.08,
        noise_time: 0.01,
        high_pass: 300.0,
        pan,
        ..SILENT
    }
}

fn bell(pitch: f32, time: f32, pan: f32) -> Drum {
    Drum {
        metal: 0.55,
        metal_time: time,
        metal_pitch: pitch,
        high_pass: 500.0,
        low_pass: 7000.0,
        pan,
        ..SILENT
    }
}

fn hat(time: f32, choke: u8) -> Drum {
    Drum {
        noise: 0.42,
        noise_time: time,
        metal: 0.95,
        metal_time: time,
        high_pass: 7200.0,
        choke,
        pan: 0.18,
        ..SILENT
    }
}

fn cymbal(time: f32, metal: f32, noise: f32, pan: f32) -> Drum {
    Drum {
        noise,
        noise_time: time * 0.8,
        metal,
        metal_time: time,
        metal_pitch: 1.12,
        high_pass: 4200.0,
        pan,
        ..SILENT
    }
}

fn drum(kit: usize, pad: usize) -> Drum {
    let base = match (pad, kit) {
        (0, 0) => Drum {
            freq: 47.0,
            drop: 5.0,
            drop_time: 0.09,
            body: 1.1,
            body_time: 1.3,
            noise: 0.05,
            noise_time: 0.01,
            ..SILENT
        },
        (0, 1) => Drum {
            freq: 56.0,
            drop: 5.5,
            drop_time: 0.05,
            body: 1.1,
            body_time: 0.38,
            grit: 0.12,
            noise: 0.22,
            noise_time: 0.015,
            low_pass: 6000.0,
            ..SILENT
        },
        (0, _) => Drum {
            freq: 52.0,
            drop: 9.0,
            drop_time: 0.07,
            body: 1.1,
            body_time: 0.42,
            grit: 0.45,
            noise: 0.18,
            noise_time: 0.012,
            ..SILENT
        },
        (4, 0) => Drum {
            freq: 62.0,
            drop: 3.5,
            drop_time: 0.06,
            body: 1.0,
            body_time: 0.55,
            grit: 0.2,
            noise: 0.08,
            noise_time: 0.01,
            ..SILENT
        },
        (4, _) => Drum {
            freq: 72.0,
            drop: 5.0,
            drop_time: 0.04,
            body: 1.0,
            body_time: 0.25,
            grit: 0.5,
            noise: 0.25,
            noise_time: 0.02,
            ..SILENT
        },
        (1, 0) => Drum {
            freq: 178.0,
            drop: 1.6,
            drop_time: 0.03,
            body: 0.55,
            body_time: 0.17,
            noise: 0.6,
            noise_time: 0.24,
            high_pass: 900.0,
            ..SILENT
        },
        (1, 1) => Drum {
            freq: 196.0,
            drop: 1.5,
            drop_time: 0.03,
            body: 0.7,
            body_time: 0.14,
            grit: 0.2,
            noise: 0.7,
            noise_time: 0.2,
            high_pass: 260.0,
            low_pass: 9500.0,
            ..SILENT
        },
        (1, _) => Drum {
            freq: 165.0,
            drop: 2.6,
            drop_time: 0.04,
            body: 0.7,
            body_time: 0.22,
            grit: 0.5,
            noise: 0.75,
            noise_time: 0.34,
            high_pass: 420.0,
            ..SILENT
        },
        (5, _) => Drum {
            noise: 1.7,
            noise_time: 0.28,
            high_pass: 950.0,
            low_pass: 5200.0,
            claps: 4,
            pan: -0.1,
            ..SILENT
        },
        (2, _) => hat(0.07, 1),
        (3, _) => hat(0.6, 1),
        (6, _) => Drum {
            high_pass: 5200.0,
            ..hat(0.11, 1)
        },
        (7, _) => cymbal(1.3, 0.6, 0.08, -0.3),
        (8, _) => tom(82.0, -0.35),
        (9, _) => tom(118.0, 0.0),
        (10, _) => tom(165.0, 0.35),
        (11, _) => cymbal(2.4, 0.3, 0.4, 0.3),
        (12, _) => Drum {
            freq: 1720.0,
            body: 0.5,
            body_time: 0.035,
            grit: 0.4,
            noise: 0.35,
            noise_time: 0.02,
            high_pass: 450.0,
            pan: -0.2,
            ..SILENT
        },
        (13, _) => bell(1.48, 0.32, 0.25),
        (14, _) => Drum {
            noise: 0.5,
            noise_time: 0.09,
            high_pass: 5600.0,
            low_pass: 12_000.0,
            pan: -0.35,
            ..SILENT
        },
        _ => Drum {
            noise: 0.3,
            noise_time: 0.16,
            metal: 0.35,
            metal_time: 0.2,
            metal_pitch: 1.7,
            high_pass: 6400.0,
            pan: 0.35,
            ..SILENT
        },
    };
    match kit {
        // Tighter and brighter than the 808's, and played on real-sounding skins.
        1 if (8..11).contains(&pad) => Drum {
            body_time: 0.32,
            noise: 0.25,
            grit: 0.15,
            ..base
        },
        2 if (8..11).contains(&pad) => Drum {
            drop: 3.4,
            drop_time: 0.2,
            grit: 0.4,
            ..base
        },
        2 if base.metal > 0.0 => Drum {
            metal_pitch: base.metal_pitch * 1.25,
            ..base
        },
        _ => base,
    }
}

fn percussion(pad: usize) -> Drum {
    match pad {
        0 => skin(165.0, 0.38, -0.25),
        1 => skin(222.0, 0.32, -0.1),
        2 => skin(296.0, 0.26, 0.1),
        3 => Drum {
            noise: 0.5,
            noise_time: 0.06,
            ..skin(340.0, 0.07, 0.15)
        },
        4 => skin(390.0, 0.16, 0.25),
        5 => skin(520.0, 0.13, 0.35),
        6 => block(2480.0, 0.09, -0.3),
        7 => block(820.0, 0.08, 0.3),
        8 => Drum {
            metal: 0.12,
            metal_time: 0.3,
            ..skin(290.0, 0.42, -0.2)
        },
        9 => Drum {
            metal: 0.12,
            metal_time: 0.25,
            ..skin(410.0, 0.36, 0.2)
        },
        10 => bell(1.75, 0.35, -0.3),
        11 => bell(2.35, 0.3, -0.15),
        12 => Drum {
            freq: 36.0,
            drop: 4.5,
            drop_time: 1.1,
            body: 1.0,
            body_time: 2.2,
            grit: 0.1,
            ..SILENT
        },
        13 => Drum {
            freq: 120.0,
            drop: 26.0,
            drop_time: 0.13,
            body: 0.55,
            body_time: 0.28,
            grit: 0.35,
            pan: 0.2,
            ..SILENT
        },
        14 => Drum {
            noise: 0.4,
            noise_time: 2.0,
            metal: 0.12,
            metal_time: 1.6,
            high_pass: 1800.0,
            low_pass: 9000.0,
            ..SILENT
        },
        _ => Drum {
            freq: 1150.0,
            body: 0.25,
            body_time: 0.03,
            noise: 0.8,
            noise_time: 0.07,
            high_pass: 1500.0,
            low_pass: 7000.0,
            claps: 2,
            ..SILENT
        },
    }
}

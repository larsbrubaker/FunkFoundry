//! A short tune that uses everything there is, to take apart.

use crate::hub::Positions;
use crate::song::{Clip, Note, Project, Section, STEP};

/// Notes of one pad, a character a sixteenth: `1` soft to `9` hard, `-` holds the note before,
/// anything else rests. Bars may be set apart with spaces.
fn row(clip: &mut Clip, pad: u8, pattern: &str) {
    let steps = pattern.chars().filter(|c| !c.is_whitespace());
    for (i, c) in steps.enumerate() {
        if let Some(level) = c.to_digit(10).filter(|l| *l > 0) {
            clip.put(Note {
                beat: i as f64 * STEP,
                length: STEP,
                pad,
                velocity: (level * 13 + 8) as u8,
            });
        } else if c == '-' {
            if let Some(note) = clip.notes.last_mut() {
                note.length += STEP;
            }
        }
    }
}

const KICK: u8 = 0;
const SNARE: u8 = 1;
const HAT: u8 = 2;
const OPEN: u8 = 3;
const CLAP: u8 = 5;
const TOMS: [u8; 3] = [8, 9, 10];
const CRASH: u8 = 11;
const SHAKER: u8 = 14;
const CONGAS: [u8; 3] = [16, 17, 18];
/// A, C, D, E, G from the lowest A up, on both tonal banks.
const BASS: u8 = 32;
const KEYS: u8 = 48;

pub fn song() -> Project {
    let mut project = Project::new("Demo");
    project.bpm = 104.0;
    project.swing = 56.0;
    // Bass back and keys forward, or the sub covers everything.
    let mut mix = Positions::START;
    mix.faders = [0.85, 0.75, 0.62, 0.95, 0.5, 0.85];
    mix.knobs[4] = 0.3;
    project.mix = Some(mix);
    let names = ["Intro", "Groove", "Lift", "Fill"];
    for (clip, name) in project.clips.iter_mut().zip(names) {
        clip.name = name.into();
    }

    let chords = |clip: &mut Clip| {
        // A minor, then G major's notes over the same bass scale.
        row(clip, KEYS, "6-------.... .... 5-------........");
        row(clip, KEYS + 1, "5-------........ ................");
        row(clip, KEYS + 3, "5-------........ ................");
        row(clip, KEYS + 2, "................ 5-------........");
        row(clip, KEYS + 4, "................ 5-------........");
    };

    let intro = &mut project.clips[0];
    chords(intro);
    row(intro, HAT, "3.2.4.2.3.2.4.2. 3.2.4.2.3.2.4.32");
    row(intro, KEYS + 7, "..........4..... ..........5...3.");

    let groove = &mut project.clips[1];
    row(groove, KICK, "9.....5...8..... 9.....5.8....4..");
    row(groove, SNARE, "....8.......8..2 ....8..2....8...");
    row(groove, HAT, "5262526252625.62 526252625262....");
    row(groove, OPEN, ".............4.. ............5...");
    row(groove, SHAKER, "..3...3...3...3. ..3...3...3...3.");
    row(groove, BASS, "8--...6-..7-.... ................");
    row(groove, BASS + 3, "..............5- ................");
    row(groove, BASS + 4, "................ 7--...6-..7-....");
    row(groove, BASS + 2, "................ ..............6-");
    row(groove, CONGAS[0], "......6......5.. ......6.........");
    row(groove, CONGAS[1], "...5......5...7. ...5......5..7..");
    row(groove, CONGAS[2], "...........4.... ...........4...6");
    chords(groove);

    let lift = &mut project.clips[2];
    row(lift, KICK, "9...8...9...8... 9...8...9...8.5.");
    row(lift, CLAP, "....8.......8... ....8.......8...");
    row(lift, HAT, "..7...7...7...7. ..7...7...7...7.");
    row(lift, SHAKER, "4252425242524252 4252425242524252");
    row(lift, CRASH, "7............... ................");
    row(lift, BASS, "..7-..7-..7-..7- ................");
    row(lift, BASS + 1, "................ ..7-..7-........");
    row(lift, BASS + 2, "................ ..........7-..7-");
    row(lift, KEYS + 5, "7--..6--........ ................");
    row(lift, KEYS + 7, "..........7----- ................");
    row(lift, KEYS + 8, "................ 7--..6--........");
    row(lift, KEYS + 6, "................ ..........6-----");
    chords(lift);

    let fill = &mut project.clips[3];
    fill.bars = 1;
    row(fill, KICK, "9.....7.........");
    row(fill, SNARE, "....8...5.6.7.89");
    for (tom, pattern) in
        TOMS.iter()
            .zip(["............8.7.", "..........7.....", "........7......."])
    {
        row(fill, *tom, pattern);
    }
    row(fill, BASS, "8--.............");

    let section = |clip, bars, mutes| Section { clip, bars, mutes };
    let all = [false; 4];
    project.song = vec![
        section(0, 4, all),
        section(1, 4, [false, false, false, true]),
        section(1, 4, all),
        section(3, 1, all),
        section(2, 8, all),
        section(1, 2, [true, false, false, false]),
        section(3, 1, all),
        section(2, 8, all),
        section(0, 2, [true, false, false, false]),
    ];
    project
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_is_a_valid_song() {
        let demo = song();
        assert_eq!(Project::from_json(&demo.to_json()), Ok(demo.clone()));
        for clip in &demo.clips {
            assert!(clip
                .notes
                .iter()
                .all(|n| n.beat + n.length <= clip.length()));
        }
        assert!((40.0..120.0).contains(&demo.song_seconds()));
    }
}

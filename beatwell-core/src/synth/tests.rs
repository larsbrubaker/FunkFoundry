//! Plays the engine without a sound card and measures what comes out.

use super::*;
use crate::song::{Note, Project, Section};

const RATE: f32 = 48_000.0;

fn seconds(engine: &mut Engine, time: f32) -> Vec<f32> {
    let mut out = vec![0.0; (time * RATE) as usize * 2];
    // The block size of a small audio buffer.
    out.chunks_mut(256)
        .for_each(|block| engine.render(block, 2));
    out
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn every_pad_of_every_kit_is_heard_and_ends() {
    for kit in 0..kit::KITS.len() {
        for pad in 0..64u8 {
            let (mut tx, mut engine, feedback) = channel(RATE);
            let mut project = Project::new("");
            project.clips[0].kit = kit;
            tx.push(Command::Score(Box::new(Score::new(&project))))
                .unwrap();
            // Dry, so the end of the note is the end of the sound.
            tx.push(Command::Knob(3, 0.0)).unwrap();
            tx.push(Command::Knob(4, 0.0)).unwrap();
            seconds(&mut engine, 0.3);
            tx.push(Command::Strike { pad, velocity: 110 }).unwrap();
            let hit = seconds(&mut engine, 0.3);
            tx.push(Command::Release { pad }).unwrap();
            let loud = peak(&hit);
            let name = kit::label(pad as usize).0;
            println!(
                "kit {kit} pad {pad:>2} {name:<10} peak {loud:.2} rms {:.3}",
                rms(&hit)
            );
            assert!(hit.iter().all(|s| s.is_finite()), "kit {kit} pad {pad}");
            assert!(
                (0.08..=1.0).contains(&loud),
                "kit {kit} pad {pad} {name}: peak {loud}"
            );
            seconds(&mut engine, 6.0);
            assert_eq!(
                feedback.shared.voices.load(Relaxed),
                0,
                "kit {kit} pad {pad} rings on"
            );
        }
    }
}

#[test]
fn harder_hits_are_louder() {
    let play = |velocity| {
        let (mut tx, mut engine, _feedback) = channel(RATE);
        seconds(&mut engine, 0.3);
        tx.push(Command::Strike { pad: 0, velocity }).unwrap();
        peak(&seconds(&mut engine, 0.3))
    };
    assert!(play(120) > play(60) * 1.8);
}

#[test]
fn a_closed_hat_cuts_an_open_one() {
    let ring = |choke: bool| {
        let (mut tx, mut engine, _feedback) = channel(RATE);
        tx.push(Command::Knob(3, 0.0)).unwrap();
        tx.push(Command::Knob(4, 0.0)).unwrap();
        seconds(&mut engine, 0.3);
        tx.push(Command::Strike {
            pad: 3,
            velocity: 120,
        })
        .unwrap();
        seconds(&mut engine, 0.05);
        if choke {
            tx.push(Command::Strike {
                pad: 2,
                velocity: 1,
            })
            .unwrap();
        }
        seconds(&mut engine, 0.08);
        rms(&seconds(&mut engine, 0.05))
    };
    assert!(ring(true) < ring(false) * 0.1);
}

#[test]
fn the_filter_knob_darkens_and_thins() {
    let hats = |knob| {
        let (mut tx, mut engine, _feedback) = channel(RATE);
        tx.push(Command::Knob(0, knob)).unwrap();
        seconds(&mut engine, 0.3);
        tx.push(Command::Strike {
            pad: 2,
            velocity: 120,
        })
        .unwrap();
        let hat = rms(&seconds(&mut engine, 0.1));
        tx.push(Command::Strike {
            pad: 0,
            velocity: 120,
        })
        .unwrap();
        (hat, rms(&seconds(&mut engine, 0.4)))
    };
    let (dark, flat, thin) = (hats(0.1), hats(0.5), hats(0.9));
    assert!(dark.0 < flat.0 * 0.1, "low-pass removes the hat");
    assert!(thin.1 < flat.1 * 0.2, "high-pass removes the kick");
}

#[test]
fn everything_at_once_stays_in_range() {
    let (mut tx, mut engine, _feedback) = channel(RATE);
    for i in 0..6 {
        tx.push(Command::Fader(i, 1.0)).unwrap();
        tx.push(Command::Knob(i, 1.0)).unwrap();
    }
    for pad in 0..64 {
        tx.push(Command::Strike { pad, velocity: 127 }).unwrap();
    }
    let loud = seconds(&mut engine, 2.0);
    assert!(loud.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
}

#[test]
fn a_song_is_played_in_time_and_ends() {
    let (mut tx, mut engine, mut feedback) = channel(RATE);
    let mut project = Project::new("");
    for (clip, pad) in [(0, 5), (1, 6)] {
        project.clips[clip].bars = 1;
        project.clips[clip].put(Note {
            beat: 0.0,
            length: 0.25,
            pad,
            velocity: 99,
        });
    }
    project.song = vec![Section::new(0, 1), Section::new(1, 1)];
    tx.push(Command::Bpm(120.0)).unwrap();
    tx.push(Command::Score(Box::new(Score::new(&project))))
        .unwrap();
    tx.push(Command::Play {
        song: true,
        section: 0,
        beat: 0.0,
    })
    .unwrap();
    // Four beats at 120 are two seconds.
    seconds(&mut engine, 1.9);
    assert_eq!(feedback.strikes.pop(), Ok((5, 99)));
    assert!(feedback.strikes.pop().is_err());
    seconds(&mut engine, 0.2);
    assert_eq!(feedback.strikes.pop(), Ok((6, 99)));
    seconds(&mut engine, 2.0);
    assert!(!feedback.shared.playing.load(Relaxed));
}

#[test]
fn the_tape_gets_the_sound_without_the_click() {
    let (mut tx, mut engine, mut feedback) = channel(RATE);
    let mut tape = feedback.tape.take().unwrap();
    seconds(&mut engine, 0.1);
    assert!(tape.pop().is_err(), "nothing until asked");
    feedback.shared.taping.store(true, Relaxed);
    tx.push(Command::Click(true)).unwrap();
    tx.push(Command::Play {
        song: false,
        section: 0,
        beat: 0.0,
    })
    .unwrap();
    assert!(
        peak(&seconds(&mut engine, 0.5)) > 0.05,
        "the click is heard"
    );
    let taped: Vec<f32> = std::iter::from_fn(|| tape.pop().ok()).flatten().collect();
    assert_eq!(taped.len(), RATE as usize);
    assert!(peak(&taped) < 0.001);
}

#[test]
fn a_full_load_leaves_most_of_the_time_free() {
    let (mut tx, mut engine, _feedback) = channel(RATE);
    for pad in 24..64 {
        tx.push(Command::Strike { pad, velocity: 127 }).unwrap();
    }
    let start = std::time::Instant::now();
    seconds(&mut engine, 1.0);
    let load = start.elapsed().as_secs_f32();
    println!("40 voices use {:.1}% of the audio thread", load * 100.0);
    assert!(load < 0.5);
}

/// How strongly `hz` sounds in the left channel.
fn strength(samples: &[f32], hz: f32) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, frame) in samples.chunks(2).enumerate() {
        let turn = i as f32 * hz / RATE * std::f32::consts::TAU;
        re += frame[0] * turn.cos();
        im += frame[0] * turn.sin();
    }
    re.hypot(im) / samples.len() as f32
}

#[test]
fn the_tune_knob_slides_held_notes_to_the_pitch_of_new_ones() {
    for pad in [32, 48] {
        for kit in 0..kit::KITS.len() {
            let (mut tx, mut engine, _feedback) = channel(RATE);
            let mut project = Project::new("");
            project.clips[0].kit = kit;
            tx.push(Command::Score(Box::new(Score::new(&project))))
                .unwrap();
            tx.push(Command::Knob(3, 0.0)).unwrap();
            tx.push(Command::Knob(4, 0.0)).unwrap();
            seconds(&mut engine, 0.3);
            let kit::Sound::Tone(tone) = kit::sound(kit, pad as usize) else {
                panic!("pad {pad} is a drum");
            };
            let low = 440.0 * 2f32.powf((tone.note as f32 - 69.0) / 12.0);
            let new = low * 2f32.powf(7.0 / 12.0);
            tx.push(Command::Strike { pad, velocity: 110 }).unwrap();
            let before = seconds(&mut engine, 0.2);
            // Up a fifth, while the pad is held.
            tx.push(Command::Knob(5, 0.5 + 7.0 / 24.0)).unwrap();
            let turning = seconds(&mut engine, 0.3);
            let after = seconds(&mut engine, 0.2);
            assert!(strength(&before, low) > strength(&before, new) * 4.0);
            assert!(
                strength(&after, new) > strength(&after, low) * 4.0,
                "kit {kit} pad {pad}"
            );
            let jump = |s: &[f32]| {
                let pairs = s.iter().zip(&s[2..]);
                pairs.fold(0.0f32, |most, (a, b)| most.max((a - b).abs()))
            };
            assert!(jump(&turning) < jump(&before) * 1.6 + 0.01, "a click");
        }
    }
}

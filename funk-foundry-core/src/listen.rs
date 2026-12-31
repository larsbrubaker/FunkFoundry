//! Hears a song for someone who cannot: measures its sound and writes out its notes, as text and a
//! picture. This is how an assistant gives feedback on a tune.

use crate::fft::fft;
use crate::midi::note_name;
use crate::mixdown::{self, What};
use crate::song::{Clip, Project, Snap, BAR, KNOBS, SNAPS, STEP};
use crate::synth::kit::{self, Sound, KITS};
use std::fmt::Write;

const WINDOW: usize = 4096;
const BANKS: [&str; 4] = ["drums", "perc", "bass", "keys"];
const BANDS: [(&str, f32, f32); 6] = [
    ("sub", 20.0, 60.0),
    ("bass", 60.0, 200.0),
    ("low mid", 200.0, 600.0),
    ("mid", 600.0, 2500.0),
    ("presence", 2500.0, 6000.0),
    ("air", 6000.0, 16_000.0),
];
const SILENCE: f32 = -99.0;

type Frame = [f32; 2];

/// Levels are in dB below full scale, loudness in LUFS.
pub struct Measure {
    pub seconds: f32,
    pub peak: f32,
    pub loudness: f32,
    /// Each band's share of the power, in dB.
    pub bands: [f32; 6],
    /// 1 when both sides are the same, 0 when they have nothing in common.
    pub mono: f32,
    /// The share of samples pressed against full scale.
    pub squashed: f32,
}

fn db(power: f32) -> f32 {
    (10.0 * power.max(1e-10).log10()).max(SILENCE)
}

/// The two filters of ITU-R BS.1770 that make a level match what is heard, at 48 kHz.
fn weigh(samples: impl Iterator<Item = f32>) -> Vec<f32> {
    const FILTERS: [([f64; 3], [f64; 2]); 2] = [
        (
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        ),
        ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
    ];
    let mut state = [[0.0f64; 2]; 2];
    samples
        .map(|s| {
            let mut x = s as f64;
            for ((b, a), z) in FILTERS.iter().zip(&mut state) {
                let y = b[0] * x + z[0];
                z[0] = b[1] * x - a[0] * y + z[1];
                z[1] = b[2] * x - a[1] * y;
                x = y;
            }
            x as f32
        })
        .collect()
}

/// Loudness over the parts that are not silence (BS.1770 with both its gates).
fn loudness(frames: &[Frame], rate: u32) -> f32 {
    let sides = [0, 1].map(|side| weigh(frames.iter().map(|f| f[side])));
    let block = (rate as usize * 2 / 5).max(4);
    let power = |from: usize| -> f32 {
        let of = |s: &Vec<f32>| s[from..from + block].iter().map(|x| x * x).sum::<f32>();
        sides.iter().map(of).sum::<f32>() / block as f32
    };
    let last = frames.len().saturating_sub(block);
    let blocks: Vec<f32> = (0..=last)
        .step_by(block / 4)
        .filter(|from| from + block <= frames.len())
        .map(power)
        .collect();
    let mean = |floor: f32| {
        let loud: Vec<f32> = blocks.iter().copied().filter(|p| *p > floor).collect();
        loud.iter().sum::<f32>() / loud.len().max(1) as f32
    };
    let lufs = |power: f32| (db(power) - 0.691).max(SILENCE);
    let audible = mean(10f32.powf((-70.0 + 0.691) / 10.0));
    lufs(mean(audible * 0.1))
}

/// The power at each frequency of a window starting at `from`.
fn spectrum(frames: &[Frame], from: usize) -> Vec<f32> {
    let mut re: Vec<f32> = (0..WINDOW)
        .map(|i| {
            let [l, r] = frames.get(from + i).copied().unwrap_or_default();
            let turn = std::f32::consts::TAU * i as f32 / WINDOW as f32;
            (l + r) * 0.5 * (0.5 - 0.5 * turn.cos())
        })
        .collect();
    let mut im = vec![0.0; WINDOW];
    fft(&mut re, &mut im);
    (0..WINDOW / 2)
        .map(|k| re[k] * re[k] + im[k] * im[k])
        .collect()
}

pub fn measure(frames: &[Frame], rate: u32) -> Measure {
    let peak = frames.iter().flatten().fold(0.0f32, |m, s| m.max(s.abs()));
    let mut bands = [0.0f32; 6];
    for from in (0..frames.len()).step_by(WINDOW) {
        for (k, power) in spectrum(frames, from).iter().enumerate() {
            let hz = k as f32 * rate as f32 / WINDOW as f32;
            if let Some(band) = BANDS
                .iter()
                .position(|(_, lo, hi)| (*lo..*hi).contains(&hz))
            {
                bands[band] += power;
            }
        }
    }
    let total = bands.iter().sum::<f32>().max(1e-20);
    let sum = |f: fn(&Frame) -> f32| frames.iter().map(|x| f(x) as f64).sum::<f64>();
    let (left, right) = (sum(|f| f[0] * f[0]), sum(|f| f[1] * f[1]));
    let squashed = frames.iter().flatten().filter(|s| s.abs() > 0.93).count();
    Measure {
        seconds: frames.len() as f32 / rate as f32,
        peak: db(peak * peak),
        loudness: loudness(frames, rate),
        bands: bands.map(|b| db(b / total)),
        mono: (sum(|f| f[0] * f[1]) / (left * right).sqrt().max(1e-20)) as f32,
        squashed: squashed as f32 / (frames.len() * 2).max(1) as f32,
    }
}

fn describe(m: &Measure) -> String {
    let mut out = format!(
        "{:.1} s, loudness {:.1} LUFS, peak {:.1} dBFS, squashed {:.2}%, left/right alike {:.2}\n",
        m.seconds,
        m.loudness,
        m.peak,
        m.squashed * 100.0,
        m.mono
    );
    for ((name, lo, hi), level) in BANDS.iter().zip(m.bands) {
        let bar = "#".repeat((level + 40.0).max(0.0) as usize / 2);
        let _ = writeln!(out, "  {name:<9}{lo:>6}-{hi:<6} Hz {level:>6.1} dB  {bar}");
    }
    out
}

/// A song's sound and what there is to say about it.
pub struct Heard {
    pub report: String,
    pub picture: Picture,
}

/// Top-down RGBA pixels.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn collect(project: &Project, what: What, banks: [bool; 4]) -> Result<Vec<Frame>, String> {
    let mut frames = Vec::new();
    mixdown::play(project, what, banks, |block| {
        frames.extend_from_slice(block);
        Ok(())
    })?;
    Ok(frames)
}

/// Plays the song, or its fullest clip while it has no sections, and reports on it.
pub fn song(project: &Project) -> Result<Heard, String> {
    let fullest = (0..project.clips.len())
        .max_by_key(|i| (project.clips[*i].notes.len(), usize::MAX - i))
        .unwrap_or(0);
    let what = if project.song.is_empty() {
        What::Clip(fullest)
    } else {
        What::Song
    };
    let frames = collect(project, what, [true; 4])?;
    let whole = measure(&frames, mixdown::RATE);
    let mut out = format!(
        "SONG \"{}\"  {:.0} BPM, swing {:.0}%\n\n",
        project.name, project.bpm, project.swing
    );
    if what != What::Song {
        let _ = writeln!(
            out,
            "No sections yet: this is \"{}\" once.\n",
            project.clips[fullest].name
        );
    }
    let _ = writeln!(out, "MIX  {}", describe(&whole));

    out.push_str("BANKS, each alone\n");
    let mut alone = [SILENCE; 4];
    for bank in 0..4 {
        let frames = collect(project, what, std::array::from_fn(|b| b == bank))?;
        alone[bank] = measure(&frames, mixdown::RATE).loudness;
        let _ = writeln!(out, "  {:<6}{:>6.1} LUFS", BANKS[bank], alone[bank]);
    }

    let mut edges = Vec::new();
    let mut levels = Vec::new();
    if what == What::Song {
        out.push_str("\nSECTIONS\n");
        let per_beat = 60.0 / project.bpm as f64;
        let mut at = 0.0;
        for (i, section) in project.song.iter().enumerate() {
            let clip = &project.clips[section.clip];
            let end = at + section.bars as f64 * BAR * per_beat;
            let frame = |t: f64| ((t * mixdown::RATE as f64) as usize).min(frames.len());
            let level = loudness(&frames[frame(at)..frame(end)], mixdown::RATE);
            let muted: Vec<&str> = (0..4)
                .filter(|b| section.mutes[*b])
                .map(|b| BANKS[b])
                .collect();
            let _ = writeln!(
                out,
                "  {:>2}  {:>6.1} s  {:<16} {:>3} bars {:>6.1} LUFS  {}",
                i + 1,
                at,
                clip.name,
                section.bars,
                level,
                if muted.is_empty() {
                    String::new()
                } else {
                    format!("without {}", muted.join(", "))
                }
            );
            edges.push(at as f32);
            levels.push(level);
            at = end;
        }
    }

    out.push_str("\nCLIPS  one column a sixteenth, | a bar; o soft, x medium, X hard, - held\n");
    for clip in project.clips.iter().filter(|c| !c.notes.is_empty()) {
        write_clip(&mut out, project, clip);
        for (i, name) in KNOBS.iter().enumerate() {
            let turns = clip.turns.iter().filter(|t| t.knob as usize == i);
            let values: Vec<f32> = turns.map(|t| t.value * 100.0).collect();
            if !values.is_empty() {
                let low = values.iter().copied().fold(f32::MAX, f32::min);
                let high = values.iter().copied().fold(0.0, f32::max);
                let _ = writeln!(out, "    {name} turned, {low:.0} to {high:.0}%");
            }
        }
    }
    out.push_str("\nWORTH A LOOK\n");
    let remarks = remarks(project, &whole, alone, &levels);
    for remark in &remarks {
        let _ = writeln!(out, "  - {remark}");
    }
    if remarks.is_empty() {
        out.push_str("  nothing the numbers can tell\n");
    }
    Ok(Heard {
        report: out,
        picture: picture(&frames, mixdown::RATE, &edges),
    })
}

/// Reports on a recording, of which only the sound is known.
pub fn recording(name: &str, frames: &[Frame], rate: u32) -> Heard {
    Heard {
        report: format!("RECORDING {name}\n\n{}", describe(&measure(frames, rate))),
        picture: picture(frames, rate, &[]),
    }
}

fn kit_name(kit: usize, pad: usize) -> String {
    match kit::sound(kit, pad) {
        Sound::Tone(tone) => note_name(tone.note),
        Sound::Drum(_) | Sound::Sample(_) => kit::label(pad).0,
    }
}

fn pad_name(project: &Project, kit: usize, pad: usize) -> String {
    match project.sound(pad) {
        Some(sound) if sound.sample.is_some() => sound.name().chars().take(11).collect(),
        _ => kit_name(kit, pad),
    }
}

fn write_clip(out: &mut String, project: &Project, clip: &Clip) {
    let bpm = project.bpm;
    let velocities = clip.notes.iter().map(|n| n.velocity);
    // How far notes sit from the grid; swing is not counted, being added later.
    let off: f64 = clip
        .notes
        .iter()
        // Triplets and the like are meant, not loose.
        .filter(|n| {
            let on = |s: &Snap| (n.beat - s.round(n.beat)).abs() < 1e-4;
            !SNAPS.iter().any(on)
        })
        .map(|n| (n.beat - (n.beat / STEP).round() * STEP).abs())
        .sum::<f64>()
        / clip.notes.len() as f64;
    let _ = writeln!(
        out,
        "\n  \"{}\"  {} bars, {}, {} notes, velocity {}-{}, {:.0} ms off the grid",
        clip.name,
        clip.bars,
        KITS[clip.kit],
        clip.notes.len(),
        velocities.clone().min().unwrap_or(0),
        velocities.max().unwrap_or(0),
        off * 60_000.0 / bpm as f64
    );
    let steps = clip.bars * 16;
    for pad in (0..64usize).rev() {
        let mut row = vec!['.'; steps];
        for note in clip.notes.iter().filter(|n| n.pad as usize == pad) {
            let at = (note.beat / STEP).round() as usize % steps;
            if pad >= 32 {
                let end = at + (note.length / STEP).round().max(1.0) as usize;
                for cell in &mut row[at + 1..end.clamp(at + 1, steps)] {
                    if *cell == '.' {
                        *cell = '-';
                    }
                }
            }
            row[at] = match note.velocity {
                0..=59 => 'o',
                60..=104 => 'x',
                _ => 'X',
            };
        }
        if row.iter().any(|c| *c != '.') {
            let bars: Vec<String> = row.chunks(16).map(|bar| bar.iter().collect()).collect();
            let _ = writeln!(
                out,
                "    {:<11}|{}|",
                pad_name(project, clip.kit, pad),
                bars.join("|")
            );
        }
    }
}

/// What the numbers alone give away. Taste is left to whoever reads them.
fn remarks(project: &Project, whole: &Measure, alone: [f32; 4], levels: &[f32]) -> Vec<String> {
    let mut out = Vec::new();
    if whole.squashed > 0.002 {
        out.push(format!(
            "{:.1}% of the sound is pressed against the limit: lower MASTER or DRIVE",
            whole.squashed * 100.0
        ));
    }
    if whole.loudness > SILENCE && whole.loudness < -20.0 {
        out.push(format!(
            "at {:.0} LUFS it is much quieter than released music (-14 or so): raise MASTER",
            whole.loudness
        ));
    }
    let loudest = (0..4)
        .max_by(|a, b| alone[*a].total_cmp(&alone[*b]))
        .unwrap_or(0);
    for bank in 0..4 {
        let below = alone[loudest] - alone[bank];
        if alone[bank] > -70.0 && below > 14.0 {
            out.push(format!(
                "{} are {below:.0} dB under {} and will hardly be heard",
                BANKS[bank], BANKS[loudest]
            ));
        }
        if alone[bank] <= -70.0 {
            out.push(format!("there is no {} at all", BANKS[bank]));
        }
    }
    if whole.bands[0].max(whole.bands[1]) < -12.0 {
        out.push("there is little below 200 Hz: a bass line or kick would give it weight".into());
    }
    if whole.bands[4].max(whole.bands[5]) < -32.0 {
        out.push("it is dark: hats, shaker or an opener filter would add air".into());
    }
    for clip in project.clips.iter().filter(|c| c.notes.len() > 7) {
        let first = clip.notes[0].velocity;
        if clip.notes.iter().all(|n| n.velocity.abs_diff(first) < 4) {
            out.push(format!(
                "every note of \"{}\" is equally hard: softer in-between notes make a groove",
                clip.name
            ));
        }
        let half = clip.length() / 2.0;
        let repeats = |n: &crate::song::Note| {
            let twin = if n.beat < half {
                n.beat + half
            } else {
                n.beat - half
            };
            clip.notes
                .iter()
                .any(|m| m.pad == n.pad && (m.beat - twin).abs() < 0.02)
        };
        if clip.bars > 1 && clip.notes.iter().all(repeats) {
            out.push(format!(
                "both halves of \"{}\" are the same: a change at the end would turn it around",
                clip.name
            ));
        }
    }
    if levels.len() > 2 {
        let highest = levels.iter().copied().fold(SILENCE, f32::max);
        let lowest = levels.iter().copied().fold(0.0, f32::min);
        if highest - lowest < 2.0 {
            out.push(
                "every section is about as loud as the others: drop a bank out somewhere".into(),
            );
        }
    }
    if let Some(i) = project.song.iter().position(|s| s.bars > 16) {
        out.push(format!(
            "section {} goes on for more than 16 bars without a change",
            i + 1
        ));
    }
    out
}

/// Frequencies over time (40 Hz to 16 kHz, low at the bottom) with the waveform under them, and a
/// line where each section starts.
fn picture(frames: &[Frame], rate: u32, edges: &[f32]) -> Picture {
    const WIDTH: usize = 1200;
    const TOP: usize = 400;
    const HEIGHT: usize = 520;
    let mut rgba = [12u8, 13, 20, 255].repeat(WIDTH * HEIGHT);
    let mut set = |x: usize, y: usize, color: [u8; 3]| {
        rgba[(y * WIDTH + x) * 4..][..3].copy_from_slice(&color);
    };
    let per_column = (frames.len() as f64 / WIDTH as f64).max(1.0);
    for x in 0..WIDTH {
        let from = (x as f64 * per_column) as usize;
        let powers = spectrum(frames, from);
        for y in 0..TOP {
            let hz = 40.0 * 400f32.powf(1.0 - y as f32 / TOP as f32);
            let k = (hz * WINDOW as f32 / rate as f32) as usize;
            let level = db(powers.get(k).copied().unwrap_or(0.0) / (WINDOW as f32 / 4.0).powi(2));
            let heat = ((level + 80.0) / 70.0).clamp(0.0, 1.0);
            let glow = |start: f32, slope: f32| ((heat - start) * slope).clamp(0.0, 1.0);
            let color = [
                glow(0.35, 2.2),
                glow(0.55, 2.2),
                (heat * 1.6).min(1.0) - glow(0.4, 1.2),
            ];
            set(x, y, color.map(|c| (12.0 + c * 243.0) as u8));
        }
        let to = ((from + per_column as usize).max(from + 1)).min(frames.len());
        let loud = frames
            .get(from..to)
            .unwrap_or(&[])
            .iter()
            .flatten()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        let middle = (TOP + HEIGHT) / 2;
        let reach = (loud * 56.0) as usize;
        (middle - reach..=middle + reach).for_each(|y| set(x, y, [76, 201, 240]));
    }
    for edge in edges {
        let x = (*edge as f64 * rate as f64 / per_column) as usize;
        if x < WIDTH {
            (0..HEIGHT).for_each(|y| set(x, y, [255, 255, 255]));
        }
    }
    Picture {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, level: f32) -> Vec<Frame> {
        (0..48_000 * 2)
            .map(|i| [level * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin(); 2])
            .collect()
    }

    /// The standard's own reference: a 997 Hz sine at full scale in one channel is -3.01 LUFS.
    #[test]
    fn loudness_agrees_with_the_standard() {
        let one_side: Vec<Frame> = tone(997.0, 1.0).iter().map(|f| [f[0], 0.0]).collect();
        let heard = loudness(&one_side, 48_000);
        assert!((heard + 3.01).abs() < 0.1, "{heard}");
    }

    #[test]
    fn a_tone_is_found_in_its_band() {
        let m = measure(&tone(100.0, 0.5), 48_000);
        assert!(m.bands[1] > -0.1 && m.bands[3] < -30.0);
        assert!((m.peak + 6.0).abs() < 0.1 && m.mono > 0.99);
    }

    #[test]
    fn the_demo_is_heard_section_by_section() {
        let heard = song(&crate::demo::song()).unwrap();
        println!("{}", heard.report);
        assert!(heard.report.contains("SECTIONS") && heard.report.contains("KICK"));
        let picture = heard.picture;
        assert_eq!(
            picture.rgba.len(),
            (picture.width * picture.height * 4) as usize
        );
    }

    #[test]
    fn silence_and_nothing_at_all_are_no_trouble() {
        assert_eq!(measure(&[], 48_000).seconds, 0.0);
        assert!(measure(&tone(100.0, 0.0), 48_000).loudness <= -70.0);
        assert!(song(&Project::new("Empty")).is_ok());
    }
}

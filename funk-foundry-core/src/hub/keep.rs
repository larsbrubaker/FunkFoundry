//! Keeping what was just played though REC was off: every hit is remembered for a while.

use super::State;
use crate::session::Session;
use crate::song::{Note, BAR, CLIPS, MAX_BARS, SHORTEST, STEP, TEMPO_RANGE};
use std::sync::atomic::Ordering::Relaxed;
use web_time::{Duration, Instant};

const REMEMBERED: usize = 1024;
/// A rest this long means that a new phrase begins.
const REST: Duration = Duration::from_millis(2500);

/// A hit that was not recorded.
pub(super) struct Played {
    pad: usize,
    velocity: u8,
    at: Instant,
    /// How long the pad was held, once it is let go.
    held: Option<Duration>,
    /// What it was played to, if anything.
    along: Option<Along>,
}

#[derive(Clone, Copy)]
struct Along {
    clip: usize,
    beat: f64,
    clock: f64,
    bpm: f32,
}

impl Played {
    /// How long it was held, in beats.
    fn length(&self, bpm: f32) -> f64 {
        let held = self.held.unwrap_or_default().as_secs_f64();
        (held * bpm as f64 / 60.0).max(SHORTEST)
    }

    fn note(&self, beat: f64, bpm: f32) -> Note {
        Note {
            beat,
            length: self.length(bpm).min(MAX_BARS as f64 * BAR),
            pad: self.pad as u8,
            velocity: self.velocity,
        }
    }
}

/// How well hits at `times` (seconds from the first) fall on the sixteenths of a tempo, and better
/// still on its eighths and beats: from -1 to 1.
fn fit(times: &[f64], bpm: f64) -> f64 {
    let on = |beats: f64| {
        let turns = times.iter().map(|t| (t * bpm / 60.0 / beats).fract());
        let sum: f64 = turns.map(|t| (t * std::f64::consts::TAU).cos()).sum();
        sum / times.len() as f64
    };
    (on(STEP) + 0.2 * on(STEP * 2.0) + 0.1 * on(1.0)) / 1.3
}

/// The tempo hits were played at. The same rhythm can be counted at half or twice the speed, so
/// among those that fit it is the one nearest to `usual`.
fn tempo_of(times: &[f64], usual: f32) -> f32 {
    // Three hits fit nearly any tempo.
    if times.len() < 4 {
        return usual;
    }
    let steps = ((TEMPO_RANGE.1 - TEMPO_RANGE.0) * 4.0) as usize;
    let score = |bpm: f32| {
        let away = (bpm / usual).log2() as f64;
        fit(times, bpm as f64) - away * away
    };
    (0..=steps)
        .map(|i| TEMPO_RANGE.0 + i as f32 / 4.0)
        .max_by(|a, b| score(*a).total_cmp(&score(*b)))
        .unwrap_or(usual)
}

impl State {
    /// Remembers a hit that is not being recorded.
    pub(super) fn remember_hit(&mut self, pad: usize, velocity: u8) {
        let bpm = self.session.project.bpm;
        let along = self
            .shared()
            .filter(|s| s.playing.load(Relaxed))
            .map(|s| Along {
                clip: s.clip.load(Relaxed) as usize,
                beat: s.beat(),
                clock: s.clock(),
                bpm,
            });
        self.remember(Played {
            pad,
            velocity,
            at: Instant::now(),
            held: None,
            along,
        });
    }

    pub(super) fn remember_roll(
        &mut self,
        pad: usize,
        velocity: u8,
        place: Option<(usize, f64, u32, f64)>,
        length: f64,
    ) {
        let bpm = self.session.project.bpm;
        let held = Duration::from_secs_f64(length * 60.0 / bpm as f64);
        // So does the hit before it, which has just ended.
        let last = self.played.iter_mut().rev().find(|p| p.pad == pad);
        if let Some(played) = last {
            played.held.get_or_insert(held);
        }
        self.remember(Played {
            pad,
            velocity,
            at: Instant::now(),
            held: Some(held),
            along: place.map(|(clip, beat, _, clock)| Along {
                clip,
                beat,
                clock,
                bpm,
            }),
        });
    }

    fn remember(&mut self, played: Played) {
        if self.played.len() == REMEMBERED {
            self.played.pop_front();
        }
        self.played.push_back(played);
    }

    pub(super) fn remember_release(&mut self, pad: usize) {
        let last = self.played.iter_mut().rev().find(|p| p.pad == pad);
        if let Some(played) = last.filter(|p| p.held.is_none()) {
            played.held = Some(played.at.elapsed());
        }
    }

    /// Whether something was played that [`Self::keep`] would keep.
    pub fn can_keep(&self) -> bool {
        !self.played.is_empty()
    }

    /// Writes what was last played into a clip: the one it was played along with, or else an empty
    /// one, which then plays.
    pub fn keep(&mut self) {
        let Some(last) = self.played.back() else {
            self.hint = Some("Nothing to keep yet: play something on the pads first".into());
            return;
        };
        let kept = match last.along {
            Some(along) => self.keep_along(along),
            None => self.keep_phrase(),
        };
        if kept {
            self.played.clear();
        }
    }

    /// Adds the last time round to the clip it was played along with.
    fn keep_along(&mut self, last: Along) -> bool {
        let (snap, swing) = (self.snap, self.session.project.swing);
        let length = self.session.project.clips[last.clip].length();
        let notes: Vec<Note> = self
            .played
            .iter()
            .filter_map(|p| Some((p, p.along?)))
            .filter(|(_, a)| a.clip == last.clip && a.clock > last.clock - length)
            // Not what was played to the count-in, unless it came just early.
            .filter(|(_, a)| a.beat > -STEP / 2.0)
            .map(|(p, a)| {
                let beat = a.beat.max(0.0);
                let beat = snap.map_or(beat, |s| s.nearest(beat, swing));
                p.note(if beat >= length { 0.0 } else { beat }, a.bpm)
            })
            .collect();
        if notes.is_empty() {
            return false;
        }
        self.edit(|session| {
            session.checkpoint();
            let clip = &mut session.project.clips[last.clip];
            for note in &notes {
                clip.put(*note);
            }
            session.touch();
        });
        let name = &self.session.project.clips[last.clip].name;
        self.hint = Some(format!("Kept: {} in {name}", count(notes.len())));
        true
    }

    /// Makes a clip of the last phrase, which was played to nothing.
    fn keep_phrase(&mut self) -> bool {
        let empty = |session: &Session| {
            let mut slots = std::iter::once(session.clip).chain(0..CLIPS);
            slots.find(|i| session.project.clips[*i].vacant())
        };
        let Some(to) = empty(&self.session) else {
            self.hint = Some("All eight clips are in use: clear one to keep this in".into());
            return false;
        };
        let mut phrase: Vec<&Played> = Vec::new();
        for played in self.played.iter().rev() {
            let rest = |next: &&Played| next.at.duration_since(played.at) > REST;
            if played.along.is_some() || phrase.last().is_some_and(rest) {
                break;
            }
            phrase.push(played);
        }
        phrase.reverse();
        let first = phrase[0].at;
        let time = |p: &Played| p.at.duration_since(first).as_secs_f64();
        let times: Vec<f64> = phrase.iter().map(|p| time(p)).collect();
        let usual = self.session.project.bpm;
        let bpm = tempo_of(&times, usual);
        let beats = |seconds: f64| seconds * bpm as f64 / 60.0;
        // The last hit is often the first beat of a bar that was not played.
        let end = beats(times[times.len() - 1]);
        let played = ((end - 0.3) / BAR).ceil().max(1.0) as usize;
        let bars = played.next_power_of_two().min(MAX_BARS);
        // Of a long one, the last bars.
        let skipped = played.saturating_sub(MAX_BARS);
        let (snap, swing) = (self.snap, self.session.project.swing);
        let length = bars as f64 * BAR;
        let notes: Vec<Note> = phrase
            .iter()
            .filter_map(|p| {
                let beat = beats(time(p)) - skipped as f64 * BAR;
                let snapped = snap.map_or(beat, |s| s.nearest(beat.max(0.0), swing));
                let fits = beat > -STEP / 2.0 && snapped < length;
                fits.then(|| p.note(snapped.max(0.0), bpm))
            })
            .collect();

        let fresh = self.session.project.clips.iter().all(|c| c.vacant());
        if fresh {
            // Nothing else goes by the tempo yet.
            self.set_bpm(bpm);
        }
        if self.session.song_mode {
            self.set_song_mode(false);
        }
        self.edit(|session| {
            session.checkpoint();
            let kit = session.current().kit;
            let clip = &mut session.project.clips[to];
            clip.kit = kit;
            clip.bars = bars;
            for note in &notes {
                clip.put(*note);
            }
            session.touch();
        });
        self.select_clip(to);
        self.start(false, 0.0);
        let tempo = if fresh || (bpm - usual).abs() < 1.0 {
            format!("at {bpm:.0} BPM")
        } else {
            format!("played at about {bpm:.0} BPM, now at the song's {usual:.0}")
        };
        let name = &self.session.project.clips[to].name;
        let what = count(notes.len());
        self.hint = Some(format!("Kept: {what} in {name}, {tempo}"));
        true
    }
}

fn count(notes: usize) -> String {
    format!("{notes} note{}", if notes == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::super::Hub;
    use super::*;
    use crate::synth::channel;
    use crate::Layout;

    /// A boom-bap bar: the beats of each hit, and its pad.
    const BEAT: [(f64, usize); 7] = [
        (0.0, 0),
        (0.75, 2),
        (1.0, 1),
        (1.75, 0),
        (2.5, 0),
        (3.0, 1),
        (3.5, 2),
    ];

    /// Hits at `bars` bars of the beat at a tempo, each a little off.
    fn play(state: &mut State, bars: usize, bpm: f64, loose: f64) {
        let start = Instant::now();
        for bar in 0..bars {
            for (i, (beat, pad)) in BEAT.into_iter().enumerate() {
                let off = loose * ((bar * 7 + i) as f64 * 2.4).sin();
                let seconds = (bar as f64 * BAR + beat) * 60.0 / bpm + off + 0.05;
                state.played.push_back(Played {
                    pad,
                    velocity: 100,
                    at: start + Duration::from_secs_f64(seconds),
                    held: Some(Duration::from_millis(80)),
                    along: None,
                });
            }
        }
    }

    fn beats(state: &State) -> Vec<(f64, usize)> {
        let notes = &state.session.current().notes;
        notes.iter().map(|n| (n.beat, n.pad as usize)).collect()
    }

    #[test]
    fn a_beat_played_freely_becomes_a_clip_at_its_own_tempo() {
        for bpm in [72.0, 88.0, 96.0, 113.0, 128.0] {
            for loose in [0.0, 0.012] {
                let hub = Hub::new(Layout::default());
                let mut state = hub.lock();
                play(&mut state, 2, bpm, loose);
                state.keep();
                let found = state.session.project.bpm as f64;
                assert!((found - bpm).abs() < bpm * 0.012, "{bpm}: {found}");
                assert_eq!(state.session.current().bars, 2);
                let second = BEAT.map(|(beat, pad)| (beat + BAR, pad));
                assert_eq!(beats(&state), [BEAT, second].concat(), "{bpm} {loose}");
                assert!(!state.can_keep());
                state.undo();
                assert!(state.session.current().notes.is_empty());
            }
        }
    }

    #[test]
    fn it_fits_the_tempo_of_a_song_that_has_one() {
        let hub = Hub::new(Layout::default());
        let mut state = hub.lock();
        state.session.project.clips[0].put(Note {
            beat: 0.0,
            length: STEP,
            pad: 0,
            velocity: 100,
        });
        play(&mut state, 1, 104.0, 0.0);
        state.keep();
        assert_eq!(state.session.project.bpm, 96.0);
        assert_eq!(state.session.clip, 1, "the first empty one");
        assert_eq!(beats(&state), BEAT);
        assert!(state.hint.as_ref().unwrap().contains("104"));
    }

    #[test]
    fn only_the_last_phrase_is_kept_and_only_its_last_eight_bars() {
        let hub = Hub::new(Layout::default());
        let mut state = hub.lock();
        play(&mut state, 1, 96.0, 0.0);
        let after = Duration::from_secs(20);
        let earlier: Vec<Played> = state.played.drain(..).collect();
        play(&mut state, 11, 96.0, 0.0);
        state.played.iter_mut().for_each(|p| p.at += after);
        earlier
            .into_iter()
            .rev()
            .for_each(|p| state.played.push_front(p));
        state.keep();
        assert_eq!(state.session.current().bars, 8);
        assert_eq!(state.session.current().notes.len(), 8 * BEAT.len());
        assert_eq!(beats(&state)[..7], BEAT);
    }

    #[test]
    fn hits_over_a_loop_go_into_it_where_they_were_heard() {
        let hub = Hub::new(Layout::default());
        let (remote, mut engine, _feedback) = channel(48_000.0);
        hub.lock().attach(remote, "test".into());
        hub.lock().set_bpm(120.0);
        let mut run = |beats: f64| {
            for _ in 0..(beats * 24_000.0 / 128.0).round() as usize {
                engine.render(&mut [0.0; 256], 2);
            }
        };
        hub.lock().play();
        run(1.02);
        hub.lock().strike(5, 90);
        // The next time round, which is what counts.
        run(8.0);
        hub.lock().strike(6, 90);
        run(2.0);
        hub.lock().strike(7, 90);
        assert!(hub.lock().session.current().notes.is_empty());
        hub.lock().keep();
        assert_eq!(beats(&hub.lock()), [(1.0, 6), (3.0, 7)]);
        hub.lock().keep();
        assert_eq!(hub.lock().session.current().notes.len(), 2);
    }

    #[test]
    fn with_no_room_nothing_is_lost() {
        let hub = Hub::new(Layout::default());
        let mut state = hub.lock();
        for clip in &mut state.session.project.clips {
            clip.put(Note {
                beat: 0.0,
                length: STEP,
                pad: 0,
                velocity: 100,
            });
        }
        play(&mut state, 1, 96.0, 0.0);
        state.keep();
        assert!(state.can_keep());
        assert!(state.hint.as_ref().unwrap().contains("clear one"));
    }
}

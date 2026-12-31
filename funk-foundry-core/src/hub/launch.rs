//! Pads as clip launchers. Pads 1 to 8 start clips on the next bar, 9 to 12 drop a bank out or back
//! in when the clip next begins. Recorded, how long each was left playing becomes the song.

use super::{Cue, State};
use crate::song::{Section, BAR, CLIPS, MAX_SECTIONS, MAX_SECTION_BARS};
use crate::synth::Command;
use std::sync::atomic::Ordering::Relaxed;

/// Closer than this, in beats, two moments are one.
const SAME: f64 = 0.01;

impl State {
    pub fn set_launching(&mut self, on: bool) {
        self.finish_performance();
        if self.recording {
            self.set_recording(false);
        }
        self.launching = on;
        self.mutes = [false; 4];
        self.send(Command::Mutes(self.mutes));
    }

    /// Whether launches are being recorded.
    pub fn performing(&self) -> bool {
        self.performance.is_some()
    }

    pub(super) fn launch_pad(&mut self, i: usize) {
        match i {
            0..CLIPS => self.launch(i),
            8..12 => self.toggle_mute(i - 8),
            _ => {}
        }
    }

    pub fn launch(&mut self, clip: usize) {
        if self.session.song_mode {
            self.set_song_mode(false);
        }
        self.session.clip = clip;
        let Some(shared) = self.shared() else {
            return;
        };
        let (clock, beat) = (shared.clock(), shared.beat());
        let sounding = shared.clip.load(Relaxed) as usize;
        if !self.playing() {
            self.send(Command::Select(clip as u8));
            self.start(false, 0.0);
            self.cue(clip, clock);
            return;
        }
        self.send(Command::Launch(clip as u8));
        let length = self.session.project.clips[sounding].length();
        let end = (((beat / BAR).floor() + 1.0) * BAR).min(length);
        self.cue(clip, clock + end - beat);
    }

    /// Notes a launch. One that was still waiting for the same moment is replaced.
    fn cue(&mut self, clip: usize, start: f64) {
        let mutes = self.mutes;
        if let Some(cues) = &mut self.performance {
            cues.retain(|c| c.start < start - SAME);
            cues.push(Cue { clip, mutes, start });
        }
    }

    fn toggle_mute(&mut self, bank: usize) {
        self.mutes[bank] = !self.mutes[bank];
        self.send(Command::Mutes(self.mutes));
        let mutes = self.mutes;
        let Some(shared) = self.shared() else {
            return;
        };
        let (clock, beat) = (shared.clock(), shared.beat());
        let sounding = shared.clip.load(Relaxed) as usize;
        let length = self.session.project.clips[sounding].length();
        let playing = self.playing();
        if let Some(last) = self.performance.as_mut().and_then(|cues| cues.last_mut()) {
            let clip = last.clip;
            if last.start > clock + SAME {
                // It waits for a launch that is coming anyway.
                last.mutes = mutes;
            } else if playing {
                self.cue(clip, clock + length - beat);
            }
        }
    }

    pub(super) fn toggle_performance(&mut self) {
        if self.performing() {
            self.finish_performance();
            return;
        }
        if self.session.song_mode {
            self.set_song_mode(false);
        }
        self.performance = Some(Vec::new());
        if let Some(shared) = self.shared().filter(|s| s.playing.load(Relaxed)) {
            // What is playing already counts from when it next begins.
            let (clock, beat) = (shared.clock(), shared.beat());
            let clip = shared.clip.load(Relaxed) as usize;
            let length = self.session.project.clips[clip].length();
            self.cue(clip, clock + length - beat);
        }
        self.hint = Some("Launch clips: each stays in the song for as long as you let it".into());
    }

    /// Adds what was launched to the end of the song.
    pub(super) fn finish_performance(&mut self) {
        let Some(cues) = self.performance.take() else {
            return;
        };
        let end = self.shared().map_or(0.0, |s| s.clock());
        let ends = cues.iter().skip(1).map(|c| c.start).chain([f64::MAX]);
        let sections: Vec<Section> = cues
            .iter()
            .zip(ends)
            .filter_map(|(cue, next)| {
                // The last one goes on to the end of the bar it was stopped in; stopping a little
                // after a bar line means that line.
                let beats = if next < end + BAR && next != f64::MAX {
                    next - cue.start
                } else {
                    ((end - cue.start - 0.6) / BAR).ceil() * BAR
                };
                let heard = end > cue.start + SAME;
                let bars = ((beats / BAR).round() as usize).clamp(1, MAX_SECTION_BARS);
                heard.then_some(Section {
                    clip: cue.clip,
                    bars,
                    mutes: cue.mutes,
                })
            })
            .collect();
        if sections.is_empty() {
            return;
        }
        let count = sections.len();
        let room = MAX_SECTIONS - self.session.project.song.len();
        self.edit(|session| {
            session.checkpoint();
            session.project.song.extend(sections.into_iter().take(room));
            session.touch();
            session.drop_idle_checkpoint();
        });
        self.hint = Some(if count > room {
            format!("The song is full: {room} of {count} sections were added")
        } else if count == 1 {
            "1 section was added to the song".into()
        } else {
            format!("{count} sections were added to the song")
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Hub;
    use crate::synth::{channel, Engine, Feedback};
    use crate::Layout;

    struct Rig {
        hub: Hub,
        engine: Engine,
        _feedback: Feedback,
    }

    impl Rig {
        fn new() -> Self {
            let hub = Hub::new(Layout::default());
            let (remote, engine, feedback) = channel(48_000.0);
            hub.lock().attach(remote, "test".into());
            hub.lock().set_bpm(120.0);
            hub.lock().set_launching(true);
            Self {
                hub,
                engine,
                _feedback: feedback,
            }
        }

        /// Half a second a beat.
        fn beats(&mut self, beats: f64) {
            for _ in 0..(beats * 24_000.0 / 128.0).round() as usize {
                self.engine.render(&mut [0.0; 256], 2);
            }
        }

        fn hit(&self, pad: usize) {
            self.hub.lock().strike(pad, 100);
        }

        fn song(&self) -> Vec<(usize, usize)> {
            let state = self.hub.lock();
            let song = &state.session.project.song;
            song.iter().map(|s| (s.clip, s.bars)).collect()
        }
    }

    #[test]
    fn the_time_between_launches_becomes_the_song() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.beats(3.0);
        rig.hit(0);
        // Three bars, a slip corrected in time, one bar, then two.
        rig.beats(10.5);
        rig.hit(5);
        rig.hit(2);
        rig.beats(4.0);
        rig.hit(0);
        rig.beats(9.7);
        rig.hub.lock().toggle_record();
        assert_eq!(rig.song(), [(0, 3), (2, 1), (0, 2)]);
        assert!(rig.hub.lock().playing(), "the music goes on");
        rig.hub.lock().undo();
        assert!(rig.song().is_empty());
    }

    #[test]
    fn a_launch_that_was_never_heard_is_left_out() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(0);
        rig.beats(5.0);
        rig.hit(1);
        rig.hub.lock().stop();
        assert_eq!(rig.song(), [(0, 2)]);
    }

    #[test]
    fn dropping_a_bank_out_starts_a_section() {
        let mut rig = Rig::new();
        rig.hub.lock().toggle_record();
        rig.hit(0);
        rig.beats(5.0);
        rig.hit(8);
        rig.beats(10.0);
        rig.hub.lock().stop();
        assert_eq!(rig.song(), [(0, 2), (0, 2)]);
        let song = rig.hub.lock().session.project.song.clone();
        assert!(!song[0].mutes[0] && song[1].mutes[0]);
    }

    #[test]
    fn launching_plays_no_sound_of_its_own_and_records_no_notes() {
        let mut rig = Rig::new();
        rig.hit(3);
        rig.beats(1.0);
        let state = rig.hub.lock();
        assert!(state.playing() && state.session.clip == 3);
        assert!(state.session.project.is_empty());
        assert_eq!(state.bank, 0);
    }
}

//! The user's own sounds on the pads.

use super::State;
use crate::sample::PadSound;

impl State {
    /// Gives a pad a sound of its own, or with `None` the kit's back.
    pub fn set_sound(&mut self, pad: usize, sound: Option<PadSound>) {
        self.edit(|session| {
            session.checkpoint();
            let sounds = &mut session.project.sounds;
            sounds.retain(|s| s.pad as usize != pad);
            sounds.extend(sound);
            session.touch();
            session.drop_idle_checkpoint();
        });
    }

    /// Changes how a pad's own sound is played. The caller sets the checkpoint, since a drag is
    /// many of these.
    pub fn change_sound(&mut self, pad: usize, change: impl FnOnce(&mut PadSound)) {
        self.edit(|session| {
            let sounds = &mut session.project.sounds;
            if let Some(sound) = sounds.iter_mut().find(|s| s.pad as usize == pad) {
                change(sound);
                sound.tidy();
                session.touch();
            }
        });
    }

    /// Says so if some of the song's sounds could not be read.
    pub fn tell_missing(&mut self) {
        let missing = self.session.project.missing_sounds();
        if let Some(first) = missing.first() {
            let more = match missing.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            self.hint = Some(format!(
                "Not found: {first}{more}. Those pads play the kit's sounds"
            ));
        }
    }
}

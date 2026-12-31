//! Records what is being played, knob moves and all, to a WAV file. A thread of its own writes it,
//! so a busy disk holds up neither the sound nor the interface.

use crate::synth::{Feedback, Shared};
use crate::wav::Writer;
use rtrb::Consumer;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// A recording forgotten overnight would fill the disk; this is about 1 GB.
const LONGEST: f64 = 3600.0;

type Frames = Consumer<[f32; 2]>;

/// A recording under way. Dropping it finishes the file.
pub struct Tape {
    shared: Arc<Shared>,
    path: PathBuf,
    thread: Option<JoinHandle<(Frames, io::Result<f64>)>>,
}

impl Tape {
    /// Starts recording to a new file at `path`.
    pub fn start(feedback: &mut Feedback, path: PathBuf) -> Result<Self, String> {
        let writer = Writer::create(&path, feedback.rate).map_err(|e| e.to_string())?;
        let mut frames = feedback.tape.take().ok_or("already recording")?;
        while frames.pop().is_ok() {}
        let shared = Arc::clone(&feedback.shared);
        shared.tape_lost.store(0, Relaxed);
        shared.taping.store(true, Relaxed);
        let flag = Arc::clone(&shared);
        let thread = thread::spawn(move || {
            let written = write(&mut frames, writer, &flag);
            flag.taping.store(false, Relaxed);
            (frames, written)
        });
        Ok(Self {
            shared,
            path,
            thread: Some(thread),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether it ended by itself.
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Finishes the file and returns its length in seconds.
    pub fn finish(mut self, feedback: &mut Feedback) -> Result<f64, String> {
        self.shared.taping.store(false, Relaxed);
        let thread = self.thread.take().ok_or("not recording")?;
        let (frames, written) = thread.join().map_err(|_| "the recorder failed")?;
        feedback.tape = Some(frames);
        let seconds = written.map_err(|e| e.to_string())?;
        match self.shared.tape_lost.load(Relaxed) {
            0 => Ok(seconds),
            lost => Err(format!("the disk was too slow: {lost} samples are missing")),
        }
    }
}

impl Drop for Tape {
    fn drop(&mut self) {
        self.shared.taping.store(false, Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn write(frames: &mut Frames, mut writer: Writer, shared: &Shared) -> io::Result<f64> {
    loop {
        // Read before the queue is emptied, so the last frames are not left in it.
        let more = shared.taping.load(Relaxed) && writer.seconds() < LONGEST;
        while let Ok(frame) = frames.pop() {
            writer.push(frame)?;
        }
        writer.flush()?;
        if !more {
            return Ok(writer.seconds());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TestFolder;
    use crate::synth::{channel, Command};

    #[test]
    fn a_performance_ends_up_in_a_file_and_another_can_follow() {
        let folder = TestFolder::new("tape");
        let (mut remote, mut engine, mut feedback) = channel(48_000.0);
        for name in ["a.wav", "b.wav"] {
            let path = folder.0.join(name);
            let tape = Tape::start(&mut feedback, path.clone()).unwrap();
            let strike = Command::Strike {
                pad: 0,
                velocity: 120,
            };
            remote.push(strike).unwrap();
            engine.render(&mut vec![0.0; 48_000], 2);
            assert!((tape.finish(&mut feedback).unwrap() - 0.5).abs() < 0.01);
            let (_, sound) = crate::wav::read(&std::fs::read(path).unwrap()).unwrap();
            assert!(sound.iter().any(|f| f[0].abs() > 0.1));
        }
    }
}

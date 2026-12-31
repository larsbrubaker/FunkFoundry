//! Records what is being played, knob moves and all, to a WAV file. A thread of its own writes it,
//! so a busy disk holds up neither the sound nor the interface.

use crate::synth::{Feedback, Shared};
use crate::wav::Writer;
use rtrb::Consumer;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

/// A recording forgotten overnight would fill the disk; this is about 1 GB. A browser holds it all in
/// memory, so there it is less.
const LONGEST: f64 = if cfg!(target_arch = "wasm32") {
    600.0
} else {
    3600.0
};

/// What does the writing: a thread, or in a browser, which has none here, whoever calls
/// [`Tape::poll`].
#[cfg(not(target_arch = "wasm32"))]
type Worker = std::thread::JoinHandle<(Reel, io::Result<()>)>;
#[cfg(target_arch = "wasm32")]
type Worker = (Reel, io::Result<()>);

struct Reel {
    frames: Consumer<[f32; 2]>,
    writer: Writer,
    shared: Arc<Shared>,
}

impl Reel {
    /// Writes what has come in, and says whether there is more to wait for.
    fn step(&mut self) -> io::Result<bool> {
        // Read before the queue is emptied, so the last frames are not left in it.
        let more = self.shared.taping.load(Relaxed) && self.writer.seconds() < LONGEST;
        while let Ok(frame) = self.frames.pop() {
            self.writer.push(frame)?;
        }
        self.writer.flush()?;
        Ok(more)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run(mut self) -> (Self, io::Result<()>) {
        let written = loop {
            match self.step() {
                Ok(true) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Ok(false) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        self.shared.taping.store(false, Relaxed);
        (self, written)
    }
}

/// A recording under way. Dropping it finishes the file.
pub struct Tape {
    shared: Arc<Shared>,
    path: PathBuf,
    worker: Option<Worker>,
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
        let reel = Reel {
            frames,
            writer,
            shared: Arc::clone(&shared),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let worker = std::thread::spawn(move || reel.run());
        #[cfg(target_arch = "wasm32")]
        let worker = (reel, Ok(()));
        Ok(Self {
            shared,
            path,
            worker: Some(worker),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Called every frame. Says whether the recording ended by itself.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll(&mut self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn poll(&mut self) -> bool {
        let Some((reel, written)) = &mut self.worker else {
            return true;
        };
        match reel.step() {
            Ok(more) => !more,
            Err(error) => {
                *written = Err(error);
                true
            }
        }
    }

    /// Finishes the file and returns its length in seconds.
    pub fn finish(mut self, feedback: &mut Feedback) -> Result<f64, String> {
        let (reel, written) = self.stop().ok_or("the recorder failed")?;
        feedback.tape = Some(reel.frames);
        written.map_err(|e| e.to_string())?;
        match self.shared.tape_lost.load(Relaxed) {
            0 => Ok(reel.writer.seconds()),
            lost => Err(format!("writing was too slow: {lost} samples are missing")),
        }
    }

    fn stop(&mut self) -> Option<(Reel, io::Result<()>)> {
        self.shared.taping.store(false, Relaxed);
        #[cfg(target_arch = "wasm32")]
        self.poll();
        let worker = self.worker.take()?;
        #[cfg(not(target_arch = "wasm32"))]
        let worker = worker.join().ok()?;
        Some(worker)
    }
}

impl Drop for Tape {
    fn drop(&mut self) {
        self.stop();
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

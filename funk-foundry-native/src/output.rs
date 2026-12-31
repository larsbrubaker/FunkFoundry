//! The audio output. Its callback runs the sound engine and nothing else.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamError, SupportedBufferSize};
use funk_foundry_core::ui::FeedbackSlot;
use funk_foundry_core::{synth, Hub};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Under 3 ms at 48 kHz: short enough that a pad feels like the drum itself.
const FRAMES: u32 = 128;
const RETRY: Duration = Duration::from_secs(1);

pub struct Output {
    /// Plays for as long as it is kept.
    stream: Option<cpal::Stream>,
    lost: Arc<AtomicBool>,
    tried: Instant,
}

impl Output {
    pub fn open(hub: &Hub, feedback: &FeedbackSlot) -> Self {
        let lost = Arc::new(AtomicBool::new(false));
        let stream = match start(hub, feedback, Arc::clone(&lost)) {
            Ok(stream) => Some(stream),
            Err(problem) => {
                hub.lock().audio = Err(problem);
                None
            }
        };
        Self {
            stream,
            lost,
            tried: Instant::now(),
        }
    }

    /// Starts again after the device went away. The loop goes with the old engine.
    pub fn reopen_if_lost(&mut self, hub: &Hub, feedback: &FeedbackSlot) {
        let broken = self.stream.is_none() || self.lost.load(Relaxed);
        if broken && self.tried.elapsed() > RETRY {
            // The old stream lets go of the device first.
            self.stream = None;
            *self = Self::open(hub, feedback);
        }
    }
}

fn start(
    hub: &Hub,
    feedback: &FeedbackSlot,
    lost: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(format!(
            "unsupported sample format {}",
            supported.sample_format()
        ));
    }
    let mut config = supported.config();
    if let SupportedBufferSize::Range { min, max } = supported.buffer_size() {
        config.buffer_size = BufferSize::Fixed(FRAMES.clamp(*min, *max));
    }
    let channels = config.channels as usize;
    let (commands, mut engine, news) = synth::channel(config.sample_rate as f32);
    let mute = std::env::var_os("FUNK_FOUNDRY_MUTE").is_some();
    let stream = device
        .build_output_stream(
            &config,
            move |out: &mut [f32], _| {
                engine.render(out, channels);
                if mute {
                    out.fill(0.0);
                }
            },
            move |error| {
                // An underrun is a passing glitch; only these end the stream.
                if matches!(
                    error,
                    StreamError::DeviceNotAvailable | StreamError::StreamInvalidated
                ) {
                    lost.store(true, Relaxed);
                    agg_gui::animation::signal_async_state_change();
                }
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;

    let name = device
        .description()
        .map_or("Audio output".into(), |d| d.name().to_string());
    let delay = match config.buffer_size {
        BufferSize::Fixed(frames) => {
            format!(
                ", {:.1} ms buffer",
                frames as f32 * 1000.0 / config.sample_rate as f32
            )
        }
        BufferSize::Default => String::new(),
    };
    hub.lock().attach(commands, format!("{name}{delay}"));
    *feedback.borrow_mut() = Some(news);
    Ok(stream)
}

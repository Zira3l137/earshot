//! Playing part of an edit through the default playback device.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::{Context as _, Result, anyhow};

use super::{Clip, Edit};

/// Plays on its own thread. Dropping it stops playback.
pub struct Player {
    stop: Arc<AtomicBool>,
    /// Timeline frame being heard right now.
    position: Arc<AtomicU64>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Player {
    /// Plays the timeline `range` of `edit`.
    pub fn start(clip: Arc<Clip>, edit: Edit, range: Range<u64>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let position = Arc::new(AtomicU64::new(range.start));
        let thread = thread::Builder::new()
            .name("earshot-playback".into())
            .spawn({
                let (stop, position) = (stop.clone(), position.clone());
                move || backend::run(&clip, &edit, range, &stop, &position)
            })
            .context("can't start the playback thread")?;
        Ok(Self {
            stop,
            position,
            thread: Some(thread),
        })
    }

    pub fn position(&self) -> u64 {
        self.position.load(Ordering::Relaxed)
    }

    /// True once playback reached the end, was stopped, or failed.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops and returns what went wrong, if anything.
    pub fn finish(mut self) -> Result<()> {
        self.join()
    }

    fn join(&mut self) -> Result<()> {
        self.stop.store(true, Ordering::Release);
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .map_err(|_| anyhow!("the playback thread crashed"))?,
            None => Ok(()),
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Err(err) = self.join() {
            log::warn!("playback failed: {err:#}");
        }
    }
}

#[cfg(not(windows))]
mod backend {
    use super::*;

    pub fn run(_: &Clip, _: &Edit, _: Range<u64>, _: &AtomicBool, _: &AtomicU64) -> Result<()> {
        anyhow::bail!("playback is only implemented for Windows")
    }
}

#[cfg(windows)]
mod backend {
    //! Shared-mode WASAPI rendering. Windows converts the clip's rate and
    //! channel count to the device's, like it does for recording.

    use super::*;
    use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat, initialize_mta};

    /// Device buffer: 100 ms is short enough for the playhead to feel live.
    const BUFFER_HNS: i64 = 1_000_000;

    pub fn run(
        clip: &Clip,
        edit: &Edit,
        range: Range<u64>,
        stop: &AtomicBool,
        position: &AtomicU64,
    ) -> Result<()> {
        initialize_mta()
            .ok()
            .context("can't initialize COM on the playback thread")?;
        let device = DeviceEnumerator::new()?
            .get_default_device(Direction::Render)
            .context("no playback device")?;
        let mut client = device.get_iaudioclient()?;
        let channels = usize::from(clip.channels);
        let format = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            clip.rate as usize,
            channels,
            None,
        );
        let mode = StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER_HNS,
        };
        client.initialize_client(&format, Direction::Render, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let render = client.get_audiorenderclient()?;

        let mut next = range.start;
        let mut samples = Vec::new();
        let mut bytes = Vec::new();
        let mut started = false;
        while !stop.load(Ordering::Acquire) {
            let space = u64::from(client.get_available_space_in_frames()?);
            let frames = space.min(range.end.saturating_sub(next));
            if frames > 0 {
                samples.resize(frames as usize * channels, 0.0);
                let read = edit.read(clip, next, &mut samples);
                if read == 0 {
                    break;
                }
                bytes.clear();
                bytes.extend(
                    samples[..read * channels]
                        .iter()
                        .flat_map(|s| s.to_le_bytes()),
                );
                render.write_to_device(&bytes, None)?;
                next += read as u64;
            }
            // Start only once the buffer holds audio, so playback doesn't open with a gap.
            if !started {
                client.start_stream()?;
                started = true;
            }
            // Frames still queued in the device haven't been heard yet.
            let queued = u64::from(client.get_current_padding()?);
            position.store(next.saturating_sub(queued), Ordering::Relaxed);
            if next >= range.end && queued == 0 {
                break;
            }
            // A timeout just means the device didn't ask for more yet.
            let _ = event.wait_for_event(100);
        }
        let _ = client.stop_stream();
        Ok(())
    }
}

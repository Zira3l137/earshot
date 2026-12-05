//! Audio capture. Each recording runs on its own thread and writes straight to disk.

mod timeline;
mod wav;

#[cfg(windows)]
#[path = "wasapi.rs"]
mod backend;

#[cfg(not(windows))]
mod backend {
    use super::{Source, Stats};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    pub fn run(_: Source, _: &Path, _: &AtomicBool, _: &Stats) -> anyhow::Result<()> {
        anyhow::bail!("audio capture is only implemented for Windows")
    }
}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Whatever plays on the default output device.
    #[default]
    System,
    /// The default input device.
    Microphone,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::System => "System audio",
            Source::Microphone => "Microphone",
        }
    }
}

/// Live numbers the capture thread shares with the UI.
#[derive(Debug, Default)]
pub struct Stats {
    /// Highest absolute sample since the UI last looked, as `f32` bits.
    /// Non-negative floats order the same as their bits, so `fetch_max` works.
    peak: AtomicU32,
}

impl Stats {
    pub fn report_peak(&self, peak: f32) {
        self.peak.fetch_max(peak.abs().to_bits(), Ordering::Relaxed);
    }
}

/// A recording in progress. Dropping it stops the recording and waits for the file to close.
pub struct Recording {
    path: PathBuf,
    started: Instant,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Recording {
    pub fn start(source: Source, path: PathBuf) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let thread = thread::Builder::new()
            .name("earshot-capture".into())
            .spawn({
                let (path, stop, stats) = (path.clone(), stop.clone(), stats.clone());
                move || backend::run(source, &path, &stop, &stats)
            })
            .context("can't start the capture thread")?;
        log::info!("recording {source:?} to {}", path.display());
        Ok(Self {
            path,
            started: Instant::now(),
            stop,
            stats,
            thread: Some(thread),
        })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.stats.peak.swap(0, Ordering::Relaxed))
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// True once the thread has exited, by request or because it failed.
    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops, waits for the file to close and returns its path.
    pub fn finish(mut self) -> Result<PathBuf> {
        self.join()?;
        Ok(std::mem::take(&mut self.path))
    }

    fn join(&mut self) -> Result<()> {
        self.request_stop();
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        thread
            .join()
            .map_err(|_| anyhow!("the capture thread crashed"))?
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Err(err) = self.join() {
            log::error!("recording ended with an error: {err:#}");
        }
    }
}

/// A fresh, timestamped file name in `folder`. Creates the folder if needed.
pub fn next_path(folder: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(folder)
        .with_context(|| format!("can't create {}", folder.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let base = format!("Earshot {stamp}");
    let mut path = folder.join(format!("{base}.wav"));
    let mut n = 1;
    while path.exists() {
        path = folder.join(format!("{base} ({n}).wav"));
        n += 1;
    }
    Ok(path)
}

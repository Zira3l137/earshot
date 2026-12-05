//! Audio capture. Each recording runs on its own thread and writes straight to disk.

pub mod encode;
mod timeline;

#[cfg(windows)]
#[path = "wasapi.rs"]
mod backend;

#[cfg(windows)]
mod process;

#[cfg(not(windows))]
mod backend {
    use super::{AppInfo, DeviceInfo, Stats, Target, encode::Output};
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    pub fn run(_: &Target, _: Output, _: &Path, _: &AtomicBool, _: &Stats) -> anyhow::Result<()> {
        anyhow::bail!("audio capture is only implemented for Windows")
    }

    pub fn list_devices() -> anyhow::Result<Vec<DeviceInfo>> {
        Ok(Vec::new())
    }

    pub fn list_apps() -> anyhow::Result<Vec<AppInfo>> {
        Ok(Vec::new())
    }
}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};

/// Which way audio flows through a device.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    /// A playback device, recorded through loopback: what you hear.
    #[default]
    Output,
    /// A recording device, such as a microphone.
    Input,
}

/// The device to record, as saved in the settings.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceChoice {
    pub flow: Flow,
    /// `None` follows the Windows default, even when it changes mid-recording.
    pub id: Option<String>,
    /// Shown while the device is unplugged.
    pub name: Option<String>,
}

impl DeviceChoice {
    pub fn default_for(flow: Flow) -> Self {
        Self {
            flow,
            id: None,
            name: None,
        }
    }

    pub fn label(&self) -> String {
        match (&self.name, self.flow) {
            (Some(name), _) if self.id.is_some() => name.clone(),
            (_, Flow::Output) => "System audio".into(),
            (_, Flow::Input) => "Microphone".into(),
        }
    }
}

/// A single app to record, as saved in the settings. Matched by executable
/// name, because process IDs change every launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppChoice {
    /// e.g. `firefox.exe`
    pub exe: String,
    /// e.g. `Firefox`
    pub name: String,
}

/// What a recording captures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Device(DeviceChoice),
    /// Process loopback: one app's audio, whichever device it plays on.
    App(AppChoice),
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Device(device) => device.label(),
            Target::App(app) => app.name.clone(),
        }
    }
}

/// A device that can be recorded right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub flow: Flow,
    pub is_default: bool,
}

/// An app with an audio session right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    pub exe: String,
    pub name: String,
}

/// Active devices, defaults first. Talks to COM, so call it off the UI thread.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let mut devices = backend::list_devices()?;
    devices.sort_by_key(|device| {
        (
            device.flow == Flow::Input,
            !device.is_default,
            device.name.to_lowercase(),
        )
    });
    Ok(devices)
}

/// Apps that have played or are playing audio, by name. Call it off the UI thread.
pub fn list_apps() -> Result<Vec<AppInfo>> {
    let mut apps = backend::list_apps()?;
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps.dedup_by(|a, b| a.exe.eq_ignore_ascii_case(&b.exe));
    Ok(apps)
}

/// "firefox.exe" becomes "Firefox".
pub fn app_name_from_exe(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map_or(exe, |(stem, extension)| {
        if extension.eq_ignore_ascii_case("exe") {
            stem
        } else {
            exe
        }
    });
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => exe.to_string(),
    }
}

/// Live numbers the capture thread shares with the UI.
#[derive(Debug, Default)]
pub struct Stats {
    /// Highest absolute sample since the UI last looked, as `f32` bits.
    /// Non-negative floats order the same as their bits, so `fetch_max` works.
    peak: AtomicU32,
    /// While set, captured audio is dropped and the gap is left out of the file.
    paused: AtomicBool,
}

impl Stats {
    pub fn report_peak(&self, peak: f32) {
        self.peak.fetch_max(peak.abs().to_bits(), Ordering::Relaxed);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }
}

/// A recording in progress. Dropping it stops the recording and waits for the file to close.
pub struct Recording {
    path: PathBuf,
    started: Instant,
    /// Time spent paused, not counting a pause in progress.
    paused_for: Duration,
    paused_since: Option<Instant>,
    stop: Arc<AtomicBool>,
    stats: Arc<Stats>,
    thread: Option<JoinHandle<Result<()>>>,
}

impl Recording {
    pub fn start(target: Target, output: encode::Output, path: PathBuf) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Stats::default());
        let thread = thread::Builder::new()
            .name("earshot-capture".into())
            .spawn({
                log::info!("recording {target:?}");
                let (path, stop, stats) = (path.clone(), stop.clone(), stats.clone());
                move || backend::run(&target, output, &path, &stop, &stats)
            })
            .context("can't start the capture thread")?;
        log::info!("recording to {}", path.display());
        Ok(Self {
            path,
            started: Instant::now(),
            paused_for: Duration::ZERO,
            paused_since: None,
            stop,
            stats,
            thread: Some(thread),
        })
    }

    /// Recorded time, without pauses.
    pub fn elapsed(&self) -> Duration {
        let pausing = self
            .paused_since
            .map_or(Duration::ZERO, |since| since.elapsed());
        self.started
            .elapsed()
            .saturating_sub(self.paused_for + pausing)
    }

    pub fn is_paused(&self) -> bool {
        self.paused_since.is_some()
    }

    pub fn set_paused(&mut self, paused: bool) {
        match (paused, self.paused_since) {
            (true, None) => self.paused_since = Some(Instant::now()),
            (false, Some(since)) => {
                self.paused_for += since.elapsed();
                self.paused_since = None;
            }
            _ => return,
        }
        self.stats.paused.store(paused, Ordering::Release);
        log::info!("{}", if paused { "paused" } else { "resumed" });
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
pub fn next_path(folder: &Path, extension: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(folder)
        .with_context(|| format!("can't create {}", folder.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let base = format!("Earshot {stamp}");
    let mut path = folder.join(format!("{base}.{extension}"));
    let mut n = 1;
    while path.exists() {
        path = folder.join(format!("{base} ({n}).{extension}"));
        n += 1;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_come_from_the_executable() {
        assert_eq!(app_name_from_exe("firefox.exe"), "Firefox");
        assert_eq!(app_name_from_exe("Spotify.EXE"), "Spotify");
        assert_eq!(app_name_from_exe("obs64"), "Obs64");
        assert_eq!(app_name_from_exe("a.b.exe"), "A.b");
    }

    #[test]
    fn device_labels() {
        assert_eq!(
            DeviceChoice::default_for(Flow::Output).label(),
            "System audio"
        );
        assert_eq!(DeviceChoice::default_for(Flow::Input).label(), "Microphone");
        let headset = DeviceChoice {
            flow: Flow::Input,
            id: Some("{0.0.1}".into()),
            name: Some("Headset".into()),
        };
        assert_eq!(headset.label(), "Headset");
    }
}

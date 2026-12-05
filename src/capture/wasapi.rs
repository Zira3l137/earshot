//! WASAPI capture.
//!
//! Recording a playback device opens it for capture, which WASAPI turns into
//! loopback: a copy of everything it plays. Recording one app uses process
//! loopback (Windows 10 2004 or later), which follows the app to any device.
//!
//! Devices are polled every 10 ms; app streams wake on an event. If a device
//! disappears or, when following the default, the default changes, the
//! stream reopens and keeps writing to the same file.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use wasapi::{
    AudioCaptureClient, AudioClient, BufferInfo, Device, DeviceEnumerator, Direction, Handle,
    SampleType, SessionState, StreamMode, WaveFormat, initialize_mta,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::encode::{self, Output, Spec};
use super::timeline::{HNS_PER_SEC, Timeline};
use super::{AppInfo, DeviceChoice, DeviceInfo, Flow, Stats, Target, app_name_from_exe, process};

const POLL: Duration = Duration::from_millis(10);
/// Device buffer. Large, so a stalled thread doesn't drop audio.
const BUFFER_HNS: i64 = 2_000_000;
const DEVICE_CHECK: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_millis(500);
/// A loop iteration this late means the PC was asleep.
const SUSPEND_HNS: u64 = 2 * HNS_PER_SEC;
const MAX_STAMP_SKEW_HNS: u64 = 5 * HNS_PER_SEC;

pub fn run(
    target: &Target,
    output: Output,
    path: &Path,
    stop: &AtomicBool,
    stats: &Stats,
) -> Result<()> {
    init_com()?;
    let enumerator = DeviceEnumerator::new()?;

    // WASAPI converts the device's audio to this format: rate, channel count
    // and sample type. Devices opened later are converted to it too.
    let rate = output.rate(native_rate(&enumerator, target)?);
    let channels = output.channels.count();
    let format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        rate as usize,
        usize::from(channels),
        None,
    );
    let bytes_per_frame = usize::from(channels) * 4;
    let mut stream = Stream::open(&enumerator, target, &format)?;
    let mut sink = encode::create(
        path,
        Spec {
            output,
            rate,
            channels,
        },
    )?;

    let mut timeline = Timeline::new(rate, now_hns());
    let mut last_iteration = now_hns();
    let mut last_device_check = Instant::now();
    let mut samples = Vec::new();

    while !stop.load(Ordering::Acquire) {
        stream.wait();

        let now = now_hns();
        if now.saturating_sub(last_iteration) > SUSPEND_HNS {
            log::info!("resumed after a pause, skipping the gap");
            timeline.skip_to(now);
        }
        last_iteration = now;

        let paused = stats.is_paused();
        let drained = loop {
            let packet = match stream.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break Ok(()),
                Err(err) => break Err(err),
            };
            if paused {
                continue;
            }
            // Some drivers send zero or junk without flagging it. Trust only plausible stamps.
            let start = (!packet.info.flags.timestamp_error
                && packet.info.timestamp.abs_diff(now) < MAX_STAMP_SKEW_HNS)
                .then_some(packet.info.timestamp);
            let placement = timeline.place(start, packet.frames);
            sink.write_silence(placement.silence)?;

            let audio = &packet.bytes[placement.skip as usize * bytes_per_frame..];
            samples.clear();
            samples.extend(
                audio
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            );
            stats.report_peak(samples.iter().fold(0.0, |peak, s| s.abs().max(peak)));
            sink.write(&samples)?;
        };
        // Leave the paused stretch out of the file instead of padding it.
        if paused {
            timeline.skip_to(now);
        }

        let reopen = match drained {
            Err(err) => {
                log::warn!("capture stream failed: {err:#}");
                true
            }
            Ok(()) if last_device_check.elapsed() >= DEVICE_CHECK => {
                last_device_check = Instant::now();
                let stale = stream.is_stale(&enumerator);
                if stale {
                    log::info!("the default device changed");
                }
                stale
            }
            Ok(()) => false,
        };
        if reopen {
            match Stream::reopen(&enumerator, target, &format, stop) {
                Some(new) => stream = new,
                None => break,
            }
        }

        if sink.is_full() {
            log::warn!("file size limit reached, stopping");
            break;
        }
        sink.flush_if_due()?;
    }

    sink.write_silence(timeline.pad_to(now_hns()))?;
    sink.finish()?;
    log::info!("recording saved");
    Ok(())
}

pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    init_com()?;
    let enumerator = DeviceEnumerator::new()?;
    let mut devices = Vec::new();
    for flow in [Flow::Output, Flow::Input] {
        let direction = direction(flow);
        let default_id = enumerator
            .get_default_device(direction)
            .and_then(|device| device.get_id())
            .ok();
        for device in &enumerator.get_device_collection(direction)? {
            let device = device?;
            let id = device.get_id()?;
            devices.push(DeviceInfo {
                name: device.get_friendlyname().unwrap_or_else(|_| id.clone()),
                is_default: default_id.as_deref() == Some(id.as_str()),
                flow,
                id,
            });
        }
    }
    Ok(devices)
}

pub fn list_apps() -> Result<Vec<AppInfo>> {
    init_com()?;
    let enumerator = DeviceEnumerator::new()?;
    let own_pid = std::process::id();
    let mut apps = Vec::new();
    for device in &enumerator.get_device_collection(Direction::Render)? {
        let sessions = device?
            .get_iaudiosessionmanager()?
            .get_audiosessionenumerator()?;
        for session in &sessions {
            let Ok(session) = session else { continue };
            if session
                .get_state()
                .is_ok_and(|state| state == SessionState::Expired)
            {
                continue;
            }
            let Ok(pid) = session.get_process_id() else {
                continue;
            };
            if pid == 0 || pid == own_pid {
                continue;
            }
            let Some(exe) = process::exe_name(pid) else {
                continue;
            };
            // Display names are often empty or "@resource" references.
            let name = session
                .get_display_name()
                .ok()
                .filter(|name| !name.is_empty() && !name.starts_with('@'))
                .unwrap_or_else(|| app_name_from_exe(&exe));
            apps.push(AppInfo { exe, name });
        }
    }
    Ok(apps)
}

struct Packet<'a> {
    bytes: &'a [u8],
    frames: u32,
    info: BufferInfo,
}

struct Stream {
    client: AudioClient,
    capture: AudioCaptureClient,
    /// Set for app streams, which wake on an event instead of polling.
    event: Option<Handle>,
    /// Set when following the default device: the flow and the device in use.
    follows_default: Option<(Flow, String)>,
    bytes_per_frame: usize,
    bytes: Vec<u8>,
}

impl Stream {
    fn open(enumerator: &DeviceEnumerator, target: &Target, format: &WaveFormat) -> Result<Self> {
        let (mut client, follows_default, events) = match target {
            Target::Device(choice) => {
                let device = find_device(enumerator, choice)?;
                let id = device.get_id()?;
                log::info!(
                    "capturing from {}",
                    device.get_friendlyname().unwrap_or_else(|_| id.clone())
                );
                let follows = choice.id.is_none().then_some((choice.flow, id));
                (device.get_iaudioclient()?, follows, false)
            }
            Target::App(app) => {
                let pid = process::root_pid(&app.exe)
                    .ok_or_else(|| anyhow!("{} isn't running", app.name))?;
                log::info!("capturing {} (process {pid} and its children)", app.exe);
                let client = AudioClient::new_application_loopback_client(pid, true)
                    .context("can't record a single app (needs Windows 10 2004 or later)")?;
                (client, None, true)
            }
        };

        let mode = if events {
            StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: BUFFER_HNS,
            }
        } else {
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: BUFFER_HNS,
            }
        };
        // Capture direction on a playback device or an app means loopback.
        client.initialize_client(format, Direction::Capture, mode, None)?;
        let event = events.then(|| client.set_get_eventhandle()).transpose()?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        Ok(Self {
            client,
            capture,
            event,
            follows_default,
            bytes_per_frame: format.get_blockalign() as usize,
            bytes: Vec::new(),
        })
    }

    /// Keeps trying until the stream opens or recording stops.
    fn reopen(
        enumerator: &DeviceEnumerator,
        target: &Target,
        format: &WaveFormat,
        stop: &AtomicBool,
    ) -> Option<Self> {
        let mut logged = false;
        while !stop.load(Ordering::Acquire) {
            match Self::open(enumerator, target, format) {
                Ok(stream) => return Some(stream),
                Err(err) if !logged => {
                    log::warn!("waiting for {}: {err:#}", target.label());
                    logged = true;
                }
                Err(_) => {}
            }
            thread::sleep(RETRY);
        }
        None
    }

    fn wait(&self) {
        match &self.event {
            // A timeout is fine: it just means nothing played.
            Some(event) => {
                let _ = event.wait_for_event(POLL.as_millis() as u32);
            }
            None => thread::sleep(POLL),
        }
    }

    fn is_stale(&self, enumerator: &DeviceEnumerator) -> bool {
        let Some((flow, id)) = &self.follows_default else {
            return false;
        };
        enumerator
            .get_default_device(direction(*flow))
            .and_then(|device| device.get_id())
            .is_ok_and(|default| &default != id)
    }

    fn next_packet(&mut self) -> Result<Option<Packet<'_>>> {
        let frames = self.capture.get_next_packet_size()?.unwrap_or(0);
        if frames == 0 {
            return Ok(None);
        }
        self.bytes.resize(frames as usize * self.bytes_per_frame, 0);
        let (frames, info) = self.capture.read_from_device(&mut self.bytes)?;
        if frames == 0 {
            return Ok(None);
        }
        Ok(Some(Packet {
            bytes: &self.bytes[..frames as usize * self.bytes_per_frame],
            frames,
            info,
        }))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

fn init_com() -> Result<()> {
    initialize_mta()
        .ok()
        .context("can't initialize COM on this thread")
}

fn direction(flow: Flow) -> Direction {
    match flow {
        Flow::Output => Direction::Render,
        Flow::Input => Direction::Capture,
    }
}

fn find_device(enumerator: &DeviceEnumerator, choice: &DeviceChoice) -> Result<Device> {
    match &choice.id {
        Some(id) => enumerator
            .get_device(id)
            .with_context(|| format!("{} isn't connected", choice.label())),
        None => enumerator
            .get_default_device(direction(choice.flow))
            .with_context(|| match choice.flow {
                Flow::Output => "no playback device",
                Flow::Input => "no microphone",
            }),
    }
}

/// The rate the audio engine runs at, so recording needs no resampling.
/// Apps have no device of their own; use the default playback device.
fn native_rate(enumerator: &DeviceEnumerator, target: &Target) -> Result<u32> {
    let device = match target {
        Target::Device(choice) => find_device(enumerator, choice)?,
        Target::App(_) => enumerator.get_default_device(Direction::Render)?,
    };
    Ok(device
        .get_iaudioclient()?
        .get_mixformat()?
        .get_samplespersec())
}

/// Performance counter in 100 ns units, the clock WASAPI stamps packets with.
fn now_hns() -> u64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    // SAFETY: both calls only write to the integers passed in.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (count.max(0) as u128 * u128::from(HNS_PER_SEC) / frequency.max(1) as u128) as u64
}

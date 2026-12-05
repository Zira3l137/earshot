//! WASAPI capture.
//!
//! "System audio" opens the default *playback* device for capture, which
//! WASAPI turns into loopback: a copy of everything being played.
//! The device is polled every 10 ms. If it disappears (headphones unplugged)
//! or the default device changes, the stream reopens on the new default and
//! keeps writing to the same file.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use wasapi::{
    AudioCaptureClient, AudioClient, BufferInfo, DeviceEnumerator, Direction, SampleType,
    StreamMode, WaveFormat, initialize_mta,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::timeline::{HNS_PER_SEC, Timeline};
use super::wav::{CHANNELS, WavSink};
use super::{Source, Stats};

const POLL: Duration = Duration::from_millis(10);
/// Device buffer. Large, so a stalled thread doesn't drop audio.
const BUFFER_HNS: i64 = 2_000_000;
const DEVICE_CHECK: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_millis(500);
/// A loop iteration this late means the PC was asleep.
const SUSPEND_HNS: u64 = 2 * HNS_PER_SEC;
const MAX_STAMP_SKEW_HNS: u64 = 5 * HNS_PER_SEC;
const BYTES_PER_FRAME: usize = CHANNELS as usize * 4;

pub fn run(source: Source, path: &Path, stop: &AtomicBool, stats: &Stats) -> Result<()> {
    initialize_mta()
        .ok()
        .context("can't initialize COM on the capture thread")?;
    let enumerator = DeviceEnumerator::new()?;
    let direction = match source {
        Source::System => Direction::Render,
        Source::Microphone => Direction::Capture,
    };

    // The file keeps the first device's rate. Later devices are converted to it.
    let device = enumerator
        .get_default_device(direction)
        .with_context(|| format!("no default {} device", device_kind(direction)))?;
    let rate = device
        .get_iaudioclient()?
        .get_mixformat()?
        .get_samplespersec();
    let format = WaveFormat::new(
        32,
        32,
        SampleType::Float,
        rate as usize,
        usize::from(CHANNELS),
        None,
    );
    let mut stream = Stream::open(&enumerator, direction, &format)?;
    let mut sink = WavSink::create(path, rate)?;

    let mut timeline = Timeline::new(rate, now_hns());
    let mut last_iteration = now_hns();
    let mut last_device_check = Instant::now();
    let mut samples = Vec::new();

    while !stop.load(Ordering::Acquire) {
        thread::sleep(POLL);

        let now = now_hns();
        if now.saturating_sub(last_iteration) > SUSPEND_HNS {
            log::info!("resumed after a pause, skipping the gap");
            timeline.skip_to(now);
        }
        last_iteration = now;

        let drained = loop {
            let packet = match stream.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break Ok(()),
                Err(err) => break Err(err),
            };
            // Some drivers send zero or junk without flagging it. Trust only plausible stamps.
            let start = (!packet.info.flags.timestamp_error
                && packet.info.timestamp.abs_diff(now) < MAX_STAMP_SKEW_HNS)
                .then_some(packet.info.timestamp);
            let placement = timeline.place(start, packet.frames);
            sink.write_silence(placement.silence)?;

            let audio = &packet.bytes[placement.skip as usize * BYTES_PER_FRAME..];
            samples.clear();
            samples.extend(
                audio
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            );
            stats.report_peak(samples.iter().fold(0.0, |peak, s| s.abs().max(peak)));
            sink.write(&samples)?;
        };

        if let Err(err) = drained {
            log::warn!("capture device failed: {err:#}");
            match Stream::reopen(&enumerator, direction, &format, stop) {
                Some(new) => stream = new,
                None => break,
            }
        } else if last_device_check.elapsed() >= DEVICE_CHECK {
            last_device_check = Instant::now();
            if stream.is_stale(&enumerator, direction) {
                log::info!("default {} device changed", device_kind(direction));
                match Stream::reopen(&enumerator, direction, &format, stop) {
                    Some(new) => stream = new,
                    None => break,
                }
            }
        }

        if sink.is_full() {
            log::warn!("WAV size limit reached, stopping");
            break;
        }
        sink.flush_if_due()?;
    }

    sink.write_silence(timeline.pad_to(now_hns()))?;
    sink.finish()?;
    log::info!("recording saved");
    Ok(())
}

struct Packet<'a> {
    bytes: &'a [u8],
    frames: u32,
    info: BufferInfo,
}

struct Stream {
    client: AudioClient,
    capture: AudioCaptureClient,
    device_id: String,
    bytes: Vec<u8>,
}

impl Stream {
    fn open(
        enumerator: &DeviceEnumerator,
        direction: Direction,
        format: &WaveFormat,
    ) -> Result<Self> {
        let device = enumerator.get_default_device(direction)?;
        let device_id = device.get_id()?;
        let mut client = device.get_iaudioclient()?;
        let mode = StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER_HNS,
        };
        // Capture direction on a playback device means loopback.
        client.initialize_client(format, Direction::Capture, mode, None)?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        log::info!(
            "capturing from {}",
            device
                .get_friendlyname()
                .unwrap_or_else(|_| device_id.clone())
        );
        Ok(Self {
            client,
            capture,
            device_id,
            bytes: Vec::new(),
        })
    }

    /// Keeps trying the current default device until it opens or recording stops.
    fn reopen(
        enumerator: &DeviceEnumerator,
        direction: Direction,
        format: &WaveFormat,
        stop: &AtomicBool,
    ) -> Option<Self> {
        let mut logged = false;
        while !stop.load(Ordering::Acquire) {
            match Self::open(enumerator, direction, format) {
                Ok(stream) => return Some(stream),
                Err(err) if !logged => {
                    log::warn!("waiting for a {} device: {err:#}", device_kind(direction));
                    logged = true;
                }
                Err(_) => {}
            }
            thread::sleep(RETRY);
        }
        None
    }

    fn is_stale(&self, enumerator: &DeviceEnumerator, direction: Direction) -> bool {
        enumerator
            .get_default_device(direction)
            .and_then(|device| device.get_id())
            .is_ok_and(|id| id != self.device_id)
    }

    fn next_packet(&mut self) -> Result<Option<Packet<'_>>> {
        let frames = self.capture.get_next_packet_size()?.unwrap_or(0);
        if frames == 0 {
            return Ok(None);
        }
        self.bytes.resize(frames as usize * BYTES_PER_FRAME, 0);
        let (frames, info) = self.capture.read_from_device(&mut self.bytes)?;
        if frames == 0 {
            return Ok(None);
        }
        Ok(Some(Packet {
            bytes: &self.bytes[..frames as usize * BYTES_PER_FRAME],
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

fn device_kind(direction: Direction) -> &'static str {
    match direction {
        Direction::Render => "playback",
        Direction::Capture => "recording",
    }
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

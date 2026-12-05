use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use hound::{SampleFormat, WavSpec, WavWriter};

pub const CHANNELS: u16 = 2;

/// WAV sizes are 32-bit. Stop a little early so the header stays valid.
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 16 * 1024 * 1024;
const BYTES_PER_FRAME: u64 = CHANNELS as u64 * 2;

/// Rewriting the header this often keeps the file playable if the app dies mid-recording.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// 16-bit stereo WAV writer that takes interleaved `f32` samples.
pub struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    frames: u64,
    last_flush: Instant,
}

impl WavSink {
    pub fn create(path: &Path, sample_rate: u32) -> Result<Self> {
        let spec = WavSpec {
            channels: CHANNELS,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let writer = WavWriter::create(path, spec)
            .with_context(|| format!("can't create {}", path.display()))?;
        Ok(Self {
            writer,
            frames: 0,
            last_flush: Instant::now(),
        })
    }

    /// Writes interleaved stereo samples. A trailing partial frame is dropped.
    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        let whole = samples.len() - samples.len() % usize::from(CHANNELS);
        let room = self.room_in_frames() * u64::from(CHANNELS);
        let take = whole.min(usize::try_from(room).unwrap_or(usize::MAX));
        let mut out = self.writer.get_i16_writer(take as u32);
        for &sample in &samples[..take] {
            out.write_sample(to_i16(sample));
        }
        out.flush()?;
        self.frames += (take / usize::from(CHANNELS)) as u64;
        Ok(())
    }

    pub fn write_silence(&mut self, frames: u64) -> Result<()> {
        const CHUNK: u64 = 8192;
        let mut left = frames.min(self.room_in_frames());
        while left > 0 {
            let chunk = left.min(CHUNK);
            let samples = (chunk * u64::from(CHANNELS)) as u32;
            let mut out = self.writer.get_i16_writer(samples);
            for _ in 0..samples {
                out.write_sample(0i16);
            }
            out.flush()?;
            self.frames += chunk;
            left -= chunk;
        }
        Ok(())
    }

    pub fn is_full(&self) -> bool {
        self.room_in_frames() == 0
    }

    pub fn flush_if_due(&mut self) -> Result<()> {
        if self.last_flush.elapsed() >= FLUSH_EVERY {
            self.writer.flush()?;
            self.last_flush = Instant::now();
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        self.writer.finalize()?;
        Ok(())
    }

    fn room_in_frames(&self) -> u64 {
        (MAX_DATA_BYTES / BYTES_PER_FRAME).saturating_sub(self.frames)
    }
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_readable_file() {
        let path = std::env::temp_dir().join(format!("earshot-test-{}.wav", std::process::id()));
        let mut sink = WavSink::create(&path, 48_000).unwrap();
        sink.write_silence(480).unwrap();
        sink.write(&[0.5, -0.5, 2.0, -2.0, 0.25]).unwrap();
        sink.finish().unwrap();

        let mut reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.duration(), 482);
        let tail: Vec<i16> = reader
            .samples::<i16>()
            .skip(960)
            .map(Result::unwrap)
            .collect();
        assert_eq!(tail, [16384, -16384, i16::MAX, -i16::MAX]);
        std::fs::remove_file(path).unwrap();
    }
}

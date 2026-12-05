use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use hound::{SampleFormat, WavSpec, WavWriter};

use super::{BitDepth, Encoder, Format, Spec, to_int};

/// WAV sizes are 32-bit. Stop a little early so the header stays valid.
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 16 * 1024 * 1024;

/// Rewriting the header this often keeps the file playable if the app dies mid-recording.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

pub struct Wav {
    writer: WavWriter<BufWriter<File>>,
    depth: BitDepth,
    channels: u16,
    frames: u64,
    max_frames: u64,
    last_flush: Instant,
}

impl Wav {
    pub fn create(path: &Path, spec: Spec) -> Result<Self> {
        let depth = spec.output.bit_depth.for_format(Format::Wav);
        let (bits, sample_format) = match depth {
            BitDepth::Int16 => (16, SampleFormat::Int),
            BitDepth::Int24 => (24, SampleFormat::Int),
            BitDepth::Float32 => (32, SampleFormat::Float),
        };
        let wav_spec = WavSpec {
            channels: spec.channels,
            sample_rate: spec.rate,
            bits_per_sample: bits,
            sample_format,
        };
        let writer = WavWriter::create(path, wav_spec)
            .with_context(|| format!("can't create {}", path.display()))?;
        let bytes_per_frame = u64::from(spec.channels) * u64::from(bits / 8);
        Ok(Self {
            writer,
            depth,
            channels: spec.channels,
            frames: 0,
            max_frames: MAX_DATA_BYTES / bytes_per_frame,
            last_flush: Instant::now(),
        })
    }
}

impl Encoder for Wav {
    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let channels = usize::from(self.channels);
        let room = (self.max_frames - self.frames) as usize;
        let frames = (samples.len() / channels).min(room);
        let samples = &samples[..frames * channels];
        match self.depth {
            BitDepth::Int16 => {
                let mut out = self.writer.get_i16_writer(samples.len() as u32);
                for &sample in samples {
                    out.write_sample(to_int(sample, 16) as i16);
                }
                out.flush()?;
            }
            BitDepth::Int24 => {
                for &sample in samples {
                    self.writer.write_sample(to_int(sample, 24))?;
                }
            }
            BitDepth::Float32 => {
                for &sample in samples {
                    self.writer.write_sample(sample.clamp(-1.0, 1.0))?;
                }
            }
        }
        self.frames += frames as u64;
        Ok(())
    }

    fn flush_if_due(&mut self) -> Result<()> {
        if self.last_flush.elapsed() >= FLUSH_EVERY {
            self.writer.flush()?;
            self.last_flush = Instant::now();
        }
        Ok(())
    }

    fn is_full(&self) -> bool {
        self.frames >= self.max_frames
    }

    fn finish(self: Box<Self>) -> Result<()> {
        self.writer.finalize()?;
        Ok(())
    }
}

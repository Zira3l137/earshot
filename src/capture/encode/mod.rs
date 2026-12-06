//! Output formats. Every encoder takes interleaved `f32` samples in -1..=1.

mod flac;
mod mp3;
mod ogg;
mod wav;

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Wav,
    Flac,
    Mp3,
    Ogg,
}

impl Format {
    pub const ALL: [Self; 4] = [Self::Wav, Self::Flac, Self::Mp3, Self::Ogg];

    pub fn label(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Mp3 => "MP3",
            Self::Ogg => "Ogg Vorbis",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Wav => "Lossless, uncompressed",
            Self::Flac => "Lossless, about half the size",
            Self::Mp3 => "Lossy, plays everywhere",
            Self::Ogg => "Lossy, smaller at the same quality",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Ogg => "ogg",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SampleRate {
    /// Whatever the audio engine runs at, so nothing is resampled.
    #[default]
    Device,
    Hz44100,
    Hz48000,
    Hz96000,
}

impl SampleRate {
    pub const ALL: [Self; 4] = [Self::Device, Self::Hz44100, Self::Hz48000, Self::Hz96000];

    pub fn hz(self) -> Option<u32> {
        match self {
            Self::Device => None,
            Self::Hz44100 => Some(44_100),
            Self::Hz48000 => Some(48_000),
            Self::Hz96000 => Some(96_000),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Device => "Same as device",
            Self::Hz44100 => "44.1 kHz",
            Self::Hz48000 => "48 kHz",
            Self::Hz96000 => "96 kHz",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channels {
    #[default]
    Stereo,
    Mono,
}

impl Channels {
    pub const ALL: [Self; 2] = [Self::Stereo, Self::Mono];

    pub fn count(self) -> u16 {
        match self {
            Self::Stereo => 2,
            Self::Mono => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stereo => "Stereo",
            Self::Mono => "Mono",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BitDepth {
    #[default]
    Int16,
    Int24,
    /// WAV only. FLAC stores it as 24-bit.
    Float32,
}

impl BitDepth {
    pub fn options(format: Format) -> &'static [Self] {
        match format {
            Format::Wav => &[Self::Int16, Self::Int24, Self::Float32],
            Format::Flac => &[Self::Int16, Self::Int24],
            Format::Mp3 | Format::Ogg => &[],
        }
    }

    /// The depth `format` can store that's closest to `self`.
    pub fn for_format(self, format: Format) -> Self {
        match (format, self) {
            (Format::Flac, Self::Float32) => Self::Int24,
            _ => self,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Int16 => "16-bit",
            Self::Int24 => "24-bit",
            Self::Float32 => "32-bit float",
        }
    }
}

/// MP3 constant bitrate, in kbit/s.
pub const MP3_BITRATES: [u16; 5] = [128, 160, 192, 256, 320];
/// Ogg Vorbis quality levels (0 to 10) offered in the UI, with rough bitrates.
pub const OGG_QUALITIES: [(u8, &str); 5] = [
    (3, "~112 kbit/s"),
    (5, "~160 kbit/s"),
    (6, "~192 kbit/s"),
    (8, "~256 kbit/s"),
    (10, "~500 kbit/s"),
];

/// Output settings as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub format: Format,
    pub sample_rate: SampleRate,
    pub channels: Channels,
    pub bit_depth: BitDepth,
    pub mp3_bitrate: u16,
    pub ogg_quality: u8,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            format: Format::default(),
            sample_rate: SampleRate::default(),
            channels: Channels::default(),
            bit_depth: BitDepth::default(),
            mp3_bitrate: 192,
            ogg_quality: 6,
        }
    }
}

impl Output {
    /// The rate to record at, given the device's own rate.
    /// MP3 tops out at 48 kHz.
    pub fn rate(&self, device_rate: u32) -> u32 {
        let rate = self.sample_rate.hz().unwrap_or(device_rate);
        if self.format == Format::Mp3 {
            rate.min(48_000)
        } else {
            rate
        }
    }

    /// e.g. "FLAC · 24-bit · Stereo"
    pub fn summary(&self) -> String {
        let quality = match self.format {
            Format::Wav | Format::Flac => {
                self.bit_depth.for_format(self.format).label().to_string()
            }
            Format::Mp3 => format!("{} kbit/s", self.mp3_bitrate),
            Format::Ogg => format!("q{}", self.ogg_quality),
        };
        let mut parts = vec![self.format.label().to_string(), quality];
        if self.sample_rate != SampleRate::Device {
            parts.push(self.sample_rate.label().to_string());
        }
        parts.push(self.channels.label().to_string());
        parts.join(" · ")
    }
}

/// Everything an encoder needs, fixed when recording starts.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub output: Output,
    pub rate: u32,
    pub channels: u16,
}

pub trait Encoder {
    fn channels(&self) -> u16;

    /// Interleaved samples. A trailing partial frame is dropped.
    fn write(&mut self, samples: &[f32]) -> Result<()>;

    fn write_silence(&mut self, frames: u64) -> Result<()> {
        const CHUNK: u64 = 4096;
        let zeros = vec![0.0; (CHUNK * u64::from(self.channels())) as usize];
        let mut left = frames;
        while left > 0 && !self.is_full() {
            let chunk = left.min(CHUNK);
            self.write(&zeros[..(chunk * u64::from(self.channels())) as usize])?;
            left -= chunk;
        }
        Ok(())
    }

    /// Makes the file on disk playable as it stands, if the format allows.
    fn flush_if_due(&mut self) -> Result<()> {
        Ok(())
    }

    /// True once the format's size limit is reached.
    fn is_full(&self) -> bool {
        false
    }

    fn finish(self: Box<Self>) -> Result<()>;
}

pub fn create(path: &Path, spec: Spec) -> Result<Box<dyn Encoder>> {
    Ok(match spec.output.format {
        Format::Wav => Box::new(wav::Wav::create(path, spec)?),
        Format::Flac => Box::new(flac::Flac::create(path, spec)?),
        Format::Mp3 => Box::new(mp3::Mp3::create(path, spec)?),
        Format::Ogg => Box::new(ogg::Ogg::create(path, spec)?),
    })
}

/// Scales a sample to a signed integer of `bits` bits.
fn to_int(sample: f32, bits: u32) -> i32 {
    let max = ((1i64 << (bits - 1)) - 1) as f32;
    (sample.clamp(-1.0, 1.0) * max).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, channels: u16) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5;
                std::iter::repeat_n(s, usize::from(channels))
            })
            .collect()
    }

    fn encode(output: Output, channels: u16) -> Vec<u8> {
        // Tests run in parallel; give each file its own name.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "earshot-test-{}-{n}.{}",
            std::process::id(),
            output.format.extension()
        ));
        let spec = Spec {
            output,
            rate: 48_000,
            channels,
        };
        let mut encoder = create(&path, spec).unwrap();
        encoder.write_silence(4_800).unwrap();
        for chunk in tone(48_000, channels).chunks(480 * usize::from(channels)) {
            encoder.write(chunk).unwrap();
        }
        encoder.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        bytes
    }

    #[test]
    fn every_format_writes_its_magic() {
        for channels in [1, 2] {
            for format in Format::ALL {
                let output = Output {
                    format,
                    ..Output::default()
                };
                let bytes = encode(output, channels);
                let magic: &[u8] = match format {
                    Format::Wav => b"RIFF",
                    Format::Flac => b"fLaC",
                    Format::Mp3 => &[0xff],
                    Format::Ogg => b"OggS",
                };
                assert!(bytes.starts_with(magic), "{format:?} {channels}ch");
                assert!(bytes.len() > 1000, "{format:?} {channels}ch is too small");
            }
        }
    }

    #[test]
    fn flac_header_counts_every_sample() {
        for bit_depth in [BitDepth::Int16, BitDepth::Int24] {
            let output = Output {
                format: Format::Flac,
                bit_depth,
                ..Output::default()
            };
            let bytes = encode(output, 2);
            // STREAMINFO starts at byte 8. Total samples: low 4 bits of byte 21 and bytes 22..26.
            let total = (u64::from(bytes[21] & 0x0f) << 32)
                | u64::from(u32::from_be_bytes([
                    bytes[22], bytes[23], bytes[24], bytes[25],
                ]));
            assert_eq!(total, 52_800);
            // Fixed block size, even though the last frame is shorter.
            assert_eq!(bytes[8..12], [0x10, 0x00, 0x10, 0x00]);
        }
    }

    #[test]
    fn wav_depths_round_trip() {
        for bit_depth in [BitDepth::Int16, BitDepth::Int24, BitDepth::Float32] {
            let output = Output {
                bit_depth,
                ..Output::default()
            };
            let bytes = encode(output, 2);
            let reader = hound::WavReader::new(std::io::Cursor::new(bytes)).unwrap();
            assert_eq!(reader.duration(), 52_800);
        }
    }

    #[test]
    fn mp3_rate_is_capped() {
        let output = Output {
            format: Format::Mp3,
            sample_rate: SampleRate::Hz96000,
            ..Output::default()
        };
        assert_eq!(output.rate(44_100), 48_000);
        assert_eq!(Output::default().rate(44_100), 44_100);
    }

    #[test]
    fn ints_scale_symmetrically() {
        assert_eq!(to_int(1.0, 16), 32_767);
        assert_eq!(to_int(-2.0, 16), -32_767);
        assert_eq!(to_int(0.5, 24), 4_194_304);
    }
}

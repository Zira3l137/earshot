//! Reading any supported audio file into memory with Symphonia.

use std::fs::File;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use super::Clip;

/// The editor keeps the whole file in memory as `f32`; refuse anything bigger.
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Decodes WAV, FLAC, MP3 or Ogg Vorbis. Slow for long files; call it off the UI thread.
pub fn decode(path: &Path) -> Result<Clip> {
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| {
            log::warn!("can't read {}: {err}", path.display());
            anyhow!("{} isn't a supported audio file", super::file_name(path))
        })?;
    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .context("the file has no audio")?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let rate = params.sample_rate.context("unknown sample rate")?;
    let channels = params.channels.context("unknown channel layout")?.count();
    if let Some(frames) = params.n_frames
        && frames * channels as u64 * 4 > MAX_BYTES
    {
        bail!("the file is too long to edit");
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .context("unsupported codec")?;
    let mut samples = Vec::with_capacity(params.n_frames.unwrap_or(0) as usize * channels);
    let mut buffer: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(err)) if err.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(err).context("can't read the file"),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let buffer = buffer.get_or_insert_with(|| {
                    SampleBuffer::new(decoded.capacity() as u64, *decoded.spec())
                });
                buffer.copy_interleaved_ref(decoded);
                samples.extend_from_slice(buffer.samples());
                if samples.len() as u64 * 4 > MAX_BYTES {
                    bail!("the file is too long to edit");
                }
            }
            // A damaged packet: skip it, like players do.
            Err(Error::DecodeError(err)) => log::warn!("skipping a bad packet: {err}"),
            Err(err) => return Err(err).context("can't decode the file"),
        }
    }
    if samples.is_empty() {
        bail!("the file has no audio");
    }

    Ok(Clip::new(
        path.to_path_buf(),
        rate,
        u16::try_from(channels).context("too many channels")?,
        params.bits_per_sample,
        samples,
    ))
}

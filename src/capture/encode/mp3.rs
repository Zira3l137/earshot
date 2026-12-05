use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use mp3lame_encoder::{
    Bitrate, Builder, FlushNoGap, InterleavedPcm, MonoPcm, Quality, max_required_buffer_size,
};

use super::{Encoder, Spec};

pub struct Mp3 {
    file: BufWriter<File>,
    encoder: mp3lame_encoder::Encoder,
    channels: u16,
    out: Vec<u8>,
}

impl Mp3 {
    pub fn create(path: &Path, spec: Spec) -> Result<Self> {
        let mut builder = Builder::new().context("can't start the MP3 encoder")?;
        let bitrate = match spec.output.mp3_bitrate {
            0..=128 => Bitrate::Kbps128,
            129..=160 => Bitrate::Kbps160,
            161..=192 => Bitrate::Kbps192,
            193..=256 => Bitrate::Kbps256,
            _ => Bitrate::Kbps320,
        };
        builder
            .set_num_channels(spec.channels as u8)
            .and_then(|()| builder.set_sample_rate(spec.rate))
            .and_then(|()| builder.set_brate(bitrate))
            .and_then(|()| builder.set_quality(Quality::NearBest))
            .map_err(|err| anyhow!("bad MP3 settings: {err}"))?;
        let encoder = builder
            .build()
            .map_err(|err| anyhow!("can't start the MP3 encoder: {err}"))?;
        let file = BufWriter::new(
            File::create(path).with_context(|| format!("can't create {}", path.display()))?,
        );
        Ok(Self {
            file,
            encoder,
            channels: spec.channels,
            out: Vec::new(),
        })
    }
}

impl Encoder for Mp3 {
    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let frames = samples.len() / usize::from(self.channels);
        let samples = &samples[..frames * usize::from(self.channels)];
        self.out.clear();
        self.out.reserve(max_required_buffer_size(frames));
        let result = if self.channels == 1 {
            self.encoder.encode_to_vec(MonoPcm(samples), &mut self.out)
        } else {
            self.encoder
                .encode_to_vec(InterleavedPcm(samples), &mut self.out)
        };
        result.map_err(|err| anyhow!("MP3 encoding failed: {err}"))?;
        self.file.write_all(&self.out)?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<()> {
        self.out.clear();
        self.out.reserve(max_required_buffer_size(0));
        self.encoder
            .flush_to_vec::<FlushNoGap>(&mut self.out)
            .map_err(|err| anyhow!("MP3 encoding failed: {err}"))?;
        self.file.write_all(&self.out)?;
        self.file.flush()?;
        Ok(())
    }
}

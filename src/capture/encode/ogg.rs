use std::fs::File;
use std::io::{BufWriter, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoder, VorbisEncoderBuilder};

use super::{Encoder, Spec};

pub struct Ogg {
    encoder: VorbisEncoder<BufWriter<File>>,
    channels: u16,
    planes: Vec<Vec<f32>>,
}

impl Ogg {
    pub fn create(path: &Path, spec: Spec) -> Result<Self> {
        let file = BufWriter::new(
            File::create(path).with_context(|| format!("can't create {}", path.display()))?,
        );
        let rate = NonZeroU32::new(spec.rate).context("sample rate is zero")?;
        let channels = NonZeroU8::new(spec.channels as u8).context("no channels")?;
        let quality = f32::from(spec.output.ogg_quality.min(10)) / 10.0;
        let encoder = VorbisEncoderBuilder::new(rate, channels, file)
            .map_err(|err| anyhow!("can't start the Vorbis encoder: {err}"))?
            .bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr {
                target_quality: quality,
            })
            .build()
            .map_err(|err| anyhow!("can't start the Vorbis encoder: {err}"))?;
        Ok(Self {
            encoder,
            channels: spec.channels,
            planes: vec![Vec::new(); usize::from(spec.channels)],
        })
    }
}

impl Encoder for Ogg {
    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let channels = usize::from(self.channels);
        for plane in &mut self.planes {
            plane.clear();
        }
        for frame in samples.chunks_exact(channels) {
            for (plane, &sample) in self.planes.iter_mut().zip(frame) {
                plane.push(sample);
            }
        }
        if self.planes[0].is_empty() {
            return Ok(());
        }
        self.encoder
            .encode_audio_block(&self.planes)
            .map_err(|err| anyhow!("Vorbis encoding failed: {err}"))
    }

    fn finish(self: Box<Self>) -> Result<()> {
        let mut file = self
            .encoder
            .finish()
            .map_err(|err| anyhow!("Vorbis encoding failed: {err}"))?;
        file.flush()?;
        Ok(())
    }
}

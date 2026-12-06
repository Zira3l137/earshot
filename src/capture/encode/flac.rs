//! Streaming FLAC: frames go to disk as they fill. STREAMINFO is rewritten
//! with the final sample count when the recording ends.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{Context as _, Result, anyhow};
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, Stream, StreamInfo};
use flacenc::error::{Verified, Verify};
use flacenc::source::{Fill, FrameBuf};

use super::{BitDepth, Encoder, Format, Spec, to_int};

const BLOCK: usize = 4096;

pub struct Flac {
    file: BufWriter<File>,
    config: Verified<flacenc::config::Encoder>,
    info: StreamInfo,
    frame: FrameBuf,
    pending: Vec<i32>,
    frame_number: usize,
    channels: u16,
    bits: u32,
    sink: ByteSink,
}

impl Flac {
    pub fn create(path: &Path, spec: Spec) -> Result<Self> {
        let bits = match spec.output.bit_depth.for_format(Format::Flac) {
            BitDepth::Int16 => 16,
            _ => 24,
        };
        let channels = usize::from(spec.channels);
        let mut info = StreamInfo::new(spec.rate as usize, channels, bits as usize)
            .map_err(|err| anyhow!("bad FLAC format: {err}"))?;
        // Frame sizes of 0 mean "unknown", which is valid.
        info.set_block_sizes(BLOCK, BLOCK)
            .and_then(|()| info.set_frame_sizes(0, 0))
            .map_err(|err| anyhow!("bad FLAC format: {err}"))?;
        let config = flacenc::config::Encoder::default()
            .into_verified()
            .map_err(|(_, err)| anyhow!("bad FLAC settings: {err}"))?;

        let mut file = BufWriter::new(
            File::create(path).with_context(|| format!("can't create {}", path.display()))?,
        );
        let mut sink = ByteSink::new();
        write_header(&info, &mut sink)?;
        file.write_all(sink.as_slice())?;

        Ok(Self {
            file,
            config,
            info,
            frame: FrameBuf::with_size(channels, BLOCK).map_err(|err| anyhow!("{err}"))?,
            pending: Vec::with_capacity(BLOCK * channels),
            frame_number: 0,
            channels: spec.channels,
            bits,
            sink,
        })
    }

    fn encode_pending(&mut self, frames: usize) -> Result<()> {
        let samples = frames * usize::from(self.channels);
        if self.frame.size() != frames {
            self.frame.resize(frames);
        }
        self.frame
            .fill_interleaved(&self.pending[..samples])
            .map_err(|err| anyhow!("{err}"))?;
        let frame = flacenc::encode_fixed_size_frame(
            &self.config,
            &self.frame,
            self.frame_number,
            &self.info,
        )
        .map_err(|err| anyhow!("FLAC encoding failed: {err}"))?;
        self.info.update_frame_info(&frame);
        self.sink.clear();
        frame
            .write(&mut self.sink)
            .map_err(|err| anyhow!("FLAC encoding failed: {err}"))?;
        self.file.write_all(self.sink.as_slice())?;
        self.pending.drain(..samples);
        self.frame_number += 1;
        Ok(())
    }
}

impl Encoder for Flac {
    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let whole = samples.len() - samples.len() % usize::from(self.channels);
        self.pending
            .extend(samples[..whole].iter().map(|&s| to_int(s, self.bits)));
        while self.pending.len() >= BLOCK * usize::from(self.channels) {
            self.encode_pending(BLOCK)?;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<()> {
        let tail = self.pending.len() / usize::from(self.channels);
        if tail > 0 {
            self.encode_pending(tail)?;
        }
        // update_frame_info lowers the minimum block size to the short last
        // frame. FLAC excludes the last frame from that minimum, and readers
        // such as Symphonia treat min != max as a variable-size stream.
        self.info
            .set_block_sizes(BLOCK, BLOCK)
            .map_err(|err| anyhow!("can't write the FLAC header: {err}"))?;
        // Same size as the placeholder, so it overwrites it exactly.
        self.sink.clear();
        write_header(&self.info, &mut self.sink)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(self.sink.as_slice())?;
        self.file.flush()?;
        Ok(())
    }
}

/// "fLaC" plus STREAMINFO.
fn write_header(info: &StreamInfo, sink: &mut ByteSink) -> Result<()> {
    Stream::with_stream_info(info.clone())
        .write(sink)
        .map_err(|err| anyhow!("can't write the FLAC header: {err}"))
}

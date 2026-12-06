//! Simple audio cutting.
//!
//! The decoded audio is never modified. An [`Edit`] is a list of the
//! stretches of it that are kept, in order, so cuts and undo are instant
//! and nothing is copied until the file is saved.
//!
//! Positions on the edited result are "timeline" frames; positions in the
//! decoded audio are "source" frames.

mod decode;
mod playback;
mod save;

use std::ops::Range;
use std::path::{Path, PathBuf};

pub use decode::decode;
pub use playback::Player;
pub use save::{save, save_copy_path};

/// Frames summarised by one waveform peak.
const PEAK_BLOCK: usize = 256;

/// Length of the fade applied on each side of a cut, so joins don't click.
const JOIN_FADE_SECS: f32 = 0.003;

/// Decoded audio, interleaved `f32`, plus a coarse waveform for drawing.
pub struct Clip {
    pub path: PathBuf,
    pub rate: u32,
    pub channels: u16,
    /// The source's bit depth, if it has one (WAV, FLAC).
    pub bits: Option<u32>,
    pub samples: Vec<f32>,
    /// Lowest and highest sample of each block of [`PEAK_BLOCK`] frames, channels mixed.
    peaks: Vec<(f32, f32)>,
}

impl Clip {
    pub fn new(
        path: PathBuf,
        rate: u32,
        channels: u16,
        bits: Option<u32>,
        samples: Vec<f32>,
    ) -> Self {
        let peaks = peaks(&samples, usize::from(channels));
        Self {
            path,
            rate,
            channels,
            bits,
            samples,
            peaks,
        }
    }

    pub fn frames(&self) -> u64 {
        (self.samples.len() / usize::from(self.channels)) as u64
    }

    pub fn name(&self) -> String {
        file_name(&self.path)
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn peaks(samples: &[f32], channels: usize) -> Vec<(f32, f32)> {
    samples
        .chunks(PEAK_BLOCK * channels)
        .map(|block| {
            block
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                .fold((0.0f32, 0.0f32), |(low, high), s| (low.min(s), high.max(s)))
        })
        .collect()
}

/// The kept stretches of a clip, with undo.
#[derive(Debug, Clone)]
pub struct Edit {
    /// Source frame ranges, in playback order, never empty ranges.
    segments: Vec<Range<u64>>,
    history: Vec<Vec<Range<u64>>>,
    source_frames: u64,
}

impl Edit {
    pub fn new(source_frames: u64) -> Self {
        Self {
            segments: (source_frames > 0)
                .then_some(0..source_frames)
                .into_iter()
                .collect(),
            history: Vec::new(),
            source_frames,
        }
    }

    /// Timeline length in frames.
    pub fn len(&self) -> u64 {
        self.segments.iter().map(|s| s.end - s.start).sum()
    }

    /// A copy without the undo history, for the player.
    pub fn snapshot(&self) -> Self {
        Self {
            segments: self.segments.clone(),
            history: Vec::new(),
            source_frames: self.source_frames,
        }
    }

    pub fn is_edited(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Removes a timeline range.
    pub fn delete(&mut self, range: Range<u64>) {
        let range = self.clamp(range);
        if range.is_empty() || range == (0..self.len()) {
            return;
        }
        let kept = [0..range.start, range.end..self.len()]
            .into_iter()
            .flat_map(|part| self.source_ranges(part))
            .collect();
        self.commit(kept);
    }

    /// Keeps only a timeline range.
    pub fn trim(&mut self, range: Range<u64>) {
        let range = self.clamp(range);
        if range.is_empty() || range == (0..self.len()) {
            return;
        }
        let kept = self.source_ranges(range);
        self.commit(kept);
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.history.pop() {
            self.segments = previous;
        }
    }

    pub fn reset(&mut self) {
        if self.is_edited() {
            *self = Self::new(self.source_frames);
        }
    }

    /// Copies timeline frames starting at `start` into `out` (interleaved).
    /// Returns the number of frames copied, fewer at the end of the timeline.
    pub fn read(&self, clip: &Clip, start: u64, out: &mut [f32]) -> usize {
        let channels = usize::from(clip.channels);
        let wanted = (out.len() / channels) as u64;
        let mut written = 0usize;
        for range in self.source_ranges(start..start.saturating_add(wanted)) {
            let from = range.start as usize * channels;
            let to = range.end as usize * channels;
            out[written..written + (to - from)].copy_from_slice(&clip.samples[from..to]);
            written += to - from;
        }
        written / channels
    }

    /// The whole edited audio, with short fades on each side of every cut.
    pub fn render(&self, clip: &Clip) -> Vec<f32> {
        let channels = usize::from(clip.channels);
        let fade = ((clip.rate as f32 * JOIN_FADE_SECS) as usize).max(1);
        let mut out = Vec::with_capacity(self.len() as usize * channels);
        for (index, range) in self.segments.iter().enumerate() {
            let start = out.len();
            out.extend_from_slice(
                &clip.samples[range.start as usize * channels..range.end as usize * channels],
            );
            let frames = (out.len() - start) / channels;
            let fade = fade.min(frames / 2);
            let segment = &mut out[start..];
            if index > 0 {
                for frame in 0..fade {
                    let gain = frame as f32 / fade as f32;
                    segment[frame * channels..(frame + 1) * channels]
                        .iter_mut()
                        .for_each(|s| *s *= gain);
                }
            }
            if index + 1 < self.segments.len() {
                for frame in 0..fade {
                    let gain = frame as f32 / fade as f32;
                    let at = frames - 1 - frame;
                    segment[at * channels..(at + 1) * channels]
                        .iter_mut()
                        .for_each(|s| *s *= gain);
                }
            }
        }
        out
    }

    /// Waveform columns for a view `columns` wide: lowest and highest sample in each.
    pub fn columns(&self, clip: &Clip, columns: usize) -> Vec<(f32, f32)> {
        let len = self.len();
        if columns == 0 || len == 0 {
            return Vec::new();
        }
        (0..columns as u64)
            .map(|column| {
                let start = column * len / columns as u64;
                let end = ((column + 1) * len / columns as u64).max(start + 1);
                self.source_ranges(start..end)
                    .into_iter()
                    .flat_map(|range| {
                        let first = (range.start as usize) / PEAK_BLOCK;
                        let last = (range.end as usize).div_ceil(PEAK_BLOCK);
                        clip.peaks[first.min(clip.peaks.len())..last.min(clip.peaks.len())]
                            .iter()
                            .copied()
                    })
                    .fold((0.0f32, 0.0f32), |(low, high), (l, h)| {
                        (low.min(l), high.max(h))
                    })
            })
            .collect()
    }

    /// The source ranges behind a timeline range.
    fn source_ranges(&self, range: Range<u64>) -> Vec<Range<u64>> {
        let mut out = Vec::new();
        let mut at = 0u64;
        for segment in &self.segments {
            let len = segment.end - segment.start;
            let (from, to) = (range.start.max(at), range.end.min(at + len));
            if from < to {
                out.push(segment.start + (from - at)..segment.start + (to - at));
            }
            at += len;
            if at >= range.end {
                break;
            }
        }
        out
    }

    fn clamp(&self, range: Range<u64>) -> Range<u64> {
        let len = self.len();
        range.start.min(len)..range.end.min(len)
    }

    fn commit(&mut self, mut kept: Vec<Range<u64>>) {
        // Neighbouring stretches that touch in the source are one stretch.
        kept.dedup_by(|next, previous| {
            if previous.end == next.start {
                previous.end = next.end;
                true
            } else {
                false
            }
        });
        self.history
            .push(std::mem::replace(&mut self.segments, kept));
    }
}

/// "1:05.250"
pub fn format_time(frames: u64, rate: u32) -> String {
    let millis = frames * 1000 / u64::from(rate.max(1));
    let (minutes, seconds, millis) = (millis / 60_000, millis / 1000 % 60, millis % 1000);
    format!("{minutes}:{seconds:02}.{millis:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mono clip whose sample value is its own frame index.
    fn ramp(frames: usize) -> Clip {
        Clip::new(
            "ramp.wav".into(),
            1000,
            1,
            Some(16),
            (0..frames).map(|i| i as f32).collect(),
        )
    }

    fn timeline(edit: &Edit, clip: &Clip) -> Vec<f32> {
        let mut out = vec![0.0; edit.len() as usize];
        assert_eq!(edit.read(clip, 0, &mut out), out.len());
        out
    }

    #[test]
    fn delete_and_trim() {
        let clip = ramp(10);
        let mut edit = Edit::new(clip.frames());
        edit.delete(2..4);
        assert_eq!(timeline(&edit, &clip), [0., 1., 4., 5., 6., 7., 8., 9.]);
        edit.trim(1..5);
        assert_eq!(timeline(&edit, &clip), [1., 4., 5., 6.]);
        edit.delete(0..1);
        assert_eq!(timeline(&edit, &clip), [4., 5., 6.]);
        assert_eq!(edit.len(), 3);
    }

    #[test]
    fn undo_and_reset() {
        let clip = ramp(10);
        let mut edit = Edit::new(clip.frames());
        edit.delete(0..5);
        edit.delete(0..1);
        edit.undo();
        assert_eq!(timeline(&edit, &clip), [5., 6., 7., 8., 9.]);
        edit.reset();
        assert!(!edit.is_edited());
        assert_eq!(edit.len(), 10);
    }

    #[test]
    fn whole_or_empty_ranges_do_nothing() {
        let clip = ramp(10);
        let mut edit = Edit::new(clip.frames());
        edit.delete(0..10);
        edit.trim(3..3);
        edit.delete(20..30);
        assert!(!edit.is_edited());
    }

    #[test]
    fn rejoined_stretches_merge() {
        let clip = ramp(10);
        let mut edit = Edit::new(clip.frames());
        edit.delete(3..5);
        edit.undo();
        edit.trim(0..10);
        assert_eq!(edit.segments.len(), 1);
        assert_eq!(edit.segments[0], 0..10);
    }

    #[test]
    fn read_crosses_cuts() {
        let clip = ramp(10);
        let mut edit = Edit::new(clip.frames());
        edit.delete(2..8);
        let mut out = [0.0; 3];
        assert_eq!(edit.read(&clip, 1, &mut out), 3);
        assert_eq!(out, [1., 8., 9.]);
        assert_eq!(edit.read(&clip, 3, &mut out), 1);
    }

    #[test]
    fn render_fades_only_at_cuts() {
        let clip = Clip::new("one.wav".into(), 1000, 1, None, vec![1.0; 100]);
        let mut edit = Edit::new(clip.frames());
        assert_eq!(edit.render(&clip), vec![1.0; 100]);
        edit.delete(40..60);
        let out = edit.render(&clip);
        assert_eq!(out.len(), 80);
        assert_eq!(out[0], 1.0);
        assert_eq!(out[79], 1.0);
        assert_eq!(out[39], 0.0);
        assert_eq!(out[40], 0.0);
        assert_eq!(out[20], 1.0);
    }

    #[test]
    fn columns_cover_the_timeline() {
        let samples = (0..2048)
            .map(|i| if i < 1024 { 0.5 } else { -0.25 })
            .collect();
        let clip = Clip::new("x.wav".into(), 48_000, 1, None, samples);
        let edit = Edit::new(clip.frames());
        let columns = edit.columns(&clip, 2);
        assert_eq!(columns, [(0.0, 0.5), (-0.25, 0.0)]);
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(65_250, 1000), "1:05.250");
        assert_eq!(format_time(0, 48_000), "0:00.000");
    }
}

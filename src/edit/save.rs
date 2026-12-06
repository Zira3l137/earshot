//! Writing an edit back to disk with the recorder's encoders.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use super::{Clip, Edit};
use crate::capture::encode::{self, BitDepth, Format, Output, Spec};

/// Encodes the edited audio to `path`, in the format its extension names.
/// Quality settings come from `output`; WAV and FLAC keep the source's bit depth.
/// Writes a temporary file first, so a failed save never damages `path`.
pub fn save(clip: &Clip, edit: &Edit, path: &Path, output: Output) -> Result<()> {
    let format = format_for(path)?;
    let mut output = Output { format, ..output };
    output.bit_depth = match clip.bits {
        Some(..=16) => BitDepth::Int16,
        Some(24) => BitDepth::Int24,
        Some(32) if format == Format::Wav => BitDepth::Float32,
        _ => output.bit_depth,
    };
    if format == Format::Mp3 && (clip.channels > 2 || clip.rate > 48_000) {
        bail!("MP3 can't store this audio; save as WAV or FLAC instead");
    }

    let temporary = path.with_extension(format!("earshot-tmp.{}", format.extension()));
    let result = (|| {
        let spec = Spec {
            output,
            rate: clip.rate,
            channels: clip.channels,
        };
        let mut encoder = encode::create(&temporary, spec)?;
        let audio = edit.render(clip);
        let block = 4096 * usize::from(clip.channels);
        for part in audio.chunks(block) {
            encoder.write(part)?;
        }
        encoder.finish()
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(err);
    }
    std::fs::rename(&temporary, path).with_context(|| format!("can't replace {}", path.display()))
}

/// "Earshot 2026-12-06 18-00-00.wav" becomes "Earshot 2026-12-06 18-00-00 (edited).wav",
/// or "(edited 2)" and so on if that exists.
pub fn save_copy_path(source: &Path) -> PathBuf {
    let stem = source.file_stem().map_or_else(
        || "audio".into(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let extension = source
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wav".into());
    let folder = source.parent().unwrap_or(Path::new("."));
    let mut path = folder.join(format!("{stem} (edited).{extension}"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} (edited {n}).{extension}"));
        n += 1;
    }
    path
}

fn format_for(path: &Path) -> Result<Format> {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    Format::ALL
        .into_iter()
        .find(|format| format.extension() == extension)
        .with_context(|| format!("can't save .{extension} files"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("earshot-save-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_every_format() {
        let dir = temp("formats");
        let samples: Vec<f32> = (0..48_000 * 2)
            .map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5)
            .collect();
        for format in Format::ALL {
            let path = dir.join(format!("clip.{}", format.extension()));
            let clip = Clip::new(path.clone(), 48_000, 2, Some(16), samples.clone());
            let mut edit = Edit::new(clip.frames());
            edit.delete(12_000..36_000);
            save(&clip, &edit, &path, Output::default()).unwrap();

            let saved = crate::edit::decode(&path).unwrap();
            assert_eq!(saved.channels, 2);
            assert_eq!(saved.rate, 48_000);
            // Lossy codecs pad a little; lossless ones are exact.
            let frames = saved.frames() as i64;
            assert!(
                (frames - 24_000).abs() < 3_000,
                "{format:?}: {frames} frames"
            );
            if matches!(format, Format::Wav | Format::Flac) {
                assert_eq!(frames, 24_000, "{format:?}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copies_get_fresh_names() {
        let dir = temp("names");
        let source = dir.join("take.flac");
        let first = save_copy_path(&source);
        assert_eq!(first, dir.join("take (edited).flac"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(save_copy_path(&source), dir.join("take (edited 2).flac"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_extensions_are_refused() {
        assert!(format_for(Path::new("a.aiff")).is_err());
        assert_eq!(format_for(Path::new("a.FLAC")).unwrap(), Format::Flac);
    }
}

<p align="center">
  <img src="assets/banner.png" alt="Earshot: press a hotkey, get the audio" width="840">
</p>

# Earshot

Tray-resident audio recorder for Windows. Press a hotkey, get the audio.

- **Record anything you hear**: a playback device (loopback), a microphone, or **one app** on its own.
- **Global hotkeys** for start/stop, pause/resume and stop, each assignable in settings. F-keys work alone.
- **Output formats**: WAV (16/24-bit, 32-bit float), FLAC (16/24-bit), MP3 (128–320 kbit/s), Ogg Vorbis. Pick the sample rate and stereo or mono.
- **Cut recordings right away.** Open the last recording, or drop any WAV, FLAC, MP3 or Ogg file on the window, select on the waveform, keep or delete the selection, listen, and save over it or as a copy.
- **Lives in the tray.** Left-click opens the window, right-click shows the menu. The close button hides to the tray (you can turn that off).
- **Looks at home on Windows 11**: custom title bar, Mica or Mica Alt backdrop, light/dark theme and an accent color.

## Download

Grab `Earshot-<version>-windows-x64.zip` from [Releases](https://github.com/Zira3l137/earshot/releases). The **nightly** pre-release is rebuilt from `main` every night.

Requirements:

- Windows 10 or 11, x64.
- Recording a single app needs Windows 10 version 2004 or later.
- Mica backdrops need Windows 11. On Windows 10, pick **Solid**.

## Use

| Action | Default hotkey |
| --- | --- |
| Start / stop recording | `Ctrl + Alt + R` |
| Pause / resume | `Ctrl + Alt + P` |
| Stop recording | not set |

Files are named `Earshot YYYY-MM-DD HH-MM-SS.<ext>` and saved to `Music\Earshot` unless you choose another folder. With the window focused, Space starts and stops recording.

To cut a file, click **Edit** on the last recording, use the scissors button in the title bar, or drop a file on the window. Drag on the waveform to select; Space plays, Delete cuts, Ctrl+Z undoes.

Run `Earshot.exe --hidden` to start in the tray only, e.g. from the Startup folder.

Settings live in `%APPDATA%\Earshot\settings.toml`, the log in `%APPDATA%\Earshot\earshot.log`.

## Robustness

- **Silence is kept.** Windows sends nothing while nothing plays, so gaps are padded from packet timestamps.
- **Devices come and go.** If the device disappears or the default changes, capture reopens and continues the same file.
- **Crashes don't eat WAVs.** The header is rewritten every second.
- **Sleep and pauses are left out** instead of being filled with zeros.
- **Size limits are respected.** WAV stops cleanly at 4 GiB.
- **One copy at a time.** Launching Earshot again shows the running window.

## Build

Needs Windows, the MSVC build tools and a Rust toolchain new enough for `gpui-fast` (1.100 or later). LAME and libvorbis are compiled from bundled sources by the `cc` crate, so no extra libraries are needed.

```sh
cargo build --release
```

CI runs `cargo fmt --check`, `cargo clippy -D warnings` and `cargo test` on every push. Pushing a `v*` tag that matches the `Cargo.toml` version publishes a release.

## Layout

| Path | Role |
| --- | --- |
| `src/main.rs` | Startup, single instance, command loop |
| `src/app.rs` | `Controller`: state shared by the tray, hotkeys and window |
| `src/ui/` | The window: title bar, home and settings pages, widgets |
| `src/theme.rs` | Colors and backdrop from the appearance settings |
| `src/hotkey.rs` | Key combos, labels, per-action OS registration |
| `src/tray.rs` | Tray icon and menu |
| `src/platform.rs` | Hiding the window to the tray |
| `src/instance.rs` | Single-instance guard |
| `src/settings.rs` | Load and save settings |
| `src/capture/mod.rs` | `Recording`, targets, device and app lists |
| `src/capture/wasapi.rs` | WASAPI capture loop, device reopening, app loopback |
| `src/capture/process.rs` | Finding apps by executable name |
| `src/capture/timeline.rs` | Gap padding against packet timestamps |
| `src/capture/encode/` | WAV, FLAC, MP3 and Ogg Vorbis encoders |
| `src/edit/` | Editor core: decoding, the edit list, playback, saving |
| `src/ui/editor.rs` | The editor page and its waveform |
| `assets/` | Icon, banner, tray and UI icons |

New to Win32? See [`docs/windows-guide.md`](docs/windows-guide.md).

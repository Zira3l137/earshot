<p align="center">
  <img src="assets/banner.png" alt="Earshot: press a hotkey, get the audio" width="840">
</p>

# Earshot

Tray-resident audio recorder for Windows. Press a hotkey, get a WAV.

- Records **system audio** (WASAPI loopback of the default output) or the **default microphone**.
- Global hotkey, assignable in the window (default `Ctrl + Alt + R`). F-keys work alone.
- Lives in the tray: left-click opens the window, right-click shows the menu. Closing the window keeps it running.
- 16-bit stereo WAV at the device's rate, named `Earshot YYYY-MM-DD HH-MM-SS.wav`.

## Robustness

- Silence during loopback is kept. Windows sends no packets while nothing plays, so gaps are padded from packet timestamps.
- If the device disappears or the default device changes, capture reopens on the new default and continues the same file.
- The WAV header is rewritten every second, so a crash leaves a playable file.
- After sleep, the suspended time is skipped instead of being filled with zeros.
- Stops cleanly at the 4 GiB WAV limit (about 6 hours at 48 kHz).
- Single instance: launching it again shows the running window.

## Build

Needs a Rust toolchain new enough for `gpui-fast` (its repo pins 1.100).

```sh
cargo build --release
```

Run with `--hidden` to start in the tray only (for autostart).

Settings: `%APPDATA%\Earshot\settings.toml`. Log: `%APPDATA%\Earshot\earshot.log`.

## Layout

| File | Role |
| --- | --- |
| `src/main.rs` | Startup, single instance, command loop |
| `src/app.rs` | `Controller`: state shared by tray, hotkey and window |
| `src/ui.rs` | The GPUI window |
| `src/hotkey.rs` | Key combo to `HotKey`, labels, OS registration |
| `src/tray.rs` | Tray icon and menu |
| `src/instance.rs` | Single-instance guard |
| `src/settings.rs` | Load and save settings |
| `src/capture/mod.rs` | `Recording`: capture thread handle |
| `src/capture/wasapi.rs` | WASAPI capture loop, device reopening |
| `src/capture/timeline.rs` | Gap padding against packet timestamps |
| `src/capture/wav.rs` | WAV writer |

New to Win32? See `docs/windows-guide.md`.

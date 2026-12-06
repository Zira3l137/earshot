# How Earshot talks to Windows

A plain-language tour of the Windows parts of Earshot. No Win32 knowledge assumed.

## The picture

Think of Earshot as a small radio studio.

- **The front desk** (main thread) answers the phone: hotkey presses, tray clicks, window clicks.
- **The tape machine** (capture thread) does nothing but copy sound to tape (the WAV file).
- **The front desk never touches the tape.** It only presses "record" and "stop" and glances at the level meter.

Everything below is about how the front desk gets its calls, and how the tape machine gets its sound.

## Three basics

**Handle.** A number Windows gives you instead of the thing itself. A window, an event or an audio device is "number 0x1F4" to your program. You pass the number back to Windows to use the thing. You close it when done.

**Message.** Windows tells your program what happened by putting a note in a mailbox: "key pressed", "mouse clicked here", "hotkey #7 fired". Every window has a mailbox. Notes go to the thread that created the window.

**Message loop.** A thread that sits in a loop: take a note out of the mailbox, hand it to the right window, repeat. If nobody runs this loop on a thread, notes for that thread's windows pile up and nothing reacts.

## Problem 1: three things want a mailbox

The tray icon, the global hotkey and the GPUI window each create a window (the first two are invisible). All three are created on the main thread, so all their notes land in the main thread's mailbox.

**Fix: let GPUI's loop deliver all of them.** GPUI's loop on Windows takes *every* note for the thread, not only its own:

```rust
// gpui_windows/src/platform.rs
while GetMessageW(&mut msg, None, 0, 0).as_bool() {
    TranslateMessage(&msg);
    DispatchMessageW(&msg);
}
```

`None` means "any window on this thread". So the tray and hotkey windows get their notes for free. That is why `Tray::new` and `Bindings::new` must run inside `application().run(...)`, on the main thread. Created on another thread, their notes would go to a mailbox nobody empties.

## Problem 2: the callbacks can't touch the app

When a hotkey note is delivered, `global-hotkey` calls our handler. At that moment GPUI is in the middle of its loop and does not hand us the app state. Touching it there would mean two places changing the same data at once.

**Fix: drop a command in a queue and leave.**

```rust
// main.rs: one queue for all outside events
let (commands, mut incoming) = mpsc::unbounded::<Command>();

// hotkey.rs: the handler only posts
GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
    if event.state == HotKeyState::Pressed {
        on_press(event.id); // sends Command::Hotkey(id)
    }
}));

// main.rs: a GPUI task picks commands up when it is safe
while let Some(command) = incoming.next().await {
    cx.update(|cx| Controller::dispatch(command, cx));
}
```

Sending wakes the GPUI task, so the command is handled a moment later, with full access to the app.

## Problem 3: Windows eats the hotkey

`RegisterHotKey` (used by `global-hotkey`) grabs the combo system-wide. When you press it, Windows sends "hotkey fired" instead of "key pressed". Our own window never sees the keys.

This bites when you pick a new hotkey and press one that is *already* registered: the window gets nothing. So `Controller::on_hotkey` checks for that case first:

```rust
// Windows swallows registered combos, so picking a combo that is
// already a hotkey lands here instead of in the window.
if let Some(picking) = self.capturing_action() {
    self.capturing = None;
    if picking != action {
        self.error = Some(format!("That combo is already the {} hotkey", action.label()).into());
    }
    ...
}
```

## Problem 4: getting the sound (WASAPI)

WASAPI is Windows' audio API. It is built on **COM**, Microsoft's system of objects you talk to through handles-with-methods. Each thread must say hello to COM once before using it. That is the first line of the capture thread:

```rust
initialize_mta().ok()?; // "this thread uses COM"
```

Then the chain is: device list, then the default device, then an audio client for it.

```rust
let device = enumerator.get_default_device(direction)?;
let mut client = device.get_iaudioclient()?;
client.initialize_client(format, Direction::Capture, mode, None)?;
```

**Loopback.** Opening a *playback* device for *capture* gives you a copy of everything it plays. `wasapi` turns `Render device + Direction::Capture` into the `LOOPBACK` flag for us. That is "System audio".

**Polling.** Every 10 ms the thread asks "how many frames are waiting?" and copies them out. The device keeps 200 ms in its own buffer, so a late wake-up loses nothing.

**Format.** We ask for 32-bit float stereo at the device's rate, with `autoconvert: true`. Windows then converts for us: a 5.1 speaker setup becomes stereo, and a mono mic becomes two equal channels.

## Problem 5: silence disappears

While nothing plays, loopback sends **no packets at all**. Copying packets end to end would cut every pause out of the recording.

**Fix: every packet carries a timestamp.** It is the time it was recorded, read from the PC's high-precision clock (the performance counter). `Timeline` remembers where the next packet *should* start:

- The packet starts later than expected: write zeros for the gap.
- It starts earlier: skip the overlap.
- It is close enough (under 30 ms): just write it.

We also follow each packet's own timestamp rather than counting forward. Otherwise tiny clock differences would add up over an hour of recording.

Sleep is the trap: hours pass between two loop turns. Filling that would write gigabytes of zeros. So a loop turn that comes more than 2 s late means "the PC slept", and the timeline jumps ahead without padding.

## Problem 6: devices come and go

Unplug the headphones and the audio client returns an error on the next read. Every second we also compare the default device's ID with ours, which catches you switching the output in the sound settings.

Either way, `Stream::reopen` opens the device again and keeps writing to the same file. The timeline pads the switch-over gap with silence.

Only the "System audio" and "Microphone" choices follow the default. A device you picked by name stays picked: if it is unplugged, `reopen` waits for that same device to come back.

## Problem 7: one copy only

Two copies would fight over the hotkey. `instance.rs` creates a **named event**: a handle that other programs can find by name, `Local\Earshot.ShowWindow`.

- The first copy creates it and waits on it in a background thread.
- A second copy finds it already exists (`ERROR_ALREADY_EXISTS`), "rings" it with `SetEvent`, and exits.
- The first copy's waiting thread wakes up and sends `Command::Show`.

## Problem 8: closing without quitting

GPUI quits a Windows app when its last window closes. Earshot lives in the tray, so `main.rs` turns that off:

```rust
gpui_platform::application().with_quit_mode(QuitMode::Explicit)
```

The close button sends the window a "please close" note (`WM_CLOSE`). GPUI asks us first, through `on_window_should_close`. Answering `false` keeps the window alive, and we **hide** it instead:

```rust
// platform.rs
ShowWindow(hwnd, SW_HIDE) // gone from screen, taskbar and Alt+Tab
ShowWindow(hwnd, SW_SHOW) // back, with everything as it was
```

Hiding beats closing: reopening is instant, and nothing has to be rebuilt. The `hwnd` is the window's handle, which GPUI hands out through the `raw-window-handle` crate. `Window` also has its own `window_handle` method that means something else, hence the `HasWindowHandle::window_handle(window)` spelling.

## Problem 9: a title bar of our own

With `appears_transparent: true`, Windows stops drawing the title bar and we draw one. But Windows still needs to know where the "buttons" are. It asks with a note (`WM_NCHITTEST`) every time the mouse moves: "what is under the mouse at x, y?"

GPUI answers from areas we mark in the layout:

```rust
div().window_control_area(WindowControlArea::Drag)  // answers HTCAPTION: drag moves the window
caption("close", ..., WindowControlArea::Close)     // answers HTCLOSE
caption("minimize", ..., WindowControlArea::Min)    // answers HTMINBUTTON
```

Windows then does the real work: dragging, snapping, minimizing, and sending `WM_CLOSE` (Problem 8) when you click ×. We only draw them.

Mica is the same idea in reverse: we tell Windows which material to paint behind the window (`set_background_appearance`), then draw translucent surfaces on top so it shows through.

## Problem 10: recording one app

Windows 10 2004 added **process loopback**: a capture stream that only carries one process's sound, whichever device it plays on. `wasapi` opens it with:

```rust
AudioClient::new_application_loopback_client(pid, true) // true: include child processes
```

Two catches:

- **Process IDs change every launch.** So settings store the executable name (`firefox.exe`), and recording looks the ID up when it starts. `process.rs` takes a **snapshot** of all running processes (`CreateToolhelp32Snapshot`) and walks it.
- **Apps play from helper processes.** A browser has dozens of `firefox.exe` processes, and the one making sound is a child. So we pick the *top* one (its parent isn't also `firefox.exe`) and ask for its whole tree.

The app list in the dropdown comes from **audio sessions**: every process that opened an audio stream gets one per device. `list_apps` walks the sessions of every playback device and turns each process ID into a name with `QueryFullProcessImageNameW`.

## Pausing

Pausing doesn't stop the stream. Packets keep arriving and are dropped, so the device buffer never overflows. Each loop turn while paused also moves the timeline to "now" (`skip_to`), so on resume the next packet lands right after the last one and the pause leaves no silence behind.

## Problem 11: playing sound back

The editor plays through the same API that records, in the other direction. Recording *reads* packets out of a device buffer; playback *writes* them in.

```rust
// edit/playback.rs
client.initialize_client(&format, Direction::Render, mode, None)?;
let render = client.get_audiorenderclient()?;
```

The device buffer holds 100 ms. Each time Windows signals the event, the thread asks how much room there is (`get_available_space_in_frames`), copies that much of the edit into it (`write_to_device`), and sleeps again.

Two details:

- **Start after filling.** `start_stream` comes after the first write. Started empty, the device would play a moment of silence first.
- **The playhead lags the writes.** Audio written isn't audio heard: up to 100 ms still sits in the buffer. `get_current_padding` says how much, so the playhead is "frames written minus frames still queued".

As with recording, `autoconvert` lets Windows convert the file's rate and channels to whatever the speakers use.

## Problem 12: files dropped from Explorer

Dragging a file from Explorer is a conversation between two programs. Windows calls it **OLE drag and drop**: the window being dragged over must register as a *drop target*, and Windows then calls it as the drag enters, moves, and drops.

GPUI registers every window as a drop target and turns those calls into ordinary element events, so the panel only declares what to do:

```rust
// ui/mod.rs
.drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(drop_highlight))
.on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| { /* open the first file */ }))
```

`ExternalPaths` is GPUI's name for "files from another program". The outline lights up while one hovers, and the first dropped file opens in the editor.

## One hotkey press, start to finish

1. You press Ctrl+Alt+R in some game.
2. Windows sees a registered combo. It puts a "hotkey fired" note in Earshot's main-thread mailbox.
3. GPUI's loop takes the note and delivers it to `global-hotkey`'s invisible window.
4. `global-hotkey` calls our handler. The handler pushes `Command::Hotkey(id)` onto the queue and returns.
5. GPUI wakes the command task. `Controller::dispatch` calls `on_hotkey`, which finds the action for that ID (Record) and calls `toggle`, which calls `start`.
6. `start` picks a file name and spawns the capture thread. A 50 ms ticker starts.
7. The capture thread says hello to COM, opens loopback on the default speakers and creates the output file.
8. Every 10 ms it drains packets, pads any gaps and hands the samples to the encoder (WAV, FLAC, MP3 or Vorbis). A WAV also gets its header rewritten each second.
9. Every 50 ms the ticker reads the peak level. It redraws the meter and turns the tray icon red.
10. You press the hotkey again. Steps 2–5 repeat, and `toggle` sets the stop flag.
11. The capture thread sees the flag. It pads silence up to "now", finishes the file and exits.
12. The ticker notices the thread has finished, shows the file under "last recording" and turns the tray icon back to idle.

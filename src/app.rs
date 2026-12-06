//! App state shared by the tray, the hotkey and the window.

use std::path::PathBuf;
use std::str::FromStr as _;
use std::time::Duration;

use futures::channel::mpsc::UnboundedSender;
use global_hotkey::hotkey::HotKey;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, Global, SharedString, Task, TitlebarOptions,
    WeakEntity, WindowBounds, WindowOptions, px, size,
};

use crate::capture::encode::Output;
use crate::capture::{self, AppChoice, AppInfo, DeviceChoice, DeviceInfo, Recording};
use crate::hotkey::{self, Action, Bindings};
use crate::platform;
use crate::settings::Settings;
use crate::theme::Appearance;
use crate::ui::Panel;

const TICK: Duration = Duration::from_millis(50);

/// Things that come from outside GPUI: tray, hotkey, a second launch.
#[derive(Debug, Clone, Copy)]
pub enum Command {
    /// Start recording, or stop if recording.
    Toggle,
    /// Pause or resume.
    Pause,
    /// A global hotkey, by id.
    Hotkey(u32),
    Show,
    OpenFolder,
    Quit,
}

pub struct Controller {
    pub settings: Settings,
    recording: Option<Recording>,
    /// What the current recording captures, for the status line.
    pub recording_label: SharedString,
    pub last: Option<PathBuf>,
    /// Devices and apps for the pickers, refreshed when a picker opens.
    pub devices: Vec<DeviceInfo>,
    pub apps: Vec<AppInfo>,
    pub error: Option<SharedString>,
    /// Smoothed peak level, 0..=1.
    pub level: f32,
    bindings: Option<Bindings>,
    /// The action whose hotkey is being picked, and the panel picking it.
    /// Capture ends if the window goes away.
    capturing: Option<(Action, WeakEntity<Panel>)>,
    #[cfg(windows)]
    tray: Option<crate::tray::Tray>,
    ticker: Option<Task<()>>,
}

pub struct Shared(pub Entity<Controller>);
impl Global for Shared {}

impl Controller {
    pub fn new(commands: UnboundedSender<Command>) -> Self {
        let settings = Settings::load();
        let mut error = None;

        let send = move |command| {
            commands.unbounded_send(command).ok();
        };

        let bindings = match Bindings::new({
            let send = send.clone();
            move |id| send(Command::Hotkey(id))
        }) {
            Ok(bindings) => Some(bindings),
            Err(err) => {
                log::error!("hotkeys unavailable: {err:#}");
                error = Some("Global hotkeys are unavailable".into());
                None
            }
        };

        #[cfg(windows)]
        let tray = crate::tray::Tray::new(send)
            .map_err(|err| log::error!("tray icon unavailable: {err:#}"))
            .ok();
        #[cfg(not(windows))]
        drop(send);

        let mut this = Self {
            settings,
            recording: None,
            recording_label: SharedString::default(),
            last: None,
            devices: Vec::new(),
            apps: Vec::new(),
            error,
            level: 0.0,
            bindings,
            capturing: None,
            #[cfg(windows)]
            tray,
            ticker: None,
        };

        for action in Action::ALL {
            let saved = this.settings.hotkeys.get(action).map(HotKey::from_str);
            let hotkey = match saved {
                Some(Ok(hotkey)) => Some(hotkey),
                Some(Err(err)) => {
                    log::warn!("ignoring the saved {action:?} hotkey: {err}");
                    None
                }
                None => None,
            };
            if let Err(err) = this.bind(action, hotkey) {
                this.error = Some(format!("{err:#}").into());
            }
        }
        this.sync_tray();
        this
    }

    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<Shared>().0.clone()
    }

    /// Runs a command from outside GPUI. Not a method: opening the window
    /// renders it, and rendering reads the controller.
    pub fn dispatch(command: Command, cx: &mut App) {
        let this = Self::global(cx);
        match command {
            Command::Toggle => this.update(cx, |this, cx| this.toggle(cx)),
            Command::Pause => this.update(cx, |this, cx| this.toggle_pause(cx)),
            Command::Hotkey(id) => this.update(cx, |this, cx| this.on_hotkey(id, cx)),
            Command::Show => show_window(cx),
            Command::OpenFolder => this.update(cx, |this, cx| this.open_folder(cx)),
            Command::Quit => {
                this.update(cx, |this, _| this.shutdown());
                cx.quit();
            }
        }
    }

    // Recording

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub fn is_paused(&self) -> bool {
        self.recording.as_ref().is_some_and(Recording::is_paused)
    }

    pub fn is_saving(&self) -> bool {
        self.recording.as_ref().is_some_and(Recording::is_stopping)
    }

    pub fn elapsed(&self) -> Duration {
        self.recording
            .as_ref()
            .map_or(Duration::ZERO, Recording::elapsed)
    }

    fn on_hotkey(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(action) = self.bindings.as_ref().and_then(|b| b.action(id)) else {
            return;
        };
        // Windows swallows registered combos, so picking a combo that is
        // already a hotkey lands here instead of in the window.
        if let Some(picking) = self.capturing_action() {
            self.capturing = None;
            if picking != action {
                self.error =
                    Some(format!("That combo is already the {} hotkey", action.label()).into());
            }
            cx.notify();
            return;
        }
        match action {
            Action::Record => self.toggle(cx),
            Action::Pause => self.toggle_pause(cx),
            Action::Stop => self.stop(cx),
        }
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        match &self.recording {
            Some(recording) => recording.request_stop(),
            None => self.start(cx),
        }
        self.sync_tray();
        cx.notify();
    }

    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if let Some(recording) = &mut self.recording
            && !recording.is_stopping()
        {
            let paused = !recording.is_paused();
            recording.set_paused(paused);
            self.sync_tray();
            cx.notify();
        }
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(recording) = &self.recording {
            recording.request_stop();
            self.sync_tray();
            cx.notify();
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        let target = self.settings.target();
        self.recording_label = target.label().into();
        let output = self.settings.output;
        let started = capture::next_path(&self.settings.folder, output.format.extension())
            .and_then(|path| Recording::start(target, output, path));
        match started {
            Ok(recording) => self.recording = Some(recording),
            Err(err) => {
                self.error = Some(format!("{err:#}").into());
                return;
            }
        }

        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let recording = this.update(cx, |this, cx| {
                    this.tick(cx);
                    this.is_recording()
                });
                if !matches!(recording, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let Some(recording) = &self.recording else {
            return;
        };
        if recording.is_finished() {
            let recording = self.recording.take().expect("checked above");
            match recording.finish() {
                Ok(path) => self.last = Some(path),
                Err(err) => {
                    log::error!("recording failed: {err:#}");
                    self.error = Some(format!("{err:#}").into());
                }
            }
            self.level = 0.0;
        } else if recording.is_paused() {
            self.level = 0.0;
        } else {
            self.level = recording.take_peak().max(self.level * 0.85);
        }
        self.sync_tray();
        cx.notify();
    }

    /// Stops any recording and waits for its file to close.
    pub fn shutdown(&mut self) {
        if let Some(recording) = self.recording.take() {
            match recording.finish() {
                Ok(path) => log::info!("saved {} on exit", path.display()),
                Err(err) => log::error!("recording failed on exit: {err:#}"),
            }
        }
    }

    // Settings

    pub fn set_device(&mut self, device: DeviceChoice, cx: &mut Context<Self>) {
        self.settings.device = device;
        self.save();
        cx.notify();
    }

    pub fn set_app(&mut self, app: Option<AppChoice>, cx: &mut Context<Self>) {
        self.settings.app = app;
        self.save();
        cx.notify();
    }

    /// Re-reads the device list in the background.
    pub fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        let listing = cx
            .background_executor()
            .spawn(async { capture::list_devices() });
        cx.spawn(async move |this, cx| {
            let devices = listing.await;
            this.update(cx, |this, cx| match devices {
                Ok(devices) => {
                    this.devices = devices;
                    cx.notify();
                }
                Err(err) => log::warn!("can't list devices: {err:#}"),
            })
            .ok();
        })
        .detach();
    }

    /// Re-reads the list of apps with audio in the background.
    pub fn refresh_apps(&mut self, cx: &mut Context<Self>) {
        let listing = cx
            .background_executor()
            .spawn(async { capture::list_apps() });
        cx.spawn(async move |this, cx| {
            let apps = listing.await;
            this.update(cx, |this, cx| match apps {
                Ok(apps) => {
                    this.apps = apps;
                    cx.notify();
                }
                Err(err) => log::warn!("can't list apps: {err:#}"),
            })
            .ok();
        })
        .detach();
    }

    /// Closing hides to the tray only if there is a tray to come back from.
    pub fn hides_to_tray(&self) -> bool {
        #[cfg(windows)]
        let has_tray = self.tray.is_some();
        #[cfg(not(windows))]
        let has_tray = false;
        self.settings.close_to_tray && has_tray
    }

    pub fn set_close_to_tray(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings.close_to_tray = enabled;
        self.save();
        cx.notify();
    }

    pub fn set_output(&mut self, output: Output, cx: &mut Context<Self>) {
        self.settings.output = output;
        self.save();
        cx.notify();
    }

    pub fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        self.settings.appearance = appearance;
        self.save();
        cx.notify();
    }

    pub fn set_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.settings.folder = folder;
        self.save();
        cx.notify();
    }

    pub fn hotkey_label(&self, action: Action) -> Option<String> {
        self.bindings
            .as_ref()
            .and_then(|bindings| bindings.get(action))
            .map(|hotkey| hotkey::label(&hotkey))
    }

    /// The action whose hotkey is being picked, if the window is still open.
    pub fn capturing_action(&self) -> Option<Action> {
        self.capturing
            .as_ref()
            .filter(|(_, panel)| panel.upgrade().is_some())
            .map(|(action, _)| *action)
    }

    pub fn begin_capture(
        &mut self,
        action: Action,
        panel: WeakEntity<Panel>,
        cx: &mut Context<Self>,
    ) {
        self.capturing = Some((action, panel));
        self.error = None;
        cx.notify();
    }

    pub fn cancel_capture(&mut self, cx: &mut Context<Self>) {
        self.capturing = None;
        cx.notify();
    }

    /// Ends capture on success. On failure capture stays on so the user can try another combo.
    pub fn set_hotkey(&mut self, hotkey: HotKey, cx: &mut Context<Self>) {
        let Some(action) = self.capturing_action() else {
            return;
        };
        match self.bind(action, Some(hotkey)) {
            Ok(()) => {
                self.capturing = None;
                self.error = None;
                self.settings.hotkeys.set(action, Some(hotkey));
                self.save();
                self.sync_tray();
            }
            Err(err) => self.error = Some(format!("{err:#}").into()),
        }
        cx.notify();
    }

    pub fn clear_hotkey(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Err(err) = self.bind(action, None) {
            self.error = Some(format!("{err:#}").into());
        }
        self.capturing = None;
        self.settings.hotkeys.set(action, None);
        self.save();
        self.sync_tray();
        cx.notify();
    }

    pub fn show_error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(message.into());
        cx.notify();
    }

    pub fn open_folder(&mut self, cx: &mut Context<Self>) {
        let folder = &self.settings.folder;
        if let Err(err) = std::fs::create_dir_all(folder) {
            self.show_error(format!("Can't open folder: {err}"), cx);
            return;
        }
        cx.open_with_system(folder);
    }

    fn bind(&mut self, action: Action, hotkey: Option<HotKey>) -> anyhow::Result<()> {
        match &mut self.bindings {
            Some(bindings) => bindings.set(action, hotkey),
            None => Ok(()),
        }
    }

    fn save(&self) {
        if let Err(err) = self.settings.save() {
            log::error!("can't save settings: {err:#}");
        }
    }

    fn sync_tray(&mut self) {
        #[cfg(windows)]
        {
            use crate::tray::State;
            let elapsed = format_elapsed(self.elapsed());
            let (state, tooltip) = if self.is_paused() {
                (State::Paused, format!("Earshot: paused at {elapsed}"))
            } else if self.is_recording() {
                (State::Recording, format!("Earshot: recording {elapsed}"))
            } else {
                let tooltip = match self.hotkey_label(Action::Record) {
                    Some(label) => format!("Earshot: {label} to record"),
                    None => "Earshot".to_string(),
                };
                (State::Idle, tooltip)
            };
            if let Some(tray) = &mut self.tray {
                tray.update(state, &tooltip);
            }
        }
    }
}

pub fn format_elapsed(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Shows and focuses the window, or opens it if there is none.
pub fn show_window(cx: &mut App) {
    for window in cx.windows() {
        if let Some(window) = window.downcast::<Panel>()
            && window
                .update(cx, |_, window, _| platform::show(window))
                .is_ok()
        {
            return;
        }
    }

    let controller = Controller::global(cx);
    let backdrop = controller.read(cx).settings.appearance.backdrop;
    let (width, height) = crate::ui::HOME_SIZE;
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // The title bar is drawn by `Panel`.
        titlebar: Some(TitlebarOptions {
            title: Some("Earshot".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_background: backdrop.window_background(),
        is_resizable: false,
        app_id: Some("Earshot".into()),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        window.on_window_should_close(cx, |window, cx| {
            let controller = Controller::global(cx);
            if controller.read(cx).hides_to_tray() {
                platform::hide(window);
                false
            } else {
                Controller::dispatch(Command::Quit, cx);
                true
            }
        });
        cx.new(|cx| Panel::new(controller, window, cx))
    });
    match opened {
        Ok(_) => cx.activate(true),
        Err(err) => log::error!("can't open window: {err:#}"),
    }
}

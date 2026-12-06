//! Earshot: a tray-resident audio recorder. Press a hotkey, get a WAV.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Capture, tray and single-instance code only runs on Windows.
#![cfg_attr(not(windows), allow(dead_code))]

mod app;
mod assets;
mod capture;
mod edit;
mod hotkey;
#[cfg(windows)]
mod instance;
mod platform;
mod settings;
mod theme;
#[cfg(windows)]
mod tray;
mod ui;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, AppContext as _, QuitMode};

use crate::app::{Command, Controller, Shared};

fn main() {
    init_logging();
    let hidden = std::env::args().any(|arg| arg == "--hidden");
    let (commands, mut incoming) = mpsc::unbounded::<Command>();

    #[cfg(windows)]
    {
        let commands = commands.clone();
        if !instance::claim(move || {
            commands.unbounded_send(Command::Show).ok();
        }) {
            log::info!("already running, asked it to show its window");
            return;
        }
    }

    // GPUI quits on Windows when the last window closes. Earshot lives in the tray.
    let application = gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(assets::Assets);
    application.run(move |cx: &mut App| {
        let controller = cx.new(|_| Controller::new(commands));
        cx.set_global(Shared(controller.clone()));

        cx.spawn(async move |cx| {
            while let Some(command) = incoming.next().await {
                cx.update(|cx| Controller::dispatch(command, cx));
            }
        })
        .detach();

        // Logoff or shutdown: close the WAV properly.
        cx.on_app_quit(move |cx| {
            controller.update(cx, |c, _| c.shutdown());
            async {}
        })
        .detach();

        if !hidden {
            app::show_window(cx);
        }
    });
}

fn init_logging() {
    use simplelog::{Config, LevelFilter, WriteLogger};

    let Some(dir) = settings::app_dir() else {
        return;
    };
    let file =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::File::create(dir.join("earshot.log")));
    if let Ok(file) = file {
        WriteLogger::init(LevelFilter::Info, Config::default(), file).ok();
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        default_hook(info);
    }));
}

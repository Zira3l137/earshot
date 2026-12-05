//! The main page: record button, level meter, what gets recorded, last file.

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, FontWeight, SharedString, div, prelude::*, px,
    relative,
};

use super::Panel;
use super::widgets::{Item, button, card, divider, dropdown, icon, icon_button, row};
use crate::app::{Controller, format_elapsed};
use crate::assets::icons;
use crate::capture::{AppChoice, DeviceChoice, Flow};
use crate::hotkey::Action;
use crate::theme::Theme;

pub(super) const DEVICE_MENU: &str = "device";
pub(super) const APP_MENU: &str = "app";

impl Panel {
    pub(super) fn home(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let c = self.controller.read(cx);
        div()
            .id("home")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .pt_2()
            .pb_4()
            .child(self.header(c, theme, cx))
            .child(self.capture_card(c, theme, cx))
            .children(self.last_recording(c, theme, cx))
            .children(
                c.error
                    .clone()
                    .map(|error| div().text_xs().text_color(theme.danger).child(error)),
            )
    }

    fn header(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let recording = c.is_recording();
        let paused = c.is_paused();
        let saving = c.is_saving();
        let accent = theme.accent;
        let accent_hover = theme.accent_hover;

        let record = div()
            .id("record")
            .flex_none()
            .size(px(60.))
            .rounded_full()
            .bg(if recording { theme.surface } else { accent })
            .border_2()
            .border_color(accent)
            .when(!recording, |this| {
                this.hover(move |style| style.bg(accent_hover))
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .child(if recording {
                icon(icons::STOP, 26., accent).into_any_element()
            } else {
                div()
                    .size(px(20.))
                    .rounded_full()
                    .bg(theme.on_accent)
                    .into_any_element()
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.toggle(cx));
            }));

        let time: SharedString = if recording {
            // Recording time, frozen while paused.
            format_elapsed(c.elapsed()).into()
        } else {
            "Ready".into()
        };
        let status: SharedString = if saving {
            "Saving…".into()
        } else if paused {
            format!("Paused · {}", c.recording_label).into()
        } else if recording {
            format!("Recording {}", c.recording_label).into()
        } else {
            match c.hotkey_label(Action::Record) {
                Some(label) => format!("Press {label} or click to record").into(),
                None => "Click to record".into(),
            }
        };
        let pause = (recording && !saving).then(|| {
            icon_button(
                "pause",
                if paused { icons::PLAY } else { icons::PAUSE },
                theme,
            )
            .size(px(34.))
            .rounded_full()
            .bg(theme.raised)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.toggle_pause(cx));
            }))
        });

        div()
            .flex()
            .items_center()
            .gap_4()
            .p_3()
            .rounded_lg()
            .bg(theme.surface)
            .border_1()
            .border_color(theme.border)
            .child(record)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(time),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if paused { theme.warning } else { theme.muted })
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(status),
                    )
                    .child(meter(c.level, recording, theme)),
            )
            .children(pause)
    }

    fn capture_card(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let recording = c.is_recording();
        let app_selected = c.settings.app.is_some();

        // Device picker: the two defaults, then every device.
        let default_name = |flow: Flow| {
            c.devices
                .iter()
                .find(|device| device.flow == flow && device.is_default)
                .map(|device| device.name.clone())
        };
        let mut choices = Vec::new();
        let mut items = Vec::new();
        for flow in [Flow::Output, Flow::Input] {
            let choice = DeviceChoice::default_for(flow);
            let mut item = Item::new(choice.label(), c.settings.device == choice);
            if let Some(name) = default_name(flow) {
                item = item.detail(format!("Default: {name}"));
            }
            items.push(item);
            choices.push(choice);
        }
        for device in &c.devices {
            let selected = c.settings.device.id.as_deref() == Some(device.id.as_str());
            items.push(
                Item::new(device.name.clone(), selected).detail(match device.flow {
                    Flow::Output => "Playback, records what it plays",
                    Flow::Input => "Recording device",
                }),
            );
            choices.push(DeviceChoice {
                flow: device.flow,
                id: Some(device.id.clone()),
                name: Some(device.name.clone()),
            });
        }
        let saved = &c.settings.device;
        if saved.id.is_some() && !choices.contains(saved) {
            items.push(Item::new(saved.label(), true).detail("Not connected"));
            choices.push(saved.clone());
        }
        let device = dropdown(
            DEVICE_MENU,
            c.settings.device.label(),
            items,
            !recording && !app_selected,
            self,
            theme,
            cx,
            move |this, index, _, cx| {
                let choice = choices[index].clone();
                this.controller.update(cx, |c, cx| c.set_device(choice, cx));
            },
        );

        // App picker: everything, or one app with audio.
        let mut apps: Vec<Option<AppChoice>> = vec![None];
        let mut items =
            vec![Item::new("All apps", !app_selected).detail("Everything the device plays")];
        for app in &c.apps {
            let selected = c
                .settings
                .app
                .as_ref()
                .is_some_and(|chosen| chosen.exe.eq_ignore_ascii_case(&app.exe));
            items.push(Item::new(app.name.clone(), selected).detail(app.exe.clone()));
            apps.push(Some(AppChoice {
                exe: app.exe.clone(),
                name: app.name.clone(),
            }));
        }
        if let Some(saved) = &c.settings.app
            && !c
                .apps
                .iter()
                .any(|app| app.exe.eq_ignore_ascii_case(&saved.exe))
        {
            items.push(Item::new(saved.name.clone(), true).detail("No audio right now"));
            apps.push(Some(saved.clone()));
        }
        let app = dropdown(
            APP_MENU,
            c.settings
                .app
                .as_ref()
                .map_or("All apps".to_string(), |app| app.name.clone()),
            items,
            !recording,
            self,
            theme,
            cx,
            move |this, index, _, cx| {
                let app = apps[index].clone();
                this.controller.update(cx, |c, cx| c.set_app(app, cx));
            },
        );

        let folder = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(
                div()
                    .max_w(px(200.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(c.settings.folder.display().to_string()),
            )
            .child(
                super::widgets::icon_button("open-folder", icons::FOLDER, theme).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| c.open_folder(cx));
                    }),
                ),
            );

        card(theme)
            .child(row("Device", device, theme))
            .child(divider(theme))
            .child(row("App", app, theme))
            .when(app_selected, |this| {
                this.child(
                    div()
                        .px_3()
                        .pb_2()
                        .text_xs()
                        .text_color(theme.muted)
                        .child("One app is recorded on whatever device it plays to."),
                )
            })
            .child(divider(theme))
            .child(row(
                "Format",
                div()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(c.settings.output.summary()),
                theme,
            ))
            .child(divider(theme))
            .child(row("Saves to", folder, theme))
    }

    fn last_recording(
        &self,
        c: &Controller,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let path = c.last.clone()?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );

        let open = path.clone();
        let reveal = path.clone();
        let copy = path.display().to_string();
        Some(
            card(theme)
                .flex_row()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .child(icon(icons::PLAY, 12., theme.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name),
                )
                .child(button("last-play", "Play", theme).on_click(
                    cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_with_system(&open)),
                ))
                .child(
                    button("last-show", "Show", theme).on_click(
                        cx.listener(move |_, _: &ClickEvent, _, cx| cx.reveal_path(&reveal)),
                    ),
                )
                .child(
                    button("last-copy", "Copy path", theme).on_click(cx.listener(
                        move |_, _: &ClickEvent, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        },
                    )),
                ),
        )
    }
}

/// Peak level on a -60..0 dB scale.
fn meter(level: f32, active: bool, theme: &Theme) -> Div {
    let db = 20.0 * level.max(1e-6).log10();
    let fill = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let color = if db > -1.0 {
        theme.danger
    } else {
        theme.meter_ok
    };
    div()
        .mt_1()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(theme.raised)
        .when(active, |this| {
            this.child(div().h_full().w(relative(fill)).rounded_full().bg(color))
        })
}

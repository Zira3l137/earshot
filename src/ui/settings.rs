//! The settings page.

use gpui::{ClickEvent, Context, PathPromptOptions, SharedString, Window, div, prelude::*, px};

use super::Panel;
use super::widgets::{Item, button, card, divider, dropdown, icon_button, row, section, toggle};
use crate::app::Controller;
use crate::assets::icons;
use crate::capture::encode::{
    BitDepth, Channels, Format, MP3_BITRATES, OGG_QUALITIES, Output, SampleRate,
};
use crate::hotkey::Action;
use crate::theme::{Accent, Backdrop, Mode, Theme};

impl Panel {
    pub(super) fn settings(
        &self,
        theme: &Theme,
        _window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = self.controller.read(cx);
        div()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .pb_4()
            .child(section("General", theme))
            .child(self.general(c, theme, cx))
            .child(section("Output", theme))
            .child(self.output(c, theme, cx))
            .child(section("Hotkeys", theme))
            .child(self.hotkeys(c, theme, cx))
            .child(section("Appearance", theme))
            .child(self.appearance(c, theme, cx))
            .children(
                c.error
                    .clone()
                    .map(|error| div().pt_2().text_xs().text_color(theme.danger).child(error)),
            )
    }

    fn general(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let folder = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(
                div()
                    .id("folder-path")
                    .max_w(px(180.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(c.settings.folder.display().to_string()),
            )
            .child(
                icon_button("folder-open", icons::FOLDER, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| c.open_folder(cx));
                    },
                )),
            )
            .child(
                button("folder-change", "Change", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_folder(cx))),
            );

        card(theme)
            .child(row(
                "Close button hides to tray",
                toggle("close-to-tray", c.settings.close_to_tray, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let enabled = !c.settings.close_to_tray;
                            c.set_close_to_tray(enabled, cx);
                        });
                    },
                )),
                theme,
            ))
            .child(divider(theme))
            .child(row("Save recordings to", folder, theme))
    }

    fn output(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let output = c.settings.output;
        let recording = c.is_recording();
        let update = |change: fn(&mut Output, usize)| {
            move |this: &mut Panel, index: usize, _: &mut Window, cx: &mut Context<Panel>| {
                this.controller.update(cx, |c, cx| {
                    let mut output = c.settings.output;
                    change(&mut output, index);
                    c.set_output(output, cx);
                });
            }
        };

        let format = dropdown(
            "format",
            output.format.label(),
            Format::ALL
                .iter()
                .map(|f| Item::new(f.label(), *f == output.format).detail(f.detail()))
                .collect(),
            !recording,
            self,
            theme,
            cx,
            update(|output, index| output.format = Format::ALL[index]),
        );

        let quality = match output.format {
            Format::Wav | Format::Flac => {
                let depths = BitDepth::options(output.format);
                let current = output.bit_depth.for_format(output.format);
                dropdown(
                    "quality",
                    current.label(),
                    depths
                        .iter()
                        .map(|depth| Item::new(depth.label(), *depth == current))
                        .collect(),
                    !recording,
                    self,
                    theme,
                    cx,
                    move |this, index, _, cx| {
                        let depth = depths[index];
                        this.controller.update(cx, |c, cx| {
                            let mut output = c.settings.output;
                            output.bit_depth = depth;
                            c.set_output(output, cx);
                        });
                    },
                )
            }
            Format::Mp3 => dropdown(
                "quality",
                format!("{} kbit/s", output.mp3_bitrate),
                MP3_BITRATES
                    .iter()
                    .map(|kbps| Item::new(format!("{kbps} kbit/s"), *kbps == output.mp3_bitrate))
                    .collect(),
                !recording,
                self,
                theme,
                cx,
                update(|output, index| output.mp3_bitrate = MP3_BITRATES[index]),
            ),
            Format::Ogg => dropdown(
                "quality",
                format!("Quality {}", output.ogg_quality),
                OGG_QUALITIES
                    .iter()
                    .map(|(q, rate)| {
                        Item::new(format!("Quality {q}"), *q == output.ogg_quality).detail(*rate)
                    })
                    .collect(),
                !recording,
                self,
                theme,
                cx,
                update(|output, index| output.ogg_quality = OGG_QUALITIES[index].0),
            ),
        };

        let sample_rate = dropdown(
            "sample-rate",
            output.sample_rate.label(),
            SampleRate::ALL
                .iter()
                .map(|rate| {
                    let item = Item::new(rate.label(), *rate == output.sample_rate);
                    match (rate, output.format) {
                        (SampleRate::Hz96000, Format::Mp3) => item.detail("MP3 records at 48 kHz"),
                        (SampleRate::Device, _) => item.detail("No resampling"),
                        _ => item,
                    }
                })
                .collect(),
            !recording,
            self,
            theme,
            cx,
            update(|output, index| output.sample_rate = SampleRate::ALL[index]),
        );

        let channels = dropdown(
            "channels",
            output.channels.label(),
            Channels::ALL
                .iter()
                .map(|ch| Item::new(ch.label(), *ch == output.channels))
                .collect(),
            !recording,
            self,
            theme,
            cx,
            update(|output, index| output.channels = Channels::ALL[index]),
        );

        let quality_label = match output.format {
            Format::Wav | Format::Flac => "Bit depth",
            Format::Mp3 => "Bitrate",
            Format::Ogg => "Quality",
        };
        card(theme)
            .child(row("Format", format, theme))
            .child(divider(theme))
            .child(row(quality_label, quality, theme))
            .child(divider(theme))
            .child(row("Sample rate", sample_rate, theme))
            .child(divider(theme))
            .child(row("Channels", channels, theme))
    }

    fn hotkeys(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let capturing = c.capturing_action();
        let rows = Action::ALL.map(|action| {
            let picking = capturing == Some(action);
            let current = c.hotkey_label(action);
            let text: SharedString = if picking {
                "Press keys… (Esc cancels)".into()
            } else {
                current.clone().unwrap_or_else(|| "Not set".into()).into()
            };
            let pill = button(action_id(action, "set"), text, theme)
                .border_1()
                .border_color(if picking { theme.accent } else { theme.border })
                .when(current.is_none() && !picking, |this| {
                    this.text_color(theme.muted)
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.toggle_capture(action, window, cx);
                }));
            let clear = (current.is_some() && !picking).then(|| {
                icon_button(action_id(action, "clear"), icons::X, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.controller
                            .update(cx, |c, cx| c.clear_hotkey(action, cx));
                    },
                ))
            });
            row(
                action.label(),
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(pill)
                    .children(clear),
                theme,
            )
        });

        let mut card = card(theme);
        for (index, row) in rows.into_iter().enumerate() {
            if index > 0 {
                card = card.child(divider(theme));
            }
            card = card.child(row);
        }
        card
    }

    fn appearance(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let current = c.settings.appearance;

        let mode = dropdown(
            "theme-mode",
            current.mode.label(),
            Mode::ALL
                .iter()
                .map(|mode| Item::new(mode.label(), *mode == current.mode))
                .collect(),
            true,
            self,
            theme,
            cx,
            |this, index, _, cx| {
                this.controller.update(cx, |c, cx| {
                    let mut appearance = c.settings.appearance;
                    appearance.mode = Mode::ALL[index];
                    c.set_appearance(appearance, cx);
                });
            },
        );

        let backdrop = dropdown(
            "backdrop",
            current.backdrop.label(),
            Backdrop::ALL
                .iter()
                .map(|backdrop| {
                    let item = Item::new(backdrop.label(), *backdrop == current.backdrop);
                    match backdrop {
                        Backdrop::Solid => item,
                        _ => item.detail("Windows 11"),
                    }
                })
                .collect(),
            true,
            self,
            theme,
            cx,
            |this, index, _, cx| {
                this.controller.update(cx, |c, cx| {
                    let mut appearance = c.settings.appearance;
                    appearance.backdrop = Backdrop::ALL[index];
                    c.set_appearance(appearance, cx);
                });
            },
        );

        let swatches = div().flex().gap(px(6.)).children(Accent::ALL.map(|accent| {
            let selected = accent == current.accent;
            let ring = theme.text;
            div()
                .id(accent.label())
                .size(px(18.))
                .rounded_full()
                .bg(accent.color())
                .cursor_pointer()
                .border_2()
                .border_color(if selected {
                    ring
                } else {
                    gpui::transparent_black()
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.controller.update(cx, |c, cx| {
                        let mut appearance = c.settings.appearance;
                        appearance.accent = accent;
                        c.set_appearance(appearance, cx);
                    });
                }))
        }));

        card(theme)
            .child(row("Theme", mode, theme))
            .child(divider(theme))
            .child(row("Backdrop", backdrop, theme))
            .child(divider(theme))
            .child(row("Accent", swatches, theme))
    }

    fn toggle_capture(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        self.focus.focus(window, cx);
        self.controller.update(cx, |c, cx| {
            if c.capturing_action() == Some(action) {
                c.cancel_capture(cx);
            } else {
                c.begin_capture(action, panel, cx);
            }
        });
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save recordings here".into()),
        });
        let controller = self.controller.clone();
        cx.spawn(async move |_, cx| match picked.await {
            Ok(Ok(Some(mut paths))) => {
                if let Some(folder) = paths.pop() {
                    controller.update(cx, |c, cx| c.set_folder(folder, cx));
                }
            }
            Ok(Err(err)) => {
                controller.update(cx, |c, cx| c.show_error(format!("{err:#}"), cx));
            }
            _ => {}
        })
        .detach();
    }
}

fn action_id(action: Action, part: &'static str) -> SharedString {
    format!("hotkey-{action:?}-{part}").into()
}

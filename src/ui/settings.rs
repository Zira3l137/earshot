//! The settings page.

use gpui::{ClickEvent, Context, PathPromptOptions, SharedString, Window, div, prelude::*, px};

use super::Panel;
use super::widgets::{Item, button, card, divider, dropdown, icon_button, row, section, toggle};
use crate::app::Controller;
use crate::assets::icons;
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
            .child(section("Hotkey", theme))
            .child(self.hotkey(c, theme, cx))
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

    fn hotkey(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let capturing = c.is_capturing();
        let text: SharedString = if capturing {
            "Press keys… (Esc cancels)".into()
        } else {
            c.hotkey_label().unwrap_or_else(|| "Not set".into()).into()
        };
        let pill = button("hotkey", text, theme)
            .border_1()
            .border_color(if capturing {
                theme.accent
            } else {
                theme.border
            })
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_capture(window, cx);
            }));
        card(theme).child(row("Start / stop recording", pill, theme))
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

    fn toggle_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        self.focus.focus(window, cx);
        self.controller.update(cx, |c, cx| {
            if c.is_capturing() {
                c.cancel_capture(cx);
            } else {
                c.begin_capture(panel, cx);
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

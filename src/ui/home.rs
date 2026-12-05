//! The main page: record button, level meter, what gets recorded, last file.

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, FontWeight, SharedString, div, prelude::*, px,
    relative,
};

use super::Panel;
use super::widgets::{button, card, divider, icon, row};
use crate::app::{Controller, format_elapsed};
use crate::assets::icons;
use crate::capture::Source;
use crate::theme::Theme;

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
                div().size(px(18.)).rounded(px(4.)).bg(accent)
            } else {
                div().size(px(20.)).rounded_full().bg(theme.on_accent)
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.controller.update(cx, |c, cx| c.toggle(cx));
            }));

        let time: SharedString = if recording {
            format_elapsed(c.elapsed()).into()
        } else {
            "Ready".into()
        };
        let status: SharedString = if saving {
            "Saving…".into()
        } else if recording {
            format!("Recording {}", c.settings.source.label().to_lowercase()).into()
        } else {
            match c.hotkey_label() {
                Some(label) => format!("Press {label} or click to record").into(),
                None => "Click to record".into(),
            }
        };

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
                            .text_color(theme.muted)
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(status),
                    )
                    .child(meter(c.level, recording, theme)),
            )
    }

    fn capture_card(&self, c: &Controller, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let recording = c.is_recording();
        let selected_bg = theme.raised_hover;
        let text = theme.text;
        let muted = theme.muted;

        let source = div()
            .flex()
            .p(px(2.))
            .gap(px(2.))
            .rounded_md()
            .bg(theme.raised)
            .children([Source::System, Source::Microphone].map(|source| {
                let selected = c.settings.source == source;
                div()
                    .id(match source {
                        Source::System => "source-system",
                        Source::Microphone => "source-mic",
                    })
                    .px_2()
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_xs()
                    .when(selected, |this| this.bg(selected_bg))
                    .when(!selected, |this| this.text_color(muted))
                    .when(recording, |this| this.opacity(0.5))
                    .when(!recording && !selected, |this| {
                        this.cursor_pointer()
                            .hover(move |style| style.text_color(text))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.set_source(source, cx));
                            }))
                    })
                    .child(source.label())
            }));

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
            .child(row("Source", source, theme))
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

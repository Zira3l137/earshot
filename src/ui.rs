//! The window: record button, level meter, settings, last file.

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent,
    PathPromptOptions, Rgba, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
    relative, rgb,
};

use crate::app::{Controller, format_elapsed};
use crate::capture::Source;
use crate::hotkey::Combo;

const BG: u32 = 0x16171b;
const SURFACE: u32 = 0x1f2026;
const RAISED: u32 = 0x2a2c34;
const RAISED_HOVER: u32 = 0x353842;
const BORDER: u32 = 0x2c2e36;
const TEXT: u32 = 0xe6e6ea;
const MUTED: u32 = 0x8b8d98;
const RED: u32 = 0xef4444;
const GREEN: u32 = 0x22c55e;

pub struct Panel {
    controller: Entity<Controller>,
    focus: FocusHandle,
    _observe: Subscription,
}

impl Panel {
    pub fn new(
        controller: Entity<Controller>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let _observe = cx.observe(&controller, |_, _, cx| cx.notify());
        Self {
            controller,
            focus,
            _observe,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let bare = !(modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform);
        let capturing = self.controller.read(cx).is_capturing();

        if !capturing {
            if bare && keystroke.key == "space" && !event.is_held {
                cx.stop_propagation();
                self.controller.update(cx, |c, cx| c.toggle(cx));
            }
            return;
        }

        cx.stop_propagation();
        if bare && keystroke.key == "escape" {
            self.controller.update(cx, |c, cx| c.cancel_capture(cx));
            return;
        }
        let combo = Combo {
            control: modifiers.control,
            alt: modifiers.alt,
            shift: modifiers.shift,
            win: modifiers.platform,
            key: &keystroke.key,
        };
        match combo.to_hotkey() {
            Ok(hotkey) => self.controller.update(cx, |c, cx| c.set_hotkey(hotkey, cx)),
            Err(rejected) => self
                .controller
                .update(cx, |c, cx| c.show_error(rejected.message(), cx)),
        }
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

    fn header(&self, c: &Controller, cx: &Context<Self>) -> impl IntoElement {
        let recording = c.is_recording();
        let saving = c.is_saving();

        let button = div()
            .id("record")
            .flex_none()
            .size(px(56.))
            .rounded_full()
            .border_2()
            .border_color(rgb(if recording { RED } else { RAISED_HOVER }))
            .bg(rgb(SURFACE))
            .hover(|style| style.bg(rgb(RAISED)))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .child(if recording {
                div().size(px(18.)).rounded(px(4.)).bg(rgb(RED))
            } else {
                div().size(px(24.)).rounded_full().bg(rgb(RED))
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

        div().flex().items_center().gap_4().child(button).child(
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
                        .text_color(rgb(MUTED))
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(status),
                )
                .child(meter(c.level, recording)),
        )
    }

    fn settings(&self, c: &Controller, cx: &Context<Self>) -> impl IntoElement {
        let recording = c.is_recording();
        let capturing = c.is_capturing();

        let source = div()
            .flex()
            .p(px(2.))
            .gap(px(2.))
            .rounded_md()
            .bg(rgb(BG))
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
                    .when(selected, |this| this.bg(rgb(RAISED_HOVER)))
                    .when(!selected, |this| this.text_color(rgb(MUTED)))
                    .when(recording, |this| this.opacity(0.5))
                    .when(!recording && !selected, |this| {
                        this.cursor_pointer()
                            .hover(|style| style.text_color(rgb(TEXT)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.controller.update(cx, |c, cx| c.set_source(source, cx));
                            }))
                    })
                    .child(source.label())
            }));

        let hotkey_text: SharedString = if capturing {
            "Press keys… (Esc cancels)".into()
        } else {
            c.hotkey_label().unwrap_or_else(|| "Not set".into()).into()
        };
        let hotkey = button("hotkey", hotkey_text)
            .border_1()
            .border_color(rgb(if capturing { RED } else { RAISED }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_capture(window, cx);
            }));

        let folder = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .id("folder-path")
                    .max_w(px(170.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(TEXT)))
                    .text_color(rgb(MUTED))
                    .child(c.settings.folder.display().to_string())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| c.open_folder(cx));
                    })),
            )
            .child(
                button("folder-change", "Change")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_folder(cx))),
            );

        div()
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(rgb(BORDER))
            .child(row("Source", source))
            .child(divider())
            .child(row("Hotkey", hotkey))
            .child(divider())
            .child(row("Folder", folder))
            .child(divider())
            .child(row(
                "Close to tray",
                toggle("close-to-tray", c.settings.close_to_tray).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.controller.update(cx, |c, cx| {
                            let enabled = !c.settings.close_to_tray;
                            c.set_close_to_tray(enabled, cx);
                        });
                    },
                )),
            ))
    }

    fn last(&self, c: &Controller, cx: &Context<Self>) -> Option<impl IntoElement> {
        let path = c.last.clone()?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

        let open = path.clone();
        let reveal = path.clone();
        let copy = path.display().to_string();
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(SURFACE))
                .border_1()
                .border_color(rgb(BORDER))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name),
                )
                .child(button("last-play", "Play").on_click(
                    cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_with_system(&open)),
                ))
                .child(
                    button("last-show", "Show").on_click(
                        cx.listener(move |_, _: &ClickEvent, _, cx| cx.reveal_path(&reveal)),
                    ),
                )
                .child(button("last-copy", "Copy path").on_click(cx.listener(
                    move |_, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    },
                ))),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.controller.read(cx);
        let error = c.error.clone();
        let footer = if c.hides_to_tray() {
            "Closing this window keeps Earshot running in the tray."
        } else {
            "Closing this window quits Earshot."
        };

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_sm()
            .child(self.header(c, cx))
            .child(self.settings(c, cx))
            .children(self.last(c, cx))
            .children(error.map(|error| div().text_xs().text_color(rgb(RED)).child(error)))
            .child(
                div()
                    .mt_auto()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(footer),
            )
    }
}

fn button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_2()
        .py(px(3.))
        .rounded_md()
        .bg(rgb(RAISED))
        .hover(|style| style.bg(rgb(RAISED_HOVER)))
        .cursor_pointer()
        .text_xs()
        .whitespace_nowrap()
        .child(label.into())
}

fn row(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .child(div().flex_none().text_color(rgb(MUTED)).child(label))
        .child(control)
}

fn toggle(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(rgb(if on { RED } else { RAISED_HOVER }))
        .flex()
        .when(on, |this| this.justify_end())
        .child(div().size(px(14.)).rounded_full().bg(rgb(TEXT)))
}

fn divider() -> Div {
    div().h(px(1.)).bg(rgb(BORDER))
}

/// Peak level on a -60..0 dB scale.
fn meter(level: f32, active: bool) -> Div {
    let db = 20.0 * level.max(1e-6).log10();
    let fill = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let color: Rgba = rgb(if db > -1.0 { RED } else { GREEN });
    div()
        .mt_1()
        .h(px(4.))
        .w_full()
        .rounded_full()
        .bg(rgb(RAISED))
        .when(active, |this| {
            this.child(div().h_full().w(relative(fill)).rounded_full().bg(color))
        })
}

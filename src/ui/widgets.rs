//! Small building blocks shared by the pages.

use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, ClickEvent, Context, Div, ElementId, Hsla, SharedString, Stateful, Window,
    anchored, deferred, div, prelude::*, px, svg,
};

use super::Panel;
use crate::assets::icons;
use crate::theme::Theme;

pub fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(path)
        .flex_none()
        .size(px(size))
        .text_color(color)
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.raised_hover;
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(4.))
        .rounded_md()
        .bg(theme.raised)
        .hover(move |style| style.bg(hover))
        .cursor_pointer()
        .text_xs()
        .whitespace_nowrap()
        .child(label.into())
}

pub fn icon_button(id: impl Into<ElementId>, path: &'static str, theme: &Theme) -> Stateful<Div> {
    let hover = theme.raised_hover;
    div()
        .id(id)
        .flex_none()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .hover(move |style| style.bg(hover))
        .cursor_pointer()
        .child(icon(path, 14., theme.text))
}

pub fn toggle(id: impl Into<ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(34.))
        .h(px(18.))
        .p(px(2.))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { theme.accent } else { theme.raised_hover })
        .flex()
        .when(on, |this| this.justify_end())
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(if on { theme.on_accent } else { theme.text }),
        )
}

pub fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded_lg()
        .bg(theme.surface)
        .border_1()
        .border_color(theme.border)
}

pub fn row(label: impl Into<SharedString>, control: impl IntoElement, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py_2()
        .min_h(px(40.))
        .child(
            div()
                .flex_none()
                .text_color(theme.muted)
                .child(label.into()),
        )
        .child(control)
}

pub fn divider(theme: &Theme) -> Div {
    div().h(px(1.)).flex_none().bg(theme.border)
}

pub fn section(title: &'static str, theme: &Theme) -> Div {
    div()
        .pt_2()
        .pb_1()
        .px_1()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(title)
}

/// One entry of a [`dropdown`] menu.
pub struct Item {
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub selected: bool,
}

impl Item {
    pub fn new(label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            label: label.into(),
            detail: None,
            selected,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// A button that opens a menu below itself. Only one menu is open at a time;
/// the panel tracks which by `id`.
#[allow(clippy::too_many_arguments)]
pub fn dropdown(
    id: &'static str,
    label: impl Into<SharedString>,
    items: Vec<Item>,
    enabled: bool,
    panel: &Panel,
    theme: &Theme,
    cx: &Context<Panel>,
    on_pick: impl Fn(&mut Panel, usize, &mut Window, &mut Context<Panel>) + 'static,
) -> AnyElement {
    let open = panel.open_menu() == Some(id);
    let hover = theme.raised_hover;

    let trigger = div()
        .id(id)
        .flex()
        .items_center()
        .gap_1()
        .max_w(px(210.))
        .pl_2()
        .pr_1()
        .py(px(4.))
        .rounded_md()
        .bg(if open {
            theme.raised_hover
        } else {
            theme.raised
        })
        .text_xs()
        .child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
        .child(icon(icons::CHEVRON_DOWN, 12., theme.muted))
        .when(enabled, |this| {
            this.cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_menu(id, cx);
                }))
        })
        .when(!enabled, |this| this.opacity(0.5));

    let on_pick = Rc::new(on_pick);
    let menu = open.then(|| {
        let entries = items.into_iter().enumerate().map(|(index, item)| {
            let on_pick = on_pick.clone();
            div()
                .id(index)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(5.))
                .rounded_md()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(div().w(px(12.)).flex_none().when(item.selected, |this| {
                    this.child(icon(icons::CHECK, 12., theme.accent))
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().whitespace_nowrap().text_ellipsis().child(item.label))
                        .children(item.detail.map(|detail| {
                            div()
                                .text_color(theme.muted)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(detail)
                        })),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.close_menu(cx);
                    on_pick(this, index, window, cx);
                }))
        });
        // Anchored at the trigger's bottom-right corner, growing left and down.
        let popup = deferred(
            anchored()
                .anchor(Anchor::TopRight)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-menu")))
                        .occlude()
                        .mt_1()
                        .min_w(px(180.))
                        .max_w(px(320.))
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_lg()
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .text_xs()
                        .text_color(theme.text)
                        .children(entries),
                ),
        )
        .with_priority(2);
        div().absolute().top_full().right_0().child(popup)
    });

    div()
        .relative()
        .child(trigger)
        .children(menu)
        .into_any_element()
}

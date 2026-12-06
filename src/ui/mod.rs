//! The window: a custom title bar over the home, editor or settings page.

mod editor;
mod home;
mod settings;
mod widgets;

use std::path::PathBuf;

use gpui::{
    Context, Entity, ExternalPaths, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    Subscription, Window, WindowControlArea, anchored, deferred, div, img, point, prelude::*, px,
    size,
};

use crate::app::Controller;
use crate::assets::{self, icons};
use crate::hotkey::Combo;
use crate::theme::{Backdrop, Theme};
use editor::Editor;
use widgets::icon;

/// Window size on the home and settings pages. The editor page is wider.
pub const HOME_SIZE: (f32, f32) = (400., 440.);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Editor,
    Settings,
}

pub struct Panel {
    controller: Entity<Controller>,
    focus: FocusHandle,
    page: Page,
    editor: Entity<Editor>,
    /// The dropdown whose menu is open.
    menu: Option<&'static str>,
    /// The backdrop last handed to the window, so it's only set on change.
    backdrop: Option<Backdrop>,
    _subscriptions: Vec<Subscription>,
}

impl Panel {
    pub fn new(
        controller: Entity<Controller>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        controller.update(cx, |c, cx| c.refresh_devices(cx));
        let editor = editor::new_editor(cx);
        let subscriptions = vec![
            cx.observe(&controller, |_, _, cx| cx.notify()),
            cx.observe(&editor, |_, _, cx| cx.notify()),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        ];
        Self {
            controller,
            focus,
            page: Page::Home,
            editor,
            menu: None,
            backdrop: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn open_menu(&self) -> Option<&'static str> {
        self.menu
    }

    pub fn toggle_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(id) {
            None
        } else {
            Some(id)
        };
        match self.menu {
            Some(home::DEVICE_MENU) => self.controller.update(cx, |c, cx| c.refresh_devices(cx)),
            Some(home::APP_MENU) => self.controller.update(cx, |c, cx| c.refresh_apps(cx)),
            _ => {}
        }
        cx.notify();
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    fn set_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let (width, height) = match page {
            Page::Editor => editor::WINDOW_SIZE,
            Page::Home | Page::Settings => HOME_SIZE,
        };
        if page != self.page {
            window.resize(size(px(width), px(height)));
        }
        self.page = page;
        self.menu = None;
        self.controller.update(cx, |c, cx| c.cancel_capture(cx));
        cx.notify();
    }

    /// Shows the editor page, opening `path` in it if given.
    pub(super) fn open_editor(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = path else {
            self.set_page(Page::Editor, window, cx);
            return;
        };
        self.confirm_discard(window, cx, move |this, window, cx| {
            this.editor.update(cx, |editor, cx| editor.open(path, cx));
            this.set_page(Page::Editor, window, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let bare = !(modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform);
        let capturing = self.controller.read(cx).capturing_action().is_some();

        if !capturing {
            if bare && keystroke.key == "escape" && self.menu.is_some() {
                cx.stop_propagation();
                self.close_menu(cx);
            } else if self.page == Page::Editor {
                self.on_editor_key(event, window, cx);
            } else if bare && keystroke.key == "space" && !event.is_held && self.page == Page::Home
            {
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

    fn on_editor_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let bare = !(modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform);
        let ctrl_only =
            modifiers.control && !(modifiers.alt || modifiers.shift || modifiers.platform);
        let handled = match keystroke.key.as_str() {
            "space" if bare && !event.is_held => {
                self.editor.update(cx, |e, cx| e.toggle_playback(cx));
                true
            }
            "delete" | "backspace" if bare => {
                self.editor.update(cx, |e, cx| e.delete_selection(cx));
                true
            }
            "z" if ctrl_only => {
                self.editor.update(cx, |e, cx| e.undo(cx));
                true
            }
            "escape" if bare => self.editor.update(cx, |e, cx| e.clear_selection(cx)),
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn titlebar(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let page = self.page;
        let hover = theme.raised_hover;
        let nav = |id: &'static str, path: &'static str, target: Page| {
            div()
                .id(id)
                .w(px(40.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(icon(path, 14., theme.text))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_page(target, window, cx);
                }))
        };
        let caption = |id: &'static str, path: &'static str, area: WindowControlArea| {
            div()
                .id(id)
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                .child(icon(path, 10., theme.text))
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(36.))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .window_control_area(WindowControlArea::Drag)
                    .child(img(assets::ICON).size(px(16.)))
                    .child(div().text_xs().text_color(theme.muted).child(match page {
                        Page::Home => "Earshot",
                        Page::Editor => "Earshot · Editor",
                        Page::Settings => "Earshot · Settings",
                    })),
            )
            .when(page == Page::Home, |this| {
                this.child(nav("editor", icons::SCISSORS, Page::Editor))
                    .child(nav("settings", icons::SETTINGS, Page::Settings))
            })
            .when(page != Page::Home, |this| {
                this.child(nav("back", icons::BACK, Page::Home))
            })
            .child(
                caption("minimize", icons::MINIMIZE, WindowControlArea::Min)
                    .hover(move |style| style.bg(hover)),
            )
            .child(
                caption("close", icons::CLOSE, WindowControlArea::Close)
                    .hover(|style| style.bg(gpui::rgb(0xc42b1c)).text_color(gpui::white())),
            )
    }

    /// Clicks anywhere outside an open menu close it.
    fn menu_backdrop(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement> {
        self.menu?;
        let size = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("menu-backdrop")
                        .occlude()
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_menu(cx)),
                        ),
                ),
            )
            .with_priority(1),
        )
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.controller.read(cx).settings.appearance;
        let theme = Theme::new(appearance, window.appearance());
        if self.backdrop != Some(appearance.backdrop) {
            self.backdrop = Some(appearance.backdrop);
            window.set_background_appearance(appearance.backdrop.window_background());
        }

        let page = match self.page {
            Page::Home => self.home(&theme, cx).into_any_element(),
            Page::Editor => self.editor_page(&theme, cx).into_any_element(),
            Page::Settings => self.settings(&theme, window, cx).into_any_element(),
        };
        let drop_highlight = theme.accent;

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.text)
            .text_sm()
            .border_1()
            .border_color(gpui::transparent_black())
            // Dropping an audio file anywhere opens it in the editor.
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(drop_highlight))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(path) = paths.paths().first() {
                    this.open_editor(Some(path.clone()), window, cx);
                }
            }))
            .child(self.titlebar(&theme, cx))
            .child(div().flex_1().min_h_0().flex().flex_col().child(page))
            .children(self.menu_backdrop(window, cx))
    }
}

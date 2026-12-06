//! The editor page: open a file, select on its waveform, cut, listen, save.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, ClickEvent, Context, DispatchPhase, Entity, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathPromptOptions, Pixels, SharedString, Task, Window, canvas,
    div, fill, point, prelude::*, px, size,
};

use super::Panel;
use super::widgets::{button, icon};
use crate::assets::icons;
use crate::capture::encode::Output;
use crate::edit::{self, Clip, Edit, Player, format_time};
use crate::theme::Theme;

const TICK: Duration = Duration::from_millis(33);
const WAVEFORM_MIN_HEIGHT: f32 = 120.;

/// Everything about the file being edited. Lives as long as the editor page
/// has a file, even while the window shows another page.
pub struct Editor {
    load: Load,
    ticker: Option<Task<()>>,
}

enum Load {
    Empty,
    Loading(PathBuf),
    Failed(PathBuf, SharedString),
    Ready(Box<Doc>),
}

struct Doc {
    clip: Arc<Clip>,
    edit: Edit,
    /// Bumped on every edit so the waveform cache knows to rebuild.
    version: u64,
    /// Timeline frames, start <= end.
    selection: Option<Range<u64>>,
    /// Where a drag started, while the mouse button is down.
    anchor: Option<u64>,
    /// Where playback starts when nothing is selected.
    cursor: u64,
    player: Option<Player>,
    saving: bool,
    status: Option<SharedString>,
    error: Option<SharedString>,
    waveform: Rc<RefCell<WaveformCache>>,
}

#[derive(Default)]
struct WaveformCache {
    width: usize,
    version: u64,
    columns: Vec<(f32, f32)>,
}

impl Editor {
    pub fn new() -> Self {
        Self {
            load: Load::Empty,
            ticker: None,
        }
    }

    pub fn has_unsaved_edits(&self) -> bool {
        matches!(&self.load, Load::Ready(doc) if doc.edit.is_edited())
    }

    pub fn file_name(&self) -> Option<String> {
        match &self.load {
            Load::Empty => None,
            Load::Loading(path) | Load::Failed(path, _) => Some(edit::file_name(path)),
            Load::Ready(doc) => Some(doc.clip.name()),
        }
    }

    /// Decodes `path` in the background, replacing whatever was open.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.load(path, None, cx);
    }

    fn load(&mut self, path: PathBuf, status: Option<SharedString>, cx: &mut Context<Self>) {
        self.ticker = None;
        self.load = Load::Loading(path.clone());
        cx.notify();
        let decoding = cx
            .background_executor()
            .spawn(async move { (edit::decode(&path), path) });
        cx.spawn(async move |this, cx| {
            let (clip, path) = decoding.await;
            this.update(cx, |this, cx| {
                // Another file was opened meanwhile.
                if !matches!(&this.load, Load::Loading(loading) if *loading == path) {
                    return;
                }
                this.load = match clip {
                    Ok(clip) => {
                        let edit = Edit::new(clip.frames());
                        Load::Ready(Box::new(Doc {
                            clip: Arc::new(clip),
                            edit,
                            version: 0,
                            selection: None,
                            anchor: None,
                            cursor: 0,
                            player: None,
                            saving: false,
                            status,
                            error: None,
                            waveform: Rc::default(),
                        }))
                    }
                    Err(err) => Load::Failed(path, format!("{err:#}").into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn doc(&mut self) -> Option<&mut Doc> {
        match &mut self.load {
            Load::Ready(doc) if !doc.saving => Some(doc),
            _ => None,
        }
    }

    // Selection

    fn press(&mut self, frame: u64, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc() {
            doc.anchor = Some(frame);
            doc.selection = None;
            doc.cursor = frame;
            cx.notify();
        }
    }

    fn drag(&mut self, frame: u64, cx: &mut Context<Self>) {
        if let Some(doc) = self.doc()
            && let Some(anchor) = doc.anchor
        {
            doc.selection = (frame != anchor).then(|| anchor.min(frame)..anchor.max(frame));
            cx.notify();
        }
    }

    fn release(&mut self) {
        if let Some(doc) = self.doc() {
            doc.anchor = None;
        }
    }

    fn is_dragging(&self) -> bool {
        matches!(&self.load, Load::Ready(doc) if doc.anchor.is_some())
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        match self.doc() {
            Some(doc) if doc.selection.is_some() => {
                doc.selection = None;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    // Editing

    pub fn delete_selection(&mut self, cx: &mut Context<Self>) {
        self.apply(cx, |edit, range| edit.delete(range));
    }

    pub fn trim_to_selection(&mut self, cx: &mut Context<Self>) {
        self.apply(cx, |edit, range| edit.trim(range));
    }

    fn apply(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Edit, Range<u64>)) {
        let Some(doc) = self.doc() else { return };
        let Some(range) = doc.selection.take() else {
            return;
        };
        doc.player = None;
        change(&mut doc.edit, range.clone());
        doc.cursor = range.start.min(doc.edit.len());
        doc.version += 1;
        doc.status = None;
        cx.notify();
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.history(cx, Edit::undo);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.history(cx, Edit::reset);
    }

    fn history(&mut self, cx: &mut Context<Self>, change: fn(&mut Edit)) {
        let Some(doc) = self.doc() else { return };
        doc.player = None;
        change(&mut doc.edit);
        doc.selection = None;
        doc.cursor = doc.cursor.min(doc.edit.len());
        doc.version += 1;
        cx.notify();
    }

    // Playback

    pub fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc() else { return };
        if doc.player.take().is_some() {
            cx.notify();
            return;
        }
        let range = match &doc.selection {
            Some(selection) => selection.clone(),
            None if doc.cursor < doc.edit.len() => doc.cursor..doc.edit.len(),
            None => 0..doc.edit.len(),
        };
        match Player::start(doc.clip.clone(), doc.edit.snapshot(), range) {
            Ok(player) => {
                doc.player = Some(player);
                doc.error = None;
            }
            Err(err) => doc.error = Some(format!("{err:#}").into()),
        }
        cx.notify();
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let playing = this.update(cx, |this, cx| this.tick(cx));
                if !matches!(playing, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Moves the playhead; returns whether playback is still going.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(doc) = self.doc() else { return false };
        cx.notify();
        match &doc.player {
            Some(player) if player.is_finished() => {
                if let Err(err) = doc.player.take().expect("checked above").finish() {
                    doc.error = Some(format!("{err:#}").into());
                }
                false
            }
            Some(_) => true,
            None => false,
        }
    }

    // Saving

    /// Saves over the file, or next to it with `copy`, then reopens the result.
    pub fn save(&mut self, copy: bool, output: Output, cx: &mut Context<Self>) {
        let Some(doc) = self.doc() else { return };
        if !doc.edit.is_edited() {
            return;
        }
        doc.player = None;
        doc.saving = true;
        doc.error = None;
        let clip = doc.clip.clone();
        let edit = doc.edit.snapshot();
        let path = if copy {
            edit::save_copy_path(&clip.path)
        } else {
            clip.path.clone()
        };
        cx.notify();
        let saving = cx.background_executor().spawn({
            let path = path.clone();
            async move { edit::save(&clip, &edit, &path, output) }
        });
        cx.spawn(async move |this, cx| {
            let saved = saving.await;
            this.update(cx, |this, cx| match saved {
                Ok(()) => {
                    log::info!("saved {}", path.display());
                    let status = format!("Saved {}", edit::file_name(&path)).into();
                    this.load(path, Some(status), cx);
                }
                Err(err) => {
                    if let Load::Ready(doc) = &mut this.load {
                        doc.saving = false;
                        doc.error = Some(format!("{err:#}").into());
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Panel {
    pub(super) fn editor_page(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let editor = self.editor.read(cx);
        let content = match &editor.load {
            Load::Empty => {
                self.editor_message("Drop an audio file here, or open one.", None, theme, cx)
            }
            Load::Loading(path) => self.editor_message(
                format!("Opening {}…", edit::file_name(path)),
                None,
                theme,
                cx,
            ),
            Load::Failed(path, error) => self.editor_message(
                format!("Can't open {}", edit::file_name(path)),
                Some(error.clone()),
                theme,
                cx,
            ),
            Load::Ready(doc) => self.editor_doc(doc, theme, cx).into_any_element(),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .pt_2()
            .pb_4()
            .child(content)
    }

    fn editor_message(
        &self,
        message: impl Into<SharedString>,
        detail: Option<SharedString>,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_dashed()
            .border_color(theme.border)
            .child(icon(icons::SCISSORS, 28., theme.muted))
            .child(div().text_color(theme.muted).child(message.into()))
            .children(detail.map(|detail| div().text_xs().text_color(theme.danger).child(detail)))
            .child(
                button("editor-open", "Open a file…", theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.pick_file_to_edit(window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    fn editor_doc(&self, doc: &Doc, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let rate = doc.clip.rate;
        let len = doc.edit.len();
        let playing = doc.player.is_some();
        let has_selection = doc.selection.is_some();
        let busy = doc.saving;

        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(doc.clip.name()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(format_time(len, rate)),
            )
            .child(button("editor-open", "Open…", theme).on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.pick_file_to_edit(window, cx)),
            ));

        let position: SharedString = match (&doc.selection, &doc.player) {
            (_, Some(player)) => format!("Playing {}", format_time(player.position(), rate)).into(),
            (Some(range), None) => format!(
                "{} – {}  ({})",
                format_time(range.start, rate),
                format_time(range.end, rate),
                format_time(range.end - range.start, rate)
            )
            .into(),
            (None, None) => format!("Cursor {}", format_time(doc.cursor, rate)).into(),
        };

        let action = |id: &'static str, label: &'static str, enabled: bool| {
            button(id, label, theme)
                .when(!enabled || busy, |this| this.opacity(0.4).cursor_default())
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                button("editor-play", if playing { "Stop" } else { "Play" }, theme)
                    .child(icon(
                        if playing { icons::STOP } else { icons::PLAY },
                        11.,
                        theme.text,
                    ))
                    .on_click(cx.listener(on_editor(Editor::toggle_playback))),
            )
            .child(
                action("editor-trim", "Keep selection", has_selection)
                    .on_click(cx.listener(on_editor(Editor::trim_to_selection))),
            )
            .child(
                action("editor-delete", "Delete selection", has_selection)
                    .on_click(cx.listener(on_editor(Editor::delete_selection))),
            )
            .child(
                action("editor-undo", "Undo", doc.edit.can_undo())
                    .on_click(cx.listener(on_editor(Editor::undo))),
            )
            .child(
                action("editor-reset", "Reset", doc.edit.is_edited())
                    .on_click(cx.listener(on_editor(Editor::reset))),
            )
            .child(div().flex_1())
            .child(
                action("editor-save-copy", "Save copy", doc.edit.is_edited())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_edit(true, cx))),
            )
            .child(
                action("editor-save", "Save", doc.edit.is_edited())
                    .bg(theme.accent)
                    .text_color(theme.on_accent)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_edit(false, cx))),
            );

        let status = if busy {
            Some(("Saving…".into(), theme.muted))
        } else if let Some(error) = &doc.error {
            Some((error.clone(), theme.danger))
        } else {
            doc.status.clone().map(|status| (status, theme.muted))
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(self.waveform(doc, theme))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(theme.muted)
                    .child(position)
                    .child("Drag to select · Space plays · Del cuts · Ctrl+Z undoes"),
            )
            .child(toolbar)
            .children(status.map(|(text, color)| div().text_xs().text_color(color).child(text)))
    }

    fn waveform(&self, doc: &Doc, theme: &Theme) -> impl IntoElement {
        let editor = self.editor.clone();
        let clip = doc.clip.clone();
        let edit = doc.edit.snapshot();
        let version = doc.version;
        let cache = doc.waveform.clone();
        let len = doc.edit.len().max(1);
        let selection = doc.selection.clone();
        let cursor = doc.cursor;
        let playhead = doc.player.as_ref().map(Player::position);
        let theme = *theme;

        let frame_at = move |bounds: Bounds<Pixels>, x: Pixels| -> u64 {
            let fraction = ((x - bounds.left()) / bounds.size.width).clamp(0., 1.);
            (fraction as f64 * len as f64).round() as u64
        };
        let x_of = move |bounds: Bounds<Pixels>, frame: u64| -> Pixels {
            bounds.left() + bounds.size.width * (frame as f32 / len as f32)
        };

        canvas(
            move |bounds, _, _| {
                let width = f32::from(bounds.size.width).max(1.) as usize;
                let mut cache = cache.borrow_mut();
                if cache.width != width || cache.version != version || cache.columns.is_empty() {
                    *cache = WaveformCache {
                        width,
                        version,
                        columns: edit.columns(&clip, width),
                    };
                }
                cache.columns.clone()
            },
            move |bounds, columns, window, _| {
                window.paint_quad(fill(bounds, theme.surface).corner_radii(px(8.)));
                if let Some(range) = &selection {
                    let left = x_of(bounds, range.start);
                    let right = x_of(bounds, range.end);
                    let mut accent = theme.accent;
                    accent.a = 0.22;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(left, bounds.top()),
                            size(right - left, bounds.size.height),
                        ),
                        accent,
                    ));
                }

                // Scale quiet recordings up so their shape is visible.
                let loudest = columns
                    .iter()
                    .fold(0.0f32, |peak, (low, high)| peak.max(-low).max(*high));
                let gain = 1.0 / loudest.max(0.05);
                let middle = bounds.center().y;
                let half = bounds.size.height / 2. * 0.9;
                for (index, (low, high)) in columns.iter().enumerate() {
                    let x = bounds.left() + px(index as f32);
                    let frame = (index as u64 * len) / columns.len().max(1) as u64;
                    let selected = selection.as_ref().is_some_and(|r| r.contains(&frame));
                    let top = middle - half * (high * gain).clamp(0., 1.);
                    let bottom = middle - half * (low * gain).clamp(-1., 0.);
                    window.paint_quad(fill(
                        Bounds::new(point(x, top), size(px(1.), (bottom - top).max(px(1.)))),
                        if selected { theme.accent } else { theme.muted },
                    ));
                }

                let marker = |frame: u64, color| {
                    fill(
                        Bounds::new(
                            point(x_of(bounds, frame) - px(0.5), bounds.top()),
                            size(px(1.5), bounds.size.height),
                        ),
                        color,
                    )
                };
                window.paint_quad(marker(cursor, theme.accent));
                if let Some(frame) = playhead {
                    window.paint_quad(marker(frame, theme.text));
                }

                // Mouse handling lives here because it needs the painted bounds.
                window.on_mouse_event({
                    let editor = editor.clone();
                    move |event: &MouseDownEvent, phase, _, cx: &mut App| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && bounds.contains(&event.position)
                        {
                            let frame = frame_at(bounds, event.position.x);
                            editor.update(cx, |editor, cx| editor.press(frame, cx));
                        }
                    }
                });
                window.on_mouse_event({
                    let editor = editor.clone();
                    move |event: &MouseMoveEvent, phase, _, cx: &mut App| {
                        if phase == DispatchPhase::Bubble && editor.read(cx).is_dragging() {
                            let frame = frame_at(bounds, event.position.x);
                            editor.update(cx, |editor, cx| editor.drag(frame, cx));
                        }
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx: &mut App| {
                    if phase == DispatchPhase::Bubble && editor.read(cx).is_dragging() {
                        editor.update(cx, |editor, _| editor.release());
                    }
                });
            },
        )
        .w_full()
        .flex_1()
        .min_h(px(WAVEFORM_MIN_HEIGHT))
    }

    fn save_edit(&mut self, copy: bool, cx: &mut Context<Self>) {
        let output = self.controller.read(cx).settings.output;
        self.editor
            .update(cx, |editor, cx| editor.save(copy, output, cx));
    }

    fn pick_file_to_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Edit".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = picked.await
                && let Some(path) = paths.pop()
            {
                this.update_in(cx, |this, window, cx| {
                    this.open_editor(Some(path), window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Asks before throwing away unsaved edits, then runs `then`.
    pub(super) fn confirm_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let editor = self.editor.read(cx);
        if !editor.has_unsaved_edits() {
            then(self, window, cx);
            return;
        }
        let name = editor.file_name().unwrap_or_default();
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &format!("Discard your edits to {name}?"),
            Some("They haven't been saved."),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| then(this, window, cx))
                    .ok();
            }
        })
        .detach();
    }
}

/// A click handler that runs an editor action.
fn on_editor(
    action: fn(&mut Editor, &mut Context<Editor>),
) -> impl Fn(&mut Panel, &ClickEvent, &mut Window, &mut Context<Panel>) {
    move |this, _, _, cx| this.editor.update(cx, action)
}

/// Keeps the editor wide enough for a useful waveform.
pub(super) const WINDOW_SIZE: (f32, f32) = (720., 480.);

pub(super) fn new_editor(cx: &mut App) -> Entity<Editor> {
    cx.new(|_| Editor::new())
}

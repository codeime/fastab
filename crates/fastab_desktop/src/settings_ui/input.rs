//! Bounded single-line settings input. Password text is never shaped, copied,
//! cut, or returned through the platform's text-query interface.
use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle, Focusable, KeyDownEvent,
    Keystroke, MouseButton, Pixels, Point, ShapedLine, SharedString, TextRun, UTF16Selection, Window, canvas, div,
    fill, point, px, rgb, size,
};

use crate::webview::menu::{Copy, Cut, Paste, SelectAll};

use super::theme::Chrome;

pub(super) struct Input {
    id: SharedString,
    value: String,
    placeholder: Option<SharedString>,
    password: bool,
    limit: usize,
    focus: FocusHandle,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    origin: Point<Pixels>,
    scroll: Pixels,
    dragging: bool,
    edit_revision: u64,
    pub(super) enabled: bool,
    pub(super) rejected: bool,
    blur_subscription: Option<gpui::Subscription>,
}

pub(super) struct Commit;
impl gpui::EventEmitter<Commit> for Input {}

impl Input {
    pub(super) fn new(
        id: impl Into<SharedString>,
        value: String,
        password: bool,
        limit: usize,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        Self {
            id: id.into(),
            value: Self::bounded(value, limit),
            placeholder: None,
            password,
            limit,
            focus: cx.focus_handle().tab_stop(true),
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            origin: point(px(0.), px(0.)),
            scroll: px(0.),
            dragging: false,
            edit_revision: 0,
            enabled: true,
            rejected: false,
            blur_subscription: None,
        }
    }

    pub(super) fn value(&self) -> &str {
        &self.value
    }

    pub(super) fn set_placeholder(&mut self, placeholder: Option<SharedString>, cx: &mut Context<'_, Self>) {
        self.placeholder = placeholder;
        cx.notify();
    }

    pub(super) fn edit_revision(&self) -> u64 {
        self.edit_revision
    }

    pub(super) fn set(&mut self, value: String, cx: &mut Context<'_, Self>) {
        self.value = Self::bounded(value, self.limit);
        self.cursor = self.value.len();
        self.anchor = self.cursor;
        self.marked = None;
        self.layout = None;
        self.scroll = px(0.);
        self.rejected = false;
        cx.notify();
    }

    pub(super) fn take(&mut self, cx: &mut Context<'_, Self>) -> String {
        let value = std::mem::take(&mut self.value);
        self.set(String::new(), cx);
        value
    }

    fn bounded(mut value: String, limit: usize) -> String {
        value.retain(|ch| !ch.is_control());
        let mut end = value.len().min(limit);
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
        value
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn utf8(text: &str, utf16: usize) -> usize {
        let mut offset = 0;
        for (byte, ch) in text.char_indices() {
            if offset >= utf16 {
                return byte;
            }
            offset += ch.len_utf16();
        }
        text.len()
    }

    fn utf16(&self, byte: usize) -> usize {
        self.value[..byte].encode_utf16().count()
    }

    fn exposed_text(value: &str, password: bool, range: Range<usize>) -> String {
        let slice = &value[range];
        if password {
            "*".repeat(slice.encode_utf16().count())
        } else {
            slice.to_owned()
        }
    }

    fn range(&self, range: Range<usize>) -> Range<usize> {
        let start = Self::utf8(&self.value, range.start);
        start..Self::utf8(&self.value, range.end).max(start)
    }

    fn display_index(&self, byte: usize) -> usize {
        if self.password {
            self.value[..byte].chars().count()
        } else {
            byte
        }
    }

    fn actual_index(&self, display: usize) -> usize {
        if self.password {
            self.value
                .char_indices()
                .nth(display)
                .map_or(self.value.len(), |(byte, _)| byte)
        } else {
            let mut byte = display.min(self.value.len());
            while !self.value.is_char_boundary(byte) {
                byte -= 1;
            }
            byte
        }
    }

    fn mouse_index(&self, position: Point<Pixels>) -> usize {
        self.layout.as_ref().map_or(0, |line| {
            self.actual_index(line.closest_index_for_x(position.x - self.origin.x))
        })
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<'_, Self>) -> bool {
        if !self.enabled {
            return false;
        }
        let Some(changed) = Self::replace_value(&mut self.value, range.clone(), text, self.password, self.limit) else {
            self.rejected = true;
            cx.notify();
            return false;
        };
        self.rejected = false;
        if changed {
            self.edit_revision = self.edit_revision.wrapping_add(1);
        }
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        self.marked = None;
        cx.notify();
        true
    }

    /// None rejects the edit; Some reports whether the contents changed.
    fn replace_value(
        value: &mut String,
        range: Range<usize>,
        text: &str,
        password: bool,
        limit: usize,
    ) -> Option<bool> {
        if text.chars().any(char::is_control)
            || (password && !text.bytes().all(|byte| byte.is_ascii_graphic()))
            || value.len() - range.len() + text.len() > limit
        {
            return None;
        }
        let changed = &value[range.clone()] != text;
        value.replace_range(range, text);
        Some(changed)
    }

    fn select_all(&mut self, cx: &mut Context<'_, Self>) {
        if !self.enabled {
            return;
        }
        self.anchor = 0;
        self.cursor = self.value.len();
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<'_, Self>) {
        if !self.enabled || self.password {
            return;
        }
        let selection = self.selection();
        if !selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.value[selection].to_owned()));
        }
    }

    fn cut(&mut self, cx: &mut Context<'_, Self>) {
        if !self.enabled || self.password {
            return;
        }
        let selection = self.selection();
        if !selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.value[selection.clone()].to_owned()));
            self.replace(selection, "", cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<'_, Self>) {
        if !self.enabled {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            && let Some(text) = Self::paste_text(&text, self.password)
        {
            self.replace(self.selection(), text, cx);
        }
    }

    fn select_all_action(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.select_all(cx);
    }

    fn copy_action(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.copy(cx);
    }

    fn cut_action(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.cut(cx);
    }

    fn paste_action(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<'_, Self>) {
        self.paste(cx);
    }

    fn key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.enabled {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let mut handled = true;
        if modifiers.platform {
            match key {
                "a" => self.select_all(cx),
                "c" => self.copy(cx),
                "x" => self.cut(cx),
                "v" => self.paste(cx),
                "left" => {
                    self.cursor = 0;
                    if !modifiers.shift {
                        self.anchor = 0;
                    }
                },
                "right" => {
                    self.cursor = self.value.len();
                    if !modifiers.shift {
                        self.anchor = self.cursor;
                    }
                },
                _ => handled = false,
            }
        } else if !modifiers.control && !modifiers.alt {
            match key {
                "backspace" | "delete" => {
                    let mut range = self.selection();
                    if range.is_empty() {
                        if key == "backspace" {
                            range.start = self.value[..self.cursor]
                                .char_indices()
                                .next_back()
                                .map_or(0, |(byte, _)| byte);
                        } else {
                            range.end = self.value[self.cursor..]
                                .chars()
                                .next()
                                .map_or(self.cursor, |ch| self.cursor + ch.len_utf8());
                        }
                    }
                    self.replace(range, "", cx);
                },
                "left" | "right" | "home" | "end" => {
                    self.cursor = match key {
                        "home" => 0,
                        "end" => self.value.len(),
                        "left" if !modifiers.shift && !self.selection().is_empty() => self.selection().start,
                        "right" if !modifiers.shift && !self.selection().is_empty() => self.selection().end,
                        "left" => self.value[..self.cursor]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(byte, _)| byte),
                        _ => self.value[self.cursor..]
                            .chars()
                            .next()
                            .map_or(self.cursor, |ch| self.cursor + ch.len_utf8()),
                    };
                    if !modifiers.shift {
                        self.anchor = self.cursor;
                    }
                    self.marked = None;
                },
                "enter" => {
                    if self.marked.is_none() {
                        cx.emit(Commit);
                    }
                },
                _ => handled = false,
            }
        } else {
            handled = false;
        }
        if self.password && !handled {
            // API keys are visible ASCII, not natural-language text. Consume
            // printable keystrokes here instead of sending our masked document
            // through NSTextInputContext / an IME's composition round trip.
            if let Some(text) = Self::password_key_text(&event.keystroke) {
                self.replace(self.selection(), text, cx);
                handled = true;
            }
        }
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn paste_text(text: &str, password: bool) -> Option<&str> {
        let text = if password { text.trim() } else { text };
        // An empty paste is not a deletion. In particular, trimming a copied
        // blank line must not erase the selected key or count as a user edit.
        (!text.is_empty()).then_some(text)
    }

    fn password_key_text(keystroke: &Keystroke) -> Option<&str> {
        if keystroke.modifiers.platform || keystroke.modifiers.control {
            return None;
        }
        // GPUI also assigns key_char to Tab/Enter. Leave focus navigation and
        // other control keys to their handlers instead of swallowing them.
        keystroke
            .key_char
            .as_deref()
            .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic()))
    }
}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<String> {
        // Never expose the secret if this callback is queried. Password fields
        // handle ASCII key events directly and do not register a text handler.
        let range = self.range(range);
        *adjusted = Some(self.utf16(range.start)..self.utf16(range.end));
        Some(Self::exposed_text(&self.value, self.password, range))
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<'_, Self>) -> Option<UTF16Selection> {
        if !self.enabled {
            return None;
        }
        let range = self.selection();
        Some(UTF16Selection {
            range: self.utf16(range.start)..self.utf16(range.end),
            reversed: self.cursor < self.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<'_, Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.utf16(range.start)..self.utf16(range.end))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) {
        if self.marked.take().is_some() {
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range
            .map(|range| self.range(range))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.replace(range, text, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let range = range
            .map(|range| self.range(range))
            .or(self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let start = range.start;
        if self.replace(range, text, cx) {
            self.marked = (!text.is_empty()).then_some(start..start + text.len());
            if let Some(selected) = selected {
                self.anchor = start + Self::utf8(text, selected.start);
                self.cursor = start + Self::utf8(text, selected.end);
            }
        }
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.layout.as_ref()?;
        let range = self.range(range);
        Some(Bounds::from_corners(
            point(
                self.origin.x + line.x_for_index(self.display_index(range.start)),
                bounds.top(),
            ),
            point(
                self.origin.x + line.x_for_index(self.display_index(range.end)),
                bounds.bottom(),
            ),
        ))
    }
    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<'_, Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(self.utf16(self.mouse_index(position)))
    }
}

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.focus = self.focus.clone().tab_stop(self.enabled);
        if self.blur_subscription.is_none() {
            let focus = self.focus.clone();
            self.blur_subscription = Some(cx.on_blur(&focus, window, |_, _, cx| {
                cx.emit(Commit);
            }));
        }
        let chrome = Chrome::current();
        let entity = cx.entity();
        div()
            .id(self.id.clone())
            .w_full()
            .min_w(px(0.))
            .h(px(34.))
            .px(px(8.))
            .py(px(6.))
            .border_1()
            .border_color(rgb(chrome.separator))
            .rounded_md()
            .bg(rgb(chrome.bg))
            .text_size(px(13.))
            .text_color(rgb(chrome.text))
            .overflow_hidden()
            .track_focus(&self.focus)
            .key_context("SettingsInput")
            .cursor(gpui::CursorStyle::IBeam)
            .focus(|style| style.border_color(rgb(chrome.accent)))
            .when(!self.enabled, |style| style.opacity(0.55))
            .when(self.enabled, |input| {
                input
                    .on_action(cx.listener(Self::select_all_action))
                    .on_action(cx.listener(Self::paste_action))
            })
            .when(
                self.enabled && !self.password && !self.selection().is_empty(),
                |input| {
                    input
                        .on_action(cx.listener(Self::copy_action))
                        .on_action(cx.listener(Self::cut_action))
                },
            )
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if !this.enabled {
                        return;
                    }
                    this.focus.focus(window, cx);
                    this.cursor = this.mouse_index(event.position);
                    if !event.modifiers.shift {
                        this.anchor = this.cursor;
                    }
                    this.dragging = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if this.dragging {
                    this.cursor = this.mouse_index(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        entity.update(cx, |input, cx| {
                            let style = window.text_style();
                            let showing_placeholder = input.value.is_empty() && input.placeholder.is_some();
                            let display: SharedString = if showing_placeholder {
                                input.placeholder.clone().unwrap_or_default()
                            } else if input.password {
                                "*".repeat(input.value.chars().count()).into()
                            } else {
                                input.value.clone().into()
                            };
                            let run = TextRun {
                                len: display.len(),
                                font: style.font(),
                                color: if showing_placeholder {
                                    rgb(chrome.muted).into()
                                } else {
                                    style.color
                                },
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            let line = window.text_system().shape_line(
                                display,
                                style.font_size.to_pixels(window.rem_size()),
                                &[run],
                                None,
                            );
                            let cursor = line.x_for_index(input.display_index(input.cursor));
                            let width = bounds.size.width;
                            input.scroll = input.scroll.min(cursor).max((cursor - width + px(2.)).max(px(0.)));
                            let origin = point(bounds.left() - input.scroll, bounds.top());
                            let selection = input.selection();
                            if input.focus.is_focused(window) {
                                if !selection.is_empty() {
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            point(
                                                origin.x + line.x_for_index(input.display_index(selection.start)),
                                                bounds.top(),
                                            ),
                                            point(
                                                origin.x + line.x_for_index(input.display_index(selection.end)),
                                                bounds.bottom(),
                                            ),
                                        ),
                                        rgb(chrome.selection),
                                    ));
                                } else {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(origin.x + cursor, bounds.top()),
                                            size(px(1.), bounds.size.height),
                                        ),
                                        rgb(chrome.accent),
                                    ));
                                }
                            }
                            let _ = line.paint(origin, bounds.size.height, gpui::TextAlign::Left, None, window, cx);
                            if !input.password && input.enabled {
                                window.handle_input(&input.focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                            }
                            input.origin = origin;
                            input.layout = Some(line);
                        });
                    },
                )
                .w_full()
                .h_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Input;
    use crate::webview::menu::{Copy, Cut, Paste, SelectAll};
    use gpui::prelude::*;
    use gpui::{App, ClipboardItem, Context, Entity, Modifiers, TestAppContext, VisualTestContext, Window, div, px};
    use serde_json::json;

    struct InputFields {
        model: Entity<Input>,
        base: Entity<Input>,
        key: Entity<Input>,
    }

    impl Render for InputFields {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            fn field(selector: &'static str, input: Entity<Input>) -> impl IntoElement {
                div()
                    .debug_selector(move || selector.to_owned())
                    .w_full()
                    .h(px(34.))
                    .child(input)
            }

            div()
                .w(px(460.))
                .flex()
                .flex_col()
                .on_key_down(|event, window, cx| {
                    if event.keystroke.key == "tab" {
                        if event.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    }
                })
                .child(field("model", self.model.clone()))
                .child(field("base", self.base.clone()))
                .child(field("key", self.key.clone()))
        }
    }

    fn snapshot(cx: &mut VisualTestContext, input: &Entity<Input>) -> (String, u64, bool, bool) {
        cx.update(|window, app: &mut App| {
            let input = input.read(app);
            (
                input.value.clone(),
                input.edit_revision,
                input.focus.is_focused(window),
                input.dragging,
            )
        })
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let bounds = cx.debug_bounds(selector).expect("rendered input bounds");
        cx.simulate_click(bounds.center(), Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn rendered_fields_keep_accepting_mouse_keyboard_and_paste_events(cx: &mut TestAppContext) {
        // Input::render resolves Chrome from settings; keep the headless test
        // entirely on the in-memory settings backend.
        let _settings = fastab_settings::settings::install_override(fastab_settings::Settings::from_slice(&[(
            "dashboard.theme",
            json!("light"),
        )]));
        let (fields, window) = cx.add_window_view(|_, cx| InputFields {
            model: cx.new(|cx| Input::new("test-model", String::new(), false, 128, cx)),
            base: cx.new(|cx| Input::new("test-base", String::new(), false, 2048, cx)),
            key: cx.new(|cx| Input::new("test-key", String::new(), true, 4096, cx)),
        });
        let (model, base, key) = fields.read_with(window, |fields, _| {
            (fields.model.clone(), fields.base.clone(), fields.key.clone())
        });

        click(window, "model");
        assert_eq!(snapshot(window, &model), (String::new(), 0, true, false));
        window.simulate_input("jev-1");
        window.simulate_keystrokes("backspace");
        window.simulate_input("2");
        assert_eq!(snapshot(window, &model).0, "jev-2");

        window.simulate_keystrokes("tab");
        assert!(snapshot(window, &base).2);
        window.simulate_input("https://example.test");
        window.simulate_keystrokes("backspace");
        window.simulate_input("t");
        assert_eq!(snapshot(window, &base).0, "https://example.test");

        window.simulate_keystrokes("tab");
        assert!(snapshot(window, &key).2);
        window.simulate_input("sk-demo");
        window.simulate_keystrokes("backspace");
        window.simulate_input("2");
        let (before_paste, revision, _, _) = snapshot(window, &key);
        assert_eq!(before_paste, "sk-dem2");
        window.write_to_clipboard(ClipboardItem::new_string(" \r\n ".into()));
        window.simulate_keystrokes("cmd-a cmd-v");
        let (after_paste, after_revision, focused, _) = snapshot(window, &key);
        assert_eq!(after_paste, before_paste);
        assert_eq!(after_revision, revision);
        assert!(focused);

        click(window, "model");
        assert!(snapshot(window, &model).2);
        click(window, "key");
        let (value, _, focused, dragging) = snapshot(window, &key);
        assert_eq!(value, before_paste);
        assert!(focused);
        assert!(!dragging, "a single click must release the drag state");
        click(window, "base");
        assert!(snapshot(window, &base).2);

        window.update(|_, app| {
            base.update(app, |input, cx| {
                input.enabled = false;
                cx.notify();
            });
        });
        window.run_until_parked();
        click(window, "model");
        window.simulate_keystrokes("tab");
        assert!(snapshot(window, &key).2, "Tab skips a disabled base field");
        assert!(!snapshot(window, &base).2);

        window.update(|_, app| {
            base.update(app, |input, cx| {
                input.enabled = true;
                cx.notify();
            });
        });
        window.run_until_parked();
        click(window, "model");
        window.simulate_keystrokes("tab");
        assert!(snapshot(window, &base).2, "re-enabled base returns to the Tab order");
    }

    #[gpui::test]
    fn saved_key_placeholder_never_becomes_password_text(cx: &mut TestAppContext) {
        let _settings = fastab_settings::settings::install_override(fastab_settings::Settings::from_slice(&[(
            "dashboard.theme",
            json!("light"),
        )]));
        let (fields, window) = cx.add_window_view(|_, cx| InputFields {
            model: cx.new(|cx| Input::new("placeholder-model", String::new(), false, 128, cx)),
            base: cx.new(|cx| Input::new("placeholder-base", String::new(), false, 2048, cx)),
            key: cx.new(|cx| Input::new("placeholder-key", String::new(), true, 4096, cx)),
        });
        let key = fields.read_with(window, |fields, _| fields.key.clone());
        window.update(|_, app| {
            key.update(app, |input, cx| input.set_placeholder(Some("********".into()), cx));
        });
        window.run_until_parked();
        assert_eq!(snapshot(window, &key).0, "");
        assert_eq!(snapshot(window, &key).1, 0);

        click(window, "key");
        window.simulate_input("sk-demo");
        assert_eq!(snapshot(window, &key).0, "sk-demo");
        window.simulate_keystrokes("cmd-a backspace");
        assert_eq!(snapshot(window, &key).0, "");
        assert!(window.update(|_, app| key.read(app).placeholder.is_some()));
    }

    #[gpui::test]
    fn menu_actions_edit_only_the_focused_enabled_field(cx: &mut TestAppContext) {
        let _settings = fastab_settings::settings::install_override(fastab_settings::Settings::from_slice(&[(
            "dashboard.theme",
            json!("light"),
        )]));
        let (fields, window) = cx.add_window_view(|_, cx| InputFields {
            model: cx.new(|cx| Input::new("menu-model", String::new(), false, 128, cx)),
            base: cx.new(|cx| Input::new("menu-base", String::new(), false, 2048, cx)),
            key: cx.new(|cx| Input::new("menu-key", String::new(), true, 4096, cx)),
        });
        let (base, key) = fields.read_with(window, |fields, _| (fields.base.clone(), fields.key.clone()));

        // Opening Edit immediately after launch must leave Select All disabled.
        assert!(!window.update(|window, app| window.is_action_available(&SelectAll, app)));
        window.dispatch_action(SelectAll);

        click(window, "base");
        window.simulate_input("original");
        assert!(window.update(|window, app| window.is_action_available(&Paste, app)));
        window.dispatch_action(SelectAll);
        window.write_to_clipboard(ClipboardItem::new_string("replacement".into()));
        window.dispatch_action(Paste);
        assert_eq!(snapshot(window, &base).0, "replacement");
        window.dispatch_action(SelectAll);
        assert!(window.update(|window, app| window.is_action_available(&Copy, app)));
        window.dispatch_action(Copy);
        assert_eq!(
            window.read_from_clipboard().and_then(|item| item.text()),
            Some("replacement".into())
        );
        window.dispatch_action(Cut);
        assert_eq!(snapshot(window, &base).0, "");

        click(window, "key");
        window.simulate_input("sk-original");
        window.dispatch_action(SelectAll);
        assert!(!window.update(|window, app| window.is_action_available(&Copy, app)));
        assert!(!window.update(|window, app| window.is_action_available(&Cut, app)));
        window.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
        window.dispatch_action(Copy);
        window.dispatch_action(Cut);
        assert_eq!(snapshot(window, &key).0, "sk-original");
        assert_eq!(
            window.read_from_clipboard().and_then(|item| item.text()),
            Some("sentinel".into())
        );
        window.write_to_clipboard(ClipboardItem::new_string(" \r\nsk-new\r\n ".into()));
        window.dispatch_action(Paste);
        assert_eq!(snapshot(window, &key).0, "sk-new");

        click(window, "base");
        window.update(|_, app| {
            base.update(app, |input, cx| {
                input.set("locked".into(), cx);
            });
        });
        window.dispatch_action(SelectAll);
        window.update(|_, app| {
            base.update(app, |input, cx| {
                input.enabled = false;
                cx.notify();
            });
        });
        window.run_until_parked();
        assert!(!window.update(|window, app| window.is_action_available(&Paste, app)));
        window.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
        window.dispatch_action(Copy);
        window.dispatch_action(Cut);
        window.dispatch_action(Paste);
        window.dispatch_action(SelectAll);
        assert_eq!(snapshot(window, &base).0, "locked");
        assert_eq!(
            window.read_from_clipboard().and_then(|item| item.text()),
            Some("sentinel".into())
        );
    }

    #[test]
    fn secure_field_reports_a_mask_with_the_same_utf16_length() {
        let secret = "sk-测试-key";
        let end = secret.encode_utf16().count();
        let range = Input::utf8(secret, 0)..Input::utf8(secret, end);
        let mask = Input::exposed_text(secret, true, range.clone());
        assert_eq!(mask.encode_utf16().count(), end);
        assert!(mask.chars().all(|ch| ch == '*'));
        assert!(!mask.contains('测'));
        assert_eq!(Input::exposed_text(secret, false, range), secret);

        let partial = Input::utf8(secret, 3)..Input::utf8(secret, 5);
        let partial_mask = Input::exposed_text(secret, true, partial);
        assert_eq!(
            partial_mask.encode_utf16().count(),
            secret[Input::utf8(secret, 3)..Input::utf8(secret, 5)]
                .encode_utf16()
                .count()
        );
    }

    #[test]
    fn key_edits_accept_pasted_keys_and_preserve_selection_on_invalid_input() {
        let mut value = String::from("old-key");
        let text = Input::paste_text(" \r\nsk-test-key\r\n", true).unwrap();
        assert_eq!(Input::replace_value(&mut value, 0..7, text, true, 16), Some(true));
        assert_eq!(value, "sk-test-key");
        for clipboard in ["sk-test\nkey", "sk-test key", "密钥", "12345678901234567"] {
            let text = Input::paste_text(clipboard, true).unwrap();
            let end = value.len();
            assert_eq!(Input::replace_value(&mut value, 0..end, text, true, 16), None);
            assert_eq!(value, "sk-test-key");
        }
        assert_eq!(Input::replace_value(&mut value, 3..7, "A_9-", true, 16), Some(true));
        assert_eq!(value, "sk-A_9--key");
        assert_eq!(Input::replace_value(&mut value, 3..7, "", true, 16), Some(true));
        assert_eq!(value, "sk--key");
    }

    #[test]
    fn ordinary_fields_still_accept_unicode_composition() {
        let mut value = String::from("model");
        assert_eq!(Input::replace_value(&mut value, 0..5, "模型", false, 128), Some(true));
        assert_eq!(value, "模型");
        assert_eq!(Input::paste_text(" model ", false), Some(" model "));
    }

    #[test]
    fn empty_key_pastes_do_not_produce_a_replacement() {
        for clipboard in ["", " ", "\r\n", " \t\r\n ", "\u{a0}\u{3000}"] {
            assert_eq!(Input::paste_text(clipboard, true), None);
        }
        // Whitespace is meaningful in ordinary fields. Explicit deletion of
        // a selected key must also remain possible via Backspace/Delete.
        assert_eq!(Input::paste_text(" ", false), Some(" "));
        let mut value = String::from("sk-test-key");
        let end = value.len();
        assert_eq!(Input::replace_value(&mut value, 0..end, "", true, 4096), Some(true));
        assert!(value.is_empty());
    }

    #[test]
    fn unchanged_edits_do_not_report_a_configuration_change() {
        let mut value = String::new();
        // Backspace/Delete in the empty key field must not suspend an enabled
        // saved profile. Same-value replacements still move the caret normally.
        assert_eq!(Input::replace_value(&mut value, 0..0, "", true, 4096), Some(false));
        value.push_str("sk-test-key");
        assert_eq!(Input::replace_value(&mut value, 3..7, "test", true, 4096), Some(false));
        assert_eq!(value, "sk-test-key");
        assert_eq!(Input::replace_value(&mut value, 3..7, "new", true, 4096), Some(true));
        assert_eq!(value, "sk-new-key");
    }

    #[test]
    fn password_keys_preserve_shortcuts_and_focus_navigation() {
        let mut stroke = gpui::Keystroke {
            modifiers: gpui::Modifiers::default(),
            key: "a".into(),
            key_char: Some("A".into()),
        };
        stroke.modifiers.shift = true;
        assert_eq!(Input::password_key_text(&stroke), Some("A"));
        stroke.modifiers.platform = true;
        assert_eq!(Input::password_key_text(&stroke), None);
        stroke.modifiers.platform = false;
        stroke.modifiers.control = true;
        assert_eq!(Input::password_key_text(&stroke), None);
        stroke.modifiers.control = false;
        for text in ["\t", "\n", "", " ", "密"] {
            stroke.key_char = Some(text.into());
            assert_eq!(Input::password_key_text(&stroke), None);
        }
    }
}

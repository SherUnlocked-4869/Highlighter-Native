// Adapted from gpui 0.3.0 examples/input.rs, Zed Industries (Apache-2.0).
// Local changes: Win32 keymap, focus, styling, search, scrolling and IME. See LICENSE-GPUI.
use platform_win::locale::tr;
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, size, white,
};

use unicode_segmentation::*;

mod composer;
mod edit;
mod lines;
pub(crate) use composer::draft;
use edit::{Change, Composition, Value};

#[cfg(feature = "input-probe")]
pub(crate) mod ime_probe;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
    ]
);

pub(crate) struct TextInput {
    label: &'static str,
    pub(crate) compact: bool,
    // A decorated single-line field supplies its own background. Keep the
    // end padding inside the editor so the whole field stays clickable.
    pub(crate) embedded_right_padding: Option<Pixels>,
    password: bool,
    reveal_password: bool,
    focus_handle: FocusHandle,
    value: Value,
    // Keep the key so an open field can be relabelled without replacing
    // its value, caret, undo history or active IME composition.
    placeholder: &'static str,
    composition: Option<Composition>,
    frame: Option<InputFrame>,
    lines: Option<lines::Lines>,
    is_selecting: bool,
}

struct InputFrame {
    line: ShapedLine,
    bounds: Bounds<Pixels>,
    font: gpui::Font,
    scroll: Pixels,
    cursor: usize,
    ime_anchor: Option<(Point<Pixels>, f32)>,
}

const CARET_WIDTH: Pixels = px(2.);

// GPUI's Windows backend supplies UTF-16 offsets. Round a split surrogate
// forward to the next scalar boundary, and never slice past the actual text.
fn utf8_range(text: &str, utf16: &Range<usize>) -> Range<usize> {
    let mut chars = text.chars();
    let mut units = 0;
    let mut advance = |target| {
        while units < target {
            let Some(ch) = chars.next() else { break };
            units += ch.len_utf16();
        }
        text.len() - chars.as_str().len()
    };
    advance(utf16.start)..advance(utf16.end)
}

fn scroll_to_caret(previous: Pixels, viewport: Pixels, width: Pixels, caret: Pixels) -> Pixels {
    let visible = (viewport - CARET_WIDTH).max(px(0.));
    previous
        .min(width - visible)
        .min(caret)
        .max(caret - visible)
        .max(px(0.))
}

fn visible_range(
    bounds: Bounds<Pixels>,
    scroll: Pixels,
    start: Pixels,
    end: Pixels,
) -> Bounds<Pixels> {
    let right = if start == end {
        // Subtracting a large scroll offset can round the caret past the visible edge.
        (bounds.size.width - CARET_WIDTH).max(px(0.))
    } else {
        bounds.size.width
    };
    let x = |offset: Pixels| bounds.left() + (offset - scroll).clamp(px(0.), right);
    let left = x(start);
    Bounds::new(
        point(left, bounds.top()),
        size(x(end) - left, bounds.size.height),
    )
}

impl TextInput {
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.value.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.value.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.value.selected_range.is_empty() {
            self.move_to(
                self.next_boundary(self.value.selected_range.end),
                window,
                cx,
            );
        } else {
            self.move_to(self.value.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.value.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let start = if self.lines.is_some() {
            self.value.content[..self.cursor_offset()]
                .rfind('\n')
                .map_or(0, |i| i + 1)
        } else {
            0
        };
        self.move_to(start, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let pos = self.cursor_offset();
        let end = if self.lines.is_some() {
            self.value.content[pos..]
                .find('\n')
                .map_or(self.value.content.len(), |i| pos + i)
        } else {
            self.value.content.len()
        };
        self.move_to(end, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.value.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.value.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();

        let index = self.index_for_mouse_position(event.position, window);
        if event.modifiers.shift {
            self.select_to(index, window, cx);
        } else {
            self.move_to(index, window, cx)
        }
        if let Some(lines) = &mut self.lines {
            lines.set_pointer_edge(event.position, index);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let index = self.index_for_mouse_position(event.position, window);
            self.select_to(index, window, cx);
            if let Some(lines) = &mut self.lines {
                lines.set_pointer_edge(event.position, index);
            }
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if self.lines.is_some() {
                if text.len() > 64 * 1024 {
                    window.play_system_bell();
                    return;
                }
                self.replace_text_in_range(
                    None,
                    &text.replace("\r\n", "\n").replace('\r', "\n"),
                    window,
                    cx,
                );
            } else {
                self.replace_text_in_range(None, &text.replace(['\r', '\n'], " "), window, cx);
            }
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.password && !self.value.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.value.content[self.value.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.password && !self.value.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.value.content[self.value.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if let Some(lines) = &mut self.lines {
            lines.tail = None;
        }
        self.value.selected_range = offset..offset;
        self.value.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.value.selection_reversed {
            self.value.selected_range.start
        } else {
            self.value.selected_range.end
        }
    }

    // Native queries can arrive between an edit and the next paint. Never map
    // new byte offsets through the placeholder or a previous revision.
    fn with_geometry<T>(
        &self,
        window: &Window,
        f: impl FnOnce(&gpui::LineLayout, Pixels) -> T,
    ) -> Option<T> {
        let frame = self.frame.as_ref()?;
        let cursor = self.cursor_offset();
        let fresh;
        let display = self.display_text();
        let line: &gpui::LineLayout = if frame.line.text == display {
            if cursor == frame.cursor {
                return Some(f(&frame.line, frame.scroll));
            }
            &frame.line
        } else {
            fresh = window.text_system().layout_line(
                &display,
                frame.line.font_size,
                &[TextRun {
                    len: self.value.content.len(),
                    font: frame.font.clone(),
                    color: white(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            &fresh
        };
        let scroll = scroll_to_caret(
            frame.scroll,
            frame.bounds.size.width,
            line.width,
            line.x_for_index(cursor),
        );
        Some(f(line, scroll))
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>, window: &Window) -> usize {
        if let Some(lines) = &self.lines {
            return lines.offset(position, &self.value.content);
        }
        let Some(bounds) = self.frame.as_ref().map(|frame| frame.bounds) else {
            return 0;
        };
        if self.value.content.is_empty() || position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.value.content.len();
        }
        self.with_geometry(window, |line, scroll| {
            self.value
                .content
                .floor_char_boundary(line.closest_index_for_x(position.x - bounds.left() + scroll))
        })
        .unwrap_or(0)
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if let Some(lines) = &mut self.lines {
            lines.tail = None;
        }
        if self.value.selection_reversed {
            self.value.selected_range.start = offset
        } else {
            self.value.selected_range.end = offset
        };
        if self.value.selected_range.end < self.value.selected_range.start {
            self.value.selection_reversed = !self.value.selection_reversed;
            self.value.selected_range =
                self.value.selected_range.end..self.value.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.value.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = self.offset_to_utf16(range.start);
        start..start + self.value.content[range.clone()].encode_utf16().count()
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        utf8_range(&self.value.content, range_utf16)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.value
            .content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.value
            .content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.value.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        if self.password {
            return Some("*".repeat(self.value.content[range].encode_utf16().count()));
        }
        Some(self.value.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.value.selected_range),
            reversed: self.value.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.value.selected_range = self.range_from_utf16(&range_utf16);
        self.value.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.value.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composition
            .as_ref()
            .map(|m| self.range_to_utf16(&m.range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composition = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.value
            .replace(&mut self.composition, range_utf16, new_text, Change::Commit);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.value.replace(
            &mut self.composition,
            range_utf16,
            new_text,
            Change::Preedit(new_selected_range_utf16),
        );
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(lines) = &self.lines {
            return lines
                .geometry(self.range_from_utf16(&range_utf16))
                .into_iter()
                .next();
        }
        if self.value.content.is_empty() {
            return Some(visible_range(bounds, px(0.), px(0.), px(0.)));
        }
        let range = self.range_from_utf16(&range_utf16);
        self.with_geometry(window, |line, scroll| {
            let start = line.x_for_index(range.start);
            let end = if range.is_empty() {
                start
            } else {
                line.x_for_index(range.end)
            };
            visible_range(bounds, scroll, start, end)
        })
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        if let Some(lines) = &self.lines {
            return lines.geometry(self.range_from_utf16(&range_utf16));
        }
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if let Some(lines) = &self.lines {
            lines.bounds.localize(&point)?;
        } else {
            self.frame.as_ref()?.bounds.localize(&point)?;
        }
        Some(self.offset_to_utf16(self.index_for_mouse_position(point, window)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    frame: Option<InputFrame>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.display_text();
        let selected_range = input.value.selected_range.clone();
        let cursor_offset = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            let hint = style.color.alpha(if crate::tones::high_contrast() {
                1.
            } else {
                0.72
            });
            (SharedString::from(tr(input.placeholder)), hint)
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.composition.as_ref().map(|m| &m.range) {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_pos = if input.value.content.is_empty() {
            px(0.)
        } else {
            line.x_for_index(cursor_offset)
        };
        let focused = input.focus_handle.is_focused(window);
        let scroll = if focused {
            let previous = input.frame.as_ref().map_or(px(0.), |frame| frame.scroll);
            scroll_to_caret(previous, bounds.size.width, line.width, cursor_pos)
        } else {
            // Keep the beginning of long URLs and paths readable at rest.
            px(0.)
        };
        let ime_anchor = input.composition.as_ref().map(|marked| {
            let x = line.x_for_index(marked.range.start);
            (
                visible_range(bounds, scroll, x, x).origin,
                window.scale_factor(),
            )
        });
        let (selection, cursor) = if !focused {
            (None, None)
        } else if selected_range.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        visible_range(bounds, scroll, cursor_pos, cursor_pos).origin,
                        size(CARET_WIDTH, bounds.size.height),
                    ),
                    crate::home::field_focus_color(),
                )),
            )
        } else {
            (
                Some(fill(
                    visible_range(
                        bounds,
                        scroll,
                        line.x_for_index(selected_range.start),
                        line.x_for_index(selected_range.end),
                    ),
                    crate::home::text_selection(),
                )),
                None,
            )
        };
        PrepaintState {
            frame: Some(InputFrame {
                line,
                bounds,
                font: style.font(),
                scroll,
                cursor: cursor_offset,
                ime_anchor,
            }),
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let frame = prepaint.frame.take().unwrap();
        let focused = focus_handle.is_focused(window);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            if focused && let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection)
            }
            frame
                .line
                .paint(
                    point(bounds.left() - frame.scroll, bounds.top()),
                    window.line_height(),
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .unwrap();
            if focused && let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });

        self.input.update(cx, |input, _cx| {
            if focused
                && window.is_window_active()
                && frame.ime_anchor.is_some()
                && input.frame.as_ref().and_then(|frame| frame.ime_anchor) != frame.ime_anchor
            {
                window.invalidate_character_coordinates();
            }
            input.frame = Some(frame);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let embedded = self.embedded_right_padding.filter(|_| self.lines.is_none());
        let is_composer = self
            .lines
            .as_ref()
            .is_some_and(|lines| lines.flow.is_some());
        div()
            .id("edit")
            .role(gpui::Role::TextInput)
            .aria_label(tr(self.label))
            .aria_value(if self.password {
                "*".repeat(self.value.content.encode_utf16().count()).into()
            } else {
                self.display_text()
            })
            .aria_placeholder(tr(self.placeholder))
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, target: &crate::home::TabTarget, _, cx| {
                if let Some(frame) = &this.frame {
                    target.report(frame.bounds);
                }
                cx.propagate();
            }))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            // GPUI's overflow mask is rectangular. A second opaque fill here
            // or on the text row would cover the parent field's rounded ends.
            .when(!is_composer && embedded.is_none(), |d| {
                d.bg(crate::home::input_background())
                    .border_b_1()
                    .border_color(gpui::transparent_black())
                    .focus(|v| v.border_color(crate::home::field_focus_color()))
            })
            .line_height(px(if self.compact { 24. } else { 30. }))
            .text_size(px(if self.compact { 13. } else { 16. }))
            .map(|container| {
                if let Some(lines) = &self.lines {
                    container
                        .capture_key_down(cx.listener(Self::line_key))
                        .on_scroll(cx.listener(Self::line_scroll))
                        .map(|container| {
                            if lines.flow.is_some() {
                                container.child(composer::field(cx.entity(), false))
                            } else {
                                container.child(
                                    div()
                                        .h(px(24. * lines.rows as f32 + 8.))
                                        .w_full()
                                        .p(px(4.))
                                        .child(lines::editor(cx.entity())),
                                )
                            }
                        })
                } else {
                    container.child(
                        div()
                            .h(px(if self.compact { 32. } else { 38. }))
                            .w_full()
                            .p(px(4.))
                            .map(|row| match embedded {
                                Some(right) => row.pr(right),
                                None => row.bg(crate::home::input_background()),
                            })
                            .child(TextElement { input: cx.entity() }),
                    )
                }
            })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("ctrl-shift-space", ShowCharacterPalette, Some("TextInput")),
    ]);
}
/// GPUI delivers blur near the end of a frame. Queue feedback after the focus
/// pass so validation and save results are visible without another key press.
pub(crate) fn notify_after_edit<T: 'static>(cx: &mut Context<T>) {
    let owner = cx.entity_id();
    cx.defer(move |cx| cx.notify(owner));
}

/// Sync a saved value without moving the caret when the text is unchanged.
pub(crate) fn sync_text(field: &Entity<TextInput>, text: &str, w: &mut Window, cx: &mut App) {
    field.update(cx, |field, cx| {
        if field.query() != text {
            field.replace_all(text, w, cx);
        }
    });
}

pub fn field(
    cx: &mut App,
    window: &mut Window,
    label: &'static str,
    placeholder: &'static str,
    index: isize,
    content: String,
) -> Entity<TextInput> {
    cx.new(|cx| {
        let focus_handle = cx.focus_handle().tab_index(index).tab_stop(true);
        cx.on_blur(
            &focus_handle,
            window,
            |field: &mut TextInput, window, cx| {
                field.is_selecting = false;
                if field.value.cancel(&mut field.composition) {
                    window.notify_text_input_changed(&field.focus_handle);
                    cx.notify();
                }
            },
        )
        .detach();
        // Prefilling an editor is not a select-all action. A keyboard focus
        // change followed by typing must not overwrite the saved value.
        let end = content.len();
        TextInput {
            focus_handle,
            label,
            value: Value {
                selected_range: end..end,
                content: content.into(),
                selection_reversed: false,
            },
            placeholder,
            compact: false,
            embedded_right_padding: None,
            password: false,
            reveal_password: false,
            composition: None,
            frame: None,
            lines: None,
            is_selecting: false,
        }
    })
}
impl TextInput {
    /// Explicit edits can reset selection even when the resulting text is identical.
    pub(crate) fn replace_all(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let end = self.query().encode_utf16().count();
        self.replace_text_in_range(Some(0..end), text, w, cx);
    }

    /// A shared form field can have a different purpose in each dialog.
    pub(crate) fn describe(&mut self, label: &'static str, placeholder: &'static str) {
        if (self.label, self.placeholder) != (label, placeholder) {
            self.label = label;
            self.placeholder = placeholder;
            self.frame = None;
        }
    }

    pub(crate) fn set_rows(&mut self, n: usize) {
        if let Some(lines) = &mut self.lines {
            lines.rows = n.max(1);
        }
    }
    pub(crate) fn set_password(&mut self, enabled: bool) {
        self.password = enabled;
        self.reveal_password = false;
        self.frame = None;
    }
    // Showing a secret changes only the shaped text, not clipboard access,
    // accessibility output or the masked text supplied to an IME.
    pub(crate) fn reveal_password(&mut self, visible: bool) {
        self.reveal_password = self.password && visible;
        self.frame = None;
    }
    fn display_text(&self) -> SharedString {
        // Shaping and IME ranges use byte offsets into the input document.
        if self.password && !self.reveal_password {
            "*".repeat(self.value.content.len()).into()
        } else {
            self.value.content.clone()
        }
    }
    pub fn query(&self) -> &str {
        &self.value.content
    }
    pub fn composing(&self) -> bool {
        self.composition.is_some()
    }
    pub fn selecting(&self) -> bool {
        self.is_selecting
    }
    pub(crate) fn selection_bytes(&self) -> Range<usize> {
        self.value.selected_range.clone()
    }
    pub(crate) fn focus_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.password
            && !self.composing()
            && !self.is_selecting
            && self.query().get(range.clone()).is_some()
        {
            window.focus(&self.focus_handle, cx);
            if let Some(lines) = &mut self.lines {
                lines.reveal_caret();
            }
            self.move_to(range.start, window, cx);
            self.select_to(range.end, window, cx);
        }
    }
    pub fn focus_and_select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composing() && !self.is_selecting {
            window.focus(&self.focus_handle, cx);
            self.select_all(&SelectAll, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_queries_cover_surrogates_marks_and_past_end() {
        let text = "中🧪e\u{301}文";
        assert_eq!(&text[utf8_range(text, &(1..2))], "🧪");
        assert_eq!(utf8_range(text, &(2..2)), 7..7);
        assert_eq!(&text[utf8_range(text, &(3..5))], "e\u{301}");
        assert_eq!(&text[utf8_range(text, &(5..usize::MAX))], "文");
        assert_eq!(utf8_range("", &(0..usize::MAX)), 0..0);
    }

    #[test]
    fn caret_keeps_existing_scroll_until_it_leaves_the_viewport() {
        let scroll = |prev, width, caret| scroll_to_caret(px(prev), px(82.), px(width), px(caret));
        assert_eq!(scroll(0., 200., 200.), px(120.));
        assert_eq!(scroll(120., 200., 150.), px(120.));
        assert_eq!(scroll(120., 200., 100.), px(100.));
        assert_eq!(scroll(120., 125., 125.), px(45.));
        assert_eq!(scroll(120., 200., 0.), px(0.));
        assert_eq!(scroll(120., 32., 32.), px(0.));
    }

    #[test]
    fn clipping_preserves_window_origin_and_line_height() {
        let bounds = Bounds::new(point(px(40.), px(17.)), size(px(80.), px(30.)));
        let rect = |left, right| visible_range(bounds, px(120.), px(left), px(right));
        assert_eq!(rect(0., 300.), bounds);
        assert_eq!(rect(124., 134.).origin, point(px(44.), px(17.)));
        assert_eq!(rect(124., 134.).size, size(px(10.), px(30.)));
        assert_eq!(rect(0., 0.).origin, bounds.origin);
        assert_eq!(rect(220., 220.).right() + CARET_WIDTH, bounds.right());
    }
}

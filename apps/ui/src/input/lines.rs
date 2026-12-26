//! Multiline editors reuse the UTF-16 input and IME document.
//! Shape only the rows in view, including an empty row after a trailing newline.
use super::*;

const HEIGHT: Pixels = px(24.);
struct Line {
    start: usize,
    shape: ShapedLine,
    area: Bounds<Pixels>,
    scroll: Pixels,
}
#[derive(Default)]
pub(super) struct Lines {
    pub rows: usize,
    pub bounds: Bounds<Pixels>,
    pub flow: Option<composer::Flow>,
    // A soft boundary belongs to two rows. Preserve the trailing edge when
    // the pointer or End key deliberately selected the end of the first row.
    pub tail: Option<usize>,
    first: usize,
    last: Option<(SharedString, usize)>,
    visible: Vec<Line>,
}
impl Lines {
    pub(super) fn reveal_caret(&mut self) {
        // Repeating an external selection must undo manual wheel scrolling
        // even when the text and caret offset did not change.
        self.last = None;
    }

    fn height(&self) -> Pixels {
        if self.flow.is_some() {
            composer::HEIGHT
        } else {
            HEIGHT
        }
    }

    fn row_at(&self, point: Point<Pixels>) -> usize {
        let row = ((point.y - self.bounds.top()) / self.height()).max(0.) as usize;
        if self.flow.is_some() {
            row.min(self.visible.len().saturating_sub(1))
        } else {
            row
        }
    }

    pub fn set_pointer_edge(&mut self, point: Point<Pixels>, offset: usize) {
        self.tail = self.flow.as_ref().and_then(|flow| {
            let row = self.first + self.row_at(point);
            flow.ranges
                .get(row)
                .filter(|r| r.end == offset)
                .map(|r| r.end)
        });
    }

    pub fn offset(&self, point: Point<Pixels>, text: &str) -> usize {
        if !self
            .last
            .as_ref()
            .is_some_and(|(value, _)| &value[..] == text)
        {
            return text.len();
        }
        let index = self.row_at(point);
        let Some(line) = self.visible.get(index) else {
            return text.len();
        };
        line.start
            + line
                .shape
                .closest_index_for_x(point.x - line.area.left() + line.scroll)
    }
    pub fn geometry(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let caret = self
            .flow
            .as_ref()
            .filter(|_| range.is_empty())
            .map(|flow| flow.row(range.start, self.tail == Some(range.start)));
        self.visible
            .iter()
            .enumerate()
            .filter_map(|(index, line)| {
                if caret.is_some_and(|row| row != self.first + index) {
                    return None;
                }
                let end = line.start + line.shape.text.len();
                if range.end < line.start || range.start > end {
                    return None;
                }
                if self.flow.is_some()
                    && !range.is_empty()
                    && (range.start == end || range.end == line.start)
                {
                    return None;
                }
                let x = |offset: usize| {
                    line.shape
                        .x_for_index(offset.clamp(line.start, end) - line.start)
                };
                Some(visible_range(
                    line.area,
                    line.scroll,
                    x(range.start),
                    x(range.end),
                ))
            })
            .collect()
    }
}
impl TextInput {
    pub(crate) fn composer(&mut self) {
        self.multiline(1);
        if let Some(lines) = &mut self.lines {
            lines.flow = Some(composer::Flow::default());
        }
    }

    pub(crate) fn multiline(&mut self, rows: usize) {
        self.compact = true;
        self.lines = Some(Lines {
            rows: rows.max(1),
            ..Default::default()
        });
        self.value.selected_range = 0..0;
    }

    /// A one-row capture field keeps line breaks from a paste for review.
    /// Reusing that field for an ordinary name restores single-line paste.
    pub(crate) fn preserve_pasted_lines(&mut self, preserve: bool) {
        if preserve {
            self.multiline(1);
        } else {
            self.lines = None;
        }
        self.frame = None;
    }
    pub(super) fn line_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composing() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let text = &self.value.content;
        let pos = self.cursor_offset();
        if matches!(key, "home" | "end" | "up" | "down")
            && !mods.control
            && !mods.alt
            && let Some(lines) = self.lines.as_mut()
            && let Some(flow) = lines.flow.as_ref().filter(|flow| flow.current(text))
        {
            let row = flow.row(pos, lines.tail == Some(pos));
            let current = &flow.ranges[row];
            let target = match key {
                "up" => row.saturating_sub(1),
                "down" => (row + 1).min(flow.ranges.len() - 1),
                _ => row,
            };
            let range = &flow.ranges[target];
            let dest = match key {
                "home" => current.start,
                "end" => current.end,
                "up" if row == target => 0,
                "down" if row == target => text.len(),
                _ => {
                    let column = text[current.start..pos].graphemes(true).count();
                    let fallback = || {
                        text[range.clone()]
                            .grapheme_indices(true)
                            .nth(column)
                            .map_or(range.end, |(i, _)| range.start + i)
                    };
                    let visible = |row: usize| lines.visible.get(row.checked_sub(lines.first)?);
                    if let (Some(from), Some(to)) = (visible(row), visible(target)) {
                        let x = from.shape.x_for_index(pos - current.start);
                        range.start + to.shape.closest_index_for_x(x)
                    } else {
                        fallback()
                    }
                }
            };
            let tail = (dest == range.end).then_some(dest);
            if mods.shift {
                self.select_to(dest, w, cx);
            } else {
                self.move_to(dest, w, cx);
            }
            if let Some(lines) = &mut self.lines {
                lines.tail = tail;
            }
            cx.stop_propagation();
            return;
        }
        let dest = match key {
            "enter" if !mods.control && !mods.alt => {
                self.replace_text_in_range(None, "\n", w, cx);
                cx.stop_propagation();
                return;
            }
            "home" if mods.control => 0,
            "end" if mods.control => text.len(),
            "up" | "down" => {
                let left = text[..pos].rfind('\n').map_or(0, |i| i + 1);
                let column = text[left..pos].graphemes(true).count();
                let target = if key == "up" {
                    if left == 0 {
                        0
                    } else {
                        text[..left - 1].rfind('\n').map_or(0, |i| i + 1)
                    }
                } else {
                    text[pos..].find('\n').map_or(text.len(), |i| pos + i + 1)
                };
                let to = text[target..].split('\n').next().unwrap_or_default();
                target
                    + to.grapheme_indices(true)
                        .nth(column)
                        .map_or(to.len(), |(i, _)| i)
            }
            _ => return,
        };
        if mods.shift {
            self.select_to(dest, w, cx)
        } else {
            self.move_to(dest, w, cx)
        }
        cx.stop_propagation();
    }
    pub(super) fn line_scroll(
        &mut self,
        event: &gpui::ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lines) = self.lines.as_mut() else {
            return;
        };
        let total = lines.flow.as_ref().map_or_else(
            || self.value.content.split('\n').count(),
            |flow| flow.ranges.len(),
        );
        let delta = event.delta.pixel_delta(lines.height()).y;
        if delta == px(0.) {
            return;
        }
        let amount = (delta.abs() / lines.height()).ceil().max(1.) as usize;
        let first = if delta > px(0.) {
            lines.first.saturating_sub(amount)
        } else {
            lines
                .first
                .saturating_add(amount)
                .min(total.saturating_sub(lines.rows))
        };
        if first != lines.first {
            lines.first = first;
            cx.stop_propagation();
            cx.notify();
        }
    }
}

pub(super) fn editor(input: Entity<TextInput>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, w, cx| paint(&input, bounds, None, false, w, cx),
    )
    .size_full()
}

pub(super) fn paint(
    input: &Entity<TextInput>,
    bounds: Bounds<Pixels>,
    flow: Option<composer::Flow>,
    locked: bool,
    w: &mut Window,
    cx: &mut App,
) {
    let handle = input.read(cx).focus_handle.clone();
    if !locked {
        w.handle_input(&handle, ElementInputHandler::new(bounds, input.clone()), cx);
    }
    let focused = !locked && handle.is_focused(w);
    let style = w.text_style();
    let font_size = style.font_size.to_pixels(w.rem_size());
    let editor = input.read(cx);
    let Some(old) = editor.lines.as_ref() else {
        return;
    };
    let text = editor.value.content.clone();
    let selection = editor.value.selected_range.clone();
    let cursor = editor.cursor_offset();
    let height = old.height();
    let tail = old
        .tail
        .filter(|_| old.flow.as_ref().is_some_and(|f| f.current(&text)));
    let (rows, active, total) = if let Some(flow) = &flow {
        (
            flow.visible_rows(),
            flow.row(cursor, tail == Some(cursor)),
            flow.ranges.len(),
        )
    } else {
        (
            old.rows,
            text[..cursor].bytes().filter(|b| *b == b'\n').count(),
            text.split('\n').count(),
        )
    };
    let mut first = old.first.min(total.saturating_sub(rows));
    if old
        .last
        .as_ref()
        .is_none_or(|(old, pos)| *pos != cursor || old != &text)
        || (flow.is_some() && (old.bounds.size.width != bounds.size.width || old.tail != tail))
    {
        first = first.clamp((active + 1).saturating_sub(rows), active);
    }
    let mut visible = Vec::with_capacity(rows);
    let marked = editor.composition.as_ref().map(|mark| mark.range.clone());
    let mut offset = 0;
    let mut hard = text
        .split('\n')
        .map(|part| {
            let r = offset..offset + part.len();
            offset = r.end + 1;
            r
        })
        .skip(first);
    for row in 0..rows {
        let Some(Range { start, end }) = (match &flow {
            Some(flow) => flow.ranges.get(first + row).cloned(),
            None => hard.next(),
        }) else {
            break;
        };
        let part = &text[start..end];
        let run = TextRun {
            len: part.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(mark) = marked.as_ref().filter(|r| r.end > start && r.start < end) {
            let left = mark.start.max(start) - start;
            let right = mark.end.min(end) - start;
            [
                TextRun {
                    len: left,
                    ..run.clone()
                },
                TextRun {
                    len: right - left,
                    underline: Some(UnderlineStyle {
                        color: Some(style.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: part.len() - right,
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len != 0)
            .collect::<Vec<_>>()
        } else {
            vec![run]
        };
        let shape = w
            .text_system()
            .shape_line(part.to_owned().into(), font_size, &runs, None);
        let area = Bounds::new(
            point(bounds.left(), bounds.top() + height * (row as f32)),
            size(bounds.size.width, height),
        );
        let scroll = if flow.is_none() && (start..=end).contains(&cursor) {
            let prev = old
                .visible
                .iter()
                .find(|l| l.start == start)
                .map_or(px(0.), |l| l.scroll);
            scroll_to_caret(
                prev,
                area.size.width,
                shape.width,
                shape.x_for_index(cursor - start),
            )
        } else {
            px(0.)
        };
        visible.push(Line {
            start,
            shape,
            area,
            scroll,
        });
    }
    let placeholder = (text.is_empty() && (flow.is_some() || rows == 1) && !editor.placeholder.is_empty())
        .then(|| SharedString::from(tr(editor.placeholder)));
    let lines = Lines {
        rows,
        flow,
        tail,
        bounds,
        first,
        last: Some((text, cursor)),
        visible,
    };
    if focused
        && w.is_window_active()
        && lines.flow.is_some()
        && old.geometry(cursor..cursor) != lines.geometry(cursor..cursor)
    {
        w.invalidate_character_coordinates();
    }
    w.with_content_mask(Some(gpui::ContentMask { bounds }), |w| {
        if let Some(placeholder) = placeholder {
            let run = TextRun {
                len: placeholder.len(),
                font: style.font(),
                color: style.color.opacity(if crate::tones::high_contrast() { 1. } else { 0.72 }),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = w
                .text_system()
                .shape_line(placeholder, font_size, &[run], None);
            let _ = line.paint(bounds.origin, height, gpui::TextAlign::Left, None, w, cx);
        }
        if focused && !selection.is_empty() {
            let highlight = if lines.flow.is_some() {
                style.color.opacity(0.22)
            } else {
                crate::home::text_selection().into()
            };
            for rect in lines.geometry(selection.clone()) {
                w.paint_quad(fill(rect, highlight));
            }
        }
        for line in &lines.visible {
            let _ = line.shape.paint(
                point(line.area.left() - line.scroll, line.area.top()),
                height,
                gpui::TextAlign::Left,
                None,
                w,
                cx,
            );
        }
        if focused
            && selection.is_empty()
            && let Some(rect) = lines.geometry(selection).first()
        {
            w.paint_quad(fill(
                Bounds::new(rect.origin, size(CARET_WIDTH, height)),
                if lines.flow.is_some() { style.color } else { crate::home::field_focus_color().into() },
            ));
        }
    });
    input.update(cx, |edit, _| edit.lines = Some(lines));
}

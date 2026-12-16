//! Multiline settings editors reuse the UTF-16 input and IME document.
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
    first: usize,
    last: Option<(SharedString, usize)>,
    visible: Vec<Line>,
}
impl Lines {
    pub fn offset(&self, point: Point<Pixels>, text: &str) -> usize {
        if !self
            .last
            .as_ref()
            .is_some_and(|(value, _)| &value[..] == text)
        {
            return text.len();
        }
        let index = ((point.y - self.bounds.top()) / HEIGHT).max(0.) as usize;
        let Some(line) = self.visible.get(index) else {
            return text.len();
        };
        line.start
            + line
                .shape
                .closest_index_for_x(point.x - line.area.left() + line.scroll)
    }
    pub fn geometry(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.visible
            .iter()
            .filter_map(|line| {
                let end = line.start + line.shape.text.len();
                if range.end < line.start || range.start > end {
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
    pub(crate) fn multiline(&mut self, rows: usize) {
        self.compact = true;
        self.lines = Some(Lines {
            rows: rows.max(1),
            ..Default::default()
        });
        self.value.selected_range = 0..0;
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
        let total = self.value.content.split('\n').count();
        let delta = event.delta.pixel_delta(HEIGHT).y;
        if delta == px(0.) {
            return;
        }
        let amount = (delta.abs() / HEIGHT).ceil().max(1.) as usize;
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
        move |bounds, _, w, cx| {
            let handle = input.read(cx).focus_handle.clone();
            w.handle_input(&handle, ElementInputHandler::new(bounds, input.clone()), cx);
            let focused = handle.is_focused(w);
            let style = w.text_style();
            let font_size = style.font_size.to_pixels(w.rem_size());
            let editor = input.read(cx);
            let Some(old) = editor.lines.as_ref() else {
                return;
            };
            let text = editor.value.content.clone();
            let selection = editor.value.selected_range.clone();
            let cursor = editor.cursor_offset();
            let active = text[..cursor].bytes().filter(|b| *b == b'\n').count();
            let total = text.split('\n').count();
            let mut first = old.first.min(total.saturating_sub(old.rows));
            if old
                .last
                .as_ref()
                .is_none_or(|(old, pos)| *pos != cursor || old != &text)
            {
                first = first.clamp((active + 1).saturating_sub(old.rows), active);
            }
            let mut start = text
                .split_inclusive('\n')
                .take(first)
                .map(str::len)
                .sum::<usize>();
            let mut visible = Vec::with_capacity(old.rows);
            let marked = editor.composition.as_ref().map(|mark| mark.range.clone());
            for (row, part) in text[start..].split('\n').take(old.rows).enumerate() {
                let end = start + part.len();
                let run = TextRun {
                    len: part.len(),
                    font: style.font(),
                    color: style.color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let runs = if let Some(mark) =
                    marked.as_ref().filter(|r| r.end > start && r.start < end)
                {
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
                let shape =
                    w.text_system()
                        .shape_line(part.to_owned().into(), font_size, &runs, None);
                let area = Bounds::new(
                    point(bounds.left(), bounds.top() + HEIGHT * (row as f32)),
                    size(bounds.size.width, HEIGHT),
                );
                let scroll = if (start..=end).contains(&cursor) {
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
                start = end + 1;
            }
            let lines = Lines {
                rows: old.rows,
                bounds,
                first,
                last: Some((text, cursor)),
                visible,
            };
            w.with_content_mask(Some(gpui::ContentMask { bounds }), |w| {
                if !selection.is_empty() {
                    for rect in lines.geometry(selection.clone()) {
                        w.paint_quad(fill(rect, rgba(0x3311ff30)));
                    }
                }
                for line in &lines.visible {
                    let _ = line.shape.paint(
                        point(line.area.left() - line.scroll, line.area.top()),
                        HEIGHT,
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
                        Bounds::new(rect.origin, size(CARET_WIDTH, HEIGHT)),
                        gpui::blue(),
                    ));
                }
            });
            input.update(cx, |edit, _| edit.lines = Some(lines));
        },
    )
    .size_full()
}

//! The follow-up textarea has a bounded document. Cache its visual rows, while
//! edits, clipboard text and the IME keep addressing the original document.
use super::*;
use crate::panel_chrome::FIELD_HEIGHT;
use std::{cell::RefCell, rc::Rc};

pub(super) const HEIGHT: Pixels = px(19.5);
const MAX_ROWS: usize = 5;

#[derive(Clone, Default)]
pub(super) struct Flow {
    text: SharedString,
    width: Pixels,
    unwrapped: Option<Pixels>,
    pub ranges: Rc<[Range<usize>]>,
}

impl Flow {
    pub fn current(&self, text: &str) -> bool {
        &self.text[..] == text && !self.ranges.is_empty()
    }

    pub fn row(&self, offset: usize, tail: bool) -> usize {
        let row = self
            .ranges
            .partition_point(|r| r.start <= offset)
            .saturating_sub(1);
        if tail && row > 0 && self.ranges[row - 1].end == offset {
            row - 1
        } else {
            row
        }
    }

    pub fn visible_rows(&self) -> usize {
        self.ranges.len().clamp(1, MAX_ROWS)
    }

    fn measure(
        &mut self,
        text: &SharedString,
        width: Pixels,
        run: &TextRun,
        dragging: bool,
        w: &Window,
    ) {
        // Never let the shaped run exceed the live editing area. Keep IME
        // positioning and the final resize frame at the exact client width.
        let width = if dragging {
            px((f32::from(width) / 12.).floor() * 12.)
        } else {
            width
        };
        let available = (width - CARET_WIDTH).max(px(1.));
        if self.current(text)
            && (self.width == width || self.unwrapped.is_some_and(|needed| needed <= available))
        {
            self.width = width;
            return;
        }
        if text.is_empty() {
            self.text = text.clone();
            self.width = width;
            self.unwrapped = Some(px(0.));
            self.ranges = Rc::from([0..0]);
            return;
        }
        self.unwrapped = None;
        let mut ranges = Vec::new();
        if let Ok(lines) = w.text_system().shape_text(
            text.clone(),
            px(13.),
            std::slice::from_ref(run),
            Some(available),
            None,
        ) {
            if lines.iter().all(|line| line.wrap_boundaries().is_empty()) {
                self.unwrapped = lines.iter().map(|line| line.unwrapped_layout.width).max();
            }
            let mut base = 0;
            for line in lines {
                let mut start = 0;
                let mut graphemes = line.text.grapheme_indices(true).peekable();
                for boundary in line.wrap_boundaries() {
                    let split = line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index;
                    while graphemes.peek().is_some_and(|(i, _)| *i < split) {
                        graphemes.next();
                    }
                    if let Some(&(end, _)) = graphemes.peek()
                        && end > start
                    {
                        ranges.push(base + start..base + end);
                        start = end;
                    }
                }
                ranges.push(base + start..base + line.len());
                base += line.len() + 1;
            }
        }
        if ranges.is_empty() {
            let mut start = 0;
            for part in text.split('\n') {
                ranges.push(start..start + part.len());
                start += part.len() + 1;
            }
        }
        self.text = text.clone();
        self.width = width;
        self.ranges = ranges.into();
    }
}

pub(crate) fn draft(input: Entity<TextInput>) -> impl IntoElement {
    field(input, true)
}

pub(super) fn field(input: Entity<TextInput>, locked: bool) -> impl IntoElement {
    div()
        .w_full()
        .py((FIELD_HEIGHT - HEIGHT - px(2.)) / 2.)
        .text_size(px(13.))
        .line_height(HEIGHT)
        .child(Composer { input, locked })
}

struct Composer {
    input: Entity<TextInput>,
    locked: bool,
}

struct Measure {
    cached: RefCell<Flow>,
    run: TextRun,
    dragging: bool,
}

impl Element for Composer {
    type RequestLayoutState = Rc<Measure>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let previous = input
            .lines
            .as_ref()
            .and_then(|l| l.flow.clone())
            .unwrap_or_default();
        let text = input.value.content.clone();
        let style = w.text_style();
        let layout = Rc::new(Measure {
            cached: RefCell::new(previous),
            run: style.to_run(text.len()),
            dragging: !text.is_empty() && !input.composing() && crate::window_frame::resizing(w),
        });
        let cache = layout.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = w.request_measured_layout(style, move |known, available, w, _| {
            let width = known.width.unwrap_or_else(|| match available.width {
                gpui::AvailableSpace::Definite(width) => width,
                _ => w.viewport_size().width,
            });
            let mut flow = cache.cached.borrow_mut();
            flow.measure(&text, width, &cache.run, cache.dragging, w);
            // Keep the 120 px limit including the field padding and borders.
            let max_height = px(120.) - (FIELD_HEIGHT - HEIGHT);
            let height = (HEIGHT * flow.ranges.len() as f32).clamp(HEIGHT, max_height);
            size(width, height)
        });
        (id, layout)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut flow = layout.cached.borrow_mut();
        let value = &self.input.read(cx).value.content;
        flow.measure(value, bounds.size.width, &layout.run, layout.dragging, w);
        lines::paint(&self.input, bounds, Some(flow.clone()), self.locked, w, cx);
    }
}

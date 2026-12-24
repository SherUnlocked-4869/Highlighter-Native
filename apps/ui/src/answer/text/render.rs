use super::*;
use blocks::Kind;
use gpui::{Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Size, Style};
use std::cell::Cell;

pub(super) struct Region {
    range: Range<usize>,
    layout: TextLayout,
    row: usize,
    measured: Option<Rc<Measured>>,
}

// Keep only the last layout. When new tokens arrive, only measurements
// inside a completed block can be carried over to the next layout.
pub(super) struct Frame {
    palette: Palette,
    reusable: usize,
    width: Pixels,
    scale: f32,
    selection: Option<Range<usize>>,
    regions: Rc<[Region]>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Frame {
    pub(super) fn keep_prefix(&mut self, stable: usize, previous_len: usize) {
        // The old final run could include the stream cursor. Multiple
        // batches can arrive before the window has painted another frame.
        self.reusable = self.reusable.min(stable).min(previous_len.saturating_sub(1));
        self.bounds.set(None);
    }

    fn track(&self, body: Div) -> Div {
        let bounds = self.bounds.clone();
        body.relative().child(
            gpui::canvas(move |area, _, _| bounds.set(Some(area)), |_, _, _, _| ())
                .absolute()
                .top(px(0.))
                .left(px(0.))
                .size_full(),
        )
    }
}

struct Measured {
    text: RefCell<StyledText>,
    size: Cell<Option<Size<Pixels>>>,
}

// Reuse only the text measurement. Prepaint still runs so hit testing and
// selected ranges follow the new origin after a scroll or height change.
struct Piece {
    measured: Rc<Measured>,
    reuse: bool,
}

impl Element for Piece {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        if self.reuse
            && let Some(size) = self.measured.size.get()
        {
            let mut style = Style::default();
            style.size.width = size.width.into();
            style.size.height = size.height.into();
            return (w.request_layout(style, [], cx), ());
        }
        self.measured
            .text
            .borrow_mut()
            .request_layout(id, inspector, w, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.measured.size.set(Some(bounds.size));
        self.measured
            .text
            .borrow_mut()
            .prepaint(id, inspector, bounds, state, w, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        prepaint: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if bounds.intersects(&w.content_mask().bounds) {
            self.measured
                .text
                .borrow_mut()
                .paint(id, inspector, bounds, state, prepaint, w, cx);
        }
    }
}

// Keep a logical row together even if a cell wraps onto multiple lines.
// Coordinates address displayed UTF-8 bytes, including the tab/newline
// separators between cells, so drag, Ctrl+C and quote share one selection.
pub(super) fn hit(layout: &[Region], text: &str, pos: Point<Pixels>) -> Option<(usize, bool)> {
    let mut closest = None;
    let mut distance = f32::INFINITY;
    for row in layout.chunk_by(|a, b| a.row == b.row) {
        let mut dy = f32::INFINITY;
        let mut dx = f32::INFINITY;
        let mut nearest = None;
        for cell in row {
            let bounds = cell.layout.bounds();
            let vertical = (bounds.top() - pos.y)
                .max(pos.y - bounds.bottom())
                .max(px(0.));
            dy = dy.min(f32::from(vertical));
            let horizontal = (bounds.left() - pos.x)
                .max(pos.x - bounds.right())
                .max(px(0.));
            if f32::from(horizontal) < dx {
                dx = f32::from(horizontal);
                nearest = Some(cell);
            }
        }
        if dy < distance {
            distance = dy;
            closest = nearest;
            if distance == 0. {
                break;
            }
        }
    }
    let cell = closest?;
    // A streamed tail may have been replaced since the press.
    let slice = text.get(cell.range.clone())?;
    let byte = crate::selection::text_offset(&cell.layout, slice, pos);
    Some((cell.range.start + byte, cell.layout.bounds().contains(&pos)))
}

struct Layout<'a> {
    doc: &'a Document,
    palette: Palette,
    selected: Option<Range<usize>>,
    regions: Vec<Region>,
    row: usize,
    retain: bool,
    reusable: usize,
    previous: Option<Rc<[Region]>>,
}

impl Inline {
    fn highlight(self, palette: Palette) -> HighlightStyle {
        let mut style = HighlightStyle::default();
        match self {
            Self::Bold => style.font_weight = Some(gpui::FontWeight::BOLD),
            Self::Italic => style.font_style = Some(gpui::FontStyle::Italic),
            Self::Strike => {
                style.strikethrough = Some(gpui::StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            }
            Self::Link => style.color = Some(palette.accent.into()),
            Self::Code => {
                style.color = Some(palette.accent.into());
                style.background_color = Some(palette.surface.into());
            }
        }
        style
    }
}

impl Layout<'_> {
    fn piece(&mut self, range: &Range<usize>) -> Div {
        let doc = self.doc;
        let source = &doc.text[range.clone()];
        let cursor = doc.streaming && range.end == doc.text.len() && !doc.text.is_empty();
        if source.is_empty() && !cursor {
            return div();
        }
        if range.end <= self.reusable
            && let Some(previous) = self
                .previous
                .as_ref()
                .and_then(|old| old.get(self.regions.len()))
            && previous.range == *range
            && let Some(measured) = previous.measured.as_ref()
            && measured.size.get().is_some()
        {
            self.regions.push(Region {
                range: range.clone(),
                row: self.row,
                layout: previous.layout.clone(),
                measured: Some(measured.clone()),
            });
            return div().min_w_0().child(Piece {
                measured: measured.clone(),
                reuse: true,
            });
        }
        let display = if cursor {
            SharedString::from(format!("{source}▏"))
        } else if source.len() == doc.text.len() {
            doc.text.clone()
        } else {
            SharedString::from(source.to_owned())
        };
        let local = |span: &Range<usize>| {
            let start = span.start.max(range.start);
            let end = span.end.min(range.end);
            (start < end).then(|| start - range.start..end - range.start)
        };
        let first = doc.spans.partition_point(|(r, _)| r.end <= range.start);
        let mut styles: Vec<_> = doc.spans[first..]
            .iter()
            .take_while(|(r, _)| r.start < range.end)
            .filter_map(|(r, style)| Some((local(r)?, style.highlight(self.palette))))
            .collect();
        if cursor {
            styles.push((
                source.len()..display.len(),
                HighlightStyle {
                    color: Some(self.palette.accent.into()),
                    ..Default::default()
                },
            ));
        }
        let mut styled = StyledText::new(display);
        if let Some(selection) = self.selected.as_ref().and_then(local) {
            let mark = HighlightStyle {
                background_color: Some(self.palette.selection.into()),
                color: Some(self.palette.on_soft.into()),
                ..Default::default()
            };
            styled = styled.with_highlights(gpui::combine_highlights(
                styles.into_iter(),
                Some((selection, mark)),
            ));
        } else if !styles.is_empty() {
            styled = styled.with_highlights(styles);
        }
        let layout = styled.layout().clone();
        let measured;
        let body = div().min_w_0();
        let body = if self.retain {
            let value = Rc::new(Measured {
                text: RefCell::new(styled),
                size: Cell::new(None),
            });
            measured = Some(value.clone());
            body.child(Piece {
                measured: value,
                reuse: false,
            })
        } else {
            measured = None;
            body.child(styled)
        };
        self.regions.push(Region {
            range: range.clone(),
            layout,
            row: self.row,
            measured,
        });
        body
    }

    fn table(&mut self, widths: &[usize], rows: &[Vec<Range<usize>>]) -> Div {
        let units = widths.iter().sum::<usize>() as f32;
        let mut table = div()
            .w_full()
            .min_w(px(84. * widths.len() as f32))
            .border_t_1()
            .border_l_1()
            .border_color(self.palette.line);
        for (i, row) in rows.iter().enumerate() {
            self.row += 1;
            let mut band = div().w_full().flex().items_stretch().when(i == 0, |d| {
                d.bg(self.palette.surface).font_weight(gpui::FontWeight::SEMIBOLD)
            });
            for (col, &width) in widths.iter().enumerate() {
                let mut cell = div()
                    .w(gpui::relative(width as f32 / units))
                    .min_w_0()
                    .border_r_1()
                    .border_b_1()
                    .border_color(self.palette.line)
                    .px(px(12.))
                    .py(px(8.));
                if let Some(range) = row.get(col) {
                    cell = cell.child(self.piece(range));
                }
                band = band.child(cell);
            }
            table = table.child(band);
        }
        table
    }
}

impl Document {
    pub(super) fn render<T: scroll::Owner>(
        &self,
        selected: Option<Range<usize>>,
        viewport: &Viewport,
        palette: Palette,
        cx: &Context<T>,
    ) -> (Div, Rc<[Region]>) {
        let retain = self.text.len() >= 256 || self.blocks.len() >= 8;
        let mut previous = None;
        let mut reusable = 0;
        if (viewport.dragging || self.streaming)
            && retain
            && let Some(frame) = self.frame.borrow().as_ref()
            && frame.palette == palette
            && frame.scale == viewport.scale
            && frame.selection == selected
        {
            // Preserve the extent of distant turns without rebuilding their
            // Markdown trees. Overscan covers nearby text as the viewport grows.
            if viewport.dragging
                && !self.streaming
                && let Some(area) = frame.bounds.get()
                && (area.bottom() < px(-180.) || area.top() > viewport.height + px(180.))
            {
                let spacer = div()
                    .min_w_0()
                    .w(area.size.width)
                    .max_w_full()
                    .h(area.size.height);
                return (frame.track(spacer), Rc::default());
            }
            if frame.width == viewport.width {
                previous = Some(frame.regions.clone());
                reusable = frame.reusable;
            }
        }
        let mut layout = Layout {
            doc: self,
            palette,
            selected: selected.clone(),
            regions: Vec::with_capacity(previous.as_ref().map_or(self.blocks.len(), |v| v.len())),
            row: 0,
            retain,
            reusable,
            previous,
        };
        let mut body = if self.blocks.is_empty() {
            layout.piece(&(0..self.text.len()))
        } else {
            div().w_full().min_w_0()
        };
        let mut horizontal = self.horizontal.iter();
        for (i, block) in self.blocks.iter().enumerate() {
            layout.row += 1;
            match block {
                Block::Line(kind, range) => {
                    let line = layout.piece(range);
                    body = body.child(match kind {
                        Kind::Heading(level) => {
                            let size = [19.6, 16.8, 15.4, 14., 13., 12.][level - 1];
                            line.mt(px(16.))
                                .mb(px(8.))
                                .text_size(px(size))
                                .line_height(px(size * 1.55))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .when(*level == 1, |d| {
                                    d.pb(px(6.)).border_b_1().border_color(palette.line)
                                })
                        }
                        Kind::Quote => line
                            .my(px(10.))
                            .border_l_3()
                            .border_color(palette.divider)
                            .pl(px(14.))
                            .text_color(palette.muted),
                        Kind::Paragraph => line.my(px(3.)),
                        Kind::Item => line.my(px(2.)).pl(px(10.)),
                    });
                }
                Block::Rule => {
                    body = body.child(div().my(px(16.)).h(px(1.)).w_full().bg(palette.line));
                }
                Block::Code(range) => {
                    body = body.child(scroll::wide(
                        horizontal.next().unwrap(),
                        palette.muted,
                        cx,
                        div()
                            .id(("code", i))
                            .w_full()
                            .px(px(16.))
                            .py(px(14.))
                            .rounded(palette.radius)
                            .border_1()
                            .border_color(palette.line)
                            .bg(palette.surface)
                            .font_family("Consolas")
                            .text_size(px(12.6))
                            .line_height(px(21.4))
                            .whitespace_nowrap()
                            .flex()
                            .child(layout.piece(range).flex_none()),
                    ));
                }
                Block::Table { widths, rows } => {
                    body = body.child(scroll::wide(
                        horizontal.next().unwrap(),
                        palette.muted,
                        cx,
                        div()
                            .id(("table", i))
                            .w_full()
                            .child(layout.table(widths, rows)),
                    ));
                }
            }
        }
        let regions: Rc<[Region]> = layout.regions.into();
        if retain {
            let frame = Frame {
                palette,
                reusable: usize::MAX,
                width: viewport.width,
                scale: viewport.scale,
                selection: selected,
                regions: regions.clone(),
                bounds: Rc::default(),
            };
            body = frame.track(body);
            *self.frame.borrow_mut() = Some(frame);
        }
        (body, regions)
    }
}

use super::*;
use crate::answer::surface::LINE;
use blocks::Kind;

pub(super) struct Region {
    range: Range<usize>,
    layout: TextLayout,
    row: usize,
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
    let byte = offset(&cell.layout, slice, pos);
    Some((cell.range.start + byte, cell.layout.bounds().contains(&pos)))
}

struct Layout<'a> {
    doc: &'a Document,
    selected: Option<Range<usize>>,
    regions: Vec<Region>,
    row: usize,
}

impl Layout<'_> {
    fn piece(&mut self, range: &Range<usize>) -> Div {
        let doc = self.doc;
        let source = &doc.text[range.clone()];
        let cursor = doc.streaming && range.end == doc.text.len() && !doc.text.is_empty();
        if source.is_empty() && !cursor {
            return div();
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
            .filter_map(|(r, style)| Some((local(r)?, *style)))
            .collect();
        if cursor {
            styles.push((
                source.len()..display.len(),
                HighlightStyle {
                    color: Some(rgb(0x155fb0).into()),
                    ..Default::default()
                },
            ));
        }
        let mut styled = StyledText::new(display);
        if let Some(selection) = self.selected.as_ref().and_then(local) {
            let mark = HighlightStyle {
                background_color: Some(rgb(0xb6d9ff).into()),
                ..Default::default()
            };
            styled = styled.with_highlights(gpui::combine_highlights(
                styles.into_iter(),
                Some((selection, mark)),
            ));
        } else if !styles.is_empty() {
            styled = styled.with_highlights(styles);
        }
        self.regions.push(Region {
            range: range.clone(),
            layout: styled.layout().clone(),
            row: self.row,
        });
        div().min_w_0().child(styled)
    }

    fn table(&mut self, index: usize, widths: &[usize], rows: &[Vec<Range<usize>>]) -> Div {
        let units = widths.iter().sum::<usize>() as f32;
        let mut table = div()
            .w_full()
            .min_w(px(84. * widths.len() as f32))
            .border_t_1()
            .border_l_1()
            .border_color(rgb(LINE));
        for (i, row) in rows.iter().enumerate() {
            self.row += 1;
            let mut band = div().w_full().flex().items_stretch().when(i == 0, |d| {
                d.bg(rgb(0xf0f4f8)).font_weight(gpui::FontWeight::SEMIBOLD)
            });
            for (col, &width) in widths.iter().enumerate() {
                let mut cell = div()
                    .w(gpui::relative(width as f32 / units))
                    .min_w_0()
                    .border_r_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .px(px(12.))
                    .py(px(8.));
                if let Some(range) = row.get(col) {
                    cell = cell.child(self.piece(range));
                }
                band = band.child(cell);
            }
            table = table.child(band);
        }
        div().my(px(10.)).child(
            div()
                .id(("table", index))
                .w_full()
                .overflow_x_scroll()
                .child(table),
        )
    }
}

impl Document {
    pub(super) fn render(&self, selected: Option<Range<usize>>) -> (Div, Rc<[Region]>) {
        let mut layout = Layout {
            doc: self,
            selected,
            regions: Vec::new(),
            row: 0,
        };
        if self.blocks.is_empty() {
            let body = layout.piece(&(0..self.text.len()));
            return (body, layout.regions.into());
        }
        let mut body = div().w_full().min_w_0();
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
                                    d.pb(px(6.)).border_b_1().border_color(rgb(LINE))
                                })
                        }
                        Kind::Quote => line
                            .my(px(10.))
                            .border_l_3()
                            .border_color(rgb(0xc0d0df))
                            .pl(px(14.))
                            .text_color(rgb(0x647486)),
                        Kind::Paragraph => line.my(px(3.)),
                        Kind::Item => line.my(px(2.)).pl(px(10.)),
                    });
                }
                Block::Rule => {
                    body = body.child(div().my(px(16.)).h(px(1.)).w_full().bg(rgb(LINE)));
                }
                Block::Code(range) => {
                    body = body.child(
                        div()
                            .id(("code", i))
                            .w_full()
                            .my(px(10.))
                            .px(px(16.))
                            .py(px(14.))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(LINE))
                            .bg(rgb(0xf5f7fa))
                            .font_family("Consolas")
                            .text_size(px(12.6))
                            .line_height(px(21.4))
                            .whitespace_nowrap()
                            .overflow_x_scroll()
                            .flex()
                            .child(layout.piece(range).flex_none()),
                    );
                }
                Block::Table { widths, rows } => body = body.child(layout.table(i, widths, rows)),
            }
        }
        (body, layout.regions.into())
    }
}

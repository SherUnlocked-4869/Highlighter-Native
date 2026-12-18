use super::*;

#[derive(Clone, Copy)]
pub(super) enum Draw {
    Region,
    Replace(usize),
    Insert(usize),
}
#[derive(Clone, Copy)]
pub(super) enum Drag {
    Split,
    Box([u32; 2]),
    Shift([u32; 2], Rect),
}

pub(super) fn thumbnail(
    width: u32,
    height: u32,
    pixels: &[u8],
    r: Rect,
    edge: u32,
) -> Arc<RenderImage> {
    let (w, h) = dimensions(r);
    let scale =
        |n: u32| (u64::from(n) * u64::from(edge) / u64::from(w.max(h).max(edge))).max(1) as u32;
    let (dw, dh) = (scale(w), scale(h));
    let mut data = image::RgbaImage::new(dw, dh);
    let sample = |v: u32, n: u32, d: u32| ((2 * v + 1) * n) / (2 * d);
    for (x, y, pixel) in data.enumerate_pixels_mut() {
        let top = r[1] + sample(y, h, dh);
        let i = 4 * ((height - top - 1) * width + r[0] + sample(x, w, dw)) as usize;
        *pixel = image::Rgba([pixels[i], pixels[i + 1], pixels[i + 2], 255]);
    }
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}

fn contains([x, y, r, b]: Rect, [u, v]: [u32; 2]) -> bool {
    u >= x && u <= r && v >= y && v <= b
}
fn overlay(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

impl Document {
    pub(super) fn stop_draw(&mut self) {
        self.draw = None;
        self.drag = None;
        self.adjusting = None;
        self.draft = None;
    }
    pub(super) fn select(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.rows.iter().position(|row| row.id == id) else {
            return;
        };
        self.selected = Some(id);
        if self.region != self.rows[index].region {
            self.set_region(self.rows[index].region, cx);
        }
        self.show_result = true;
        self.list.scroll_to_reveal_item(index);
        cx.notify();
    }
    pub(super) fn draw_figure(
        &mut self,
        id: usize,
        action: Option<Draw>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows.iter().find(|row| row.id == id) else {
            return;
        };
        let (index, rect) = (row.region, row.rect);
        self.set_region(index, cx);
        self.selected = Some(id);
        self.show_result = false;
        if let Some(mode) = action {
            self.draw = Some(mode);
        } else if let Some(r) = rect {
            self.adjusting = Some(id);
            self.draft = Some(r);
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn commit_adjustment(&mut self, cx: &mut Context<Self>) {
        if let (Some(id), Some(r)) = (self.adjusting, self.draft) {
            let (w, h) = dimensions(r);
            if w < 4 || h < 4 {
                return;
            }
            self.change_figure(id, r, cx);
            self.stop_draw();
            self.select(id, cx);
        }
    }
    fn pixel_at(&self, p: Point<Pixels>) -> [u32; 2] {
        let b = self.image_bounds.get();
        let value = |d: Pixels, len: Pixels, n: u32| {
            ((f32::from(d) / f32::from(len).max(1.)).clamp(0., 1.) * n as f32).round() as u32
        };
        let (width, height) = dimensions(self.displayed);
        [
            self.displayed[0] + value(p.x - b.left(), b.size.width, width),
            self.displayed[1] + value(p.y - b.top(), b.size.height, height),
        ]
    }
    fn image_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        let p = self.pixel_at(e.position);
        if self.draw.is_some() {
            self.drag = Some(Drag::Box(p));
            self.draft = Some([p[0], p[1], p[0], p[1]]);
        } else if self.adjusting.is_some() || self.review {
            let Some(r) = self
                .draft
                .or_else(|| self.regions.get(self.region).map(|region| region.rect))
            else {
                return;
            };
            if self.review && r == self.full() {
                return;
            }
            let bounds = self.image_bounds.get();
            let (sw, sh) = dimensions(self.displayed);
            let close = |a: u32, b: u32, dim: u32, px: Pixels| {
                a.abs_diff(b) as f32 * f32::from(px) / dim as f32 <= 9.
            };
            for i in [0, 2] {
                for j in [1, 3] {
                    if close(r[i], p[0], sw, bounds.size.width)
                        && close(r[j], p[1], sh, bounds.size.height)
                    {
                        self.drag = Some(Drag::Box([r[2 - i], r[4 - j]]));
                        return;
                    }
                }
            }
            if contains(r, p) {
                self.drag = Some(Drag::Shift(p, r));
            }
        } else if let Some(index) = self
            .rows
            .iter()
            .rposition(|row| row.region == self.region && row.rect.is_some_and(|r| contains(r, p)))
        {
            let row = &self.rows[index];
            let id = row.id;
            let line = row.positions(cx).and_then(|map| {
                map.lines
                    .iter()
                    .find(|(r, _)| contains(*r, p))
                    .map(|(_, range)| range.clone())
            });
            self.select(id, cx);
            if let Some(range) = line {
                let field = self.ensure_editor(index, w, cx);
                self.list.remeasure_items(index..index + 1);
                field.update(cx, |field, cx| field.focus_range(range, w, cx));
            }
        }
        cx.notify();
    }
    fn update_drag(&mut self, p: Point<Pixels>, w: &Window) {
        let Some(drag) = self.drag else { return };
        let [x, y] = self.pixel_at(p);
        match drag {
            Drag::Split => {
                self.split =
                    (f32::from(p.x) / f32::from(w.viewport_size().width).max(1.)).clamp(0.30, 0.70)
            }
            Drag::Box([a, b]) => self.draft = Some([a.min(x), b.min(y), a.max(x), b.max(y)]),
            Drag::Shift(start, r) => {
                let mut out = r;
                for i in 0..2 {
                    let delta = ([x, y][i] as i32 - start[i] as i32).clamp(
                        self.displayed[i] as i32 - r[i] as i32,
                        self.displayed[i + 2] as i32 - r[i + 2] as i32,
                    );
                    out[i] = (r[i] as i32 + delta) as u32;
                    out[i + 2] = (r[i + 2] as i32 + delta) as u32;
                }
                self.draft = Some(out);
            }
        }
    }
    pub(super) fn moved(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() && e.dragging() {
            self.update_drag(e.position, w);
            cx.notify();
        }
    }
    pub(super) fn up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_none() {
            return;
        }
        self.update_drag(e.position, w);
        if matches!(self.drag.take(), Some(Drag::Split)) {
            cx.notify();
            return;
        }
        let Some(r) = self.draft else { return };
        let (width, height) = dimensions(r);
        cx.notify();
        if self.review {
            self.draft = None;
            let new = self.draw.take().is_some();
            let image = &self.sources[self.source];
            if width < 8 || height < 8 || width * 100 < image.width || height * 100 < image.height {
                self.status = "选区太小，请重新框选".into();
                return;
            }
            let next = Region {
                source: self.source,
                rect: r,
            };
            if self
                .regions
                .iter()
                .enumerate()
                .any(|(i, region)| (new || i != self.region) && *region == next)
            {
                self.status = "该源图已有相同选区".into();
                return;
            }
            self.status.clear();
            if new && self.regions.len() < MAX_REGIONS {
                self.region = self.regions.len();
                self.regions.push(next);
                self.scroll.scroll_to_bottom();
                self.show_result = true;
            } else if !new && let Some(region) = self.regions.get_mut(self.region) {
                *region = next;
            }
            return;
        }
        if self.adjusting.is_some() {
            return;
        }
        self.draft = None;
        let mode = self.draw.take();
        if width < 4 || height < 4 {
            return;
        }
        match mode {
            Some(Draw::Replace(id)) => {
                self.change_figure(id, r, cx);
                self.select(id, cx);
            }
            Some(Draw::Insert(id)) => {
                if let Some(index) = self.rows.iter().position(|row| row.id == id) {
                    self.insert_block(
                        index + 1,
                        self.region,
                        Block {
                            kind: Kind::Figure,
                            level: 2,
                            inline: false,
                            text: String::new(),
                            rect: Some(r),
                        },
                    );
                    self.list.splice(index + 1..index + 1, 1);
                    self.select(self.rows[index + 1].id, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn splitter(&self, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("document-splitter")
            .track_focus(&self.divider)
            .flex_none()
            .w(px(6.))
            .h_full()
            .bg(rgb(0xffffff))
            .border_l_1()
            .border_color(rgb(LINE))
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .hover(|d| d.bg(rgb(0xdceafa)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, w, cx| {
                    this.drag = Some(Drag::Split);
                    w.focus(&this.divider, cx);
                }),
            )
    }
    pub(super) fn source_pane(&self, extent: f32, available: f32, cx: &mut Context<Self>) -> Div {
        let (width, height) = dimensions(self.displayed);
        let scale = ((extent - 28.) / width as f32)
            .min((available - 64.) / height as f32)
            .clamp(0.00001, 1.);
        let (dw, dh) = (width as f32 * scale, height as f32 * scale);
        let bounds = self.image_bounds.clone();
        let mut source = div()
            .relative()
            .w(px(dw))
            .h(px(dh))
            .flex_none()
            .shadow_md()
            .when(self.draw.is_some(), |d| {
                d.cursor(gpui::CursorStyle::Crosshair)
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::image_down))
            .child(
                gpui::canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(gpui::img(self.display.clone()).size_full());
        let geometry = |r: Rect| {
            let (w, h) = dimensions(r);
            [
                (r[0] - self.displayed[0]) as f32 * scale,
                (r[1] - self.displayed[1]) as f32 * scale,
                w as f32 * scale,
                h as f32 * scale,
            ]
        };
        if !self.review {
            for (n, row) in self.rows.iter().enumerate() {
                if self.region != row.region || self.adjusting == Some(row.id) {
                    continue;
                }
                let Some(rect) = row.rect else { continue };
                let [x, y, r, b] = geometry(rect);
                let color = if self.selected == Some(row.id) {
                    0x248056
                } else if row.kind == Kind::Figure {
                    PRIMARY
                } else {
                    0x79879b
                };
                if self.selected == Some(row.id)
                    && let Some(map) = row.positions(cx)
                    && let Some(editor) = &row.editor
                {
                    let selection = editor.read(cx).selection_bytes();
                    // Preserve one editable paragraph. Highlight only the
                    // original lines covered by its caret or selection.
                    for (area, _) in map
                        .lines
                        .iter()
                        .filter(|(_, range)| {
                            if selection.is_empty() {
                                (range.start..=range.end).contains(&selection.start)
                            } else {
                                range.start < selection.end && selection.start < range.end
                            }
                        })
                        .take(128)
                    {
                        let [left, top, width, height] = geometry(*area);
                        source = source
                            .child(overlay(left, top, width, height).bg(gpui::rgba(0x55ae8040)));
                    }
                }
                source = source.child(
                    overlay(x, y, r, b)
                        .border_color(gpui::rgb(color))
                        .border_1()
                        .when(self.draw.is_none(), |d| d.cursor_pointer())
                        .when(
                            row.kind == Kind::Figure || self.selected == Some(row.id),
                            |d| d.border_2().bg(gpui::rgba(0xe5a44c16)),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(if y > 15. { -15. } else { 0. }))
                                .left_0()
                                .px(px(4.))
                                .h(px(15.))
                                .bg(gpui::rgb(color))
                                .text_size(px(10.))
                                .text_color(gpui::rgb(0xffffff))
                                .child((n + 1).to_string()),
                        ),
                );
            }
        }
        let visible = self.draft.or_else(|| {
            self.regions
                .get(self.region)
                .map(|region| region.rect)
                .filter(|r| self.review && *r != self.full())
        });
        if let Some(r) = visible {
            let [x, y, width, height] = geometry(r);
            let mut frame = overlay(x, y, width, height)
                .border_2()
                .border_color(gpui::rgb(if self.review { PRIMARY } else { 0x248056 }))
                .bg(gpui::rgba(0x55ae8018));
            if self.draw.is_none() {
                frame = frame.cursor(gpui::CursorStyle::OpenHand);
                for dx in [0., width] {
                    for dy in [0., height] {
                        frame = frame.child(
                            overlay(dx - 5., dy - 5., 10., 10.)
                                .border_1()
                                .border_color(gpui::rgb(PRIMARY))
                                .bg(gpui::rgb(0xffffff)),
                        );
                    }
                }
            }
            source = source.child(frame);
            if self.adjusting.is_some() {
                source = source.child(
                    overlay(
                        x.min((dw - 185.).max(0.)),
                        (y + height + 6.).min((available - 84.).max(0.)),
                        185.,
                        25.,
                    )
                    .flex()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        button("apply-rect", "应用（Enter）", true)
                            .on_click(cx.listener(|this, _, _, cx| this.commit_adjustment(cx))),
                    )
                    .child(
                        button("cancel-rect", "取消（Esc）", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.stop_draw();
                                cx.notify();
                            },
                        )),
                    ),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(extent))
            .h_full()
            .overflow_hidden()
            .child(
                pane_head()
                    .when(!self.review || self.sources.len() == 1, |d| {
                        d.child(tr("源图"))
                    })
                    .when(
                        if self.review {
                            self.sources.len() > 1
                        } else {
                            self.regions.len() > 1
                        },
                        |d| d.child(self.source_picker(cx)),
                    )
                    .child(div().flex_1())
                    .child(format!("{width} × {height} px")),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.))
                    .bg(rgb(PAPER))
                    .flex()
                    .justify_center()
                    .child(source),
            )
    }
}

use super::*;
use gpui::{Bounds, Pixels, Point, point, size};
use std::{cell::Cell, rc::Rc};

fn hit(
    rect: Bounds<Pixels>,
    at: Point<Pixels>,
    dims: (u32, u32),
    slots: impl Iterator<Item = [usize; 4]>,
) -> Option<usize> {
    if rect.size.width <= px(0.) || rect.size.height <= px(0.) || !rect.contains(&at) {
        return None;
    }
    let x = f32::from(at.x - rect.left()) / f32::from(rect.size.width) * dims.0 as f32;
    let y = f32::from(at.y - rect.top()) / f32::from(rect.size.height) * dims.1 as f32;
    slots.enumerate().find_map(|(i, [l, t, w, h])| {
        (x >= l as f32 && x < (l + w) as f32 && y >= t as f32 && y < (t + h) as f32).then_some(i)
    })
}

impl Gallery {
    fn sheet_image(
        &self,
        review: &Review,
        rendered: &Rendered,
        dpi: f32,
        cx: &Context<Self>,
    ) -> Div {
        let dims = rendered.plan.size();
        let image = rendered.image.clone();
        let ticket = review.ticket.clone();
        if let Some(i) = review.detail {
            // Show the clipped slot at one output pixel per physical pixel.
            // Keep the list in place, and never decode another source PNG.
            let [x, y, w, h] = rendered.plan.places()[i].slot;
            let detail = div()
                .flex_none()
                .relative()
                .overflow_hidden()
                .w(px(w as f32 / dpi))
                .h(px(h as f32 / dpi))
                .child(
                    gpui::img(image)
                        .absolute()
                        .left(px(-(x as f32) / dpi))
                        .top(px(-(y as f32) / dpi))
                        .w(px(dims.0 as f32 / dpi))
                        .h(px(dims.1 as f32 / dpi))
                        .object_fit(gpui::ObjectFit::Fill),
                );
            return div().size_full().child(
                div()
                    .id(("sheet-zoom", i))
                    .size_full()
                    .overflow_scroll()
                    .flex()
                    .cursor_pointer()
                    .child(
                        div()
                            .min_w(gpui::relative(1.))
                            .min_h(gpui::relative(1.))
                            .flex_none()
                            .w(px(w as f32 / dpi))
                            .h(px(h as f32 / dpi))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(detail),
                    )
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if this.sheet.as_ref().is_some_and(|r| {
                            r.detail == Some(i)
                                && current_click(e.click_count(), &ticket, &r.ticket)
                        }) {
                            this.leave_sheet(w, cx);
                        }
                    })),
            );
        }
        let rect = Rc::new(Cell::new(Bounds::default()));
        let measured = rect.clone();
        let canvas = gpui::canvas(
            move |bounds, _, _| {
                let scale = (f32::from(bounds.size.width) / dims.0 as f32)
                    .min(f32::from(bounds.size.height) / dims.1 as f32);
                let extent = size(px(dims.0 as f32 * scale), px(dims.1 as f32 * scale));
                let visible = Bounds::new(
                    bounds.center() - point(extent.width / 2., extent.height / 2.),
                    extent,
                );
                measured.set(visible);
                visible
            },
            move |_, visible, w, _| {
                let _ = w.paint_image(visible, visible, Default::default(), image, 0, false);
            },
        )
        .size_full();
        div().size_full().child(
            div()
                .id("sheet-preview")
                .debug_selector(|| "sheet-preview".into())
                .size_full()
                .cursor_pointer()
                .child(canvas)
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                    if this.busy {
                        return;
                    }
                    if let Some(review) = &mut this.sheet
                        && review.detail.is_none()
                        && current_click(e.click_count(), &ticket, &review.ticket)
                        && let Some(rendered) = &review.preview
                    {
                        review.detail = hit(
                            rect.get(),
                            e.position(),
                            dims,
                            rendered.plan.places().iter().map(|p| p.slot),
                        );
                        cx.notify();
                    }
                })),
        )
    }

    pub(in crate::home::shots) fn sheet_panel(&self, w: &Window, cx: &Context<Self>) -> Div {
        let review = self.sheet.as_ref().unwrap();
        let t = general::colors();
        let save_ticket = review.ticket.clone();
        let back_ticket = review.ticket.clone();
        let detail = review.detail;
        let n = review.rows.len();
        let ready = !self.busy;
        let preview = review.preview.as_ref();
        let can_save = ready
            && preview.is_some()
            && review
                .rows
                .iter()
                .all(|r| !r.field.read(cx).composing() && r.field.read(cx).query() == r.text);
        let button =
            |id: &'static str, i: usize, title: &'static str, op: Step, on: bool, active: bool| {
                let ticket = review.ticket.clone();
                action_button((id, i), title.into(), active, ready && on)
                    .h(px(27.))
                    .px(px(7.))
                    .text_size(px(12.))
                    .when(ready && on, |d| {
                        d.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                            if this
                                .sheet
                                .as_ref()
                                .is_some_and(|r| current_click(e.click_count(), &ticket, &r.ticket))
                            {
                                // Retry vanishes. A remove button can vanish,
                                // become disabled or refer to another image.
                                if matches!(op, Step::Remove(_) | Step::Retry) {
                                    w.focus(&this.focus, cx);
                                }
                                this.sheet_step(op, cx);
                            }
                        }))
                    })
            };
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().child(pick("拼成一张", "Combine images", "拼成一張")));
        for (cols, label) in [
            (1, pick("单列", "1 column", "單欄")),
            (2, pick("双列", "2 columns", "雙欄")),
            (3, pick("网格", "Grid", "網格")),
        ] {
            controls = controls.child(button(
                "sheet-columns",
                cols,
                label,
                Step::Columns(cols),
                n >= cols,
                review.columns == cols,
            ));
        }
        controls = controls.child(button(
            "sheet-labels",
            0,
            pick("编号", "Numbers", "編號"),
            Step::Numbers,
            true,
            review.numbered,
        ));
        let mut rows = div()
            .id("sheet-cells")
            .w(px(320.))
            .max_w(gpui::relative(0.55))
            .h_full()
            .flex_none()
            .overflow_y_scroll();
        let mut tiny = false;
        for (i, row) in review.rows.iter().enumerate() {
            let bad = review.invalid == Some(i);
            let item = &row.item;
            let scale = preview
                .map(|r| {
                    let p = r.plan.places()[i];
                    let fraction = (p.width as f64 / item.width as f64)
                        .min(p.height as f64 / item.height as f64);
                    tiny |= fraction < 0.25 || p.width.max(p.height) > 8 * p.width.min(p.height);
                    format!(" · {:.1}%", 100. * fraction)
                })
                .unwrap_or_default();
            let desc = format!(
                "{} · v{} · {} × {}{scale}",
                i + 1,
                item.version,
                item.width,
                item.height
            );
            rows = rows.child(
                div()
                    .rounded(general::edge(6.))
                    .px_2()
                    .py_1()
                    .mb_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(gpui::rgb(if bad { t.danger_soft } else { t.surface }))
                    .border_1()
                    .border_color(gpui::rgb(if bad { t.danger } else { t.divider }))
                    .child(
                        note(desc)
                            .text_ellipsis()
                            .when(bad, |d| d.text_color(gpui::rgb(t.danger))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(note(item.date.clone()).text_ellipsis()),
                            )
                            .child(button("sheet-up", i, tr("上移"), Step::Up(i), i > 0, false))
                            .child(button(
                                "sheet-down",
                                i,
                                tr("下移"),
                                Step::Down(i),
                                i + 1 < n,
                                false,
                            ))
                            .child(button(
                                "sheet-remove",
                                i,
                                tr("移除"),
                                Step::Remove(i),
                                n > 1,
                                false,
                            )),
                    )
                    .when(ready, |d| d.child(row.field.clone()))
                    .when(!ready, |d| d.child(note(row.text.clone()).text_ellipsis())),
            );
        }
        let mut stage = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(general::edge(6.))
            .overflow_hidden()
            .bg(gpui::rgb(t.rail))
            .flex()
            .items_center()
            .justify_center();
        if let Some(rendered) = preview {
            stage = stage.child(self.sheet_image(review, rendered, w.scale_factor(), cx));
        } else if review.worker.is_some() {
            stage = stage.child(note(pick(
                "正在生成拼图…",
                "Preparing sheet…",
                "正在產生拼圖…",
            )));
        } else if n >= 2 {
            stage = stage.child(button(
                "sheet-retry",
                0,
                tr("重试"),
                Step::Retry,
                true,
                false,
            ));
        }
        let mut bar = div().flex().flex_wrap().items_center().gap_2();
        if let Some(r) = preview {
            let (width, height) = r.plan.size();
            bar = bar.child(note(format!("{width} × {height} px")));
            bar = if let Some(i) = review.detail {
                bar.child(note(tr_format!(
                    "第 {} 格 · 100%",
                    "Cell {} · 100%",
                    "第 {} 格 · 100%",
                    i + 1
                )))
            } else {
                bar.child(note(pick(
                    "点一格核对细节",
                    "Click a cell to inspect",
                    "點一格核對細節",
                )))
            };
        }
        bar = bar
            .child(div().flex_1())
            .child(
                action_button(
                    "sheet-back",
                    if review.detail.is_some() {
                        pick("返回全图", "Full sheet", "返回全圖")
                    } else {
                        tr("返回")
                    }
                    .into(),
                    false,
                    ready,
                )
                .when(ready, |b| {
                    // A second click at the same coordinates can now hit
                    // the outer Back button, discarding every unsaved row.
                    b.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if this.sheet.as_ref().is_some_and(|r| {
                            r.detail == detail
                                && current_click(e.click_count(), &back_ticket, &r.ticket)
                        }) {
                            this.leave_sheet(w, cx);
                        }
                    }))
                }),
            )
            .child(
                action_button(
                    "sheet-save",
                    pick("导出 PNG", "Export PNG", "匯出 PNG").into(),
                    true,
                    can_save,
                )
                .when(can_save, |b| {
                    b.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if this.sheet.as_ref().is_some_and(|r| {
                            current_click(e.click_count(), &save_ticket, &r.ticket)
                        }) {
                            this.write_sheet(w, cx);
                        }
                    }))
                }),
            );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(controls)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap_2()
                    .child(rows)
                    .child(stage),
            )
            .when(tiny, |d| {
                d.child(
                    note(pick(
                        "部分截图缩得较小，建议分开发送或改用 PDF。",
                        "Some images are very small. Send separately or use PDF.",
                        "部分截圖縮得較小，建議分開傳送或改用 PDF。",
                    ))
                    .text_color(gpui::rgb(t.warning)),
                )
            })
            .when(!self.message.is_empty(), |d| {
                d.child(note(self.message.clone()).text_color(gpui::rgb(t.warning)))
            })
            .child(bar)
    }
}

#[test]
fn fitted_hit_rejects_outer_blank_margins_and_inter_cell_gaps() {
    let rect = Bounds::new(point(px(31.), px(55.)), size(px(200.), px(100.)));
    let at = |x, y| {
        hit(
            rect,
            point(px(x), px(y)),
            (400, 200),
            [[20, 20, 170, 160], [210, 20, 170, 160]].into_iter(),
        )
    };
    assert_eq!(at(0., 50.), None);
    assert_eq!(at(41., 65.), Some(0));
    assert_eq!(at(130., 80.), None);
    assert_eq!(at(189., 90.), Some(1));
    assert_eq!(at(221., 90.), None);
}

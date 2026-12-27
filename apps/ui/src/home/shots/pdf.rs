//! Frozen page list. Changes here affect neither the catalog nor its selection.
use super::*;
use gallery::{PDF_LIMIT, PDF_VOLUME};
use platform_win::tr_format;
mod width;
const GROUP: usize = 6;

struct Page {
    item: Item,
    available: bool,
}
pub(super) struct Review {
    pages: Vec<Page>,
    start: usize,
    images: HashMap<u64, Tile>,
    loading: Option<gpui::Task<()>>,
    offer_width: bool,
    width: Option<width::State>,
}

#[derive(Clone, Copy)]
enum Step {
    Move(usize, isize),
    Omit(usize),
    RemoveMissing,
    Group(isize),
}

fn reorder<T>(pages: &mut [T], i: usize, by: isize) -> Option<usize> {
    let other = i.checked_add_signed(by)?;
    if i >= pages.len() || other >= pages.len() {
        return None;
    }
    pages.swap(i, other);
    Some(other / GROUP * GROUP)
}

impl Review {
    fn change(&mut self, step: Step) {
        match step {
            Step::Move(i, by) => {
                if let Some(start) = reorder(&mut self.pages, i, by) {
                    self.start = start;
                }
            }
            Step::Omit(i) if i < self.pages.len() => {
                self.pages.remove(i);
            }
            Step::RemoveMissing => self.pages.retain(|p| p.available),
            Step::Group(n) => self.start = self.start.saturating_add_signed(n * GROUP as isize),
            _ => {}
        }
        self.start = self
            .start
            .min(self.pages.len().saturating_sub(1) / GROUP * GROUP);
    }

    fn release(&mut self, cx: &mut App) {
        if let Some(state) = self.width.take() {
            state.release(cx);
        }
        self.loading = None;
        for (_, image) in self.images.drain() {
            cx.drop_image(image, None);
        }
    }
}

impl Gallery {
    pub(super) fn export_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.loading
            || self.departing.is_some()
            || self.review_active()
            || self.selected.is_empty()
        {
            return;
        }
        if self.selected.len() > PDF_LIMIT {
            self.message = "单次最多处理 500 项历史记录".into();
            cx.notify();
            return;
        }
        let items = self.picked();
        if items.len() != self.selected.len() {
            self.message = "有截图已变化、缺失或损坏，请核对页序".into();
            cx.notify();
            return;
        }
        self.thumbs.pause();
        self.message.clear();
        self.busy = true;
        w.focus(&self.focus, cx);
        cx.spawn(async move |this, cx| {
            let pages: Vec<Page> = cx
                .background_spawn(async move {
                    items
                        .into_iter()
                        .map(|item| Page {
                            available: item.original().is_some(),
                            item,
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.pdf = Some(Review {
                    offer_width: pages.len() == 1 && gallery::WidthPages::eligible(&pages[0].item),
                    width: None,
                    pages,
                    start: 0,
                    images: Default::default(),
                    loading: None,
                });
                this.pdf_step(Step::Group(0), cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn leave_pdf(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.release_pdf(cx);
        self.message.clear();
        cx.notify();
    }

    pub(super) fn release_pdf(&mut self, cx: &mut App) {
        if let Some(mut review) = self.pdf.take() {
            review.release(cx);
        }
    }

    fn pdf_step(&mut self, step: Step, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(review) = self.pdf.as_mut() else {
            return;
        };
        review.change(step);
        if review.pages.is_empty() {
            self.leave_pdf(cx);
            return;
        }
        review.release(cx);
        let items = review
            .pages
            .iter()
            .skip(review.start)
            .take(GROUP)
            .filter(|p| p.available)
            .map(|p| p.item.clone())
            .collect::<Vec<_>>();
        review.loading = Some(cx.spawn(async move |this, cx| {
            let small = cx
                .background_spawn(async move {
                    items
                        .iter()
                        .filter_map(|item| {
                            Some((
                                item.thumbnail_token(),
                                thumbnails::card_image(item.thumbnail()?)?,
                            ))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(review) = this.pdf.as_mut() {
                    review
                        .images
                        .extend(small.into_iter().map(|(key, image)| (key, tile(image))));
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn write_pdf(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(review) = &self.pdf else { return };
        if review.width.is_some()
            || review.pages.is_empty()
            || review.pages.iter().any(|p| !p.available)
        {
            return;
        }
        let Some(owner) = handle(w).map(|hwnd| hwnd as isize) else {
            return;
        };
        // Keep this tied to how the review started. A batch can also have
        // just one page left after removing pages or retrying a volume.
        let whole = review.offer_width;
        let items: Vec<_> = review.pages.iter().map(|p| p.item.clone()).collect();
        self.busy = true;
        self.message = tr("正在导出 PDF…").into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if whole && let [item] = items.as_slice() {
                        item.export_whole_pdf(owner)
                    } else {
                        gallery::export_pdf(owner, items)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(None) => this.message.clear(),
                    Ok(Some(n)) => {
                        this.leave_pdf(cx);
                        this.message = tr_format!(
                            "已导出 {n} 页 PDF，共 {} 卷",
                            "Exported {n} PDF pages in {} file(s)",
                            "已匯出 {n} 頁 PDF，共 {} 卷",
                            n.div_ceil(PDF_VOLUME)
                        );
                    }
                    Err(error) => {
                        if let Some(review) = &mut this.pdf {
                            if let Some(index) = error.invalid
                                && let Some(page) = review.pages.get_mut(index)
                            {
                                page.available = false;
                            }
                            review.pages.drain(..error.written);
                            review.start = error
                                .invalid
                                .unwrap_or_default()
                                .saturating_sub(error.written)
                                / GROUP
                                * GROUP;
                            this.pdf_step(Step::Group(0), cx);
                        }
                        this.message = if error.written == 0 {
                            tr(error.reason).to_owned()
                        } else {
                            tr_format!(
                                "已保存前 {} 页，列表只保留剩余页。{}",
                                "First {} pages saved. Only remaining pages shown. {}",
                                "已儲存前 {} 頁，清單僅保留剩餘頁。{}",
                                error.written,
                                tr(error.reason)
                            )
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn pdf_panel(&self, cx: &Context<Self>) -> Div {
        let review = self.pdf.as_ref().unwrap();
        if let Some(state) = &review.width {
            return self.pages_panel(state, cx);
        }
        let n = review.pages.len();
        let missing = review.pages.iter().filter(|p| !p.available).count();
        let group = review.start / GROUP + 1;
        let volumes = n.div_ceil(PDF_VOLUME);
        let ready = !self.busy;
        let step = |id: &'static str, i: usize, title: &'static str, op: Step, on: bool| {
            action_button((id, i), tr(title).into(), false, ready && on)
                .h(px(28.))
                .px(px(8.))
                .text_size(px(12.))
                .when(ready && on, |v| {
                    v.on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                        if e.click_count() <= 1 || matches!(op, Step::Group(_)) {
                            this.pdf_step(op, cx);
                        }
                    }))
                })
        };
        let mut rows = div().id("pdf-pages").flex_1().min_h_0().overflow_y_scroll();
        for (i, p) in review
            .pages
            .iter()
            .enumerate()
            .skip(review.start)
            .take(GROUP)
        {
            let item = &p.item;
            let image = review.images.get(&item.thumbnail_token());
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .mb_1()
                    .rounded_lg()
                    .bg(rgb(0xffffff))
                    .child(div().w(px(34.)).child((i + 1).to_string()))
                    .child(
                        div()
                            .w(px(74.))
                            .h(px(44.))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0xeaf0f6))
                            .when_some(image, |d, t| {
                                d.child(
                                    gpui::img(t.clone())
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Contain),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(note(item.date.clone()).text_ellipsis())
                            .child(if p.available {
                                note(format!(
                                    "{} × {} · v{}",
                                    item.width, item.height, item.version
                                ))
                            } else {
                                note("缺失、变化或损坏").text_color(rgb(0xb42318))
                            }),
                    )
                    .child(step("pdf-up", i, "上移", Step::Move(i, -1), i > 0))
                    .child(step("pdf-down", i, "下移", Step::Move(i, 1), i + 1 < n))
                    .child(step("pdf-omit", i, "移除", Step::Omit(i), true)),
            );
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(div().flex_1().child(tr("核对 PDF 页序")))
                    .child(note(tr_format!(
                        "{n} 页 · {volumes} 卷 · 不可用 {missing} 页",
                        "{n} pages · {volumes} file(s) · {missing} unavailable",
                        "{n} 頁 · {volumes} 卷 · 無法使用 {missing} 頁"
                    )))
                    .when(missing > 0, |d| {
                        d.child(step(
                            "pdf-missing",
                            0,
                            "移除不可用项",
                            Step::RemoveMissing,
                            true,
                        ))
                    }),
            )
            .when(review.offer_width && review.pages[0].available, |d| {
                d.child(self.pages_offer(&review.pages[0].item, cx))
            })
            .child(note(if volumes > 1 {
                "超过 50 页将分卷，文件名会追加 -01、-02 等序号。分卷不会覆盖已有文件。"
            } else {
                "移除只影响本次 PDF，截图历史会保留。"
            }))
            .child(rows)
            .when(!self.message.is_empty(), |d| {
                d.child(note(self.message.clone()).text_color(rgb(0xab5500)))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        action_button("pdf-back", tr("返回").into(), false, ready)
                            .when(ready, |v| {
                                v.on_click(cx.listener(|this, _, _, cx| this.leave_pdf(cx)))
                            }),
                    )
                    .when(n > GROUP, |d| {
                        d.child(step("pdf-prev", 0, "上一组", Step::Group(-1), group > 1))
                            .child(note(format!("{group} / {}", n.div_ceil(GROUP))))
                            .child(step(
                                "pdf-next",
                                0,
                                "下一组",
                                Step::Group(1),
                                group * GROUP < n,
                            ))
                    })
                    .child(div().flex_1())
                    .child(
                        action_button(
                            "pdf-write",
                            tr(if volumes > 1 {
                                "确认分卷导出"
                            } else {
                                "导出 PDF"
                            })
                            .into(),
                            true,
                            ready && missing == 0,
                        )
                        .when(ready && missing == 0, |v| {
                            v.on_click(cx.listener(|this, e: &gpui::ClickEvent, w, cx| {
                                if e.click_count() <= 1 {
                                    this.write_pdf(w, cx);
                                }
                            }))
                        }),
                    ),
            )
    }
}

#[test]
fn review_reordering_moves_across_groups_without_changing_others() {
    let mut pages = [1, 2, 3, 4, 5, 6, 7];
    assert_eq!(reorder(&mut pages, 0, -1), None);
    assert_eq!(reorder(&mut pages, 5, 1), Some(6));
    assert_eq!(pages, [1, 2, 3, 4, 5, 7, 6]);
    assert_eq!(reorder(&mut pages, 6, -1), Some(0));
    assert_eq!(pages, [1, 2, 3, 4, 5, 6, 7]);
}

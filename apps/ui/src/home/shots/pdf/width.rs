//! One portrait roll. Only the band surrounding the current seam is retained.
use super::*;
use gallery::WidthPages;
#[cfg(all(test, todo_view_tests))]
mod fixture;
#[cfg(all(test, todo_view_tests))]
use fixture::{pixels, scan};
use gpui::{Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, point, size};
use platform_win::locale::pick;
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) struct State {
    token: Arc<AtomicBool>,
    plan: Option<WidthPages>,
    cut: usize,
    band: Option<Band>,
    drag: Option<u32>,
}
struct Band {
    top: u32,
    height: u32,
    tile: Tile,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}
impl State {
    // A one-row adjustment often reuses the same band. The reviewed cuts
    // have still changed, so a save event for the previous render is stale.
    fn renew_cut(&mut self) -> Arc<AtomicBool> {
        self.drag = None;
        self.token.store(true, Ordering::Release);
        self.token = Arc::default();
        self.token.clone()
    }

    pub(super) fn release(mut self, cx: &mut App) {
        self.token.store(true, Ordering::Relaxed);
        self.release_band(cx);
    }

    fn release_band(&mut self, cx: &mut App) {
        self.drag = None;
        if let Some(band) = self.band.take() {
            cx.drop_image(band.tile, None);
        }
    }

    fn sample(&self, y: Pixels) -> Option<u32> {
        let band = self.band.as_ref()?;
        let area = band.bounds.get();
        let t = relative_row(
            f32::from(y - area.top()),
            f32::from(area.size.height),
            band.height,
        )?;
        self.plan.as_ref()?.limit_cut(self.cut, band.top + t)
    }
}

fn relative_row(y: f32, height: f32, rows: u32) -> Option<u32> {
    if height <= 0. || !y.is_finite() || !height.is_finite() {
        return None;
    }
    Some(((y / height).clamp(0., 1.) * rows as f32).round() as u32)
}

#[cfg(not(all(test, todo_view_tests)))]
fn scan(item: Item, stop: &AtomicBool) -> Result<WidthPages, &'static str> {
    WidthPages::scan(item, || stop.load(Ordering::Relaxed))
}

#[cfg(not(all(test, todo_view_tests)))]
fn pixels(item: &Item, top: u32, height: u32, stop: &AtomicBool) -> Option<Vec<u8>> {
    item.preview_region(0, top, item.width, height, || stop.load(Ordering::Relaxed))
}

impl Gallery {
    pub(super) fn pages_offer(&self, item: &Item, cx: &Context<Self>) -> Div {
        let ok = WidthPages::within_limit(item) && !self.busy;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(note(pick(
                "当前为整图一页",
                "Whole image on one page",
                "目前為整圖一頁",
            )))
            .child(
                action_button(
                    "pdf-paginate",
                    pick("按宽分页…", "Fit width across pages…", "按寬分頁…").into(),
                    false,
                    ok,
                )
                .when(ok, |b| {
                    b.on_click(cx.listener(|this, e: &gpui::ClickEvent, w, cx| {
                        if e.click_count() <= 1 {
                            w.focus(&this.focus, cx);
                            this.start_width(cx);
                        }
                    }))
                }),
            )
            .when(!WidthPages::within_limit(item), |d| {
                d.child(note(pick(
                    "按宽超过 50 页，可先拆图。",
                    "Over 50 pages at full width. Split the image first.",
                    "按寬超過 50 頁，可先拆圖。",
                )))
            })
    }

    fn width_edit(&mut self) -> Option<&mut State> {
        self.pdf.as_mut()?.width.as_mut()
    }
    pub(in crate::home::shots) fn cancel_cut_drag(&mut self, cx: &mut Context<Self>) {
        if self.width_edit().and_then(|s| s.drag.take()).is_some() {
            cx.notify();
        }
    }
    fn stop_width(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(state) = self.pdf.as_mut().and_then(|p| p.width.take()) {
            state.release(cx);
            self.message.clear();
            cx.notify();
        }
    }

    fn start_width(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self
            .pdf
            .as_mut()
            .filter(|r| r.offer_width && r.width.is_none() && r.pages.len() == 1)
        else {
            return;
        };
        if self.busy {
            return;
        }
        let item = review.pages[0].item.clone();
        let token = Arc::new(AtomicBool::new(false));
        review.width = Some(State {
            token: token.clone(),
            plan: None,
            cut: 0,
            band: None,
            drag: None,
        });
        self.message.clear();
        cx.spawn(async move |this, cx| {
            let stop = token.clone();
            let result = cx.background_spawn(async move { scan(item, &stop) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.width_edit().filter(|s| Arc::ptr_eq(&s.token, &token))
                else {
                    return;
                };
                match result {
                    Ok(plan) => {
                        state.plan = Some(plan);
                        this.width_band(cx);
                    }
                    Err(e) => {
                        this.stop_width(cx);
                        this.message = tr(e).into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn width_band(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.width_edit() else {
            return;
        };
        let Some(plan) = &state.plan else { return };
        let item = plan.item().clone();
        let line = plan.ends()[state.cut];
        let height = (item.width / 4).clamp(48, 384).min(item.height);
        let top = line.saturating_sub(height / 2).min(item.height - height);
        let token = state.renew_cut();
        if state
            .band
            .as_ref()
            .is_some_and(|b| line >= b.top + height / 4 && line < b.top + height - height / 4)
        {
            self.message.clear();
            cx.notify();
            return;
        }
        state.release_band(cx);
        self.message.clear();
        cx.spawn(async move |this, cx| {
            let stop = token.clone();
            let result = cx
                .background_spawn(async move {
                    let pixels = pixels(&item, top, height, &stop)?;
                    image::RgbaImage::from_raw(item.width, height, pixels)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(state) = this.width_edit().filter(|s| Arc::ptr_eq(&s.token, &token))
                else {
                    return;
                };
                if let Some(image) = result {
                    state.band = Some(Band {
                        top,
                        height,
                        tile: tile(image),
                        bounds: Default::default(),
                    });
                } else {
                    this.message = tr("有截图已变化、缺失或损坏，请核对页序").into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn switch_cut(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(state) = self.width_edit() else {
            return;
        };
        if !state
            .plan
            .as_ref()
            .is_some_and(|p| index < p.ends().len() - 1)
        {
            return;
        }
        state.cut = index;
        self.width_band(cx);
    }

    fn set_cut(&mut self, line: Option<u32>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(state) = self.width_edit() else {
            return;
        };
        let Some(plan) = &mut state.plan else { return };
        plan.adjust(state.cut, line);
        state.cut = state.cut.min(plan.ends().len() - 2);
        self.width_band(cx);
    }

    fn drop_cut(&mut self, cx: &mut Context<Self>) {
        if let Some(line) = self.width_edit().and_then(|s| s.drag.take()) {
            self.set_cut(Some(line), cx);
        }
    }

    fn band_view(&self, b: &Band, width: u32, line: u32, cx: &Context<Self>) -> Stateful<Div> {
        let zone = b.bounds.clone();
        let t = general::colors();
        let image = b.tile.clone();
        let h = b.height;
        let relative = (line.saturating_sub(b.top) as f32 / h as f32).clamp(0., 1.);
        let area = gpui::canvas(
            move |bounds, _, _| {
                let scale = (f32::from(bounds.size.width) / width as f32)
                    .min(f32::from(bounds.size.height) / h as f32);
                let extent = size(px(scale * width as f32), px(scale * h as f32));
                let rect = Bounds::new(
                    bounds.center() - point(extent.width / 2., extent.height / 2.),
                    extent,
                );
                zone.set(rect);
                rect
            },
            move |_, rect, w, _| {
                let _ = w.paint_image(rect, rect, Default::default(), image, 0, false);
                let edge = rect.top() + rect.size.height * relative;
                // Preserve contrast on both light and dark source pixels.
                for (half, color) in [(2., t.on_primary), (1., t.primary)] {
                    w.paint_quad(gpui::fill(
                        Bounds::new(
                            point(rect.left(), edge - px(half)),
                            size(rect.size.width, px(2. * half)),
                        ),
                        gpui::rgb(color),
                    ));
                }
            },
        )
        .size_full();
        div()
            .id("pdf-seam")
            .relative()
            .w_full()
            .flex_none()
            .h(px(224.))
            .rounded(general::edge(6.))
            .bg(gpui::rgb(general::colors().rail))
            .cursor_pointer()
            .child(area)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    if this.busy || e.click_count > 1 {
                        return;
                    }
                    if let Some(s) = this.width_edit()
                        && s.band
                            .as_ref()
                            .is_some_and(|b| b.bounds.get().contains(&e.position))
                    {
                        s.drag = s.sample(e.position.y);
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if let Some(s) = this.width_edit()
                    && s.drag.is_some()
                {
                    s.drag = if e.dragging() {
                        s.sample(e.position.y)
                    } else {
                        None
                    };
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_cut(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_cut(cx)),
            )
    }

    fn write_width(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(owner) = handle(w).map(|v| v as isize) else {
            return;
        };
        let Some(plan) = self
            .width_edit()
            .filter(|s| s.band.is_some() && s.drag.is_none())
            .and_then(|s| s.plan.clone())
        else {
            return;
        };
        self.busy = true;
        self.message = tr("正在导出 PDF…").into();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { plan.export(owner) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(None) => this.message.clear(),
                    Ok(Some(n)) => {
                        this.leave_pdf(cx);
                        this.message = tr_format!(
                            "已导出 {n} 页 PDF",
                            "Exported {n} PDF pages",
                            "已匯出 {n} 頁 PDF"
                        );
                    }
                    Err(e) => this.message = tr(e).into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn pages_panel(&self, s: &State, cx: &Context<Self>) -> Div {
        let ready = !self.busy;
        let ok = ready && s.band.is_some() && s.drag.is_none();
        let token = s.token.clone();
        let mut body = div()
            .id("pdf-width-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(p) = &s.plan {
            let index = s.cut;
            let i = index + 1;
            let n = p.ends().len();
            let end = s.drag.unwrap_or(p.ends()[index]);
            let start = if index == 0 {
                1
            } else {
                p.ends()[index - 1] + 1
            };
            let pending = p.ends()[..n - 1].iter().filter(|&&y| !p.quiet(y)).count();
            let mut actions = div().flex().gap_2().items_center().flex_wrap();
            if ready && s.band.is_none() && !self.message.is_empty() {
                let retry = token.clone();
                actions = actions.child(control("pdf-retry-band", "重试", false).on_click(
                    cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                        if !this.busy
                            && this.width_edit().is_some_and(|v| {
                                v.band.is_none() && current_click(e.click_count(), &retry, &v.token)
                            })
                        {
                            w.focus(&this.focus, cx);
                            this.width_band(cx);
                        }
                    }),
                ));
            }
            for (id, label, next) in [
                ("prev", tr("上一页"), index.checked_sub(1)),
                ("next", tr("下一页"), (i < n - 1).then_some(i)),
            ] {
                let shown = token.clone();
                actions = actions.child(
                    action_button(id, label.into(), false, ready && next.is_some()).when_some(
                        next,
                        |b, to| {
                            b.when(ready, |b| {
                                b.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                    if this.width_edit().is_some_and(|s| {
                                        current_click(e.click_count(), &shown, &s.token)
                                    }) {
                                        w.focus(&this.focus, cx);
                                        this.switch_cut(to, cx);
                                    }
                                }))
                            })
                        },
                    ),
                );
            }
            for (id, label, amount) in [
                ("up50", "−50", -50),
                ("up1", "−1", -1),
                ("down1", "+1", 1),
                ("down50", "+50", 50),
            ] {
                let line = p
                    .limit_cut(index, end.saturating_add_signed(amount))
                    .unwrap_or(end);
                let enabled = ok && line != end;
                let shown = token.clone();
                actions = actions.child(
                    action_button(id, label.into(), false, enabled)
                        .px_2()
                        .when(enabled, |b| {
                            b.on_click(cx.listener(move |this, _, w, cx| {
                                // Consecutive fine adjustments are intentional.
                                if this
                                    .width_edit()
                                    .is_some_and(|s| Arc::ptr_eq(&shown, &s.token))
                                {
                                    w.focus(&this.focus, cx);
                                    this.set_cut(Some(line), cx);
                                }
                            }))
                        }),
                );
            }
            actions = actions.child(
                action_button(
                    "pdf-auto",
                    pick("重新试排", "Reflow", "重新試排").into(),
                    false,
                    ok,
                )
                .when(ok, |b| {
                    b.on_click(cx.listener(|this, e: &gpui::ClickEvent, w, cx| {
                        if e.click_count() <= 1 {
                            w.focus(&this.focus, cx);
                            this.set_cut(None, cx);
                        }
                    }))
                }),
            );
            let quality = if p.quiet(end) {
                pick("留白", "Clear", "留白")
            } else {
                pick("需核对", "Check cut", "需核對")
            };
            let next = i + 1;
            let first = end + 1;
            body=body.child(div().flex().flex_col().gap_2()
                .child(note(tr_format!("A4 纵向 · 共 {n} 页 · {pending} 处需核对","Portrait A4 · {n} pages · {pending} cuts to review","A4 直向 · 共 {n} 頁 · {pending} 處需核對")))
                .child(note(tr_format!("第 {i} 页第 {start}–{end} 行，第 {next} 页从第 {first} 行开始 · {quality}","Page {i} rows {start}–{end}. Page {next} starts at {first} · {quality}","第 {i} 頁第 {start}–{end} 列，第 {next} 頁從第 {first} 列開始 · {quality}")))
                .when_some(s.band.as_ref(), |d,band|d.child(self.band_view(band,p.item().width,end,cx)))
                .when(s.band.is_none() && self.message.is_empty(), |d|d.child(note(tr("正在读取图片…"))))
                .child(actions)
                .child(note(pick("点击或拖动红线微调切口，后续页自动重排。按图像留白试排，未识别文字。","Click or drag the cut. Later pages reflow. Suggestions use image gaps only.","點按或拖動紅線微調切口，後續頁自動重排。按圖片留白試排，未辨識文字。")))
                .when(p.item().width<794,|d|d.child(note(pick("窄图按宽放大，清晰度不会提高。","Enlarging a narrow image adds no detail.","窄圖按寬放大，清晰度不會提高。")))));
        } else {
            body = body.child(note(tr("正在读取图片…")));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(div().child(pick("按宽分页", "Fit width across pages", "按寬分頁")))
            .child(body)
            .when(!self.message.is_empty(), |d| {
                d.child(note(self.message.clone()).text_color(gpui::rgb(general::colors().warning)))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        action_button("pdf-return", tr("返回").into(), false, ready)
                            .when(ready, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| this.leave_pdf(cx)))
                            }),
                    )
                    .child(
                        action_button(
                            "pdf-whole",
                            pick("整图一页", "Whole image", "整圖一頁").into(),
                            false,
                            ready,
                        )
                        .when(ready, |b| {
                            b.on_click(cx.listener(|this, e: &gpui::ClickEvent, w, cx| {
                                if e.click_count() <= 1 {
                                    w.focus(&this.focus, cx);
                                    this.stop_width(cx);
                                }
                            }))
                        }),
                    )
                    .child(
                        action_button("pdf-save-width", tr("导出 PDF").into(), true, ok).when(
                            ok,
                            |b| {
                                b.on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                    if this.width_edit().is_some_and(|s| {
                                        s.drag.is_none()
                                            && current_click(e.click_count(), &token, &s.token)
                                    }) {
                                        this.write_width(w, cx);
                                    }
                                }))
                            },
                        ),
                    ),
            )
    }
}

#[test]
fn seam_uses_drawn_band_height_without_counting_the_letterbox() {
    assert_eq!(relative_row(-10., 112.5, 225), Some(0));
    assert_eq!(relative_row(10., 112.5, 225), Some(20));
    assert_eq!(relative_row(120., 112.5, 225), Some(225));
    assert_eq!(relative_row(1., 0., 1), None);
}

#[test]
fn a_cached_band_adjustment_invalidates_the_previous_save_and_drag() {
    let mut state = State {
        token: Arc::default(),
        cut: 1,
        plan: None,
        band: None,
        drag: Some(447),
    };
    let before = state.token.clone();
    let latest = state.renew_cut();
    assert!(before.load(Ordering::Acquire));
    assert!(state.drag.is_none());
    assert_eq!(state.cut, 1);
    assert!(!current_click(1, &before, &state.token));
    assert!(current_click(1, &latest, &state.token));
}

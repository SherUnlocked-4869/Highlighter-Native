use super::*;

fn button(id: impl Into<gpui::ElementId>, title: &'static str) -> Stateful<Div> {
    control(id, title, false)
        .px(px(8.))
        .h(px(28.))
        .text_size(px(12.))
}
fn handler(
    owner: &WeakEntity<Gallery>,
    item: &Item,
    action: Action,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + use<> {
    let owner = owner.clone();
    let id = item.id().to_owned();
    let token = item.thumbnail_token();
    move |e, w, cx| {
        if e.click_count() <= 1 {
            let _ = owner.update(cx, |this, cx| this.act(&id, token, action, w, cx));
        }
    }
}
impl Gallery {
    fn card(&self, i: usize, owner: &WeakEntity<Self>, dpi: f32) -> Div {
        let t = general::colors();
        let item = &self.items[i];
        let checked = self.selected.contains(item.document_id());
        let token = item.thumbnail_token();
        let thumb = self.thumbs.get(token);
        let gallery = owner.clone();
        let pending = self.index.queued(item);
        let inspect = handler(owner, item, Action::InspectOcr);
        let failed = item.ocr == gallery::Ocr::Failed && !pending;
        let image = div()
            .id(("capture-preview", token))
            .debug_selector(move || format!("capture-preview-{i}"))
            .relative()
            .role(Role::Button)
            .aria_label(tr("预览原图"))
            .h(px(thumbnails::HEIGHT))
            .w_full()
            .bg(gpui::rgb(t.rail))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(!self.busy && self.preview.is_none() && thumb.is_some_and(Option::is_some), |v| {
                v.tooltip_show_delay(std::time::Duration::from_millis(650))
                    .tooltip(move |w, cx| peek::show(&gallery, i, token, w, cx))
            })
            .when_some(thumb, |v, image| match image {
                Some(t) => v.child(
                    gpui::img(t.clone())
                        .size_full()
                        .max_w(px(item.width as f32 / dpi))
                        .max_h(px(item.height as f32 / dpi))
                        .object_fit(gpui::ObjectFit::Contain),
                ),
                None => v.child(note("点击查看原图")),
            })
            .child(
                div()
                    .absolute()
                    .id(("ocr-scope", i))
                    .role(Role::Button)
                    .aria_label(self.index.label(item))
                    .left(px(8.))
                    .bottom(px(8.))
                    .max_w(gpui::relative(0.92))
                    .text_ellipsis()
                    .rounded_full()
                    .px(px(7.))
                    .py(px(1.))
                    .border_1()
                    .border_color(gpui::rgb(if failed {
                        t.danger
                    } else if pending {
                        t.link
                    } else {
                        t.divider
                    }))
                    .text_color(gpui::rgb(if failed {
                        t.danger
                    } else if pending {
                        t.selected_ink
                    } else {
                        t.secondary
                    }))
                    .text_size(px(12.))
                    .bg(gpui::rgb(if pending { t.selected } else { t.surface }))
                    .child(self.index.label(item))
                    .when(!pending, |v| v.cursor_pointer())
                    .on_click(move |e, w, cx| {
                        cx.stop_propagation();
                        if !pending {
                            inspect(e, w, cx);
                        }
                    }),
            )
            .on_click(handler(owner, item, Action::Preview));
        let mut tags = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .items_center()
            .min_h(px(24.))
            .px(px(10.));
        for (j, text) in item.tags.iter().enumerate() {
            tags = tags.child(
                div()
                    .id(("remove-tag", i * 8 + j))
                    .role(Role::Button)
                    .aria_label(platform_win::tr_format!(
                        "移除标签 {text}", "Remove tag {text}", "移除標籤 {text}"
                    ))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .max_w(gpui::relative(1.))
                    .px(px(7.))
                    .py(px(1.))
                    .rounded_full()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .bg(gpui::rgb(t.raised))
                    .text_color(gpui::rgb(t.ink))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(|v| v.bg(gpui::rgb(t.danger_soft)).text_color(gpui::rgb(t.danger)))
                    .focus_visible(|v| v.border_color(gpui::rgb(t.ink)))
                    .child(div().min_w_0().text_ellipsis().child(text.clone()))
                    .child(fluent("\u{e8bb}", 9.))
                    .on_click(handler(owner, item, Action::Remove(j))),
            );
        }
        if let Some((id, field)) = &self.tag
            && id == item.document_id()
        {
            tags = tags.child(
                div()
                    .w(px(150.))
                    .max_w(gpui::relative(1.))
                    .px_1()
                    .border_1()
                    .border_color(gpui::rgb(t.link))
                    .rounded(general::edge(6.))
                    .child(field.clone()),
            );
        } else if item.tags.len() < 8 {
            tags = tags.child(
                div()
                    .id(("tag", i))
                    .rounded(general::edge(6.))
                    .border_1()
                    .border_color(gpui::rgb(t.divider))
                    .px_2()
                    .py_1()
                    .text_color(gpui::rgb(t.secondary))
                    .text_size(px(11.))
                    .cursor_text()
                    .child(tr("添加标签，回车确认"))
                    .on_click(handler(owner, item, Action::Tag)),
            );
        }
        let mut actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(4.))
            .px(px(7.))
            .py_2();
        for (key, label, act) in [
            ("edit", "编辑", Action::Edit),
            ("copy", "复制", Action::Copy),
            ("address", "地址", Action::Address),
            ("delete", "删除", Action::Delete),
        ] {
            actions = actions.child(
                button((key, i), label)
                    .border_0()
                    .bg(gpui::rgb(t.surface))
                    .when(act == Action::Delete, |v| v.text_color(gpui::rgb(t.danger)))
                    .on_click(handler(owner, item, act)),
            );
        }
        if self.index.can_request(item) {
            actions = actions.child(div().flex_1()).child(
                button(("ocr-shot", i), if failed { "重新识别" } else { "识别文字" })
                    .px(px(4.))
                    .border_0()
                    .bg(gpui::rgb(t.surface))
                    .on_click(handler(owner, item, Action::Ocr)),
            );
        }
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .rounded(general::edge(10.))
            .overflow_hidden()
            .border_1()
            .border_color(gpui::rgb(if checked { t.link } else { t.divider }))
            .bg(gpui::rgb(t.surface))
            .child(image)
            .child(
                div()
                    .px(px(11.))
                    .py(px(7.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(124.))
                                    .text_ellipsis()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_size(px(12.5))
                                    .child(item.date.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .child(
                                        button(("todo-shot", token), "转为待办")
                                            .flex_none()
                                            .h(px(22.))
                                            .px(px(5.))
                                            .tab_index(0)
                                            .on_click(handler(owner, item, Action::Todo)),
                                    )
                                    .child(
                                        button(
                                            ("linked-tasks", token),
                                            platform_win::locale::pick(
                                                "相关待办",
                                                "Linked tasks",
                                                "相關待辦",
                                            ),
                                        )
                                        .flex_none()
                                        .h(px(22.))
                                        .px(px(5.))
                                        .tab_index(0)
                                        .on_click(handler(
                                            owner,
                                            item,
                                            Action::Linked,
                                        )),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().flex_1().min_w_0().child(note(format!(
                                "{} · {}×{}",
                                tr(item.source.label()),
                                item.width,
                                item.height
                            ))))
                            .when(item.version > 1, |v| {
                                v.child(
                                    div()
                                        .id(("history-version", i))
                                        .role(Role::Button)
                                        .aria_label(tr("查看历史版本"))
                                        .cursor_pointer()
                                        .flex_none()
                                        .rounded_full()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .border_1()
                                        .border_color(gpui::rgb(t.divider))
                                        .text_color(gpui::rgb(t.selected_ink))
                                        .bg(gpui::rgb(t.selected))
                                        .text_size(px(11.))
                                        .child(platform_win::tr_format!(
                                            "版本 {}",
                                            "Version {}",
                                            "版本 {}",
                                            item.version
                                        ))
                                        .on_click(handler(owner, item, Action::Preview)),
                                )
                            }),
                    ),
            )
            .child(tags)
            .child(actions)
            .child(
                check_mark(checked, 21.)
                    .id(("select-shot", i))
                    .absolute()
                    .top(px(8.))
                    .left(px(8.))
                    .occlude()
                    .role(Role::CheckBox)
                    .aria_label(tr("选择此项"))
                    .aria_toggled(checked.into())
                    .tab_index(0)
                    .focus_visible(|v| v.border_color(gpui::rgb(if checked { t.on_primary } else { t.ink })))
                    .cursor_pointer()
                    .on_click(handler(owner, item, Action::Select)),
            )
    }
    fn line(&self, n: usize, owner: &WeakEntity<Self>,
        w: &Window, cx: &App) -> Div {
        let mut row = div().w_full().flex().gap(px(thumbnails::GAP)).pb(px(16.));
        for k in 0..self.cols {
            if let Some(&i) = self.shown().get(n * self.cols + k) {
                let card = self.card(i, owner, w.scale_factor());
                let pos = n * self.cols + k;
                if let Some((token, at)) = self.departing && self.items[i].thumbnail_token() == token {
                    let t = at.elapsed().as_secs_f32() / 0.09;
                    let alpha = if t < 1. && !cx.reduce_motion() && motion::frame(w) {
                        1. - t * t
                    } else { 0. };
                    row = row.child(card.opacity(alpha));
                    continue;
                }
                row = if (self.changed_from..self.changed_from + 8).contains(&pos) {
                    row.child(self.changed.row(card, field_focus_color(), 100.))
                } else {
                    row.child(card)
                };
            } else {
                row = row.child(div().flex_1())
            }
        }
        row
    }
    fn viewer(&self, p: &Preview, w: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let v = w.viewport_size();
        let index = p.index;
        let count = p.document.version_count();
        let current = p.item.clone();
        let image_id = p.image.id;
        let dpi = w.scale_factor();
        let previous = p.scroll_dpi.replace(dpi);
        if p.zoom && previous != dpi {
            // Preserve the top-left source pixel on a move to another monitor.
            p.scroll.set_offset(p.scroll.offset().map(|v| v * (previous / dpi)));
        }
        let source = (p.item.width, p.item.height);
        let large = (p.width, p.height) != source;
        let detail = large && p.zoom;
        let mut available = v;
        if p.tone.is_some() {
            available.height = (available.height - px(34.)).max(px(1.));
        }
        let layout = viewer::layout(source, (p.width, p.height), available, dpi, p.zoom);
        let versions: Vec<(Option<String>, String)> = (0..count)
            .rev()
            .map(|i| {
                let version = p.document.version_at(i).unwrap_or_default();
                let name = if i + 1 == count {
                    platform_win::tr_format!(
                        "版本 {version}（当前）",
                        "Version {version} (current)",
                        "版本 {version}（目前）"
                    )
                } else if version == 1 {
                    tr("版本 1（原图）").to_owned()
                } else {
                    platform_win::tr_format!("版本 {version}", "Version {version}", "版本 {version}")
                };
                (Some(i.to_string()), name)
            })
            .collect();
        let version_caption = platform_win::tr_format!(
            "版本 {}{}",
            "Version {}{}",
            "版本 {}{}",
            p.item.version,
            if index + 1 == count {
                tr("（当前）")
            } else if p.item.version == 1 {
                tr("（原图）")
            } else {
                ""
            }
        );
        let capture = div()
            .id("history-image-zoom")
            .debug_selector(|| "history-image-zoom".into())
            .relative()
            .flex_none()
            .cursor_pointer()
            .w(layout.size.width)
            .h(layout.size.height)
            .child(
                gpui::img(p.displayed_image())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Fill),
            )
            .when_some(p.tone.as_ref(), |v, tone| v.child(tone.measure()))
            .when(detail, |v| v.child(self.viewer.overlay(p, cx)))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                cx.stop_propagation();
                if e.click_count() > 1
                    || !this
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.image.id == image_id)
                {
                    return;
                }
                if this.preview.as_ref().is_some_and(|p| p.tone.is_some()) {
                    this.pick_tone(e.position(), cx);
                } else {
                    this.toggle_zoom(e.position(), layout.size, w, cx);
                }
            }));
        let viewport = div()
            .id("history-viewport")
            .debug_selector(|| "history-viewport".into())
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_scroll()
            .track_scroll(&p.scroll)
            .flex()
            .when(detail, |v| {
                v.max_w(layout.limit.width).max_h(layout.limit.height)
            })
            .child(
                // Center only in spare space. A negative top margin would make
                // the start of a tall capture unreachable by scrolling.
                div().flex_none()
                    .min_w(gpui::relative(1.)).min_h(gpui::relative(1.))
                    .w(layout.size.width).h(layout.size.height)
                    .flex().items_center().justify_center()
                    .child(capture),
            );
        let stage = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgb(general::colors().rail))
            .child(viewport);
        let root =
            div()
                .id("capture-viewer")
                .occlude()
                .w(v.width)
                .h(v.height)
                .p(px(24.))
                .bg(gpui::rgba(0x15293e99))
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, w, cx| this.close(w, cx)))
                .child(
                    self.trail.track(div())
                        .id("preview-dialog")
                        .occlude()
                        .size_full()
                        .flex()
                        .flex_col()
                        .p_3()
                        .gap_2()
                        .rounded(general::workspace_radius())
                        .bg(gpui::rgb(general::colors().surface))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().min_w_0().text_ellipsis().child(format!(
                                    "{}    {}×{}",
                                    p.item.date, p.item.width, p.item.height
                                )))
                                .when(count > 1, |v| {
                                    let prev = !self.busy && index > 0;
                                    let next = !self.busy && index + 1 < count;
                                    v.child(
                                        icon_action("history-prev", tr("上一版"), "\u{e76b}", prev)
                                            .when(prev, |d| d.on_click(cx.listener(move |this, _, w, cx| {
                                                this.change_version(index - 1, w, cx);
                                            }))),
                                    )
                                    .child(self.filters.button(
                                        "history-version",
                                        tr("选择截图版本").to_owned(),
                                        version_caption,
                                        platform_win::locale::pick(132., 164., 132.),
                                        true,
                                        Some(index.to_string()),
                                        move || versions,
                                        move |this, key, w, cx| {
                                            let Some(next) = key
                                                .and_then(|key| key.parse::<usize>().ok())
                                                .filter(|next| *next < count)
                                            else {
                                                return;
                                            };
                                            if !this.busy {
                                                this.change_version(next, w, cx);
                                            }
                                        },
                                        cx,
                                    ))
                                    .child(
                                        icon_action("history-next", tr("下一版"), "\u{e76c}", next)
                                            .when(next, |d| d.on_click(cx.listener(move |this, _, w, cx| {
                                                this.change_version(index + 1, w, cx);
                                            }))),
                                    )
                                })
                                .child(button("todo-viewer", "转为待办").tab_index(0).on_click(
                                    cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                        if e.click_count() <= 1 && !this.busy && this.preview.as_ref()
                                            .is_some_and(|p| p.index == index && p.item.same_file(&current))
                                        {
                                            this.todo_from_shot(&current, w);
                                            cx.notify();
                                        }
                                    }),
                                ))
                                .child(button("copy-viewer", if p.tone.is_some() {
                                    platform_win::locale::pick("复制成品（不含高亮）", "Copy without highlights", "複製成品（不含醒目標記）")
                                } else { "复制" }).on_click(
                                    cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                                        if e.click_count() <= 1 && this.preview.as_ref().is_some_and(|p| p.image.id == image_id) {
                                            this.copy_preview(w, cx);
                                        }
                                    }),
                                ))
                                .child(
                                    button("close-viewer", "关闭")
                                        .flex_none()
                                        .on_click(cx.listener(|this, _, w, cx| this.close(w, cx))),
                                ),
                        )
                        .child(stage)
                        .child(self.tone_footer(p, layout.percent(), if self.message.is_empty() {
                            platform_win::tr_format!(
                                "单击图片切换缩放，{}Esc 关闭    {}%{}",
                                "Click image to zoom, {}Esc to close    {}%{}",
                                "按一下圖片切換縮放，{}Esc 關閉    {}%{}",
                                if count > 1 {
                                    tr("← → 切换版本，")
                                } else {
                                    ""
                                },
                                layout.percent(),
                                if detail {
                                    self.viewer.status()
                                } else if large {
                                    tr(" · 大图缩小预览")
                                } else {
                                    ""
                                }
                            )
                        } else {
                            platform_win::locale::tr_error(&self.message)
                        },
                        cx,
                    )),
            );
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(enter(root, "viewer-in", Effect::Overlay)),
        )
        .priority(2)
    }
}

impl Gallery {
    pub(super) fn counts_known(&self) -> bool {
        !self.items.is_empty() || matches!(self.last_listing, Some(Ok(())))
    }

    pub(super) fn result_count(&self) -> String {
        if self.counts_known() && !self.index.searching {
            format!("{} / {}", self.shown().len(), self.rows.len())
        } else {
            "—".into()
        }
    }

    // Index progress may appear and disappear several times during a batch.
    // Give space back to the bottom of the list, never move its first row.
    fn history_footer(&self, cx: &mut Context<Self>) -> Option<Div> {
        let progress = self.index.progress(&self.items);
        let partial = self.index.incomplete && !self.index.searching;
        let more = self.rows.len() > self.loaded;
        let error = self.last_listing.and_then(Result::err);
        if progress.is_none() && !partial && !more && error.is_none() {
            return None;
        }
        let action = progress.as_ref().is_some_and(|(_, action)| *action);
        let status = div()
            .flex_1()
            .min_w_0()
            .when_some(error, |v, reason| {
                v.child(
                    note(platform_win::locale::tr_error(reason))
                        .text_color(gpui::rgb(general::colors().danger)),
                )
            })
            .when_some(progress, |v, (label, _)| v.child(note(label)))
            .when(partial, |v| {
                v.child(note(
                    platform_win::locale::pick(
                        "部分文字索引读取失败，结果可能不全。请刷新重试。",
                        "Some text indexes could not be read. Refresh to retry.",
                        "部分文字索引讀取失敗，結果可能不全。請重新整理再試。",
                    )
                    .to_owned(),
                ))
            });
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .child(status)
                .when(action, |v| {
                    v.child(
                        button("index-missing", "识别未索引项")
                            .flex_none()
                            .on_click(cx.listener(|this, _, _, cx| this.enqueue_ocr(None, cx))),
                    )
                })
                .when(more, |v| {
                    v.child(
                        button("more-shots", "加载更多")
                            .flex_none()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.position = None;
                                this.changed_from = this.loaded;
                                this.changed.start(cx);
                                this.loaded += PAGE;
                                this.layout(true);
                                cx.notify();
                            })),
                    )
                }),
        )
    }
}

impl Render for Gallery {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.inspecting_text() {
            return self.inspection_panel(cx);
        }
        if let Some(related) = &self.linked {
            return self.links_panel(related, cx);
        }
        if self.comparison.is_some() {
            return self.compare_panel(cx);
        }
        if self.cleanup.is_some() {
            return self.cleanup_panel(cx);
        }
        if self.sheet.is_some() {
            return self.sheet_panel(w, cx);
        }
        if self.pdf.is_some() {
            return self.pdf_panel(cx);
        }
        if let Some(text) = self.sync_query.take() {
            input::sync_text(&self.query, &text, w, cx);
        }
        if self.refresh_pending && self.preview.is_none() {
            self.refresh(false, cx);
        }
        let resizing = crate::window_frame::resizing(w);
        if !w.is_visible() || resizing || self.busy || self.preview.is_some() || self.rows.is_empty() {
            self.thumbs.pause();
        } else {
            // ListState has the current row measurements after this layout pass.
            let owner = cx.weak_entity();
            let dpi = w.scale_factor();
            cx.defer(move |cx| {
                let _ = owner.update(cx, |view, cx| view.request_visible(dpi, cx));
            });
        }
        // Cards flex with the live viewport. Regroup them once on release
        // so crossing several column thresholds cannot repeatedly round the
        // anchor down to an earlier item or reset a partly scrolled row.
        if !resizing {
            let width = f32::from(w.viewport_size().width);
            let pane = (width - crate::home::navigation::sidebar_width(width) - 48.).min(980.);
            let cols = (((pane + 16.) / 256.).floor() as usize).max(1);
            if cols != self.cols {
                let top = self.list.logical_scroll_top();
                let first = top.item_ix * self.cols;
                self.cols = cols;
                self.layout(false);
                if first < self.shown().len() {
                    self.list.scroll_to(gpui::ListOffset {
                        item_ix: first / cols,
                        ..top
                    });
                }
            }
        }
        let owner = cx.weak_entity();
        let can_select = !self.shown().is_empty();
        let all = can_select
            && self
                .shown()
                .iter()
                .all(|i| self.selected.contains(self.items[*i].document_id()));
        let bytes = self
            .items
            .iter()
            .map(Item::document_bytes)
            .fold(0u64, u64::saturating_add);
        let known = self.counts_known();
        let loading = self.rows.is_empty() && ((!known && self.loading) || self.index.searching);
        let waiting = self.waiting.visible(self.loading || self.index.searching, cx);
        let summary = if known {
            platform_win::tr_format!(
                "可用 {} 张    占用 {:.1} MiB",
                "{} captures    {:.1} MiB used",
                "可用 {} 張    占用 {:.1} MiB",
                self.items.len(),
                bytes as f64 / 1048576.
            )
        } else {
            "—".into()
        };
        let hit = self.target.as_ref();
        let can_clear = !self.busy && !self.loading && !self.items.is_empty();
        let stats = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(note(if known && self.loading && waiting {
                        "正在读取截图历史…"
                    } else if !self.rows.is_empty() && self.index.searching && waiting {
                        "正在搜索图中文字…"
                    } else {
                        "搜索、筛选和批量管理截图。"
                    }).text_ellipsis())
                    .child(note(summary).text_ellipsis()),
            )
            .child(
                search::mark(hit, &["空间管理"], button("gallery-capacity", "空间管理")).on_click(cx.listener(|this,_,_,cx| {
                    this.space_options = !this.space_options;
                    cx.notify();
                })),
            )
            .child(
                button("refresh-gallery", "刷新").on_click(cx.listener(|this, _, _, cx| {
                    this.force_refresh = true;
                    this.refresh_pending = true;
                    this.refresh(false, cx);
                    cx.notify();
                })),
            )
            .child(
                search::mark(
                    hit,
                    &["清空截图历史"],
                    action_button("clear-gallery", tr("清空截图历史").into(), false, can_clear),
                )
                .when(can_clear, |d| {
                    d.text_color(gpui::rgb(general::colors().danger)).on_click(cx.listener(
                        |this, e: &gpui::ClickEvent, w, cx| {
                            if e.click_count() <= 1 {
                                this.remove(Removal::History, w, cx);
                            }
                        },
                    ))
                }),
            );
        let filters = search::mark(hit, &["截图标签与搜索"], row())
            .flex_wrap()
            .child(
                div()
                    .debug_selector(|| "gallery-query-slot".into())
                    .min_w(px(128.))
                    .flex_1()
                    .border_1()
                    .border_color(rgb(0xdce4ed))
                    .rounded(general::edge(6.))
                    .px_2()
                    .child(self.query.clone()),
            )
            .child(self.filters.button(
                "source-filter",
                tr("来源").to_owned(),
                tr(self.source.map_or("全部来源", Source::label)).to_owned(),
                platform_win::locale::pick(106., 148., 106.),
                true,
                self.source.map(|source| source.label().to_owned()),
                || {
                    let mut choices = vec![(None, tr("全部来源").to_owned())];
                    choices.extend(Source::ALL.map(|source| {
                        (Some(source.label().to_owned()), tr(source.label()).to_owned())
                    }));
                    choices
                },
                |this: &mut Self, key, _, cx| {
                    this.source = Source::ALL.into_iter().find(|source| {
                        Some(source.label()) == key.as_deref()
                    });
                    this.apply_filter(cx);
                    cx.notify();
                },
                cx,
            ))
            .child(self.filters.button(
                "tag-filter",
                tr("标签").to_owned(),
                self.filter.clone().unwrap_or_else(|| tr("全部标签").to_owned()),
                110.,
                true,
                self.filter.clone(),
                || {
                    let mut tags: Vec<&str> = self.items.iter()
                        .flat_map(|item| item.tags.iter().map(String::as_str))
                        .collect();
                    // A background refresh may remove the last image with this
                    // tag. Keep the current filter visible until the user clears it.
                    tags.extend(self.filter.as_deref());
                    tags.sort_unstable();
                    tags.dedup();
                    let mut choices = vec![(None, tr("全部标签").to_owned())];
                    choices.extend(tags.into_iter().map(|tag| (Some(tag.to_owned()), tag.to_owned())));
                    choices
                },
                |this: &mut Self, key, _, cx| {
                    this.filter = key;
                    this.apply_filter(cx);
                    cx.notify();
                },
                cx,
            ))
            .child(note(self.result_count())
                .flex_none().w(px(88.)).text_right().text_ellipsis());
        let batch = search::mark(hit, &["批量导出和删除截图", "导出 PDF", "识别图中文字", "双图对比"], div())
            .when(hit.is_some_and(|h| h.matches(&["双图对比"])) && self.selected.len() != 2, |d| {
                d.child(note("选中两张截图后可以对比指定版本。"))
            })
            .when(hit.is_some_and(|h| h.matches(&["导出 PDF"])) && self.selected.is_empty(), |d| {
                d.child(note("先选择截图，再导出 PDF。"))
            })
            .when(hit.is_some_and(|h| h.matches(&["识别图中文字"])), |d| {
                d.child(note("可在待识别的截图上点击识别文字。"))
            })
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                check_control("select-shown", tr("全选已加载项"), all, can_select)
                    .h(px(28.)).px(px(8.)).text_size(px(12.))
                    .when(can_select, |d| d.on_click(cx.listener(move |this, _, _, cx| {
                        let ids = this
                            .shown()
                            .iter()
                            .map(|i| this.items[*i].document_id().to_owned())
                            .collect::<Vec<_>>();
                        for id in ids {
                            if all {
                                this.selected.remove(&id);
                            } else {
                                this.selected.insert(id);
                            }
                        }
                        cx.notify();
                    }))),
            )
            .child(note(platform_win::tr_format!(
                "已选 {} 项",
                "{} selected",
                "已選 {} 項",
                self.selected.len()
            )))
            .when(self.selected.len() == 2, |v| {
                v.child(button("compare-pair", "对比").on_click(cx.listener(|this, _, w, cx| this.compare(w, cx))))
            })
            .when(!self.selected.is_empty(), |v| {
                v.child(
                    button("export-selected", "导出选中项")
                        .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                )
                .when((2..=9).contains(&self.selected.len()), |d| {
                    d.child(button("export-sheet", platform_win::locale::pick("拼成一张", "Combine images", "拼成一張"))
                        .on_click(cx.listener(|this, _, w, cx| this.open_sheet(w, cx))))
                })
                .child(
                    button("export-pdf", "导出 PDF")
                        .on_click(cx.listener(|this, _, w, cx| this.export_pdf(w, cx))),
                )
                .child(
                    button("remove-selected", "删除选中项")
                        .text_color(gpui::rgb(general::colors().danger))
                        .on_click(cx.listener(|this, e: &gpui::ClickEvent, w, cx| {
                            if e.click_count() <= 1 { this.remove(Removal::Items(this.picked()), w, cx); }
                        })),
                )
            })
            .when_some(self.index.job_error(&self.items), |v, warning| {
                v.child(note(warning).text_color(gpui::rgb(general::colors().danger)))
                    .child(button("dismiss-ocr-error", "关闭")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.index.failed_job = None;
                            cx.notify();
                        })))
            })
            .when(!self.message.is_empty(), |v| {
                let message = note(platform_win::locale::tr_error(&self.message));
                if self.message == "已删除" {
                    v.child(enter(message.text_color(rgb(0x36865e)), "gallery-feedback", Effect::Feedback))
                } else {
                    v.child(message)
                }
            });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(stats)
            .children(self.capacity_options(bytes, cx))
            .child(filters)
            .child(batch)
            .child(
                div()
                    .debug_selector(|| "gallery-grid".into())
                    .flex_1()
                    .min_h_0()
                    .when(self.rows.is_empty(), |v| {
                        v.flex()
                            .items_center()
                            .justify_center()
                            .when(loading && !waiting, |d| d.opacity(0.))
                            .child(note(if self.loading && !known {
                                "正在读取截图历史…"
                            } else if self.index.searching {
                                "正在搜索图中文字…"
                            } else if self.index.incomplete || self.last_listing.is_some_and(|r| r.is_err()) {
                                platform_win::locale::pick("请刷新重试", "Refresh to retry", "請重新整理再試")
                            } else if self.items.is_empty() {
                                "暂无截图历史"
                            } else if !self.search.is_empty() {
                                platform_win::locale::pick("已检索的文字中未找到，未识别或截断的内容不在范围内。","No match in the indexed text. Unread and truncated content is excluded.","已檢索的文字中未找到，未辨識或截斷的內容不在範圍內。")
                            } else {
                                "没有匹配的截图"
                            }))
                    })
                    .when(!self.rows.is_empty(), |v| {
                        v.child(
                            list(self.list.clone(), move |n, w, cx| {
                                let Some(gallery) = owner.upgrade() else {
                                    return div().into_any_element();
                                };
                                gallery.read(cx).line(n, &owner, w, cx).into_any_element()
                            })
                            .size_full(),
                        )
                    }),
            )
            .children(self.history_footer(cx))
            .children(self.trail.exit(self.preview.is_some(), 90., rgb(0xffffff)))
            .when_some(self.preview.as_ref(), |v, p| v.child(self.viewer(p, w, cx)))
    }
}

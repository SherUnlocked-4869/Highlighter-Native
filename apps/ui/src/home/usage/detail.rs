//! In-window trend details. The day/month tabs reuse the dashboard snapshot.
//! Only the hour tab requests data, and only for one local date at a time.
use super::*;
use platform_win::locale::pick;

impl Usage {
    pub(super) fn open_modal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(day) = self.daily.as_ref().and_then(|d| d.rows.last()).map(|r| r.day.clone()) else {
            return;
        };
        self.open_detail(ModalGranularity::Day, day, self.expand_focus.clone(), w, cx);
    }

    pub(super) fn open_day(&mut self, day: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(detail) = &mut self.modal {
            detail.day = day;
            self.detail_scale(ModalGranularity::Hour, w, cx);
        } else {
            self.open_detail(ModalGranularity::Hour, day, self.trend_focus.clone(), w, cx);
        }
    }

    fn open_detail(
        &mut self, granularity: ModalGranularity, day: String, return_focus: FocusHandle,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.filters.close();
        self.guide.set(None);
        self.modal = Some(TrendDetail { granularity, day, page: 0, hours: None, return_focus });
        self.trend_hover = None;
        self.trend_cursor = None;
        w.focus(&self.close_focus, cx);
        self.request_hours(cx);
        cx.notify();
    }

    pub(in crate::home) fn dismiss_detail(&mut self) {
        self.guide.set(None);
        self.modal = None;
        self.trend_hover = None;
        self.trend_cursor = None;
        self.hourly_generation = self.hourly_generation.wrapping_add(1);
    }

    fn close_detail(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.modal.take() else { return };
        self.dismiss_detail();
        if detail.return_focus == self.trend_focus && let Some(daily) = &self.daily {
            let start = daily.rows.len().saturating_sub(TREND_PAGE_DAYS);
            let visible = &daily.rows[start..];
            // Changing to an entirely unpriced series removes the chart's tab stop.
            if self.trend_metric == TrendMetric::Cost && !visible.iter().any(|r| r.cost_cny.is_some()) {
                w.focus(&self.expand_focus, cx);
                cx.notify();
                return;
            }
            self.trend_cursor = visible.iter().position(|r| r.day == detail.day);
        }
        w.focus(&detail.return_focus, cx);
        cx.notify();
    }

    fn detail_scale(&mut self, scale: ModalGranularity, w: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = &mut self.modal else { return };
        detail.granularity = scale;
        self.guide.set(None);
        self.trend_hover = None;
        self.trend_cursor = None;
        if self.trend_focus.is_focused(w) {
            w.focus(&self.close_focus, cx);
        }
        self.request_hours(cx);
        cx.notify();
    }

    fn step_detail(&mut self, older: bool, cx: &mut Context<Self>) {
        let (Some(detail), Some(days)) = (&mut self.modal, &self.daily) else { return };
        match detail.granularity {
            ModalGranularity::Month => return,
            ModalGranularity::Day => {
                detail.page = if older {
                    (detail.page + 1).min(days.rows.len().saturating_sub(1) / TREND_PAGE_DAYS)
                } else {
                    detail.page.saturating_sub(1)
                };
                let end = days.rows.len().saturating_sub(detail.page * TREND_PAGE_DAYS);
                if let Some(last) = days.rows.get(end.saturating_sub(1)) {
                    detail.day = last.day.clone();
                }
            }
            ModalGranularity::Hour => {
                let day = husage::time::add_days(&detail.day, if older { -1 } else { 1 });
                if day < days.from || day > days.to { return; }
                if let Ok(i) = days.rows.binary_search_by(|r| r.day.cmp(&day)) {
                    detail.page = (days.rows.len() - 1 - i) / TREND_PAGE_DAYS;
                }
                detail.day = day;
            }
        }
        self.trend_cursor = None;
        self.trend_hover = None;
        self.guide.set(None);
        self.request_hours(cx);
        cx.notify();
    }

    fn request_hours(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = &self.modal else { return };
        if detail.granularity != ModalGranularity::Hour || self.hourly_busy
            || detail.hours.as_ref().is_some_and(|h| h.day == detail.day)
        {
            return;
        }
        let (Some(store), Ok(mut spec), Some(days)) =
            (self.store.clone(), self.make_spec(), self.daily.as_ref()) else { return };
        // Pin the displayed date range even if midnight has passed since the last refresh.
        spec.period = Period::Custom;
        spec.from = Some(days.from.clone());
        spec.to = Some(days.to.clone());
        let day = detail.day.clone();
        let generation = self.hourly_generation;
        self.hourly_busy = true;
        cx.spawn(async move |this, cx| {
            let requested = day.clone();
            let result = cx.background_spawn(async move {
                let data = store.load().ok()?;
                query::hourly(&data, &spec, &requested).ok()
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.hourly_busy = false;
                let Some(detail) = &mut this.modal else { return };
                if generation == this.hourly_generation && detail.day == day {
                    detail.hours = result;
                } else {
                    // Several arrow presses coalesce into the last requested date.
                    this.request_hours(cx);
                }
                cx.notify();
            });
        }).detach();
    }

    fn detail_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.close_detail(w, cx),
            "tab" => {
                if event.keystroke.modifiers.shift { w.focus_prev(cx); } else { w.focus_next(cx); }
                if !self.dialog_focus.contains_focused(w, cx) {
                    let last = event.keystroke.modifiers.shift && self.dialog_focus.contains(&self.trend_focus, w);
                    w.focus(if last { &self.trend_focus } else { &self.close_focus }, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn detail_period(
        &self, detail: &TrendDetail, days: &DailyPayload, cx: &mut Context<Self>,
    ) -> Div {
        let (value, prev, next) = match detail.granularity {
            ModalGranularity::Hour => (
                detail.day.clone(), detail.day > days.from, detail.day < days.to,
            ),
            ModalGranularity::Day => {
                let rows = detail.days(days);
                let start = rows.first().map_or(&days.from, |v| &v.day);
                let end = rows.last().map_or(&days.to, |v| &v.day);
                (format!("{start} – {end}"), start > &days.from, end < &days.to)
            }
            ModalGranularity::Month => (format!("{} – {}", days.from, days.to), false, false),
        };
        let mut period = div().flex().items_center().gap(px(7.)).text_size(px(12.)).text_color(muted());
        if !prev && !next { return period.child(value); }
        for (older, enabled, id, glyph, label) in [
            (true, prev, "trend-back", "‹", pick("上一时段", "Previous period", "上一時段")),
            (false, next, "trend-forward", "›", pick("下一时段", "Next period", "下一時段")),
        ] {
            let arrow = div().id(id).role(Role::Button).aria_label(label)
                .tab_index(0).focus_visible(|d| d.bg(rgb(0xe0ecfa)))
                .size(px(26.)).rounded(px(6.)).text_size(px(19.)).flex().items_center().justify_center()
                .text_color(if enabled { ink() } else { faint() }).child(glyph)
                .when(enabled, |d| d.cursor_pointer().bg(rgb(0xeff4f9))
                    .hover(|v| v.bg(rgb(0xe3edf7))).focus(|v| v.bg(rgb(0xe0ecfa)))
                    .on_click(cx.listener(move |this, _, _, cx| this.step_detail(older, cx))));
            period = period.child(arrow);
            if older { period = period.child(value.clone()); }
        }
        period
    }

    pub(super) fn modal_card(
        &self, detail: &TrendDetail, w: &Window, cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let size = w.viewport_size();
        let title = u("config.usage.trend.modal-eyebrow");
        let header = div().flex().items_center().justify_between().gap(px(8.))
            .child(div().text_size(px(16.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title.clone()))
            .child(button("usage-modal-close", u("config.usage.trend.close"), false, true)
                .track_focus(&self.close_focus).focus_visible(|d| d.border_color(accent()))
                .on_click(cx.listener(|this, _, w, cx| this.close_detail(w, cx))));
        let mut scale = div().flex().items_center().gap(px(2.)).p(px(2.))
            .rounded(px(8.)).bg(rgb(0xeef3f8));
        for (i, (step, key)) in [
            (ModalGranularity::Hour, "config.usage.trend.granularity-hour"),
            (ModalGranularity::Day, "config.usage.trend.granularity-day"),
            (ModalGranularity::Month, "config.usage.trend.granularity-month"),
        ].into_iter().enumerate() {
            scale = scale.child(tab_button(("usage-modal-gran", i), u(key), detail.granularity == step)
                .focus_visible(|d| d.border_color(accent()))
                .on_click(cx.listener(move |this, _, w, cx| this.detail_scale(step, w, cx))));
        }
        let mut controls = div().flex().items_center().justify_between().flex_wrap()
            .gap(px(8.)).child(scale);
        let mut rows: &[DailyRow] = &[];
        if let Some(days) = &self.daily {
            controls = controls.child(self.detail_period(detail, days, cx));
            rows = match detail.granularity {
                ModalGranularity::Hour => detail.hours.as_ref().filter(|h| h.day == detail.day)
                    .map_or(&[][..], |h| h.rows.as_slice()),
                ModalGranularity::Day => detail.days(days),
                ModalGranularity::Month => &days.months,
            };
        }
        let plot = if detail.granularity == ModalGranularity::Hour && rows.is_empty() {
            let mut state = div().h(px(201.)).flex().items_center().justify_center().gap(px(10.))
                .text_size(px(12.)).text_color(muted());
            if self.hourly_busy {
                state = state.child(u("config.usage.state.loading"));
            } else {
                state = state.child(u("config.usage.trend.empty-hourly"))
                    .child(button("retry-hours", u("config.usage.state.retry"), false, true)
                        .on_click(cx.listener(|this, _, w, cx| {
                            w.focus(&this.close_focus, cx);
                            this.request_hours(cx);
                            cx.notify();
                        })));
            }
            state.into_any_element()
        } else {
            self.animated_plot(rows, true, false, w, cx).into_any_element()
        };
        let mut content = div().flex().flex_col().flex_none().gap(px(10.))
            .child(controls)
            .child(div().flex().child(self.trend_metrics(true, cx)))
            .child(plot);
        if let Some(days) = &self.daily && !rows.is_empty() {
            let totals = rows.iter().fold(Totals::default(), |mut total, row| {
                total.add(&row.totals);
                total
            });
            let active = match detail.granularity {
                ModalGranularity::Day => rows.iter().filter(|r| active_day(r)).count(),
                ModalGranularity::Month => days.rows.iter().filter(|r| active_day(r)).count(),
                ModalGranularity::Hour => 0,
            };
            let token_label = u(if self.include_cache {
                "config.usage.dashboard.with-cache"
            } else {
                "config.usage.dashboard.without-cache"
            });
            let stats = div().flex().items_center().flex_wrap().gap(px(14.)).text_size(px(11.5)).text_color(muted())
                .child(format!("{token_label}  {}", compact(display_tokens(&totals, self.include_cache))))
                .child(format!("{}  {}", u(TrendMetric::Records.label()), full(totals.conversation_count)))
                .when(detail.granularity != ModalGranularity::Hour, |v| {
                    v.child(format!("{}  {active}", u("config.usage.trend.stat-active-days")))
                });
            content = content.child(stats);
        }
        let hint = if detail.granularity == ModalGranularity::Day {
            u("config.usage.trend.modal-desc")
        } else {
            pick("悬停或用左右键查看数值。", "Hover or use the arrow keys for values.",
                 "停留或用左右鍵查看數值。").to_owned()
        };
        let panel = card().id("trend-detail-card").occlude().flex_none().shadow_lg()
            .w((size.width - px(48.)).min(px(916.)).max(px(240.)))
            // Loading, empty and populated dates keep the controls in the same place.
            .h((size.height - px(32.)).min(px(436.)))
            .p(px(16.)).flex().flex_col().gap(px(12.))
            .on_mouse_down_out(cx.listener(|this, _, w, cx| {
                this.close_detail(w, cx);
                cx.stop_propagation();
            }))
            .child(header.flex_none())
            .child(div().id("trend-detail-content").flex_1().min_h_0().overflow_y_scroll()
                .child(content.child(div().text_size(px(11.)).text_color(muted()).child(hint))));
        let shade = div().id("usage-trend-dialog").occlude().tab_group()
            .track_focus(&self.dialog_focus).role(Role::Dialog).aria_label(title)
            .w(size.width).h(size.height).bg(gpui::rgba(0x13263666))
            .flex().items_center().justify_center()
            .capture_key_down(cx.listener(Self::detail_key))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(self.trail.track(panel));
        gpui::deferred(gpui::anchored().position(gpui::point(px(0.), px(0.))).child(enter(shade, "trend-in", Effect::Overlay))).priority(3)
    }
}

impl TrendDetail {
    fn days<'a>(&self, daily: &'a DailyPayload) -> &'a [DailyRow] {
        let end = daily.rows.len().saturating_sub(self.page * TREND_PAGE_DAYS);
        &daily.rows[end.saturating_sub(TREND_PAGE_DAYS)..end]
    }
}

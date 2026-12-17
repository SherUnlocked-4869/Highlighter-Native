use super::*;

fn quiet(p: Palette, button: Stateful<Div>) -> Stateful<Div> {
    button
        .h(px(26.))
        .text_size(px(11.))
        .bg(p.background.alpha(0.))
        .border_color(p.line.alpha(0.))
        .text_color(p.muted)
}

fn chip(
    p: Palette,
    label: &'static str,
    revision: u64,
    active: bool,
    pinned: bool,
) -> Stateful<Div> {
    div()
        .id((if pinned { "pinned" } else { label }, revision))
        .role(if pinned { Role::Button } else { Role::Tab })
        .aria_label(tr(label))
        .rounded_full()
        .h(px(24.))
        .px(px(10.))
        .text_size(px(11.5))
        .whitespace_nowrap()
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(6.))
        .border_1()
        .border_color(if active { p.outline } else { p.line.alpha(0.) })
        .bg(if active { p.soft } else { p.background })
        .text_color(if active { p.accent } else { p.muted })
        .when(active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
        .when(!active, |d| {
            d.hover(move |d| d.bg(p.surface).text_color(p.text))
        })
        .when(pinned, |d| {
            d.child(
                div()
                    .size(px(6.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(if active { p.outline } else { p.divider })
                    .when(active, |d| d.bg(p.accent)),
            )
        })
        .child(tr(label))
}

impl Panel {
    fn filter_pinned(&mut self, enabled: bool, revision: u64, cx: &mut Context<Self>) {
        if self.intent == revision && self.search_ready(cx) && self.pinned_only != enabled {
            self.pinned_only = enabled;
            self.rebuild(Change::Filter, cx);
        }
    }

    pub(super) fn header(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.nav.palette;
        let recording = self.recording.is_some();
        let revision = self.intent;
        let status = if self.confirming {
            tr("再次清空以确认，置顶条目会保留").to_owned()
        } else if self.session
            && matches!(
                self.status,
                "正在记录"
                    | "历史记录未开启"
                    | "记录已暂停"
                    | "已收录"
                    | "已删除"
                    | "已清空普通记录"
            )
        {
            let phase = if recording {
                "正在记录"
            } else if self.options & prefs::ENABLED == 0 {
                "已关闭"
            } else {
                "已暂停"
            };
            let count = self.history.len();
            let mut parts = vec![
                tr(phase).to_owned(),
                tr_format!("{count} 条", "Items {count}", "{count} 筆"),
            ];
            let pins = (self.history.counts() >> 16) & 0xffff;
            if pins > 0 {
                parts.push(tr_format!("置顶 {pins}", "{pins} pinned", "置頂 {pins}"));
            }
            let disk = self.history.disk.load(std::sync::atomic::Ordering::Relaxed);
            if disk != usize::MAX {
                parts.push(format!("{:.1} MiB", disk as f64 / 1048576.));
            }
            parts.join(" · ")
        } else {
            self.image_status()
        };
        let active = self.pinned_only;
        let top = crate::window_frame::title_region()
            .bg(p.panel)
            .h(px(52.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(18.))
            .pr(px(10.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h_full()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(px(16.))
                            .child(tr("剪贴板历史")),
                    )
                    .child(
                        div()
                            .rounded_full()
                            .text_size(px(10.))
                            .px(px(8.))
                            .py(px(4.))
                            .bg(p.positive.alpha(0.14))
                            .text_color(p.positive)
                            .child(tr("本地")),
                    ),
            )
            .child(
                quiet(
                    p,
                    self.nav.button(
                        Stop::Listen,
                        "pause",
                        if recording {
                            "暂停记录"
                        } else if self.options & prefs::ENABLED == 0 {
                            "启用记录"
                        } else {
                            "恢复记录"
                        },
                        false,
                    ),
                )
                .occlude()
                .aria_keyshortcuts("Control+Shift+H")
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
            )
            .child(
                quiet(p, self.nav.button(Stop::Close, "close", "×", false))
                    .occlude()
                    .w(px(32.))
                    .h(px(32.))
                    .text_size(px(18.))
                    .aria_label(tr("关闭"))
                    .on_click(cx.listener(|this, _, w, cx| this.hide(w, cx))),
            );
        let rail = div()
            .h(px(30.))
            .border_t_1()
            .border_color(p.line)
            .flex()
            .items_center()
            .gap(px(9.))
            .pl(px(18.))
            .pr(px(12.))
            .child(div().size(px(6.)).rounded(px(2.)).bg(if recording {
                p.positive
            } else {
                p.muted
            }))
            .child(
                div()
                    .id("clipboard-status")
                    .role(Role::Status)
                    .aria_label(status.clone())
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(11.))
                    .text_color(p.muted)
                    .child(status),
            )
            .when(capacity::offer_pinned_filter(self), |rail| {
                const HINT: &str = "置顶记录可能占用预算，点击仅显示置顶记录";
                rail.child(
                    quiet(
                        p,
                        self.nav.button(
                            Stop::PinnedJump,
                            ("pinned-jump", revision),
                            "仅看置顶",
                            false,
                        ),
                    )
                    .flex_none()
                    .aria_label(tr(HINT))
                    .tooltip(|_, cx| cx.new(|_| grid::Hint(HINT)).into())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.nav.focused(w) == Some(Stop::PinnedJump) {
                            w.focus(this.nav.handle(Stop::Pinned), cx);
                        }
                        this.filter_pinned(true, revision, cx);
                    })),
                )
            })
            .child(
                quiet(p, self.nav.button(Stop::Refresh, "refresh", "刷新", false)).on_click(
                    cx.listener(|this, _, _, cx| {
                        if this.search_ready(cx) && !this.publishing {
                            this.refresh(None, cx);
                            this.status = if this.recording.is_some() {
                                "正在记录"
                            } else {
                                "记录已暂停"
                            };
                        }
                    }),
                ),
            );
        let search = div()
            .mx(px(14.))
            .mt(px(6.))
            .h(px(34.))
            .flex()
            .items_center()
            .gap(px(7.))
            .pl(px(11.))
            .bg(home::input_background())
            .border_1()
            .border_color(if self.nav.handle(Stop::Search).is_focused(w) {
                p.accent
            } else {
                p.divider
            })
            .rounded(p.radius)
            .overflow_hidden()
            .child(
                div()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child("\u{e721}"),
            )
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let chips = div()
            .id("clip-categories")
            .role(Role::TabList)
            .aria_label(tr("按类型筛选剪贴板历史"))
            .h(px(46.))
            .mx(px(14.))
            .flex()
            .items_center()
            .gap(px(4.))
            .children(Category::TABS.into_iter().enumerate().map(|(i, category)| {
                let name = category.name();
                let active = self.category == category;
                let count = self.counts[i];
                chip(p, name, revision, active, false)
                    .aria_selected(active)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(Category::TABS.len())
                    .aria_label(tr_format!(
                        "{}，{count} 条，Ctrl+{}", "{}, {count}, Ctrl+{}", "{}，{count} 筆，Ctrl+{}",
                        tr(name), i + 1
                    ))
                    .when(active, |tab| self.nav.track(Stop::Category, tab))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if revision == this.intent {
                            this.select_category(category, cx);
                        }
                    }))
            }))
            .child(div().flex_1())
            .child(
                self.nav
                    .track(Stop::Pinned, chip(p, locale::pick("置顶", "Pinned", "置頂"), revision, active, true))
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.filter_pinned(!active, revision, cx);
                    })),
            );
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(top)
            .child(rail)
            .child(search)
            .child(chips)
            .when_some(self.recent, |v, id| {
                v.child(
                    self.nav
                        .button(
                            Stop::Recent,
                            ("recent", revision),
                            "有新记录，点击刷新",
                            true,
                        )
                        .mx(px(14.))
                        .mb(px(6.))
                        .aria_keyshortcuts("Control+J")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.intent == revision
                                && this.recent == Some(id)
                                && this.search_ready(cx)
                                && !this.publishing
                            {
                                this.refresh(None, cx);
                            }
                        })),
                )
            })
    }

    pub(super) fn footer(
        &self,
        pinned: bool,
        revision: u64,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.nav.palette;
        let padding = px(if narrow { 5. } else { 9. });
        let mut footer = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(if narrow { 4. } else { 7. }))
            .h(px(45.))
            .pl(px(if narrow { 12. } else { 18. }))
            .pr(px(12.))
            .border_t_1()
            .border_color(p.line)
            .bg(p.panel);
        if let Some(copy) = self.copy_action(false) {
            let action = copy.row;
            let image = self
                .history
                .get(action.id)
                .is_some_and(|v| v.thumbnail.is_some());
            footer = footer
                .child(self.copy_button(copy, false, cx).px(padding))
                .child(self.copy_button(copy, true, cx).px(padding))
                .when(!image || self.preview, |v| {
                    v.child(
                        self.nav
                            .button(Stop::Preview, action.key("detail"), "查看全文", false)
                            .px(padding)
                            .aria_expanded(self.preview)
                            .tooltip(|_, cx| cx.new(|_| grid::Hint("Space")).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if action.valid(this.selected, this.intent) {
                                    this.toggle_preview(cx);
                                }
                            })),
                    )
                })
                .child(div().flex_1())
                .child(
                    self.nav
                        .button(
                            Stop::Pin,
                            action.key("pin"),
                            if pinned { "取消置顶" } else { "置顶" },
                            false,
                        )
                        .px(padding)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if action.valid(this.selected, this.intent) {
                                this.pin(cx);
                            }
                        })),
                )
                .child(
                    self.nav
                        .button(Stop::Remove, action.key("delete"), "删除", false)
                        .px(padding)
                        .tooltip(|_, cx| cx.new(|_| grid::Hint("Delete")).into())
                        .text_color(p.danger)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if action.valid(this.selected, this.intent) {
                                this.remove(cx);
                            }
                        })),
                );
        } else {
            let disabled = |id: &'static str, name| {
                button(p, id, name, id == "copy")
                    .px(padding)
                    .opacity(0.5)
                    .cursor_default()
            };
            footer = footer
                .child(disabled("copy", "复制"))
                .child(disabled("paste", "粘贴"))
                .child(div().flex_1())
                .child(disabled("pin", "置顶"))
                .child(disabled("delete", "删除"));
        }
        footer.child(
            quiet(
                p,
                self.nav.button(
                    Stop::Clear,
                    ("clear", revision),
                    if self.confirming {
                        "确认清空"
                    } else {
                        "清空普通记录"
                    },
                    false,
                ),
            )
            .text_size(px(10.5))
            .px(px(7.))
            .on_click(cx.listener(move |this, _, _, cx| {
                if revision == this.intent && this.history.len() > 0 {
                    this.clear(cx);
                }
            })),
        )
    }
}

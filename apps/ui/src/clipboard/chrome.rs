use super::*;

fn quiet(button: Stateful<Div>) -> Stateful<Div> {
    button
        .h(px(26.))
        .text_size(px(11.))
        .bg(rgb(0xf6f8fb))
        .border_color(rgb(0xf6f8fb))
        .text_color(rgb(0x546478))
}

impl Panel {
    fn filter_pinned(&mut self, enabled: bool, revision: u64, cx: &mut Context<Self>) {
        if self.intent == revision && self.search_ready(cx) && self.pinned_only != enabled {
            self.pinned_only = enabled;
            self.refresh(None, cx);
        }
    }

    pub(super) fn header(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let recording = self.recording.is_some();
        let revision = self.intent;
        let status = if self.confirming {
            "再次清空以确认，置顶条目会保留".to_owned()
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
            let mut parts = vec![phase.to_owned(), format!("{} 条", self.history.len())];
            let pins = (self.history.counts() >> 16) & 0xffff;
            if pins > 0 {
                parts.push(format!("置顶 {pins}"));
            }
            let disk = self.history.disk.load(std::sync::atomic::Ordering::Relaxed);
            if disk != usize::MAX {
                parts.push(format!("{:.1} MiB", disk as f64 / 1048576.));
            }
            parts.join(" · ")
        } else {
            self.image_status().to_owned()
        };
        let active = self.pinned_only;
        let top = div()
            .h(px(52.))
            .flex_none()
            .window_control_area(gpui::WindowControlArea::Drag)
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
                            .child("剪贴板历史"),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .text_size(px(10.))
                            .px(px(8.))
                            .py(px(4.))
                            .bg(rgb(0xe1ebfa))
                            .text_color(rgb(0x2e5581))
                            .child("本地"),
                    ),
            )
            .child(
                quiet(self.nav.button(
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
                ))
                .occlude()
                .aria_keyshortcuts("Control+Shift+H")
                .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
            )
            .child(
                quiet(self.nav.button(Stop::Close, "close", "×", false))
                    .occlude()
                    .w(px(32.))
                    .h(px(32.))
                    .text_size(px(18.))
                    .aria_label("关闭")
                    .on_click(cx.listener(|this, _, w, cx| this.hide(w, cx))),
            );
        let rail = div()
            .h(px(30.))
            .border_t_1()
            .border_color(rgb(0xdce4ee))
            .flex()
            .items_center()
            .gap(px(9.))
            .pl(px(18.))
            .pr(px(12.))
            .child(div().size(px(6.)).rounded(px(2.)).bg(rgb(if recording {
                0x16835f
            } else {
                0xb18a39
            })))
            .child(
                div()
                    .id("clipboard-status")
                    .role(Role::Status)
                    .aria_label(status.clone())
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(11.))
                    .text_color(rgb(0x536982))
                    .child(status),
            )
            .when(capacity::offer_pinned_filter(self), |rail| {
                const HINT: &str = "置顶记录可能占用预算，点击仅显示置顶记录";
                rail.child(
                    quiet(self.nav.button(
                        Stop::PinnedJump,
                        ("pinned-jump", revision),
                        "仅看置顶",
                        false,
                    ))
                    .flex_none()
                    .aria_label(HINT)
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
                quiet(self.nav.button(Stop::Refresh, "refresh", "刷新", false)).on_click(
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
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(if self.nav.handle(Stop::Search).is_focused(w) {
                0x1759ae
            } else {
                0xc2cddc
            }))
            .rounded_md()
            .overflow_hidden()
            .child(
                div()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(13.))
                    .text_color(rgb(0x64768a))
                    .child("\u{e721}"),
            )
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let chips = div()
            .id("clip-categories")
            .role(Role::TabList)
            .aria_label("按类型筛选剪贴板历史")
            .h(px(46.))
            .mx(px(14.))
            .flex()
            .items_center()
            .gap(px(4.))
            .children(Category::TABS.into_iter().enumerate().map(|(i, category)| {
                let name = category.name();
                let active = self.category == category;
                let count = self.counts[i];
                button((name, revision), name, active)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(Category::TABS.len())
                    .aria_label(format!("{name}，{count} 条，Ctrl+{}", i + 1))
                    .rounded_full()
                    .h(px(26.))
                    .px(px(10.))
                    .border_1()
                    .border_color(rgb(if active { 0x1759ae } else { 0xe9eff6 }))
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
                    .button(Stop::Pinned, ("pinned", revision), "置顶", active)
                    .aria_toggled(if active {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .h(px(26.))
                    .rounded_full()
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
            .border_color(rgb(0xdce4ee));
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
                        .text_color(rgb(0xad3e35))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if action.valid(this.selected, this.intent) {
                                this.remove(cx);
                            }
                        })),
                );
        } else {
            let disabled = |id: &'static str, name| {
                button(id, name, id == "copy")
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
            quiet(self.nav.button(
                Stop::Clear,
                ("clear", revision),
                if self.confirming {
                    "确认清空"
                } else {
                    "清空普通记录"
                },
                false,
            ))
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

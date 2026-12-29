use super::*;
use crate::panel_chrome::quiet;

fn chip(
    p: Palette,
    label: &'static str,
    revision: u64,
    active: bool,
    pinned: bool,
) -> Stateful<Div> {
    div()
        .id((if pinned { "pinned" } else { label }, revision))
        .debug_selector(|| format!("clip-chip-{label}"))
        .role(if pinned { Role::Button } else { Role::Tab })
        .aria_label(tr(label))
        .rounded_full()
        .h(px(28.))
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(6.))
        .border_1()
        .border_color(if active { p.outline } else { p.line.alpha(0.) })
        .bg(if active { p.soft } else { p.background })
        .text_color(if active { p.on_soft } else { p.muted })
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
                    .when(active, |d| d.bg(p.on_soft)),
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
        if self.merge.is_some() {
            return self.merge_header(w, cx);
        }
        let p = self.nav.palette;
        let recording = self.recording.is_some();
        let revision = self.intent;
        let anomalies = self.history.anomalies();
        let available = self.history.len();
        let write_failed =
            self.history.disk.load(std::sync::atomic::Ordering::Relaxed) == usize::MAX;
        let retry = self.archive_unavailable || write_failed || anomalies != 0;
        let status = if self.history.source_cleanup_blocked(&self.scope)
            && (self.status == cleanup::source_warning() || self.cleanup.reviewing())
        {
            cleanup::source_warning().to_owned()
        } else if let Some(review) = self.cleanup.status() {
            review
        } else if self.confirming {
            locale::pick(
                "再次确认将清空全部未置顶记录",
                "Confirm to clear all unpinned items",
                "再次確認將清空全部未置頂記錄",
            ).to_owned()
        } else if self.archive_unavailable {
            tr_format!(
                "仅内存 · {available} 条 · 原库无法读取",
                "Memory only · {available} items · Archive unavailable",
                "僅記憶體 · {available} 筆 · 原庫無法讀取"
            )
        } else if retry {
            let counts = tr_format!(
                "可用 {available} · 异常 {anomalies}",
                "{available} available · {anomalies} failed",
                "可用 {available} · 異常 {anomalies}"
            );
            if write_failed {
                tr_format!(
                    "写入失败，仅内存 · {counts}",
                    "Save failed, memory only · {counts}",
                    "寫入失敗，僅記憶體 · {counts}"
                )
            } else {
                format!("{counts} · {}", self.image_status())
            }
        } else if self.scan.busy() && !self.rows.is_empty() && self.pending_copy.is_none() {
            let count = self.counts[self.category as usize];
            tr_format!("正在搜索 · 已找到 {count} 条", "Searching · {count} found", "搜尋中 · 已找到 {count} 筆")
        } else if self.opening_archive.is_some()
            && matches!(self.status, "历史记录未开启" | "记录已暂停")
        {
            String::new()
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
            if self.history.sources_unavailable() {
                parts.push(locale::pick(
                    "来源异常，已暂停保存来源",
                    "Source details not saved",
                    "來源異常，已暫停儲存來源",
                ).to_owned());
            } else if disk != usize::MAX {
                parts.push(format!("{:.1} MiB", disk as f64 / 1048576.));
            }
            parts.join(" · ")
        } else {
            self.image_status()
        };
        let active = self.pinned_only;
        let top = panel_chrome::title(p, tr("剪贴板历史"), tr("本地"))
            .when(self.opening_archive.is_some(), |title| {
                title.child(div().w(px(72.)).h(px(28.)).flex_none())
            })
            .when(self.opening_archive.is_none(), |title| {
                title.child(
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
                    .min_w(px(72.))
                    .occlude()
                    .aria_keyshortcuts("Control+Shift+H")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                )
            })
            .child(
                self.nav.track(Stop::Close, panel_chrome::close("close"))
                    .on_click(cx.listener(|this, _, w, cx| this.hide(w, cx))),
            );
        // Reserve the entire status row for all three counts before a
        // destructive action, including at the minimum panel width.
        let reviewing = self.cleanup.reviewing();
        let indicator = if reviewing {
            p.danger
        } else if recording {
            p.positive
        } else {
            p.muted
        };
        let rail = panel_chrome::status(p, "clipboard-status", indicator, status)
            // A background arrival must not push the history or a selected
            // preview down. Keep the existing refresh and repair targets fixed.
            .when_some(self.recent.filter(|_| !reviewing), |rail, id| {
                let hint = locale::pick("转到新记录 · Ctrl+J", "Go to new item · Ctrl+J", "前往新記錄 · Ctrl+J");
                rail.child(self.nav.button(
                    Stop::Recent, ("recent", revision), locale::pick("新记录", "New", "新記錄"), true,
                ).flex_none().h(px(25.)).px(px(8.)).text_size(px(12.))
                    .aria_label(hint).aria_keyshortcuts("Control+J")
                    .tooltip(move |_, cx| cx.new(|_| panel_chrome::Tooltip(hint.into())).into())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.intent == revision && this.recent == Some(id) {
                            this.jump_to_recent(w, cx);
                        }
                    })))
            })
            .when(!reviewing && retry, |rail| {
                let label = if self.repairing {
                    locale::pick("重试中…", "Retrying…", "重試中…")
                } else if anomalies != 0 {
                    locale::pick("尝试修复", "Repair", "嘗試修復")
                } else {
                    locale::pick("重试", "Retry", "重試")
                };
                rail.child(
                    quiet(p, self.nav.button(Stop::Repair, "repair", label, false))
                        .flex_none()
                        .on_click(cx.listener(|this, _, w, cx| {
                            if this.nav.focused(w) == Some(Stop::Repair) {
                                w.focus(this.nav.handle(Stop::Refresh), cx);
                            }
                            this.retry_archive(cx);
                        })),
                )
            })
            .when(!reviewing && !retry && capacity::offer_pinned_filter(self), |rail| {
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
                    .tooltip(|_, cx| cx.new(|_| Hint(HINT)).into())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.nav.focused(w) == Some(Stop::PinnedJump) {
                            w.focus(this.nav.handle(Stop::Pinned), cx);
                        }
                        this.filter_pinned(true, revision, cx);
                    })),
                )
            })
            .when(!reviewing && !self.preview, |rail| {
                rail.child(
                    quiet(
                        p,
                        self.nav
                            .button(Stop::Merge, ("begin-merge", revision), "合并", false),
                    )
                    .flex_none()
                    .aria_label(tr("合并文本"))
                    .aria_keyshortcuts("Control+M")
                    .tooltip(|_, cx| cx.new(|_| Hint("合并文本 · Ctrl+M")).into())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.intent == revision {
                            this.begin_merge(w, cx)
                        }
                    })),
                )
            })
            .when(!reviewing, |rail| {
                rail.child(
                    quiet(p, self.nav.button(Stop::Refresh, "refresh", "刷新", false)).on_click(
                        cx.listener(|this, _, _, cx| {
                            if this.search_ready(cx) && !this.publishing {
                                this.refresh(None, cx);
                                this.status = if let Some(recording) = this.recording.as_mut() {
                                    if recording.refresh(this.intent) {
                                        "正在读取剪贴板…"
                                    } else {
                                        "正在记录"
                                    }
                                } else {
                                    "记录已暂停"
                                };
                            }
                        }),
                    ),
                )
            });
        let search = panel_chrome::field(p, self.nav.handle(Stop::Search).is_focused(w))
            .h(panel_chrome::FIELD_HEIGHT)
            .flex()
            .items_center()
            .gap(px(7.))
            .child(
                div()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(13.))
                    .text_color(p.muted)
                    .child("\u{e721}"),
            )
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let chip_inset = px(if window_frame::breakpoint_width(w) < px(432.) { 6. } else { 10. });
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
                    .px(chip_inset)
                    .aria_selected(active)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(Category::TABS.len())
                    .aria_label(if self.opening_archive.is_some() {
                        format!("{} · Ctrl+{}", tr(name), i + 1)
                    } else {
                        tr_format!(
                            "{}，{count} 条，Ctrl+{}", "{}, {count}, Ctrl+{}", "{}，{count} 筆，Ctrl+{}",
                            tr(name), i + 1
                        )
                    })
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
                    .px(chip_inset)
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
            .child(self.scope_bar(search, cx))
            .child(chips)
    }

    pub(super) fn footer(
        &self,
        pinned: bool,
        revision: u64,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.nav.palette;
        if self.merge.is_some() {
            return self.merge_footer(w, cx);
        }
        if self.cleanup.reviewing() {
            return self.cleanup_footer(w, cx);
        }
        let (footer, padding) = panel_chrome::footer(p, w);
        // Keep the row count independent of selection, pin and loading state.
        // The English labels include "Full text" and "Clear unpinned".
        let width = window_frame::breakpoint_width(w);
        let stacked = width < px(locale::pick(472., 552., 472.));
        let compact_task = !stacked && width < px(locale::pick(520., 648., 520.));
        let group = || div().flex().flex_none().items_center()
            .gap(px(if width < px(432.) { 4. } else { 7. }))
            .when(stacked, |row| row.w_full());
        let mut primary = group();
        let mut manage = group();
        if let Some(copy) = self.copy_action(false) {
            let action = copy.row;
            let image = self
                .history
                .get(action.id)
                .is_some_and(|v| v.thumbnail.is_some());
            primary = primary
                .child(self.copy_button(copy, false, cx).px(padding))
                .child(self.copy_button(copy, true, cx).px(padding))
                .when(!image || self.preview, |v| {
                    v.child(
                        self.nav
                            .button(Stop::Preview, action.key("detail"), "查看全文", false)
                            .px(padding)
                            .aria_expanded(self.preview)
                            .tooltip(|_, cx| cx.new(|_| Hint("Space")).into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if action.valid(this.selected, this.intent) {
                                    this.toggle_preview(cx);
                                }
                            })),
                    )
                })
                .when(!self.preview && self.history.get(action.id)
                    .is_some_and(|item| matches!(item.kind(),Category::Text|Category::Link)),
                    |d| d.child(self.task_button(action, compact_task, cx)));
            manage = manage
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
                        .tooltip(|_, cx| cx.new(|_| Hint("Delete")).into())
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
            primary = primary
                .child(disabled("copy", "复制"))
                .child(disabled("paste", "粘贴"));
            manage = manage
                .child(disabled("pin", "置顶"))
                .child(disabled("delete", "删除"));
        }
        let clear_label = if self.filtered() {
            locale::pick("清理筛选项", "Clear matches", "清理篩選項")
        } else if self.confirming {
            "确认清空"
        } else {
            "清空普通记录"
        };
        let clear = button(p, ("clear", revision), clear_label, false);
        let clear = if self.history.len() == 0 {
            clear.opacity(0.5).cursor_default()
        } else {
            let hint = format!("{} · Ctrl+Shift+Delete", tr(clear_label));
            self.nav.track(Stop::Clear, clear)
                .aria_keyshortcuts("Control+Shift+Delete")
                .tooltip(move |_, cx| cx.new(|_| panel_chrome::Tooltip(hint.clone().into())).into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if revision == this.intent && this.history.len() > 0 {
                        this.clear(cx);
                    }
                }))
        };
        let manage = manage
            .when(stacked, |d| d.child(div().flex_1()))
            .child(quiet(p, clear).text_size(px(10.5)).px(px(7.)));
        footer.debug_selector(|| "clip-actions".into())
            .when(stacked, |d| d.flex_col().justify_center().gap(px(5.))
                .h(px(if p.compact { 73. } else { 81. })))
            .child(primary)
            .when(!stacked, |d| d.child(div().flex_1()))
            .child(manage)
    }
}
